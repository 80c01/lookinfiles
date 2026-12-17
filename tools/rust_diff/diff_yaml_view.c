/* Differential test: old C yaml_view (c_*) vs the Rust port */
#include "formats/yaml_view.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

gboolean c_yaml_view_append(PreviewDoc* doc, const gchar* text, gsize len, gboolean cut,
                            const PreviewFold* fold, YamlViewInfo* info, GError** error);
gboolean c_yaml_view_build(PreviewDoc* doc, const gchar* text, gsize len, gboolean cut,
                           const PreviewFold* fold, const gchar* note, GError** error);
gboolean c_yaml_view_build_tree(PreviewDoc* doc, const gchar* text, gsize len, gboolean cut,
                                const PreviewFold* fold, const gchar* note, GError** error);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;

/* A damaged copy of data[0..len): 1 to 4 random bytes replaced, inserted or
 * removed, often bytes that matter (invalid UTF-8, NUL, controls, syntax).
 * Returns a NUL-terminated copy, its length in *out_len. */
static gchar* damage(const gchar* data, gsize len, gboolean allow_nul, gsize* out_len) {
    static const guchar SPECIAL[] = { 0, 0xff, 0xc3, 0xe2, 0xf0, 0x80, '\t', '\r', '\n', '<', '>', '&', '"', '\'',
                                      '[', ']', '{', '}', ':', ',', '-', '#', ' ', '\\', '|', 0x1b };
    gchar* copy = g_malloc(len + 8);
    memcpy(copy, data, len);
    gsize n = len;
    for (gint k = 1 + R(4); k > 0 && n > 0; k--) {
        gsize at = (gsize)R((gint)n);
        guchar b = R(2) ? SPECIAL[R(sizeof SPECIAL)] : (guchar)R(256);
        if (b == 0 && !allow_nul) b = 'x';
        gint op = R(4);
        if (op == 0 && n < len + 4) {
            memmove(copy + at + 1, copy + at, n - at);
            copy[at] = (gchar)b;
            n++;
        } else if (op == 1 && n > 1) {
            memmove(copy + at, copy + at + 1, n - at - 1);
            n--;
        } else {
            copy[at] = (gchar)b;
        }
    }
    copy[n] = '\0';
    *out_len = n;
    return copy;
}

static void same(const gchar* what, const gchar* input, gchar* c, gchar* r) {
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        printf("DIFF %s\n  input: %.500s\n  C:     %.1200s\n  Rust:  %.1200s\n", what, input, c, r);
    }
    g_free(c);
    g_free(r);
}

static gchar* dump(gboolean ok, PreviewDoc* d, GError* e) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%d err=%u:%d:%s mono %d wrap %d: ",
                           ok, e ? e->domain : 0u, e ? e->code : 0, e ? e->message : "-",
                           d->monospace, d->wrap);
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
    "name: build & test", "count: 42", "pi: 3.14", "neg: -1.5e2", "infv: .inf", "nanv: .NaN",
    "flag: true", "off_k: off", "nil: ~", "yes_k: yes", "str: \"quoted\\\"x\"", "lit: 'it''s ok'",
    "\"q key\": 1", "'s''k': 2", "ref: *defaults", "anc: &defaults", "tag: !!str hello",
    "empty:", "arr: [main, \"release/*\", 1, true, {k: v}]", "obj: {a: 1, b: [2, 3]}",
    "multi_flow: [\"--port\",\n             \"8080\"]", "commented: 1 # inline note",
    "block_lit: |\n  line 1\n\n  line 2 # not comment", "block_fold: >-\n  builds\n  guide",
    "plain: first line\n  second line", "  sub: 1", "  sub2:\n    deep: 2", "    deep2: 3",
    "  - item1", "  - k: v\n    l: 2", "- top_item", "- - nested", "- name:\n    val",
    "# comment", "---", "...", "--- scalar doc", "%YAML 1.2", "", "  ",
    "bad:\n\tindent: 1", "? complex\n: key", "unterm: \"open", "unclosed: [1, 2",
    "unclosed_m: {a: 1", "trail: 'x' junk", "bad_indent: 1\n  x: 2", "- a\nb: 1",
    "plain_with_key:\n  val\n  bad: 1", "no_key_here",
};

static gchar* random_yaml(gint it) {
    if (it == 0) {
        /* Exceed MAX_DEPTH (128) */
        GString* deep = g_string_new(NULL);
        for (gint i = 0; i < 135; i++) {
            for (gint j = 0; j < i; j++) g_string_append_c(deep, ' ');
            g_string_append_printf(deep, "k%d:\n", i);
        }
        return g_string_free(deep, FALSE);
    }
    if (it == 1) {
        /* > TEXT_OUTLINE_MAX_LINES (10000) to test auto-level folding */
        GString* big = g_string_new("items:\n");
        for (gint i = 0; i < 2000; i++) {
            g_string_append_printf(big, "- id: %d\n  meta:\n    a: 1\n    b: 2\n    c: 3\n  done: true\n", i);
        }
        return g_string_free(big, FALSE);
    }
    GString* s = g_string_new(NULL);
    if (R(6) == 0) g_string_append(s, "\xEF\xBB\xBF");
    gint n = R(18);
    for (gint i = 0; i < n; i++) {
        g_string_append(s, PIECES[R(G_N_ELEMENTS(PIECES))]);
        g_string_append(s, R(8) ? "\n" : "\r\n");
    }
    return g_string_free(s, FALSE);
}

static void check_doc(const gchar* text, gsize len, gboolean cut, const PreviewFold* f, const gchar* note) {
    for (gint mode = 0; mode < 3; mode++) {
        PreviewDoc* dc = preview_doc_new();
        PreviewDoc* dr = preview_doc_new();
        if (mode == 0 && R(5) == 0) {
            preview_doc_append(dc, PREVIEW_STYLE_BOLD, "Before\n");
            preview_doc_append(dr, PREVIEW_STYLE_BOLD, "Before\n");
        }
        GError *ec = NULL, *er = NULL;
        gboolean bc, br;
        gchar *xc = g_strdup(""), *xr = g_strdup("");
        if (mode == 0) {
            YamlViewInfo ic = { 99, 99, 99, 99, 99 }, ir = { 99, 99, 99, 99, 99 };
            bc = c_yaml_view_append(dc, text, len, cut, f, &ic, &ec);
            br = yaml_view_append(dr, text, len, cut, f, &ir, &er);
            g_free(xc);
            g_free(xr);
            xc = bc ? g_strdup_printf("%u|%d|%u|%d|%d|", ic.n_documents, ic.root, ic.n_root, ic.level, ic.cut) : g_strdup("");
            xr = br ? g_strdup_printf("%u|%d|%u|%d|%d|", ir.n_documents, ir.root, ir.n_root, ir.level, ir.cut) : g_strdup("");
        } else if (mode == 1) {
            bc = c_yaml_view_build(dc, text, len, cut, f, note, &ec);
            br = yaml_view_build(dr, text, len, cut, f, note, &er);
        } else {
            bc = c_yaml_view_build_tree(dc, text, len, cut, f, note, &ec);
            br = yaml_view_build_tree(dr, text, len, cut, f, note, &er);
        }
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
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 20000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 1);

    static GHashTable* toggled;
    toggled = g_hash_table_new(g_str_hash, g_str_equal);
    g_hash_table_add(toggled, (gpointer)"on");
    g_hash_table_add(toggled, (gpointer)"items[7].meta");
    g_hash_table_add(toggled, (gpointer)"arr");

    for (gint i = 3; i < argc; i++) {
        gchar* data = NULL;
        gsize len = 0;
        if (!g_file_get_contents(argv[i], &data, &len, NULL)) continue;
        PreviewFold fold = { PREVIEW_FOLD_AUTO, toggled };
        check_doc(data, len, FALSE, &fold, NULL);
        for (gint d = 0; d < 10 && len > 0; d++) {
            gsize cut = (gsize)R((gint)len);
            check_doc(data, cut, d % 2 == 0, &fold, "(cut)");
        }
        /* No NUL: the old C loops for ever on one inside [...] or {...} */
        for (gint d = 0; d < 300 && len > 0; d++) {
            gsize n;
            gchar* bad = damage(data, len, FALSE, &n);
            check_doc(bad, n, R(3) == 0, &fold, R(2) ? "(cut)" : NULL);
            g_free(bad);
        }
        g_free(data);
    }

    for (gint it = 0; it < iters; it++) {
        gchar* text = random_yaml(it);
        gsize len = strlen(text);
        if (it >= 2 && R(8) == 0 && len > 0) {
            len = (gsize)R((gint)len + 1);
        }
        gboolean cut = R(3) == 0;
        PreviewFold fold = { R(3) == 0 ? R(4) : PREVIEW_FOLD_AUTO, toggled };
        if (R(6) == 0) fold.level = PREVIEW_FOLD_OPEN;
        const PreviewFold* f = R(4) == 0 ? NULL : &fold;
        const gchar* note = R(3) == 0 ? "(cut)" : NULL;
        check_doc(text, len, cut, f, note);
        g_free(text);
    }
    printf("%d iterations, %d differences\n", iters, failures);
    return failures != 0;
}
