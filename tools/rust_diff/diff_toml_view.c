/* Differential test: old C toml_view (c_*) vs the Rust port */
#include "formats/toml_view.h"

#include <stdio.h>
#include <string.h>

gboolean c_toml_view_append(PreviewDoc* doc, const gchar* text, gsize len, gboolean cut, const PreviewFold* fold,
                            TomlViewInfo* info, GError** error);
gboolean c_toml_view_build(PreviewDoc* doc, const gchar* text, gsize len, gboolean cut, const PreviewFold* fold,
                           const gchar* note, GError** error);
gboolean c_toml_view_build_tree(PreviewDoc* doc, const gchar* text, gsize len, gboolean cut, const PreviewFold* fold,
                                const gchar* note, GError** error);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;

static void same(const gchar* what, const gchar* input, gchar* c, gchar* r) {
    if (g_strcmp0(c, r) != 0 && failures++ < 5) printf("DIFF %s\n  input: %.600s\n  C:    %.1500s\n  Rust: %.1500s\n", what, input, c, r);
    g_free(c);
    g_free(r);
}

static gchar* dump(gboolean ok, PreviewDoc* d, GError* e) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%d %s mono %d wrap %d: ", ok, e ? e->message : "-", d->monospace, d->wrap);
    g_string_append_len(s, d->text->str, (gssize)d->text->len);
    for (guint i = 0; i < d->spans->len; i++) {
        PreviewSpan* sp = &g_array_index(d->spans, PreviewSpan, i);
        g_string_append_printf(s, " [%d-%d %d %s]", sp->start, sp->end, sp->style, sp->arg ? sp->arg : "");
    }
    for (guint i = 0; i < d->folds->len; i++) {
        PreviewFoldPoint* f = &g_array_index(d->folds, PreviewFoldPoint, i);
        g_string_append_printf(s, " F(%d-%d %s %d)", f->start, f->end, f->id, f->folded);
    }
    for (guint i = 0; i < d->paths->len; i++) {
        PreviewPathPoint* p = &g_array_index(d->paths, PreviewPathPoint, i);
        g_string_append_printf(s, " P(%d %s)", p->start, p->path);
    }
    return g_string_free(s, FALSE);
}

static const gchar* PIECES[] = {
    "title = \"TOML\"", "[owner]", "name = 'Tom'", "dob = 1979-05-27T07:32:00-08:00", "d = 1979-05-27 07:32:00",
    "[database]", "enabled = true", "off = false", "ports = [ 8000, 8001, 8002 ]", "data = [ [\"delta\", \"phi\"], [3.14] ]",
    "temp = { cpu = 79.5, case = 72.0 }", "[servers]", "[servers.alpha]", "ip = \"10.0.0.1\"", "[servers.beta]",
    "[[products]]", "[[products.variants]]", "[[ products ]]", "sku = 738594937", "a.b.c = 1", "\"quoted.key\" = 2",
    "'lit' = 3", "\"esc\\\"q\" = 4", "x = inf", "y = nan", "z = -inf", "h = 0xDEADBEEF", "n = 1_000", "f = +1.5e3",
    "s = \"\"\"multi", "line\"\"\"", "t = '''raw", "text'''", "q = \"\"\"a \"quoted\" word\"\"\"\"", "arr = [",
    "  1,", "  2, # comment", "]", "tbl = {", "  k = \"v\",", "}", "# comment", "  # indented", "", "",
    "bad line", "k = ", "k == 1", "[unclosed", "[[a]", "k = \"open", "k = [1 2]", "k = {a = 1 b = 2}", "= 1",
    "k = 1 # trailing", "k = 1 junk", "k = \"\\", "[a.\"b c\".d]", "[ x . y ]", "deep = [[[[[[1]]]]]]", "e = []",
    "g = {}", "k = 'unterminated", "kk = \"tab\tin\"", "\xEF\xBB\xBF", "k = \"\"\"x\\", "u = \"é日本\"",
    "k = 1979-05-27", "k = 07:32:00", "k\t=\t1", "k = [\n]", "w = { a.b = 1, c = [1, {d = 2}] }",
};

static gchar* random_doc(gint max) {
    GString* s = g_string_new(NULL);
    gint n = 1 + R(max);
    for (gint i = 0; i < n; i++) {
        g_string_append(s, PIECES[R(G_N_ELEMENTS(PIECES))]);
        g_string_append(s, R(10) ? "\n" : "\r\n");
    }
    return g_string_free(s, FALSE);
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 20000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 42);
    gint good = 0;
    for (gint it = 0; it < iters; it++) {
        gchar* text = random_doc(R(5) == 0 ? 200 : 25);
        gsize len = strlen(text);
        if (R(8) == 0 && len > 0) len = (gsize)R((gint)len + 1);
        gboolean cut = R(3) == 0;
        /* C over-read: a cut basic string ending in a backslash (not compared) */
        if (cut) {
            gsize keep = len;
            while (keep > 0 && text[keep - 1] != '\n') keep--;
            gsize k = keep;
            while (k > 0 && (text[k - 1] == '\n' || text[k - 1] == '\r')) k--;
            if (k > 0 && text[k - 1] == '\\') {
                g_free(text);
                continue;
            }
        }
        static GHashTable* toggled; if (toggled == NULL) { toggled = g_hash_table_new(g_str_hash, g_str_equal); g_hash_table_add(toggled, (gpointer)"servers"); g_hash_table_add(toggled, (gpointer)"arr"); }
        PreviewFold fold = { R(3) == 0 ? R(5) : PREVIEW_FOLD_AUTO, toggled };
        if (R(6) == 0) fold.level = PREVIEW_FOLD_OPEN;
        const PreviewFold* f = R(4) == 0 ? NULL : &fold;
        const gchar* note = R(3) == 0 ? "(cut)" : NULL;
        for (gint mode = 0; mode < 3; mode++) {
            PreviewDoc* dc = preview_doc_new();
            PreviewDoc* dr = preview_doc_new();
            GError *ec = NULL, *er = NULL;
            gboolean bc, br;
            gchar *xc = g_strdup(""), *xr = g_strdup("");
            if (mode == 0) {
                TomlViewInfo ic = { 9, 9, 9, 9 }, ir = { 9, 9, 9, 9 };
                bc = c_toml_view_append(dc, text, len, cut, f, &ic, &ec);
                br = toml_view_append(dr, text, len, cut, f, &ir, &er);
                g_free(xc);
                g_free(xr);
                xc = g_strdup_printf("%u %u %d %d", ic.n_tables, ic.n_keys, ic.level, ic.cut);
                xr = g_strdup_printf("%u %u %d %d", ir.n_tables, ir.n_keys, ir.level, ir.cut);
            } else if (mode == 1) {
                bc = c_toml_view_build(dc, text, len, cut, f, note, &ec);
                br = toml_view_build(dr, text, len, cut, f, note, &er);
            } else {
                bc = c_toml_view_build_tree(dc, text, len, cut, f, note, &ec);
                br = toml_view_build_tree(dr, text, len, cut, f, note, &er);
            }
            good += bc;
            gchar* sc = dump(bc, dc, ec);
            gchar* sr = dump(br, dr, er);
            same(mode == 0 ? "append" : mode == 1 ? "build" : "tree", text, g_strconcat(xc, sc, NULL), g_strconcat(xr, sr, NULL));
            g_free(sc);
            g_free(sr);
            g_free(xc);
            g_free(xr);
            g_clear_error(&ec);
            g_clear_error(&er);
            preview_doc_free(dc);
            preview_doc_free(dr);
        }
        g_free(text);
    }
    printf("%d iterations, %d differences (%d parsed)\n", iters, failures, good);
    return failures != 0;
}
