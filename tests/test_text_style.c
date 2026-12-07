/* Unit tests of text_style (rust/lookin/src/theme/text_style.rs):
 * monospace, padding, the viewer background, code names, the languages of
 * the viewer and of editor buffers, the Dark+ scheme written from the
 * palette and refreshed on a dark or light base. Needs a display: skipped
 * without one. XDG_CACHE_HOME and XDG_DATA_HOME are a folder of the test,
 * with an Org-mode language of its own (the program writes the real one,
 * orgmode_install_gtksourceview_spec(), not part of this test). */
#include "theme/text_style.h"
#include "theme/palette.h"
#include "display_test.h"

#include <glib/gstdio.h>
#ifdef HAVE_GSV
#include <gtksourceview/gtksource.h>
#endif

static gchar* cache;

static void remove_tree(const gchar* path) {
    GDir* d = g_dir_open(path, 0, NULL);
    if (d == NULL) {
        g_remove(path);
        return;
    }
    const gchar* e;
    while ((e = g_dir_read_name(d)) != NULL) {
        gchar* p = g_build_filename(path, e, NULL);
        remove_tree(p);
        g_free(p);
    }
    g_dir_close(d);
    g_rmdir(path);
}

static void test_view(void) {
    if (no_display()) return;
    GtkWidget* v = g_object_ref_sink(gtk_text_view_new());
    set_view_monospace(v, TRUE);
    g_assert_true(gtk_widget_has_css_class(v, "code-font"));
    g_assert_true(gtk_text_view_get_monospace(GTK_TEXT_VIEW(v)));
    set_view_monospace(v, FALSE);
    g_assert_false(gtk_widget_has_css_class(v, "code-font"));
    g_assert_false(gtk_text_view_get_monospace(GTK_TEXT_VIEW(v)));
    set_view_monospace(NULL, TRUE);
    set_view_text_padding(v);
    g_assert_cmpint(gtk_text_view_get_left_margin(GTK_TEXT_VIEW(v)), ==, PREVIEW_TEXT_PADDING_X);
    g_assert_cmpint(gtk_text_view_get_right_margin(GTK_TEXT_VIEW(v)), ==, PREVIEW_TEXT_PADDING_X + TEXT_SCROLLBAR_CLEARANCE);
    g_assert_cmpint(gtk_text_view_get_top_margin(GTK_TEXT_VIEW(v)), ==, PREVIEW_TEXT_PADDING_Y);
    g_assert_cmpint(gtk_text_view_get_bottom_margin(GTK_TEXT_VIEW(v)), ==, PREVIEW_TEXT_PADDING_Y + TEXT_SCROLLBAR_CLEARANCE);
    apply_viewer_background(v);
    g_assert_cmpstr(gtk_widget_get_name(v), ==, "viewer");
    g_object_unref(v);
}

static void test_code_file(void) {
    if (no_display()) return;
    g_assert_true(is_code_file("main.C"));
    g_assert_true(is_code_file("dir/x.Svelte"));
    g_assert_true(is_code_file("MAKEFILE"));
    g_assert_true(is_code_file("cmakelists.txt"));
    g_assert_true(is_code_file("run.log"));
    g_assert_false(is_code_file(NULL));
    g_assert_false(is_code_file("photo.jpeg"));
}

#ifdef HAVE_GSV
static const gchar* lang_of(GtkTextBuffer* b) {
    GtkSourceLanguage* l = gtk_source_buffer_get_language(GTK_SOURCE_BUFFER(b));
    return l != NULL ? gtk_source_language_get_id(l) : NULL;
}

static void test_languages(void) {
    if (no_display()) return;
    GtkTextBuffer* b = GTK_TEXT_BUFFER(gtk_source_buffer_new(NULL));
    apply_buffer_language(b, "a.c", FALSE);
    g_assert_cmpstr(lang_of(b), ==, "c");
    g_assert_true(gtk_source_buffer_get_highlight_syntax(GTK_SOURCE_BUFFER(b)));
    /* An .org file without org: plain text */
    apply_buffer_language(b, "notes.org", FALSE);
    g_assert_null(lang_of(b));
    g_assert_false(gtk_source_buffer_get_highlight_syntax(GTK_SOURCE_BUFFER(b)));
    apply_buffer_language(b, "a.c", TRUE);
    g_assert_cmpstr(lang_of(b), ==, "org");
    apply_buffer_language(b, NULL, FALSE);
    g_assert_null(lang_of(b));
    GtkTextBuffer* plain = gtk_text_buffer_new(NULL);
    apply_buffer_language(plain, "a.c", FALSE);
    apply_buffer_language(NULL, "a.c", FALSE);

    AppData* app = g_malloc0(sizeof(AppData));
    app->buffer = b;
    g_assert_true(apply_viewer_language(app, "tool.sh", NULL));
    g_assert_cmpstr(lang_of(b), ==, "sh");
    /* The content type given wins (a script without extension) */
    g_assert_true(apply_viewer_language(app, "tool", "text/x-python"));
    g_assert_nonnull(lang_of(b));
    g_assert_cmpstr(lang_of(b), !=, "sh");
    g_assert_false(apply_viewer_language(app, NULL, NULL));
    g_assert_null(lang_of(b));
    g_assert_false(gtk_source_buffer_get_highlight_syntax(GTK_SOURCE_BUFFER(b)));
    /* A plain buffer: the language is still reported */
    app->buffer = plain;
    g_assert_true(apply_viewer_language(app, "a.c", NULL));
    g_free(app);
    g_object_unref(plain);
    g_object_unref(b);
}

static gchar* scheme_file(void) {
    gchar* path = g_build_filename(cache, "lookinfiles", "scheme", "vscode-dark.xml", NULL);
    gchar* text = NULL;
    g_file_get_contents(path, &text, NULL, NULL);
    g_free(path);
    return text;
}

static gchar* text_background(GtkTextBuffer* b) {
    GtkSourceStyleScheme* s = gtk_source_buffer_get_style_scheme(GTK_SOURCE_BUFFER(b));
    g_assert_nonnull(s);
    g_assert_cmpstr(gtk_source_style_scheme_get_id(s), ==, "vscode-dark");
    gchar* bg = NULL;
    g_object_get(gtk_source_style_scheme_get_style(s, "text"), "background", &bg, NULL);
    return bg;
}

static void test_scheme(void) {
    if (no_display()) return;
    palette_reset();
    GtkTextBuffer* b = GTK_TEXT_BUFFER(gtk_source_buffer_new(NULL));
    GtkWidget* v = g_object_ref_sink(gtk_text_view_new());
    apply_vscode_scheme(b, v);
    g_assert_cmpstr(gtk_widget_get_name(v), ==, "viewer");
    gchar* bg = text_background(b);
    g_assert_cmpstr(bg, ==, palette_color(PAL_BG_VIEW));
    g_free(bg);
    gchar* xml = scheme_file();
    g_assert_nonnull(strstr(xml, "parent-scheme=\"Adwaita-dark\""));
    g_assert_null(strstr(xml, "@bg_view"));
    g_free(xml);
    /* A new palette on a light base: written again, set on the buffer */
    palette_set(PAL_BG_VIEW, "#fafafa");
    text_style_refresh_scheme(FALSE);
    bg = text_background(b);
    g_assert_cmpstr(bg, ==, "#fafafa");
    g_free(bg);
    xml = scheme_file();
    g_assert_nonnull(strstr(xml, "parent-scheme=\"Adwaita\""));
    g_free(xml);
    /* A dropped buffer is forgotten */
    g_object_unref(b);
    text_style_refresh_scheme(TRUE);
    xml = scheme_file();
    g_assert_nonnull(strstr(xml, "parent-scheme=\"Adwaita-dark\""));
    g_free(xml);
    g_object_unref(v);
    palette_reset();
}
#endif

int main(int argc, char** argv) {
    cache = g_dir_make_tmp("test-text-style-XXXXXX", NULL);
    g_setenv("XDG_CACHE_HOME", cache, TRUE);
    g_setenv("XDG_DATA_HOME", cache, TRUE);
    gchar* specs = g_build_filename(cache, "gtksourceview-5", "language-specs", NULL);
    g_mkdir_with_parents(specs, 0755);
    gchar* org = g_build_filename(specs, "org.lang", NULL);
    g_file_set_contents(org,
                        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"
                        "<language id=\"org\" name=\"Org\" version=\"2.0\" _section=\"Markup\">\n"
                        "  <metadata><property name=\"globs\">*.org</property></metadata>\n"
                        "  <definitions>\n"
                        "    <context id=\"org\"><include>\n"
                        "      <context id=\"title\"><match>^#\\+TITLE:</match></context>\n"
                        "    </include></context>\n"
                        "  </definitions>\n"
                        "</language>\n",
                        -1, NULL);
    g_free(org);
    g_free(specs);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/text_style/view", test_view);
    g_test_add_func("/text_style/code_file", test_code_file);
#ifdef HAVE_GSV
    g_test_add_func("/text_style/languages", test_languages);
    g_test_add_func("/text_style/scheme", test_scheme);
#endif
    gint status = g_test_run();
    remove_tree(cache);
    return status;
}
