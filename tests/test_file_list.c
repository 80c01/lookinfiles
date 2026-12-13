/* Unit tests of file_list (rust/lookin/src/explorer/file_list.rs and
 * file_list_nav.rs) on a folder of the test: the rows of a listing (folders
 * first, hidden entries left out, a placeholder in a folder not read yet,
 * an empty or unreadable folder), a folder read when expanded and dropped
 * when collapsed, the listing merged when read again (the rows kept, the
 * selection too), the hidden entries and the sort order, reload and
 * navigate (a file: its folder with it selected), the parent folder and the
 * history, reveal (inside: its folders expanded; outside: its folder
 * shown), Enter on each kind of row (a video: its tab in the real editor
 * panel), the collapse / expand toggle, the other views, and the Git
 * badges (read after the listing, updated in place). The file shown it
 * forgets is seen in the real preview_state; the files opened are seen by
 * the editor's open hook. Needs a
 * display: skipped without one. */
#include "explorer/file_list.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "explorer/explorer_tree.h"
#include "explorer/tree_nav.h"
#include "preview/preview_state.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static GString* calls;
static gchar* root; /* the folder of the test */

static const gchar* rel(const gchar* path) {
    if (path == NULL) return "(null)";
    return g_str_has_prefix(path, root) ? path + strlen(root) : path;
}

/* reload_directory() forgets the file shown (the real preview_state): a
 * marker file is put in the preview, and the next event (or the calls
 * cleared) logs its loss with the folder shown then */
#define MARK "/fltest-mark"
static void note_reload(AppData* app) {
    if (preview_state_path(app) == NULL) {
        g_string_append_printf(calls, "[reload %s]", rel(app->base_dir));
        preview_state_set_file(app, MARK, "mark");
    }
}

/* The editor's open hook (a file without a tab): the file opened */
static gboolean on_open(AppData* app, const gchar* name, const gchar* path, gboolean dedicated) {
    (void)app;
    (void)dedicated;
    g_string_append_printf(calls, "[editor %s %s]", name, rel(path));
    return TRUE;
}

static void on_chrome(AppData* app) {
    note_reload(app);
    g_string_append(calls, "[chrome]");
}

static void on_status(AppData* app) {
    const gchar* n = app_notice_get(app, NULL, NULL);
    g_string_append_printf(calls, "[status %s]", n != NULL ? n : "-");
}

static void on_layout(AppData* app) {
    (void)app;
    g_string_append(calls, "[layout]");
}

static void on_rebuilt(AppData* app) {
    (void)app;
    g_string_append(calls, "[rebuilt]");
}

static AppData* app;
static ExplorerTree* tree;

static void on_selection(ExplorerTree* t, gpointer data) {
    (void)data;
    ExplorerRow* row = explorer_tree_get_selected(t);
    g_string_append_printf(calls, "[selection %s]", row != NULL ? row->label : "-");
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* The scans done (a directory listing, a level, git) */
static void settle(void) {
    spin(300);
    for (gint i = 0; i < 100 && app->dir_scan_pending; i++) spin(50);
    spin(300);
}

static gchar* at(const gchar* r) {
    return g_build_filename(root, r, NULL);
}

static void write_file(const gchar* r, const gchar* text) {
    gchar* p = at(r);
    gchar* d = g_path_get_dirname(p);
    g_mkdir_with_parents(d, 0700);
    g_file_set_contents(p, text, -1, NULL);
    g_free(d);
    g_free(p);
}

static void git(const gchar* dir, const gchar* const* args) {
    GPtrArray* argv = g_ptr_array_new();
    g_ptr_array_add(argv, "git");
    g_ptr_array_add(argv, "-c");
    g_ptr_array_add(argv, "user.name=t");
    g_ptr_array_add(argv, "-c");
    g_ptr_array_add(argv, "user.email=t@t");
    for (gint i = 0; args[i] != NULL; i++) g_ptr_array_add(argv, (gpointer)args[i]);
    g_ptr_array_add(argv, NULL);
    gchar* d = at(dir);
    g_spawn_sync(d, (gchar**)argv->pdata, NULL, G_SPAWN_SEARCH_PATH | G_SPAWN_STDOUT_TO_DEV_NULL | G_SPAWN_STDERR_TO_DEV_NULL,
                 NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(d);
    g_ptr_array_unref(argv);
}

/* The rows below parent: " name" (a folder "name/", expanded "+{...}",
 * a badge "[M]") */
static void rows_text(GString* s, ExplorerRow* parent) {
    for (guint i = 0; i < explorer_row_n_children(parent); i++) {
        ExplorerRow* c = explorer_row_child(parent, i);
        g_string_append_printf(s, " %s%s", c->label, explorer_row_is(c, "dir") ? "/" : "");
        if (c->badge != NULL && c->badge[0] != '\0') {
            gchar* plain = NULL;
            pango_parse_markup(c->badge, -1, 0, NULL, &plain, NULL, NULL);
            g_string_append_printf(s, "[%s]", plain);
            g_free(plain);
        }
        if (explorer_tree_is_expanded(tree, c)) {
            g_string_append(s, "+{");
            rows_text(s, c);
            g_string_append(s, " }");
        }
    }
}

static gchar* rows(void) {
    GString* s = g_string_new(NULL);
    rows_text(s, explorer_tree_get_root(tree));
    return g_string_free(s, FALSE);
}

/* Listings and git badges arrive asynchronously: under load (make check)
 * they may land after settle(), so poll up to 5 s before comparing */
static void assert_rows(const gchar* expected) {
    gchar* text = rows();
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (g_strcmp0(text, expected) != 0 && g_get_monotonic_time() < end) {
        spin(50);
        g_free(text);
        text = rows();
    }
    g_assert_cmpstr(text, ==, expected);
    g_free(text);
}

/* The row of path (relative to the folder of the test) */
static ExplorerRow* find_in(ExplorerRow* parent, const gchar* path) {
    for (guint i = 0; i < explorer_row_n_children(parent); i++) {
        ExplorerRow* c = explorer_row_child(parent, i);
        if (g_strcmp0(c->path, path) == 0) return c;
        ExplorerRow* r = find_in(c, path);
        if (r != NULL) return r;
    }
    return NULL;
}

static ExplorerRow* find(const gchar* r) {
    gchar* p = at(r);
    ExplorerRow* row = find_in(explorer_tree_get_root(tree), p);
    g_free(p);
    return row;
}

static const gchar* selected(void) {
    ExplorerRow* row = tree_nav_selected(app);
    return row != NULL ? rel(row->path) : "-";
}

static gint cmp_str(gconstpointer a, gconstpointer b) {
    return strcmp(*(const gchar* const*)a, *(const gchar* const*)b);
}

static gchar* expanded_text(void) {
    GPtrArray* keys = g_ptr_array_new();
    GHashTableIter it;
    gpointer k;
    g_hash_table_iter_init(&it, app->expanded_paths);
    while (g_hash_table_iter_next(&it, &k, NULL)) g_ptr_array_add(keys, (gpointer)rel(k));
    g_ptr_array_sort(keys, cmp_str);
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < keys->len; i++) {
        g_string_append_printf(s, " %s", (const gchar*)g_ptr_array_index(keys, i));
    }
    g_ptr_array_unref(keys);
    return g_string_free(s, FALSE);
}

static void assert_expanded(const gchar* expected) {
    gchar* text = expanded_text();
    g_assert_cmpstr(text, ==, expected);
    g_free(text);
}

static void on_toggled(ExplorerTree* t, ExplorerRow* row, gboolean expanded, gpointer data) {
    on_tree_row_toggled(t, row, expanded, data);
}

static void on_activated(ExplorerTree* t, ExplorerRow* row, gpointer data) {
    on_row_activated(t, row, data);
}

static void make_tree(void) {
    write_file("d/a/x.txt", "x\n");
    write_file("d/a/sub/s.c", "int s;\n");
    gchar* b = at("d/b");
    g_mkdir_with_parents(b, 0700);
    g_free(b);
    write_file("d/locked/l.txt", "l\n");
    gchar* locked = at("d/locked");
    g_chmod(locked, 0);
    g_free(locked);
    write_file("d/f.txt", "text\n");
    write_file("d/.hid.txt", "h\n");
    write_file("d/z.zip", "PK\003\004");
    static const guchar MP4[] = {0, 0, 0, 0x18, 'f', 't', 'y', 'p', 'i', 's', 'o', 'm', 0, 0, 0, 0};
    gchar* p = at("d/movie.mp4");
    g_file_set_contents(p, (const gchar*)MP4, sizeof MP4, NULL);
    g_free(p);
    static const guchar PNG[] = {0x89, 'P', 'N', 'G', '\r', '\n', 0x1a, '\n', 0, 0, 0, 0};
    p = at("d/pic.png");
    g_file_set_contents(p, (const gchar*)PNG, sizeof PNG, NULL);
    g_free(p);
    /* A repository: README changed, lib/l.c committed, new.txt untracked */
    write_file("repo/README", "readme\n");
    write_file("repo/lib/l.c", "int l;\n");
    git("repo", (const gchar* const[]){"init", "-q", NULL});
    git("repo", (const gchar* const[]){"add", "README", "lib/l.c", NULL});
    git("repo", (const gchar* const[]){"commit", "-q", "-m", "c", NULL});
    write_file("repo/README", "changed\n");
    write_file("repo/new.txt", "new\n");
}

/* The video tab shown in the editor panel (the real video_tab and
 * editor_notebooks): its name and path, read from its label (icon, name;
 * the path as tooltip) */
static gchar* video_tab_shown(void) {
    GtkWidget* nb = gtk_widget_get_first_child(app->editor_box);
    if (nb == NULL || !GTK_IS_NOTEBOOK(nb)) return g_strdup("none");
    GtkWidget* page = gtk_notebook_get_nth_page(GTK_NOTEBOOK(nb), gtk_notebook_get_current_page(GTK_NOTEBOOK(nb)));
    GtkWidget* label = gtk_notebook_get_tab_label(GTK_NOTEBOOK(nb), page);
    GtkWidget* name = gtk_widget_get_next_sibling(gtk_widget_get_first_child(label));
    return g_strdup_printf("[video %s %s] of %d", gtk_label_get_label(GTK_LABEL(name)),
                           rel(gtk_widget_get_tooltip_text(label)), gtk_notebook_get_n_pages(GTK_NOTEBOOK(nb)));
}

static void setup(const gchar* dir) {
    if (app == NULL) {
        calls = g_string_new(NULL);
        editor_set_open_hook(on_open);
        app = g_new0(AppData, 1);
        app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
        app->num_workspaces = 1;
        tree = explorer_tree_new();
        app->tree = tree;
        app->tree_view = explorer_tree_get_widget(tree);
        g_signal_connect(tree, "row-toggled", G_CALLBACK(on_toggled), app);
        g_signal_connect(tree, "row-activated", G_CALLBACK(on_activated), app);
        app->text_view = gtk_text_view_new();
        app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
        app->preview_stack = gtk_stack_new();
        gtk_stack_add_named(GTK_STACK(app->preview_stack), app->text_view, "text");
        app->notebook = gtk_notebook_new();
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), app->preview_stack, NULL);
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("x"), NULL);
        app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), app->tree_view);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_box_append(GTK_BOX(box), scroll);
        gtk_box_append(GTK_BOX(box), app->viewer_box);
        app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0); /* video tabs */
        gtk_box_append(GTK_BOX(box), app->editor_box);
        GtkWidget* win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 600, 900);
        gtk_window_set_child(GTK_WINDOW(win), box);
        gtk_window_present(GTK_WINDOW(win));
        app->window = GTK_WINDOW(win);
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
        app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
    }
    cancel_listing_scans(app);
    settle();
    g_hash_table_remove_all(app->expanded_paths);
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    app->show_hidden = FALSE;
    app->sort_mode = 0;
    g_free(app->base_dir);
    app->base_dir = at(dir); /* first: the git scan that follows reads it */
    gchar* d = at(dir);
    populate_tree(app, d, FALSE, 0);
    g_free(d);
    settle();
    app_notice(app, NULL, FALSE);
    note_reload(app);
    g_string_truncate(calls, 0);
}

static void test_listing(void) {
    if (no_display()) return;
    setup("d");
    /* Folders first, a placeholder in each; no hidden entry */
    assert_rows(" a/ b/ locked/ f.txt movie.mp4 pic.png z.zip");
    /* A folder read when expanded, kept as expanded */
    explorer_tree_set_expanded(tree, find("d/a"), TRUE);
    settle();
    assert_rows(" a/+{ sub/ x.txt } b/ locked/ f.txt movie.mp4 pic.png z.zip");
    assert_expanded(" /d/a");
    g_assert_cmpstr(calls->str, ==, "[layout]");
    /* An empty folder, an unreadable one */
    explorer_tree_set_expanded(tree, find("d/b"), TRUE);
    explorer_tree_set_expanded(tree, find("d/locked"), TRUE);
    settle();
    assert_rows(" a/+{ sub/ x.txt } b/+{   (empty) } locked/+{   (cannot read directory) } f.txt movie.mp4 pic.png"
                " z.zip");
    /* A subfolder expanded, then its parent collapsed: both forgotten, the
     * parent's rows dropped */
    explorer_tree_set_expanded(tree, find("d/a/sub"), TRUE);
    settle();
    assert_expanded(" /d/a /d/a/sub /d/b /d/locked");
    explorer_tree_set_expanded(tree, find("d/a"), FALSE);
    settle();
    assert_expanded(" /d/b /d/locked");
    g_assert_cmpuint(explorer_row_n_children(find("d/a")), ==, 1);
    g_assert_false(find("d/a")->loaded);
    /* Collapsed before its level is read: left collapsed and not read */
    explorer_tree_set_expanded(tree, find("d/a"), TRUE);
    explorer_tree_set_expanded(tree, find("d/a"), FALSE);
    settle();
    g_assert_cmpuint(explorer_row_n_children(find("d/a")), ==, 1);
    g_assert_false(find("d/a")->loaded);
    /* The collapse / expand toggle: something expanded, so all collapse;
     * every folder forgotten, one not shown too (no row collapsed then) */
    explorer_tree_set_expanded(tree, find("d/b"), FALSE);
    explorer_tree_set_expanded(tree, find("d/locked"), FALSE);
    g_hash_table_add(app->expanded_paths, at("d/gone"));
    g_assert_true(files_any_expanded(app));
    toggle_collapse_expand_files(app);
    settle();
    assert_expanded("");
    explorer_tree_set_expanded(tree, find("d/b"), TRUE);
    explorer_tree_set_expanded(tree, find("d/locked"), TRUE);
    settle();
    g_assert_true(files_any_expanded(app));
    toggle_collapse_expand_files(app);
    settle();
    g_assert_false(files_any_expanded(app));
    assert_expanded("");
    /* then every folder below the root expanded */
    toggle_collapse_expand_files(app);
    settle();
    g_assert_true(files_any_expanded(app));
    g_assert_nonnull(strstr(calls->str, "[layout]"));
    g_assert_false(files_any_expanded(NULL));
    /* An empty root folder: no "(empty)" row at the top */
    gchar* b = at("d/b");
    reload_directory(app, b);
    settle();
    g_free(b);
    assert_rows("");
}

static void test_hidden_and_sort(void) {
    if (no_display()) return;
    setup("d");
    toggle_hidden_files(app);
    settle();
    g_assert_true(app->show_hidden);
    assert_rows(" ./ a/ b/ locked/ .hid.txt f.txt movie.mp4 pic.png z.zip"); /* the folder itself too */
    g_assert_null(explorer_row_child(explorer_tree_get_root(tree), 0)->children); /* not expandable */
    g_assert_nonnull(strstr(calls->str, "[chrome]"));
    toggle_hidden_files(app);
    settle();
    assert_rows(" a/ b/ locked/ f.txt movie.mp4 pic.png z.zip");
    note_reload(app);
    g_string_truncate(calls, 0);
    gint before = app->sort_mode;
    cycle_sort_mode(app);
    settle();
    g_assert_cmpint(app->sort_mode, !=, before);
    g_assert_nonnull(strstr(calls->str, "[status"));
}

static void test_merge(void) {
    if (no_display()) return;
    setup("d");
    explorer_tree_set_expanded(tree, find("d/a"), TRUE);
    settle();
    select_row(app, find("d/f.txt"));
    ExplorerRow* kept = find("d/a/x.txt");
    ExplorerRow* folder = find("d/a");
    /* A file made: the listing merged, the rows there kept */
    write_file("d/a/y.txt", "y\n");
    write_file("d/g.txt", "g\n");
    refresh_listing(app);
    settle();
    assert_rows(" a/+{ sub/ x.txt y.txt } b/ locked/ f.txt g.txt movie.mp4 pic.png z.zip");
    g_assert_true(find("d/a/x.txt") == kept);
    g_assert_true(find("d/a") == folder);
    g_assert_cmpstr(selected(), ==, "/d/f.txt");
    /* Nothing changed: a check leaves everything */
    note_reload(app);
    g_string_truncate(calls, 0);
    check_listing(app);
    settle();
    g_assert_true(find("d/a/x.txt") == kept);
    g_assert_cmpstr(selected(), ==, "/d/f.txt");
    check_listing(NULL);
    /* Removed: their rows go */
    gchar* y = at("d/a/y.txt");
    gchar* g = at("d/g.txt");
    g_unlink(y);
    g_unlink(g);
    g_free(y);
    g_free(g);
    /* refresh_listing_with_path: that entry selected */
    gchar* x = at("d/a/x.txt");
    refresh_listing_with_path(app, x);
    settle();
    g_free(x);
    assert_rows(" a/+{ sub/ x.txt } b/ locked/ f.txt movie.mp4 pic.png z.zip");
    g_assert_cmpstr(selected(), ==, "/d/a/x.txt");
    /* Read again during a workspace switch, a file made, the entry selected
     * kept: the selection told again (the preview shows this workspace's) */
    write_file("d/n.txt", "");
    gulong id = g_signal_connect(tree, "selection-changed", G_CALLBACK(on_selection), NULL);
    note_reload(app);
    g_string_truncate(calls, 0);
    x = at("d/a/x.txt");
    app->switching_ws = TRUE;
    refresh_listing_with_path(app, x);
    app->switching_ws = FALSE;
    g_free(x);
    settle();
    gchar* n = at("d/n.txt");
    g_unlink(n);
    g_free(n);
    g_signal_handler_disconnect(tree, id);
    g_assert_cmpstr(selected(), ==, "/d/a/x.txt");
    g_assert_nonnull(strstr(calls->str, "[selection x.txt]"));
    /* Many changes at once: the level made again, the expansion kept */
    explorer_tree_set_expanded(tree, find("d/a/sub"), TRUE);
    settle();
    ExplorerRow* old = g_object_ref(find("d/f.txt"));
    for (gint i = 0; i < 70; i++) {
        gchar* n = g_strdup_printf("d/m%02d", i);
        write_file(n, "");
        g_free(n);
    }
    refresh_listing(app);
    settle();
    g_assert_nonnull(find("d/m69"));
    g_assert_true(explorer_tree_is_expanded(tree, find("d/a")));
    g_assert_true(find("d/f.txt") != old);
    g_assert_true(explorer_tree_is_expanded(tree, find("d/a/sub"))); /* below too */
    g_object_unref(old);
    for (gint i = 0; i < 70; i++) {
        gchar* n = g_strdup_printf("%s/d/m%02d", root, i);
        g_unlink(n);
        g_free(n);
    }
}

static void test_navigation(void) {
    if (no_display()) return;
    setup("d");
    gchar* a = at("d/a");
    reload_directory(app, a);
    settle();
    g_assert_cmpstr(rel(app->base_dir), ==, "/d/a");
    g_assert_true(g_str_has_prefix(calls->str, "[chrome][reload /d/a]"));
    assert_rows(" sub/ x.txt");
    g_assert_cmpstr(selected(), ==, "/d/a/sub");
    /* The folder shown, given as app->base_dir (which the reload frees):
     * read again */
    write_file("d/a/y.txt", "y\n");
    reload_directory(app, app->base_dir);
    settle();
    g_assert_cmpstr(rel(app->base_dir), ==, "/d/a");
    assert_rows(" sub/ x.txt y.txt");
    gchar* y = at("d/a/y.txt");
    g_unlink(y);
    g_free(y);
    /* Not a folder: nothing */
    gchar* missing = at("d/missing");
    reload_directory(app, missing);
    g_assert_cmpstr(rel(app->base_dir), ==, "/d/a");
    /* The parent: the folder left selected */
    go_to_parent_directory(app);
    settle();
    g_assert_cmpstr(rel(app->base_dir), ==, "/d");
    g_assert_cmpstr(selected(), ==, "/d/a");
    /* A file: its folder, it selected */
    gchar* s = at("d/a/sub/s.c");
    navigate_to_path(app, s);
    settle();
    g_assert_cmpstr(rel(app->base_dir), ==, "/d/a/sub");
    g_assert_cmpstr(selected(), ==, "/d/a/sub/s.c");
    navigate_to_path(NULL, s);
    /* The history: back to /d, its row selected then; forward again */
    go_back_directory(app);
    settle();
    g_assert_cmpstr(rel(app->base_dir), ==, "/d");
    g_assert_cmpstr(selected(), ==, "/d/a");
    go_forward_directory(app);
    settle();
    g_assert_cmpstr(rel(app->base_dir), ==, "/d/a/sub");
    app_notice(app, NULL, FALSE);
    go_forward_directory(app);
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "No later folder");
    go_history_directory(app, TRUE, 2);
    settle();
    g_assert_cmpstr(rel(app->base_dir), ==, "/d/a");
    /* back into the parent of the folder shown: the folder selected */
    go_history_directory(app, TRUE, 1);
    settle();
    g_assert_cmpstr(rel(app->base_dir), ==, "/d");
    /* A file not first in its folder: it selected */
    gchar* f = at("d/f.txt");
    navigate_to_path(app, f);
    settle();
    g_assert_cmpstr(selected(), ==, "/d/f.txt");
    g_free(f);
    /* The parent: the folder left selected, not the entry selected before */
    gchar* b = at("d/b");
    reload_directory(app, b);
    settle();
    go_to_parent_directory(app);
    settle();
    g_assert_cmpstr(selected(), ==, "/d/b");
    g_free(b);
    /* Back to a folder that is not the parent, left with nothing selected:
     * its first row, not an entry named as the folder left */
    write_file("h/a1/b/f", "");
    write_file("h/b/f", "");
    gchar* h = at("h");
    reload_directory(app, h);
    settle();
    explorer_tree_unselect_all(tree);
    gchar* hb = at("h/a1/b");
    reload_directory(app, hb);
    settle();
    go_back_directory(app);
    settle();
    g_assert_cmpstr(rel(app->base_dir), ==, "/h");
    g_assert_cmpstr(selected(), ==, "/h/a1");
    g_free(hb);
    g_free(h);
    g_free(s);
    g_free(missing);
    g_free(a);
}

static void test_reveal(void) {
    if (no_display()) return;
    setup("d");
    /* Inside: its folders expanded, it selected */
    gchar* s = at("d/a/sub/s.c");
    reveal_path_in_tree(app, s);
    settle();
    g_assert_cmpstr(rel(app->base_dir), ==, "/d");
    assert_expanded(" /d/a /d/a/sub");
    g_assert_cmpstr(selected(), ==, "/d/a/sub/s.c");
    /* A folder whose name only starts as the root's: outside */
    gchar* a = at("d/a");
    reload_directory(app, a);
    settle();
    write_file("d/ab/w.txt", "w\n");
    gchar* w = at("d/ab/w.txt");
    reveal_path_in_tree(app, w);
    settle();
    g_assert_cmpstr(rel(app->base_dir), ==, "/d/ab");
    g_assert_cmpstr(selected(), ==, "/d/ab/w.txt");
    reveal_path_in_tree(NULL, w);
    gchar* ab = at("d/ab");
    gchar* rm_argv[] = {"rm", "-rf", ab, NULL};
    g_spawn_sync(NULL, rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(ab);
    g_free(w);
    g_free(a);
    g_free(s);
}

static void test_activate(void) {
    if (no_display()) return;
    setup("d");
    /* A folder: expanded, then collapsed */
    select_row(app, find("d/a"));
    activate_selected_entry(app);
    settle();
    g_assert_true(explorer_tree_is_expanded(tree, find("d/a")));
    activate_selected_entry(app);
    g_assert_false(explorer_tree_is_expanded(tree, find("d/a")));
    /* An archive: as a folder */
    select_row(app, find("d/z.zip"));
    activate_selected_entry(app);
    settle();
    g_assert_true(explorer_tree_is_expanded(tree, find("d/z.zip")));
    /* A video: a tab of its own */
    note_reload(app);
    g_string_truncate(calls, 0);
    select_row(app, find("d/movie.mp4"));
    activate_selected_entry(app);
    g_assert_cmpstr(calls->str, ==, "[layout][chrome][rebuilt]"); /* the editor panel shown */
    gchar* shown = video_tab_shown();
    g_assert_cmpstr(shown, ==, "[video movie.mp4 /d/movie.mp4] of 1");
    g_free(shown);
    /* as the preview knows it (the file's kind not read again) */
    note_reload(app);
    g_string_truncate(calls, 0);
    gchar* f = at("d/f.txt");
    preview_state_set_file(app, f, "f.txt");
    g_free(f);
    preview_state_set_detected(app, FILE_KIND_VIDEO, NULL, NULL);
    select_row(app, find("d/f.txt"));
    activate_selected_entry(app);
    g_assert_cmpstr(calls->str, ==, "[layout][chrome][rebuilt]");
    shown = video_tab_shown();
    g_assert_cmpstr(shown, ==, "[video f.txt /d/f.txt] of 2");
    g_free(shown);
    preview_state_set_detected(app, FILE_KIND_TEXT, NULL, NULL);
    /* An image: the viewer shown, the preview in front */
    note_reload(app);
    g_string_truncate(calls, 0);
    gtk_widget_set_visible(app->viewer_box, FALSE);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 1);
    select_row(app, find("d/pic.png"));
    activate_selected_entry(app);
    g_assert_true(gtk_widget_get_visible(app->viewer_box));
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)), ==, 0);
    g_assert_cmpstr(calls->str, ==, "[layout][chrome][rebuilt]");
    /* A text: the editor (a double click as Enter) */
    note_reload(app);
    g_string_truncate(calls, 0);
    g_signal_emit_by_name(tree, "row-activated", find("d/f.txt"));
    g_assert_cmpstr(calls->str, ==, "[editor f.txt /d/f.txt]");
    g_assert_cmpstr(selected(), ==, "/d/f.txt");
    /* Nothing selected: nothing */
    explorer_tree_unselect_all(tree);
    note_reload(app);
    g_string_truncate(calls, 0);
    activate_selected_entry(app);
    g_assert_cmpstr(calls->str, ==, "");
}

static void test_views(void) {
    if (no_display()) return;
    setup("d");
    toggle_bookmarks_view(app);
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_BOOKMARKS);
    toggle_bookmarks_view(app); /* again: back to the files */
    settle();
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_FILES);
    toggle_remote_view(app);
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_REMOTE);
    /* Back to the files from a view other than the bookmarks: the first row
     * selected, then
     * the listing read again selects the entry selected before */
    select_row(app, find("d/f.txt"));
    gulong id = g_signal_connect(tree, "selection-changed", G_CALLBACK(on_selection), NULL);
    note_reload(app);
    g_string_truncate(calls, 0);
    toggle_remote_view(app);
    settle();
    g_signal_handler_disconnect(tree, id);
    g_assert_nonnull(strstr(calls->str, "[selection a]"));
    toggle_remote_view(app);
    toggle_bookmarks_view(app); /* from another view: that view */
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_BOOKMARKS);
    /* The parent from another view: back to the files */
    go_to_parent_directory(app);
    settle();
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_FILES);
    g_assert_cmpstr(rel(app->base_dir), ==, "/d");
    toggle_bookmarks_view(NULL);
}

static void test_git(void) {
    if (no_display()) return;
    setup("repo");
    settle();
    assert_rows(" lib/ README[M] new.txt[U]");
    explorer_tree_set_expanded(tree, find("repo/lib"), TRUE);
    settle();
    assert_rows(" lib/+{ l.c } README[M] new.txt[U]");
    /* A file below changed: its badge and its folder's, in place */
    write_file("repo/lib/l.c", "int l2;\n");
    ExplorerRow* row = find("repo/lib/l.c");
    refresh_git_status_in_place(app);
    settle();
    assert_rows(" lib/[M]+{ l.c[M] } README[M] new.txt[U]");
    g_assert_true(find("repo/lib/l.c") == row);
    /* Staged meanwhile, asked again while it runs: the last state */
    refresh_git_status_in_place(app);
    git("repo", (const gchar* const[]){"add", "-A", NULL});
    refresh_git_status_in_place(app);
    settle();
    assert_rows(" lib/[M]+{ l.c[M] } README[M] new.txt[A]");
    refresh_git_status_in_place(NULL);
    cancel_git_status_scan(app);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    root = g_dir_make_tmp("file-list-XXXXXX", NULL);
    /* The trash and the configuration: the test's */
    gchar* data = g_build_filename(root, "data", NULL);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    g_setenv("XDG_CONFIG_HOME", data, TRUE);
    g_setenv("GIT_CONFIG_NOSYSTEM", "1", TRUE);
    g_test_init(&argc, &argv, NULL);
    make_tree();
    g_test_add_func("/file_list/listing", test_listing);
    g_test_add_func("/file_list/hidden_and_sort", test_hidden_and_sort);
    g_test_add_func("/file_list/merge", test_merge);
    g_test_add_func("/file_list/navigation", test_navigation);
    g_test_add_func("/file_list/reveal", test_reveal);
    g_test_add_func("/file_list/activate", test_activate);
    g_test_add_func("/file_list/views", test_views);
    g_test_add_func("/file_list/git", test_git);
    int status = g_test_run();
    if (app != NULL) cancel_listing_scans(app);
    gchar* locked = at("d/locked");
    g_chmod(locked, 0700);
    g_free(locked);
    const gchar* rm_argv[] = {"rm", "-rf", root, NULL};
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(data);
    g_free(root);
    return status;
}
