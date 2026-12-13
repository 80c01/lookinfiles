/* Unit tests of preview_state (rust/lookin/src/preview/preview_state.rs):
 * what the preview shows. */
#include "preview/preview_state.h"

static void test_defaults(void) {
    AppData app = {0};
    g_assert_null(preview_state_path(&app));
    g_assert_null(preview_state_name(&app));
    g_assert_cmpint(preview_state_kind(&app), ==, FILE_KIND_TEXT);
    g_assert_false(preview_state_raw(&app));
    g_assert_cmpfloat(preview_state_zoom(&app), ==, 1.0);
    g_assert_cmpuint(preview_state_pages(&app), ==, 0);
    preview_state_free(&app);
}

static void test_file(void) {
    AppData app = {0};
    preview_state_set_file(&app, "/tmp/a.txt", "a.txt");
    g_assert_cmpstr(preview_state_path(&app), ==, "/tmp/a.txt");
    g_assert_cmpstr(preview_state_name(&app), ==, "a.txt");
    /* The current values given back */
    preview_state_set_file(&app, preview_state_path(&app), preview_state_name(&app));
    g_assert_cmpstr(preview_state_path(&app), ==, "/tmp/a.txt");
    g_assert_cmpstr(preview_state_name(&app), ==, "a.txt");
    preview_state_set_file(&app, NULL, "ignored");
    g_assert_null(preview_state_path(&app));
    g_assert_null(preview_state_name(&app));
    g_assert_cmpfloat(preview_state_zoom(&app), ==, 1.0);
    preview_state_free(&app);
    g_assert_null(app.preview_state);
}

static void test_detected(void) {
    AppData app = {0};
    static const gchar utf8[] = "UTF-8";
    g_assert_true(preview_state_set_detected(&app, FILE_KIND_MARKDOWN, utf8, "text/markdown"));
    g_assert_false(preview_state_set_detected(&app, FILE_KIND_MARKDOWN, utf8, "text/markdown"));
    g_assert_cmpint(preview_state_kind(&app), ==, FILE_KIND_MARKDOWN);
    g_assert_true(preview_state_encoding(&app) == utf8);
    g_assert_cmpstr(preview_state_content_type(&app), ==, "text/markdown");
    g_assert_true(preview_state_set_detected(&app, FILE_KIND_MARKDOWN, utf8, NULL));
    g_assert_null(preview_state_content_type(&app));
    preview_state_free(&app);
}

static void test_page(void) {
    AppData app = {0};
    preview_state_set_page(&app, 3, 5);
    g_assert_cmpuint(preview_state_page(&app), ==, 3);
    g_assert_cmpuint(preview_state_pages(&app), ==, 5);
    preview_state_set_page(&app, preview_state_page(&app), 2);
    g_assert_cmpuint(preview_state_page(&app), ==, 2);
    preview_state_set_raw(&app, TRUE);
    preview_state_set_zoom(&app, 2.5);
    g_assert_true(preview_state_raw(&app));
    g_assert_cmpfloat(preview_state_zoom(&app), ==, 2.5);
    preview_state_free(&app);
}

static void test_null_app(void) {
    g_assert_null(preview_state_path(NULL));
    g_assert_null(preview_state_name(NULL));
    g_assert_false(preview_state_from_editor(NULL));
    g_assert_cmpint(preview_state_kind(NULL), ==, FILE_KIND_TEXT);
    g_assert_null(preview_state_content_type(NULL));
    g_assert_null(preview_state_encoding(NULL));
    g_assert_false(preview_state_raw(NULL));
    g_assert_cmpfloat(preview_state_zoom(NULL), ==, 1.0);
    g_assert_false(preview_state_slides(NULL));
    g_assert_cmpuint(preview_state_page(NULL), ==, 0);
    g_assert_cmpuint(preview_state_pages(NULL), ==, 0);
    preview_state_free(NULL);
}

static void test_flags(void) {
    AppData app = {0};
    g_assert_false(preview_state_from_editor(&app));
    g_assert_false(preview_state_slides(&app));
    g_assert_null(preview_state_encoding(&app));
    g_assert_null(preview_state_content_type(&app));
    /* Set after the file, cleared by the next file */
    preview_state_set_file(&app, "/tmp/a.txt", "a.txt");
    preview_state_set_from_editor(&app);
    g_assert_true(preview_state_from_editor(&app));
    preview_state_set_file(&app, "/tmp/b.txt", "b.txt");
    g_assert_false(preview_state_from_editor(&app));
    preview_state_set_from_editor(&app);
    preview_state_set_file(&app, NULL, NULL);
    g_assert_false(preview_state_from_editor(&app));
    /* A file with no name */
    preview_state_set_file(&app, "/tmp/c.txt", NULL);
    g_assert_cmpstr(preview_state_path(&app), ==, "/tmp/c.txt");
    g_assert_null(preview_state_name(&app));
    /* Any true value is TRUE */
    preview_state_set_slides(&app, 7);
    g_assert_cmpint(preview_state_slides(&app), ==, TRUE);
    preview_state_set_raw(&app, 5);
    g_assert_cmpint(preview_state_raw(&app), ==, TRUE);
    preview_state_set_slides(&app, FALSE);
    g_assert_false(preview_state_slides(&app));
    preview_state_set_raw(&app, FALSE);
    g_assert_false(preview_state_raw(&app));
    /* Each of the three detected values alone is a change */
    static const gchar utf8[] = "UTF-8", latin1[] = "ISO-8859-1";
    g_assert_true(preview_state_set_detected(&app, FILE_KIND_TEXT, utf8, "text/plain"));
    g_assert_true(preview_state_set_detected(&app, FILE_KIND_MARKDOWN, utf8, "text/plain"));
    g_assert_true(preview_state_set_detected(&app, FILE_KIND_MARKDOWN, latin1, "text/plain"));
    g_assert_true(preview_state_encoding(&app) == latin1);
    gchar* same = g_strdup("text/plain"); /* another copy: compared by text */
    g_assert_false(preview_state_set_detected(&app, FILE_KIND_MARKDOWN, latin1, same));
    g_free(same);
    g_assert_true(preview_state_set_detected(&app, FILE_KIND_MARKDOWN, latin1, "text/x-c"));
    g_assert_cmpint(preview_state_kind(&app), ==, FILE_KIND_MARKDOWN);
    g_assert_cmpstr(preview_state_content_type(&app), ==, "text/x-c");
    /* The page clamped; the zoom kept as given */
    preview_state_set_page(&app, 9, 4);
    g_assert_cmpuint(preview_state_page(&app), ==, 4);
    g_assert_cmpuint(preview_state_pages(&app), ==, 4);
    preview_state_set_page(&app, 0, 0);
    g_assert_cmpuint(preview_state_page(&app), ==, 0);
    preview_state_set_zoom(&app, 0.25);
    g_assert_cmpfloat(preview_state_zoom(&app), ==, 0.25);
    /* Freed: the defaults again */
    preview_state_free(&app);
    g_assert_null(app.preview_state);
    g_assert_cmpint(preview_state_kind(&app), ==, FILE_KIND_TEXT);
    g_assert_cmpfloat(preview_state_zoom(&app), ==, 1.0);
    preview_state_free(&app);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/preview_state/defaults", test_defaults);
    g_test_add_func("/preview_state/file", test_file);
    g_test_add_func("/preview_state/detected", test_detected);
    g_test_add_func("/preview_state/page", test_page);
    g_test_add_func("/preview_state/null_app", test_null_app);
    g_test_add_func("/preview_state/flags", test_flags);
    return g_test_run();
}
