/* Differential test: old C code_tags (c_*, git show <port>~1) vs the Rust
 * port. usage: run <iterations> <seed>. A fake ctags (a shell script that
 * prints the tags written for it, with an exit status) serves both indexes:
 * code_tags_parse_line() on generated and damaged JSON lines, then two
 * indexes (C and Rust) taken through the same updates of a folder of files
 * (changed, removed, missing, folders, ctags failing), lookups, searches,
 * counts, stats, their cache files compared byte for byte and loaded back
 * (also damaged), and code_tags_program() with the fake in PATH. */
#include "code/code_tags.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

const gchar* c_code_tags_program(void);
gboolean c_code_tags_parse_line(const gchar* line, gsize len, gchar** path, CodeSymbol** sym);
CodeTagsIndex* c_code_tags_index_new(const gchar* program, const gchar* cache_path);
void c_code_tags_index_free(CodeTagsIndex* index);
gboolean c_code_tags_index_update(CodeTagsIndex* index, GPtrArray* files, GCancellable* cancellable);
GPtrArray* c_code_tags_index_lookup(CodeTagsIndex* index, const gchar* name);
GPtrArray* c_code_tags_index_search(CodeTagsIndex* index, const gchar* prefix, guint kinds, guint limit);
guint c_code_tags_index_count(CodeTagsIndex* index, const gchar* prefix, GHashTable* skip_paths, guint* counts);
void c_code_tags_index_stats(CodeTagsIndex* index, guint* files, guint* symbols);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;
static glong compared, symbols, hit_count;
static gchar* dir;

static void same(const gchar* what, const gchar* input, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 100 ? i - 100 : 0;
        printf("DIFF %s at %zu\n  input: %.400s\n  C:    %.400s\n  Rust: %.400s\n", what, i, input, c + from, r + from);
    }
    g_free(c);
    g_free(r);
}

static void dump_sym(GString* s, const CodeSymbol* y) {
    symbols++;
    g_string_append_printf(s, "[%s k%d d%d %d:%d t=%s sig=%s]", y->name, y->kind, y->declaration, y->line, y->column,
                           y->text, y->signature ? y->signature : "(null)");
}

static gchar* parse(gboolean rust, const gchar* line, gsize len) {
    gchar* path = (gchar*)"x";
    CodeSymbol* sym = (CodeSymbol*)"x";
    gboolean ok = rust ? code_tags_parse_line(line, len, &path, &sym) : c_code_tags_parse_line(line, len, &path, &sym);
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%d %s ", ok, path ? path : "(null)");
    if (sym != NULL) dump_sym(s, sym);
    g_free(path);
    if (sym != NULL) code_symbol_free(sym);
    return g_string_free(s, FALSE);
}

static gchar* hits(GPtrArray* a) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < a->len; i++) {
        CodeTagsHit* h = g_ptr_array_index(a, i);
        hit_count++;
        g_string_append_printf(s, "%s:", h->path);
        dump_sym(s, h->symbol);
    }
    g_ptr_array_unref(a);
    return g_string_free(s, FALSE);
}

/* --- Tag lines --- */

static const gchar* KINDS[] = { "function", "func", "prototype", "method", "methodSpec", "macro", "typedef", "struct",
                                "class", "enumerator", "member", "variable", "externvar", "namespace", "target",
                                "header", "local", "parameter", "section", "weird", "subroutineDeclaration" };
static const gchar* NAMES[] = { "foo", "Foo", "FOO_BAR", "foobar", "bar", "baz", "__anon12", "x", "main", "é",
                                "$s", "a\\\"b", "fo" };

static gchar* json_string(const gchar* s) {
    return g_strdup_printf("\"%s\"", s);
}

static void tag_line(GString* s, GPtrArray* paths) {
    const gchar* name = NAMES[R(G_N_ELEMENTS(NAMES))];
    g_string_append_c(s, '{');
    if (R(15)) g_string_append_printf(s, "\"_type\": \"%s\", ", R(20) ? "tag" : "ptag");
    if (R(20)) g_string_append_printf(s, "\"name\": \"%s\", ", R(30) ? name : "");
    const gchar* path = paths->len > 0 && R(10) ? g_ptr_array_index(paths, R((gint)paths->len)) : "/elsewhere/f.c";
    if (R(20)) g_string_append_printf(s, "\"path\": \"%s\", ", path);
    if (R(15)) {
        static const gchar* PATS[] = { "/^int %s(void) {$/", "/^  %s \\/\\/ c$/", "/^%s$/", "%s", "/^\\\\^%s\\\\$x$/",
                                       "/^x%s_ %s$/", "/^/", "/" };
        gchar* p = g_strdup_printf(PATS[R(G_N_ELEMENTS(PATS))], name, name);
        gchar* j = json_string(p);
        g_string_append_printf(s, "\"pattern\": %s, ", j);
        g_free(j);
        g_free(p);
    }
    if (R(10)) {
        static const gchar* LINES[] = { "1", "42", "0", "-5", "1e12", "3.7", "\"7\"", "null", "2147483648", "-2147483649" };
        g_string_append_printf(s, "\"line\": %s, ", R(4) ? "12" : LINES[R(G_N_ELEMENTS(LINES))]);
    }
    if (R(10)) g_string_append_printf(s, "\"kind\": \"%s\", ", KINDS[R(G_N_ELEMENTS(KINDS))]);
    if (R(3) == 0) g_string_append_printf(s, "\"signature\": \"%s\", ", R(2) ? "(int a, char *b)" : "()");
    if (R(3) == 0) {
        static const gchar* REFS[] = { "typename:int *", "struct:Name", "struct:__anon3", "plain", "union:", ":x" };
        g_string_append_printf(s, "\"typeref\": \"%s\", ", REFS[R(G_N_ELEMENTS(REFS))]);
    }
    g_string_append(s, "\"scope\": \"s\"}");
}

static void damage(GString* s) {
    for (gint k = 1 + R(3); k > 0 && s->len > 0; k--) {
        gsize at = (gsize)R((gint)s->len);
        gchar b = R(2) ? "{}\":,\\\0\n\t"[R(9)] : (gchar)R(256);
        gint op = R(3);
        if (op == 0) g_string_insert_c(s, (gssize)at, b);
        else if (op == 1) g_string_erase(s, (gssize)at, 1);
        else s->str[at] = b;
    }
}

/* --- Indexes --- */

static gchar* cache_of(const gchar* which) { return g_build_filename(dir, "cache", which, "tags", NULL); }

static gchar* read_file(const gchar* path) {
    gchar* data = NULL;
    gsize len = 0;
    if (!g_file_get_contents(path, &data, &len, NULL)) return g_strdup("(none)");
    for (gsize i = 0; i < len; i++) {
        if (data[i] == '\0') data[i] = '@';
    }
    return data;
}

static void compare_indexes(const gchar* label, CodeTagsIndex* c, CodeTagsIndex* r) {
    guint cf = 7, cs = 7, rf = 7, rs = 7;
    c_code_tags_index_stats(c, &cf, &cs);
    code_tags_index_stats(r, &rf, &rs);
    same("stats", label, g_strdup_printf("%u %u", cf, cs), g_strdup_printf("%u %u", rf, rs));
    for (gint k = 0; k < 6; k++) {
        const gchar* name = R(8) ? NAMES[R(G_N_ELEMENTS(NAMES))] : "nothing";
        same("lookup", label, hits(c_code_tags_index_lookup(c, name)), hits(code_tags_index_lookup(r, name)));
        static const gchar* PREFIXES[] = { "", "f", "F", "foo", "FOO", "b", "ba", "x", "zz", "é", "_" };
        const gchar* prefix = PREFIXES[R(G_N_ELEMENTS(PREFIXES))];
        guint kinds = R(3) ? 0 : (guint)R(1 << 12);
        guint limit = (guint)R(20);
        same("search", label, hits(c_code_tags_index_search(c, prefix, kinds, limit)),
             hits(code_tags_index_search(r, prefix, kinds, limit)));
        GHashTable* skip = R(2) ? g_hash_table_new(g_str_hash, g_str_equal) : NULL;
        if (skip != NULL) {
            gchar* f = g_build_filename(dir, "src", "f1.c", NULL);
            g_hash_table_add(skip, f);
            g_hash_table_add(skip, g_build_filename(dir, "src", "f3.c", NULL));
        }
        guint cc[CODE_SYM_N_KINDS] = { 0 }, rc[CODE_SYM_N_KINDS] = { 0 };
        gboolean with_counts = R(5) != 0;
        guint ct = c_code_tags_index_count(c, prefix, skip, with_counts ? cc : NULL);
        guint rt = code_tags_index_count(r, prefix, skip, with_counts ? rc : NULL);
        GString* a = g_string_new(NULL);
        GString* b = g_string_new(NULL);
        g_string_append_printf(a, "%u", ct);
        g_string_append_printf(b, "%u", rt);
        for (gint i = 0; i < CODE_SYM_N_KINDS; i++) {
            g_string_append_printf(a, " %u", cc[i]);
            g_string_append_printf(b, " %u", rc[i]);
        }
        same("count", label, g_string_free(a, FALSE), g_string_free(b, FALSE));
        if (skip != NULL) {
            GList* keys = g_hash_table_get_keys(skip);
            g_hash_table_destroy(skip);
            g_list_free_full(keys, g_free);
        }
    }
}

static GPtrArray* project_files(gint n) {
    GPtrArray* files = g_ptr_array_new_with_free_func(g_free);
    for (gint i = 0; i < n; i++) g_ptr_array_add(files, g_strdup_printf("%s/src/f%d.c", dir, i));
    return files;
}

static void write_tags(GPtrArray* paths) {
    GString* s = g_string_new(NULL);
    for (gint n = R(40); n > 0; n--) {
        GString* line = g_string_new(NULL);
        tag_line(line, paths);
        if (R(8) == 0) damage(line);
        g_string_append_len(s, line->str, (gssize)line->len);
        g_string_append(s, R(10) ? "\n" : "\n\n");
        g_string_free(line, TRUE);
    }
    gchar* f = g_build_filename(dir, "tags.out", NULL);
    g_file_set_contents(f, s->str, (gssize)s->len, NULL);
    g_free(f);
    g_string_free(s, TRUE);
    g_setenv("FAKE_STATUS", R(12) ? "0" : "1", TRUE);
}

static void run_indexes(gint rounds, const gchar* program) {
    gchar* cc = cache_of("c");
    gchar* rc = cache_of("r");
    gchar* src = g_build_filename(dir, "src", NULL);
    g_mkdir_with_parents(src, 0700);
    CodeTagsIndex* c = c_code_tags_index_new(program, cc);
    CodeTagsIndex* r = code_tags_index_new(program, rc);
    for (gint round = 0; round < rounds; round++) {
        gint n = 1 + R(10);
        GPtrArray* files = project_files(n);
        /* Change some files (size), remove some, make one a folder */
        for (gint i = 0; i < n; i++) {
            const gchar* f = g_ptr_array_index(files, i);
            gint op = R(6);
            if (op == 0) g_remove(f);
            else if (op < 3 && !g_file_test(f, G_FILE_TEST_IS_DIR)) {
                gchar* body = g_strnfill((gsize)R(50), 'x');
                g_file_set_contents(f, body, -1, NULL);
                g_free(body);
            }
        }
        if (R(10) == 0) g_mkdir(g_ptr_array_index(files, R(n)), 0700);
        if (R(5) == 0) g_ptr_array_add(files, g_strdup(g_ptr_array_index(files, 0))); /* twice */
        write_tags(files);
        gchar* label = g_strdup_printf("round %d", round);
        same("update", label, g_strdup_printf("%d", c_code_tags_index_update(c, files, NULL)),
             g_strdup_printf("%d", code_tags_index_update(r, files, NULL)));
        compare_indexes(label, c, r);
        same("cache", label, read_file(cc), read_file(rc));
        if (R(8) == 0) {
            /* Reopen from the caches, sometimes damaged, sometimes swapped */
            c_code_tags_index_free(c);
            code_tags_index_free(r);
            if (R(3) == 0) {
                gchar* data = read_file(cc);
                GString* s = g_string_new(data);
                if (R(2)) damage(s);
                else g_string_append(s, R(2) ? "S\t1\t0\t3\t4\tn\tt\t\n" : "F\t1\t2\n\nS\t1\n");
                g_file_set_contents(cc, s->str, (gssize)s->len, NULL);
                g_file_set_contents(rc, s->str, (gssize)s->len, NULL);
                g_string_free(s, TRUE);
                g_free(data);
            }
            c = c_code_tags_index_new(program, cc);
            r = code_tags_index_new(program, rc);
            compare_indexes(label, c, r);
        }
        g_free(label);
        g_ptr_array_unref(files);
    }
    /* NULL arguments */
    same("null", "", g_strdup_printf("%d %d", c_code_tags_index_update(c, NULL, NULL), c_code_tags_index_update(NULL, NULL, NULL)),
         g_strdup_printf("%d %d", code_tags_index_update(r, NULL, NULL), code_tags_index_update(NULL, NULL, NULL)));
    same("null", "", hits(c_code_tags_index_lookup(c, NULL)), hits(code_tags_index_lookup(r, NULL)));
    same("null", "", hits(c_code_tags_index_search(NULL, "f", 0, 5)), hits(code_tags_index_search(NULL, "f", 0, 5)));
    same("null", "", g_strdup_printf("%u", c_code_tags_index_count(c, NULL, NULL, NULL)),
         g_strdup_printf("%u", code_tags_index_count(r, NULL, NULL, NULL)));
    c_code_tags_index_free(c);
    code_tags_index_free(r);
    c_code_tags_index_free(NULL);
    code_tags_index_free(NULL);
    /* No program: never updated */
    c = c_code_tags_index_new(NULL, NULL);
    r = code_tags_index_new(NULL, NULL);
    GPtrArray* files = project_files(3);
    same("no program", "", g_strdup_printf("%d", c_code_tags_index_update(c, files, NULL)),
         g_strdup_printf("%d", code_tags_index_update(r, files, NULL)));
    g_ptr_array_unref(files);
    c_code_tags_index_free(c);
    code_tags_index_free(r);
    g_free(src);
    g_free(cc);
    g_free(rc);
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 3000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 1);
    dir = g_dir_make_tmp("difftest-tags-XXXXXX", NULL);
    gchar* bin = g_build_filename(dir, "bin", NULL);
    g_mkdir(bin, 0700);
    gchar* fake = g_build_filename(bin, "ctags", NULL);
    gchar* script = g_strdup_printf("#!/bin/sh\n"
                                    "case \"$1\" in --version) echo 'Universal Ctags 6.0'; exit 0;;\n"
                                    "--list-features) echo '#NAME DESCRIPTION'; echo 'json supports json format output'; exit 0;; esac\n"
                                    "cat > /dev/null\ncat '%s/tags.out'\nexit $FAKE_STATUS\n",
                                    dir);
    g_file_set_contents(fake, script, -1, NULL);
    g_chmod(fake, 0755);
    gchar* path = g_strdup(g_getenv("PATH"));
    g_setenv("PATH", bin, TRUE); /* the fake only */
    same("program", "", g_strdup(c_code_tags_program()), g_strdup(code_tags_program()));
    g_setenv("PATH", path, TRUE);
    g_free(path);

    for (gint it = 0; it < iters; it++) {
        GString* s = g_string_new(NULL);
        GPtrArray* paths = project_files(3);
        tag_line(s, paths);
        if (R(4) == 0) damage(s);
        same("parse", s->str, parse(FALSE, s->str, s->len), parse(TRUE, s->str, s->len));
        g_ptr_array_unref(paths);
        g_string_free(s, TRUE);
    }
    same("parse", "NULL", parse(FALSE, NULL, 0), parse(TRUE, NULL, 0));
    same("parse", "empty", parse(FALSE, "{", 0), parse(TRUE, "{", 0));
    run_indexes(iters / 10, fake);
    printf("%d iterations, %ld comparisons, %ld symbols (%ld in index hits), %d differences\n", iters, compared, symbols / 2,
           hit_count / 2, failures);
    gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
    if (system(cmd) != 0) printf("could not remove %s\n", dir);
    g_free(cmd);
    return failures != 0;
}
