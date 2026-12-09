/* Differential test of code_workspace_symbols: the C of HEAD (c_ prefix) and
 * the Rust port, side by side on the same random sequences.
 *
 * A project of a few source files in a temporary folder; the language
 * server is a fake (code_intel_workspace_symbols() wrapped: no server, a
 * server answering at once, or one answering at a later step, possibly
 * with nothing so the index searches, even a cancelled request);
 * code_intel_cancel(),
 * code_intel_server_label() and code_nav_jump() are recorded. Steps: open
 * the picker (with a tab or none), type a query (the debounce waited
 * for), keys of the entry (Up / Down / pages, Alt+K, Escape...), Enter,
 * activate a row, choose a kind, the pending server answer, responses.
 * State: the dialog's widgets, the rows and the selection, the kind, the
 * events of the fakes.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=code_intel_workspace_symbols
 *   -Wl,--wrap=code_intel_cancel -Wl,--wrap=code_intel_server_label
 *   -Wl,--wrap=code_nav_jump"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "code/code_workspace_symbols.h"
#include "code/code_intel.h"
#include "code/lsp_protocol.h"
#include "widgets/dialog.h"
#include "gtk_side.h"
#include <glib/gstdio.h>

void c_code_workspace_symbols_show(AppData* app, EditorTab* tab, CodeNavMessageFunc message);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static gint server_mode; /* 0 none, 1 at once, 2 later */
static CodeIntelSymbolsFunc pending_func;
static gpointer pending_data;
static gchar* pending_query;
static gint64 next_id;

static const gchar* const NAMES[] = {"main", "Main", "parse_args", "PARSE", "x", "do<b>it", "a&b", "init",
                                     "initialize", "MAX_LEN", "Node", "node_free", "étoile"};
static const gchar* const DETAILS[] = {NULL, "int (int, char**)", "", "struct", "<T>"};
static const gchar* const CONTAINERS[] = {NULL, NULL, "Node", "ns::inner"};
static const gchar* const PATHS[] = {NULL, "/ws/src/a.c", "/ws/src/b.c", "/elsewhere/c.c"};

/* A server's answer: symbols, or NULL (it failed) */
static GPtrArray* server_symbols(void) {
    if (gtk_side_pick(5) == 0) return NULL;
    GPtrArray* out = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_symbol_free);
    gint n = gtk_side_pick(gtk_side_pick(4) == 0 ? 260 : 20);
    for (gint i = 0; i < n; i++) {
        LspSymbol* s = g_new0(LspSymbol, 1);
        s->name = g_strdup(GTK_SIDE_SOME(NAMES));
        s->detail = g_strdup(GTK_SIDE_SOME(DETAILS));
        s->container = g_strdup(GTK_SIDE_SOME(CONTAINERS));
        s->path = g_strdup(GTK_SIDE_SOME(PATHS));
        s->kind = gtk_side_pick(CODE_SYM_N_KINDS + 1) - (gtk_side_pick(20) == 0 ? 1 : 0);
        s->line = gtk_side_pick(500);
        s->column = gtk_side_pick(30);
        g_ptr_array_add(out, s);
    }
    return out;
}

gint64 __wrap_code_intel_workspace_symbols(AppData* app, EditorTab* tab, const gchar* query,
                                           CodeIntelSymbolsFunc func, gpointer data);
gint64 __wrap_code_intel_workspace_symbols(AppData* app, EditorTab* tab, const gchar* query,
                                           CodeIntelSymbolsFunc func, gpointer data) {
    g_string_append_printf(events, "[ws '%s' mode %d]", query, server_mode);
    if (server_mode == 0) return 0;
    if (server_mode == 1) {
        GPtrArray* syms = server_symbols();
        func(app, tab, syms, data);
        if (syms != NULL) g_ptr_array_unref(syms);
        return ++next_id;
    }
    pending_func = func;
    pending_data = data;
    g_free(pending_query);
    pending_query = g_strdup(query);
    return ++next_id;
}

void __wrap_code_intel_cancel(AppData* app, EditorTab* tab, gint64 req_id);
void __wrap_code_intel_cancel(AppData* app, EditorTab* tab, gint64 req_id) {
    (void)app;
    (void)tab;
    /* A server may answer a cancelled request all the same */
    gboolean dropped = gtk_side_pick(2) == 0;
    g_string_append_printf(events, "[cancel %s%s]", req_id == next_id ? "last" : "older", dropped ? "" : " kept");
    if (dropped) pending_func = NULL;
}

static const gchar* server_label;
gchar* __wrap_code_intel_server_label(AppData* app, EditorTab* tab);
gchar* __wrap_code_intel_server_label(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
    return g_strdup(server_label);
}

EditorTab* __wrap_code_nav_jump(AppData* app, EditorTab* from, const gchar* path, gint line, gint index);
EditorTab* __wrap_code_nav_jump(AppData* app, EditorTab* from, const gchar* path, gint line, gint index) {
    (void)app;
    g_string_append_printf(events, "[jump from %s to %s:%d:%d]", from != NULL ? from->name : "(null)", path, line,
                           index);
    return from;
}

static void on_message(EditorTab* tab, const gchar* message) {
    g_string_append_printf(events, "[message %s: %s]", tab != NULL ? tab->name : "(null)", message);
}

typedef struct {
    GtkWidget* win;
    AppData* app;
    EditorTab* tab;
} World;

static void drop_debug_log(void) {
    static GRegex* debug;
    if (debug == NULL) debug = g_regex_new("\\[log 128 [^\\]]*\\]", 0, 0, NULL);
    gchar* kept = g_regex_replace_literal(debug, gtk_side_log->str, -1, 0, "", 0, NULL);
    g_string_assign(gtk_side_log, kept);
    g_free(kept);
}

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (root == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    if (GTK_IS_DROP_DOWN(root)) return NULL; /* not the rows of its popover */
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_type(c, type);
        if (found != NULL) return found;
    }
    return NULL;
}

static GtkWidget* dialog_of(World* w) {
    return find_type(gtk_window_get_child(GTK_WINDOW(w->win)), APP_TYPE_DIALOG);
}

/* The project folder in the state: the same on both sides */
static gchar* project;

static gchar* state_of(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    GtkWidget* d = dialog_of(w);
    g_string_append_printf(s, "open %d pending %d events %s\n", app_dialog_is_open(GTK_WINDOW(w->win)),
                           pending_func != NULL, events->str);
    if (d != NULL) {
        gchar* dump = widget_dump(d);
        g_string_append(s, dump);
        g_free(dump);
        GtkWidget* list = find_type(d, GTK_TYPE_LIST_VIEW);
        GtkSelectionModel* m = list != NULL ? gtk_list_view_get_model(GTK_LIST_VIEW(list)) : NULL;
        if (m != NULL) {
            g_string_append_printf(s, "rows %u selected %u\n", g_list_model_get_n_items(G_LIST_MODEL(m)),
                                   gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(m)));
        }
        GtkWidget* drop = find_type(d, GTK_TYPE_DROP_DOWN);
        if (drop != NULL) g_string_append_printf(s, "kind %u\n", gtk_drop_down_get_selected(GTK_DROP_DOWN(drop)));
    }
    gchar* out = g_string_free(s, FALSE);
    /* The temporary folder differs from run to run: one name */
    GRegex* re = g_regex_new(g_regex_escape_string(project, -1), 0, 0, NULL);
    gchar* fixed = g_regex_replace_literal(re, out, -1, 0, "<project>", 0, NULL);
    g_regex_unref(re);
    g_free(out);
    return fixed;
}

static gboolean key(GtkWidget* entry, guint keyval, GdkModifierType mods) {
    GListModel* list = gtk_widget_observe_controllers(entry);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) && gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE) {
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
            g_object_unref(c);
            break;
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return handled;
}

/* A small C project: symbols of every kind the scanner finds */
static void make_project(void) {
    project = g_dir_make_tmp("ws-symbols-XXXXXX", NULL);
    gchar* git = g_build_filename(project, ".git", NULL);
    g_mkdir(git, 0755);
    g_free(git);
    gchar* src = g_build_filename(project, "src", NULL);
    g_mkdir(src, 0755);
    static const gchar* const FILES_TEXT[][2] = {
        {"main.c", "#define MAX_LEN 10\nstruct node { int value; };\nstatic int count;\n"
                   "int main(int argc, char** argv) {\n    return 0;\n}\nvoid init(void) {\n}\n"},
        {"node.c", "typedef struct Node Node;\nvoid node_free(Node* n) {\n}\nint node_count(void);\n"
                   "enum color { RED, GREEN };\nint parse_args(int n) {\n    return n;\n}\n"},
        {"node.h", "#ifndef NODE_H\n#define NODE_H\nvoid node_free(struct Node* n);\nint initialize(void);\n#endif\n"},
        {"tool.py", "class Tool:\n    def run(self):\n        pass\n\ndef main():\n    pass\n"},
    };
    for (guint i = 0; i < G_N_ELEMENTS(FILES_TEXT); i++) {
        gchar* p = g_build_filename(src, FILES_TEXT[i][0], NULL);
        g_file_set_contents(p, FILES_TEXT[i][1], -1, NULL);
        g_free(p);
    }
    g_free(src);
}

static void remove_tree(const gchar* path) {
    GDir* dir = g_dir_open(path, 0, NULL);
    if (dir != NULL) {
        const gchar* name;
        while ((name = g_dir_read_name(dir)) != NULL) {
            gchar* child = g_build_filename(path, name, NULL);
            remove_tree(child);
            g_free(child);
        }
        g_dir_close(dir);
        g_rmdir(path);
    } else {
        g_remove(path);
    }
}

static void remove_project(void) {
    remove_tree(project);
}

static const gchar* const TAB_FILES[] = {"src/main.c", "src/node.h", "src/tool.py", "README.md", NULL};
static const gchar* const QUERIES[] = {"", "", "m", "main", "MAIN", "init", "node", "zz", "é", "<", "_", "a", "N"};
static const guint KEYS[] = {GDK_KEY_k, GDK_KEY_K, GDK_KEY_Down, GDK_KEY_Up, GDK_KEY_Page_Down, GDK_KEY_Page_Up,
                             GDK_KEY_KP_Down, GDK_KEY_KP_Up, GDK_KEY_KP_Page_Down, GDK_KEY_KP_Page_Up, GDK_KEY_Escape,
                             GDK_KEY_a, GDK_KEY_Down, GDK_KEY_Page_Down};
static const gchar* const LABELS[] = {NULL, "clangd", "pyright"};

/* Until the index worker answered (the note is not "Searching…") */
static void wait_search(World* w) {
    for (gint i = 0; i < 200; i++) {
        if (pending_func != NULL) return; /* a server answer is due, at a later step */
        gtk_side_wait(w->win, 10);
        GtkWidget* d = dialog_of(w);
        if (d == NULL) return;
        gboolean searching = FALSE;
        GtkWidget* stack[256];
        gint top = 0;
        stack[top++] = d;
        while (top > 0 && !searching) {
            GtkWidget* x = stack[--top];
            if (GTK_IS_LABEL(x) && g_strcmp0(gtk_label_get_text(GTK_LABEL(x)), "Searching…") == 0) searching = TRUE;
            for (GtkWidget* c = gtk_widget_get_first_child(x); c != NULL && top < 256; c = gtk_widget_get_next_sibling(c)) {
                if (!GTK_IS_DROP_DOWN(x)) stack[top++] = c;
            }
        }
        if (!searching) return;
    }
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    make_project();
    GtkSettings* gs = gtk_settings_get_default();
    g_object_set(gs, "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = w.app = g_new0(AppData, 1);
        app->base_dir = g_strdup(project);
        EditorTab* tab = w.tab = g_new0(EditorTab, 1);
        const gchar* rel = GTK_SIDE_SOME(TAB_FILES);
        tab->path = rel != NULL ? g_build_filename(project, rel, NULL) : NULL;
        tab->name = g_strdup(rel != NULL ? rel : "scratch");
        tab->buffer = gtk_text_buffer_new(NULL);
        gtk_text_buffer_set_text(tab->buffer, gtk_side_pick(2) ? "int unsaved_symbol(void) {\n}\n" : "", -1);
        if (gtk_side_pick(6) != 0) app->editors = g_list_append(NULL, tab);
        server_mode = gtk_side_pick(5) == 0 ? 0 : 1 + gtk_side_pick(2);
        server_label = GTK_SIDE_SOME(LABELS);
        pending_func = NULL;
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 900, 700);
        gtk_window_set_child(GTK_WINDOW(w.win), app_dialog_window_overlay_new(gtk_label_new("editor")));
        app->window = GTK_WINDOW(w.win);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        GString* s = g_string_new(NULL);
        g_string_truncate(events, 0);
        gint steps = 4 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            GtkWidget* d = dialog_of(&w);
            GtkWidget* entry = find_type(d, GTK_TYPE_SEARCH_ENTRY);
            /* An answer for a closed picker is a dangling request of the C
             * (the tab not in the editors: not cancelled): never given */
            if (d == NULL) pending_func = NULL;
            gint what = d == NULL ? 0 : gtk_side_pick(14);
            switch (what) {
            case 0: {
                gboolean with_tab = gtk_side_pick(6) != 0;
                g_string_append_printf(s, "show tab %d", with_tab);
                CALL(code_workspace_symbols_show)(app, with_tab ? tab : NULL, gtk_side_pick(4) == 0 ? NULL : on_message);
                wait_search(&w);
                break;
            }
            case 1:
            case 2: {
                const gchar* q = GTK_SIDE_SOME(QUERIES);
                g_string_append_printf(s, "query '%s'", q);
                gtk_editable_set_text(GTK_EDITABLE(entry), q);
                if (gtk_side_pick(4) == 0) { /* typed on at once: one search */
                    q = GTK_SIDE_SOME(QUERIES);
                    g_string_append_printf(s, " then '%s'", q);
                    gtk_editable_set_text(GTK_EDITABLE(entry), q);
                }
                gtk_side_wait(w.win, 450); /* the entry's search delay (150 ms) and the debounce (120 ms) */
                wait_search(&w);
                break;
            }
            case 3:
                g_string_append(s, "enter");
                g_signal_emit_by_name(entry, "activate");
                break;
            case 4:
            case 5: {
                gint times = 1 + gtk_side_pick(4);
                for (gint t = 0; t < times; t++) {
                    guint k = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                    GdkModifierType mods = 0;
                    if (gtk_side_pick(3) == 0) mods |= GDK_ALT_MASK;
                    if (gtk_side_pick(3) == 0) mods |= GDK_SHIFT_MASK;
                    if (gtk_side_pick(8) == 0) mods |= GDK_CONTROL_MASK;
                    g_string_append_printf(s, "key %s %u handled %d; ", gdk_keyval_name(k), mods, key(entry, k, mods));
                    if (dialog_of(&w) == NULL) break;
                    gtk_side_wait(w.win, 5);
                }
                wait_search(&w);
                break;
            }
            case 6: {
                GtkWidget* list = find_type(d, GTK_TYPE_LIST_VIEW);
                guint n = g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list))));
                guint at = n > 0 ? (guint)gtk_side_pick((gint)n) : 0;
                g_string_append_printf(s, "activate %u of %u", at, n);
                if (n > 0) g_signal_emit_by_name(list, "activate", at);
                break;
            }
            case 7: {
                GtkWidget* drop = find_type(d, GTK_TYPE_DROP_DOWN);
                guint row = gtk_side_pick(2) == 0 ? 0 : (guint)gtk_side_pick(13);
                g_string_append_printf(s, "kind %u", row);
                gtk_drop_down_set_selected(GTK_DROP_DOWN(drop), row);
                wait_search(&w);
                break;
            }
            case 8: {
                static const gint RESPONSES[] = {1, APP_RESPONSE_CANCEL, APP_RESPONSE_DELETE_EVENT};
                gint r = RESPONSES[gtk_side_pick(3)];
                g_string_append_printf(s, "response %d", r);
                app_dialog_response(APP_DIALOG(d), r);
                break;
            }
            case 9: {
                server_mode = gtk_side_pick(3);
                g_string_append_printf(s, "server mode %d", server_mode);
                break;
            }
            default: { /* the pending server answer */
                g_string_append_printf(s, "answer %d", pending_func != NULL);
                if (pending_func != NULL) {
                    CodeIntelSymbolsFunc f = pending_func;
                    pending_func = NULL;
                    GPtrArray* syms = server_symbols();
                    f(app, tab, syms, pending_data);
                    if (syms != NULL) g_ptr_array_unref(syms);
                    wait_search(&w);
                }
                break;
            }
            }
            gtk_side_settle(w.win);
            g_string_append_c(s, '\n');
            gchar* state = state_of(&w);
            g_string_append(s, state);
            g_free(state);
            g_string_truncate(events, 0);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            drop_debug_log();
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        app_dialog_dismiss_top(GTK_WINDOW(w.win));
        gtk_side_wait(w.win, 30);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        pending_func = NULL;
        g_list_free(app->editors);
        g_clear_object(&tab->buffer);
        g_free(tab->path);
        g_free(tab->name);
        g_free(tab);
        g_free(app->base_dir);
        g_free(app);
    }
    remove_project();
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "code_workspace_symbols", run);
}
