/* Unit tests for src/debug/debug_config.c */
#include "debug/debug_config.h"

#include <glib/gstdio.h>
#include <string.h>

static void test_defaults_and_store(void) {
    gchar* dir = g_dir_make_tmp("debug_config_XXXXXX", NULL);
    gchar* file = g_build_filename(dir, "sub", "debug.ini", NULL);
    DebugConfigStore* s = debug_config_store_new(file); /* missing: none */
    g_assert_false(debug_config_store_has(s, "/p"));
    DebugConfig* c = debug_config_store_get(s, "/p");
    g_assert_cmpstr(c->program, ==, "");
    g_assert_true(c->build_first);
    g_assert_true(c->just_my_code);
    g_assert_false(c->stop_on_entry);
    g_assert_false(debug_config_store_has(s, "/p")); /* defaults */
    g_assert_true(debug_config_store_get(s, "/p") == c);
    g_free(c->args);
    c->args = g_strdup("-v \"a b\"");
    g_free(c->env);
    c->env = g_strdup("LOG=debug");
    c->build_first = FALSE;
    debug_config_store_get(s, "/q"); /* left with the defaults: not written */
    g_assert_true(debug_config_store_has(s, "/p"));
    g_assert_true(debug_config_store_save(s, NULL));
    debug_config_store_free(s);
    gchar* text = NULL;
    g_assert_true(g_file_get_contents(file, &text, NULL, NULL));
    g_assert_nonnull(strstr(text, "[/p]"));
    g_assert_null(strstr(text, "[/q]"));
    g_free(text);
    s = debug_config_store_new(file);
    c = debug_config_store_get(s, "/p");
    g_assert_cmpstr(c->args, ==, "-v \"a b\"");
    g_assert_cmpstr(c->env, ==, "LOG=debug");
    g_assert_false(c->build_first);
    g_assert_true(c->just_my_code);
    debug_config_store_free(s);
    /* The file of the earlier versions: program and args only */
    g_assert_true(g_file_set_contents(file, "[/old]\nprogram=build/app\nargs=-x\n", -1, NULL));
    s = debug_config_store_new(file);
    c = debug_config_store_get(s, "/old");
    g_assert_cmpstr(c->program, ==, "build/app");
    g_assert_cmpstr(c->args, ==, "-x");
    g_assert_cmpstr(c->cwd, ==, "");
    g_assert_true(c->build_first);
    debug_config_store_free(s);
    g_remove(file);
    gchar* sub = g_path_get_dirname(file);
    g_rmdir(sub);
    g_rmdir(dir);
    g_free(sub);
    g_free(file);
    g_free(dir);
}

static void test_path(void) {
    g_assert_null(debug_config_path("/p", ""));
    g_assert_null(debug_config_path("/p", "  "));
    g_assert_null(debug_config_path("/p", NULL));
    gchar* p = debug_config_path("/p", "build/app");
    g_assert_cmpstr(p, ==, "/p/build/app");
    g_free(p);
    p = debug_config_path("/p", "./x/../y");
    g_assert_cmpstr(p, ==, "/p/y");
    g_free(p);
    p = debug_config_path("/p", "/usr/bin/x");
    g_assert_cmpstr(p, ==, "/usr/bin/x");
    g_free(p);
    p = debug_config_path("/p", "~/a");
    gchar* want = g_build_filename(g_get_home_dir(), "a", NULL);
    g_assert_cmpstr(p, ==, want);
    g_free(want);
    g_free(p);
}

static void test_split(void) {
    gchar** v = debug_config_split_args("", NULL);
    g_assert_nonnull(v);
    g_assert_null(v[0]);
    g_strfreev(v);
    v = debug_config_split_args("  -v 'a b' c\\ d ", NULL);
    g_assert_cmpstr(v[0], ==, "-v");
    g_assert_cmpstr(v[1], ==, "a b");
    g_assert_cmpstr(v[2], ==, "c d");
    g_assert_null(v[3]);
    g_strfreev(v);
    GError* err = NULL;
    g_assert_null(debug_config_split_args("\"open", &err));
    g_assert_nonnull(err);
    g_clear_error(&err);
    v = debug_config_split_env("A=1 B_2=\"x y\" C=", NULL);
    g_assert_cmpstr(v[0], ==, "A=1");
    g_assert_cmpstr(v[1], ==, "B_2=x y");
    g_assert_cmpstr(v[2], ==, "C=");
    g_assert_null(v[3]);
    g_strfreev(v);
    g_assert_null(debug_config_split_env("A=1 nope", &err));
    g_assert_nonnull(strstr(err->message, "nope"));
    g_clear_error(&err);
    g_assert_null(debug_config_split_env("1A=x", &err));
    g_clear_error(&err);
    g_assert_null(debug_config_split_env("=x", &err));
    g_clear_error(&err);
}

static void test_merge(void) {
    gchar** envp = g_new0(gchar*, 3);
    envp[0] = g_strdup("PATH=/bin");
    envp[1] = g_strdup("A=old");
    const gchar* pairs[] = { "A=new", "B=b=c", NULL };
    envp = debug_config_merge_env(envp, pairs);
    g_assert_cmpstr(g_environ_getenv(envp, "PATH"), ==, "/bin");
    g_assert_cmpstr(g_environ_getenv(envp, "A"), ==, "new");
    g_assert_cmpstr(g_environ_getenv(envp, "B"), ==, "b=c");
    g_strfreev(envp);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/debug_config/store", test_defaults_and_store);
    g_test_add_func("/debug_config/path", test_path);
    g_test_add_func("/debug_config/split", test_split);
    g_test_add_func("/debug_config/merge", test_merge);
    return g_test_run();
}
