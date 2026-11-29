/* Unit tests for src/debug/debug_launch.c */
#include "debug/debug_launch.h"

#include <glib/gstdio.h>
#include <string.h>
#include <utime.h>

static const gchar* const* installed;

static gchar* fake_find(const gchar* program) {
    for (gint i = 0; installed != NULL && installed[i] != NULL; i++) {
        if (strcmp(installed[i], program) == 0) return g_strconcat("/usr/bin/", program, NULL);
    }
    return NULL;
}

static void test_kind(void) {
    g_assert_cmpint(debug_launch_kind("/p/main.c"), ==, DEBUG_KIND_NATIVE);
    g_assert_cmpint(debug_launch_kind("/p/src/lib.RS"), ==, DEBUG_KIND_NATIVE);
    g_assert_cmpint(debug_launch_kind("/p/a.cpp"), ==, DEBUG_KIND_NATIVE);
    g_assert_cmpint(debug_launch_kind("/p/x.py"), ==, DEBUG_KIND_PYTHON);
    g_assert_cmpint(debug_launch_kind("/p/notes.md"), ==, DEBUG_KIND_NONE);
    g_assert_cmpint(debug_launch_kind("/p.d/Makefile"), ==, DEBUG_KIND_NONE);
    g_assert_cmpint(debug_launch_kind(NULL), ==, DEBUG_KIND_NONE);
}

static void test_adapter(void) {
    gchar** argv = NULL;
    gchar* name = NULL;
    const gchar* both[] = { "gdb", "lldb-dap", "python3", NULL };
    installed = both;
    g_assert_cmpint(debug_launch_adapter(DEBUG_KIND_NATIVE, fake_find, &argv, &name), ==, DEBUG_ADAPTER_LLDB);
    g_assert_cmpstr(argv[0], ==, "/usr/bin/lldb-dap");
    g_assert_null(argv[1]);
    g_assert_cmpstr(name, ==, "lldb-dap");
    g_strfreev(argv);
    g_free(name);
    g_assert_cmpint(debug_launch_adapter(DEBUG_KIND_PYTHON, fake_find, &argv, &name), ==, DEBUG_ADAPTER_DEBUGPY);
    g_assert_cmpstr(argv[0], ==, "/usr/bin/python3");
    g_assert_cmpstr(argv[2], ==, "debugpy.adapter");
    g_strfreev(argv);
    g_free(name);
    const gchar* gdb_only[] = { "gdb", "python", NULL };
    installed = gdb_only;
    g_assert_cmpint(debug_launch_adapter(DEBUG_KIND_NATIVE, fake_find, &argv, &name), ==, DEBUG_ADAPTER_GDB);
    g_assert_cmpstr(argv[1], ==, "-i");
    g_assert_cmpstr(argv[2], ==, "dap");
    g_strfreev(argv);
    g_free(name);
    g_assert_cmpint(debug_launch_adapter(DEBUG_KIND_PYTHON, fake_find, &argv, NULL), ==, DEBUG_ADAPTER_DEBUGPY);
    g_assert_cmpstr(argv[0], ==, "/usr/bin/python");
    g_strfreev(argv);
    const gchar* versioned[] = { "gdb", "lldb-dap-19", NULL };
    installed = versioned;
    g_assert_cmpint(debug_launch_adapter(DEBUG_KIND_NATIVE, fake_find, &argv, &name), ==, DEBUG_ADAPTER_LLDB);
    g_assert_cmpstr(argv[0], ==, "/usr/bin/lldb-dap-19");
    g_assert_cmpstr(name, ==, "lldb-dap-19");
    g_strfreev(argv);
    g_free(name);
    installed = NULL;
    g_assert_cmpint(debug_launch_adapter(DEBUG_KIND_NATIVE, fake_find, &argv, &name), ==, DEBUG_ADAPTER_NONE);
    g_assert_null(argv);
    g_assert_null(name);
    g_assert_cmpint(debug_launch_adapter(DEBUG_KIND_NONE, fake_find, &argv, NULL), ==, DEBUG_ADAPTER_NONE);
}

static void test_arguments(void) {
    const gchar* args[] = { "-v", "a b", NULL };
    DebugLaunch l = { .program = "/p/a.out", .args = args, .cwd = "/p" };
    gchar* s = debug_launch_arguments(DEBUG_ADAPTER_GDB, &l);
    g_assert_cmpstr(s, ==, "{\"program\":\"/p/a.out\",\"args\":[\"-v\",\"a b\"],\"cwd\":\"/p\","
                           "\"stopAtBeginningOfMainSubprogram\":false}");
    g_free(s);
    DebugLaunch l2 = { .program = "/p/a.out", .stop_on_entry = TRUE };
    s = debug_launch_arguments(DEBUG_ADAPTER_LLDB, &l2);
    g_assert_cmpstr(s, ==, "{\"name\":\"Launch\",\"type\":\"lldb-dap\",\"request\":\"launch\",\"program\":"
                           "\"/p/a.out\",\"args\":[],\"stopOnEntry\":true,\"disableASLR\":false,"
                           "\"initCommands\":[\"settings set target.disable-aslr false\"]}");
    g_free(s);
    DebugLaunch l3 = { .program = "/p/x.py", .cwd = "/p" };
    s = debug_launch_arguments(DEBUG_ADAPTER_DEBUGPY, &l3);
    g_assert_nonnull(strstr(s, "\"type\":\"python\""));
    g_assert_nonnull(strstr(s, "\"console\":\"internalConsole\""));
    g_assert_nonnull(strstr(s, "\"stopOnEntry\":false"));
    g_assert_nonnull(strstr(s, "\"justMyCode\":true"));
    g_assert_null(strstr(s, "\"env\""));
    g_assert_null(strstr(s, "\"python\":"));
    g_free(s);
    /* The environment: an object, a list for lldb-dap */
    const gchar* env[] = { "A=1", "B=x=y", NULL };
    DebugLaunch l4 = { .program = "/p/a.out", .env = env };
    s = debug_launch_arguments(DEBUG_ADAPTER_GDB, &l4);
    g_assert_nonnull(strstr(s, ",\"env\":{\"A\":\"1\",\"B\":\"x=y\"}"));
    g_free(s);
    s = debug_launch_arguments(DEBUG_ADAPTER_LLDB, &l4);
    g_assert_nonnull(strstr(s, ",\"env\":[\"A=1\",\"B=x=y\"]"));
    g_free(s);
    /* A module run by another Python, the libraries stepped into */
    DebugLaunch l5 = { .program = "/p/x.py", .module = "pkg.cli", .python = "/p/.venv/bin/python", .all_code = TRUE };
    s = debug_launch_arguments(DEBUG_ADAPTER_DEBUGPY, &l5);
    g_assert_nonnull(strstr(s, "\"module\":\"pkg.cli\""));
    g_assert_null(strstr(s, "\"program\""));
    g_assert_nonnull(strstr(s, "\"python\":\"/p/.venv/bin/python\""));
    g_assert_nonnull(strstr(s, "\"justMyCode\":false"));
    g_free(s);
    /* module is debugpy's only */
    s = debug_launch_arguments(DEBUG_ADAPTER_GDB, &l5);
    g_assert_nonnull(strstr(s, "\"program\":\"/p/x.py\""));
    g_assert_null(strstr(s, "\"module\""));
    g_assert_null(strstr(s, "\"python\""));
    g_free(s);
}

static void put(const gchar* path, const gchar* data, gsize len, gint mode, time_t mtime) {
    gchar* dir = g_path_get_dirname(path);
    g_assert_cmpint(g_mkdir_with_parents(dir, 0700), ==, 0);
    g_free(dir);
    g_assert_true(g_file_set_contents(path, data, (gssize)len, NULL));
    g_assert_cmpint(g_chmod(path, mode), ==, 0);
    struct utimbuf t = { mtime, mtime };
    g_assert_cmpint(utime(path, &t), ==, 0);
}

static void test_programs(void) {
    gchar* root = g_dir_make_tmp("debug_launch_XXXXXX", NULL);
    gchar* a = g_build_filename(root, "app", NULL);
    gchar* b = g_build_filename(root, "build", "tool", NULL);
    gchar* c = g_build_filename(root, "target", "debug", "rusty", NULL);
    gchar* script = g_build_filename(root, "run.sh", NULL);
    gchar* plain = g_build_filename(root, "build", "data.bin", NULL);
    gchar* lib = g_build_filename(root, "build", "libx.so", NULL);
    const gchar elf[] = "\x7f" "ELF....";
    put(a, elf, 8, 0755, 1000);
    put(b, elf, 8, 0755, 3000);
    put(c, elf, 8, 0755, 2000);
    put(script, "#!/bin/sh\n", 10, 0755, 4000);
    put(plain, elf, 8, 0644, 5000);
    put(lib, elf, 8, 0755, 6000);
    GPtrArray* list = debug_launch_programs(root, 0);
    g_assert_cmpuint(list->len, ==, 3);
    g_assert_cmpstr(g_ptr_array_index(list, 0), ==, b);
    g_assert_cmpstr(g_ptr_array_index(list, 1), ==, c);
    g_assert_cmpstr(g_ptr_array_index(list, 2), ==, a);
    g_ptr_array_unref(list);
    list = debug_launch_programs(root, 1);
    g_assert_cmpuint(list->len, ==, 1);
    g_ptr_array_unref(list);
    list = debug_launch_programs(NULL, 5);
    g_assert_cmpuint(list->len, ==, 0);
    g_ptr_array_unref(list);
    const gchar* all[] = { a, b, c, script, plain, lib, NULL };
    for (gint i = 0; all[i] != NULL; i++) g_remove(all[i]);
    gchar* d1 = g_build_filename(root, "target", "debug", NULL);
    gchar* d2 = g_build_filename(root, "target", NULL);
    gchar* d3 = g_build_filename(root, "build", NULL);
    g_rmdir(d1);
    g_rmdir(d2);
    g_rmdir(d3);
    g_rmdir(root);
    g_free(d1);
    g_free(d2);
    g_free(d3);
    g_free(a);
    g_free(b);
    g_free(c);
    g_free(script);
    g_free(plain);
    g_free(lib);
    g_free(root);
}

static void test_venv(void) {
    gchar* venv = g_dir_make_tmp("debug_venv_XXXXXX", NULL);
    g_assert_false(debug_launch_venv_has_debugpy(venv));
    gchar* pkg = g_build_filename(venv, "lib", "python3.13", "site-packages", "debugpy", NULL);
    g_assert_cmpint(g_mkdir_with_parents(pkg, 0700), ==, 0);
    g_assert_true(debug_launch_venv_has_debugpy(venv));
    g_assert_false(debug_launch_venv_has_debugpy(NULL));
    gchar** argv = debug_launch_debugpy_argv("/v/bin/python");
    g_assert_cmpstr(argv[0], ==, "/v/bin/python");
    g_assert_cmpstr(argv[2], ==, "debugpy.adapter");
    g_assert_null(argv[3]);
    g_strfreev(argv);
    const gchar* parts[] = { "debugpy", "site-packages", "python3.13", "lib", NULL };
    gchar* cur = g_strdup(pkg);
    for (gint i = 0; parts[i] != NULL; i++) {
        g_rmdir(cur);
        gchar* up = g_path_get_dirname(cur);
        g_free(cur);
        cur = up;
    }
    g_free(cur);
    g_rmdir(venv);
    g_free(pkg);
    g_free(venv);
}

static void rm_tree(const gchar* path) {
    if (g_file_test(path, G_FILE_TEST_IS_DIR) && !g_file_test(path, G_FILE_TEST_IS_SYMLINK)) {
        GDir* d = g_dir_open(path, 0, NULL);
        const gchar* name;
        while (d != NULL && (name = g_dir_read_name(d)) != NULL) {
            gchar* child = g_build_filename(path, name, NULL);
            rm_tree(child);
            g_free(child);
        }
        if (d != NULL) g_dir_close(d);
        g_rmdir(path);
    } else {
        g_remove(path);
    }
}

static void test_python(void) {
    gchar* root = g_dir_make_tmp("debug_python_XXXXXX", NULL);
    gchar* git = g_build_filename(root, ".git", NULL);
    g_assert_cmpint(g_mkdir(git, 0700), ==, 0);
    gchar* src = g_build_filename(root, "src", NULL);
    g_assert_cmpint(g_mkdir(src, 0700), ==, 0);
    const gchar* none[] = { NULL };
    const gchar* py3[] = { "python3", NULL };
    installed = py3;
    /* No virtual environment, nothing chosen: python3 of the PATH */
    g_assert_null(debug_launch_python(NULL, root, src, NULL, fake_find));
    gchar* chosen = debug_launch_python("python3", root, src, NULL, fake_find);
    g_assert_cmpstr(chosen, ==, "/usr/bin/python3");
    g_free(chosen);
    chosen = debug_launch_python("/opt/py/bin/python", root, src, NULL, fake_find);
    g_assert_cmpstr(chosen, ==, "/opt/py/bin/python");
    g_free(chosen);
    /* The project's virtual environment */
    gchar* venv = g_build_filename(root, ".venv", NULL);
    gchar* cfg = g_build_filename(venv, "pyvenv.cfg", NULL);
    gchar* python = g_build_filename(venv, "bin", "python", NULL);
    put(cfg, "home = /usr/bin\n", 16, 0644, 1000);
    put(python, "#!", 2, 0755, 1000);
    chosen = debug_launch_python("", root, src, NULL, fake_find);
    g_assert_cmpstr(chosen, ==, python);
    g_free(chosen);
    chosen = debug_launch_python(".venv", root, src, NULL, fake_find); /* its folder, relative */
    g_assert_cmpstr(chosen, ==, python);
    g_free(chosen);
    /* The Python chosen for the notebooks of the folder */
    gchar* choices = g_build_filename(root, "jupyter.ini", NULL);
    gchar* ini = g_strdup_printf("[%s]\npython=/opt/other/python\n", root);
    put(choices, ini, strlen(ini), 0644, 1000);
    chosen = debug_launch_python(NULL, root, src, choices, fake_find);
    g_assert_cmpstr(chosen, ==, "/opt/other/python");
    g_free(chosen);
    /* The adapter: the venv's Python without debugpy runs the program only */
    gchar** argv = NULL;
    gchar* name = NULL;
    gchar* debuggee = NULL;
    g_assert_cmpint(debug_launch_python_adapter(python, fake_find, &argv, &name, &debuggee), ==,
                    DEBUG_ADAPTER_DEBUGPY);
    g_assert_cmpstr(argv[0], ==, "/usr/bin/python3");
    g_assert_cmpstr(debuggee, ==, python);
    g_strfreev(argv);
    g_free(name);
    g_free(debuggee);
    gchar* pkg = g_build_filename(venv, "lib", "python3.13", "site-packages", "debugpy", NULL);
    g_assert_cmpint(g_mkdir_with_parents(pkg, 0700), ==, 0);
    g_assert_cmpint(debug_launch_python_adapter(python, fake_find, &argv, NULL, &debuggee), ==,
                    DEBUG_ADAPTER_DEBUGPY);
    g_assert_cmpstr(argv[0], ==, python);
    g_assert_null(debuggee);
    g_strfreev(argv);
    /* A Python out of a virtual environment runs both */
    g_assert_cmpint(debug_launch_python_adapter("/opt/py/bin/python", fake_find, &argv, NULL, &debuggee), ==,
                    DEBUG_ADAPTER_DEBUGPY);
    g_assert_cmpstr(argv[0], ==, "/opt/py/bin/python");
    g_assert_null(debuggee);
    g_strfreev(argv);
    installed = none;
    g_assert_cmpint(debug_launch_python_adapter(NULL, fake_find, &argv, NULL, &debuggee), ==, DEBUG_ADAPTER_NONE);
    g_assert_null(debuggee);
    installed = NULL;
    rm_tree(root);
    g_free(pkg);
    g_free(ini);
    g_free(choices);
    g_free(python);
    g_free(cfg);
    g_free(venv);
    g_free(src);
    g_free(git);
    g_free(root);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/debug_launch/kind", test_kind);
    g_test_add_func("/debug_launch/adapter", test_adapter);
    g_test_add_func("/debug_launch/arguments", test_arguments);
    g_test_add_func("/debug_launch/programs", test_programs);
    g_test_add_func("/debug_launch/venv", test_venv);
    g_test_add_func("/debug_launch/python", test_python);
    return g_test_run();
}
