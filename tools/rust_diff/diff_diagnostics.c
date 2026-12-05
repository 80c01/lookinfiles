/* Differential test: old C diagnostics (c_*, git show <port>~1) vs the Rust
 * port. usage: run <count> <seed> <empty dir>: the local and remote items;
 * random language servers (quoted, unbalanced, empty, duplicate command
 * lines); find on every id and random ones; the remote command; <count>
 * random remote outputs (sections in any order, repeated, missing, blank,
 * CR, tabs, version lines, GNU and BSD find); random os-release texts
 * (family, name: quotes, blanks, ID_LIKE lists, case); the install command
 * of every item on every family, found or not; random version lines and
 * file names; the local check with a fake PATH in <empty dir> (programs
 * that print their version on stdout, on stderr, nothing, or fail; a
 * python3 with and without the kernel modules), then with an empty PATH. */
#include "core/diagnostics.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

GPtrArray* c_diagnostics_items(gboolean remote);
GPtrArray* c_diagnostics_items_empty(void);
void c_diagnostics_add_info(GPtrArray* items, DiagSection section, const gchar* id, const gchar* feature,
                            const gchar* detail);
void c_diagnostics_add_lang_server(GPtrArray* items, const gchar* key, const gchar* language, gchar** lines);
DiagItem* c_diagnostics_find(GPtrArray* items, const gchar* id);
void c_diagnostics_check_local(GPtrArray* items);
gchar* c_diagnostics_remote_command(GPtrArray* items);
void c_diagnostics_remote_apply(GPtrArray* items, const gchar* output, gchar** os_release);
DiagFamily c_diagnostics_family(const gchar* os_release);
DiagFamily c_diagnostics_local_family(void);
gchar* c_diagnostics_install_command(const DiagItem* item, DiagFamily family);
gchar* c_diagnostics_parse_version(const gchar* line);
const gchar* c_diagnostics_build_tool_of(const gchar* name);
gchar* c_diagnostics_os_name(const gchar* os_release);

static gint failures;
static glong compared, outputs, found_items;
static GRand* rnd;

static void same(const gchar* what, const gchar* ctx, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 300 ? i - 300 : 0;
        printf("DIFF %s %s at %zu\n  C:    %.900s\n  Rust: %.900s\n", what, ctx ? ctx : "-", i,
               c ? c + from : "(null)", r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

static gchar* item_dump(const DiagItem* it) {
    if (it == NULL) return g_strdup("(none)");
    gchar* progs = it->programs ? g_strjoinv(",", it->programs) : g_strdup("(null)");
    gchar* s = g_strdup_printf("%s|%d|%s|%s|%s|%s|%d", it->id, it->section, it->feature, progs,
                               it->version_arg ? it->version_arg : "(null)", it->found ? it->found : "(null)",
                               it->checked);
    g_free(progs);
    return s;
}

static gchar* items_dump(GPtrArray* items) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < items->len; i++) {
        gchar* d = item_dump(items->pdata[i]);
        g_string_append_printf(s, "%s\n", d);
        if (((DiagItem*)items->pdata[i])->found) found_items++;
        g_free(d);
    }
    return g_string_free(s, FALSE);
}

static const gchar* pick(const gchar* const* v, gsize n) {
    return v[g_rand_int_range(rnd, 0, (gint)n)];
}
#define PICK(v) pick(v, G_N_ELEMENTS(v))

static const gchar* const PROGRAMS[] = {"gcc", "clang", "make", "cmake", "meson", "ninja", "cargo", "rustc",
                                        "go", "javac", "dotnet", "node", "npm", "git", "grep", "ssh", "python3",
                                        "python", "latexmk", "tectonic", "pdflatex", "gs", "dvips", "ctags",
                                        "universal-ctags", "clangd", "pylsp", "gopls", "texlab", "nothere", ""};

static const gchar* const VERSION_LINES[] = {
    "gcc (Ubuntu 13.2.0-4ubuntu3) 13.2.0", "clang version 17.0.6", "GNU Make 4.3", "cmake version 3.28.3",
    "1.3.0", "cargo 1.75.0 (1d8b05cdd 2023-11-20)", "rustc 1.75.0", "go version go1.22.1 linux/amd64",
    "javac 21.0.2", "8.0.101", "v20.11.1", "10.2.4", "", "   ", "no version here", "(1.2.3) 4.5.6",
    "((nested 1.2) 3.4)", "x v1.2, y", "1.2;", "go1x", "v", "version 7", "\t2.0:\r", "a (b) (c 1.0) 2.0)",
    "find (GNU findutils) 4.9.0", "1..2", ".5", "9.", "1.2.3-rc1 (beta)", "x) (y 1.0) 2.0", "(1.5) 2.5", "a)) (b 3.1)"};

static gchar* random_lang_lines(void) {
    static const gchar* const LINES[] = {"clangd", "clangd --background-index", "pylsp", "\"pyright-langserver\" --stdio",
                                         "'jedi-language-server'", "gopls serve", "unbalanced \"quote", "",
                                         "  ", "texlab", "rust-analyzer", "a\\ b c", "solargraph stdio",
                                         "pylsp -v", "env X=1 pylsp", "#comment"};
    GString* s = g_string_new(NULL);
    gint n = g_rand_int_range(rnd, 0, 5);
    for (gint i = 0; i < n; i++) g_string_append_printf(s, "%s%s", i ? "\n" : "", PICK(LINES));
    return g_string_free(s, FALSE);
}

/* Both arrays get the same random language servers and infos */
static void add_random(GPtrArray* c, GPtrArray* r) {
    static const gchar* const KEYS[] = {"python", "c", "go", "rust", "tex", "", "x y"};
    static const gchar* const LANGS[] = {"Python", "C and C++", "Go", "", "Ünïcode"};
    gint n = g_rand_int_range(rnd, 0, 6);
    for (gint i = 0; i < n; i++) {
        if (g_rand_int_range(rnd, 0, 4) == 0) {
            static const gchar* const IDS[] = {"conn", "host", "", "lsp-python"};
            const gchar* id = g_rand_int_range(rnd, 0, 8) ? PICK(IDS) : NULL;
            const gchar* feature = g_rand_int_range(rnd, 0, 8) ? "Feature" : NULL;
            const gchar* detail = g_rand_int_range(rnd, 0, 3) ? "detail" : NULL;
            DiagSection sec = (DiagSection)g_rand_int_range(rnd, 0, 5);
            c_diagnostics_add_info(c, sec, id, feature, detail);
            diagnostics_add_info(r, sec, id, feature, detail);
            continue;
        }
        gchar* text = random_lang_lines();
        gchar** lines = g_rand_int_range(rnd, 0, 10) ? g_strsplit(text, "\n", -1) : NULL;
        const gchar* key = PICK(KEYS);
        const gchar* lang = PICK(LANGS);
        c_diagnostics_add_lang_server(c, key, lang, lines);
        diagnostics_add_lang_server(r, key, lang, lines);
        g_strfreev(lines);
        g_free(text);
    }
}

static gchar* random_os_release(void) {
    static const gchar* const LINES[] = {
        "ID=ubuntu", "ID=\"fedora\"", "ID='arch'", "ID=opensuse-tumbleweed", "ID=OpenSUSE-Leap", "ID=alpine",
        "ID=Debian", "ID=nixos", "ID=", "ID=\"", "ID=\"rhel'", "ID_LIKE=\"ubuntu debian\"", "ID_LIKE=  arch  ",
        "ID_LIKE=\"rhel fedora\"", "ID_LIKE=\"\"", "ID_LIKE=suse", "  ID=pop", "\tID=raspbian", "IDX=ubuntu",
        "ID =ubuntu", "PRETTY_NAME=\"Ubuntu 24.04 LTS\"", "PRETTY_NAME=", "PRETTY_NAME=''", "NAME=\"Fedora Linux\"",
        "NAME=Alpine Linux", "NAME= spaced ", "VERSION_ID=24.04", "# comment", "", "ID=manjaro\r",
        "PRETTY_NAME=\"Ünïcode OS\"", "NAME=\"x\"y\""};
    GString* s = g_string_new(NULL);
    gint n = g_rand_int_range(rnd, 0, 7);
    for (gint i = 0; i < n; i++) g_string_append_printf(s, "%s\n", PICK(LINES));
    return g_string_free(s, FALSE);
}

static gchar* random_output(void) {
    static const gchar* const SECTIONS[] = {"os", "find", "jupyter", "versions", "path", "end", "other", " path ",
                                            ""};
    GString* s = g_string_new(NULL);
    if (g_rand_int_range(rnd, 0, 4) == 0) g_string_append(s, "junk before\n");
    gint n = g_rand_int_range(rnd, 0, 9);
    for (gint i = 0; i < n; i++) {
        const gchar* sec = PICK(SECTIONS);
        g_string_append_printf(s, "@@%s%s\n", sec, g_rand_int_range(rnd, 0, 6) == 0 ? "\r" : "");
        gint lines = g_rand_int_range(rnd, 0, 8);
        for (gint j = 0; j < lines; j++) {
            if (strcmp(sec, "os") == 0) {
                gchar* os = random_os_release();
                g_string_append(s, os);
                g_free(os);
            } else if (strcmp(sec, "find") == 0) {
                static const gchar* const F[] = {"find (GNU findutils) 4.9.0", "usage: find [-H | -L]", "", "  "};
                g_string_append_printf(s, "%s\n", PICK(F));
            } else if (strcmp(sec, "jupyter") == 0) {
                static const gchar* const J[] = {"/usr/bin/python3", "", " /opt/py/bin/python ", "Traceback"};
                g_string_append_printf(s, "%s\n", PICK(J));
            } else if (strstr(sec, "versions") || g_rand_int_range(rnd, 0, 3) == 0) {
                const gchar* p = PICK(PROGRAMS);
                static const gchar* const PATHS[] = {"/usr/bin/", "", "/opt/x y/", " "};
                const gchar* dir = PICK(PATHS);
                switch (g_rand_int_range(rnd, 0, 5)) {
                case 0: g_string_append_printf(s, "%s\n", p); break;
                case 1: g_string_append_printf(s, "%s\t%s%s\n", p, dir, p); break;
                case 2: g_string_append_printf(s, "%s\t\t%s\n", p, PICK(VERSION_LINES)); break;
                default:
                    g_string_append_printf(s, "%s\t%s%s\t%s\n", p, dir, p, PICK(VERSION_LINES));
                }
            } else {
                const gchar* p = PICK(PROGRAMS);
                static const gchar* const PATHS[] = {"/usr/bin/", "", " /bin/", "\t"};
                const gchar* dir = PICK(PATHS);
                g_string_append_printf(s, "%s\t%s%s%s\n", p, dir, dir[0] ? p : "", g_rand_int_range(rnd, 0, 5) ? "" : " ");
            }
        }
    }
    return g_string_free(s, FALSE);
}

static void write_program(const gchar* dir, const gchar* name, const gchar* body) {
    gchar* path = g_build_filename(dir, name, NULL);
    gchar* text = g_strdup_printf("#!/bin/sh\n%s\n", body);
    g_file_set_contents(path, text, -1, NULL);
    g_chmod(path, 0755);
    g_free(text);
    g_free(path);
}

/* A fake PATH: some programs of the checks, printing a random version */
static void fake_path(const gchar* dir) {
    GDir* d = g_dir_open(dir, 0, NULL);
    for (const gchar* n; d != NULL && (n = g_dir_read_name(d)) != NULL;) {
        gchar* p = g_build_filename(dir, n, NULL);
        if (g_remove(p) != 0) g_rmdir(p);
        g_free(p);
    }
    if (d != NULL) g_dir_close(d);
    for (gsize i = 0; i + 1 < G_N_ELEMENTS(PROGRAMS); i++) {
        if (g_rand_int_range(rnd, 0, 2)) continue;
        if (strcmp(PROGRAMS[i], "python3") == 0 || strcmp(PROGRAMS[i], "python") == 0) {
            write_program(dir, PROGRAMS[i], g_rand_int_range(rnd, 0, 2) ? "exit 0" : "exit 1");
            continue;
        }
        gchar* q = g_shell_quote(PICK(VERSION_LINES));
        gchar* body;
        switch (g_rand_int_range(rnd, 0, 5)) {
        case 0: body = g_strdup_printf("echo %s >&2", q); break;
        case 1: body = g_strdup("exit 3"); break;
        case 2: body = g_strdup_printf("echo; echo '   '; echo %s; echo second", q); break;
        default: body = g_strdup_printf("echo %s", q);
        }
        write_program(dir, PROGRAMS[i], body);
        g_free(body);
        g_free(q);
    }
    if (g_rand_int_range(rnd, 0, 4) == 0) { /* a directory and a file that is not executable */
        gchar* p = g_build_filename(dir, "make", NULL);
        g_remove(p);
        g_mkdir(p, 0755);
        g_free(p);
        p = g_build_filename(dir, "cmake", NULL);
        g_file_set_contents(p, "x", -1, NULL);
        g_chmod(p, 0644);
        g_free(p);
    }
}

static void check_local_both(const gchar* path_env, gint round) {
    g_setenv("PATH", path_env, TRUE);
    GPtrArray* c = c_diagnostics_items(round % 2);
    GPtrArray* r = diagnostics_items(round % 2);
    add_random(c, r);
    c_diagnostics_check_local(c);
    diagnostics_check_local(r);
    gchar* ctx = g_strdup_printf("round %d", round);
    same("check_local", ctx, items_dump(c), items_dump(r));
    g_free(ctx);
    g_ptr_array_unref(c);
    g_ptr_array_unref(r);
}

int main(int argc, char** argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: %s <count> <seed> <empty dir>\n", argv[0]);
        return 2;
    }
    gint count = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    const gchar* dir = argv[3];
    g_mkdir_with_parents(dir, 0755);
    gchar* old_path = g_strdup(g_getenv("PATH"));

    for (gint remote = 0; remote < 2; remote++) {
        GPtrArray* c = c_diagnostics_items(remote);
        GPtrArray* r = diagnostics_items(remote);
        same("items", remote ? "remote" : "local", items_dump(c), items_dump(r));
        same("command", remote ? "remote" : "local", c_diagnostics_remote_command(c), diagnostics_remote_command(r));
        for (guint i = 0; i < c->len; i++) {
            const DiagItem* it = c->pdata[i];
            same("find", it->id, item_dump(c_diagnostics_find(c, it->id)), item_dump(diagnostics_find(r, it->id)));
            for (gint f = 0; f <= DIAG_FAMILY_BREW; f++) {
                same("install", it->id, c_diagnostics_install_command(c->pdata[i], (DiagFamily)f),
                     diagnostics_install_command(r->pdata[i], (DiagFamily)f));
            }
        }
        g_ptr_array_unref(c);
        g_ptr_array_unref(r);
    }
    same("install", "NULL", c_diagnostics_install_command(NULL, DIAG_FAMILY_APT),
         diagnostics_install_command(NULL, DIAG_FAMILY_APT));
    same("find", "NULL", item_dump(c_diagnostics_find(NULL, "c")), item_dump(diagnostics_find(NULL, "c")));
    same("local_family", NULL, g_strdup_printf("%d", c_diagnostics_local_family()),
         g_strdup_printf("%d", diagnostics_local_family()));

    for (gint round = 0; round < count; round++) {
        gboolean remote = g_rand_int_range(rnd, 0, 2);
        GPtrArray* c = c_diagnostics_items(remote);
        GPtrArray* r = diagnostics_items(remote);
        add_random(c, r);
        gchar* ctx = g_strdup_printf("round %d", round);
        same("items+", ctx, items_dump(c), items_dump(r));
        same("command+", ctx, c_diagnostics_remote_command(c), diagnostics_remote_command(r));
        static const gchar* const IDS[] = {"c", "lsp-python", "lsp-", "conn", "", "jupyter", "nothere", "lsp-x y"};
        const gchar* id = PICK(IDS);
        same("find+", id, item_dump(c_diagnostics_find(c, id)), item_dump(diagnostics_find(r, id)));
        same("find NULL", ctx, item_dump(c_diagnostics_find(c, NULL)), item_dump(diagnostics_find(r, NULL)));

        gchar* out = random_output();
        gchar* cos = (gchar*)"unset";
        gchar* ros = (gchar*)"unset";
        gboolean want_os = g_rand_int_range(rnd, 0, 4) != 0;
        const gchar* output = g_rand_int_range(rnd, 0, 20) ? out : NULL;
        c_diagnostics_remote_apply(c, output, want_os ? &cos : NULL);
        diagnostics_remote_apply(r, output, want_os ? &ros : NULL);
        outputs++;
        same("apply", ctx, items_dump(c), items_dump(r));
        if (want_os) same("apply os", ctx, cos, ros);
        DiagFamily fam = (DiagFamily)g_rand_int_range(rnd, 0, DIAG_FAMILY_BREW + 1);
        for (guint i = 0; i < c->len; i++) {
            same("install+", ((DiagItem*)c->pdata[i])->id, c_diagnostics_install_command(c->pdata[i], fam),
                 diagnostics_install_command(r->pdata[i], fam));
        }
        g_free(out);
        g_ptr_array_unref(c);
        g_ptr_array_unref(r);

        gchar* os = g_rand_int_range(rnd, 0, 20) ? random_os_release() : NULL;
        same("family", os, g_strdup_printf("%d", c_diagnostics_family(os)), g_strdup_printf("%d", diagnostics_family(os)));
        same("os_name", os, c_diagnostics_os_name(os), diagnostics_os_name(os));
        g_free(os);

        GString* line = g_string_new(NULL);
        gint words = g_rand_int_range(rnd, 0, 4);
        for (gint w = 0; w < words; w++) g_string_append_printf(line, "%s%s", w ? PICK(((const gchar* const[]){" ", "\t", "  ", "\r\n"})) : "", PICK(VERSION_LINES));
        same("parse_version", line->str, c_diagnostics_parse_version(line->str), diagnostics_parse_version(line->str));
        g_string_free(line, TRUE);
        same("parse_version", "NULL", c_diagnostics_parse_version(NULL), diagnostics_parse_version(NULL));

        static const gchar* const NAMES[] = {"a.c", "x.h", "Makefile", "makefile", "GNUmakefile", "b.mk", "CMakeLists.txt",
                                             "x.cmake", "meson.build", "m.rs", "Cargo.toml", "g.go", "go.mod", "J.java",
                                             "pom.xml", "build.gradle", "p.cs", "p.csproj", "s.sln", "f.fs", "package.json",
                                             "a.js", "a.mjs", "a.cjs", "a.ts", "a.jsx", "a.tsx", ".c", ".rs", "c", "a.C",
                                             "a.c.txt", "a.", "", "dir/a.c", "Makefile.am", "x.cpp", "y.cxx", "z.hpp",
                                             "w.hh", "v.m", "u.cc", "makefile ", "a..c"};
        const gchar* name = g_rand_int_range(rnd, 0, 30) ? PICK(NAMES) : NULL;
        same("build_tool", name, g_strdup(c_diagnostics_build_tool_of(name)), g_strdup(diagnostics_build_tool_of(name)));
        g_free(ctx);

        if (round % 50 == 0) {
            fake_path(dir);
            gchar* p = g_strdup_printf("%s%s", dir, g_rand_int_range(rnd, 0, 3) ? "" : ":/nonexistent");
            check_local_both(p, round);
            g_free(p);
        }
    }
    check_local_both("", -1);
    check_local_both("/nonexistent", -2);
    g_setenv("PATH", old_path, TRUE);
    check_local_both(old_path, -3);
    g_free(old_path);

    printf("%d rounds, %ld remote outputs, %ld found items, %ld comparisons, %d differences\n", count, outputs,
           found_items, compared, failures);
    return failures != 0;
}
