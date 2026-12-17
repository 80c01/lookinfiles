/* Differential test of terminal (tools/rust_difftest.sh
 * src/terminal/terminal.c), on the frame of gtk_side.h.
 *
 * Each side: a window with the preview notebook (app->notebook, a text view
 * as its first page) beside the terminal panel (app->term_scroll),
 * terminal_init() and two or three workspaces; its own work folder "w"
 * (the shells start there); SHELL a fake shell that sets the terminal title
 * to "in <folder>", logs the lines it reads (typed or pasted) and exits
 * with N on "exit N"; a fake "ssh" first in PATH that logs its arguments
 * and exits 255 or 0 on "x"; a remote machine "m1" in the remote store
 * (LOOKINFILES_SSH_LIBSSH=0: plain ssh). Tabs are dragged with the
 * notebooks' own drag (LOOKIN_INTERNAL_TAB_DRAG=1), its gesture's signals
 * emitted. Each terminal gets a number when first seen. Only terminal's
 * functions are called: term_layout (Rust on both sides) would reach the
 * Rust terminal from the C side.
 *
 * Random steps: terminal_open() (tab or row, a folder or NULL, the remote
 * machine active at times), terminal_open_command() (a program exiting 0
 * or 3, one that waits, a missing one, NULL), terminal_open_typed() (a
 * line, "exit N", text without Enter, NULL), terminal_open_remote() (m1,
 * an unknown id, NULL); term_spawn_pane(); terminal_add_tab() into a
 * terminal notebook or the preview notebook; terminal_move_tab() between
 * them; a line typed into a shell ("exit N" closes it); focus put on a
 * terminal, a tab switched; terminal_step_tab(); keys on the focused
 * terminal through XTest (Ctrl+Shift+V pastes the clipboard set before,
 * Ctrl+Shift+C, Enter / Escape / Ctrl+D / Ctrl+W / Ctrl+Q / a letter on a
 * failed terminal kept open); a tab dragged to another terminal notebook,
 * its middle or an edge (a split), its own; the + of a pane clicked;
 * terminal_forget(); the workspace switched (hidden / shown, its preview
 * terminal tabs kept and given back), a new one, the last one removed (the
 * first one shown if it was the shown one); terminal_refresh_theme(); the
 * preview hidden / shown; the window resized. Each step waits until the
 * terminals made have started (their title shown) or failed, typed lines
 * reached the log and exited shells are closed.
 * Compared after each step: each workspace's pane tree (splits, notebooks,
 * their terminals in order with label, tooltip, detachable / reorderable,
 * the current page), the preview notebook's pages, the panel's visibility,
 * the focus, terminal_last_focused(), term_visible_panes(), term_all_panes()
 * and term_current_box(), terminal_workspace_box() and
 * terminal_workspace_preview_tab_count() of each workspace, the events
 * emitted (CHROME_CHANGED, LAYOUT_CHANGED, LAYOUT_REBUILT, STATUS_CHANGED),
 * the notice, the shell and ssh logs, the failed terminals' text, the
 * terminals alive, the messages logged (but GTK's that depend on when a
 * frame comes).
 *
 * Build: EXTRA_CFLAGS with the private functions renamed (term_current_box,
 * term_all_panes, term_notebook_of, term_notebook_add, term_notebook_new,
 * term_new_pane)
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "terminal/terminal_private.h"
#include "core/app_events.h"
#include "explorer/remote_store.h"
#include "gtk_side.h"
#include <vte/vte.h>

void c_terminal_init(AppData* app, GtkWidget* panel);
void c_terminal_free(AppData* app);
void c_terminal_workspace_init(AppData* app, VirtualLayout* ws);
GtkWidget* c_terminal_workspace_box(const VirtualLayout* ws);
guint c_terminal_workspace_preview_tab_count(const VirtualLayout* ws);
GtkWidget* c_terminal_last_focused(AppData* app);
void c_terminal_forget(AppData* app, GtkWidget* vte);
void c_term_spawn_pane(AppData* app, gboolean new_row);
GPtrArray* c_term_visible_panes(AppData* app);
gboolean c_terminal_step_tab(AppData* app, gint step);
void c_terminal_workspace_hidden(AppData* app, VirtualLayout* ws);
void c_terminal_workspace_shown(AppData* app, VirtualLayout* ws);
void c_terminal_workspace_removed(AppData* app, VirtualLayout* ws);
GtkWidget* c_terminal_add_tab(AppData* app, GtkNotebook* nb);
void c_terminal_move_tab(GtkWidget* vte, GtkNotebook* nb);
void c_terminal_refresh_theme(void);
void c_terminal_open(AppData* app, gboolean new_row, const gchar* cwd);
void c_terminal_open_command(AppData* app, const gchar* const* argv, const gchar* cwd);
void c_terminal_open_remote(AppData* app, const gchar* machine_id);
void c_terminal_open_typed(AppData* app, const gchar* text);
GtkWidget* c_term_current_box(AppData* app);
GPtrArray* c_term_all_panes(AppData* app);
GtkNotebook* c_term_notebook_of(GtkWidget* vte);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static AppData* app;
static GtkWidget* win;
static GtkWidget* preview_view;
static GString* events;
static GPtrArray* alive; /* every terminal seen (weak) */
static gint next_id;
static gchar* work;     /* the side's folder, with "/" */
static gchar* home_dir; /* work + "w": the shells' folder */
static gchar* shell_log;
static gchar* ssh_log;
static guint last_notice;

static void on_finalized(gpointer data, GObject* where) {
    (void)data;
    g_ptr_array_remove(alive, where);
}

static gint id_of(GtkWidget* vte) {
    gint id = GPOINTER_TO_INT(g_object_get_data(G_OBJECT(vte), "harness-id"));
    if (id == 0) {
        id = ++next_id;
        g_object_set_data(G_OBJECT(vte), "harness-id", GINT_TO_POINTER(id));
        g_ptr_array_add(alive, vte);
        g_object_weak_ref(G_OBJECT(vte), on_finalized, NULL);
    }
    return id;
}

static gchar* plain(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    gchar** parts = g_strsplit(text, work, -1);
    gchar* out = g_strjoinv("W/", parts);
    g_strfreev(parts);
    return out;
}

static void on_chrome(AppData* a) {
    (void)a;
    g_string_append(events, "[chrome]");
}
static void on_layout_changed(AppData* a) {
    (void)a;
    g_string_append(events, "[layout]");
}
static void on_rebuilt(AppData* a) {
    (void)a;
    g_string_append(events, "[rebuilt]");
}
static void on_status(AppData* a) {
    guint serial = 0;
    const gchar* notice = app_notice_get(a, NULL, &serial);
    if (serial != last_notice) {
        gchar* p = plain(notice);
        g_string_append_printf(events, "[notice %s]", p);
        g_free(p);
        last_notice = serial;
    } else {
        g_string_append(events, "[status]");
    }
}

static gboolean is_terminal(GtkWidget* w) {
    return w != NULL && VTE_IS_TERMINAL(w);
}

static void dump_tab(GtkNotebook* nb, GtkWidget* page, GString* s) {
    GtkWidget* label = gtk_notebook_get_tab_label(nb, page);
    if (!is_terminal(page)) {
        g_string_append_printf(s, " %s", G_OBJECT_TYPE_NAME(page));
        return;
    }
    const gchar* tip = label != NULL ? gtk_widget_get_tooltip_text(label) : NULL;
    g_string_append_printf(s, " %d%s%s'%s'/'%s'", id_of(page), gtk_notebook_get_tab_detachable(nb, page) ? "d" : "",
                           gtk_notebook_get_tab_reorderable(nb, page) ? "r" : "",
                           GTK_IS_LABEL(label) ? gtk_label_get_text(GTK_LABEL(label)) : "?", tip != NULL ? tip : "");
    if (g_object_get_data(G_OBJECT(page), "lookin-term-exited") != NULL) g_string_append(s, "x");
}

static void dump(GtkWidget* w, GString* s) {
    if (w == NULL) {
        g_string_append(s, "-");
        return;
    }
    if (GTK_IS_NOTEBOOK(w)) {
        GtkNotebook* nb = GTK_NOTEBOOK(w);
        GtkWidget* action = gtk_notebook_get_action_widget(nb, GTK_PACK_END);
        g_string_append_printf(s, "nb[%s%s%s cur %d:", gtk_widget_get_name(w),
                               gtk_notebook_get_group_name(nb) != NULL ? gtk_notebook_get_group_name(nb) : "",
                               action != NULL ? "+" : "", gtk_notebook_get_current_page(nb));
        for (gint p = 0; p < gtk_notebook_get_n_pages(nb); p++) dump_tab(nb, gtk_notebook_get_nth_page(nb, p), s);
        g_string_append(s, "]");
        return;
    }
    if (GTK_IS_PANED(w)) {
        g_string_append_printf(s, "%s(",
                               gtk_orientable_get_orientation(GTK_ORIENTABLE(w)) == GTK_ORIENTATION_VERTICAL ? "V" : "H");
        dump(gtk_paned_get_start_child(GTK_PANED(w)), s);
        g_string_append(s, ",");
        dump(gtk_paned_get_end_child(GTK_PANED(w)), s);
        g_string_append(s, ")");
        return;
    }
    if (GTK_IS_BOX(w)) {
        g_string_append(s, "box{");
        for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
            dump(c, s);
            g_string_append(s, ";");
        }
        g_string_append(s, "}");
        return;
    }
    g_string_append(s, G_OBJECT_TYPE_NAME(w));
}

static void ids(GPtrArray* a, GString* s) {
    for (guint i = 0; a != NULL && i < a->len; i++) g_string_append_printf(s, " %d", id_of(g_ptr_array_index(a, i)));
}

static void id_or(GtkWidget* w, GString* s) {
    if (w == NULL) {
        g_string_append(s, " 0");
    } else if (!g_ptr_array_find(alive, w, NULL)) {
        g_string_append(s, " gone");
    } else {
        g_string_append_printf(s, " %d", id_of(w));
    }
}

static gchar* file_text(const gchar* path) {
    gchar* text = NULL;
    g_file_get_contents(path, &text, NULL, NULL);
    gchar* p = plain(text != NULL ? text : "");
    g_free(text);
    g_strdelimit(p, "\n", '|');
    return p;
}

/* GTK's messages that depend on when a frame comes: its warning about an
 * empty notebook's tab bar (GtkGizmo min height -3), its debug note on
 * symbolic icons drawn: left out */
static void drop_frame_messages(void) {
    static const gchar* const NOISE[] = {"[log 16 GtkGizmo", "[log 128 snapshot symbolic icon"};
    for (guint i = 0; i < G_N_ELEMENTS(NOISE); i++) {
        for (;;) {
            gchar* at = strstr(gtk_side_log->str, NOISE[i]);
            if (at == NULL) break;
            gchar* end = strchr(at, ']');
            gsize from = (gsize)(at - gtk_side_log->str);
            g_string_erase(gtk_side_log, (gssize)from, end != NULL ? (gssize)(end + 1 - at) : -1);
        }
    }
}

static void state(GString* s) {
    drop_frame_messages();
    for (gint w = 0; w < app->num_workspaces; w++) {
        g_string_append_printf(s, "\nws%d%s n%u ", w, w == app->current_ws ? "*" : "",
                               CALL(terminal_workspace_preview_tab_count)(&app->workspaces[w]));
        GtkWidget* box = CALL(terminal_workspace_box)(&app->workspaces[w]);
        dump(box, s);
        if (w == app->current_ws && box != CALL(term_current_box)(app)) g_string_append(s, " (not current box)");
    }
    g_string_append_printf(s, "\npreview %d ", gtk_widget_get_visible(app->viewer_box));
    dump(app->notebook, s);
    g_string_append_printf(s, "\npanel %d", gtk_widget_get_visible(app->term_scroll));
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(win));
    GtkWidget* fvte = focus != NULL ? gtk_widget_get_ancestor(focus, VTE_TYPE_TERMINAL) : NULL;
    g_string_append_printf(s, " focus %s", fvte != NULL ? "" : focus == NULL ? "none" : focus == preview_view ? "preview" : G_OBJECT_TYPE_NAME(focus));
    if (fvte != NULL) id_or(fvte, s);
    g_string_append(s, " last");
    id_or(CALL(terminal_last_focused)(app), s);
    GPtrArray* vis = CALL(term_visible_panes)(app);
    g_string_append(s, " visible");
    ids(vis, s);
    g_ptr_array_unref(vis);
    GPtrArray* all = CALL(term_all_panes)(app);
    g_string_append(s, " all");
    ids(all, s);
    g_ptr_array_unref(all);
    g_string_append_printf(s, " alive %u\n%s", alive->len, events->str);
    g_string_truncate(events, 0);
    gchar* text = file_text(shell_log);
    g_string_append_printf(s, "\nshell '%s'", text);
    g_free(text);
    text = file_text(ssh_log);
    g_string_append_printf(s, " ssh '%s'", text);
    g_free(text);
    g_unlink(shell_log);
    g_unlink(ssh_log);
    /* What failed terminals show */
    for (guint i = 0; i < alive->len; i++) {
        GtkWidget* t = g_ptr_array_index(alive, i);
        if (g_object_get_data(G_OBJECT(t), "lookin-term-exited") == NULL) continue;
        gchar* shown = vte_terminal_get_text_format(VTE_TERMINAL(t), VTE_FORMAT_TEXT);
        gchar* p = plain(shown != NULL ? g_strstrip(shown) : "");
        g_strdelimit(p, "\n", '|');
        g_string_append_printf(s, "\nshows %d '%s'", id_of(t), p);
        g_free(p);
        g_free(shown);
    }
}

/* ---- Waits -------------------------------------------------------------- */

/* Terminals the harness waits for: a shell (its title comes), a command
 * (it ends: the terminal goes or fails) */
static void expect_shell(GtkWidget* vte) {
    if (vte != NULL) g_object_set_data(G_OBJECT(vte), "harness-shell", GINT_TO_POINTER(1));
}

static gboolean settled_terminal(GtkWidget* t) {
    if (g_object_get_data(G_OBJECT(t), "lookin-term-exited") != NULL) return TRUE;
    if (g_object_get_data(G_OBJECT(t), "harness-gone") != NULL) return FALSE; /* exiting: until finalized */
    if (g_object_get_data(G_OBJECT(t), "lookin-term-spawned") == NULL) return FALSE;
    if (g_object_get_data(G_OBJECT(t), "harness-shell") == NULL) return TRUE;
    VtePty* pty = vte_terminal_get_pty(VTE_TERMINAL(t));
    if (pty == NULL) return TRUE;
    /* The title the fake shell sets (VTE 0.78 or later: the tab label) */
    gsize len = 0;
    const char* title = vte_terminal_get_termprop_string_by_id(VTE_TERMINAL(t), VTE_PROPERTY_ID_XTERM_TITLE, &len);
    return title != NULL && len > 0;
}

/* Lines typed: until the shell log has want lines (written by the shells) */
static gint want_lines;

static gint cmd_kind;     /* the open_command of the step, -1 if none */
static gboolean typed_exit; /* open_typed of "exit": that shell ends */

static gint log_lines(void) {
    gchar* text = NULL;
    g_file_get_contents(shell_log, &text, NULL, NULL);
    gint n = 0;
    for (const gchar* c = text; c != NULL && *c != '\0'; c++) n += *c == '\n';
    g_free(text);
    return n;
}

/* Every terminal made settled, every shell asked to exit gone and closed,
 * the lines typed logged; at most 10 s */
static void wait_ready(void) {
    gint64 cap = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < cap) {
        gboolean ready = log_lines() >= want_lines;
        for (guint i = 0; ready && i < alive->len; i++) ready = settled_terminal(g_ptr_array_index(alive, i));
        if (ready) break;
        gtk_side_wait(NULL, 10);
    }
    gtk_side_wait(win, 40);
}

/* Every terminal now in the window, numbered (the new ones are waited for) */
static void number_all(GtkWidget* w) {
    if (w == NULL) return;
    if (is_terminal(w)) {
        id_of(w);
        return;
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) number_all(c);
}

/* ---- Picks -------------------------------------------------------------- */

static void collect(GtkWidget* w, GPtrArray* terms, GPtrArray* nbs) {
    if (w == NULL) return;
    if (GTK_IS_NOTEBOOK(w) && nbs != NULL) g_ptr_array_add(nbs, w);
    if (is_terminal(w)) {
        g_ptr_array_add(terms, w);
        return;
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) collect(c, terms, nbs);
}

/* A terminal of the window (the panel, the hidden workspaces' too, or the
 * preview notebook; shown only: mapped), NULL if none */
static GtkWidget* some_terminal_of(gboolean mapped) {
    GPtrArray* terms = g_ptr_array_new();
    collect(win, terms, NULL);
    for (guint i = terms->len; mapped && i > 0; i--) {
        if (!gtk_widget_get_mapped(g_ptr_array_index(terms, i - 1))) g_ptr_array_remove_index(terms, i - 1);
    }
    GtkWidget* t = terms->len > 0 ? g_ptr_array_index(terms, gtk_side_pick(terms->len)) : NULL;
    g_ptr_array_unref(terms);
    return t;
}

static GtkWidget* some_terminal(void) {
    return some_terminal_of(FALSE);
}

static GtkWidget* shown_terminal(void) {
    return some_terminal_of(TRUE);
}

/* A notebook of the window: a terminal one or the preview notebook */
static GtkNotebook* some_notebook(gboolean preview_too) {
    GPtrArray* terms = g_ptr_array_new();
    GPtrArray* nbs = g_ptr_array_new();
    collect(win, terms, nbs);
    if (!preview_too) g_ptr_array_remove(nbs, app->notebook);
    GtkNotebook* nb = nbs->len > 0 ? g_ptr_array_index(nbs, gtk_side_pick(nbs->len)) : NULL;
    g_ptr_array_unref(terms);
    g_ptr_array_unref(nbs);
    return nb;
}

static gboolean running_shell(GtkWidget* t) {
    return t != NULL && g_object_get_data(G_OBJECT(t), "harness-shell") != NULL &&
           g_object_get_data(G_OBJECT(t), "lookin-term-exited") == NULL &&
           g_object_get_data(G_OBJECT(t), "harness-gone") == NULL;
}

/* A line typed into t (a running shell): logged, "exit" ends it */
static void type_line(GtkWidget* t, const gchar* line) {
    gchar* text = g_strconcat(line, "\r", NULL);
    vte_terminal_feed_child(VTE_TERMINAL(t), text, -1);
    g_free(text);
    if (g_str_has_prefix(line, "exit")) g_object_set_data(G_OBJECT(t), "harness-gone", GINT_TO_POINTER(1));
    want_lines += 1;
}

static GtkGesture* drag_gesture(GtkWidget* nb) {
    GListModel* ctrls = gtk_widget_observe_controllers(nb);
    GtkGesture* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(ctrls) && found == NULL; i++) {
        GObject* c = g_list_model_get_item(ctrls, i);
        if (GTK_IS_GESTURE_DRAG(c)) found = GTK_GESTURE(c);
        g_object_unref(c);
    }
    g_object_unref(ctrls);
    return found;
}

/* The tab of child in from dragged to (fx, fy) of to (fractions; fy < 0:
 * its tab bar) and dropped, with the notebooks' own drag */
static gboolean drag(GtkWidget* from, GtkWidget* child, GtkWidget* to, gdouble fx, gdouble fy) {
    GtkGesture* g = drag_gesture(from);
    GtkWidget* tab = gtk_notebook_get_tab_label(GTK_NOTEBOOK(from), child);
    graphene_point_t start, at;
    if (g == NULL || tab == NULL ||
        !gtk_widget_compute_point(tab, from, &GRAPHENE_POINT_INIT(gtk_widget_get_width(tab) / 2.0f, gtk_widget_get_height(tab) / 2.0f),
                                  &start)) {
        return FALSE;
    }
    gfloat x = (gfloat)(fx * gtk_widget_get_width(to));
    gfloat y = fy < 0 ? 10.0f : (gfloat)(fy * gtk_widget_get_height(to));
    if (!gtk_widget_compute_point(to, from, &GRAPHENE_POINT_INIT(x, y), &at)) return FALSE;
    g_signal_emit_by_name(g, "drag-begin", (gdouble)start.x, (gdouble)start.y);
    g_signal_emit_by_name(g, "drag-update", 0.0, 2.0);
    g_signal_emit_by_name(g, "drag-update", 0.0, 150.0);
    g_signal_emit_by_name(g, "drag-update", (gdouble)(at.x - start.x), (gdouble)(at.y - start.y));
    gtk_side_wait(NULL, 20);
    g_signal_emit_by_name(g, "drag-end", (gdouble)(at.x - start.x), (gdouble)(at.y - start.y));
    return TRUE;
}

static void key(const gchar* combo) {
    const gchar* args[] = {"key", "--clearmodifiers", combo, NULL};
    gtk_side_xdotool(NULL, args);
    gtk_side_wait(win, 60);
}

/* ---- Steps -------------------------------------------------------------- */

static const gchar* some_cwd(void) {
    static const gchar* const DIRS[] = {NULL, "w", "w/sub", "missing"};
    return GTK_SIDE_SOME(DIRS);
}

static void open_step(GString* s) {
    const gchar* rel = some_cwd();
    gchar* cwd = rel != NULL ? g_strconcat(work, rel, NULL) : NULL;
    switch (gtk_side_pick(5)) {
    case 0:
    case 1: {
        gboolean row = gtk_side_pick(3) == 0;
        if (gtk_side_pick(4) == 0) {
            g_free(app->current_remote_id);
            app->current_remote_id = gtk_side_pick(2) ? g_strdup("m1") : NULL;
        }
        g_string_append_printf(s, "open %d %s remote %s", row, rel != NULL ? rel : "-",
                               app->current_remote_id != NULL ? app->current_remote_id : "-");
        CALL(terminal_open)(app, row, cwd);
        g_clear_pointer(&app->current_remote_id, g_free);
        break;
    }
    case 2: {
        static const gchar* const C0[] = {"sh", "-c", "exit 0", NULL};
        static const gchar* const C1[] = {"sh", "-c", "exit 3", NULL};
        static const gchar* const C2[] = {"sh", "-c", "echo \"cmd $PWD/\" >> \"$SHELL_LOG\"; exec sleep 600", NULL};
        static const gchar* const C3[] = {"no-such-program-here", NULL};
        static const gchar* const C4[] = {NULL};
        static const gchar* const* const CMDS[] = {C0, C1, C2, C3, C4, NULL};
        gint k = gtk_side_pick(6);
        g_string_append_printf(s, "open_command %d %s", k, rel != NULL ? rel : "-");
        cmd_kind = k;
        CALL(terminal_open_command)(app, CMDS[k], cwd);
        if (k == 2) want_lines++;
        break;
    }
    case 3: {
        static const gchar* const TEXTS[] = {"echo typed\r", "exit 2\r", "partial", NULL};
        const gchar* text = GTK_SIDE_SOME(TEXTS);
        g_string_append_printf(s, "open_typed %d", text != NULL ? (gint)strlen(text) : -1);
        CALL(terminal_open_typed)(app, text);
        if (text != NULL && strchr(text, '\r') != NULL) want_lines++;
        typed_exit = text != NULL && g_str_has_prefix(text, "exit");
        break;
    }
    default: {
        static const gchar* const IDS[] = {"m1", "m1", "nope", NULL};
        const gchar* id = GTK_SIDE_SOME(IDS);
        g_string_append_printf(s, "open_remote %s", id != NULL ? id : "-");
        CALL(terminal_open_remote)(app, id);
        break;
    }
    }
    g_free(cwd);
}

/* The new terminals of a step, numbered and told apart: a remote shell
 * (ssh ends: closed, or kept open failed), a command (exiting: closed; a
 * missing one fails), a shell (its title waited for; "exit" typed: closed) */
static void mark_new(gint before) {
    number_all(win);
    for (guint i = 0; i < alive->len; i++) {
        GtkWidget* t = g_ptr_array_index(alive, i);
        if (id_of(t) <= before) continue;
        gboolean gone = g_object_get_data(G_OBJECT(t), "lookin-term-remote") != NULL || cmd_kind == 0 ||
                        cmd_kind == 1 || typed_exit;
        if (gone) {
            g_object_set_data(G_OBJECT(t), "harness-gone", GINT_TO_POINTER(1));
        } else if (cmd_kind < 0) {
            expect_shell(t);
        }
    }
}

static void step(GString* s) {
    gint before = next_id;
    cmd_kind = -1;
    typed_exit = FALSE;
    switch (gtk_side_pick(21)) {
    case 0:
    case 1:
    case 2:
        open_step(s);
        break;
    case 3:
        if (CALL(term_current_box)(app) != NULL) {
            gboolean row = gtk_side_pick(2);
            g_string_append_printf(s, "spawn %d", row);
            CALL(term_spawn_pane)(app, row);
        }
        break;
    case 4: {
        GtkNotebook* nb = some_notebook(TRUE);
        if (nb == NULL) break;
        g_string_append_printf(s, "add_tab %s", GTK_WIDGET(nb) == app->notebook ? "preview" : "panel");
        GtkWidget* t = CALL(terminal_add_tab)(app, nb);
        g_string_append_printf(s, " -> %d", t != NULL ? id_of(t) : 0);
        break;
    }
    case 5: {
        GtkWidget* t = gtk_side_pick(8) == 0 ? NULL : some_terminal();
        GtkNotebook* nb = some_notebook(TRUE);
        g_string_append_printf(s, "move %d to %s", t != NULL ? id_of(t) : 0,
                               nb == NULL ? "-" : GTK_WIDGET(nb) == app->notebook ? "preview" : "panel");
        CALL(terminal_move_tab)(t, gtk_side_pick(8) == 0 ? NULL : nb);
        break;
    }
    case 6: {
        GtkWidget* t = some_terminal();
        if (!running_shell(t)) break;
        static const gchar* const LINES[] = {"hello", "exit 0", "exit 1", "ls"};
        const gchar* line = GTK_SIDE_SOME(LINES);
        g_string_append_printf(s, "type %d '%s'", id_of(t), line);
        type_line(t, line);
        break;
    }
    case 7: {
        GtkWidget* t = shown_terminal();
        if (t == NULL) break;
        g_string_append_printf(s, "focus %d", id_of(t));
        gtk_widget_grab_focus(t);
        break;
    }
    case 8: {
        GtkNotebook* nb = some_notebook(FALSE);
        if (nb == NULL || gtk_notebook_get_n_pages(nb) == 0) break;
        gint p = gtk_side_pick(gtk_notebook_get_n_pages(nb));
        g_string_append_printf(s, "switch to %d", id_of(gtk_notebook_get_nth_page(nb, p)));
        gtk_notebook_set_current_page(nb, p);
        break;
    }
    case 9: {
        gint by = gtk_side_pick(2) ? 1 : -1;
        GtkWidget* t = gtk_side_pick(3) ? shown_terminal() : NULL;
        if (t != NULL) gtk_widget_grab_focus(t);
        else gtk_widget_grab_focus(preview_view);
        g_string_append_printf(s, "step_tab %d from %d -> %d", by, t != NULL ? id_of(t) : 0,
                               CALL(terminal_step_tab)(app, by));
        break;
    }
    case 10: {
        GtkWidget* t = shown_terminal();
        if (t == NULL) break;
        static const gchar* const KEYS[] = {"ctrl+shift+v", "ctrl+shift+c", "Return", "Escape", "ctrl+d",
                                            "ctrl+w", "a", "ctrl+shift+w", "KP_Enter", "ctrl+shift+x"};
        const gchar* k = GTK_SIDE_SOME(KEYS);
        if (strcmp(k, "ctrl+shift+v") == 0) {
            gdk_clipboard_set_text(gtk_widget_get_clipboard(win), "pasted\n");
            gtk_side_wait(NULL, 20);
            if (running_shell(t)) want_lines++;
        }
        if (running_shell(t) && (strcmp(k, "Return") == 0 || strcmp(k, "KP_Enter") == 0)) want_lines++;
        if (running_shell(t) && strcmp(k, "ctrl+d") == 0) {
            /* End of input: the shell ends, its terminal closes */
            g_object_set_data(G_OBJECT(t), "harness-gone", GINT_TO_POINTER(1));
        }
        gtk_widget_grab_focus(t);
        gtk_side_wait(win, 20);
        g_string_append_printf(s, "key %s on %d", k, id_of(t));
        key(k);
        break;
    }
    case 11: {
        GtkWidget* t = some_terminal();
        GtkNotebook* from = t != NULL ? CALL(term_notebook_of)(t) : NULL;
        GtkNotebook* to = some_notebook(FALSE);
        if (from == NULL || to == NULL || GTK_WIDGET(from) == app->notebook) break;
        static const gdouble FX[] = {0.5, 0.03, 0.97, 0.5, 0.5, 0.5};
        static const gdouble FY[] = {0.5, 0.5, 0.5, 0.06, 0.96, -1};
        gint z = gtk_side_pick(G_N_ELEMENTS(FX));
        g_string_append_printf(s, "drag %d to %s zone %d", id_of(t), to == from ? "own" : "other", z);
        if (!drag(GTK_WIDGET(from), t, GTK_WIDGET(to), FX[z], FY[z])) g_string_append(s, " (no drag)");
        break;
    }
    case 12: {
        GtkNotebook* nb = some_notebook(FALSE);
        GtkWidget* plus = nb != NULL ? gtk_notebook_get_action_widget(nb, GTK_PACK_END) : NULL;
        if (plus == NULL) break;
        g_string_append(s, "plus");
        g_signal_emit_by_name(plus, "clicked");
        break;
    }
    case 13: {
        GtkWidget* t = some_terminal();
        g_string_append_printf(s, "forget %d", t != NULL ? id_of(t) : 0);
        CALL(terminal_forget)(app, t);
        break;
    }
    case 14:
    case 15: {
        /* (as the workspaces module does: the shown one hidden, the other shown) */
        gint w = gtk_side_pick(app->num_workspaces);
        CALL(terminal_workspace_hidden)(app, &app->workspaces[app->current_ws]);
        app->current_ws = w;
        CALL(terminal_workspace_shown)(app, &app->workspaces[w]);
        g_string_append_printf(s, "workspace %d", app->current_ws);
        break;
    }
    case 16: {
        if (app->num_workspaces <= 2 && gtk_side_pick(2) == 0) {
            /* A new workspace, not shown */
            g_string_append_printf(s, "new ws %d", app->num_workspaces);
            CALL(terminal_workspace_init)(app, &app->workspaces[app->num_workspaces]);
            app->num_workspaces++;
            break;
        }
        if (app->num_workspaces <= 1) break;
        gint last = app->num_workspaces - 1;
        g_string_append_printf(s, "remove ws %d", last);
        CALL(terminal_workspace_removed)(app, &app->workspaces[last]);
        app->num_workspaces--;
        if (app->current_ws == last) {
            /* The first one shown in its place */
            app->current_ws = 0;
            CALL(terminal_workspace_shown)(app, &app->workspaces[0]);
        }
        break;
    }
    case 17:
        g_string_append(s, "refresh_theme");
        CALL(terminal_refresh_theme)();
        break;
    case 18: {
        gint wd = 400 + gtk_side_pick(500), ht = gtk_side_pick(3) == 0 ? 120 : 300 + gtk_side_pick(400);
        gtk_window_set_default_size(GTK_WINDOW(win), wd, ht);
        g_string_append_printf(s, "size %dx%d", wd, ht);
        break;
    }
    case 19:
        /* The preview hidden or shown (the panel, closing, shows it if nothing else is) */
        gtk_widget_set_visible(app->viewer_box, !gtk_widget_get_visible(app->viewer_box));
        g_string_append_printf(s, "preview %d", gtk_widget_get_visible(app->viewer_box));
        break;
    default: {
        /* The preview's text view focused: where a closed panel's focus goes */
        g_string_append(s, "focus preview");
        gtk_widget_grab_focus(preview_view);
        break;
    }
    }
    mark_new(before);
    wait_ready();
}

static gchar* settle_state(gpointer data) {
    (void)data;
    GString* s = g_string_new(NULL);
    for (gint w = 0; w < app->num_workspaces; w++) dump(CALL(terminal_workspace_box)(&app->workspaces[w]), s);
    dump(app->notebook, s);
    /* The focus too: a tab switched gives it to its terminal at idle */
    g_string_append_printf(s, " %p", (void*)gtk_window_get_focus(GTK_WINDOW(win)));
    return g_string_free(s, FALSE);
}

static void write_script(const gchar* name, const gchar* text) {
    gchar* path = g_strconcat(work, name, NULL);
    g_file_set_contents(path, text, -1, NULL);
    g_chmod(path, 0755);
    g_free(path);
}

static void setup_files(void) {
    /* (gtk_side_dir/side<n> is the side's output file) */
    gchar* mine = g_strdup_printf("work%d", gtk_side_me);
    gchar* tmp = g_build_filename(gtk_side_dir, mine, NULL);
    work = g_strconcat(tmp, "/", NULL);
    g_free(tmp);
    g_free(mine);
    home_dir = g_strconcat(work, "w", NULL);
    gchar* sub = g_strconcat(home_dir, "/sub", NULL);
    g_mkdir_with_parents(sub, 0700);
    g_free(sub);
    gchar* bin = g_strconcat(work, "bin", NULL);
    g_mkdir_with_parents(bin, 0700);
    write_script("bin/shell",
                 "#!/bin/sh\n"
                 "printf '\\033]0;in %s\\007' \"$(basename \"$PWD\")\"\n"
                 "while IFS= read -r line; do\n"
                 "  echo \"$PWD/ $line\" >> \"$SHELL_LOG\"\n"
                 "  case \"$line\" in exit*) exit ${line#exit };; esac\n"
                 "done\n");
    write_script("bin/ssh",
                 "#!/bin/sh\n"
                 "echo \"ssh $*\" >> \"$SSH_LOG\"\n"
                 "case \"$*\" in *srv*) exit 0;; esac\n"
                 "exit 255\n");
    gchar* shell = g_strconcat(work, "bin/shell", NULL);
    setenv("SHELL", shell, 1);
    g_free(shell);
    gchar* path = g_strdup_printf("%s:%s", bin, g_getenv("PATH"));
    setenv("PATH", path, 1);
    g_free(path);
    g_free(bin);
    shell_log = g_strconcat(work, "shell.log", NULL);
    ssh_log = g_strconcat(work, "ssh.log", NULL);
    setenv("SHELL_LOG", shell_log, 1);
    setenv("SSH_LOG", ssh_log, 1);
    setenv("LOOKINFILES_SSH_LIBSSH", "0", 1);
    setenv("LOOKIN_INTERNAL_TAB_DRAG", "1", 1);
}

static void run(guint rounds) {
    setup_files();
    events = g_string_new(NULL);
    alive = g_ptr_array_new();
    for (guint r = 0; r < rounds; r++) {
        app = g_new0(AppData, 1);
        app->base_dir = g_strdup(home_dir);
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout_changed);
        app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
        last_notice = 0;
        RemoteMachine* rm = g_new0(RemoteMachine, 1);
        rm->id = g_strdup("m1");
        rm->name = g_strdup(gtk_side_pick(2) ? "Box" : "");
        rm->host = g_strdup("fakehost");
        static const gchar* const PATHS[] = {"~/a b", "/srv/x", "~", NULL};
        rm->remote_path = g_strdup(GTK_SIDE_SOME(PATHS));
        remote_machine_add(app, rm);
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 800, 500);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        app->notebook = gtk_notebook_new();
        gtk_widget_set_hexpand(app->notebook, 1);
        preview_view = gtk_text_view_new();
        app->text_view = preview_view;
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), preview_view, gtk_label_new("Preview"));
        app->viewer_box = app->notebook;
        gtk_box_append(GTK_BOX(box), app->notebook);
        app->term_scroll = gtk_scrolled_window_new();
        gtk_widget_set_hexpand(app->term_scroll, 1);
        gtk_widget_set_visible(app->term_scroll, gtk_side_pick(2));
        gtk_box_append(GTK_BOX(box), app->term_scroll);
        gtk_window_set_child(GTK_WINDOW(win), box);
        app->window = GTK_WINDOW(win);
        CALL(terminal_init)(app, app->term_scroll);
        app->num_workspaces = 2 + gtk_side_pick(2);
        for (gint w = 0; w < app->num_workspaces; w++) CALL(terminal_workspace_init)(app, &app->workspaces[w]);
        app->current_ws = 0;
        CALL(terminal_workspace_shown)(app, &app->workspaces[0]);
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_set_state(settle_state, NULL);
        want_lines = 0;
        gtk_side_wait(win, 50);
        GString* s = g_string_new(NULL);
        state(s);
        gchar* label = g_strdup_printf("round %u start", r);
        gtk_side_record(label, s->str);
        g_free(label);
        gint steps = 10 + gtk_side_pick(20);
        for (gint k = 0; k < steps; k++) {
            g_string_truncate(s, 0);
            step(s);
            state(s);
            want_lines = 0;
            label = g_strdup_printf("round %u step %d", r, k);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, 1);
        gtk_window_destroy(GTK_WINDOW(win));
        app->term_scroll = NULL; /* the panel's "close when empty" idle comes after */
        gtk_side_wait(NULL, 50);
        CALL(terminal_free)(app);
        remote_free(app);
        app_events_free(app);
        g_free(app->current_remote_id);
        g_free(app->base_dir);
        g_free(app);
        app = NULL;
        while (alive->len > 0) {
            g_object_weak_unref(g_ptr_array_index(alive, 0), on_finalized, NULL);
            g_ptr_array_remove_index(alive, 0);
        }
        next_id = 0;
        g_unlink(shell_log);
        g_unlink(ssh_log);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "terminal", run);
}
