/* The debugger: sessions and breakpoints (see debug_session.h) */
#include "debug/debug_session.h"
#include "code/code_index.h"
#include "core/app_paths.h"
#include "core/app_events.h"
#include "core/i18n.h"
#include "core/vfs.h"
#include "debug/dap_client.h"
#include "debug/debug_config.h"
#include "debug/debug_config_view.h"
#include "debug/debug_launch.h"
#include "debug/debug_tab.h"
#include "editor/editor.h"
#include "jupyter/ipynb_python.h"
#include "tasks/task_run.h"
#include "theme/text_tags.h"
#include "widgets/dialog.h"
#include "widgets/diff_gutter.h"

#include <string.h>

#define CURRENT_TAG "debug-current-line"
#define ATTACHED_KEY "lookin-debug-attached"
#define STOP_WAIT_MS 2000

typedef struct {
    gchar* path;            /* canonical */
    gint line;              /* 1-based, as last known */
    GtkTextBuffer* buffer;  /* weak: the open tab's, or NULL */
    GtkTextMark* mark;      /* at the line's start in buffer */
    gboolean verified;      /* the adapter took it (TRUE outside a session) */
} Breakpoint;

typedef struct DebugSession {
    AppData* app;
    GPtrArray* breakpoints;    /* Breakpoint* */
    DebugConfigStore* configs; /* the projects' configurations, kept in debug.ini */
    /* The build before debugging a compiled program (pending_root set) */
    gchar** pending_argv;
    gchar* pending_name;
    gchar* pending_root;
    DebugAdapter pending_adapter;
    gboolean pending_ask;
    /* The session */
    DapClient* client;
    guint generation;          /* bumped at each start and end: older answers dropped */
    DebugState state;
    DebugAdapter adapter;
    gchar* adapter_name;
    gchar** adapter_argv;
    gchar* cwd;
    gchar* launch_args;        /* to restart */
    gchar* program;            /* shown in the tab */
    DapCapabilities caps;
    gboolean restart;          /* start again once ended */
    guint stop_timeout;
    gint64 thread_id;
    GPtrArray* frames;         /* DapFrame* of the last stop */
    guint frame;               /* the frame shown */
    GtkTextBuffer* cur_buffer; /* weak: where the current line is shown */
    gint cur_line;             /* 1-based, 0: none */
} DebugSession;

static DebugSession* session_of(AppData* app) {
    return app != NULL ? app->debug : NULL;
}

/* A message of the debugger (the window's notice: the editor modes call
 * the debugger, it does not call them back) */
static void msg_tab(AppData* app, EditorTab* tab, const gchar* text) {
    (void)tab;
    app_notice(app, text, FALSE);
}

/* --- Breakpoints in the buffers --- */

static void breakpoint_free(gpointer p) {
    Breakpoint* bp = p;
    if (bp->buffer != NULL && bp->mark != NULL) gtk_text_buffer_delete_mark(bp->buffer, bp->mark);
    if (bp->buffer != NULL) g_object_remove_weak_pointer(G_OBJECT(bp->buffer), (gpointer*)&bp->buffer);
    g_free(bp->path);
    g_free(bp);
}

static gint line_of(const Breakpoint* bp) {
    if (bp->buffer != NULL && bp->mark != NULL) {
        GtkTextIter it;
        gtk_text_buffer_get_iter_at_mark(bp->buffer, &it, bp->mark);
        return gtk_text_iter_get_line(&it) + 1;
    }
    return bp->line;
}

static void place_mark(Breakpoint* bp, GtkTextBuffer* buffer) {
    gint lines = gtk_text_buffer_get_line_count(buffer);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(buffer, &it, CLAMP(bp->line - 1, 0, lines - 1));
    bp->buffer = buffer;
    g_object_add_weak_pointer(G_OBJECT(buffer), (gpointer*)&bp->buffer);
    bp->mark = gtk_text_buffer_create_mark(buffer, NULL, &it, TRUE);
}

/* The edits move the lines: keep the last known ones (for a closed tab) */
static void on_buffer_changed(GtkTextBuffer* buffer, gpointer data) {
    DebugSession* s = session_of(data); /* the app: the session may be gone (exit) */
    if (s == NULL) return;
    for (guint i = 0; i < s->breakpoints->len; i++) {
        Breakpoint* bp = g_ptr_array_index(s->breakpoints, i);
        if (bp->buffer == buffer) bp->line = line_of(bp);
    }
}

static const gchar* buffer_path(DebugSession* s, GtkTextBuffer* buffer) {
    for (GList* l = s->app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        if (t != NULL && t->buffer == buffer) return t->path;
    }
    return NULL;
}

/* Put the marks of the breakpoints of buffer's file in it (once) */
static void attach_buffer(DebugSession* s, GtkTextBuffer* buffer) {
    if (g_object_get_data(G_OBJECT(buffer), ATTACHED_KEY) != NULL) return;
    const gchar* path = buffer_path(s, buffer);
    if (path == NULL) return;
    g_object_set_data(G_OBJECT(buffer), ATTACHED_KEY, GINT_TO_POINTER(1));
    g_signal_connect(buffer, "changed", G_CALLBACK(on_buffer_changed), s->app);
    gchar* canon = g_canonicalize_filename(path, NULL);
    for (guint i = 0; i < s->breakpoints->len; i++) {
        Breakpoint* bp = g_ptr_array_index(s->breakpoints, i);
        if (bp->buffer == NULL && strcmp(bp->path, canon) == 0) place_mark(bp, buffer);
    }
    g_free(canon);
}

static guint gutter_marks(GtkTextView* view, gint line, gpointer data) {
    DebugSession* s = data;
    GtkTextBuffer* buffer = gtk_text_view_get_buffer(view);
    attach_buffer(s, buffer);
    guint marks = 0;
    for (guint i = 0; i < s->breakpoints->len; i++) {
        Breakpoint* bp = g_ptr_array_index(s->breakpoints, i);
        if (bp->buffer != buffer || line_of(bp) != line + 1) continue;
        marks |= DIFF_GUTTER_MARK_BREAKPOINT;
        if (!bp->verified) marks |= DIFF_GUTTER_MARK_UNVERIFIED;
    }
    if (s->cur_buffer == buffer && s->cur_line == line + 1) marks |= DIFF_GUTTER_MARK_CURRENT;
    return marks;
}

static void send_breakpoints(DebugSession* s, const gchar* path);

static void toggle_at(DebugSession* s, const gchar* path, GtkTextBuffer* buffer, gint line) {
    gchar* canon = g_canonicalize_filename(path, NULL);
    if (buffer != NULL) attach_buffer(s, buffer);
    gboolean removed = FALSE;
    for (guint i = 0; i < s->breakpoints->len; i++) {
        Breakpoint* bp = g_ptr_array_index(s->breakpoints, i);
        if (strcmp(bp->path, canon) == 0 && line_of(bp) == line) {
            g_ptr_array_remove_index(s->breakpoints, i);
            removed = TRUE;
            break;
        }
    }
    if (!removed) {
        Breakpoint* bp = g_new0(Breakpoint, 1);
        bp->path = g_strdup(canon);
        bp->line = line;
        bp->verified = s->client == NULL;
        if (buffer != NULL) place_mark(bp, buffer);
        g_ptr_array_add(s->breakpoints, bp);
    }
    if (s->client != NULL) send_breakpoints(s, canon);
    diff_gutter_queue_draw_all();
    g_free(canon);
}

static void on_gutter_click(GtkTextView* view, gint line, gpointer data) {
    DebugSession* s = data;
    GtkTextBuffer* buffer = gtk_text_view_get_buffer(view);
    const gchar* path = buffer_path(s, buffer);
    if (path != NULL) toggle_at(s, path, buffer, line + 1);
}

void debug_toggle_breakpoint(AppData* app, EditorTab* tab) {
    DebugSession* s = session_of(app);
    if (s == NULL || tab == NULL || tab->path == NULL || tab->buffer == NULL) return;
    GtkTextIter cur;
    gtk_text_buffer_get_iter_at_mark(tab->buffer, &cur, gtk_text_buffer_get_insert(tab->buffer));
    toggle_at(s, tab->path, tab->buffer, gtk_text_iter_get_line(&cur) + 1);
}

/* --- The current line --- */

static void clear_current(DebugSession* s) {
    if (s->cur_buffer != NULL) {
        GtkTextIter a, b;
        gtk_text_buffer_get_bounds(s->cur_buffer, &a, &b);
        gtk_text_buffer_remove_tag_by_name(s->cur_buffer, CURRENT_TAG, &a, &b);
        g_object_remove_weak_pointer(G_OBJECT(s->cur_buffer), (gpointer*)&s->cur_buffer);
        s->cur_buffer = NULL;
    }
    s->cur_line = 0;
    diff_gutter_queue_draw_all();
}

static void show_current(DebugSession* s, EditorTab* tab, gint line) {
    clear_current(s);
    if (tab == NULL || tab->buffer == NULL || line <= 0) return;
    GtkTextBuffer* buf = tab->buffer;
    if (gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buf), CURRENT_TAG) == NULL) {
        text_tag_create(buf, CURRENT_TAG, "paragraph-background", "@highlight", NULL);
    }
    GtkTextIter a, b;
    gint lines = gtk_text_buffer_get_line_count(buf);
    gtk_text_buffer_get_iter_at_line(buf, &a, CLAMP(line - 1, 0, lines - 1));
    b = a;
    if (!gtk_text_iter_ends_line(&b)) gtk_text_iter_forward_to_line_end(&b);
    if (!gtk_text_iter_is_end(&b)) gtk_text_iter_forward_char(&b);
    gtk_text_buffer_apply_tag_by_name(buf, CURRENT_TAG, &a, &b);
    s->cur_buffer = buf;
    g_object_add_weak_pointer(G_OBJECT(buf), (gpointer*)&s->cur_buffer);
    s->cur_line = line;
    diff_gutter_queue_draw_all();
}

/* --- Requests --- */

/* Data of a request: dropped when the session it belongs to ended */
typedef struct {
    DebugSession* s;
    guint generation;
    gpointer data;          /* a GListStore to fill (variables), or a path */
    GDestroyNotify destroy;
} Req;

static void req_free(gpointer p) {
    Req* r = p;
    if (r->destroy != NULL && r->data != NULL) r->destroy(r->data);
    g_free(r);
}

static gboolean req_current(const Req* r) {
    return r->s->client != NULL && r->generation == r->s->generation;
}

static void request(DebugSession* s, const gchar* command, gchar* args, DapResponseFunc func, gpointer data,
                    GDestroyNotify destroy) {
    Req* r = g_new0(Req, 1);
    r->s = s;
    r->generation = s->generation;
    r->data = data;
    r->destroy = destroy;
    dap_client_request(s->client, command, args, func, r, req_free);
    g_free(args);
}

static void set_state(DebugSession* s, DebugState state, const gchar* text) {
    s->state = state;
    debug_tab_set_state(s->app, state, text);
}

static void report_failure(DebugSession* s, const DapMessage* msg, const gchar* what) {
    gchar* text = g_strdup_printf("%s: %s\n", what,
                                  msg == NULL                           ? _("the debug adapter ended")
                                  : msg->message != NULL && msg->message[0] != '\0' ? msg->message
                                                                        : _("failed"));
    debug_tab_append(s->app, text, DEBUG_OUT_ERROR);
    g_free(text);
}

/* --- Ending --- */

static void launch(DebugSession* s);

static gboolean free_client_idle(gpointer data) {
    dap_client_free(data);
    return G_SOURCE_REMOVE;
}

static void end_session(DebugSession* s, const gchar* why) {
    if (s->client == NULL) return;
    s->generation++;
    g_idle_add(free_client_idle, s->client); /* never from its own callback */
    s->client = NULL;
    if (s->stop_timeout != 0) {
        g_source_remove(s->stop_timeout);
        s->stop_timeout = 0;
    }
    clear_current(s);
    if (s->frames != NULL) g_clear_pointer(&s->frames, g_ptr_array_unref);
    s->thread_id = 0;
    for (guint i = 0; i < s->breakpoints->len; i++) {
        Breakpoint* bp = g_ptr_array_index(s->breakpoints, i);
        bp->verified = TRUE;
    }
    diff_gutter_queue_draw_all();
    if (why != NULL) {
        gchar* text = g_strdup_printf("%s\n", why);
        debug_tab_append(s->app, text, DEBUG_OUT_INFO);
        g_free(text);
    }
    set_state(s, DEBUG_STATE_IDLE, NULL);
    if (s->restart) {
        s->restart = FALSE;
        launch(s);
    }
}

static gboolean on_stop_timeout(gpointer data) {
    DebugSession* s = data;
    s->stop_timeout = 0;
    end_session(s, _("The debug session ended"));
    return G_SOURCE_REMOVE;
}

static void on_disconnected(DapClient* c, const DapMessage* msg, gpointer data) {
    (void)c;
    (void)msg;
    Req* r = data;
    if (req_current(r)) end_session(r->s, _("The debug session ended"));
}

void debug_stop(AppData* app) {
    DebugSession* s = session_of(app);
    if (s == NULL || s->client == NULL) return;
    request(s, "disconnect", dap_args_disconnect(TRUE), on_disconnected, NULL, NULL);
    if (s->stop_timeout == 0) s->stop_timeout = g_timeout_add(STOP_WAIT_MS, on_stop_timeout, s);
}

/* --- Stops: frames, scopes, variables --- */

static void on_variables(DapClient* c, const DapMessage* msg, gpointer data) {
    (void)c;
    Req* r = data;
    if (!req_current(r)) return;
    GListStore* store = r->data;
    GPtrArray* vars = msg != NULL && msg->success ? dap_parse_variables(msg->body) : NULL;
    for (guint i = 0; vars != NULL && i < vars->len; i++) {
        DapVariable* v = g_ptr_array_index(vars, i);
        DebugVar* item = debug_var_new(v->name, v->value, v->type, v->reference);
        g_list_store_append(store, item);
        g_object_unref(item);
    }
    if (vars == NULL || vars->len == 0) {
        DebugVar* none = debug_var_new(msg != NULL && !msg->success ? _("(not available)") : _("(empty)"), NULL,
                                       NULL, 0);
        g_list_store_append(store, none);
        g_object_unref(none);
    }
    if (vars != NULL) g_ptr_array_unref(vars);
}

static void fetch(AppData* app, gint64 reference, GListStore* store) {
    DebugSession* s = session_of(app);
    if (s == NULL || s->client == NULL || s->state != DEBUG_STATE_STOPPED) return;
    request(s, "variables", dap_args_variables(reference), on_variables, g_object_ref(store), g_object_unref);
}

static void on_scopes(DapClient* c, const DapMessage* msg, gpointer data) {
    (void)c;
    Req* r = data;
    if (!req_current(r)) return;
    GPtrArray* scopes = msg != NULL && msg->success ? dap_parse_scopes(msg->body) : NULL;
    GListStore* store = g_list_store_new(DEBUG_TYPE_VAR);
    for (guint i = 0; scopes != NULL && i < scopes->len; i++) {
        DapScope* sc = g_ptr_array_index(scopes, i);
        DebugVar* item = debug_var_new(sc->name, NULL, NULL, sc->reference);
        debug_var_set_unfold(item, !sc->expensive && g_ascii_strcasecmp(sc->name, "registers") != 0);
        g_list_store_append(store, item);
        g_object_unref(item);
    }
    if (scopes != NULL) g_ptr_array_unref(scopes);
    debug_tab_set_scopes(r->s->app, store);
}

static void show_frame(DebugSession* s, guint index) {
    if (s->frames == NULL || index >= s->frames->len) return;
    s->frame = index;
    DapFrame* f = g_ptr_array_index(s->frames, index);
    if (f->path != NULL && f->line > 0 && g_file_test(f->path, G_FILE_TEST_EXISTS)) {
        EditorTab* tab = editor_open_at(s->app, f->path, f->line - 1, 0);
        show_current(s, tab, f->line);
    } else {
        clear_current(s);
    }
    request(s, "scopes", dap_args_scopes(f->id), on_scopes, NULL, NULL);
}

static void select_frame(AppData* app, guint index) {
    DebugSession* s = session_of(app);
    if (s != NULL && s->state == DEBUG_STATE_STOPPED) show_frame(s, index);
}

static void on_stack(DapClient* c, const DapMessage* msg, gpointer data) {
    (void)c;
    Req* r = data;
    if (!req_current(r)) return;
    DebugSession* s = r->s;
    if (s->frames != NULL) g_ptr_array_unref(s->frames);
    s->frames = msg != NULL && msg->success ? dap_parse_stack(msg->body) : NULL;
    if (s->frames == NULL || s->frames->len == 0) {
        report_failure(s, msg, _("The call stack could not be read"));
        debug_tab_set_frames(s->app, NULL, 0);
        return;
    }
    GPtrArray* rows = g_ptr_array_new_with_free_func(g_free);
    guint first_source = G_MAXUINT; /* the first frame with a source shown (not a library) */
    for (guint i = 0; i < s->frames->len; i++) {
        DapFrame* f = g_ptr_array_index(s->frames, i);
        gchar* base = f->path != NULL ? g_path_get_basename(f->path) : NULL;
        g_ptr_array_add(rows, base != NULL ? g_strdup_printf("%s  %s:%d", f->name, base, f->line)
                                           : g_strdup(f->name));
        if (first_source == G_MAXUINT && f->path != NULL && g_file_test(f->path, G_FILE_TEST_EXISTS)) first_source = i;
        g_free(base);
    }
    g_ptr_array_add(rows, NULL);
    guint shown = first_source != G_MAXUINT ? first_source : 0;
    debug_tab_set_frames(s->app, (const gchar* const*)rows->pdata, shown);
    g_ptr_array_unref(rows);
    show_frame(s, shown);
    DapFrame* f = g_ptr_array_index(s->frames, shown);
    gchar* base = f->path != NULL ? g_path_get_basename(f->path) : NULL;
    gchar* where = base != NULL ? g_strdup_printf("%s  %s:%d", f->name, base, f->line) : g_strdup(f->name);
    gchar* reason = r->data != NULL ? g_strdup_printf("%s (%s)", where, (gchar*)r->data) : g_strdup(where);
    set_state(s, DEBUG_STATE_STOPPED, reason);
    g_free(reason);
    g_free(where);
    g_free(base);
}

static void ask_stack(DebugSession* s, const gchar* reason) {
    request(s, "stackTrace", dap_args_stack_trace(s->thread_id, 64), on_stack, g_strdup(reason), g_free);
}

static void on_threads(DapClient* c, const DapMessage* msg, gpointer data) {
    (void)c;
    Req* r = data;
    if (!req_current(r)) return;
    GPtrArray* threads = msg != NULL && msg->success ? dap_parse_threads(msg->body) : NULL;
    if (threads != NULL && threads->len > 0) {
        r->s->thread_id = ((DapThread*)g_ptr_array_index(threads, 0))->id;
        ask_stack(r->s, r->data);
    }
    if (threads != NULL) g_ptr_array_unref(threads);
}

static void on_stopped(DebugSession* s, const JsonValue* body) {
    DapStopped st;
    if (!dap_parse_stopped(body, &st)) return;
    s->state = DEBUG_STATE_STOPPED;
    debug_tab_reopen_closed(s->app); /* its tab back when it was closed */
    const gchar* reason = st.text != NULL ? st.text : st.reason;
    if (st.thread_id > 0) {
        s->thread_id = st.thread_id;
        ask_stack(s, reason);
    } else {
        request(s, "threads", NULL, on_threads, g_strdup(reason), g_free);
    }
    dap_stopped_clear(&st);
}

/* --- Running --- */

static void on_resumed(DapClient* c, const DapMessage* msg, gpointer data) {
    (void)c;
    Req* r = data;
    if (!req_current(r)) return;
    if (msg == NULL || !msg->success) report_failure(r->s, msg, _("The program could not go on"));
}

static void resume(DebugSession* s, const gchar* command) {
    if (s->client == NULL || s->state != DEBUG_STATE_STOPPED) return;
    request(s, command, dap_args_thread(s->thread_id), on_resumed, NULL, NULL);
    set_state(s, DEBUG_STATE_RUNNING, s->program);
    clear_current(s);
    debug_tab_set_scopes(s->app, NULL);
}

static void on_paused(DapClient* c, const DapMessage* msg, gpointer data) {
    on_resumed(c, msg, data);
}

static void pause_program(DebugSession* s) {
    if (s->client == NULL || s->state != DEBUG_STATE_RUNNING) return;
    request(s, "pause", dap_args_thread(s->thread_id > 0 ? s->thread_id : 1), on_paused, NULL, NULL);
}

static void on_evaluated(DapClient* c, const DapMessage* msg, gpointer data) {
    (void)c;
    Req* r = data;
    if (!req_current(r)) return;
    if (msg == NULL || !msg->success) {
        report_failure(r->s, msg, _("Not evaluated"));
        return;
    }
    gchar* result = dap_parse_evaluate(msg->body, NULL);
    gchar* line = g_strdup_printf("%s\n", result != NULL ? result : "");
    debug_tab_append(r->s->app, line, DEBUG_OUT_RESULT);
    g_free(line);
    g_free(result);
}

static void evaluate(AppData* app, const gchar* expression) {
    DebugSession* s = session_of(app);
    if (s == NULL || s->client == NULL) return;
    gint64 frame = -1;
    if (s->frames != NULL && s->frame < s->frames->len) frame = ((DapFrame*)g_ptr_array_index(s->frames, s->frame))->id;
    /* GDB runs a "repl" expression as one of its commands, lldb-dap tries it
     * as one first: an expression is asked for ("watch"); debugpy's "repl"
     * also runs statements */
    const gchar* context = s->adapter == DEBUG_ADAPTER_DEBUGPY ? "repl" : "watch";
    request(s, "evaluate", dap_args_evaluate(expression, frame, context), on_evaluated, NULL, NULL);
}

/* --- Starting --- */

static void on_breakpoints_set(DapClient* c, const DapMessage* msg, gpointer data) {
    (void)c;
    Req* r = data;
    if (!req_current(r)) return;
    DebugSession* s = r->s;
    const gchar* path = r->data;
    if (msg == NULL || !msg->success) {
        report_failure(s, msg, _("The breakpoints could not be set"));
        return;
    }
    GArray* lines = NULL;
    GArray* verified = dap_parse_breakpoints(msg->body, &lines);
    guint k = 0;
    for (guint i = 0; i < s->breakpoints->len; i++) {
        Breakpoint* bp = g_ptr_array_index(s->breakpoints, i);
        if (strcmp(bp->path, path) != 0) continue;
        if (k < verified->len) bp->verified = g_array_index(verified, gboolean, k);
        k++;
    }
    g_array_unref(verified);
    g_array_unref(lines);
    diff_gutter_queue_draw_all();
}

static void send_breakpoints(DebugSession* s, const gchar* path) {
    GArray* lines = g_array_new(FALSE, FALSE, sizeof(gint));
    for (guint i = 0; i < s->breakpoints->len; i++) {
        Breakpoint* bp = g_ptr_array_index(s->breakpoints, i);
        if (strcmp(bp->path, path) != 0) continue;
        gint line = line_of(bp);
        g_array_append_val(lines, line);
        bp->verified = FALSE;
    }
    request(s, "setBreakpoints", dap_args_set_breakpoints(path, (const gint*)lines->data, NULL, lines->len),
            on_breakpoints_set, g_strdup(path), g_free);
    g_array_unref(lines);
}

static void on_configured(DapClient* c, const DapMessage* msg, gpointer data) {
    (void)c;
    Req* r = data;
    if (!req_current(r)) return;
    if (msg == NULL || !msg->success) report_failure(r->s, msg, _("The debug adapter refused the configuration"));
}

/* initialized: the breakpoints of each file, then configurationDone */
static void configure(DebugSession* s) {
    GHashTable* paths = g_hash_table_new(g_str_hash, g_str_equal);
    for (guint i = 0; i < s->breakpoints->len; i++) {
        Breakpoint* bp = g_ptr_array_index(s->breakpoints, i);
        if (!g_hash_table_contains(paths, bp->path)) {
            g_hash_table_add(paths, bp->path);
            send_breakpoints(s, bp->path);
        }
    }
    g_hash_table_unref(paths);
    if (s->caps.configuration_done) request(s, "configurationDone", NULL, on_configured, NULL, NULL);
    if (s->state == DEBUG_STATE_STARTING) set_state(s, DEBUG_STATE_RUNNING, s->program);
}

static void on_event(DapClient* c, const DapMessage* msg, gpointer data) {
    (void)c;
    DebugSession* s = data;
    if (s->client != c) return;
    const gchar* ev = msg->event != NULL ? msg->event : "";
    if (strcmp(ev, "initialized") == 0) {
        configure(s);
    } else if (strcmp(ev, "stopped") == 0) {
        on_stopped(s, msg->body);
    } else if (strcmp(ev, "continued") == 0) {
        if (s->state == DEBUG_STATE_STOPPED) {
            set_state(s, DEBUG_STATE_RUNNING, s->program);
            clear_current(s);
        }
    } else if (strcmp(ev, "output") == 0) {
        gchar* category = NULL;
        gchar* text = dap_parse_output(msg->body, &category);
        if (text != NULL && g_strcmp0(category, "telemetry") != 0) {
            DebugOutKind kind = g_strcmp0(category, "stderr") == 0    ? DEBUG_OUT_ERROR
                              : g_strcmp0(category, "console") == 0 ||
                                        g_strcmp0(category, "important") == 0 ? DEBUG_OUT_INFO
                                                                               : DEBUG_OUT_PROGRAM;
            debug_tab_append(s->app, text, kind);
        }
        g_free(text);
        g_free(category);
    } else if (strcmp(ev, "exited") == 0) {
        gchar* text = g_strdup_printf(_("The program exited with code %d\n"), dap_parse_exited(msg->body));
        debug_tab_append(s->app, text, DEBUG_OUT_INFO);
        g_free(text);
    } else if (strcmp(ev, "breakpoint") == 0) {
        /* A breakpoint resolved later (GDB: once the program's symbols load) */
        gboolean verified = FALSE;
        gint line = 0;
        gchar* path = NULL;
        if (dap_parse_breakpoint_event(msg->body, &verified, &line, &path) && path != NULL && line > 0) {
            gchar* canon = g_canonicalize_filename(path, NULL);
            for (guint i = 0; i < s->breakpoints->len; i++) {
                Breakpoint* bp = g_ptr_array_index(s->breakpoints, i);
                if (strcmp(bp->path, canon) == 0 && line_of(bp) == line) bp->verified = verified;
            }
            g_free(canon);
            diff_gutter_queue_draw_all();
        }
        g_free(path);
    } else if (strcmp(ev, "terminated") == 0) {
        end_session(s, _("The debug session ended"));
    }
}

static void on_error_text(DapClient* c, const gchar* text, gpointer data) {
    DebugSession* s = data;
    if (s->client == c) debug_tab_append(s->app, text, DEBUG_OUT_ERROR);
}

static void on_gone(DapClient* c, gpointer data) {
    DebugSession* s = data;
    if (s->client == c) end_session(s, _("The debug adapter ended"));
}

static void on_launched(DapClient* c, const DapMessage* msg, gpointer data) {
    (void)c;
    Req* r = data;
    if (!req_current(r)) return;
    if (msg == NULL || !msg->success) {
        report_failure(r->s, msg, _("The program could not be started"));
        debug_stop(r->s->app);
    }
}

static void on_initialized(DapClient* c, const DapMessage* msg, gpointer data) {
    (void)c;
    Req* r = data;
    if (!req_current(r)) return;
    DebugSession* s = r->s;
    if (msg == NULL || !msg->success) {
        report_failure(s, msg, _("The debug adapter did not start"));
        debug_stop(s->app);
        return;
    }
    dap_parse_capabilities(msg->body, &s->caps);
    request(s, "launch", g_strdup(s->launch_args), on_launched, NULL, NULL);
}

/* Start the adapter of the session's argv with its launch arguments */
static void launch(DebugSession* s) {
    debug_tab_show(s->app, TRUE);
    debug_tab_clear(s->app);
    GError* err = NULL;
    s->generation++;
    s->client = dap_client_new(s->adapter_argv, s->cwd, on_event, on_error_text, on_gone, s, &err);
    if (s->client == NULL) {
        gchar* text = g_strdup_printf(_("%s could not start: %s\n"), s->adapter_name, err->message);
        debug_tab_append(s->app, text, DEBUG_OUT_ERROR);
        g_free(text);
        g_error_free(err);
        set_state(s, DEBUG_STATE_IDLE, NULL);
        return;
    }
    memset(&s->caps, 0, sizeof s->caps);
    s->thread_id = 0;
    gchar* text = g_strdup_printf(_("Debugging %s with %s\n"), s->program, s->adapter_name);
    debug_tab_append(s->app, text, DEBUG_OUT_INFO);
    g_free(text);
    set_state(s, DEBUG_STATE_STARTING, s->program);
    request(s, "initialize", dap_args_initialize(s->adapter_name), on_initialized, NULL, NULL);
}

/* A file of the configuration folder. Caller frees. */
static gchar* config_file(const gchar* name) {
    gchar* dir = app_config_dir();
    gchar* path = g_build_filename(dir, name, NULL);
    g_free(dir);
    return path;
}

static void save_configs(DebugSession* s) {
    GError* err = NULL;
    if (!debug_config_store_save(s->configs, &err)) {
        gchar* text = g_strdup_printf(_("The debug configuration was not saved: %s"), err->message);
        app_notice(s->app, text, FALSE);
        g_free(text);
        g_error_free(err);
    }
}

/* The program of a compiled project and its arguments, asked (the ones of
 * the project's configuration, else its newest executable, offered); FALSE
 * when cancelled */
static gboolean ask_program(DebugSession* s, const gchar* root, gchar** program, gchar*** args) {
    DebugConfig* cfg = debug_config_store_get(s->configs, root);
    gchar* prog_text = NULL;
    if (cfg->program[0] != '\0') {
        prog_text = g_strdup(cfg->program);
    } else {
        GPtrArray* found = debug_launch_programs(root, 1);
        prog_text = g_strdup(found->len > 0 ? (const gchar*)g_ptr_array_index(found, 0) : "");
        g_ptr_array_unref(found);
    }
    GtkWidget* dlg = app_dialog_new(_("Debug a Program"), s->app->window, _("_Cancel"), APP_RESPONSE_CANCEL,
                                    _("_Debug"), APP_RESPONSE_OK, NULL);
    app_dialog_set_width(APP_DIALOG(dlg), 520);
    app_dialog_set_default_response(APP_DIALOG(dlg), APP_RESPONSE_OK);
    GtkWidget* grid = gtk_grid_new();
    gtk_grid_set_row_spacing(GTK_GRID(grid), 8);
    gtk_grid_set_column_spacing(GTK_GRID(grid), 10);
    gtk_widget_set_margin_top(grid, 14);
    gtk_widget_set_margin_bottom(grid, 14);
    gtk_widget_set_margin_start(grid, 16);
    gtk_widget_set_margin_end(grid, 16);
    GtkWidget* l1 = gtk_label_new_with_mnemonic(_("_Program"));
    gtk_label_set_xalign(GTK_LABEL(l1), 0.0f);
    GtkWidget* e1 = gtk_entry_new();
    gtk_editable_set_text(GTK_EDITABLE(e1), prog_text);
    gtk_entry_set_activates_default(GTK_ENTRY(e1), TRUE);
    gtk_widget_set_hexpand(e1, TRUE);
    gtk_label_set_mnemonic_widget(GTK_LABEL(l1), e1);
    GtkWidget* l2 = gtk_label_new_with_mnemonic(_("_Arguments"));
    gtk_label_set_xalign(GTK_LABEL(l2), 0.0f);
    GtkWidget* e2 = gtk_entry_new();
    gtk_editable_set_text(GTK_EDITABLE(e2), cfg->args);
    gtk_entry_set_activates_default(GTK_ENTRY(e2), TRUE);
    gtk_label_set_mnemonic_widget(GTK_LABEL(l2), e2);
    GtkWidget* note = gtk_label_new(_("The program built with debugging information (-g), relative to the project "
                                      "folder or absolute; the arguments as a shell would split them. The "
                                      "Configuration of the Debug tab sets the rest."));
    gtk_label_set_wrap(GTK_LABEL(note), TRUE);
    gtk_label_set_xalign(GTK_LABEL(note), 0.0f);
    gtk_widget_add_css_class(note, "dim-label");
    gtk_grid_attach(GTK_GRID(grid), l1, 0, 0, 1, 1);
    gtk_grid_attach(GTK_GRID(grid), e1, 1, 0, 1, 1);
    gtk_grid_attach(GTK_GRID(grid), l2, 0, 1, 1, 1);
    gtk_grid_attach(GTK_GRID(grid), e2, 1, 1, 1, 1);
    gtk_grid_attach(GTK_GRID(grid), note, 0, 2, 2, 1);
    gtk_box_append(GTK_BOX(app_dialog_get_content_area(APP_DIALOG(dlg))), grid);
    g_free(prog_text);
    gboolean ok = FALSE;
    while (app_dialog_run(APP_DIALOG(dlg), e1) == APP_RESPONSE_OK) {
        const gchar* p = gtk_editable_get_text(GTK_EDITABLE(e1));
        const gchar* a = gtk_editable_get_text(GTK_EDITABLE(e2));
        gchar* full = debug_config_path(root, p);
        gchar** argv = NULL;
        if (full == NULL || !g_file_test(full, G_FILE_TEST_IS_EXECUTABLE) || g_file_test(full, G_FILE_TEST_IS_DIR)) {
            gtk_widget_add_css_class(e1, "error");
        } else if ((argv = debug_config_split_args(a, NULL)) == NULL) {
            gtk_widget_add_css_class(e2, "error");
        } else {
            *program = g_strdup(full);
            *args = argv;
            g_free(cfg->program);
            cfg->program = g_strdup(p);
            g_free(cfg->args);
            cfg->args = g_strdup(a);
            save_configs(s);
            ok = TRUE;
        }
        g_free(full);
        if (ok) break;
    }
    app_dialog_destroy(APP_DIALOG(dlg));
    return ok;
}

/* The program's environment: the pairs of the configuration, the virtual
 * environment of the Python that runs it active (as `activate` does);
 * GDB replaces the whole environment: the window's with them. NULL with a
 * notice when the pairs are wrong. */
static gchar** program_env(DebugSession* s, DebugAdapter adapter, const DebugConfig* cfg, const gchar* python) {
    GError* err = NULL;
    gchar** pairs = debug_config_split_env(cfg->env, &err);
    if (pairs == NULL) {
        gchar* text = g_strdup_printf(_("The environment of the debug configuration is wrong: %s"), err->message);
        app_notice(s->app, text, FALSE);
        g_free(text);
        g_error_free(err);
        return NULL;
    }
    gchar* venv = python != NULL ? ipynb_python_venv_of(python) : NULL;
    if (venv != NULL) {
        gchar** active = ipynb_python_venv_environ(venv, g_get_environ());
        GPtrArray* all = g_ptr_array_new();
        const gchar* keep[] = { "VIRTUAL_ENV", "PATH", NULL };
        for (gint i = 0; keep[i] != NULL; i++) {
            const gchar* v = g_environ_getenv(active, keep[i]);
            if (v != NULL) g_ptr_array_add(all, g_strdup_printf("%s=%s", keep[i], v));
        }
        for (gint i = 0; pairs[i] != NULL; i++) g_ptr_array_add(all, g_strdup(pairs[i])); /* theirs win */
        g_ptr_array_add(all, NULL);
        g_strfreev(pairs);
        pairs = (gchar**)g_ptr_array_free(all, FALSE);
        g_strfreev(active);
        g_free(venv);
    }
    if (adapter == DEBUG_ADAPTER_GDB && pairs[0] != NULL) {
        gchar** merged = debug_config_merge_env(g_get_environ(), (const gchar* const*)pairs);
        g_strfreev(pairs);
        pairs = merged;
    }
    return pairs;
}

/* The adapter's command and the program to launch, then the session (the
 * arguments taken; python: the Python that runs a Python program) */
static void launch_program(DebugSession* s, DebugAdapter adapter, gchar** argv, gchar* name, gchar* root,
                           const gchar* program, gchar** args, const DebugConfig* cfg, const gchar* python,
                           const gchar* debuggee) {
    gchar* cwd = debug_config_path(root, cfg->cwd);
    gchar** env = NULL;
    if (cwd != NULL && !g_file_test(cwd, G_FILE_TEST_IS_DIR)) {
        gchar* text = g_strdup_printf(_("The folder of the debug configuration is not there: %s"), cwd);
        app_notice(s->app, text, FALSE);
        g_free(text);
    } else {
        env = program_env(s, adapter, cfg, python);
    }
    if (env == NULL) {
        g_free(cwd);
        g_strfreev(argv);
        g_free(name);
        g_free(root);
        g_strfreev(args);
        return;
    }
    g_strfreev(s->adapter_argv);
    s->adapter_argv = argv;
    g_free(s->adapter_name);
    s->adapter_name = name;
    s->adapter = adapter;
    g_free(s->cwd);
    s->cwd = root;
    gboolean module = adapter == DEBUG_ADAPTER_DEBUGPY && cfg->module[0] != '\0';
    DebugLaunch l = {
        .program = program,
        .module = module ? cfg->module : NULL,
        .args = (const gchar* const*)args,
        .cwd = cwd != NULL ? cwd : root,
        .env = (const gchar* const*)env,
        .python = debuggee,
        .stop_on_entry = cfg->stop_on_entry,
        .all_code = !cfg->just_my_code,
    };
    g_free(s->launch_args);
    s->launch_args = debug_launch_arguments(adapter, &l);
    g_free(s->program);
    s->program = module ? g_strdup_printf("-m %s", cfg->module) : g_path_get_basename(program);
    g_strfreev(args);
    g_strfreev(env);
    g_free(cwd);
    launch(s);
}

/* The program of the project's configuration, when it is still there */
static gboolean remembered_program(DebugSession* s, const gchar* root, gchar** program, gchar*** args) {
    DebugConfig* cfg = debug_config_store_get(s->configs, root);
    gchar* full = debug_config_path(root, cfg->program);
    gchar** argv = NULL;
    if (full == NULL || !g_file_test(full, G_FILE_TEST_IS_EXECUTABLE) || g_file_test(full, G_FILE_TEST_IS_DIR) ||
        (argv = debug_config_split_args(cfg->args, NULL)) == NULL) {
        g_free(full);
        return FALSE;
    }
    *program = full;
    *args = argv;
    return TRUE;
}

/* The build before debugging a compiled program: its program is asked when
 * none is remembered for the project (or Ctrl+F5) once it is built */
static void built(AppData* app, TaskRunResult result);

typedef struct {
    AppData* app;
    TaskRunResult result;
} Built;

/* After the task module's own end of the task: the dialog may run a loop */
static gboolean built_idle(gpointer data) {
    Built* b = data;
    built(b->app, b->result);
    g_free(b);
    return G_SOURCE_REMOVE;
}

static void on_built(AppData* app, TaskRunResult result, gpointer data) {
    (void)data;
    Built* b = g_new0(Built, 1);
    b->app = app;
    b->result = result;
    g_idle_add(built_idle, b);
}

static void built(AppData* app, TaskRunResult result) {
    DebugSession* s = session_of(app); /* gone at exit */
    if (s == NULL || s->pending_root == NULL) return;
    gchar** argv = g_steal_pointer(&s->pending_argv);
    gchar* name = g_steal_pointer(&s->pending_name);
    gchar* root = g_steal_pointer(&s->pending_root);
    gboolean ask = s->pending_ask;
    if (result == TASK_RUN_FAILED) {
        app_notice(app, _("The build failed or was stopped: not debugging (Build tab)"), FALSE);
        g_strfreev(argv);
        g_free(name);
        g_free(root);
        return;
    }
    gchar* program = NULL;
    gchar** args = NULL;
    if ((ask || !remembered_program(s, root, &program, &args)) && !ask_program(s, root, &program, &args)) {
        g_strfreev(argv);
        g_free(name);
        g_free(root);
        return;
    }
    const DebugConfig* cfg = debug_config_store_get(s->configs, root);
    launch_program(s, s->pending_adapter, argv, name, root, program, args, cfg, NULL, NULL);
    g_free(program);
}

/* A Python program: the configuration's script or module, else the file of
 * the tab, run by the configuration's Python (else the one found) */
static void start_python(DebugSession* s, EditorTab* tab, gchar* root) {
    if (gtk_text_buffer_get_modified(tab->buffer) && tab == editor_current_tab(s->app)) {
        editor_save_current(s->app);
    }
    const DebugConfig* cfg = debug_config_store_get(s->configs, root);
    gchar* dir = g_path_get_dirname(tab->path);
    gchar* choices = config_file("jupyter.ini");
    gchar* python = debug_launch_python(cfg->python, root, dir, choices, g_find_program_in_path);
    g_free(choices);
    g_free(dir);
    gchar** argv = NULL;
    gchar* name = NULL;
    gchar* debuggee = NULL;
    DebugAdapter adapter = debug_launch_python_adapter(python, g_find_program_in_path, &argv, &name, &debuggee);
    gchar* program = cfg->module[0] != '\0' ? NULL : debug_config_path(root, cfg->program);
    if (cfg->module[0] == '\0' && program == NULL) program = g_strdup(tab->path);
    gchar** args = debug_config_split_args(cfg->args, NULL);
    const gchar* problem = adapter == DEBUG_ADAPTER_NONE
                               ? _("Debugging Python needs python3 with debugpy (pip install debugpy)")
                           : program != NULL && !g_file_test(program, G_FILE_TEST_IS_REGULAR)
                               ? _("The script of the debug configuration is not there")
                           : args == NULL ? _("The arguments of the debug configuration have an open quote")
                                          : NULL;
    if (problem != NULL) {
        msg_tab(s->app, tab, problem);
        g_strfreev(argv);
        g_free(name);
        g_free(root);
        g_strfreev(args);
    } else {
        launch_program(s, adapter, argv, name, root, program, args, cfg, debuggee != NULL ? debuggee : python,
                       debuggee);
    }
    g_free(program);
    g_free(python);
    g_free(debuggee);
}

/* Start debugging the program of tab's file; ask: choose its program again */
static void start(AppData* app, EditorTab* tab, gboolean ask) {
    DebugSession* s = session_of(app);
    if (s == NULL) return;
    if (s->client != NULL) {
        debug_tab_show(app, TRUE); /* reopened when it was closed */
        if (s->state == DEBUG_STATE_STOPPED && !ask) resume(s, "continue");
        return;
    }
    if (s->pending_root != NULL) {
        app_notice(app, _("Building before debugging…"), FALSE);
        return;
    }
    if (tab == NULL || tab->path == NULL) {
        msg_tab(app, tab, _("Open a file of the program to debug, then F5"));
        return;
    }
    if (vfs_is_remote(tab->path)) {
        msg_tab(app, tab, _("Debugging on a remote machine is not supported yet"));
        return;
    }
    DebugKind kind = debug_launch_kind(tab->path);
    if (kind == DEBUG_KIND_NONE) {
        msg_tab(app, tab, _("No debugger for this kind of file"));
        return;
    }
    gchar* root = code_index_project_root(tab->path);
    if (kind == DEBUG_KIND_PYTHON) {
        start_python(s, tab, root);
        return;
    }
    gchar** argv = NULL;
    gchar* name = NULL;
    DebugAdapter adapter = debug_launch_adapter(kind, g_find_program_in_path, &argv, &name);
    if (adapter == DEBUG_ADAPTER_NONE) {
        msg_tab(app, tab, _("Debugging needs lldb-dap, or GDB 14 or later (gdb -i dap)"));
        g_free(root);
        return;
    }
    /* Compiled: built first (the project's task, as F7), then debugged */
    s->pending_argv = argv;
    s->pending_name = name;
    s->pending_root = root;
    s->pending_adapter = adapter;
    s->pending_ask = ask;
    if (!debug_config_store_get(s->configs, root)->build_first) {
        built(app, TASK_RUN_NO_TASK);
        return;
    }
    app_notice(app, _("Building before debugging…"), FALSE);
    task_run_build_then(app, on_built, NULL);
}

void debug_start_or_continue(AppData* app, EditorTab* tab) {
    start(app, tab, FALSE);
}

void debug_choose_and_start(AppData* app, EditorTab* tab) {
    start(app, tab, TRUE);
}

static void act(AppData* app, DebugAction action) {
    DebugSession* s = session_of(app);
    if (s == NULL) return;
    switch (action) {
    case DEBUG_ACT_CONTINUE: debug_start_or_continue(app, editor_current_tab(app)); break;
    case DEBUG_ACT_PAUSE: pause_program(s); break;
    case DEBUG_ACT_STEP_OVER: resume(s, "next"); break;
    case DEBUG_ACT_STEP_INTO: resume(s, "stepIn"); break;
    case DEBUG_ACT_STEP_OUT: resume(s, "stepOut"); break;
    case DEBUG_ACT_RESTART:
        if (s->client != NULL) {
            s->restart = TRUE;
            debug_stop(app);
        }
        break;
    case DEBUG_ACT_STOP: debug_stop(app); break;
    }
}

gboolean debug_active(AppData* app) {
    DebugSession* s = session_of(app);
    return s != NULL && s->client != NULL;
}

gboolean debug_handle_key(AppData* app, EditorTab* tab, guint keyval, GdkModifierType state) {
    DebugSession* s = session_of(app);
    if (s == NULL) return FALSE;
    GdkModifierType mods = state & (GDK_CONTROL_MASK | GDK_SHIFT_MASK | GDK_ALT_MASK);
    switch (keyval) {
    case GDK_KEY_F5:
        if (mods == 0) debug_start_or_continue(app, tab);
        else if (mods == GDK_CONTROL_MASK) debug_choose_and_start(app, tab);
        else if (mods == GDK_SHIFT_MASK) debug_stop(app);
        else if (mods == (GDK_CONTROL_MASK | GDK_SHIFT_MASK)) act(app, DEBUG_ACT_RESTART);
        else return FALSE;
        return TRUE;
    case GDK_KEY_F6:
        if (mods != 0 || s->client == NULL) return FALSE;
        pause_program(s);
        return TRUE;
    case GDK_KEY_F9:
        if (mods != 0 || tab == NULL) return FALSE;
        debug_toggle_breakpoint(app, tab);
        return TRUE;
    case GDK_KEY_F10:
        if (mods != 0 || s->client == NULL) return FALSE;
        resume(s, "next");
        return TRUE;
    case GDK_KEY_F11:
        if (s->client == NULL) return FALSE;
        if (mods == 0) resume(s, "stepIn");
        else if (mods == GDK_SHIFT_MASK) resume(s, "stepOut");
        else return FALSE;
        return TRUE;
    default: return FALSE;
    }
}

void debug_init(AppData* app) {
    if (app == NULL || app->debug != NULL) return;
    DebugSession* s = g_new0(DebugSession, 1);
    s->app = app;
    s->breakpoints = g_ptr_array_new_with_free_func(breakpoint_free);
    gchar* file = config_file("debug.ini");
    s->configs = debug_config_store_new(file);
    g_free(file);
    debug_config_view_set_store(s->configs);
    app->debug = s;
    diff_gutter_set_mark_funcs(gutter_marks, on_gutter_click, s);
    DebugTabActions a = { act, select_frame, fetch, evaluate };
    debug_tab_set_actions(&a);
}

void debug_free(AppData* app) {
    DebugSession* s = session_of(app);
    if (s == NULL) return;
    diff_gutter_set_mark_funcs(NULL, NULL, NULL);
    if (s->client != NULL) {
        dap_client_free(s->client); /* closes its input: the adapter ends */
        s->client = NULL;
    }
    if (s->stop_timeout != 0) g_source_remove(s->stop_timeout);
    if (s->cur_buffer != NULL) g_object_remove_weak_pointer(G_OBJECT(s->cur_buffer), (gpointer*)&s->cur_buffer);
    if (s->frames != NULL) g_ptr_array_unref(s->frames);
    g_ptr_array_unref(s->breakpoints);
    debug_config_view_set_store(NULL); /* its changes written */
    debug_config_store_free(s->configs);
    g_strfreev(s->pending_argv);
    g_free(s->pending_name);
    g_free(s->pending_root);
    g_strfreev(s->adapter_argv);
    g_free(s->adapter_name);
    g_free(s->cwd);
    g_free(s->launch_args);
    g_free(s->program);
    g_free(s);
    app->debug = NULL;
}
