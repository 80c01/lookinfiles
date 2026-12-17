/* Unit tests of diff_gutter (rust/lookin/src/widgets/diff_gutter.rs): the
 * gutter set on the view (once), its width with line numbers, the
 * debugger's marks (live gutters only) and the folds; the marks of a file
 * against its HEAD version, following the edits of an editor (after the
 * debounce) and dropped by a preview's change, as are its numbers;
 * a companion that goes away; nothing for a view without a gutter. Needs a
 * display: skipped without one. */
#include "widgets/diff_gutter.h"
#include "core/line_diff.h"
#include "display_test.h"

#include <git2.h>

typedef struct {
    GtkWidget* view;
    GtkWidget* win;
} View;

static View view_with_gutter(const gchar* text, gboolean live) {
    View v;
    v.view = gtk_text_view_new();
    gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(v.view)), text, -1);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), v.view);
    gtk_widget_set_size_request(scroll, 300, 200);
    diff_gutter_attach(v.view, live);
    v.win = display_test_window(scroll);
    return v;
}

/* The gutter's drawing area (the text view wraps it in a GtkTextViewChild) */
static GtkWidget* area_of(GtkWidget* view) {
    GtkWidget* child = gtk_text_view_get_gutter(GTK_TEXT_VIEW(view), GTK_TEXT_WINDOW_LEFT);
    return child != NULL ? gtk_widget_get_first_child(child) : NULL;
}

static gint width_of(GtkWidget* view) {
    gint w = 0;
    gtk_widget_get_size_request(area_of(view), &w, NULL);
    return w;
}

/* The main loop run for ms milliseconds */
static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* Spin until the view has marks (2 s at most): their number */
static guint wait_marks(GtkWidget* view) {
    guint n = 0;
    gint64 end = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    while (diff_gutter_get_marks(view, &n) == NULL && g_get_monotonic_time() < end) spin(5);
    return n;
}

static void test_attach(void) {
    if (no_display()) return;
    View v = view_with_gutter("a\nb\n", TRUE);
    GtkWidget* area = area_of(v.view);
    g_assert_true(GTK_IS_DRAWING_AREA(area));
    g_assert_cmpint(width_of(v.view), ==, DIFF_GUTTER_WIDTH);
    g_assert_true(gtk_widget_get_can_target(area));
    /* Once: a second attach keeps the first gutter */
    diff_gutter_attach(v.view, FALSE);
    g_assert_true(area_of(v.view) == area);
    g_assert_true(gtk_widget_get_can_target(area));
    guint n = 9;
    g_assert_null(diff_gutter_get_marks(v.view, &n));
    g_assert_cmpuint(n, ==, 0);
    gtk_window_destroy(GTK_WINDOW(v.win));

    View p = view_with_gutter("a\n", FALSE);
    g_assert_false(gtk_widget_get_can_target(area_of(p.view)));
    gtk_window_destroy(GTK_WINDOW(p.win));
}

static void test_numbers(void) {
    if (no_display()) return;
    View v = view_with_gutter("1\n2\n3\n", TRUE);
    g_assert_false(diff_gutter_get_line_numbers(v.view));
    diff_gutter_set_line_numbers(v.view, 0);
    g_assert_true(diff_gutter_get_line_numbers(v.view));
    PangoLayout* layout = gtk_widget_create_pango_layout(v.view, "0");
    gint digit = 0;
    pango_layout_get_pixel_size(layout, &digit, NULL);
    g_object_unref(layout);
    /* Two digits at least, padding of 8 on each side */
    g_assert_cmpint(width_of(v.view), ==, 8 + 2 * digit + 8 + DIFF_GUTTER_WIDTH);
    /* An editor's numbers follow the text: 100 lines, three digits */
    GString* many = g_string_new(NULL);
    for (gint i = 0; i < 120; i++) g_string_append(many, "x\n");
    gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(v.view)), many->str, -1);
    g_string_free(many, TRUE);
    g_assert_cmpint(width_of(v.view), ==, 8 + 3 * digit + 8 + DIFF_GUTTER_WIDTH);
    diff_gutter_set_line_numbers(v.view, -5);
    g_assert_false(diff_gutter_get_line_numbers(v.view));
    g_assert_cmpint(width_of(v.view), ==, DIFF_GUTTER_WIDTH);
    gtk_window_destroy(GTK_WINDOW(v.win));

    /* A preview's change hides them */
    View p = view_with_gutter("1\n2\n", FALSE);
    diff_gutter_set_line_numbers(p.view, 1);
    g_assert_true(diff_gutter_get_line_numbers(p.view));
    gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(p.view)), "other", -1);
    g_assert_false(diff_gutter_get_line_numbers(p.view));
    gtk_window_destroy(GTK_WINDOW(p.win));
}

static guint some_mark(GtkTextView* view, gint line, gpointer data) {
    (void)view;
    (void)data;
    return line == 0 ? DIFF_GUTTER_MARK_BREAKPOINT : 0;
}

static guint some_fold(GtkTextView* view, gint line, gpointer data) {
    (void)view;
    (void)data;
    return line == 0 ? DIFF_GUTTER_FOLD_OPEN : DIFF_GUTTER_FOLD_NONE;
}

static void on_click(GtkTextView* view, gint line, gpointer data) {
    (void)view;
    (void)line;
    (void)data;
}

static void test_columns(void) {
    if (no_display()) return;
    View live = view_with_gutter("a\nb\n", TRUE);
    View preview = view_with_gutter("a\nb\n", FALSE);
    /* The debugger's column: live gutters only */
    diff_gutter_set_mark_funcs(some_mark, on_click, NULL);
    g_assert_cmpint(width_of(live.view), ==, 14 + DIFF_GUTTER_WIDTH);
    g_assert_cmpint(width_of(preview.view), ==, DIFF_GUTTER_WIDTH);
    cairo_surface_t* s = display_test_render(area_of(live.view));
    g_assert_cmpint(display_test_painted(s), >, 0);
    cairo_surface_destroy(s);
    diff_gutter_set_mark_funcs(NULL, NULL, NULL);
    g_assert_cmpint(width_of(live.view), ==, DIFF_GUTTER_WIDTH);
    /* The folds: per view */
    diff_gutter_set_fold_funcs(preview.view, some_fold, on_click, NULL);
    g_assert_cmpint(width_of(preview.view), ==, 14 + DIFF_GUTTER_WIDTH);
    g_assert_cmpint(width_of(live.view), ==, DIFF_GUTTER_WIDTH);
    diff_gutter_set_fold_funcs(preview.view, NULL, on_click, NULL);
    g_assert_cmpint(width_of(preview.view), ==, DIFF_GUTTER_WIDTH);
    /* Nothing drawn without a column or a mark */
    s = display_test_render(area_of(preview.view));
    g_assert_cmpint(display_test_painted(s), ==, 0);
    cairo_surface_destroy(s);
    gtk_window_destroy(GTK_WINDOW(live.win));
    gtk_window_destroy(GTK_WINDOW(preview.win));
}

/* A repository in a new folder with file.txt committed as text */
static gchar* repo_with(const gchar* text) {
    gchar* dir = g_dir_make_tmp("test_diff_gutter-XXXXXX", NULL);
    git_repository* repo = NULL;
    g_assert_cmpint(git_repository_init(&repo, dir, 0), ==, 0);
    gchar* path = g_build_filename(dir, "file.txt", NULL);
    g_assert_true(g_file_set_contents(path, text, -1, NULL));
    git_index* index = NULL;
    git_oid tree_id, commit_id;
    git_tree* tree = NULL;
    git_signature* sig = NULL;
    g_assert_cmpint(git_repository_index(&index, repo), ==, 0);
    g_assert_cmpint(git_index_add_bypath(index, "file.txt"), ==, 0);
    g_assert_cmpint(git_index_write(index), ==, 0);
    g_assert_cmpint(git_index_write_tree(&tree_id, index), ==, 0);
    git_index_free(index);
    g_assert_cmpint(git_tree_lookup(&tree, repo, &tree_id), ==, 0);
    g_assert_cmpint(git_signature_now(&sig, "Ada", "ada@example.org"), ==, 0);
    g_assert_cmpint(git_commit_create(&commit_id, repo, "HEAD", sig, sig, NULL, "m", tree, 0, NULL), ==, 0);
    git_signature_free(sig);
    git_tree_free(tree);
    git_repository_free(repo);
    g_free(dir);
    return path;
}

static void remove_repo(gchar* path) {
    gchar* dir = g_path_get_dirname(path);
    gchar* argv[] = {"rm", "-rf", dir, NULL};
    g_spawn_sync(NULL, argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(dir);
    g_free(path);
}

static void test_marks(void) {
    if (no_display()) return;
    gchar* path = repo_with("one\ntwo\nthree\n");
    View v = view_with_gutter("one\nTWO\nthree\nfour\n", TRUE);
    GtkWidget* companion = gtk_drawing_area_new();
    g_object_ref_sink(companion);
    diff_gutter_add_companion(v.view, companion);
    diff_gutter_set_file(v.view, path);
    guint n = wait_marks(v.view);
    const guint8* marks = diff_gutter_get_marks(v.view, &n);
    g_assert_cmpuint(n, >=, 4);
    g_assert_cmpuint(marks[0], ==, 0);
    g_assert_cmpuint(marks[1] & LINE_DIFF_MODIFIED, !=, 0);
    g_assert_cmpuint(marks[2], ==, 0);
    g_assert_cmpuint(marks[3] & LINE_DIFF_ADDED, !=, 0);
    /* The companion goes: its pointer is dropped */
    g_object_unref(companion);
    /* An editor's edit: the marks follow after the debounce, not before */
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(v.view));
    gtk_text_buffer_set_text(b, "one\ntwo\nthree\n", -1);
    spin(100);
    marks = diff_gutter_get_marks(v.view, &n);
    g_assert_nonnull(marks);
    g_assert_cmpuint(marks[1] & LINE_DIFF_MODIFIED, !=, 0);
    spin(300);
    marks = diff_gutter_get_marks(v.view, &n);
    for (guint i = 0; marks != NULL && i < n; i++) g_assert_cmpuint(marks[i], ==, 0);
    /* NULL clears them */
    gtk_text_buffer_set_text(b, "x\n", -1);
    diff_gutter_set_file(v.view, NULL);
    g_assert_null(diff_gutter_get_marks(v.view, &n));
    spin(400);
    g_assert_null(diff_gutter_get_marks(v.view, &n));
    gtk_window_destroy(GTK_WINDOW(v.win));

    /* A preview's change drops the file */
    View p = view_with_gutter("ONE\n", FALSE);
    diff_gutter_set_file(p.view, path);
    g_assert_cmpuint(wait_marks(p.view), >, 0);
    gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(p.view)), "one\ntwo\nthree\n", -1);
    g_assert_null(diff_gutter_get_marks(p.view, &n));
    spin(400);
    g_assert_null(diff_gutter_get_marks(p.view, &n));
    gtk_window_destroy(GTK_WINDOW(p.win));
    spin(50);
    remove_repo(path);
}

static void test_no_gutter(void) {
    if (no_display()) return;
    GtkWidget* view = g_object_ref_sink(gtk_text_view_new());
    diff_gutter_set_file(view, "/nowhere");
    diff_gutter_set_line_numbers(view, 1);
    diff_gutter_add_companion(view, view);
    diff_gutter_set_fold_funcs(view, some_fold, on_click, NULL);
    guint n = 3;
    g_assert_null(diff_gutter_get_marks(view, &n));
    g_assert_cmpuint(n, ==, 0);
    g_assert_false(diff_gutter_get_line_numbers(view));
    g_assert_null(gtk_text_view_get_gutter(GTK_TEXT_VIEW(view), GTK_TEXT_WINDOW_LEFT));
    diff_gutter_refresh_all();
    diff_gutter_queue_draw_all();
    g_object_unref(view);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    git_libgit2_init();
    g_test_add_func("/diff_gutter/attach", test_attach);
    g_test_add_func("/diff_gutter/numbers", test_numbers);
    g_test_add_func("/diff_gutter/columns", test_columns);
    g_test_add_func("/diff_gutter/marks", test_marks);
    g_test_add_func("/diff_gutter/no_gutter", test_no_gutter);
    return g_test_run();
}
