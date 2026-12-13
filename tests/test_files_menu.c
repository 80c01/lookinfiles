/* Unit tests of files_menu (rust/lookin/src/explorer/files_menu.rs) on a
 * folder of the test shown in the files view: the menu of a text file, a
 * binary, an HTML page (with a browser or not), a folder, the folder shown
 * ("." and below the rows), in a git repository; the key of "open in the
 * side panel" by the editor's mode; Compare with the file chosen; Undo when
 * a move can be undone; a file's kind as the preview read it; not in
 * another view. Its entries run (the comparisons open real Diff tabs,
 * diff_tab_spy.h; the C callees replaced, -Wl,--wrap: the search, the
 * launcher of the default application; built
 * with WebKit, the browser tab's engine is the stand-in module of
 * test_web_engine, tests/fake-webkit/ok; the terminal real, its shell a
 * fake, terminal_spy.h; the files opened seen by the editor's open hook);
 * the mouse's back / forward buttons (the button pressed replaced too).
 * Needs a display: skipped without one. */
#include "explorer/files_menu.h"
#include "core/app_events.h"
#include "core/vfs.h"
#include "core/file_types.h"
#include "editor/editor.h"
#include "explorer/bookmarks.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "explorer/file_list.h"
#include "explorer/file_moves.h"
#include "explorer/tree_nav.h"
#include "preview/browser.h"
#include "preview/preview_state.h"
#include "search/deep_search_tab.h"
#include "widgets/dialog.h"
#include "display_test.h"
#include "terminal_spy.h"
#include "diff_tab_spy.h"

#include <glib/gstdio.h>
#include <string.h>

static GString* calls;
static gchar* root;
static gint launch_error;
static gint button = -1; /* the button pressed, -1: GTK's */

static void note(const gchar* what, const gchar* path) {
    const gchar* rel = path != NULL && g_str_has_prefix(path, root) ? path + strlen(root) : path;
    g_string_append_printf(calls, "[%s %s]", what, rel != NULL ? rel : "-");
}

/* The editor's open hook (a file without a tab): the file opened, as a
 * page of its own (nothing else done) */
static gboolean on_open(AppData* a, const gchar* name, const gchar* full, gboolean dedicated) {
    (void)a;
    if (dedicated) {
        g_string_append_printf(calls, "[side %s]", name);
        note("at", full);
    } else {
        g_string_append_printf(calls, "[editor %s]", name);
    }
    return TRUE;
}

/* The file selected for compare (the real one, no notice) */
static void select_compare(const gchar* path) {
    diff_tab_select_for_compare(NULL, path);
}

void __wrap_gtk_file_launcher_launch(GtkFileLauncher* launcher, GtkWindow* parent, GCancellable* cancellable,
                                     GAsyncReadyCallback callback, gpointer data);
void __wrap_gtk_file_launcher_launch(GtkFileLauncher* launcher, GtkWindow* parent, GCancellable* cancellable,
                                     GAsyncReadyCallback callback, gpointer data) {
    (void)parent;
    (void)cancellable;
    gchar* path = g_file_get_path(gtk_file_launcher_get_file(launcher));
    note("launch", path);
    g_free(path);
    GTask* task = g_task_new(launcher, NULL, callback, data);
    if (launch_error == 1) {
        g_task_return_new_error(task, GTK_DIALOG_ERROR, GTK_DIALOG_ERROR_DISMISSED, "dismissed");
    } else if (launch_error == 2) {
        g_task_return_new_error(task, G_IO_ERROR, G_IO_ERROR_NOT_SUPPORTED, "no application");
    } else {
        g_task_return_boolean(task, TRUE);
    }
    g_object_unref(task);
}

gboolean __wrap_gtk_file_launcher_launch_finish(GtkFileLauncher* launcher, GAsyncResult* res, GError** error);
gboolean __wrap_gtk_file_launcher_launch_finish(GtkFileLauncher* launcher, GAsyncResult* res, GError** error) {
    (void)launcher;
    return g_task_propagate_boolean(G_TASK(res), error);
}

guint __real_gtk_gesture_single_get_current_button(GtkGestureSingle* gesture);
guint __wrap_gtk_gesture_single_get_current_button(GtkGestureSingle* gesture);
guint __wrap_gtk_gesture_single_get_current_button(GtkGestureSingle* gesture) {
    return button >= 0 ? (guint)button : __real_gtk_gesture_single_get_current_button(gesture);
}

static AppData* app;
static GtkWidget* win;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void on_status(AppData* a) {
    g_string_append_printf(calls, "[notice %s]", app_notice_get(a, NULL, NULL));
}

/* The first label in w (its title in a dialog) */
static const gchar* first_label(GtkWidget* w) {
    if (GTK_IS_LABEL(w)) return gtk_label_get_text(GTK_LABEL(w));
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        const gchar* t = first_label(c);
        if (t != NULL) return t;
    }
    return NULL;
}

/* A dialog shown: its title noted, cancelled */
static gboolean answer(gpointer data) {
    (void)data;
    GtkWidget* overlay = gtk_window_get_child(GTK_WINDOW(win));
    for (GtkWidget* c = gtk_widget_get_first_child(overlay); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (APP_IS_DIALOG(c) && gtk_widget_get_visible(c)) {
            g_string_append_printf(calls, "[dialog %s]", first_label(c));
            app_dialog_response(APP_DIALOG(c), APP_RESPONSE_CANCEL);
        }
    }
    return G_SOURCE_CONTINUE;
}

static void write_file(const gchar* rel, const gchar* text) {
    gchar* p = g_build_filename(root, rel, NULL);
    gchar* dir = g_path_get_dirname(p);
    g_mkdir_with_parents(dir, 0700);
    g_file_set_contents(p, text, -1, NULL);
    g_free(dir);
    g_free(p);
}

static void show(const gchar* rel) {
    gchar* dir = g_build_filename(root, rel, NULL);
    reload_directory(app, dir);
    g_free(dir);
    /* The listing done (slow under a loaded machine), then drawn */
    for (gint i = 0; i < 100 && (app->dir_cancellable != NULL || app->dir_scan_pending); i++) spin(50);
    spin(100);
}

static void setup(void) {
    if (app == NULL) {
        calls = g_string_new(NULL);
        editor_set_open_hook(on_open);
        app = g_new0(AppData, 1);
        app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
        app->num_workspaces = 1; /* the folders' history */
        app->tree = explorer_tree_new();
        app->tree_view = explorer_tree_get_widget(app->tree);
        g_signal_connect(app->tree, "row-toggled", G_CALLBACK(on_tree_row_toggled), app);
        app->text_view = gtk_text_view_new();
        app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
        app->notebook = gtk_notebook_new();
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("p"), gtk_label_new("Preview"));
        app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
        /* A hidden editor panel: Diff tabs open in the preview notebook */
        app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_visible(app->editor_box, FALSE);
        gtk_box_append(GTK_BOX(app->viewer_box), app->editor_box);
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_widget_set_size_request(scroll, 300, -1);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), app->tree_view);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_box_append(GTK_BOX(box), scroll);
        gtk_box_append(GTK_BOX(box), app->viewer_box);
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 700, 600);
        gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(box));
        gtk_window_present(GTK_WINDOW(win));
        app->window = GTK_WINDOW(win);
        term_spy_setup(app);
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
        bookmarks_init(app); /* Bookmark…: its dialog */
        files_menu_attach(NULL);
        GtkWidget* view = app->tree_view;
        app->tree_view = NULL;
        files_menu_attach(app); /* no tree: nothing */
        app->tree_view = view;
        files_menu_attach(app);
        g_timeout_add(20, answer, NULL);
    }
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    app->show_hidden = FALSE;
    app->default_editor_mode = EDITOR_MODE_NOTEPAD;
    select_compare(NULL);
    launch_error = 0;
    show("");
    g_string_truncate(calls, 0);
}

static GtkGesture* gesture(guint b) {
    GListModel* list = gtk_widget_observe_controllers(app->tree_view);
    GtkGesture* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == b) found = GTK_GESTURE(c);
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

static GtkWidget* popover(void) {
    GtkWidget* found = NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(app->tree_view); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c) && gtk_widget_get_visible(c)) found = c;
    }
    return found;
}

static gint n_popovers(void) {
    gint n = 0;
    for (GtkWidget* c = gtk_widget_get_first_child(app->tree_view); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        n += GTK_IS_POPOVER(c);
    }
    return n;
}

/* The y of the row named name in the tree (-1: none), looked for again
 * while the rows are being laid out */
static gdouble row_y(const gchar* name) {
    for (gint tries = 0; tries < 50; tries++) {
        for (gdouble y = 1; y < 560; y += 2) {
            ExplorerRow* row = explorer_tree_row_at(app->tree, 30, y);
            if (row != NULL && g_strcmp0(row->name, name) == 0) return y;
        }
        spin(100);
    }
    return -1;
}

static void collect(GtkWidget* w, GString* s) {
    if (GTK_IS_SEPARATOR(w)) g_string_append(s, "|-");
    if (GTK_IS_BUTTON(w)) {
        GtkWidget* row = gtk_button_get_child(GTK_BUTTON(w));
        GtkWidget* label = gtk_widget_get_first_child(row);
        GtkWidget* key = gtk_widget_get_next_sibling(label);
        g_string_append_printf(s, "|%s", gtk_label_get_text(GTK_LABEL(label)));
        if (key != NULL) g_string_append_printf(s, " (%s)", gtk_label_get_text(GTK_LABEL(key)));
        return;
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) collect(c, s);
}

/* The menu at the row name (NULL: below the rows): its entries "|label
 * (key)", separators "|-"; NULL without a menu. Left open. */
static gchar* menu_at(const gchar* name) {
    gdouble y = name != NULL ? row_y(name) : 550;
    g_assert_cmpfloat(y, >=, 0);
    g_signal_emit_by_name(gesture(GDK_BUTTON_SECONDARY), "pressed", 1, 30.0, y);
    spin(30);
    GtkWidget* pop = popover();
    if (pop == NULL) return NULL;
    GString* s = g_string_new(NULL);
    collect(pop, s);
    return g_string_free(s, FALSE);
}

static void assert_menu(const gchar* name, const gchar* expected) {
    gchar* menu = menu_at(name);
    g_assert_cmpstr(menu, ==, expected);
    g_free(menu);
    gtk_popover_popdown(GTK_POPOVER(popover()));
    spin(30);
}

/* The entry n of the menu at name clicked: what it did */
/* The folder field of the Deep Search tab (search/deep_search_tab.h, real),
 * relative to the test's folder; "-" without the tab */
static GtkWidget* first_entry(GtkWidget* w) {
    if (GTK_IS_ENTRY(w)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* e = first_entry(c);
        if (e != NULL) return e;
    }
    return NULL;
}

static const gchar* deep_folder(void) {
    if (app->deep_search_page == NULL) return "-";
    const gchar* text = gtk_editable_get_text(GTK_EDITABLE(first_entry(app->deep_search_page)));
    return g_str_has_prefix(text, root) ? text + strlen(root) : text;
}

static void click(const gchar* name, const gchar* label) {
    g_free(menu_at(name));
    GtkWidget* pop = popover();
    GPtrArray* todo = g_ptr_array_new();
    g_ptr_array_add(todo, pop);
    GtkWidget* found = NULL;
    while (todo->len > 0 && found == NULL) {
        GtkWidget* w = g_ptr_array_steal_index(todo, 0);
        if (GTK_IS_BUTTON(w) &&
            g_strcmp0(gtk_label_get_text(GTK_LABEL(gtk_widget_get_first_child(gtk_button_get_child(GTK_BUTTON(w))))),
                      label) == 0) {
            found = w;
        }
        for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
            g_ptr_array_add(todo, c);
        }
    }
    g_ptr_array_unref(todo);
    g_assert_nonnull(found);
    g_string_truncate(calls, 0);
    g_signal_emit_by_name(found, "clicked");
    g_assert_false(gtk_widget_get_visible(pop)); /* closed first, the entry run after */
    spin(100);
}

static const gchar FOLDER_MENU[] = "|New File… (a)|New Folder… (Shift+A)|-|Open Terminal Here|Disk Usage (Shift+S)|"
                                   "Search Here (Shift+F)|Bookmark… (Ctrl+D)|-|Copy Name|Copy Path";
static const gchar TAIL[] = "|-|Rename… (F2)|Move to Trash… (Delete)|-|Copy Name|Copy Path";

static void test_menus(void) {
    if (no_display()) return;
    setup();
    gchar* text = g_strdup_printf("|Open (Enter / e)|Open in Side Panel%s|-|Select for Compare|-|Bookmark… (Ctrl+D)", TAIL);
    assert_menu("a.txt", text);
    g_free(text);
    g_assert_cmpstr(tree_nav_selected(app)->name, ==, "a.txt");
    gchar* binary = g_strdup_printf("|Open (Enter)|Open With Default App%s|-|Bookmark… (Ctrl+D)", TAIL);
    assert_menu("data.bin", binary);
    /* The kind the preview read for the file it shows (the real
     * preview_state): a text */
    preview_state_set_file(app, tree_nav_selected(app)->path, "data.bin");
    preview_state_set_detected(app, FILE_KIND_TEXT, NULL, NULL);
    gchar* shown = g_strdup_printf("|Open (Enter / e)|Open in Side Panel%s|-|Select for Compare|-|Bookmark… (Ctrl+D)", TAIL);
    assert_menu("data.bin", shown);
    g_free(shown);
    preview_state_set_file(app, NULL, NULL);
    /* An HTML page: in a browser tab when there are browser tabs */
    if (browser_available()) {
        assert_menu("page.html", "|Open (Enter / e)|Open in Side Panel|Open in Browser Tab|-|Rename… (F2)|"
                    "Move to Trash… (Delete)|-|Copy Name|Copy Path|-|Select for Compare|-|Bookmark… (Ctrl+D)");
    } else {
        assert_menu("page.html", "|Open (Enter / e)|Open in Side Panel|-|Rename… (F2)|Move to Trash… (Delete)|-|"
                    "Copy Name|Copy Path|-|Select for Compare|-|Bookmark… (Ctrl+D)");
    }
    assert_menu("data.bin", binary); /* not an HTML page */
    g_free(binary);
    assert_menu("sub", "|Open (Enter)|Open Terminal Here|Disk Usage (Shift+S)|Search Here (Shift+F)|-|Rename… (F2)|"
                "Move to Trash… (Delete)|-|Copy Name|Copy Path|-|Bookmark… (Ctrl+D)");
    /* Below the rows, ".": the folder shown's; nothing selected below */
    assert_menu(NULL, FOLDER_MENU);
    g_assert_null(tree_nav_selected(app));
    app->show_hidden = TRUE;
    show("");
    assert_menu(".", FOLDER_MENU);
    g_assert_cmpstr(tree_nav_selected(app)->name, ==, ".");
    /* The side panel's key by the mode */
    app->default_editor_mode = EDITOR_MODE_VIM;
    gchar* menu = menu_at("a.txt");
    g_assert_nonnull(strstr(menu, "|Open in Side Panel (t)|"));
    g_free(menu);
    gtk_popover_popdown(GTK_POPOVER(popover()));
    app->default_editor_mode = EDITOR_MODE_ORGMODE;
    menu = menu_at("a.txt");
    g_assert_nonnull(strstr(menu, "|Open in Side Panel (C-o)|"));
    g_free(menu);
    gtk_popover_popdown(GTK_POPOVER(popover()));
    /* Compare with the file chosen, not itself */
    gchar* other = g_build_filename(root, "sub", "s.txt", NULL);
    select_compare(other);
    menu = menu_at("a.txt");
    g_assert_nonnull(strstr(menu, "|Select for Compare|Compare with “s.txt”|-|"));
    g_free(menu);
    gtk_popover_popdown(GTK_POPOVER(popover()));
    gchar* self = g_build_filename(root, "a.txt", NULL);
    select_compare(self);
    menu = menu_at("a.txt");
    g_assert_null(strstr(menu, "Compare with"));
    g_free(menu);
    gtk_popover_popdown(GTK_POPOVER(popover()));
    select_compare(NULL);
    /* In a git repository */
    show("repo");
    assert_menu("r.txt", "|Open (Enter / e)|Open in Side Panel (C-o)|-|Rename… (F2)|Move to Trash… (Delete)|-|"
                "Copy Name|Copy Git Relative Path|Copy Path|-|Select for Compare|Compare with HEAD|-|Git History|-|"
                "Bookmark… (Ctrl+D)");
    assert_menu(NULL, "|New File… (a)|New Folder… (Shift+A)|-|Open Terminal Here|Disk Usage (Shift+S)|"
                "Search Here (Shift+F)|Bookmark… (Ctrl+D)|-|Copy Name|Copy Git Relative Path|Copy Path");
    /* A move to undo */
    gchar* from = g_build_filename(root, "repo", "m1", NULL);
    gchar* to = g_build_filename(root, "repo", "m2", NULL);
    g_file_set_contents(from, "m", -1, NULL);
    g_assert_true(file_moves_rename(app, from, to, NULL));
    menu = menu_at(NULL);
    g_assert_true(g_str_has_suffix(menu, "|Copy Path|-|Undo (u)"));
    g_free(menu);
    gtk_popover_popdown(GTK_POPOVER(popover()));
    g_free(file_moves_undo(app));
    /* The popovers closed go away */
    spin(50);
    g_assert_cmpint(n_popovers(), ==, 0);
    /* Another view: no menu */
    app->sidebar_view = SIDEBAR_VIEW_REMOTE;
    g_assert_null(menu_at("r.txt"));
    g_free(from);
    g_free(to);
    g_free(self);
    g_free(other);
}

static void test_actions(void) {
    if (no_display()) return;
    setup();
    click("a.txt", "Open");
    g_assert_cmpstr(calls->str, ==, "[editor a.txt]");
    click("a.txt", "Open in Side Panel");
    g_assert_cmpstr(calls->str, ==, "[side a.txt][at /a.txt]");
    click("data.bin", "Open With Default App");
    g_assert_cmpstr(calls->str, ==, "[launch /data.bin]");
    launch_error = 1;
    click("data.bin", "Open With Default App");
    g_assert_cmpstr(calls->str, ==, "[launch /data.bin]");
    launch_error = 2;
    click("data.bin", "Open With Default App");
    g_assert_cmpstr(calls->str, ==, "[launch /data.bin][notice Cannot open with the default application: no application]");
    /* On a remote machine: refused */
    static const SshTarget target = {.host = "files-menu-test-host"};
    vfs_mount(root, &target, "/srv");
    click("data.bin", "Open With Default App");
    vfs_unmount(root);
    g_assert_cmpstr(calls->str, ==,
                    "[notice Opening with another application is not available on a remote machine yet]");
    if (browser_available()) {
        GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
        gint n = gtk_notebook_get_n_pages(nb);
        click("page.html", "Open in Browser Tab");
        g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, n + 1);
        GtkWidget* tab = gtk_notebook_get_nth_page(nb, n);
        const gchar* uri = browser_page_uri(tab);
        g_assert_true(g_str_has_prefix(uri, "file:///") && g_str_has_suffix(uri, "/page.html"));
        gtk_notebook_remove_page(nb, n);
        g_assert_cmpstr(calls->str, ==, "[notice fake view 1]"); /* the stand-in's notice */
        g_string_truncate(calls, 0);
    }
    click("a.txt", "Rename…");
    g_assert_cmpstr(calls->str, ==, "[dialog Rename File]");
    click("a.txt", "Move to Trash…");
    g_assert_cmpstr(calls->str, ==, "[dialog Delete File]");
    click("a.txt", "Copy Name");
    g_assert_cmpstr(calls->str, ==, "[notice Copied “a.txt”]");
    click("a.txt", "Copy Path");
    gchar* expected = g_strdup_printf("[notice Copied “%s/a.txt”]", root);
    g_assert_cmpstr(calls->str, ==, expected);
    g_free(expected);
    click("a.txt", "Bookmark…");
    g_assert_cmpstr(calls->str, ==, "[dialog Add Bookmark]");
    click("a.txt", "Select for Compare");
    g_assert_cmpstr(calls->str, ==, "[notice Selected “a.txt” for compare]");
    gchar* self = g_build_filename(root, "a.txt", NULL);
    g_assert_cmpstr(diff_tab_selected_for_compare(app), ==, self);
    gchar* other = g_build_filename(root, "sub", "s.txt", NULL);
    select_compare(other);
    click("a.txt", "Compare with “s.txt”");
    g_assert_true(diff_tab_spy_take(win, calls));
    expected = g_strdup_printf("[diff s.txt ↔ a.txt|%s|%s|+1  -1  · 1 hunk|s|text]", other, self);
    g_assert_cmpstr(calls->str, ==, expected);
    g_free(expected);
    g_free(self);
    click("sub", "Open Terminal Here");
    g_assert_cmpstr(calls->str, ==, "");
#ifdef HAVE_VTE
    gchar* in = term_spy_next();
    note("terminal in", in);
    g_free(in);
    g_assert_cmpstr(calls->str, ==, "[terminal in /sub]");
#endif
    click("sub", "Search Here");
    g_assert_cmpstr(calls->str, ==, "");
    g_assert_cmpstr(deep_folder(), ==, "/sub");
    click("sub", "Open");
    g_assert_true(explorer_tree_is_expanded(app->tree, tree_nav_selected(app)));
    gint pages = gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook));
    click("sub", "Disk Usage");
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook)), ==, pages + 1);
    /* The folder shown's menu: on the folder */
    click(NULL, "Open Terminal Here");
    g_assert_cmpstr(calls->str, ==, "");
#ifdef HAVE_VTE
    in = term_spy_next();
    note("terminal in", in);
    g_free(in);
    g_assert_cmpstr(calls->str, ==, "[terminal in ]");
#endif
    click(NULL, "Search Here");
    g_assert_cmpstr(calls->str, ==, "");
    g_assert_cmpstr(deep_folder(), ==, "");
    click(NULL, "Copy Name");
    gchar* base = g_path_get_basename(root);
    expected = g_strdup_printf("[notice Copied “%s”]", base);
    g_assert_cmpstr(calls->str, ==, expected);
    g_free(expected);
    g_free(base);
    click(NULL, "New File…");
    g_assert_cmpstr(calls->str, ==, "[dialog New File]");
    click(NULL, "New Folder…");
    g_assert_cmpstr(calls->str, ==, "[dialog New Folder]");
    /* In the repository */
    show("repo");
    click("r.txt", "Compare with HEAD");
    g_assert_true(diff_tab_spy_take(win, calls));
    g_assert_cmpstr(calls->str, ==, "[diff r.txt (HEAD)|r.txt (HEAD)|r.txt (Working Tree)|+1  -0  · 1 hunk||r]");
    click("r.txt", "Copy Git Relative Path");
    g_assert_cmpstr(calls->str, ==, "[notice Copied “r.txt”]");
    show("repo/d");
    click("x.txt", "Copy Git Relative Path");
    g_assert_cmpstr(calls->str, ==, "[notice Copied “d/x.txt”]");
    show("repo");
    click("r.txt", "Git History");
    g_assert_cmpstr(calls->str, ==, ""); /* no Git tab here */
    /* Undo */
    gchar* from = g_build_filename(root, "repo", "m1", NULL);
    gchar* to = g_build_filename(root, "repo", "m2", NULL);
    g_file_set_contents(from, "m", -1, NULL);
    g_assert_true(file_moves_rename(app, from, to, NULL));
    click(NULL, "Undo");
    g_assert_cmpstr(calls->str, ==, "[notice Renamed back to “m1”]");
    g_assert_true(g_file_test(from, G_FILE_TEST_EXISTS));
    g_unlink(from);
    g_free(from);
    g_free(to);
    g_free(other);
}

static void test_side_buttons(void) {
    if (no_display()) return;
    setup();
    show("sub");
    GtkGesture* side = gesture(0);
    g_assert_nonnull(side);
    button = 8;
    g_signal_emit_by_name(side, "pressed", 1, 10.0, 10.0);
    g_assert_cmpstr(app->base_dir, ==, root);
    button = 9;
    g_signal_emit_by_name(side, "pressed", 1, 10.0, 10.0);
    g_assert_true(g_str_has_suffix(app->base_dir, "/sub"));
    g_string_truncate(calls, 0);
    g_signal_emit_by_name(side, "pressed", 1, 10.0, 10.0);
    g_assert_cmpstr(calls->str, ==, "[notice No later folder]");
    /* Another button: left to the others */
    g_string_truncate(calls, 0);
    button = 2;
    g_signal_emit_by_name(side, "pressed", 1, 10.0, 10.0);
    g_assert_cmpstr(calls->str, ==, "");
    g_assert_true(g_str_has_suffix(app->base_dir, "/sub"));
    button = -1;
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    root = g_dir_make_tmp("files_menu-XXXXXX", NULL);
    g_setenv("HOME", root, TRUE);
    gchar* data = g_build_filename(root, ".data", NULL);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    g_setenv("XDG_CONFIG_HOME", data, TRUE);
    write_file("a.txt", "text\n");
    write_file("page.html", "<html></html>\n");
    gchar* bin = g_build_filename(root, "data.bin", NULL);
    g_file_set_contents(bin, "\x00\x01\x02\x00\xff\xfe", 6, NULL); /* NULs: binary */
    g_free(bin);
    write_file("sub/s.txt", "s\n");
    write_file("repo/r.txt", "r\n");
    write_file("repo/d/x.txt", "x\n");
    write_file("repo/.git/HEAD", "ref: refs/heads/main\n");
#ifdef HAVE_WEBKIT
    gchar* tests_dir = g_path_get_dirname(argv[0]);
    gchar* fake = g_build_filename(tests_dir, "fake-webkit", "ok", NULL);
    g_setenv("LOOKINFILES_MODULEDIR", fake, TRUE);
    g_free(fake);
    g_free(tests_dir);
#endif
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/files_menu/menus", test_menus);
    g_test_add_func("/files_menu/actions", test_actions);
    g_test_add_func("/files_menu/side_buttons", test_side_buttons);
    int status = g_test_run();
    const gchar* rm_argv[] = {"rm", "-rf", root, NULL};
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(data);
    return status;
}
