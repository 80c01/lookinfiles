/* Differential test: old C task_detect (c_*) vs the Rust port */
#include "tasks/task_detect.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <string.h>

gchar* c_task_detect_project_dir(const gchar* start);
GPtrArray* c_task_detect(const gchar* dir, guint jobs, gchar** problem);
GPtrArray* c_task_detect_make_targets(const gchar* makefile);
GPtrArray* c_task_detect_npm_scripts(const gchar* package_json);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;

static void same(const gchar* what, const gchar* input, const gchar* c, const gchar* r) {
    if (g_strcmp0(c, r) == 0) return;
    if (failures++ < 5) printf("DIFF %s\n  input: %s\n  C:    %s\n  Rust: %s\n", what, input, c, r);
}

static gchar* dump_strings(GPtrArray* a) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < a->len; i++) g_string_append_printf(s, "[%s]", (gchar*)g_ptr_array_index(a, i));
    g_ptr_array_unref(a);
    return g_string_free(s, FALSE);
}

static gchar* dump_tasks(GPtrArray* a, const gchar* problem) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "problem=%s;", problem ? problem : "NULL");
    for (guint i = 0; i < a->len; i++) {
        TaskDef* d = g_ptr_array_index(a, i);
        g_string_append_printf(s, "{%s|%s|%s|%s|%d|", d->label, d->dir, d->detail ? d->detail : "-",
                               d->matcher ? d->matcher : "-", d->shell);
        for (gchar** v = d->argv; v && *v; v++) g_string_append_printf(s, "<%s>", *v);
        for (gchar** v = d->env; v && *v; v++) g_string_append_printf(s, "(%s)", *v);
        g_string_append(s, "}");
    }
    g_ptr_array_unref(a);
    return g_string_free(s, FALSE);
}

static const gchar* PIECES[] = { "all", "test", "clean", ".PHONY", ":", "::", ":=", "=", "$", "#", " ", "\t", "\n",
                                 "\r\n", "x.o", "%.o", "-flag", "_u", "a-b", "é", ".hidden", "install", "\v", "\f" };

static gchar* gen_makefile(void) {
    GString* s = g_string_new(NULL);
    gint n = R(60);
    for (gint i = 0; i < n; i++) {
        if (R(6) == 0) g_string_append_printf(s, "t%d", R(50));
        else g_string_append(s, PIECES[R(G_N_ELEMENTS(PIECES))]);
    }
    return g_string_free(s, FALSE);
}

static const gchar* JPIECES[] = { "\"scripts\"", ":", "{", "}", ",", "\"build\"", "\"test\"", "\"lint\"", "\"a\\\"b\"",
                                  "\"\\n\"", "\"\\u00e9\"", "\"\\u1", "\"\\", " ", "\n", "\t", "\r", "\"", "\\", "1",
                                  "\"x\"", "\"tsc -p .\"", "[", "]" };

static gchar* gen_json(void) {
    GString* s = g_string_new(NULL);
    if (R(3)) g_string_append(s, R(2) ? "{\"scripts\": {" : "\"scripts\":{");
    gint n = R(30);
    for (gint i = 0; i < n; i++) g_string_append(s, JPIECES[R(G_N_ELEMENTS(JPIECES))]);
    return g_string_free(s, FALSE);
}

static void write_file(const gchar* dir, const gchar* name, const gchar* text) {
    gchar* path = g_build_filename(dir, name, NULL);
    gchar* parent = g_path_get_dirname(path);
    g_mkdir_with_parents(parent, 0755);
    g_file_set_contents(path, text, -1, NULL);
    g_free(parent);
    g_free(path);
}

static const gchar* FILES[] = { "Makefile", "makefile", "GNUmakefile", "Cargo.toml", "package.json", "go.mod",
                                "CMakeLists.txt", "meson.build", "build.ninja", "pyproject.toml", "setup.py",
                                "pytest.ini", ".lookinfiles/tasks.toml", "pnpm-lock.yaml", "yarn.lock", "bun.lockb",
                                "bun.lock", "build/CMakeCache.txt", "out/build/CMakeCache.txt",
                                "cmake-build-debug/CMakeCache.txt", "build/build.ninja", "_build/build.ninja",
                                "builddir/build.ninja", "../Cargo.toml", "README" };

static const gchar* TOMLS[] = { "", "[tasks.build]\ncommand = \"make\"\n", "[tasks.x]\nargs = [\"a\", \"b\"]\ndir = \"sub\"\n",
                                "[tasks.y\n", "garbage = = =\n", "[tasks.e]\ncommand = \"echo\"\nenv = { A = \"1\" }\n" };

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
    gint iters = argc > 1 ? atoi(argv[1]) : 3000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 42);
    gint nonempty = 0;
    for (gint it = 0; it < iters * 10; it++) {
        gchar* mk = R(20) ? gen_makefile() : NULL;
        same("make_targets", mk, dump_strings(c_task_detect_make_targets(mk)), dump_strings(task_detect_make_targets(mk)));
        gchar* js = R(20) ? gen_json() : NULL;
        same("npm_scripts", js, dump_strings(c_task_detect_npm_scripts(js)), dump_strings(task_detect_npm_scripts(js)));
        g_free(mk);
        g_free(js);
    }
    gchar* base = g_dir_make_tmp("difftask-XXXXXX", NULL);
    for (gint it = 0; it < iters; it++) {
        gchar* top = g_build_filename(base, "w", NULL);
        gchar* proj = g_build_filename(top, "p", "q", NULL);
        g_mkdir_with_parents(proj, 0755);
        gint n = R(6);
        for (gint i = 0; i < n; i++) {
            const gchar* f = FILES[R(G_N_ELEMENTS(FILES))];
            gchar* text;
            if (g_str_has_suffix(f, "akefile")) text = gen_makefile();
            else if (g_str_has_suffix(f, "package.json")) text = gen_json();
            else if (g_str_has_suffix(f, "tasks.toml")) text = g_strdup(TOMLS[R(G_N_ELEMENTS(TOMLS))]);
            else if (g_str_has_suffix(f, "Cargo.toml")) text = g_strdup(R(2) ? "[workspace]\n" : "[package]\n");
            else text = g_strdup("x");
            write_file(proj, f, text);
            g_free(text);
        }
        if (R(4) == 0) write_file(top, "Cargo.toml", R(2) ? "[workspace]\nmembers=[]\n" : "[package]\n");
        gchar* sub = g_build_filename(proj, R(2) ? "deep/er" : "", NULL);
        g_mkdir_with_parents(sub, 0755);
        gchar* pc = c_task_detect_project_dir(sub);
        gchar* pr = task_detect_project_dir(sub);
        same("project_dir", sub, pc, pr);
        g_free(pc);
        g_free(pr);
        guint jobs = R(3) == 0 ? 0 : (guint)R(4);
        gchar *probc = NULL, *probr = NULL;
        GPtrArray* tc = c_task_detect(proj, jobs, &probc);
        GPtrArray* tr = task_detect(proj, jobs, &probr);
        if (tc->len) nonempty++;
        gchar* dc = dump_tasks(tc, probc);
        gchar* dr = dump_tasks(tr, probr);
        same("task_detect", proj, dc, dr);
        g_free(dc); g_free(dr); g_free(probc); g_free(probr);
        GPtrArray* nc = c_task_detect(NULL, jobs, NULL);
        GPtrArray* nr = task_detect(NULL, jobs, NULL);
        if (nc->len != 0 || nr->len != 0) same("null", "", "x", "y");
        g_ptr_array_unref(nc); g_ptr_array_unref(nr);
        same("project_dir NULL", "", c_task_detect_project_dir(NULL), task_detect_project_dir(NULL));
        rm_rf(top);
        g_free(sub); g_free(proj); g_free(top);
    }
    rm_rf(base);
    printf("%d iterations, %d differences (%d with tasks)\n", iters, failures, nonempty);
    return failures != 0;
}
