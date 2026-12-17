/* Unit tests of icon_sets (rust/lookin/src/theme/icon_sets.rs): the user
 * folder, the list (built-in sets, then user ones, sorted, no duplicates,
 * invalid names and plain files left out), a set put on the icon theme's
 * resource path (built in) or search path (user set with lookin-set-*.svg
 * files) and taken off again, unknown and empty sets. Needs a display:
 * skipped without one. XDG_CONFIG_HOME is a folder of the test. */
#include "theme/icon_sets.h"
#include "display_test.h"

#include <glib/gstdio.h>

static gchar* config;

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

static gchar* icons_dir(const gchar* name) {
    return g_build_filename(config, "lookinfiles", "icons", name, NULL);
}

static void make_set(const gchar* name, gboolean with_icon) {
    gchar* dir = icons_dir(name);
    g_mkdir_with_parents(dir, 0755);
    gchar* file = g_build_filename(dir, with_icon ? "lookin-set-folder-symbolic.svg" : "readme.txt", NULL);
    g_file_set_contents(file, "<svg xmlns=\"http://www.w3.org/2000/svg\"/>", -1, NULL);
    g_free(file);
    g_free(dir);
}

/* Count of entries of path list v equal to s */
static gint count_in(gchar** v, const gchar* s) {
    gint n = 0;
    for (gsize i = 0; v != NULL && v[i] != NULL; i++) n += g_strcmp0(v[i], s) == 0;
    return n;
}

static gint resources_with(const gchar* s) {
    gchar** v = gtk_icon_theme_get_resource_path(gtk_icon_theme_get_for_display(gdk_display_get_default()));
    gint n = count_in(v, s);
    g_strfreev(v);
    return n;
}

static gint search_with(const gchar* s) {
    gchar** v = gtk_icon_theme_get_search_path(gtk_icon_theme_get_for_display(gdk_display_get_default()));
    gint n = count_in(v, s);
    g_strfreev(v);
    return n;
}

static void test_user_dir(void) {
    gchar* d = icon_sets_user_dir();
    gchar* want = g_build_filename(config, "lookinfiles", "icons", NULL);
    g_assert_cmpstr(d, ==, want);
    g_free(want);
    g_free(d);
}

static void test_list(void) {
    if (no_display()) return;
    make_set("mine", TRUE);
    make_set("desktop", TRUE); /* a built-in name: listed once */
    make_set("bad name", TRUE);
    gchar* plain = icons_dir("plain");
    g_file_set_contents(plain, "x", -1, NULL);
    gchar** list = icon_sets_list();
    gchar* joined = g_strjoinv(",", list);
    g_assert_cmpstr(joined, ==, "desktop,mine,phosphor,textmode");
    g_free(joined);
    g_strfreev(list);
    g_free(plain);
}

static void test_builtin(void) {
    if (no_display()) return;
    icon_sets_use("phosphor");
    g_assert_cmpstr(icon_sets_current(), ==, "phosphor");
    g_assert_cmpint(resources_with("/org/lookin/iconsets/phosphor"), ==, 1);
    /* Another set takes its place */
    icon_sets_use("textmode");
    g_assert_cmpstr(icon_sets_current(), ==, "textmode");
    g_assert_cmpint(resources_with("/org/lookin/iconsets/phosphor"), ==, 0);
    g_assert_cmpint(resources_with("/org/lookin/iconsets/textmode"), ==, 1);
    icon_sets_use("textmode");
    g_assert_cmpint(resources_with("/org/lookin/iconsets/textmode"), ==, 1);
    icon_sets_use("default");
    g_assert_null(icon_sets_current());
    g_assert_cmpint(resources_with("/org/lookin/iconsets/textmode"), ==, 0);
}

static void test_user_set(void) {
    if (no_display()) return;
    make_set("mine", TRUE);
    gchar* dir = icons_dir("mine");
    icon_sets_use("mine");
    g_assert_cmpstr(icon_sets_current(), ==, "mine");
    g_assert_cmpint(search_with(dir), ==, 1);
    /* A user folder without icons: warned about, the built-in set used */
    make_set("phosphor", FALSE);
    g_test_expect_message(NULL, G_LOG_LEVEL_WARNING, "icon set \"phosphor\": * has no lookin-set-<icon>.svg file, ignored");
    icon_sets_use("phosphor");
    g_test_assert_expected_messages();
    g_assert_cmpstr(icon_sets_current(), ==, "phosphor");
    g_assert_cmpint(search_with(dir), ==, 0);
    g_assert_cmpint(resources_with("/org/lookin/iconsets/phosphor"), ==, 1);
    /* Unknown: warned about, the default icons */
    g_test_expect_message(NULL, G_LOG_LEVEL_WARNING, "icon set \"nope\" not found*");
    icon_sets_use("nope");
    g_test_assert_expected_messages();
    g_assert_null(icon_sets_current());
    g_assert_cmpint(resources_with("/org/lookin/iconsets/phosphor"), ==, 0);
    /* An invalid name is the default, without a warning */
    icon_sets_use("mine");
    icon_sets_use("a/b");
    g_assert_null(icon_sets_current());
    g_assert_cmpint(search_with(dir), ==, 0);
    g_free(dir);
}

int main(int argc, char** argv) {
    config = g_dir_make_tmp("test-icon-sets-XXXXXX", NULL);
    g_setenv("XDG_CONFIG_HOME", config, TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/icon_sets/user_dir", test_user_dir);
    g_test_add_func("/icon_sets/list", test_list);
    g_test_add_func("/icon_sets/builtin", test_builtin);
    g_test_add_func("/icon_sets/user_set", test_user_set);
    gint status = g_test_run();
    remove_tree(config);
    return status;
}
