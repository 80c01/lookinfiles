/* Differential test of status_bar (tools/rust_difftest.sh
 * src/chrome/status_bar.c), on the frame of gtk_side.h. The explorer,
 * git_utils (libgit2), git_state, preview_state, preview_location and
 * file_moves are Rust on both sides.
 *
 * One application with an explorer tree in a window over a Git repository
 * of the test (branches main, feature, origin/dev; a hidden file, a folder,
 * text, JSON, a script without extension, a big file, bookmarks, notes),
 * its explorer bar under the tree, the top-bar notice and the preview bar
 * under a notebook (update_status_bar() on APP_EVENT_STATUS_CHANGED,
 * status_bar_show_location() on APP_EVENT_PREVIEW_LOCATION, as main.c
 * wires them). Each round: the view (files, bookmarks, notes, machines),
 * the Git state of the scan (none, its root or another, changes,
 * upstream, ahead / behind), the sort mode (out of range too), the
 * notebook's page, the explorer shown or hidden, an editor tab on a file
 * or none, the preview's file (none, the selected row's, the tab's, its
 * name or none), its kind, encoding and content type, a location at the
 * preview cursor or none, a notice (with Undo or not) or none. Random
 * steps: a row selected or none; one of the round's options changed and
 * the bars updated; the branch label pressed (the popover of the
 * branches: shown, or closed when shown), a branch of it clicked (the
 * checkout in a thread waited for), Ctrl+Q or another key in it; the sort
 * label pressed; Undo clicked after a rename; a notice; the explorer
 * hidden or shown. Compared after each step: the three bars' widget trees
 * (texts, tooltips, shown, the popover and its rows), the repository's
 * HEAD, the sort mode, the notice, the events; HOME masked. Then the
 * notice's 8-second timeout waited for once, and status_bar_free().
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "chrome/status_bar.h"
#include "core/app_events.h"
#include "core/app_paths.h"
#include "core/file_types.h"
#include "explorer/bookmarks.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "explorer/file_list.h"
#include "explorer/file_moves.h"
#include "explorer/remote.h"
#include "explorer/tree_nav.h"
#include "git/git_state.h"
#include "notes/notes.h"
#include "preview/preview_doc.h"
#include "preview/preview_location.h"
#include "preview/preview_state.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

#include <glib/gstdio.h>
#include <utime.h>

GtkWidget* c_create_explorer_bar(AppData* app);
GtkWidget* c_create_topbar_notice(AppData* app);
GtkWidget* c_create_preview_bar(AppData* app);
void c_update_status_bar(AppData* app);
void c_status_bar_free(AppData* app);
void c_status_bar_show_location(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static AppData* app;
static GtkWidget* win;
static GtkWidget* explorer_bar;
static GtkWidget* notice_box;
static GtkWidget* preview_bar;
static GString* calls;
static gchar* home;
static gchar* work;
static EditorTab tab;

static gchar* masked(const gchar* text) {
    if (text == NULL) return g_strdup("(null)");
    GString* s = g_string_new(text);
    g_string_replace(s, g_getenv("XDG_CONFIG_HOME"), "$CONFIG", 0);
    g_string_replace(s, g_getenv("XDG_DATA_HOME"), "$DATA", 0);
    g_string_replace(s, home, "~", 0);
    return g_string_free(s, FALSE);
}

/* ---- the state ----------------------------------------------------------- */

static void on_event(AppData* a, const gchar* name) {
    (void)a;
    g_string_append_printf(calls, "[%s]", name);
}
static void on_status(AppData* a) {
    on_event(a, "status");
    CALL(update_status_bar)(a);
}
static void on_location(AppData* a) {
    on_event(a, "location");
    CALL(status_bar_show_location)(a);
}
/* Only a checkout's: the folder watch also emits it, when its timer fires */
static gboolean in_checkout;
static void on_git(AppData* a) {
    if (in_checkout) on_event(a, "git");
}
static void on_quit(AppData* a) { on_event(a, "quit"); }

static gchar* head_of_repo(void) {
    gchar* p = g_build_filename(work, ".git", "HEAD", NULL);
    gchar* text = NULL;
    g_file_get_contents(p, &text, NULL, NULL);
    g_free(p);
    if (text != NULL) g_strchomp(text);
    return text != NULL ? text : g_strdup("-");
}

static gchar* state(gpointer data) {
    (void)data;
    GString* s = g_string_new(NULL);
    gchar* head = head_of_repo();
    gchar* b = masked(app->base_dir);
    gchar* n = masked(app_notice_get(app, NULL, NULL));
    g_string_append_printf(s, "base %s view %d sort %d head %s notice %s", b, app->sidebar_view, app->sort_mode,
                           head, n);
    g_free(n);
    g_free(b);
    g_free(head);
    GtkWidget* parts[] = {explorer_bar, notice_box, preview_bar};
    for (guint i = 0; i < G_N_ELEMENTS(parts); i++) {
        gchar* d = masked(widget_dump(parts[i]));
        g_string_append_printf(s, "\n%s", d);
        g_free(d);
    }
    return g_string_free(s, FALSE);
}

static void record(const gchar* label, GString* r) {
    gtk_side_settle_for(win, 1500);
    gchar* s = state(NULL);
    g_string_append_printf(r, "\n%s\ncalls %s", s, calls->str);
    g_free(s);
    /* GTK's debug message of each drawing of a symbolic icon: as many as
     * frames drawn, which timing decides */
    g_string_replace(gtk_side_log, "[log 128 snapshot symbolic icon using mask]", "", 0);
    gtk_side_record(label, r->str);
    g_string_truncate(calls, 0);
}

/* ---- the options --------------------------------------------------------- */

static const gint VIEWS[] = {SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_BOOKMARKS,
                             SIDEBAR_VIEW_NOTES, SIDEBAR_VIEW_REMOTE};
static const gchar* const FILES[] = {NULL, "a.txt", "data.json", "script", "big.bin", "sub", "Pic.PNG", "gone.txt"};
static const gint KINDS[] = {FILE_KIND_TEXT, FILE_KIND_IMAGE, FILE_KIND_BINARY, FILE_KIND_MARKDOWN, FILE_KIND_PDF,
                             FILE_KIND_HTML, FILE_KIND_VIDEO};
static const gchar* const ENCODINGS[] = {NULL, "UTF-8", "ISO-8859-1"};
static const gchar* const TYPES[] = {NULL, "text/plain", "application/x-shellscript", "application/json"};

static void show_view(gint view) {
    explorer_set_view(app, view);
    if (view == SIDEBAR_VIEW_BOOKMARKS) bookmarks_refresh(app);
    else if (view == SIDEBAR_VIEW_NOTES) notes_refresh(app);
    else if (view == SIDEBAR_VIEW_REMOTE) remote_refresh(app);
}

static void spin_ms(gint ms) {
    gint64 end = g_get_monotonic_time() + ms * 1000;
    while (g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
    }
}

static void set_git(GString* r) {
    git_state_free(app->git_state);
    app->git_state = NULL;
    gint k = gtk_side_pick(4);
    if (k == 0) {
        g_string_append(r, " git none");
        return;
    }
    GHashTable* statuses = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, g_free);
    gboolean changes = gtk_side_pick(2);
    if (changes) {
        gchar* p = g_build_filename(work, "a.txt", NULL);
        g_hash_table_insert(statuses, p, g_strdup("M"));
    }
    gboolean upstream = gtk_side_pick(2);
    guint ahead = gtk_side_pick(3), behind = gtk_side_pick(3);
    gchar* root = k == 3 ? g_build_filename(home, "elsewhere", NULL) : g_strdup(work);
    app->git_state = git_state_new(statuses, root, upstream, ahead, behind);
    g_string_append_printf(r, " git %s changes %d upstream %d ahead %u behind %u", k == 3 ? "other" : "root",
                           changes, upstream, ahead, behind);
    g_free(root);
}

static void set_preview(GString* r) {
    const gchar* rel = GTK_SIDE_SOME(FILES);
    gchar* path = rel != NULL ? g_build_filename(work, rel, NULL) : NULL;
    gint w = gtk_side_pick(4);
    /* The selected row's, the tab's or one of the list */
    if (w == 1) {
        ExplorerRow* row = explorer_tree_get_selected(app->tree);
        g_free(path);
        path = row != NULL ? g_strdup(row->path) : NULL;
    } else if (w == 2) {
        g_free(path);
        path = g_strdup(tab.path);
    }
    const gchar* name = gtk_side_pick(3) == 0 ? NULL : gtk_side_pick(2) ? "shown-name" : rel;
    preview_state_set_file(app, path, name);
    gint kind = KINDS[gtk_side_pick(G_N_ELEMENTS(KINDS))];
    const gchar* enc = GTK_SIDE_SOME(ENCODINGS);
    const gchar* ct = GTK_SIDE_SOME(TYPES);
    preview_state_set_detected(app, kind, enc, ct);
    gchar* p = masked(path);
    g_string_append_printf(r, " preview %s name %s kind %d enc %s type %s", p, name != NULL ? name : "-", kind,
                           enc != NULL ? enc : "-", ct != NULL ? ct : "-");
    g_free(p);
    /* A location at the cursor of the preview, or none */
    PreviewDoc* doc = NULL;
    if (gtk_side_pick(2)) {
        doc = preview_doc_new();
        preview_doc_add_path(doc, 0, "$.a");
        preview_doc_add_path(doc, 5, "$.b[2]");
    }
    gtk_text_buffer_set_text(app->buffer, "{\"a\": 1, \"b\": [1, 2, 3]}\n", -1);
    GtkTextIter it;
    gint at = gtk_side_pick(12);
    gtk_text_buffer_get_iter_at_offset(app->buffer, &it, at);
    gtk_text_buffer_place_cursor(app->buffer, &it);
    preview_location_shown(app, doc, path);
    g_string_append_printf(r, " location %d at %d", doc != NULL, at);
    preview_doc_free(doc);
    g_free(path);
}

static void set_tab(GString* r) {
    g_list_free(app->editors);
    app->editors = NULL;
    g_free(tab.path);
    tab.path = NULL;
    const gchar* rel = GTK_SIDE_SOME(FILES);
    if (rel != NULL && gtk_side_pick(3) > 0) {
        tab.path = g_build_filename(work, rel, NULL);
        app->editors = g_list_append(NULL, &tab);
        if (gtk_side_pick(4) == 0) app->editors = g_list_prepend(app->editors, NULL);
    }
    g_string_append_printf(r, " tab %s", tab.path != NULL ? rel : "-");
}

static void set_notice(GString* r) {
    static const gchar* const NOTICES[] = {NULL, "Moved to the trash", "Renamed “x”", "Done"};
    const gchar* text = GTK_SIDE_SOME(NOTICES);
    gboolean undo = gtk_side_pick(2);
    g_string_append_printf(r, " notice %s undo %d", text != NULL ? text : "-", undo);
    app_notice(app, text, undo);
}

static void set_sort(GString* r) {
    static const gint SORTS[] = {0, 1, 2, 3, 0, -1, 4, 9};
    app->sort_mode = SORTS[gtk_side_pick(G_N_ELEMENTS(SORTS))];
    g_string_append_printf(r, " sort %d", app->sort_mode);
}

static void select_some(GString* r) {
    GPtrArray* rows = g_ptr_array_new();
    ExplorerRow* root = explorer_tree_get_root(app->tree);
    for (guint i = 0; i < explorer_row_n_children(root); i++) {
        ExplorerRow* c = explorer_row_child(root, i);
        g_ptr_array_add(rows, c);
        for (guint j = 0; explorer_tree_is_expanded(app->tree, c) && j < explorer_row_n_children(c); j++) {
            g_ptr_array_add(rows, explorer_row_child(c, j));
        }
    }
    gint k = gtk_side_pick(rows->len + 1);
    if (k < (gint)rows->len) {
        ExplorerRow* row = rows->pdata[k];
        gchar* p = masked(row->path);
        g_string_append_printf(r, " select %s %s", row->type, p);
        g_free(p);
        select_row(app, row);
        if (row->children != NULL && gtk_side_pick(2)) explorer_tree_set_expanded(app->tree, row, TRUE);
    } else {
        g_string_append(r, " unselect");
        explorer_tree_unselect_all(app->tree);
    }
    g_ptr_array_unref(rows);
}

static void update(GString* r) {
    g_string_append(r, " update");
    CALL(update_status_bar)(app);
}

static void change(GString* r) {
    switch (gtk_side_pick(9)) {
    case 0: {
        gint view = VIEWS[gtk_side_pick(G_N_ELEMENTS(VIEWS))];
        g_string_append_printf(r, " view %d", view);
        show_view(view);
        break;
    }
    case 1: set_git(r); break;
    case 2: set_sort(r); break;
    case 3:
        gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), gtk_side_pick(2));
        g_string_append_printf(r, " page %d", gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)));
        break;
    case 4: set_tab(r); break;
    case 5: set_preview(r); break;
    case 6: set_notice(r); return; /* the event updates */
    case 7:
        gtk_widget_set_visible(app->left_vbox, !gtk_widget_get_visible(app->left_vbox));
        g_string_append_printf(r, " explorer %d", gtk_widget_get_visible(app->left_vbox));
        break;
    default: {
        static const gchar* const DIRS[] = {"w", "w/sub", "w/sub/deep"};
        const gchar* rel = GTK_SIDE_SOME(DIRS);
        gchar* d = g_build_filename(home, rel, NULL);
        g_string_append_printf(r, " dir %s", rel);
        if (app->sidebar_view == SIDEBAR_VIEW_FILES) {
            reload_directory(app, d);
        } else {
            g_free(app->base_dir);
            app->base_dir = g_strdup(d);
        }
        g_free(d);
        break;
    }
    }
    update(r);
}

/* ---- the clicks ---------------------------------------------------------- */

static void press_label(GtkWidget* label) {
    GListModel* ctl = gtk_widget_observe_controllers(label);
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GObject* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_GESTURE_CLICK(c)) g_signal_emit_by_name(c, "pressed", 1, 2.0, 3.0);
        g_object_unref(c);
    }
    g_object_unref(ctl);
}

/* The n-th child of the explorer bar: branch, notice, Undo, sort */
static GtkWidget* item(gint n) {
    GtkWidget* c = gtk_widget_get_first_child(explorer_bar);
    for (gint i = 0; i < n && c != NULL; i++) c = gtk_widget_get_next_sibling(c);
    return c;
}

static GtkWidget* popover(void) {
    GtkWidget* p = widget_dump_nth(explorer_bar, GTK_TYPE_POPOVER, 0);
    return p != NULL && gtk_widget_get_visible(p) ? p : NULL;
}

static void set_time(const gchar* path);

/* The folders' times back after a step that wrote in them (a folder row
 * shows its modification date) */
static void reset_dir_times(void) {
    static const gchar* const DIRS[] = {".git", ""};
    for (guint i = 0; i < G_N_ELEMENTS(DIRS); i++) {
        gchar* d = g_build_filename(work, DIRS[i], NULL);
        struct utimbuf t = {1200000000 + i, 1200000000 + i};
        utime(d, &t);
        g_free(d);
    }
}

/* A branch checkout: its thread's result (its notice) waited for */
static void wait_checkout(guint serial) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    guint now = serial;
    in_checkout = TRUE;
    while (now == serial && g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
        app_notice_get(app, NULL, &now);
    }
    in_checkout = FALSE;
    reset_dir_times();
}

static void in_popover(GString* r) {
    GtkWidget* p = popover();
    if (p == NULL) {
        g_string_append(r, " no popover");
        return;
    }
    gint k = gtk_side_pick(4);
    if (k == 0) {
        gint n = widget_dump_count(p, GTK_TYPE_BUTTON);
        gint b = gtk_side_pick(n);
        GtkWidget* btn = widget_dump_nth(p, GTK_TYPE_BUTTON, b);
        const gchar* tip = gtk_widget_get_tooltip_text(btn);
        g_string_append_printf(r, " branch %d [%s]", b, tip != NULL ? tip : "-");
        guint serial = 0;
        app_notice_get(app, NULL, &serial);
        g_signal_emit_by_name(btn, "clicked");
        if (g_str_has_prefix(tip != NULL ? tip : "", "Switch to")) wait_checkout(serial);
        return;
    }
    static const guint KEYS[] = {GDK_KEY_q, GDK_KEY_Q, GDK_KEY_a, GDK_KEY_Escape};
    static const GdkModifierType MODS[] = {GDK_CONTROL_MASK, GDK_CONTROL_MASK | GDK_SHIFT_MASK, 0, GDK_ALT_MASK,
                                           GDK_CONTROL_MASK | GDK_ALT_MASK};
    guint key = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
    GdkModifierType mods = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
    gboolean taken = FALSE;
    GListModel* ctl = gtk_widget_observe_controllers(p);
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GObject* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) g_signal_emit_by_name(c, "key-pressed", key, 0, mods, &taken);
        g_object_unref(c);
    }
    g_object_unref(ctl);
    g_string_append_printf(r, " key %s mods %u -> %d", gdk_keyval_name(key), mods, taken);
}

static void undo_after_rename(GString* r) {
    gchar* from = g_build_filename(work, "m1.txt", NULL);
    gchar* to = g_build_filename(work, "m2.txt", NULL);
    g_unlink(to);
    g_file_set_contents(from, "m\n", -1, NULL);
    gboolean moved = file_moves_rename(app, from, to, NULL);
    app_notice(app, "Renamed", TRUE);
    g_string_append_printf(r, " renamed %d, undo clicked", moved);
    GtkWidget* undo = gtk_widget_get_visible(app->left_vbox) ? item(2) : gtk_widget_get_last_child(notice_box);
    g_signal_emit_by_name(undo, "clicked");
    g_string_append_printf(r, " %s", g_file_test(from, G_FILE_TEST_EXISTS) ? "back" : "not back");
    g_unlink(from);
    reset_dir_times();
    /* The folder watch's refresh let pass, then the listing made again
     * (else its rows depend on when the watch fired) */
    gint64 end = g_get_monotonic_time() + 400 * 1000;
    while (g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
    }
    if (app->sidebar_view == SIDEBAR_VIEW_FILES && app->base_dir != NULL) {
        gchar* dir = g_strdup(app->base_dir); /* reload_directory() replaces it */
        reload_directory(app, dir);
        g_free(dir);
    }
    g_free(from);
    g_free(to);
}

static void step(GString* r, gint what) {
    switch (what) {
    case 0: case 1: select_some(r); break;
    case 2: case 3: case 4: change(r); break;
    case 5: g_string_append(r, " branch pressed"); press_label(item(0)); break;
    case 6: in_popover(r); break;
    case 7: g_string_append(r, " sort pressed"); press_label(item(3)); break;
    case 8: undo_after_rename(r); break;
    default: set_notice(r); break;
    }
}

static void round_options(GString* r) {
    GtkWidget* p = popover();
    if (p != NULL) gtk_popover_popdown(GTK_POPOVER(p));
    show_view(SIDEBAR_VIEW_FILES);
    reload_directory(app, work);
    show_view(VIEWS[gtk_side_pick(G_N_ELEMENTS(VIEWS))]);
    g_string_append_printf(r, " view %d", app->sidebar_view);
    /* The listing's git scan let land first: its state would replace the
     * one set below */
    spin_ms(500);
    set_git(r);
    set_sort(r);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), gtk_side_pick(4) == 0);
    gtk_widget_set_visible(app->left_vbox, gtk_side_pick(4) > 0);
    select_some(r);
    set_tab(r);
    set_preview(r);
    set_notice(r);
    update(r);
}

/* ---- the files ----------------------------------------------------------- */

static void set_time(const gchar* path) {
    static time_t next = 1000000000;
    struct utimbuf t = {next, next};
    next += 100000;
    utime(path, &t);
}

static void write_file(const gchar* rel, const gchar* text, gssize len) {
    gchar* p = g_build_filename(work, rel, NULL);
    gchar* dir = g_path_get_dirname(p);
    g_mkdir_with_parents(dir, 0700);
    g_file_set_contents(p, text, len, NULL);
    set_time(p);
    g_free(dir);
    g_free(p);
}

static void git(const gchar* args) {
    gchar* cmd = g_strdup_printf("git -C '%s' -c user.name=t -c user.email=t@t -c init.defaultBranch=main %s", work,
                                 args);
    gint status = 0;
    if (!g_spawn_command_line_sync(cmd, NULL, NULL, &status, NULL) || status != 0) g_printerr("%s failed\n", cmd);
    g_free(cmd);
}

static GtkWidget* window_new(void) {
    app = g_new0(AppData, 1);
    app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    app->num_workspaces = 1;
    app->tree = explorer_tree_new();
    app->tree_view = explorer_tree_get_widget(app->tree);
    g_signal_connect(app->tree, "row-toggled", G_CALLBACK(on_tree_row_toggled), app);
    app->text_view = gtk_text_view_new();
    app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), app->text_view, gtk_label_new("Preview"));
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("two"), gtk_label_new("Two"));
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    preview_bar = CALL(create_preview_bar)(app);
    gtk_box_append(GTK_BOX(app->viewer_box), preview_bar);
    app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_widget_set_vexpand(scroll, TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), app->tree_view);
    gtk_box_append(GTK_BOX(app->left_vbox), scroll);
    explorer_bar = CALL(create_explorer_bar)(app);
    gtk_box_append(GTK_BOX(app->left_vbox), explorer_bar);
    notice_box = CALL(create_topbar_notice)(app);
    GtkWidget* outer = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(outer), notice_box);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_widget_set_vexpand(box, TRUE);
    gtk_widget_set_size_request(app->left_vbox, 300, -1);
    gtk_box_append(GTK_BOX(box), app->left_vbox);
    gtk_box_append(GTK_BOX(box), app->viewer_box);
    gtk_box_append(GTK_BOX(outer), box);
    GtkWidget* w = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w), 800, 400);
    gtk_window_set_child(GTK_WINDOW(w), app_dialog_window_overlay_new(outer));
    gtk_window_present(GTK_WINDOW(w));
    app->window = GTK_WINDOW(w);
    return w;
}

static void run(guint rounds) {
    home = g_strdup(g_get_home_dir());
    work = g_build_filename(home, "w", NULL);
    calls = g_string_new(NULL);
    tab.name = g_strdup("tab-name");
    write_file("a.txt", "text\n", -1);
    write_file("data.json", "{\"a\": 1}\n", -1);
    write_file("script", "#!/bin/sh\necho hi\n", -1);
    write_file("Pic.PNG", "\x89PNG\r\n\x1a\n", 8);
    write_file(".hidden.txt", "h\n", -1);
    write_file("sub/s.txt", "s\n", -1);
    write_file("sub/deep/d.txt", "d\n", -1);
    gchar* big = g_malloc0(123456);
    write_file("big.bin", big, 123456);
    g_free(big);
    git("init -q");
    git("add -A");
    git("commit -q -m one");
    git("branch feature");
    git("update-ref refs/remotes/origin/dev HEAD");
    static const gchar* const DIRS[] = {"sub/deep", "sub", ""};
    for (guint i = 0; i < G_N_ELEMENTS(DIRS); i++) {
        gchar* d = g_build_filename(work, DIRS[i], NULL);
        set_time(d);
        g_free(d);
    }
    gchar* cfg = app_config_dir();
    g_mkdir_with_parents(cfg, 0700);
    /* A notebook of one note dated like the files (else notes makes a
     * welcome note dated now) */
    gchar* nb = g_build_filename(cfg, "notes", "General", NULL);
    g_mkdir_with_parents(nb, 0700);
    gchar* note = g_build_filename(nb, "First.txt", NULL);
    g_file_set_contents(note, "note\n", -1, NULL);
    set_time(note);
    set_time(nb);
    g_free(note);
    g_free(nb);
    gchar* bm = g_build_filename(cfg, "bookmarks.xml", NULL);
    gchar* xml = g_strdup_printf("<bookmarks version=\"2\">\n<folder name=\"BF\" expanded=\"true\">\n"
                                 "  <bookmark name=\"BS\" target=\"%s/sub\"/>\n</folder>\n"
                                 "<bookmark name=\"BA\" target=\"%s/a.txt\"/>\n</bookmarks>\n", work, work);
    g_file_set_contents(bm, xml, -1, NULL);
    g_free(xml);
    g_free(bm);
    g_free(cfg);
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    win = window_new();
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
    app_events_subscribe(app, APP_EVENT_PREVIEW_LOCATION, on_location);
    app_events_subscribe(app, APP_EVENT_GIT_STATUS_CHANGED, on_git);
    app_events_subscribe(app, APP_EVENT_QUIT, on_quit);
    bookmarks_init(app);
    notes_init(app);
    remote_init(app);
    gtk_side_set_state(state, NULL);
    app->base_dir = g_strdup(work);
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    reload_directory(app, work);
    GString* r = g_string_new("init");
    CALL(update_status_bar)(app);
    record("init", r);
    g_string_free(r, TRUE);
    for (guint round = 0; round < rounds; round++) {
        r = g_string_new(NULL);
        g_string_append_printf(r, "round %u:", round);
        round_options(r);
        record("round", r);
        g_string_free(r, TRUE);
        gint steps = 4 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            r = g_string_new(NULL);
            /* A shown notice posted again: its 8 s timeout must not fire
             * during the rounds, which last as long as the machine decides
             * (it is checked at the end) */
            gboolean undo = FALSE;
            gchar* again = g_strdup(app_notice_get(app, &undo, NULL));
            if (again != NULL) app_notice(app, again, undo);
            g_free(again);
            gint what = gtk_side_pick(10);
            g_string_append_printf(r, "round %u step %d:", round, what);
            step(r, what);
            record("step", r);
            g_string_free(r, TRUE);
        }
    }
    GtkWidget* p = popover();
    if (p != NULL) gtk_popover_popdown(GTK_POPOVER(p));
    /* The notice's timeout */
    gtk_widget_set_visible(app->left_vbox, TRUE);
    app_notice(app, "Last notice", TRUE);
    r = g_string_new("notice shown");
    record("notice", r);
    g_string_free(r, TRUE);
    /* Still there before its 8 s, gone after them (g_timeout_add_seconds()
     * fires up to a second late) */
    gtk_side_wait(win, 7000);
    r = g_string_new("notice still shown");
    record("notice", r);
    g_string_free(r, TRUE);
    gint64 end = g_get_monotonic_time() + 4 * G_USEC_PER_SEC;
    while (app_notice_get(app, NULL, NULL) != NULL && g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
    }
    r = g_string_new("notice timed out");
    record("timeout", r);
    g_string_free(r, TRUE);
    CALL(status_bar_free)(app);
    r = g_string_new(NULL);
    g_string_append_printf(r, "freed %d", app->status_bars == NULL);
    CALL(update_status_bar)(app);
    CALL(status_bar_show_location)(app);
    record("free", r);
    g_string_free(r, TRUE);
}

int main(int argc, char** argv) {
    const gchar* side = g_getenv("DIFF_SIDE");
    static const gchar* const VARS[] = {"HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME"};
    const gchar* base = g_getenv("HOME");
    for (guint i = 0; side != NULL && base != NULL && i < G_N_ELEMENTS(VARS); i++) {
        gchar* own = g_strdup_printf("%s/%s-side%s", base, VARS[i], side);
        gtk_side_remove_tree(own);
        g_mkdir_with_parents(own, 0700);
        g_setenv(VARS[i], own, TRUE);
        g_free(own);
    }
    g_setenv("PATH", "/usr/bin:/bin", TRUE);
    g_setenv("TZ", "UTC", TRUE);
    return gtk_side_main(argc, argv, "status_bar", run);
}
