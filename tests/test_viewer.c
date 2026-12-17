/* Unit tests of viewer (rust/lookin/src/preview/viewer.rs and
 * viewer_text.rs) on files of the test: a text file previewed (its text
 * without the final line break, the code font, no wrap, kind and encoding
 * in the preview state), Markdown rendered and raw, binary data as a hex
 * dump, a missing file, a text past PREVIEW_THRESHOLD cut with its header,
 * UTF-16 and Latin-1 converted, the cached preview shown at once when a
 * file comes back, a mailbox's pages stepped with PgDn / PgUp, m switching
 * raw, the scrolling keys and functions, the preview following the
 * explorer's selection (a file, a folder's overview, a placeholder, a row
 * without file: its summary, the Preview tab brought in front), a reload,
 * viewer_explorer_focused(). The worker's end is polled (5 s at most).
 * Needs a display: skipped without one. */
#include "preview/viewer.h"
#include "widgets/color_column.h"
#include "preview/preview_state.h"
#include "explorer/explorer_tree.h"
#include "explorer/explorer_row.h"
#include "core/app_events.h"
#include "core/file_types.h"
#include "explorer/fs_watch.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

typedef struct {
    GtkWidget* win;
    GtkWidget* view;
    AppData* app;
    gchar* dir;
    GString* events;
} World;

static World* current;

static void on_status(AppData* app) { (void)app; g_string_append(current->events, "[status]"); }
static void on_layout(AppData* app) { (void)app; g_string_append(current->events, "[layout]"); }

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* The job done: no one but the app holds the preview's cancellable */
static void wait_job(World* w) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end) {
        GCancellable* c = w->app->preview_cancellable;
        if (c == NULL || G_OBJECT(c)->ref_count == 1) break;
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    g_assert_true(w->app->preview_cancellable == NULL || G_OBJECT(w->app->preview_cancellable)->ref_count == 1);
    spin(20);
}

static void on_close_tab(AppData* app) { (void)app; g_string_append(current->events, "[close]"); }

static World world_new(void) {
    World w = { 0 };
    g_setenv("LANGUAGE", "C", TRUE);
    w.dir = g_dir_make_tmp("test-viewer-XXXXXX", NULL);
    w.events = g_string_new(NULL);
    w.win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w.win), 700, 400);
    w.view = gtk_text_view_new();
    w.app = g_new0(AppData, 1);
    w.app->window = GTK_WINDOW(w.win);
    w.app->text_view = w.view;
    w.app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.view));
    GtkWidget* sw = gtk_scrolled_window_new();
    gtk_widget_set_hexpand(sw, TRUE);
    gtk_widget_set_vexpand(sw, TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), w.view);
    w.app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(w.app->notebook), color_column_wrap(sw, w.view), gtk_label_new("Preview"));
    w.app->settings.color_column = 80;
    gtk_notebook_append_page(GTK_NOTEBOOK(w.app->notebook), gtk_label_new("other"), gtk_label_new("Other"));
    w.app->tree = explorer_tree_new();
    w.app->tree_view = explorer_tree_get_widget(w.app->tree);
    GtkWidget* tsw = gtk_scrolled_window_new();
    gtk_widget_set_size_request(tsw, 150, 200);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(tsw), w.app->tree_view);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(box), tsw);
    gtk_box_append(GTK_BOX(box), w.app->notebook);
    gtk_window_set_child(GTK_WINDOW(w.win), box);
    gtk_window_present(GTK_WINDOW(w.win));
    app_events_subscribe(w.app, APP_EVENT_STATUS_CHANGED, on_status);
    app_events_subscribe(w.app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    app_events_subscribe(w.app, APP_EVENT_CLOSE_TAB, on_close_tab);
    w.app->selection_changed_id =
        g_signal_connect(w.app->tree, "selection-changed", G_CALLBACK(on_selection_changed), w.app);
    spin(50);
    return w;
}

static void world_free(World* w) {
    g_signal_handler_disconnect(w->app->tree, w->app->selection_changed_id);
    if (w->app->preview_cancellable != NULL) {
        g_cancellable_cancel(w->app->preview_cancellable);
        wait_job(w);
        g_clear_object(&w->app->preview_cancellable);
    }
    spin(80); /* a pending selection's frame wait */
    monitor_file(w->app, NULL);
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(30);
    g_object_unref(w->app->tree);
    preview_state_free(w->app);
    app_events_free(w->app);
    /* The AppData kept: a watch's source may still hold it */
    gchar* argv[] = { "chmod", "-R", "u+rwx", w->dir, NULL };
    g_spawn_sync(NULL, argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    gchar* rm[] = { "rm", "-rf", w->dir, NULL };
    g_spawn_sync(NULL, rm, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(w->dir);
    g_string_free(w->events, TRUE);
}

static gchar* make(World* w, const gchar* name, const gchar* data, gssize len) {
    gchar* path = g_build_filename(w->dir, name, NULL);
    g_assert_true(g_file_set_contents(path, data, len, NULL));
    return path;
}

static gchar* text_of(World* w) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(w->app->buffer, &a, &b);
    return gtk_text_buffer_get_slice(w->app->buffer, &a, &b, TRUE);
}

static void load(World* w, const gchar* path) {
    gchar* name = g_path_get_basename(path);
    load_file_content(w->app, name, path);
    preview_state_set_file(w->app, path, name);
    g_free(name);
    wait_job(w);
}

static void assert_text(World* w, const gchar* want) {
    gchar* t = text_of(w);
    g_assert_cmpstr(t, ==, want);
    g_free(t);
}

static gboolean has_tag(World* w, const gchar* text, const gchar* tag) {
    gchar* t = text_of(w);
    const gchar* at = strstr(t, text);
    gboolean found = FALSE;
    if (at != NULL) {
        GtkTextIter it;
        gtk_text_buffer_get_iter_at_offset(w->app->buffer, &it, (gint)g_utf8_pointer_to_offset(t, at));
        GtkTextTag* tt = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(w->app->buffer), tag);
        found = tt != NULL && gtk_text_iter_has_tag(&it, tt);
    }
    g_free(t);
    return found;
}

static void test_files(void) {
    if (no_display()) return;
    World w = world_new();
    current = &w;
    /* Text: without its final line break, the code font, no wrap */
    gchar* a = make(&w, "a.txt", "hello\nworld\n", -1);
    load(&w, a);
    assert_text(&w, "hello\nworld");
    g_assert_cmpint(preview_state_kind(w.app), ==, FILE_KIND_TEXT);
    g_assert_cmpstr(preview_state_encoding(w.app), ==, "UTF-8");
    g_assert_true(gtk_text_view_get_monospace(GTK_TEXT_VIEW(w.view)));
    g_assert_cmpint(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(w.view)), ==, GTK_WRAP_NONE);
    /* Markdown rendered, then raw */
    gchar* md = make(&w, "doc.md", "# Title\n\nSome *text*.\n", -1);
    load(&w, md);
    gchar* t = text_of(&w);
    g_assert_nonnull(strstr(t, "Title"));
    g_assert_null(strstr(t, "# Title"));
    g_assert_null(strstr(t, "*text*"));
    g_free(t);
    g_assert_true(has_tag(&w, "Title", "md_h1"));
    g_assert_cmpint(preview_state_kind(w.app), ==, FILE_KIND_MARKDOWN);
    g_assert_false(gtk_text_view_get_monospace(GTK_TEXT_VIEW(w.view)));
    g_assert_cmpint(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(w.view)), ==, GTK_WRAP_WORD_CHAR);
    preview_state_set_raw(w.app, TRUE);
    load(&w, md);
    assert_text(&w, "# Title\n\nSome *text*.");
    preview_state_set_raw(w.app, FALSE);
    /* Binary data: a hex dump */
    gchar* bin = make(&w, "data.bin", "\x01\x02\x03\x00\xff binary", 12);
    load(&w, bin);
    t = text_of(&w);
    g_assert_nonnull(strstr(t, "01 02 03 00 ff"));
    g_free(t);
    /* Code (a shebang of no known language too) gets the colour column, plain text not */
    color_column_set(w.view, 0);
    gchar* plain = make(&w, "plain", "hi there\n", -1);
    load(&w, plain);
    g_assert_cmpint(color_column_get(w.view), ==, 0);
    g_free(plain);
    gchar* tool = make(&w, "tool", "#!/opt/zork-interp\nhi there\n", -1);
    load(&w, tool);
    g_assert_cmpint(color_column_get(w.view), ==, 80);
    g_free(tool);
    /* Big binary data: its first PREVIEW_BYTES dumped */
    gchar* bigbin_data = g_malloc(100000);
    for (gint i = 0; i < 100000; i++) bigbin_data[i] = (gchar)(i % 7 == 0 ? 0 : 0xf0 + i % 9);
    gchar* bigbin = make(&w, "big.bin", bigbin_data, 100000);
    g_free(bigbin_data);
    load(&w, bigbin);
    t = text_of(&w);
    g_assert_nonnull(strstr(t, "Showing the first 65.5")); /* then a no-break space, "kB" */
    g_free(t);
    g_free(bigbin);
    /* Missing */
    gchar* missing = g_build_filename(w.dir, "missing.txt", NULL);
    load(&w, missing);
    assert_text(&w, "[ Cannot read: missing.txt ]");
    /* Past PREVIEW_THRESHOLD: cut, with its header */
    GString* big = g_string_new(NULL);
    for (gint i = 0; big->len < PREVIEW_THRESHOLD + 1000; i++) g_string_append_printf(big, "line %d\n", i);
    gchar* bp = make(&w, "big.txt", big->str, (gssize)big->len);
    gchar* size = g_strdup_printf("[ PREVIEW ] big.txt (%" G_GSIZE_FORMAT " bytes total)\nLarge file: %u bytes shown, ",
                                  big->len, PREVIEW_BYTES);
    load(&w, bp);
    t = text_of(&w);
    g_assert_true(g_str_has_prefix(t, size));
    g_assert_nonnull(strstr(t, "\nline 0\nline 1\n"));
    g_assert_null(strstr(t, "line 60000\n"));
    g_free(t);
    g_free(size);
    g_string_free(big, TRUE);
    /* UTF-16 and Latin-1: converted */
    gchar* u16 = make(&w, "u16.txt", "\xff\xfeh\0i\0\n\0", 8);
    load(&w, u16);
    assert_text(&w, "hi");
    g_assert_cmpstr(preview_state_encoding(w.app), !=, "UTF-8");
    gchar* lat = make(&w, "lat.txt", "caf\xe9 cr\xe8me br\xfbl\xe9" "e\n", -1);
    load(&w, lat);
    assert_text(&w, "café crème brûlée");
    g_assert_cmpstr(preview_state_encoding(w.app), ==, "Windows-1252");
    gchar* bom = make(&w, "bom.txt", "\xef\xbb\xbfwith bom\n", -1);
    load(&w, bom);
    g_assert_cmpstr(preview_state_encoding(w.app), ==, "UTF-8 BOM");
    /* Back to a file seen before: its cached preview drawn at once */
    gchar* name = g_path_get_basename(a);
    load_file_content(w.app, name, a);
    assert_text(&w, "hello\nworld");
    wait_job(&w);
    g_free(name);
    /* A file shown again after a change: read again */
    preview_state_set_file(w.app, a, "a.txt");
    g_file_set_contents(a, "changed\n", -1, NULL);
    viewer_reload_preview(w.app);
    wait_job(&w);
    assert_text(&w, "changed");
    /* The state without a name: reloaded under the file's own */
    preview_state_set_file(w.app, md, NULL);
    viewer_reload_preview(w.app);
    wait_job(&w);
    t = text_of(&w);
    g_assert_nonnull(strstr(t, "Title"));
    g_assert_null(strstr(t, "# Title"));
    g_free(t);
    for (gchar** p = (gchar*[]){ a, md, bin, missing, bp, u16, lat, bom, NULL }; *p != NULL; p++) g_free(*p);
    world_free(&w);
}

static gboolean key(World* w, guint keyval, GdkModifierType mods) {
    return on_viewer_key_press(NULL, keyval, 0, mods, w->app);
}

static void test_keys(void) {
    if (no_display()) return;
    World w = world_new();
    current = &w;
    /* A mailbox: its pages stepped with PgDn / PgUp */
    gchar* src = g_build_filename("tests", "fixtures", "mail", "mboxcl.mbox", NULL);
    gchar* data = NULL;
    gsize len = 0;
    g_assert_true(g_file_get_contents(src, &data, &len, NULL));
    gchar* mbox = make(&w, "box.mbox", data, (gssize)len);
    g_free(data);
    g_free(src);
    load(&w, mbox);
    guint pages = preview_state_pages(w.app);
    if (pages > 0) {
        g_assert_cmpuint(preview_state_page(w.app), ==, 0);
        g_assert_true(key(&w, GDK_KEY_Page_Down, 0));
        wait_job(&w);
        g_assert_cmpuint(preview_state_page(w.app), ==, 1);
        g_assert_true(key(&w, GDK_KEY_Page_Up, 0));
        wait_job(&w);
        g_assert_cmpuint(preview_state_page(w.app), ==, 0);
        g_assert_true(key(&w, GDK_KEY_Page_Up, 0)); /* at the first: stays */
        g_assert_cmpuint(preview_state_page(w.app), ==, 0);
        /* Raw: PgDn scrolls the text, the page stays */
        g_assert_true(key(&w, GDK_KEY_m, 0));
        wait_job(&w);
        g_assert_true(key(&w, GDK_KEY_Page_Down, 0));
        wait_job(&w);
        g_assert_cmpuint(preview_state_page(w.app), ==, 0);
        g_assert_true(key(&w, GDK_KEY_m, 0));
        wait_job(&w);
    }
    /* m: raw and back, the layout told */
    gchar* md = make(&w, "doc.md", "# Title\n", -1);
    load(&w, md);
    g_string_truncate(w.events, 0);
    g_assert_true(key(&w, GDK_KEY_m, 0));
    g_assert_true(preview_state_raw(w.app));
    wait_job(&w);
    assert_text(&w, "# Title");
    g_assert_nonnull(strstr(w.events->str, "[layout]"));
    g_assert_true(key(&w, GDK_KEY_m, 0));
    g_assert_false(preview_state_raw(w.app));
    wait_job(&w);
    /* Not on plain text */
    gchar* a = make(&w, "a.txt", "a\n", -1);
    load(&w, a);
    g_assert_false(key(&w, GDK_KEY_m, 0));
    g_assert_false(preview_state_raw(w.app));
    /* Scrolling: the keys and the functions */
    GString* lines = g_string_new(NULL);
    for (gint i = 0; i < 400; i++) g_string_append_printf(lines, "row %d\n", i);
    gchar* lp = make(&w, "long.txt", lines->str, (gssize)lines->len);
    g_string_free(lines, TRUE);
    load(&w, lp);
    spin(100);
    GtkAdjustment* v = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w.view));
    g_assert_cmpfloat(gtk_adjustment_get_value(v), ==, 0.0);
    viewer_scroll_lines(w.app, 3);
    gdouble three = gtk_adjustment_get_value(v);
    g_assert_cmpfloat(three, >, 0.0);
    viewer_scroll_lines(w.app, -3);
    g_assert_cmpfloat(gtk_adjustment_get_value(v), ==, 0.0);
    viewer_scroll_page(w.app, 1);
    g_assert_cmpfloat(gtk_adjustment_get_value(v), ==, gtk_adjustment_get_page_size(v));
    viewer_scroll_page(w.app, -1);
    g_assert_cmpfloat(gtk_adjustment_get_value(v), ==, 0.0);
    g_assert_true(key(&w, GDK_KEY_Down, 0));
    g_assert_cmpfloat(gtk_adjustment_get_value(v), ==, three / 3);
    g_assert_true(key(&w, GDK_KEY_Up, 0));
    g_assert_cmpfloat(gtk_adjustment_get_value(v), ==, 0.0);
    viewer_goto(w.app, FALSE);
    gint64 cap = g_get_monotonic_time() + 3 * G_USEC_PER_SEC; /* the view validates its lines as it goes */
    while (gtk_adjustment_get_value(v) < gtk_adjustment_get_upper(v) / 2 && g_get_monotonic_time() < cap) spin(10);
    g_assert_cmpfloat(gtk_adjustment_get_value(v), >=, gtk_adjustment_get_upper(v) / 2);
    spin(200);
    viewer_goto(w.app, TRUE);
    cap = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
    while (gtk_adjustment_get_value(v) > 20.0 && g_get_monotonic_time() < cap) spin(10);
    g_assert_cmpfloat(gtk_adjustment_get_value(v), <=, 20.0); /* its first line in view (under the padding) */
    /* End: the last line; Home: the first */
    g_assert_true(key(&w, GDK_KEY_End, 0));
    cap = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
    while (gtk_adjustment_get_value(v) < gtk_adjustment_get_upper(v) / 2 && g_get_monotonic_time() < cap) spin(10);
    g_assert_cmpfloat(gtk_adjustment_get_value(v), >=, gtk_adjustment_get_upper(v) / 2);
    spin(200);
    g_assert_true(key(&w, GDK_KEY_Home, 0));
    cap = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
    while (gtk_adjustment_get_value(v) > 20.0 && g_get_monotonic_time() < cap) spin(10);
    g_assert_cmpfloat(gtk_adjustment_get_value(v), <=, 20.0);
    /* Vim keys: Ctrl+W c closes the tab */
    w.app->default_editor_mode = EDITOR_MODE_VIM;
    g_string_truncate(w.events, 0);
    g_assert_true(key(&w, GDK_KEY_w, GDK_CONTROL_MASK));
    g_assert_true(key(&w, GDK_KEY_c, 0));
    g_assert_cmpstr(w.events->str, ==, "[close]");
    w.app->default_editor_mode = EDITOR_MODE_NOTEPAD;
    /* Left / Right: the text view's own */
    g_assert_false(key(&w, GDK_KEY_Left, 0));
    /* An unknown key: not the viewer's */
    g_assert_false(key(&w, GDK_KEY_y, 0));
    for (gchar** p = (gchar*[]){ mbox, md, a, lp, NULL }; *p != NULL; p++) g_free(*p);
    world_free(&w);
}

static ExplorerRow* add_row(World* w, guint pos, gboolean container, const gchar* type, const gchar* name,
                            const gchar* path) {
    return explorer_row_insert(explorer_tree_get_root(w->app->tree), pos, container, type, name, name, path);
}

/* Select row, then wait for the explorer's frame and the preview's job */
static void select_row_now(World* w, ExplorerRow* row) {
    g_assert_true(explorer_tree_select(w->app->tree, row));
    spin(300); /* the explorer's frame (50 ms at most), under load too */
    wait_job(w);
}

static void test_selection(void) {
    if (no_display()) return;
    World w = world_new();
    current = &w;
    gchar* a = make(&w, "a.txt", "alpha\n", -1);
    gchar* b = make(&w, "b.txt", "beta\n", -1);
    gchar* sub = g_build_filename(w.dir, "sub", NULL);
    g_mkdir(sub, 0755);
    ExplorerRow* ra = add_row(&w, 0, FALSE, "file", "a.txt", a);
    ExplorerRow* rb = add_row(&w, 1, FALSE, "file", "b.txt", b);
    ExplorerRow* rs = add_row(&w, 2, TRUE, "dir", "sub", sub);
    ExplorerRow* rp = add_row(&w, 3, FALSE, "-", "(empty)", "");
    ExplorerRow* rh = add_row(&w, 4, FALSE, "container_hint", "No containers", "docker");
    ExplorerRow* rn = add_row(&w, 5, FALSE, "note", "My note", a);
    /* A file: previewed, the Preview tab in front, the file watched */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(w.app->notebook), 1);
    g_string_truncate(w.events, 0);
    select_row_now(&w, ra);
    assert_text(&w, "alpha");
    g_assert_cmpstr(preview_state_path(w.app), ==, a);
    g_assert_cmpstr(preview_state_name(w.app), ==, "a.txt");
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(w.app->notebook)), ==, 0);
    /* the status again once the content gave the file's type */
    g_assert_cmpstr(w.events->str, ==, "[layout][status][status]");
    /* Another: raw and zoom reset for another name */
    preview_state_set_raw(w.app, TRUE);
    preview_state_set_zoom(w.app, 2.0);
    select_row_now(&w, rb);
    assert_text(&w, "beta");
    g_assert_false(preview_state_raw(w.app));
    g_assert_cmpfloat(preview_state_zoom(w.app), ==, 1.0);
    /* Two rows in a row: only the last one previewed */
    explorer_tree_select(w.app->tree, ra);
    explorer_tree_select(w.app->tree, rb);
    spin(300);
    wait_job(&w);
    assert_text(&w, "beta");
    /* A folder: its overview, no file in the state */
    select_row_now(&w, rs);
    gchar* t = text_of(&w);
    g_assert_nonnull(strstr(t, "sub\n"));
    g_assert_nonnull(strstr(t, "(empty)"));
    g_free(t);
    g_assert_null(preview_state_path(w.app));
    /* Reloaded: the overview again */
    gtk_text_buffer_set_text(w.app->buffer, "", 0);
    viewer_reload_preview(w.app);
    wait_job(&w);
    t = text_of(&w);
    g_assert_nonnull(strstr(t, "sub\n"));
    g_free(t);
    /* A placeholder: nothing previewed, the status told */
    gtk_text_buffer_set_text(w.app->buffer, "kept", -1);
    g_string_truncate(w.events, 0);
    select_row_now(&w, rp);
    assert_text(&w, "kept");
    g_assert_cmpstr(w.events->str, ==, "[status]");
    /* A row without a file: its summary, no file in the state */
    select_row_now(&w, rh);
    assert_text(&w, "No containers\n");
    g_assert_true(gtk_text_view_get_monospace(GTK_TEXT_VIEW(w.view)));
    g_assert_null(preview_state_path(w.app));
    /* A note: its kind from its file's name */
    select_row_now(&w, rn);
    assert_text(&w, "alpha");
    g_assert_cmpstr(preview_state_name(w.app), ==, "a.txt");
    /* The same row again, unchanged: not read again */
    gtk_text_buffer_set_text(w.app->buffer, "same", -1);
    select_row_now(&w, rb);
    select_row_now(&w, rb);
    assert_text(&w, "beta");
    /* Shown from the editor: the explorer's row comes back when it has the
     * focus, the page in front left alone */
    gchar* c = make(&w, "c.txt", "gamma\n", -1);
    load(&w, c);
    assert_text(&w, "gamma");
    preview_state_set_from_editor(w.app);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(w.app->notebook), 1);
    viewer_explorer_focused(w.app);
    wait_job(&w);
    assert_text(&w, "beta");
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(w.app->notebook)), ==, 1);
    viewer_show_preview_page(w.app);
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(w.app->notebook)), ==, 0);
    viewer_show_preview_page(NULL);
    /* Not from the editor: nothing */
    gtk_text_buffer_set_text(w.app->buffer, "left", -1);
    viewer_explorer_focused(w.app);
    wait_job(&w);
    assert_text(&w, "left");
    for (gchar** p = (gchar*[]){ a, b, c, sub, NULL }; *p != NULL; p++) g_free(*p);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/viewer/files", test_files);
    g_test_add_func("/viewer/keys", test_keys);
    g_test_add_func("/viewer/selection", test_selection);
    return g_test_run();
}
