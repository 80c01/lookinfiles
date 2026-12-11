/* Unit tests of preview_tagbar (rust/lookin/src/preview/preview_tagbar.rs):
 * the headings of the buffer's heading tags listed (one per line of a
 * range, in order) after the refresh delay, with the entries handed over
 * while their owner is not cancelled, the keys (o, Ctrl+K Ctrl+O, a
 * modifier alone keeping the chord) saving the preference, toggle and
 * set_shown / set_wanted, a row activated moving the cursor and the focus,
 * no tagbar: every call a no-op. Waits poll, up to a few seconds. Needs a
 * display: skipped without one. */
#include "preview/preview_tagbar.h"
#include "code/code_outline_tree.h"
#include "core/app_events.h"
#include "core/settings_store.h"
#include "display_test.h"

#include <glib/gstdio.h>

static gint layouts;

static void on_layout(AppData* app) {
    (void)app;
    layouts++;
}

static gboolean wait_for(gboolean (*cond)(gpointer), gpointer data) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (!cond(data) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    return cond(data);
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* view;
    GtkWidget* paned;
    GtkTextBuffer* buffer;
} Fixture;

static void setup(Fixture* f, gboolean pref) {
    layouts = 0;
    f->app = g_new0(AppData, 1);
    app_events_subscribe(f->app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    f->app->settings.preview_tagbar = pref;
    f->app->preview_cancellable = g_cancellable_new();
    f->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(f->win), 800, 400);
    f->view = gtk_text_view_new();
    GtkWidget* sw = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), f->view);
    f->paned = preview_tagbar_wrap(f->app, sw, f->view);
    g_assert_true(GTK_IS_PANED(f->paned));
    gtk_window_set_child(GTK_WINDOW(f->win), f->paned);
    f->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(f->view));
    gtk_text_buffer_create_tag(f->buffer, "md_h1", NULL);
    gtk_text_buffer_create_tag(f->buffer, "md_h2", NULL);
    gtk_text_buffer_create_tag(f->buffer, "bold", NULL);
    gtk_window_present(GTK_WINDOW(f->win));
}

static void teardown(Fixture* f) {
    gtk_window_destroy(GTK_WINDOW(f->win));
    spin(20);
    g_assert_null(f->app->preview_tagbar_state);
    g_object_unref(f->app->preview_cancellable);
    app_events_free(f->app);
    g_free(f->app);
}

static void insert(Fixture* f, const gchar* text, const gchar* tag) {
    GtkTextIter end;
    gtk_text_buffer_get_end_iter(f->buffer, &end);
    gtk_text_buffer_insert_with_tags_by_name(f->buffer, &end, text, -1, tag, NULL);
}

static void fill(Fixture* f) {
    gtk_text_buffer_set_text(f->buffer, "", 0);
    insert(f, "Title\n", "md_h1");
    for (gint i = 0; i < 40; i++) insert(f, "body line\n", NULL);
    insert(f, "Part\nTwo lines\n", "md_h2");
    insert(f, "bold, not a heading\n", "bold");
    for (gint i = 0; i < 40; i++) insert(f, "more body\n", NULL);
}

/* The list view under w */
static GtkWidget* find_list(GtkWidget* w) {
    if (GTK_IS_LIST_VIEW(w)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_list(c);
        if (found != NULL) return found;
    }
    return NULL;
}

/* The focus of the window in w (or w itself) */
static gboolean focus_in(Fixture* f, GtkWidget* w) {
    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(f->win));
    return focus != NULL && (focus == w || gtk_widget_is_ancestor(focus, w));
}

static guint rows(AppData* app) {
    GtkWidget* list = preview_tagbar_list(app);
    if (list == NULL) return 0;
    return g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list))));
}

static gboolean shown(gpointer data) {
    return preview_tagbar_shown(data);
}

static gboolean hidden(gpointer data) {
    return !preview_tagbar_shown(data);
}

static gboolean three_rows(gpointer data) {
    return rows(data) == 3;
}

static gboolean one_row(gpointer data) {
    return rows(data) == 1;
}

static gboolean four_rows(gpointer data) {
    return rows(data) == 4;
}

/* The preference saved in settings.ini, -1 without the file */
static gint saved_pref(void) {
    gchar* path = settings_store_path();
    gint out = -1;
    if (g_file_test(path, G_FILE_TEST_EXISTS)) {
        Settings st;
        settings_store_load(path, &st);
        out = st.preview_tagbar;
    }
    g_free(path);
    return out;
}

static void test_headings(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f, TRUE);
    g_assert_false(preview_tagbar_available(f.app));
    g_assert_false(preview_tagbar_shown(f.app));
    g_assert_true(preview_tagbar_wanted(f.app));
    fill(&f);
    /* Not at once: after the refresh delay */
    g_assert_false(preview_tagbar_shown(f.app));
    g_assert_true(preview_tagbar_available(f.app));
    g_assert_true(wait_for(shown, f.app));
    /* "Title", then the two lines of "Part" */
    g_assert_cmpuint(rows(f.app), ==, 3);

    /* Entries handed over, listed while their owner is not cancelled */
    GPtrArray* e = code_outline_entries_new();
    g_ptr_array_add(e, code_outline_heading_new("Bookmark", 3, 20));
    preview_tagbar_set_outline(f.app, f.app->preview_cancellable, e);
    g_ptr_array_unref(e);
    g_assert_true(wait_for(four_rows, f.app));
    /* In the order of the lines: Title, Bookmark, Part, Two lines */
    static const gint lines[] = { 0, 20, 41, 42 };
    for (guint i = 0; i < G_N_ELEMENTS(lines); i++) {
        g_signal_emit_by_name(preview_tagbar_list(f.app), "activate", i);
        GtkTextIter at;
        gtk_text_buffer_get_iter_at_mark(f.buffer, &at, gtk_text_buffer_get_insert(f.buffer));
        g_assert_cmpint(gtk_text_iter_get_line(&at), ==, lines[i]);
    }
    g_cancellable_cancel(f.app->preview_cancellable);
    fill(&f);
    /* Listed again without it (the pane keeps "Title" collapsed: expanded
     * here) */
    g_assert_true(wait_for(one_row, f.app));
    GListModel* model = G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(preview_tagbar_list(f.app))));
    GtkTreeListRow* title = g_list_model_get_item(model, 0);
    gtk_tree_list_row_set_expanded(title, TRUE);
    g_object_unref(title);
    g_assert_true(wait_for(three_rows, f.app));

    /* A row activated: the cursor on its line, the focus in the text */
    GtkWidget* list = preview_tagbar_list(f.app);
    gtk_widget_grab_focus(list);
    g_signal_emit_by_name(list, "activate", 1);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(f.buffer, &it, gtk_text_buffer_get_insert(f.buffer));
    g_assert_cmpint(gtk_text_iter_get_line(&it), ==, 41);
    g_assert_true(focus_in(&f, f.view));

    /* Toggle: hidden, the focus in the text; not saved */
    gchar* path = settings_store_path();
    g_unlink(path);
    preview_tagbar_toggle(f.app);
    g_assert_false(preview_tagbar_shown(f.app));
    g_assert_false(preview_tagbar_wanted(f.app));
    g_assert_cmpint(f.app->settings.preview_tagbar, ==, TRUE);
    g_assert_cmpint(layouts, ==, 1);
    g_assert_false(g_file_test(path, G_FILE_TEST_EXISTS));
    /* Off: the buffer is not followed (the hidden list keeps its rows),
     * read again when turned on */
    GtkWidget* hidden_list = find_list(f.paned);
    g_assert_nonnull(hidden_list);
    guint before = g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(hidden_list))));
    g_assert_cmpuint(before, >, 0);
    gtk_text_buffer_set_text(f.buffer, "", 0);
    spin(200);
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(hidden_list)))), ==,
                     before);
    preview_tagbar_toggle(f.app);
    g_assert_false(preview_tagbar_shown(f.app)); /* no headings */
    g_assert_true(preview_tagbar_wanted(f.app));
    g_assert_false(preview_tagbar_available(f.app));
    g_assert_null(preview_tagbar_list(f.app));
    g_free(path);
    teardown(&f);
}

static void test_keys(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f, FALSE);
    fill(&f);
    spin(200);
    g_assert_false(preview_tagbar_shown(f.app));
    gchar* path = settings_store_path();
    g_unlink(path);
    /* o: shown, the focus in the list, saved */
    g_assert_true(preview_tagbar_key(f.app, GDK_KEY_o, 0));
    g_assert_true(preview_tagbar_shown(f.app));
    g_assert_true(focus_in(&f, preview_tagbar_list(f.app)));
    g_assert_cmpint(f.app->settings.preview_tagbar, ==, TRUE);
    g_assert_cmpint(saved_pref(), ==, TRUE);
    g_assert_cmpint(layouts, ==, 1);
    /* Not with a modifier, not in a nav prefix */
    g_assert_false(preview_tagbar_key(f.app, GDK_KEY_o, GDK_ALT_MASK));
    f.app->nav_prefix = 1;
    g_assert_false(preview_tagbar_key(f.app, GDK_KEY_o, 0));
    f.app->nav_prefix = 0;
    g_assert_false(preview_tagbar_key(f.app, GDK_KEY_x, 0));
    /* Ctrl+K, Shift alone, Ctrl+O: hidden, saved */
    g_assert_true(preview_tagbar_key(f.app, GDK_KEY_k, GDK_CONTROL_MASK));
    g_assert_false(preview_tagbar_key(f.app, GDK_KEY_Shift_L, GDK_CONTROL_MASK));
    g_assert_false(preview_tagbar_key(f.app, GDK_KEY_Control_R, GDK_CONTROL_MASK));
    g_assert_false(preview_tagbar_key(f.app, GDK_KEY_Hyper_R, GDK_CONTROL_MASK));
    g_assert_true(preview_tagbar_key(f.app, GDK_KEY_O, GDK_CONTROL_MASK | GDK_SHIFT_MASK) == TRUE);
    /* Ctrl+Shift+O is not Ctrl+O: the chord ends without a toggle */
    g_assert_true(preview_tagbar_shown(f.app));
    g_assert_true(preview_tagbar_key(f.app, GDK_KEY_K, GDK_CONTROL_MASK));
    g_assert_true(preview_tagbar_key(f.app, GDK_KEY_o, GDK_CONTROL_MASK));
    g_assert_true(wait_for(hidden, f.app));
    g_assert_cmpint(f.app->settings.preview_tagbar, ==, FALSE);
    g_assert_true(focus_in(&f, f.view));
    g_assert_cmpint(saved_pref(), ==, FALSE);
    /* Ctrl+K then another key: taken, nothing */
    g_assert_true(preview_tagbar_key(f.app, GDK_KEY_k, GDK_CONTROL_MASK));
    g_assert_true(preview_tagbar_key(f.app, GDK_KEY_x, 0));
    g_assert_false(preview_tagbar_shown(f.app));

    /* set_shown: the preference too, not saved; set_wanted: not it */
    preview_tagbar_set_shown(f.app, TRUE);
    g_assert_true(preview_tagbar_shown(f.app));
    g_assert_cmpint(f.app->settings.preview_tagbar, ==, TRUE);
    g_assert_cmpint(saved_pref(), ==, FALSE);
    preview_tagbar_set_wanted(f.app, FALSE);
    g_assert_false(preview_tagbar_shown(f.app));
    g_assert_cmpint(f.app->settings.preview_tagbar, ==, TRUE);
    preview_tagbar_place(f.app);
    g_unlink(path);
    g_free(path);
    teardown(&f);
}

static void test_none(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    g_assert_false(preview_tagbar_key(app, GDK_KEY_o, 0));
    preview_tagbar_set_outline(app, NULL, NULL);
    preview_tagbar_toggle(app);
    g_assert_false(preview_tagbar_available(app));
    g_assert_false(preview_tagbar_shown(app));
    g_assert_false(preview_tagbar_wanted(app));
    app->settings.preview_tagbar = TRUE;
    g_assert_true(preview_tagbar_wanted(app));
    preview_tagbar_set_wanted(app, FALSE);
    preview_tagbar_set_shown(app, FALSE);
    g_assert_false(app->settings.preview_tagbar);
    preview_tagbar_place(app);
    g_assert_null(preview_tagbar_list(app));
    g_assert_false(preview_tagbar_wanted(NULL));
    g_assert_false(preview_tagbar_key(NULL, GDK_KEY_o, 0));
    g_free(app);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    gchar* dir = g_dir_make_tmp("preview-tagbar-XXXXXX", NULL);
    g_setenv("XDG_CONFIG_HOME", dir, TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/preview_tagbar/headings", test_headings);
    g_test_add_func("/preview_tagbar/keys", test_keys);
    g_test_add_func("/preview_tagbar/none", test_none);
    int status = g_test_run();
    const gchar* rm_argv[] = { "rm", "-rf", dir, NULL };
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(dir);
    return status;
}
