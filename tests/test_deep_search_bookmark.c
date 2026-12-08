/* Unit tests of deep_search_bookmark (rust/lookin/src/search/deep_search_bookmark.rs),
 * with the real bookmarks and Deep Search tab, the configuration in a
 * temporary folder: Save Search as Bookmark (its dialog: name, folder,
 * check and hint) writes the criteria to searches/<id>.ini and adds a
 * bookmark lookinfiles-search://<id>; an empty name keeps the default one;
 * Cancel saves nothing; no bookmarks or no tab: no dialog. Opening the
 * bookmark runs the search; a missing one shows a message.
 * Needs a display: skipped without one. */
#include "search/deep_search_bookmark.h"
#include "core/app_events.h"
#include "core/app_paths.h"
#include "explorer/bookmarks.h"
#include "search/deep_search_request.h"
#include "search/deep_search_store.h"
#include "search/deep_search_tab.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <stdlib.h>
#include <string.h>

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (root == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_type(c, type);
        if (found != NULL) return found;
    }
    return NULL;
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    gchar* dir;
} World;

static World world_new(gboolean with_tab) {
    World w;
    AppData* app = w.app = g_new0(AppData, 1);
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    app->notebook = gtk_notebook_new();
    gtk_widget_set_vexpand(app->notebook, TRUE);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
    app->num_workspaces = 1;
    w.win = display_test_window(app_dialog_window_overlay_new(app->viewer_box));
    gtk_window_set_default_size(GTK_WINDOW(w.win), 1000, 700);
    app->window = GTK_WINDOW(w.win);
    w.dir = g_dir_make_tmp("dsbm-XXXXXX", NULL);
    app->base_dir = g_strdup("/");
    bookmarks_init(app);
    if (with_tab) {
        DeepSearchRequest r = {w.dir, "c, h", "1024", NULL, NULL, NULL, NULL};
        app->deep_search_request = &r;
        deep_search_request_run(app);
        app->deep_search_request = NULL;
        spin(100);
        g_assert_nonnull(app->deep_search_page);
    }
    return w;
}

static void world_free(World* w) {
    deep_search_tab_close(w->app);
    spin(100);
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(50);
    bookmarks_free(w->app);
    g_rmdir(w->dir);
    g_free(w->dir);
    g_free(w->app->base_dir);
}

/* How the next dialog is answered, and what it showed */
typedef struct {
    GtkWindow* win;
    const gchar* name;    /* typed, NULL: kept */
    gboolean toggle;      /* the check toggled */
    gint response;
    gchar* title;
    gchar* initial;       /* the name proposed */
    gchar* hint_before;
    gchar* hint_after;
    gchar* message;       /* a message dialog's text */
    gboolean check_active, check_sensitive;
    gint seen;
} Answer;

static const gchar* hint_of(GtkWidget* dialog) {
    GtkWidget* check = find_type(dialog, GTK_TYPE_CHECK_BUTTON);
    GtkWidget* hint = check != NULL ? gtk_widget_get_next_sibling(check) : NULL;
    return hint != NULL ? gtk_label_get_text(GTK_LABEL(hint)) : NULL;
}

/* The last label of the dialog (the message) */
static void last_label(GtkWidget* root, const gchar** text) {
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_LABEL(c) && gtk_widget_get_ancestor(c, GTK_TYPE_BUTTON) == NULL) *text = gtk_label_get_text(GTK_LABEL(c));
        last_label(c, text);
    }
}

static gboolean answer_dialog(gpointer data) {
    Answer* a = data;
    GtkWidget* dialog = find_type(gtk_window_get_child(a->win), APP_TYPE_DIALOG);
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    a->seen++;
    GtkWidget* entry = find_type(dialog, GTK_TYPE_ENTRY);
    GtkWidget* check = find_type(dialog, GTK_TYPE_CHECK_BUTTON);
    if (entry != NULL) {
        a->initial = g_strdup(gtk_editable_get_text(GTK_EDITABLE(entry)));
        a->hint_before = g_strdup(hint_of(dialog));
        a->check_active = gtk_check_button_get_active(GTK_CHECK_BUTTON(check));
        a->check_sensitive = gtk_widget_get_sensitive(check);
        if (a->name != NULL) gtk_editable_set_text(GTK_EDITABLE(entry), a->name);
        if (a->toggle) gtk_check_button_set_active(GTK_CHECK_BUTTON(check), !a->check_active);
        a->hint_after = g_strdup(hint_of(dialog));
    } else {
        const gchar* text = NULL;
        last_label(dialog, &text);
        a->message = g_strdup(text);
    }
    if (a->response == 0 && entry != NULL) {
        /* Enter in the name */
        g_signal_emit_by_name(find_type(entry, GTK_TYPE_TEXT), "activate");
        return G_SOURCE_REMOVE;
    }
    app_dialog_response(APP_DIALOG(dialog), a->response);
    return G_SOURCE_REMOVE;
}

static void answer_clear(Answer* a) {
    g_free(a->title);
    g_free(a->initial);
    g_free(a->hint_before);
    g_free(a->hint_after);
    g_free(a->message);
}

static gchar* bookmarks_xml(void) {
    gchar* config = app_config_dir();
    gchar* path = g_build_filename(config, "bookmarks.xml", NULL);
    gchar* text = NULL;
    g_file_get_contents(path, &text, NULL, NULL);
    g_free(path);
    g_free(config);
    return text != NULL ? text : g_strdup("");
}

/* The id of the last lookinfiles-search:// target in bookmarks.xml */
static gchar* last_id(void) {
    gchar* xml = bookmarks_xml();
    const gchar* p = NULL;
    for (const gchar* q = strstr(xml, "lookinfiles-search://"); q != NULL; q = strstr(q + 1, "lookinfiles-search://")) p = q;
    gchar* id = p != NULL ? g_strndup(p + strlen("lookinfiles-search://"), 16) : NULL;
    g_free(xml);
    return id;
}

static void test_save(void) {
    if (no_display()) return;
    World w = world_new(TRUE);
    Answer a = {.win = GTK_WINDOW(w.win), .name = "  My search  ", .toggle = FALSE, .response = 0}; /* Enter */
    g_timeout_add(10, answer_dialog, &a);
    deep_search_bookmark_save(w.app);
    g_assert_cmpint(a.seen, ==, 1);
    g_assert_false(a.check_active);
    g_assert_true(a.check_sensitive);
    /* The hint names the folder searched */
    g_assert_nonnull(strstr(a.hint_before, "Searches "));
    g_assert_null(strstr(a.hint_before, "current folder"));
    g_assert_nonnull(strstr(a.hint_before, w.dir));
    g_assert_cmpstr(app_notice_get(w.app, NULL, NULL), ==, "Saved search “My search” to bookmarks");
    gchar* xml = bookmarks_xml();
    g_assert_nonnull(strstr(xml, "My search"));
    g_assert_null(strstr(xml, "  My search"));
    g_free(xml);
    gchar* id = last_id();
    g_assert_nonnull(id);
    gchar* path = deep_search_store_path(id);
    SavedDeepSearch* s = deep_search_store_load(path);
    g_assert_nonnull(s);
    g_assert_cmpstr(s->folder, ==, w.dir);
    g_assert_false(s->use_current_folder);
    g_assert_cmpstr(s->extensions, ==, "c, h");
    g_assert_cmpstr(s->min_size, ==, "1024");
    saved_deep_search_free(s);
    g_unlink(path);
    g_free(path);
    g_free(id);
    answer_clear(&a);
    world_free(&w);
}

static void test_current_folder(void) {
    if (no_display()) return;
    World w = world_new(TRUE);
    /* The check toggled: the explorer's folder, the name left empty: the default one */
    Answer a = {.win = GTK_WINDOW(w.win), .name = "   ", .toggle = TRUE, .response = APP_RESPONSE_OK};
    g_timeout_add(10, answer_dialog, &a);
    deep_search_bookmark_save(w.app);
    g_assert_cmpint(a.seen, ==, 1);
    g_assert_nonnull(strstr(a.hint_after, "current folder"));
    g_assert_cmpstr(a.hint_before, !=, a.hint_after);
    SavedDeepSearch cur;
    g_assert_true(deep_search_tab_read_saved(w.app, &cur));
    gchar* def = saved_deep_search_default_name(&cur);
    saved_deep_search_clear(&cur);
    g_assert_cmpstr(a.initial, ==, def);
    gchar* notice = g_strdup_printf("Saved search “%s” to bookmarks", def);
    g_assert_cmpstr(app_notice_get(w.app, NULL, NULL), ==, notice);
    g_free(notice);
    gchar* id = last_id();
    gchar* path = deep_search_store_path(id);
    SavedDeepSearch* s = deep_search_store_load(path);
    g_assert_nonnull(s);
    g_assert_true(s->use_current_folder);
    g_assert_null(s->folder);
    saved_deep_search_free(s);
    /* Opened: the search runs in the tab, the target taken */
    deep_search_tab_close(w.app);
    spin(50);
    w.app->deep_search_open_target = deep_search_target_make(id);
    deep_search_bookmark_open(w.app);
    spin(100);
    g_assert_null(w.app->deep_search_open_target);
    g_assert_nonnull(w.app->deep_search_page);
    SavedDeepSearch back;
    g_assert_true(deep_search_tab_read_saved(w.app, &back));
    g_assert_cmpstr(back.extensions, ==, "c, h");
    g_assert_cmpstr(back.min_size, ==, "1024");
    saved_deep_search_clear(&back);
    g_unlink(path);
    g_free(path);
    g_free(id);
    g_free(def);
    answer_clear(&a);
    world_free(&w);
}

static void test_cancel(void) {
    if (no_display()) return;
    World w = world_new(TRUE);
    gchar* before = bookmarks_xml();
    Answer a = {.win = GTK_WINDOW(w.win), .name = "Never", .toggle = FALSE, .response = APP_RESPONSE_CANCEL};
    g_timeout_add(10, answer_dialog, &a);
    deep_search_bookmark_save(w.app);
    g_assert_cmpint(a.seen, ==, 1);
    gchar* after = bookmarks_xml();
    g_assert_cmpstr(before, ==, after);
    g_assert_null(app_notice_get(w.app, NULL, NULL));
    g_free(before);
    g_free(after);
    answer_clear(&a);
    world_free(&w);
}

static void test_no_dialog(void) {
    if (no_display()) return;
    World w = world_new(FALSE);
    /* No Deep Search tab */
    Answer a = {.win = GTK_WINDOW(w.win), .name = NULL, .toggle = FALSE, .response = APP_RESPONSE_OK};
    guint id = g_timeout_add(10, answer_dialog, &a);
    deep_search_bookmark_save(w.app);
    spin(50);
    g_assert_cmpint(a.seen, ==, 0);
    g_source_remove(id);
    world_free(&w);
    /* No bookmarks */
    w = world_new(TRUE);
    bookmarks_free(w.app);
    a.win = GTK_WINDOW(w.win);
    id = g_timeout_add(10, answer_dialog, &a);
    deep_search_bookmark_save(w.app);
    spin(50);
    g_assert_cmpint(a.seen, ==, 0);
    g_source_remove(id);
    world_free(&w);
}

static void test_open_missing(void) {
    if (no_display()) return;
    World w = world_new(FALSE);
    deep_search_bookmark_open(NULL);
    Answer a = {.win = GTK_WINDOW(w.win), .name = NULL, .toggle = FALSE, .response = APP_RESPONSE_OK};
    g_timeout_add(10, answer_dialog, &a);
    w.app->deep_search_open_target = g_strdup("lookinfiles-search://0123456789abcdef");
    deep_search_bookmark_open(w.app);
    g_assert_cmpint(a.seen, ==, 1);
    g_assert_cmpstr(a.message, ==, "Could not open this saved search.");
    g_assert_null(w.app->deep_search_open_target);
    g_assert_null(w.app->deep_search_page);
    answer_clear(&a);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    gchar* home = g_dir_make_tmp("dsbm-home-XXXXXX", NULL);
    g_setenv("XDG_CONFIG_HOME", home, TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/deep_search_bookmark/save", test_save);
    g_test_add_func("/deep_search_bookmark/current_folder", test_current_folder);
    g_test_add_func("/deep_search_bookmark/cancel", test_cancel);
    g_test_add_func("/deep_search_bookmark/no_dialog", test_no_dialog);
    g_test_add_func("/deep_search_bookmark/open_missing", test_open_missing);
    gint rc = g_test_run();
    gchar* cmd = g_strdup_printf("rm -rf '%s'", home);
    (void)!system(cmd);
    g_free(cmd);
    g_free(home);
    return rc;
}
