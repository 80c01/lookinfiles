/* Unit tests of bookmarks (rust/lookin/src/explorer/bookmarks.rs and
 * bookmarks_menu.rs) with the configuration in a folder of the test: the
 * bookmarks file read (folders nested and expanded again, links with
 * their location, a malformed file kept up to the error, the legacy flat
 * file imported), the rows of the view, links added in the folder last
 * used or chosen by index, the folder names for a dropdown, a folder
 * expanded or collapsed saved, move, sort, collapse / expand all, delete
 * with its question answered (a saved workspace's file removed with its
 * link), edit with its dialog (renamed, moved to another folder), the keys
 * of the view, and Enter on a folder, a saved workspace, a missing
 * location and a folder on disk. The browser (C), the default application
 * and the files view's C callees are replaced (-Wl,--wrap). Needs a display: skipped without
 * one. */
#include "explorer/bookmarks.h"
#include "core/app_events.h"
#include "core/app_paths.h"
#include "explorer/explorer_tree.h"
#include "explorer/file_list.h"
#include "explorer/tree_nav.h"
#include "widgets/dialog.h"
#include "workspace/session_store.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static GString* calls;
static gchar* root; /* the folder of the test */

static gboolean browser = TRUE;

gboolean __wrap_browser_available(void);
gboolean __wrap_browser_available(void) {
    return browser;
}

gboolean __wrap_g_app_info_launch_default_for_uri(const char* uri, GAppLaunchContext* context, GError** error);
gboolean __wrap_g_app_info_launch_default_for_uri(const char* uri, GAppLaunchContext* context, GError** error) {
    (void)context;
    (void)error;
    g_string_append_printf(calls, "[launch %s]", uri);
    return TRUE;
}

void __wrap_browser_open(AppData* app, const gchar* uri);
void __wrap_browser_open(AppData* app, const gchar* uri) {
    (void)app;
    g_string_append_printf(calls, "[browser %s]", uri);
}

void __wrap_search_clear_explorer(AppData* app);
void __wrap_search_clear_explorer(AppData* app) {
    (void)app;
}

void __wrap_search_forget_viewer_match(AppData* app);
void __wrap_search_forget_viewer_match(AppData* app) {
    (void)app;
}

void __wrap_audio_preview_stop(AppData* app);
void __wrap_audio_preview_stop(AppData* app) {
    (void)app;
}

void __wrap_video_preview_stop(AppData* app);
void __wrap_video_preview_stop(AppData* app) {
    (void)app;
}

void __wrap_preview_state_set_file(AppData* app, const gchar* path, const gchar* name);
void __wrap_preview_state_set_file(AppData* app, const gchar* path, const gchar* name) {
    (void)app;
    (void)path;
    (void)name;
}

static void on_chrome(AppData* app) {
    (void)app;
    g_string_append(calls, "[chrome]");
}

static void on_open_ws(AppData* app) {
    g_string_append_printf(calls, "[open ws %s]", app->session_open_target);
}

static AppData* app;
static ExplorerTree* tree;
static GtkWidget* win;
/* The next dialogs' answers: "o" OK, "c" Cancel, "r" Remove; a name typed
 * first with "n<name>;", a location with "t<location>;", a folder chosen
 * with "f<index>;" */
static const gchar* script;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static GtkWidget* find_dialog(GtkWidget* w) {
    if (w == NULL) return NULL;
    if (APP_IS_DIALOG(w) && gtk_widget_get_visible(w)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_dialog(c);
        if (f != NULL) return f;
    }
    return NULL;
}

/* The widget of a type, the nth (from 0) in the tree */
static GtkWidget* find_nth_type(GtkWidget* w, GType type, gint* n) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type) && (*n)-- == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_nth_type(c, type, n);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* find_type(GtkWidget* w, GType type, gint n) {
    return find_nth_type(w, type, &n);
}

static gboolean answer(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_dialog(gtk_window_get_child(GTK_WINDOW(win)));
    if (dialog == NULL || script == NULL || *script == '\0') return G_SOURCE_CONTINUE;
    while (*script == 'n' || *script == 't' || *script == 'f') {
        const gchar* end = strchr(script, ';');
        gchar* arg = g_strndup(script + 1, (gsize)(end - script - 1));
        if (*script == 'n' || *script == 't') {
            gtk_editable_set_text(GTK_EDITABLE(find_type(dialog, GTK_TYPE_ENTRY, *script == 't')), arg);
        } else {
            gtk_drop_down_set_selected(GTK_DROP_DOWN(find_type(dialog, GTK_TYPE_DROP_DOWN, 0)), (guint)atoi(arg));
        }
        g_free(arg);
        script = end + 1;
    }
    gint resp = *script == 'o' ? APP_RESPONSE_OK : *script == 'r' ? APP_RESPONSE_REJECT : APP_RESPONSE_CANCEL;
    script++;
    app_dialog_response(APP_DIALOG(dialog), resp);
    return G_SOURCE_CONTINUE;
}

static gchar* at(const gchar* r) {
    return g_build_filename(root, r, NULL);
}

static gchar* config_file(const gchar* name) {
    gchar* dir = app_config_dir();
    g_mkdir_with_parents(dir, 0700);
    gchar* p = g_build_filename(dir, name, NULL);
    g_free(dir);
    return p;
}

static void write_config(const gchar* name, const gchar* text) {
    gchar* p = config_file(name);
    if (text != NULL) g_file_set_contents(p, text, -1, NULL);
    else g_unlink(p);
    g_free(p);
}

static gchar* read_config(const gchar* name) {
    gchar* p = config_file(name);
    gchar* text = NULL;
    if (!g_file_get_contents(p, &text, NULL, NULL)) text = g_strdup("(none)");
    g_free(p);
    return text;
}

/* The rows: " name" (a folder "name/", its count "(2)", expanded "+{...}",
 * a link's location "<loc>") */
static void rows_text(GString* s, ExplorerRow* parent) {
    for (guint i = 0; i < explorer_row_n_children(parent); i++) {
        ExplorerRow* c = explorer_row_child(parent, i);
        g_string_append_printf(s, " %s%s", c->label, explorer_row_is(c, "bm_folder") ? "/" : "");
        if (c->badge != NULL && c->badge[0] != '\0') {
            gchar* plain = NULL;
            pango_parse_markup(c->badge, -1, 0, NULL, &plain, NULL, NULL);
            gchar* loc = g_str_has_prefix(plain, root) ? g_strconcat("~", plain + strlen(root), NULL) : g_strdup(plain);
            g_string_append_printf(s, explorer_row_is(c, "bm_folder") ? "(%s)" : "<%s>", loc);
            g_free(loc);
            g_free(plain);
        }
        if (explorer_tree_is_expanded(tree, c)) {
            g_string_append(s, "+{");
            rows_text(s, c);
            g_string_append(s, " }");
        }
    }
}

static void assert_rows(const gchar* expected) {
    GString* s = g_string_new(NULL);
    rows_text(s, explorer_tree_get_root(tree));
    g_assert_cmpstr(s->str, ==, expected);
    g_string_free(s, TRUE);
}

static ExplorerRow* find_in(ExplorerRow* parent, const gchar* label) {
    for (guint i = 0; i < explorer_row_n_children(parent); i++) {
        ExplorerRow* c = explorer_row_child(parent, i);
        if (g_strcmp0(c->label, label) == 0) return c;
        ExplorerRow* r = find_in(c, label);
        if (r != NULL) return r;
    }
    return NULL;
}

static void select_label(const gchar* label) {
    ExplorerRow* row = find_in(explorer_tree_get_root(tree), label);
    g_assert_nonnull(row);
    select_row(app, row);
}

static const gchar* selected(void) {
    ExplorerRow* row = tree_nav_selected(app);
    return row != NULL ? row->label : "-";
}

static void on_toggled(ExplorerTree* t, ExplorerRow* row, gboolean expanded, gpointer data) {
    on_tree_row_toggled(t, row, expanded, data);
}

/* The view on the bookmarks file text (NULL: none) */
static void setup(const gchar* xml) {
    if (app == NULL) {
        calls = g_string_new(NULL);
        app = g_new0(AppData, 1);
        app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
        app->num_workspaces = 1;
        tree = explorer_tree_new();
        app->tree = tree;
        app->tree_view = explorer_tree_get_widget(tree);
        g_signal_connect(tree, "row-toggled", G_CALLBACK(on_toggled), app);
        app->text_view = gtk_text_view_new();
        app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), app->tree_view);
        win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 600, 900);
        gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(scroll));
        gtk_window_present(GTK_WINDOW(win));
        app->window = GTK_WINDOW(win);
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
        app_events_subscribe(app, APP_EVENT_OPEN_WORKSPACE_BOOKMARK, on_open_ws);
        g_timeout_add(20, answer, NULL);
    }
    explorer_tree_unselect_all(tree); /* else selected again (by its id) */
    bookmarks_free(app);
    write_config("bookmarks", NULL);
    write_config("bookmarks.xml", xml);
    g_free(app->base_dir);
    app->base_dir = g_strdup(root);
    app->sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
    bookmarks_init(app);
    bookmarks_refresh(app);
    spin(50);
    g_string_truncate(calls, 0);
}

static const gchar XML[] = "<bookmarks version=\"2\">\n"
                           "<folder name=\"Work\" icon=\"starred\" expanded=\"true\">\n"
                           "  <bookmark name=\"Docs\" target=\"%s/docs\"/>\n"
                           "  <folder name=\"Inner\"/>\n"
                           "</folder>\n"
                           "<folder name=\"Shut\" expanded=\"false\"><bookmark name=\"Web\" target=\"https://example.org/\"/></folder>\n"
                           "<bookmark target=\"%s/notes.txt\"/>\n"
                           "<bookmark name=\"Saved\" target=\"lookinfiles-session://0123abcd\"/>\n"
                           "</bookmarks>\n";

static void setup_sample(void) {
    gchar* xml = g_strdup_printf(XML, root, root);
    setup(xml);
    g_free(xml);
}

static void test_load(void) {
    if (no_display()) return;
    setup(NULL);
    g_assert_true(bookmarks_loaded(app));
    assert_rows(" No bookmarks yet — press a or Ctrl+D to add one");
    setup_sample();
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/ } Shut/(1) notes.txt<~/notes.txt> Saved<Saved workspace>");
    ExplorerRow* inner = find_in(explorer_tree_get_root(tree), "Inner");
    g_assert_cmpstr(inner->glyph, ==, "folder");
    g_assert_cmpstr(find_in(explorer_tree_get_root(tree), "Work")->glyph, ==, "starred");
    explorer_tree_set_expanded(tree, inner, TRUE);
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/+{   (empty) } } Shut/(1) notes.txt<~/notes.txt> Saved<Saved workspace>");
    /* A folder expanded inside a collapsed one: some expanded */
    explorer_tree_set_expanded(tree, find_in(explorer_tree_get_root(tree), "Work"), FALSE);
    g_assert_true(bookmarks_any_expanded(app));
    /* Malformed: what came before the error kept */
    g_test_expect_message(NULL, G_LOG_LEVEL_WARNING, "Bookmarks file *malformed; entries after the error were skipped");
    setup("<bookmarks><folder name=\"A\"><bookmark name=\"x\" target=\"/x\"/></folder><oops></bookmarks>");
    g_test_assert_expected_messages();
    assert_rows(" A/(1)");
    /* The legacy flat file: imported (a link twice once), then saved */
    bookmarks_free(app);
    write_config("bookmarks.xml", NULL);
    write_config("bookmarks", "BM::Old\n  /tmp  \n\n/tmp\n/etc\n");
    bookmarks_init(app);
    bookmarks_refresh(app);
    assert_rows(" Old/ tmp</tmp> etc</etc>");
    gchar* saved = read_config("bookmarks.xml");
    g_assert_cmpstr(saved, ==, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<bookmarks version=\"2\">\n"
                               "  <folder name=\"Old\" icon=\"folder\" expanded=\"false\"/>\n"
                               "  <bookmark name=\"tmp\" target=\"/tmp\"/>\n"
                               "  <bookmark name=\"etc\" target=\"/etc\"/>\n</bookmarks>\n");
    g_free(saved);
    bookmarks_free(app);
    g_assert_false(bookmarks_loaded(app));
    bookmarks_free(app);
}

static void test_add(void) {
    if (no_display()) return;
    setup_sample();
    guint def = 9;
    gchar** names = bookmarks_folder_names(app, &def);
    gchar* joined = g_strjoinv("|", names);
    g_assert_cmpstr(joined, ==, "Bookmarks (top level)|    Work|        Inner|    Shut");
    g_assert_cmpuint(def, ==, 1); /* the first row selected: Work */
    g_free(joined);
    g_strfreev(names);
    select_label("notes.txt");
    names = bookmarks_folder_names(app, &def);
    g_assert_cmpuint(def, ==, 0);
    g_strfreev(names);
    /* Selected in a folder: that folder by default */
    select_label("Docs");
    names = bookmarks_folder_names(app, &def);
    g_assert_cmpuint(def, ==, 1);
    g_strfreev(names);
    bookmarks_add_fixed_at(app, "Search", "lookinfiles-search://deadbeef", 3);
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/ } Shut/(2)+{ Web<https://example.org/> Search<Saved search> }"
                " notes.txt<~/notes.txt> Saved<Saved workspace>");
    g_assert_cmpstr(selected(), ==, "Search");
    /* From another view: in the folder last used (expanded then) */
    explorer_tree_set_expanded(tree, find_in(explorer_tree_get_root(tree), "Shut"), FALSE);
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    bookmarks_add_session(app, "Desk", "lookinfiles-session://0a0b0c0d");
    names = bookmarks_folder_names(app, &def);
    g_assert_cmpuint(def, ==, 3);
    g_strfreev(names);
    app->sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
    bookmarks_refresh(app);
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/ } Shut/(3)+{ Web<https://example.org/> Search<Saved search>"
                " Desk<Saved workspace> } notes.txt<~/notes.txt> Saved<Saved workspace>");
    /* Out of range: the top level */
    bookmarks_add_fixed_at(app, "Top", "lookinfiles-search://00ff00ff", 99);
    g_assert_cmpstr(selected(), ==, "Top");
    /* Through the dialog: named, in the second folder */
    script = "nMine;f2;o";
    bookmarks_add(app);
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/(1)+{ Mine<~> } } Shut/(3)+{ Web<https://example.org/>"
                " Search<Saved search> Desk<Saved workspace> } notes.txt<~/notes.txt> Saved<Saved workspace>"
                " Top<Saved search>");
    /* Ctrl+D on a location already bookmarked: its edit dialog */
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    script = "nYours;o";
    bookmarks_add_from_context(app);
    app->sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
    bookmarks_refresh(app);
    g_assert_nonnull(find_in(explorer_tree_get_root(tree), "Yours"));
    g_assert_null(find_in(explorer_tree_get_root(tree), "Mine"));
    /* The request of APP_EVENT_ADD_BOOKMARK: cancelled */
    app->bookmark_add_target = g_strdup("https://new.example/");
    app->bookmark_add_name = g_strdup("New");
    script = "c";
    bookmarks_add_requested(app);
    g_assert_null(app->bookmark_add_target);
    g_assert_null(app->bookmark_add_name);
    g_assert_null(find_in(explorer_tree_get_root(tree), "New"));
    /* A saved workspace from the bookmarks view: in the folder of the
     * selection */
    select_label("Docs");
    bookmarks_add_session(app, "Here", "lookinfiles-session://0e0e0e0e");
    g_assert_cmpstr(selected(), ==, "Here");
    g_assert_true(explorer_row_get_parent(tree_nav_selected(app)) == find_in(explorer_tree_get_root(tree), "Work"));
}

static void test_edit(void) {
    if (no_display()) return;
    setup_sample();
    /* A folder collapsed by hand: saved */
    explorer_tree_set_expanded(tree, find_in(explorer_tree_get_root(tree), "Work"), FALSE);
    gchar* saved = read_config("bookmarks.xml");
    g_assert_nonnull(strstr(saved, "<folder name=\"Work\" icon=\"starred\" expanded=\"false\">"));
    g_free(saved);
    g_assert_false(bookmarks_any_expanded(app));
    bookmarks_toggle_collapse_expand(app);
    g_assert_true(bookmarks_any_expanded(app));
    saved = read_config("bookmarks.xml");
    g_assert_nonnull(strstr(saved, "<folder name=\"Work\" icon=\"starred\" expanded=\"true\">"));
    g_free(saved);
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/+{   (empty) } } Shut/(1)+{ Web<https://example.org/> }"
                " notes.txt<~/notes.txt> Saved<Saved workspace>");
    /* Collapsed all: the selection on its top folder */
    select_label("Web");
    bookmarks_toggle_collapse_expand(app);
    g_assert_cmpstr(selected(), ==, "Shut");
    /* Moved, sorted (folders first) */
    select_label("notes.txt");
    bookmarks_move_selected(app, -1);
    assert_rows(" Work/(2) notes.txt<~/notes.txt> Shut/(1) Saved<Saved workspace>");
    bookmarks_move_selected(app, -1);
    bookmarks_move_selected(app, -1); /* the first: stays */
    assert_rows(" notes.txt<~/notes.txt> Work/(2) Shut/(1) Saved<Saved workspace>");
    g_assert_cmpstr(selected(), ==, "notes.txt");
    bookmarks_toggle_sort(app); /* the first: Z–A */
    assert_rows(" Work/(2) Shut/(1) Saved<Saved workspace> notes.txt<~/notes.txt>");
    bookmarks_toggle_sort(app);
    assert_rows(" Shut/(1) Work/(2) notes.txt<~/notes.txt> Saved<Saved workspace>");
    /* Edited: renamed and moved into a folder (expanded then) */
    select_label("notes.txt");
    gchar* other = at("other.txt");
    gchar* edit = g_strdup_printf("nNotes;t%s;f1;o", other);
    script = edit;
    bookmarks_edit_selected(app);
    assert_rows(" Shut/(2)+{ Web<https://example.org/> Notes<~/other.txt> } Work/(2) Saved<Saved workspace>");
    g_free(edit);
    g_free(other);
    g_assert_cmpstr(selected(), ==, "Notes");
    /* Removed from its edit dialog */
    script = "r";
    bookmarks_edit_selected(app);
    assert_rows(" Shut/(1)+{ Web<https://example.org/> } Work/(2) Saved<Saved workspace>");
    g_assert_cmpstr(selected(), ==, "Web");
}

static void test_delete(void) {
    if (no_display()) return;
    setup_sample();
    gchar* snapshot = session_snapshot_path("0123abcd");
    gchar* dir = g_path_get_dirname(snapshot);
    g_mkdir_with_parents(dir, 0700);
    g_file_set_contents(snapshot, "x", -1, NULL);
    /* Refused: kept */
    select_label("Saved");
    script = "c";
    bookmarks_delete_selected(app);
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/ } Shut/(1) notes.txt<~/notes.txt> Saved<Saved workspace>");
    /* Deleted: the one after selected */
    select_label("notes.txt");
    script = "o";
    bookmarks_delete_selected(app);
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/ } Shut/(1) Saved<Saved workspace>");
    g_assert_cmpstr(selected(), ==, "Saved");
    /* The last deleted: its saved workspace too, the one before selected */
    script = "o";
    bookmarks_delete_selected(app);
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/ } Shut/(1)");
    g_assert_false(g_file_test(snapshot, G_FILE_TEST_EXISTS));
    g_assert_cmpstr(selected(), ==, "Shut");
    /* A folder and what it holds */
    select_label("Work");
    script = "o";
    bookmarks_delete_selected(app);
    assert_rows(" Shut/(1)");
    g_assert_cmpstr(selected(), ==, "Shut");
    g_free(dir);
    g_free(snapshot);
}

static void test_keys_and_activate(void) {
    if (no_display()) return;
    setup_sample();
    app->nav_prefix = 2;
    g_assert_false(bookmarks_handle_key(app, GDK_KEY_a, GDK_CONTROL_MASK));
    g_assert_false(bookmarks_handle_key(app, GDK_KEY_K, GDK_ALT_MASK));
    g_assert_false(bookmarks_handle_key(app, GDK_KEY_x, 0));
    g_assert_cmpint(app->nav_prefix, ==, 2);
    select_label("notes.txt");
    g_assert_true(bookmarks_handle_key(app, GDK_KEY_K, 0));
    g_assert_cmpint(app->nav_prefix, ==, 0);
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/ } notes.txt<~/notes.txt> Shut/(1) Saved<Saved workspace>");
    script = "c";
    g_assert_true(bookmarks_handle_key(app, GDK_KEY_Delete, 0));
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    g_assert_false(bookmarks_handle_key(app, GDK_KEY_K, 0));
    app->sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
    /* Enter: a folder expanded, a saved workspace opened, a web page in the
     * browser */
    g_string_truncate(calls, 0);
    select_label("Shut");
    bookmarks_activate_selected(app);
    g_assert_true(explorer_tree_is_expanded(tree, find_in(explorer_tree_get_root(tree), "Shut")));
    select_label("Saved");
    bookmarks_activate_selected(app);
    select_label("Web");
    bookmarks_activate_selected(app);
    browser = FALSE; /* no browser tabs: the default application */
    bookmarks_activate_selected(app);
    browser = TRUE;
    g_assert_cmpstr(calls->str, ==,
                    "[open ws lookinfiles-session://0123abcd][browser https://example.org/][launch https://example.org/]");
    /* A missing location: removed when asked */
    select_label("Docs");
    script = "o";
    bookmarks_activate_selected(app);
    g_assert_null(find_in(explorer_tree_get_root(tree), "Docs"));
    /* A file on disk: the files view on its folder */
    gchar* notes = at("notes.txt");
    g_file_set_contents(notes, "n", -1, NULL);
    select_label("notes.txt");
    bookmarks_activate_selected(app);
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_FILES);
    g_assert_cmpstr(app->base_dir, ==, root);
    spin(300);
    cancel_listing_scans(app);
    g_free(notes);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    root = g_dir_make_tmp("bookmarks-XXXXXX", NULL);
    g_setenv("HOME", root, TRUE);
    gchar* data = g_build_filename(root, "data", NULL);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    g_setenv("XDG_CONFIG_HOME", data, TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/bookmarks/load", test_load);
    g_test_add_func("/bookmarks/add", test_add);
    g_test_add_func("/bookmarks/edit", test_edit);
    g_test_add_func("/bookmarks/delete", test_delete);
    g_test_add_func("/bookmarks/keys_and_activate", test_keys_and_activate);
    int status = g_test_run();
    const gchar* rm_argv[] = {"rm", "-rf", root, NULL};
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(data);
    return status;
}
