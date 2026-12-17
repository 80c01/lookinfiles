/* Unit tests of theme (rust/lookin/src/theme/theme.rs and theme.css): the
 * saved theme applied (the default without theme.ini, a built-in one, a
 * user theme inheriting another, an unknown name falling back to the
 * default with a message, the user's fonts), the global stylesheet on the
 * widgets (framed buttons, file-type icon colours), a sheet of
 * theme_add_css() winning over it even when added before, and
 * theme_reload() following a palette change. The config directory is a
 * temporary one. Needs a display: skipped without one. */
#include "theme/theme.h"
#include "theme/palette.h"
#include "theme/fonts.h"
#include "theme/theme_store.h"
#include "display_test.h"
#include <glib/gstdio.h>

static gchar* config_dir;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void write_file(const gchar* path, const gchar* text) {
    gchar* dir = g_path_get_dirname(path);
    g_mkdir_with_parents(dir, 0700);
    g_free(dir);
    g_assert_true(g_file_set_contents(path, text, -1, NULL));
}

static void write_choice(const gchar* text) {
    gchar* path = theme_store_choice_path();
    if (text == NULL) g_unlink(path);
    else write_file(path, text);
    g_free(path);
}

static gchar* color_of(GtkWidget* w) {
    GdkRGBA c;
    gtk_widget_get_color(w, &c);
    return gdk_rgba_to_string(&c);
}

/* The colour of role as gdk_rgba_to_string() gives it */
static gchar* role_color(PaletteRole role) {
    GdkRGBA c;
    g_assert_true(gdk_rgba_parse(&c, palette_color(role)));
    return gdk_rgba_to_string(&c);
}

/* stderr of f(), through the printerr handler */
static GString* printed;
static void on_print(const gchar* text) {
    g_string_append(printed, text);
}

static void test_apply_saved(void) {
    if (no_display()) return;
    printed = g_string_new(NULL);
    GPrintFunc old = g_set_printerr_handler(on_print);
    /* No theme.ini: Dark Modern, dark */
    write_choice(NULL);
    g_assert_true(theme_apply_saved());
    g_assert_cmpstr(printed->str, ==, "");
    gchar* dark_window = g_strdup(palette_color(PAL_BG_WINDOW));
    /* A built-in light theme */
    write_choice("[Theme]\ncurrent=Light Modern\n");
    g_assert_false(theme_apply_saved());
    g_assert_cmpstr(palette_color(PAL_BG_WINDOW), !=, dark_window);
    /* A user theme inheriting it, one colour of its own */
    gchar* dir = theme_store_user_dir();
    gchar* file = g_build_filename(dir, "mine.ini", NULL);
    write_file(file, "[Theme]\nname=Mine\ninherits=Light Modern\n\n[Colors]\naccent=#123456\n");
    write_choice("[Theme]\ncurrent=Mine\n\n[Fonts]\nui_size=17\n");
    g_assert_false(theme_apply_saved());
    g_assert_cmpstr(palette_color(PAL_ACCENT), ==, "#123456");
    gchar* sizes = fonts_expand("@size_normal");
    g_assert_cmpstr(sizes, ==, "17px");
    g_free(sizes);
    g_assert_cmpstr(printed->str, ==, "");
    /* Unknown: the default, said on stderr; a broken file skipped */
    write_file(file, "no theme here\n");
    write_choice("[Theme]\ncurrent=Gone\n");
    g_assert_true(theme_apply_saved());
    g_assert_cmpstr(palette_color(PAL_BG_WINDOW), ==, dark_window);
    g_assert_nonnull(strstr(printed->str, "[ Theme skipped: "));
    g_assert_nonnull(strstr(printed->str, "[ Theme \"Gone\" not applied: "));
    g_set_printerr_handler(old);
    g_string_free(printed, TRUE);
    g_unlink(file);
    g_free(file);
    g_free(dir);
    g_free(dark_window);
    write_choice(NULL);
    theme_apply_saved();
}

static void test_sheets(void) {
    if (no_display()) return;
    write_choice(NULL);
    theme_apply_saved();
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    /* A button: the global sheet gives buttons a colour of its own */
    GtkWidget* dim = gtk_button_new_with_label("sheet");
    gtk_widget_add_css_class(dim, "test-theme-sheet");
    gtk_box_append(GTK_BOX(box), dim);
    GtkWidget* icon = gtk_image_new_from_icon_name("text-x-generic-symbolic");
    gtk_widget_add_css_class(icon, "file-type-icon");
    gtk_widget_add_css_class(icon, "ft-red");
    gtk_box_append(GTK_BOX(box), icon);
    GtkWidget* framed = gtk_button_new_with_label("Framed");
    gtk_box_append(GTK_BOX(box), framed);
    GtkWidget* win = display_test_window(box);
    /* A module's sheet added before the global one still wins over it */
    theme_add_css("button.test-theme-sheet { color: @accent; }\n");
    theme_add_css(NULL);
    apply_panel_borders();
    spin(30);
    gchar* want = role_color(PAL_ACCENT);
    gchar* got = color_of(dim);
    g_assert_cmpstr(got, ==, want);
    g_free(got);
    g_free(want);
    /* File-type icons take their role */
    want = role_color(PAL_ICON_RED);
    got = color_of(icon);
    g_assert_cmpstr(got, ==, want);
    g_free(got);
    g_free(want);
    /* Framed buttons: the theme's text colour */
    want = role_color(PAL_FG);
    got = color_of(framed);
    g_assert_cmpstr(got, ==, want);
    g_free(got);
    g_free(want);
    /* A palette change shows after theme_reload() */
    write_choice("[Theme]\ncurrent=Light Modern\n");
    theme_apply_saved();
    theme_reload();
    spin(30);
    want = role_color(PAL_ACCENT);
    got = color_of(dim);
    g_assert_cmpstr(got, ==, want);
    g_free(got);
    g_free(want);
    want = role_color(PAL_ICON_RED);
    got = color_of(icon);
    g_assert_cmpstr(got, ==, want);
    g_free(got);
    g_free(want);
    gtk_window_destroy(GTK_WINDOW(win));
    write_choice(NULL);
}

int main(int argc, char** argv) {
    /* Before GLib reads it: a config directory of the test's own */
    config_dir = g_dir_make_tmp("test-theme-XXXXXX", NULL);
    g_setenv("XDG_CONFIG_HOME", config_dir, TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/theme/apply_saved", test_apply_saved);
    g_test_add_func("/theme/sheets", test_sheets);
    int rc = g_test_run();
    gchar* argv_rm[] = {"rm", "-rf", config_dir, NULL};
    g_spawn_sync(NULL, argv_rm, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(config_dir);
    return rc;
}
