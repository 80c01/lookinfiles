/* Differential test: old C debug_launch (c_*) vs the Rust port */
#include "debug/debug_launch.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <utime.h>
#include <unistd.h>

DebugKind c_debug_launch_kind(const gchar* path);
DebugAdapter c_debug_launch_adapter(DebugKind kind, DebugFindFunc find, gchar*** argv, gchar** name);
gchar** c_debug_launch_debugpy_argv(const gchar* python);
gboolean c_debug_launch_venv_has_debugpy(const gchar* venv);
gchar* c_debug_launch_arguments(DebugAdapter adapter, const DebugLaunch* launch);
gchar* c_debug_launch_python(const gchar* chosen, const gchar* root, const gchar* dir, const gchar* choices,
                             DebugFindFunc find);
DebugAdapter c_debug_launch_python_adapter(const gchar* python, DebugFindFunc find, gchar*** argv, gchar** name,
                                           gchar** debuggee);
GPtrArray* c_debug_launch_programs(const gchar* root, guint max);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;

static void same(const gchar* what, const gchar* input, const gchar* c, const gchar* r) {
    if (g_strcmp0(c, r) == 0) return;
    if (failures++ < 5) printf("DIFF %s\n  input: %s\n  C:    %s\n  Rust: %s\n", what, input, c, r);
}

/* The programs "installed" for the current round */
static GHashTable* installed;
static gchar* fake_find(const gchar* program) {
    const gchar* p = g_hash_table_lookup(installed, program);
    return p != NULL ? g_strdup(p) : NULL;
}

static gchar* strv_dump(gchar** v) {
    if (v == NULL) return g_strdup("NULL");
    GString* s = g_string_new(NULL);
    for (gchar** p = v; *p; p++) g_string_append_printf(s, "<%s>", *p);
    g_strfreev(v);
    return g_string_free(s, FALSE);
}

static const gchar* PROGS[] = { "python3", "python", "lldb-dap", "lldb-vscode", "lldb-dap-19", "lldb-vscode-14",
                                "lldb-dap-30", "lldb-dap-13", "lldb-dap-31", "gdb", "py311", "mypy" };
static const gchar* STRS[] = { "", "a", "x y", "é\"\\\n\t", "/usr/bin/p", "~/v", "rel/p", "A=1", "B=", "=c", "NOEQ",
                               "PATH=/bin:/usr/bin", "\x01" };
static const gchar* S(void) { return STRS[R(G_N_ELEMENTS(STRS))]; }

static void touch(const gchar* path, const gchar* content, gint mode, gint64 mtime) {
    gchar* parent = g_path_get_dirname(path);
    g_mkdir_with_parents(parent, 0755);
    g_free(parent);
    g_file_set_contents(path, content, R(2) ? -1 : (gssize)R(5), NULL);
    g_chmod(path, mode);
    struct utimbuf t = { mtime, mtime };
    utime(path, &t);
}

static void rm_rf(const gchar* path) {
    GDir* d = g_dir_open(path, 0, NULL);
    if (d != NULL) {
        const gchar* n;
        while ((n = g_dir_read_name(d)) != NULL) {
            gchar* p = g_build_filename(path, n, NULL);
            rm_rf(p);
            g_free(p);
        }
        g_dir_close(d);
    }
    g_remove(path);
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 2000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 42);
    installed = g_hash_table_new(g_str_hash, g_str_equal);
    gchar* base = g_dir_make_tmp("diffdbg-XXXXXX", NULL);
    static const gchar* PATHS[] = { "a.c", "a.C", "dir.d/file", "x.py", "x.PYW", "y.rs", "z.f90", ".c", "a.", "a.c++",
                                    "/p/q.Go", "noext", "a.tar.gz", "m.mm", "s.S", "t.asm", "é.zig" };
    gint stats[4] = { 0 };
    for (gint it = 0; it < iters; it++) {
        /* kind */
        for (gint k = 0; k < 4; k++) {
            const gchar* p = R(15) ? PATHS[R(G_N_ELEMENTS(PATHS))] : NULL;
            gchar* c = g_strdup_printf("%d", c_debug_launch_kind(p));
            gchar* r = g_strdup_printf("%d", debug_launch_kind(p));
            same("kind", p ? p : "NULL", c, r);
            g_free(c); g_free(r);
        }
        /* adapter */
        g_hash_table_remove_all(installed);
        for (guint i = 0; i < G_N_ELEMENTS(PROGS); i++)
            if (R(4) == 0) g_hash_table_insert(installed, (gpointer)PROGS[i], g_strdup_printf("/opt/%s", PROGS[i]));
        for (gint kind = -1; kind <= 3; kind++) {
            gboolean want_name = R(2);
            gchar **ac = NULL, **ar = NULL, *nc = NULL, *nr = NULL;
            gint xc = c_debug_launch_adapter(kind, fake_find, &ac, want_name ? &nc : NULL);
            gint xr = debug_launch_adapter(kind, fake_find, &ar, want_name ? &nr : NULL);
            if (xc != DEBUG_ADAPTER_NONE) stats[0]++;
            gchar* c = g_strdup_printf("%d %s %s", xc, strv_dump(ac), nc ? nc : "NULL");
            gchar* r = g_strdup_printf("%d %s %s", xr, strv_dump(ar), nr ? nr : "NULL");
            same("adapter", "", c, r);
            g_free(c); g_free(r); g_free(nc); g_free(nr);
        }
        /* debugpy argv */
        {
            const gchar* py = R(5) ? S() : NULL;
            gchar* c = strv_dump(c_debug_launch_debugpy_argv(py));
            gchar* r = strv_dump(debug_launch_debugpy_argv(py));
            same("debugpy_argv", py ? py : "NULL", c, r);
            g_free(c); g_free(r);
        }
        /* arguments */
        {
            const gchar* args[5] = { 0 };
            const gchar* env[6] = { 0 };
            gint na = R(4), ne = R(5);
            for (gint i = 0; i < na; i++) args[i] = S();
            for (gint i = 0; i < ne; i++) env[i] = S();
            DebugLaunch l = { R(6) ? S() : NULL, R(3) ? S() : NULL, R(3) ? args : NULL, R(2) ? S() : NULL,
                              R(3) ? env : NULL, R(2) ? S() : NULL, R(2), R(3) == 0 ? 7 : R(2) };
            gint adapter = R(5);
            gchar* c = c_debug_launch_arguments(adapter, &l);
            gchar* r = debug_launch_arguments(adapter, &l);
            same("arguments", "", c, r);
            g_free(c); g_free(r);
        }
        /* venvs, pythons, programs: a random tree */
        gchar* root = g_build_filename(base, "r", NULL);
        gchar* venv = g_build_filename(root, R(2) ? ".venv" : "venv", NULL);
        if (R(2)) {
            touch(g_build_filename(venv, "pyvenv.cfg", NULL), "home = /usr/bin\n", 0644, 1000);
            touch(g_build_filename(venv, "bin", "python", NULL), "#!", 0755, 1000);
            if (R(2)) g_mkdir_with_parents(g_build_filename(venv, R(2) ? "lib/python3.12/site-packages/debugpy" : "lib/pythonX/site-packages/debugpy", NULL), 0755);
            if (R(4) == 0) g_mkdir_with_parents(g_build_filename(venv, "Lib/site-packages/debugpy", NULL), 0755);
            if (R(4) == 0) g_mkdir_with_parents(g_build_filename(venv, "lib/other/site-packages/debugpy", NULL), 0755);
        }
        if (R(3) == 0) g_mkdir_with_parents(g_build_filename(root, ".git", NULL), 0755);
        gchar* dir = g_build_filename(root, R(2) ? "src" : "", NULL);
        g_mkdir_with_parents(dir, 0755);
        {
            gchar* c = g_strdup_printf("%d", c_debug_launch_venv_has_debugpy(R(8) ? venv : NULL));
            gchar* r = g_strdup_printf("%d", debug_launch_venv_has_debugpy(R(8) ? venv : NULL));
            /* the R() calls differ: redo with one value */
            g_free(c); g_free(r);
            const gchar* v = R(8) ? venv : NULL;
            c = g_strdup_printf("%d", c_debug_launch_venv_has_debugpy(v));
            r = g_strdup_printf("%d", debug_launch_venv_has_debugpy(v));
            if (c[0] == '1') stats[1]++;
            same("venv_has_debugpy", v ? v : "NULL", c, r);
            g_free(c); g_free(r);
        }
        {
            gchar* choices = NULL;
            if (R(2)) {
                choices = g_build_filename(base, "jupyter.ini", NULL);
                gchar* text = g_strdup_printf("[pythons]\n%s=%s\n", dir, R(2) ? venv : S());
                g_file_set_contents(choices, text, -1, NULL);
                g_free(text);
            }
            static const gchar* CHOSEN[] = { NULL, "", "  ", "python3", " py311 ", "~/x", "rel/venv", ".venv", "venv",
                                             "/abs/python", "mypy" };
            const gchar* chosen = CHOSEN[R(G_N_ELEMENTS(CHOSEN))];
            const gchar* r_root = R(5) ? root : NULL;
            const gchar* d = R(6) ? dir : NULL;
            gchar* c = c_debug_launch_python(chosen, r_root, d, choices, fake_find);
            gchar* r = debug_launch_python(chosen, r_root, d, choices, fake_find);
            if (c) stats[2]++;
            same("python", chosen ? chosen : "NULL", c, r);
            /* the adapter for that Python */
            const gchar* py = R(4) ? c : (R(2) ? NULL : S());
            gchar **ac = NULL, **ar = NULL, *nc = NULL, *nr = NULL, *dc = (gchar*)"junk", *dr = (gchar*)"junk";
            gboolean want_name = R(2);
            gint xc = c_debug_launch_python_adapter(py, fake_find, &ac, want_name ? &nc : NULL, &dc);
            gint xr = debug_launch_python_adapter(py, fake_find, &ar, want_name ? &nr : NULL, &dr);
            gchar* oc = g_strdup_printf("%d %s %s %s", xc, strv_dump(ac), nc ? nc : "NULL", dc ? dc : "NULL");
            gchar* orr = g_strdup_printf("%d %s %s %s", xr, strv_dump(ar), nr ? nr : "NULL", dr ? dr : "NULL");
            same("python_adapter", py ? py : "NULL", oc, orr);
            g_free(oc); g_free(orr); g_free(nc); g_free(nr); g_free(dc); g_free(dr);
            g_free(c); g_free(r);
            g_free(choices);
        }
        {
            static const gchar* DIRS[] = { "", "build", "target/debug", "bin", "out", "zig-out/bin", "Debug",
                                           "cmake-build-debug", "other" };
            static const gchar* MAGIC[] = { "\x7f" "ELF....", "\xcf\xfa\xed\xfe..", "\xce\xfa\xed\xfe", "MZ", "M", "#!/bin/sh", "", "\x7f" "EL" };
            gint n = R(10);
            for (gint i = 0; i < n; i++) {
                gchar* name = g_strdup_printf("%s%s%d%s", R(8) ? "" : ".", "p", R(5), R(8) ? "" : ".so");
                gchar* p = g_build_filename(root, DIRS[R(G_N_ELEMENTS(DIRS))], name, NULL);
                touch(p, MAGIC[R(G_N_ELEMENTS(MAGIC))], R(3) ? 0755 : (R(2) ? 0644 : 0710), 1000000 + R(4));
                if (R(10) == 0) { g_remove(p); g_mkdir_with_parents(p, 0755); }
                g_free(p);
                g_free(name);
            }
            if (R(8) == 0) { gchar* l = g_build_filename(root, "bin", "link", NULL); gchar* t = g_build_filename(root, "build", "p1", NULL); symlink(t, l); g_free(l); g_free(t); }
            guint max = R(3) == 0 ? 0 : (guint)R(4);
            const gchar* rr = R(10) ? root : NULL;
            GPtrArray* pc = c_debug_launch_programs(rr, max);
            GPtrArray* pr = debug_launch_programs(rr, max);
            if (pc->len) stats[3]++;
            g_ptr_array_add(pc, NULL);
            g_ptr_array_add(pr, NULL);
            gchar* c = strv_dump(g_strdupv((gchar**)pc->pdata));
            gchar* r = strv_dump(g_strdupv((gchar**)pr->pdata));
            same("programs", "", c, r);
            g_free(c); g_free(r);
            g_ptr_array_unref(pc);
            g_ptr_array_unref(pr);
        }
        rm_rf(root);
        g_free(root); g_free(venv); g_free(dir);
    }
    rm_rf(base);
    printf("%d iterations, %d differences (adapters %d, debugpy venvs %d, pythons %d, programs %d)\n", iters,
           failures, stats[0], stats[1], stats[2], stats[3]);
    return failures != 0;
}
