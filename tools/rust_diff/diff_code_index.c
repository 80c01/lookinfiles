/* Differential test: old C code_index (c_*, git show <port>~1) vs the Rust
 * port. usage: run <iterations> <seed>. Each round builds a project in a
 * temporary folder (sources of several languages from random tokens,
 * hidden, build and nested folders, a symbolic link, a git repository half
 * of the time with a .gitignore and untracked files), then compares the
 * project root, file listings (families, all, some with a keep function,
 * limits), definition lookups (origin file, open buffers, a ctags index
 * served by a fake ctags, ctags failing), references and symbol searches
 * (kinds, limits, kind counts), sometimes with a cancelled GCancellable. */
#include "code/code_index.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

gchar* c_code_index_project_root(const gchar* path);
GPtrArray* c_code_index_project_files(const gchar* root, CodeLang family, GCancellable* cancellable, gboolean* truncated);
GPtrArray* c_code_index_all_files(const gchar* root, GCancellable* cancellable, gboolean* truncated);
GPtrArray* c_code_index_some_files(const gchar* root, gboolean ignored, CodeIndexKeepFunc keep, gpointer keep_data,
                                   guint max_files, GCancellable* cancellable, gboolean* truncated);
void c_code_match_free(CodeMatch* match);
GPtrArray* c_code_index_find(const CodeQuery* query, GPtrArray* files, GCancellable* cancellable, gboolean* truncated);
void c_code_reference_free(CodeReference* ref);
GPtrArray* c_code_index_references(const gchar* name, CodeLang lang, const gchar* origin_path, GHashTable* texts,
                                   GPtrArray* files, GCancellable* cancellable, gboolean* truncated);
GPtrArray* c_code_index_search_symbols(const gchar* query, guint kinds, CodeLang lang, CodeTagsIndex* tags,
                                       GHashTable* texts, GPtrArray* files, guint limit, GCancellable* cancellable,
                                       gboolean* truncated, guint* kind_counts);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;
static glong compared, items;
static gchar* top;

static void same(const gchar* what, const gchar* input, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c != NULL && r != NULL && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 100 ? i - 100 : 0;
        printf("DIFF %s at %zu\n  input: %.300s\n  C:    %.400s\n  Rust: %.400s\n", what, i, input,
               c ? c + from : "(null)", r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

/* Paths relative to top, to keep the dumps short */
static const gchar* rel(const gchar* p) { return g_str_has_prefix(p, top) ? p + strlen(top) : p; }

static gchar* dump_files(GPtrArray* a, gboolean truncated) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "t%d n%u:", truncated, a->len);
    for (guint i = 0; i < a->len; i++) g_string_append_printf(s, " %s", rel(g_ptr_array_index(a, i)));
    items += a->len;
    g_ptr_array_unref(a);
    return g_string_free(s, FALSE);
}

static gchar* dump_matches(GPtrArray* a, gboolean truncated) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "t%d:", truncated);
    for (guint i = 0; i < a->len; i++) {
        CodeMatch* m = g_ptr_array_index(a, i);
        CodeSymbol* y = m->symbol;
        g_string_append_printf(s, " [%s %s k%d d%d %d:%d %s sig=%s]", rel(m->path), y->name, y->kind, y->declaration,
                               y->line, y->column, y->text, y->signature ? y->signature : "-");
    }
    items += a->len;
    g_ptr_array_unref(a);
    return g_string_free(s, FALSE);
}

static gchar* dump_refs(GPtrArray* a, gboolean truncated) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "t%d:", truncated);
    for (guint i = 0; i < a->len; i++) {
        CodeReference* r = g_ptr_array_index(a, i);
        g_string_append_printf(s, " [%s %d:%d+%d %s]", rel(r->path), r->line, r->column, r->length, r->text);
    }
    items += a->len;
    g_ptr_array_unref(a);
    return g_string_free(s, FALSE);
}

/* --- Project --- */

static const gchar* TOKENS[] = { "def ", "class ", "function ", "fn ", "pub ", "struct ", "func ", "local ", "int ",
                                 "void ", "static ", "#define ", "typedef ", "foo", "Foo", "foobar", "bar", "baz",
                                 "main", "x", "(", ")", "{", "}", ";", ":", " = ", ",", " ", "\n", "\n", "\n", "\t",
                                 "// c\n", "# c\n", "/* d */\n", "\"\"\"", "é", "\xff", "\r\n", "foo(a, b)", "\0" };
static const gchar* EXTS[] = { ".c", ".h", ".py", ".rs", ".sh", ".go", ".js", ".lua", ".rb", ".txt", "", ".cpp",
                               ".tex", ".mk" };
static const gchar* DIRS[] = { "", "src/", "src/sub/", ".hidden/", "build/", "node_modules/", "lib/", "docs/" };

static gchar* random_source(gsize* len) {
    GString* s = g_string_new(NULL);
    for (gint n = R(80); n > 0; n--) {
        const gchar* t = TOKENS[R(G_N_ELEMENTS(TOKENS))];
        g_string_append_len(s, t, t[0] == '\0' ? 1 : (gssize)strlen(t));
    }
    *len = s->len;
    return g_string_free(s, FALSE);
}

static GPtrArray* made; /* every file made (absolute) */

static gchar* make_project(gint round) {
    gchar* root = g_strdup_printf("%s/p%d", top, round);
    for (gsize d = 0; d < G_N_ELEMENTS(DIRS); d++) {
        gchar* p = g_strdup_printf("%s/%s", root, DIRS[d]);
        g_mkdir_with_parents(p, 0700);
        g_free(p);
    }
    made = g_ptr_array_new_with_free_func(g_free);
    for (gint n = 2 + R(14); n > 0; n--) {
        gchar* p = g_strdup_printf("%s/%sf%d%s", root, DIRS[R(G_N_ELEMENTS(DIRS))], n, EXTS[R(G_N_ELEMENTS(EXTS))]);
        gsize len;
        gchar* text = random_source(&len);
        g_file_set_contents(p, text, (gssize)len, NULL);
        g_free(text);
        g_ptr_array_add(made, p);
    }
    gchar* link = g_strdup_printf("%s/src/loop", root);
    if (symlink(root, link) != 0) printf("no link\n");
    g_free(link);
    if (R(2)) {
        gchar* cmd = g_strdup_printf("cd '%s' && git init -q . && printf 'build/\\n*.txt\\n' > .gitignore && "
                                     "git add src .gitignore 2>/dev/null; true",
                                     root);
        if (system(cmd) != 0) printf("git failed\n");
        g_free(cmd);
    }
    return root;
}

static gboolean keep_some(const gchar* r, gpointer data) {
    return (g_str_hash(r) + GPOINTER_TO_UINT(data)) % 3 != 0;
}

static void write_tags(void) {
    GString* s = g_string_new(NULL);
    static const gchar* NAMES[] = { "foo", "Foo", "foobar", "bar", "main", "x" };
    static const gchar* KINDS[] = { "function", "prototype", "variable", "struct", "member", "macro" };
    for (gint n = R(30); n > 0 && made->len > 0; n--) {
        const gchar* path = R(8) ? g_ptr_array_index(made, R((gint)made->len)) : "/elsewhere.c";
        g_string_append_printf(s, "{\"_type\": \"tag\", \"name\": \"%s\", \"path\": \"%s\", \"pattern\": \"/^int %s;$/\", "
                                  "\"line\": %d, \"kind\": \"%s\"}\n",
                               NAMES[R(G_N_ELEMENTS(NAMES))], path, NAMES[R(G_N_ELEMENTS(NAMES))], 1 + R(30),
                               KINDS[R(G_N_ELEMENTS(KINDS))]);
    }
    gchar* f = g_build_filename(top, "tags.out", NULL);
    g_file_set_contents(f, s->str, (gssize)s->len, NULL);
    g_free(f);
    g_string_free(s, TRUE);
    g_setenv("FAKE_STATUS", R(10) ? "0" : "1", TRUE);
}

static void round_checks(gint round, const gchar* fake) {
    gchar* root = make_project(round);
    gchar* label = g_strdup_printf("round %d", round);
    GCancellable* cancel = g_cancellable_new();
    if (R(15) == 0) g_cancellable_cancel(cancel);

    /* Roots */
    const gchar* probes[] = { root, g_ptr_array_index(made, 0), "/nonexistent/a/b.c", "", NULL, "." };
    for (gsize i = 0; i < G_N_ELEMENTS(probes); i++) {
        same("root", probes[i] ? probes[i] : "NULL", c_code_index_project_root(probes[i]), code_index_project_root(probes[i]));
    }
    /* Listings */
    gboolean ct = 9, rt = 9;
    for (CodeLang fam = 0; fam <= CODE_LANG_LATEX; fam += 1 + R(4)) {
        same("project files", label, dump_files(c_code_index_project_files(root, fam, cancel, &ct), ct),
             dump_files(code_index_project_files(root, fam, cancel, &rt), rt));
    }
    same("all files", label, dump_files(c_code_index_all_files(root, cancel, &ct), ct),
         dump_files(code_index_all_files(root, cancel, &rt), rt));
    same("all files NULL", label, dump_files(c_code_index_all_files(NULL, NULL, NULL), 0),
         dump_files(code_index_all_files(NULL, NULL, NULL), 0));
    for (gint k = 0; k < 3; k++) {
        gboolean ignored = R(2);
        guint max = (guint)R(12);
        gpointer data = GUINT_TO_POINTER(R(3));
        CodeIndexKeepFunc keep = R(2) ? keep_some : NULL;
        same("some files", label, dump_files(c_code_index_some_files(root, ignored, keep, data, max, cancel, &ct), ct),
             dump_files(code_index_some_files(root, ignored, keep, data, max, cancel, &rt), rt));
    }

    /* Lookups */
    GPtrArray* files = code_index_all_files(root, NULL, NULL);
    if (R(4) == 0) g_ptr_array_add(files, g_strdup("/nonexistent/z.c"));
    GHashTable* texts = NULL;
    if (R(2)) {
        texts = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, g_free);
        for (gint n = R(4); n > 0; n--) {
            gsize len;
            const gchar* p = R(4) ? g_ptr_array_index(made, R((gint)made->len)) : "/open/unsaved.py";
            gchar* t = random_source(&len);
            g_hash_table_replace(texts, g_strdup(p), g_strdup(t)); /* a buffer is a C string */
            g_free(t);
        }
    }
    gchar* cache_c = g_strdup_printf("%s/cache%d.c", top, round);
    gchar* cache_r = g_strdup_printf("%s/cache%d.r", top, round);
    gboolean with_tags = R(3) == 0;
    if (with_tags) write_tags();
    CodeTagsIndex* tc = with_tags ? code_tags_index_new(fake, cache_c) : NULL;
    CodeTagsIndex* tr = with_tags ? code_tags_index_new(fake, cache_r) : NULL;
    static const gchar* NAMES[] = { "foo", "Foo", "foobar", "bar", "main", "x", "", "fo", "baz" };
    for (gint k = 0; k < 4; k++) {
        const gchar* name = NAMES[R(G_N_ELEMENTS(NAMES))];
        const gchar* origin = R(4) ? g_ptr_array_index(made, R((gint)made->len)) : (R(2) ? NULL : "/open/unsaved.py");
        CodeLang lang = (CodeLang)R(CODE_LANG_LATEX + 1);
        CodeQuery qc = { name, lang, R(2), origin, texts, tc };
        CodeQuery qr = qc;
        qr.tags = tr;
        GPtrArray* fl = R(6) ? files : NULL;
        same("find", label, dump_matches(c_code_index_find(&qc, fl, cancel, &ct), ct),
             dump_matches(code_index_find(&qr, fl, cancel, &rt), rt));
        same("references", label, dump_refs(c_code_index_references(name, lang, origin, texts, fl, cancel, &ct), ct),
             dump_refs(code_index_references(name, lang, origin, texts, fl, cancel, &rt), rt));
        const gchar* query = R(8) ? NAMES[R(G_N_ELEMENTS(NAMES))] : NULL;
        guint kinds = R(3) ? 0 : (guint)R(1 << 12);
        guint limit = (guint)R(15);
        gboolean counts = R(4) != 0;
        guint cc[CODE_SYM_N_KINDS] = { 7 }, rc[CODE_SYM_N_KINDS] = { 7 };
        GPtrArray* a = c_code_index_search_symbols(query, kinds, lang, tc, texts, fl, limit, cancel, &ct, counts ? cc : NULL);
        GPtrArray* b = code_index_search_symbols(query, kinds, lang, tr, texts, fl, limit, cancel, &rt, counts ? rc : NULL);
        GString* x = g_string_new(NULL);
        GString* y = g_string_new(NULL);
        for (gint i = 0; i < CODE_SYM_N_KINDS; i++) {
            g_string_append_printf(x, "%u ", cc[i]);
            g_string_append_printf(y, "%u ", rc[i]);
        }
        gchar* da = dump_matches(a, ct);
        gchar* db = dump_matches(b, rt);
        g_string_append(x, da);
        g_string_append(y, db);
        g_free(da);
        g_free(db);
        same("search", label, g_string_free(x, FALSE), g_string_free(y, FALSE));
    }
    same("find NULL", "", dump_matches(c_code_index_find(NULL, files, NULL, NULL), 0),
         dump_matches(code_index_find(NULL, files, NULL, NULL), 0));
    if (tc != NULL) code_tags_index_free(tc);
    if (tr != NULL) code_tags_index_free(tr);
    if (texts != NULL) g_hash_table_destroy(texts);
    g_ptr_array_unref(files);
    g_ptr_array_unref(made);
    g_object_unref(cancel);
    g_free(cache_c);
    g_free(cache_r);
    g_free(label);
    g_free(root);
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 100;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 1);
    top = g_dir_make_tmp("difftest-index-XXXXXX", NULL);
    gchar* fake = g_build_filename(top, "ctags", NULL);
    gchar* script = g_strdup_printf("#!/bin/sh\ncat > /dev/null\ncat '%s/tags.out'\nexit $FAKE_STATUS\n", top);
    g_file_set_contents(fake, script, -1, NULL);
    g_chmod(fake, 0755);
    g_setenv("GIT_CONFIG_GLOBAL", "/dev/null", TRUE);
    for (gint round = 0; round < iters; round++) round_checks(round, fake);
    printf("%d rounds, %ld comparisons, %ld items, %d differences\n", iters, compared, items / 2, failures);
    gchar* cmd = g_strdup_printf("rm -rf '%s'", top);
    if (system(cmd) != 0) printf("could not remove %s\n", top);
    return failures != 0;
}
