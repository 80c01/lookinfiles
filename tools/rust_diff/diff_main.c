/* Differential test of the entry point (src/main.c, then
 * rust/lookin/src/app/main_app.rs and main_window.rs): each side runs the
 * whole application in its own process and X server, the old C
 * (c_lookin_main) or the Rust (lookin_main), on the same fixture and
 * command line, and drives it from inside its main loop.
 *
 * The seed picks the command line: a folder, a file (the dedicated editor),
 * a note (-n), no argument (session restore), a missing path; -f, -e
 * vim|emacs, -s WxH, a first launch (no configuration folder: the Welcome
 * tab, then the folder made), welcome=true in settings.ini. Once the window
 * is up (the main loop's own dispatch), each round makes one step:
 *   - an event of the bus emitted (app_emit), its request fields set as
 *     the modules that emit it do: every event main subscribes, but QUIT;
 *   - a key through XTest: tree navigation, panel and tab keys, workspaces,
 *     help, font sizes, preferences...;
 *   - a click on the explorer (its capture gesture: focus, the preview
 *     brought back on the selected row) or in the preview text;
 *   - notify::is-active of the window (git and editor checks).
 * Dialogs opened by a step (nested main loops) are recorded and dismissed
 * by a timer. Each record: the whole window as widget_dump() text, the
 * state of AppData main wires (folders, view, sort, workspaces, panels,
 * notebooks, focus, title, fullscreen, GTK settings, program name) and the
 * render of the window (CSS and layout); after the last round, Ctrl+Q,
 * APP_EVENT_QUIT or the window closed, then lookin_main()'s return value
 * and the files it left in the configuration, data and state folders
 * (session, workspaces, notes).
 *
 * The sides run one after the other (DIFF_SERIAL): the same folders on
 * both, so that the paths the window shows are the same. What depends on
 * timing only is left out: a step settles until the window stays the same
 * (previews read or rendered in threads), the LaTeX tasks' search waited
 * for, a notice cleared after its record, tooltips and the busy notice
 * not dumped, file times of the run masked, GTK's per-frame debug logs
 * dropped and repeated messages kept once. A run still going 5 s after
 * the leave (a question dismissed) is told in the last record and ended.
 * The command line alone (exit status, help, version, errors) is
 * compared by tools/rust_diff/diff_main_cli.py, on the two binaries.
 *
 * Build and run: BUILD_DIR=... EXTRA_CFLAGS=-Dlookin_main=c_lookin_main
 *   EXTRA_OBJS="<the resource objects>" sh tools/rust_difftest.sh src/main.c
 *   <commit with main.c> tools/rust_diff/diff_main.c 0 1
 * then run <rounds> <seed> (from a folder without build/ next to it: the
 * WebKit module is not loaded). */
#include "gtk_side.h"

#include "core/app_events.h"
#include "core/app_types.h"
#include "widgets/dialog.h"

#include <sys/stat.h>
#include <unistd.h>
#include <utime.h>

int lookin_main(int argc, char** argv);
int c_lookin_main(int argc, char** argv);

static gchar* side_root;  /* this side's folder: home/, work/ */
static AppData* the_app;
static GtkWidget* the_win;
static GString* dialogs;  /* dialogs seen and dismissed since the last record */
static guint rounds_left;
static guint step_no;

static void dump_find_app(GtkWidget* w) {
    if (the_app != NULL) return;
    gpointer app = g_object_get_data(G_OBJECT(w), "app");
    if (app != NULL && GTK_IS_TEXT_VIEW(w)) {
        the_app = app;
        return;
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) dump_find_app(c);
}

static void append_ws(GString* s, AppData* app, gint i) {
    VirtualLayout* ws = &app->workspaces[i];
    g_string_append_printf(s, " ws%d[files %d preview %d term %d dedicated %d first %d orient %d frac %.2f/%.2f/%.2f page %d"
                              " base %s sel %s hidden %d view %d sort %d raw %d tagbar %d minimap %d editors %u]",
                           i, ws->files_vis, ws->preview_vis, ws->term_vis, ws->editor_dedicated, ws->editor_first,
                           ws->right_orient, ws->main_frac, ws->right_frac, ws->editor_frac, ws->notebook_page,
                           ws->base_dir ? ws->base_dir : "(null)", ws->selected_path ? ws->selected_path : "(null)",
                           ws->show_hidden, ws->sidebar_view, ws->sort_mode, ws->render_raw, ws->preview_tagbar,
                           ws->preview_minimap, g_list_length(ws->editors));
}

/* What main wired, as seen from AppData and GTK */
static gchar* app_state(void) {
    GString* s = g_string_new(NULL);
    AppData* a = the_app;
    if (a == NULL) return g_string_free(s, FALSE);
    g_string_append_printf(s, "base %s start %s view %d sort %d hidden %d dedicated %d mode %d ws %d/%d"
                              " sel-id %d nb %d enb %d term-vis %d left-vis %d viewer-vis %d editor-vis %d",
                           a->base_dir, a->start_dir, a->sidebar_view, a->sort_mode, a->show_hidden, a->editor_dedicated,
                           a->default_editor_mode, a->current_ws, a->num_workspaces, a->selection_changed_id != 0,
                           a->notebook ? gtk_notebook_get_n_pages(GTK_NOTEBOOK(a->notebook)) : -1,
                           a->editor_notebook ? gtk_notebook_get_n_pages(GTK_NOTEBOOK(a->editor_notebook)) : -1,
                           a->term_scroll ? gtk_widget_get_visible(a->term_scroll) : -1,
                           a->left_vbox ? gtk_widget_get_visible(a->left_vbox) : -1,
                           a->viewer_box ? gtk_widget_get_visible(a->viewer_box) : -1,
                           a->editor_box ? gtk_widget_get_visible(a->editor_box) : -1);
    for (gint i = 0; i < a->num_workspaces && i < MAX_VIRTUAL_LAYOUTS; i++) append_ws(s, a, i);
    g_string_append_printf(s, " expanded %u", a->expanded_paths ? g_hash_table_size(a->expanded_paths) : 0);
    GtkWidget* focus = the_win ? gtk_root_get_focus(GTK_ROOT(the_win)) : NULL;
    g_string_append_printf(s, " focus %s#%s", focus ? G_OBJECT_TYPE_NAME(focus) : "-",
                           focus ? gtk_widget_get_name(focus) : "-");
    if (the_win != NULL) {
        gint dw = 0, dh = 0;
        gtk_window_get_default_size(GTK_WINDOW(the_win), &dw, &dh);
        g_string_append_printf(s, " title[%s] default %dx%d fullscreen %d icon %s",
                               gtk_window_get_title(GTK_WINDOW(the_win)), dw, dh,
                               gtk_window_is_fullscreen(GTK_WINDOW(the_win)), gtk_window_get_default_icon_name());
    }
    gchar* theme = NULL;
    gboolean dark = FALSE;
    g_object_get(gtk_settings_get_default(), "gtk-theme-name", &theme, "gtk-application-prefer-dark-theme", &dark, NULL);
    g_string_append_printf(s, " gtk-theme %s dark %d env %s/%s prgname %s appname %s", theme, dark,
                           g_getenv("GTK_THEME"), g_getenv("GST_PLAY_USE_PLAYBIN3"), g_get_prgname(),
                           g_get_application_name());
    g_free(theme);
    return g_string_free(s, FALSE);
}

static gchar* untimed(gchar* text);

static void dump_rec(GString* s, GtkWidget* w, gint depth) {
    /* The tooltip GTK shows at its own time (under the pointer of a click,
     * before it goes away), and the preview's busy notice, shown only when
     * a render takes long enough (and its label kept once hidden) */
    if (g_strcmp0(G_OBJECT_TYPE_NAME(w), "GtkTooltipWindow") == 0 || gtk_widget_has_css_class(w, "preview-busy")) return;
    g_string_append_printf(s, "%*s", depth * 2, "");
    widget_dump_rec(s, w, -1);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        dump_rec(s, c, depth + 1);
    }
}

/* The window as text, but what depends on timing only */
static gchar* window_dump(void) {
    if (the_win == NULL) return g_strdup("(no window)");
    GString* s = g_string_new(NULL);
    dump_rec(s, the_win, 0);
    return g_string_free(s, FALSE);
}

static gchar* state(gpointer data) {
    (void)data;
    gchar* tree = window_dump();
    gchar* st = app_state();
    gchar* all = g_strdup_printf("%s\n%s", st, tree);
    g_free(tree);
    g_free(st);
    return untimed(all);
}

/* What depends on the time of the run, not on the code: the modification
 * time of the files the run itself wrote (configuration, notes); the
 * session bus warning, logged from GIO's worker thread at its own time, and
 * GTK's debug message of each icon drawn (as many as frames drawn) */
static gchar* untimed(gchar* text) {
    static GRegex* re;
    if (re == NULL) {
        re = g_regex_new("(Modified|Created|Accessed) [0-9]{4}-[0-9]{2}-[0-9]{2} [0-9]{2}:[0-9]{2}(:[0-9]{2})?", 0, 0, NULL);
    }
    gchar* out = g_regex_replace(re, text, -1, 0, "\\1 <time>", 0, NULL);
    g_free(text);
    return out;
}

static void drop_async_logs(void) {
    static GRegex* re;
    if (re == NULL) {
        re = g_regex_new("\\[log [0-9]+ (Unable to acquire session bus[^]]*|snapshot symbolic icon using (mask|color-matrix))\\]", 0, 0, NULL);
    }
    gchar* out = g_regex_replace_literal(re, gtk_side_log->str, -1, 0, "", 0, NULL);
    /* A message repeated once per layout or frame (GTK's assertions while
     * a list fills): kept once, as many layouts as each side's timing gives */
    static GRegex* one;
    if (one == NULL) one = g_regex_new("\\[log [0-9]+ [^]]*\\]", 0, 0, NULL);
    GHashTable* seen = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    GString* kept = g_string_new(NULL);
    GMatchInfo* m = NULL;
    gint last = 0;
    g_regex_match(one, out, 0, &m);
    while (g_match_info_matches(m)) {
        gint a = 0, b = 0;
        g_match_info_fetch_pos(m, 0, &a, &b);
        g_string_append_len(kept, out + last, a - last);
        gchar* msg = g_match_info_fetch(m, 0);
        if (g_hash_table_add(seen, msg)) g_string_append(kept, msg);
        last = b;
        g_match_info_next(m, NULL);
    }
    g_match_info_free(m);
    g_string_append(kept, out + last);
    g_hash_table_unref(seen);
    g_string_assign(gtk_side_log, kept->str);
    g_string_free(kept, TRUE);
    g_free(out);
}

static void record(const gchar* label, gboolean render) {
    drop_async_logs();
    gchar* st = state(NULL);
    gchar* pic = render && the_win ? widget_dump_render(the_win) : g_strdup("");
    gchar* text = g_strdup_printf("%s\n%s\ndialogs: %s", st, pic, dialogs->str);
    gtk_side_record(label, text);
    g_string_truncate(dialogs, 0);
    g_free(text);
    g_free(pic);
    g_free(st);
}

/* A dialog a step opened runs a nested main loop: note it, close it */
static gboolean dismiss_dialogs(gpointer data) {
    (void)data;
    if (the_app != NULL && the_win != NULL && app_dialog_is_open(GTK_WINDOW(the_win))) {
        /* Its list filled, its scroll still */
        gtk_side_settle_for(the_win, 3000);
        if (the_win == NULL || !app_dialog_is_open(GTK_WINDOW(the_win))) return G_SOURCE_CONTINUE;
        gchar* tree = untimed(window_dump());
        g_string_append_printf(dialogs, "[dialog %u: %s]", step_no, tree);
        g_free(tree);
        app_dialog_dismiss_top(GTK_WINDOW(the_win));
    }
    return G_SOURCE_CONTINUE;
}

static gboolean busy_shown(GtkWidget* w) {
    if (!gtk_widget_get_visible(w)) return FALSE;
    if (gtk_widget_has_css_class(w, "preview-busy")) return TRUE;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (busy_shown(c)) return TRUE;
    }
    return FALSE;
}

/* Still for a few frames; then, while a preview renders in its thread (the
 * busy notice shown), on until it is done (10 s at most) */
static void settle(gboolean x_input) {
    gtk_side_settle_for(the_win, x_input ? 600 : 3000);
    if (x_input) gtk_side_settle_for(the_win, 3000);
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (the_win != NULL && busy_shown(the_win) && g_get_monotonic_time() < end) gtk_side_wait(the_win, 50);
    gtk_side_settle_for(the_win, 3000);
    /* A preview read or rendered in a thread without the busy notice (shown
     * after a delay only): the window the same for 400 ms, 10 s at most */
    gchar* before = the_win != NULL ? window_dump() : NULL;
    while (before != NULL && g_get_monotonic_time() < end) {
        gtk_side_wait(the_win, 400);
        if (the_win == NULL) break;
        gchar* now = window_dump();
        gboolean same = g_strcmp0(now, before) == 0;
        g_free(before);
        before = now;
        if (same) break;
    }
    g_free(before);
}

/* The pointer out of the window (the screen's corner, below it): no hover,
 * no tooltip shown at its own time; the keys still go to the window, which
 * has the input focus */
static void pointer_away(void) {
    const gchar* away[] = {"mousemove", "1279", "1023", NULL};
    gtk_side_xdotool(the_win, away);
}

static void xdo_point(GtkWidget* w, gdouble x, gdouble y, gboolean click) {
    gint wx = 0, wy = 0;
    if (w == NULL || !gtk_widget_get_mapped(w) || !gtk_side_window_point(w, x, y, &wx, &wy)) return;
    gchar* sx = g_strdup_printf("%d", wx);
    gchar* sy = g_strdup_printf("%d", wy);
    const gchar* move[] = {"mousemove", "--window", "%w", sx, sy, NULL};
    gtk_side_xdotool(the_win, move);
    if (click) {
        const gchar* c[] = {"click", "1", NULL};
        gtk_side_xdotool(the_win, c);
    }
    pointer_away();
    g_free(sx);
    g_free(sy);
}

static void key(const gchar* k) {
    const gchar* args[] = {"key", "--clearmodifiers", k, NULL};
    gtk_side_xdotool(the_win, args);
}

static const gchar* const KEYS[] = {
    "Down", "Down", "Up", "Right", "Left", "Return", "Tab", "F6", "shift+F6", "alt+Left", "alt+Right", "ctrl+Tab",
    "ctrl+shift+Tab", "ctrl+w", "alt+2", "alt+1", "alt+plus", "alt+minus", "question", "Escape", "F1", "ctrl+equal",
    "ctrl+minus", "ctrl+0", "ctrl+comma", "alt+l", "alt+shift+Left", "alt+shift+Right", "ctrl+h", "f", "End", "Home",
    "Page_Down", "ctrl+f", "alt+r", "ctrl+shift+p",
};

static gchar* side_path(const gchar* rel) {
    return g_build_filename(side_root, "work", rel, NULL);
}

static void emit_step(gint e) {
    AppData* a = the_app;
    switch (e) {
    case APP_EVENT_PREVIEW_PATH:
        g_free(a->preview_request_path);
        a->preview_request_path = side_path(GTK_SIDE_SOME(((const gchar* const[]){"a.txt", "c.c", "notes.md", "sub", "gone"})));
        a->preview_request_line = gtk_side_pick(4) - 1;
        break;
    case APP_EVENT_EDIT_PATH:
        g_free(a->edit_request_path);
        a->edit_request_path = side_path(GTK_SIDE_SOME(((const gchar* const[]){"a.txt", "c.c", "notes.md", "gone"})));
        break;
    case APP_EVENT_ADD_BOOKMARK:
        g_free(a->bookmark_add_target);
        g_free(a->bookmark_add_name);
        a->bookmark_add_target = g_strdup(gtk_side_pick(2) ? "https://example.org/x" : "file:///tmp");
        a->bookmark_add_name = g_strdup_printf("Mark %u", step_no);
        break;
    case APP_EVENT_SAVE_WORKSPACE_BOOKMARK:
        a->session_save_ws = a->current_ws;
        break;
    case APP_EVENT_OPEN_WORKSPACE_BOOKMARK:
        g_free(a->session_open_target);
        a->session_open_target = g_strdup(gtk_side_pick(2) ? "session:none" : "x");
        break;
    case APP_EVENT_OPEN_SEARCH_BOOKMARK:
        g_free(a->deep_search_open_target);
        a->deep_search_open_target = g_strdup("search:none");
        break;
    case APP_EVENT_LATEX_SAVED:
        g_free(a->latex_saved_path);
        a->latex_saved_path = gtk_side_pick(2) ? side_path("doc.tex") : NULL;
        break;
    default:
        break;
    }
    static DeepSearchRequest req;
    static gchar* folder;
    if (e == APP_EVENT_RUN_DEEP_SEARCH) {
        if (folder == NULL) folder = side_path("");
        req.folder = folder;
        req.extensions = gtk_side_pick(2) ? "txt" : NULL;
        a->deep_search_request = &req;
    }
    guint serial = 0;
    app_notice_get(a, NULL, &serial);
    app_emit(a, (AppEvent)e);
    if (e == APP_EVENT_RUN_DEEP_SEARCH) a->deep_search_request = NULL;
    if (e == APP_EVENT_LATEX_SAVED) {
        /* The LaTeX tasks are looked for in a thread: its notice (none when
         * told already) waited for, 3 s at most */
        gint64 end = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
        guint now = serial;
        while (now == serial && the_win != NULL && g_get_monotonic_time() < end) {
            gtk_side_wait(the_win, 20);
            app_notice_get(a, NULL, &now);
        }
    }
}

static void step(void) {
    gboolean x_input = FALSE;
    gchar* label = NULL;
    switch (gtk_side_pick(6)) {
    case 0:
    case 1: {
        gint e;
        do e = gtk_side_pick(APP_EVENT_COUNT);
        while (e == APP_EVENT_QUIT);
        label = g_strdup_printf("step %u: event %d", step_no, e);
        emit_step(e);
        break;
    }
    case 2:
    case 3: {
        const gchar* k = GTK_SIDE_SOME(KEYS);
        label = g_strdup_printf("step %u: key %s", step_no, k);
        key(k);
        x_input = TRUE;
        break;
    }
    case 4: {
        gboolean tree = gtk_side_pick(3) != 0;
        GtkWidget* w = tree ? the_app->tree_view : the_app->text_view;
        gint y = 8 + 22 * gtk_side_pick(6);
        label = g_strdup_printf("step %u: click %s %d", step_no, tree ? "tree" : "text", y);
        xdo_point(w, 30, y, TRUE);
        x_input = TRUE;
        break;
    }
    default:
        label = g_strdup_printf("step %u: is-active", step_no);
        g_object_notify(G_OBJECT(the_win), "is-active");
        break;
    }
    settle(x_input);
    record(label, step_no % 5 == 0);
    g_free(label);
    /* A notice (app_notice()) goes after 8 s, a time each side reaches at
     * its own step: recorded while shown, then cleared */
    app_notice(the_app, NULL, FALSE);
}

/* Still running 5 s after the leave: a question (unsaved changes...)
 * dismissed, or the keys held by a popover. Told, then the loop ended */
static gboolean still_running;
static guint watchdog_id;

static gboolean leave_watchdog(gpointer data) {
    (void)data;
    watchdog_id = 0;
    /* the window gone: AppData freed or about to be */
    if (the_win == NULL || !g_main_loop_is_running(the_app->main_loop)) return G_SOURCE_REMOVE;
    still_running = TRUE;
    g_main_loop_quit(the_app->main_loop);
    return G_SOURCE_REMOVE;
}

static gboolean drive(gpointer data) {
    (void)data;
    if (g_main_depth() != 1) return G_SOURCE_CONTINUE; /* not the main loop's own dispatch */
    GList* tops = gtk_window_list_toplevels();
    for (GList* l = tops; l != NULL && the_app == NULL; l = l->next) {
        if (gtk_widget_get_mapped(l->data)) {
            dump_find_app(l->data);
            if (the_app != NULL) the_win = l->data;
        }
    }
    g_list_free(tops);
    if (the_app == NULL || the_app->main_loop == NULL || !g_main_loop_is_running(the_app->main_loop)) {
        the_app = NULL;
        the_win = NULL;
        return G_SOURCE_CONTINUE;
    }
    g_object_add_weak_pointer(G_OBJECT(the_win), (gpointer*)&the_win);
    gtk_side_set_state(state, NULL);
    /* The window focused: XTest keys reach it */
    const gchar* focus[] = {"windowfocus", "--sync", "%w", NULL};
    gtk_side_xdotool(the_win, focus);
    pointer_away();
    settle(TRUE);
    record("start", TRUE);
    for (step_no = 1; step_no <= rounds_left; step_no++) step();
    /* Leave: Ctrl+Q, the event of a popover, or the window closed */
    switch (gtk_side_pick(3)) {
    case 0:
        key("Escape");
        key("ctrl+q");
        break;
    case 1:
        app_emit(the_app, APP_EVENT_QUIT);
        break;
    default:
        gtk_window_close(GTK_WINDOW(the_win));
        break;
    }
    watchdog_id = g_timeout_add(5000, leave_watchdog, NULL);
    return G_SOURCE_REMOVE;
}

static void put(const gchar* rel, const gchar* text) {
    gchar* path = side_path(rel);
    gchar* dir = g_path_get_dirname(path);
    g_mkdir_with_parents(dir, 0700);
    g_file_set_contents(path, text, -1, NULL);
    struct utimbuf t = {1577880000, 1577880000}; /* 2020-01-01: the same age on both sides */
    utime(path, &t);
    g_free(dir);
    g_free(path);
}

/* The configuration files left, names and contents, sorted */
static void list_config(GString* s, const gchar* dir, const gchar* rel) {
    GDir* d = g_dir_open(dir, 0, NULL);
    if (d == NULL) return;
    GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
    const gchar* n;
    while ((n = g_dir_read_name(d)) != NULL) g_ptr_array_add(names, g_strdup(n));
    g_dir_close(d);
    g_ptr_array_sort_values(names, (GCompareFunc)g_strcmp0);
    for (guint i = 0; i < names->len; i++) {
        gchar* path = g_build_filename(dir, names->pdata[i], NULL);
        gchar* sub = g_build_filename(rel, names->pdata[i], NULL);
        if (g_file_test(path, G_FILE_TEST_IS_DIR)) {
            g_string_append_printf(s, "%s/\n", sub);
            list_config(s, path, sub);
        } else {
            gchar* text = NULL;
            gsize len = 0;
            g_file_get_contents(path, &text, &len, NULL);
            g_string_append_printf(s, "%s (%" G_GSIZE_FORMAT "): %s\n", sub, len,
                                   len < 4000 && text != NULL && g_utf8_validate(text, -1, NULL) ? text : "(binary)");
            g_free(text);
        }
        g_free(sub);
        g_free(path);
    }
    g_ptr_array_unref(names);
}

static void run(guint rounds) {
    rounds_left = rounds;
    dialogs = g_string_new(NULL);
    put("a.txt", "plain line 1\nplain line 2\n");
    put("c.c", "int main(void) {\n    return 0;\n}\n");
    put("notes.md", "# Title\n\nSome *text*.\n");
    put("doc.tex", "\\documentclass{article}\\begin{document}x\\end{document}\n");
    put("sub/d.txt", "d\n");
    put("sub/deeper/e.json", "{\"k\": [1, 2]}\n");
    gchar* work = side_path("");
    static const gchar* const DIRS[] = {"sub/deeper", "sub", ""};
    for (guint i = 0; i < G_N_ELEMENTS(DIRS); i++) {
        gchar* d = side_path(DIRS[i]);
        struct utimbuf t = {1577880000, 1577880000};
        utime(d, &t);
        g_free(d);
    }
    if (chdir(work) != 0) g_printerr("no chdir\n");

    /* The command line of this seed */
    GPtrArray* argv = g_ptr_array_new_with_free_func(g_free);
    g_ptr_array_add(argv, g_strdup("lookinfiles"));
    gint mode = gtk_side_pick(5);
    if (gtk_side_pick(4) == 0) g_ptr_array_add(argv, g_strdup("-f"));
    if (gtk_side_pick(3) == 0) {
        g_ptr_array_add(argv, g_strdup("-e"));
        g_ptr_array_add(argv, g_strdup(gtk_side_pick(2) ? "vim" : "emacs"));
    }
    g_ptr_array_add(argv, g_strdup("-s"));
    g_ptr_array_add(argv, g_strdup(GTK_SIDE_SOME(((const gchar* const[]){"1100x700", "900x640", "1280x780", "bad"}))));
    switch (mode) {
    case 0: g_ptr_array_add(argv, g_strdup(work)); break;
    case 1: g_ptr_array_add(argv, g_strdup("a.txt")); break;
    case 2:
        g_ptr_array_add(argv, g_strdup("-n"));
        g_ptr_array_add(argv, g_strdup(gtk_side_pick(2) ? "Inbox/First" : "Plan.md"));
        break;
    case 3: break; /* no argument: the last session */
    default: g_ptr_array_add(argv, g_strdup("missing/place")); break;
    }
    gboolean first_launch = gtk_side_pick(4) == 0;
    gchar* config = g_build_filename(g_get_user_config_dir(), "lookinfiles", NULL);
    if (!first_launch) {
        g_mkdir_with_parents(config, 0700);
        if (gtk_side_pick(3) == 0) {
            gchar* ini = g_build_filename(config, "settings.ini", NULL);
            g_file_set_contents(ini, "[Window]\nwelcome=true\nwidth=1000\nheight=650\n", -1, NULL);
            g_free(ini);
        }
    }
    GString* line = g_string_new(NULL);
    for (guint i = 0; i < argv->len; i++) g_string_append_printf(line, "%s ", (gchar*)argv->pdata[i]);
    gchar* label = g_strdup_printf("command line: %s first %d", line->str, first_launch);
    gtk_side_record("args", label);
    g_free(label);
    g_string_free(line, TRUE);
    g_ptr_array_add(argv, NULL);

    g_timeout_add(100, drive, NULL);
    g_timeout_add(100, dismiss_dialogs, NULL);
    gint argc = (gint)argv->len - 1;
    gint rc = gtk_side_me == 0 ? c_lookin_main(argc, (gchar**)argv->pdata) : lookin_main(argc, (gchar**)argv->pdata);
    if (watchdog_id != 0) g_source_remove(watchdog_id);
    the_win = NULL;
    GString* end = g_string_new(NULL);
    g_string_append_printf(end, "rc %d still running after the leave %d config:\n", rc, still_running);
    list_config(end, config, "");
    g_string_append(end, "data:\n");
    list_config(end, g_get_user_data_dir(), "");
    g_string_append(end, "state:\n");
    list_config(end, g_get_user_state_dir(), "");
    gchar* text = g_string_free(end, FALSE);
    gtk_side_record("end", text);
    g_free(text);
    g_free(config);
    g_free(work);
    g_ptr_array_unref(argv);
}

int main(int argc, char** argv) {
    /* As the program and the UI tests run: frozen clock and CPU chart, X11,
     * cairo, English; each side's HOME and XDG folders its own, set before
     * GTK reads them */
    g_setenv("LOOKIN_SYSMON_FROZEN", "1", TRUE);
    g_setenv("LOOKIN_CLOCK_FROZEN", "1", TRUE);
    g_setenv("GDK_BACKEND", "x11", TRUE);
    g_setenv("GSK_RENDERER", "cairo", TRUE);
    g_setenv("NO_AT_BRIDGE", "1", TRUE);
    g_setenv("LANGUAGE", "en", TRUE);
    g_setenv("GTK_THEME", "Default:dark", TRUE);
    const gchar* side = g_getenv("DIFF_SIDE");
    const gchar* dir = g_getenv("DIFF_DIR");
    if (side != NULL) {
        /* The same paths on both sides (they show in the window): one side
         * after the other, each from an empty folder */
        side_root = g_strdup_printf("%s/m", dir != NULL ? dir : g_get_tmp_dir());
        gtk_side_remove_tree(side_root);
        static const gchar* const XDG[] = {"XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "HOME"};
        for (guint i = 0; i < G_N_ELEMENTS(XDG); i++) {
            gchar* sub = g_build_filename(side_root, "home", XDG[i], NULL);
            g_mkdir_with_parents(sub, 0700);
            g_setenv(XDG[i], sub, TRUE);
            g_free(sub);
        }
        /* The programs the run may start: xdotool and the basics, not
         * latexmk or make (a task run at its own speed) */
        gchar* bin = g_build_filename(side_root, "bin", NULL);
        g_mkdir_with_parents(bin, 0700);
        static const gchar* const TOOLS[] = {"xdotool", "sh", "rm", "git", "cat", "ls"};
        for (guint i = 0; i < G_N_ELEMENTS(TOOLS); i++) {
            gchar* from = g_find_program_in_path(TOOLS[i]);
            gchar* to = g_build_filename(bin, TOOLS[i], NULL);
            if (from != NULL && symlink(from, to) != 0) g_printerr("no link to %s\n", from);
            g_free(to);
            g_free(from);
        }
        g_setenv("PATH", bin, TRUE);
        g_free(bin);
        gchar* gtkdir = g_build_filename(side_root, "home", "XDG_CONFIG_HOME", "gtk-4.0", NULL);
        g_mkdir_with_parents(gtkdir, 0700);
        gchar* ini = g_build_filename(gtkdir, "settings.ini", NULL);
        g_file_set_contents(ini, "[Settings]\ngtk-cursor-blink=false\ngtk-enable-animations=false\n", -1, NULL);
        g_free(ini);
        g_free(gtkdir);
    } else {
        g_setenv("DIFF_SERIAL", "1", TRUE);
    }
    return gtk_side_main(argc, argv, "main", run);
}
