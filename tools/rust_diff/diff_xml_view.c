/* Differential test: old C xml_view (c_*) vs the Rust port */
#include "formats/xml_view.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

gboolean c_xml_view_append(PreviewDoc* doc, const gchar* text, gsize len, gboolean cut,
                           const PreviewFold* fold, XmlViewInfo* info, GError** error);
gboolean c_xml_view_build(PreviewDoc* doc, const gchar* text, gsize len, gboolean cut,
                          const PreviewFold* fold, const gchar* note, GError** error);
gboolean c_xml_view_build_tree(PreviewDoc* doc, const gchar* text, gsize len, gboolean cut,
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

static const gchar* TAGS[] = { "item", "s:item", "entry", "v", "note", "a" };

static const gchar* LEAVES[] = {
    "<empty/>", "<e k=\"1\" m='2'/>", "<none></none>", "<v>hello</v>",
    "<v id=\"1\">News &amp; notes</v>", "<v><![CDATA[a < b && c > d]]></v>",
    "<v>   </v>", "<v>line1\n  line2\n\nline3</v>",
    "<v><![CDATA[if (a < b) {\r\n    go();\r\n}]]></v>",
    "<long>this is a fairly long text inside an element that might cross the hundred character inline width threshold easily</long>",
    "<!-- a comment\n   second line -->", "<?pi target=\"x\"?>", "plain text\n  more",
};

static const gchar* BAD_SAMPLES[] = {
    "", "   ", "plain text", "<!-- only comment -->", "<![CDATA[x]]>",
    "<a>", "<a></b>", "</a>", "<a b></a>", "<a b=1></a>", "<a b=\"1\"c=\"2\"/>",
    "<1bad/>", "<a/> trailing", "<a><!-- open</a>", "<a><![CDATA[open</a>",
    "<a><?pi open</a>", "<!DOCTYPE unclosed", "<a>1 < 2</a>", "<a b='unterm/>",
    "<a>\n  <b></c>\n</a>", "</>", "</a x>", "<a></ >",
    "<very_long_root_element_name_exceeding_sixty_four_bytes_for_root_truncation_check/>",
};

static void build_tree(GString* s, gint depth, gint max_depth, gint max_children) {
    const gchar* tag = TAGS[R(G_N_ELEMENTS(TAGS))];
    g_string_append_printf(s, "<%s", tag);
    if (R(3) == 0) g_string_append_printf(s, " id=\"%d\"", R(10));
    if (R(4) == 0) g_string_append(s, "\n  n='é'");
    g_string_append_c(s, '>');
    gint n = 1 + R(max_children);
    for (gint i = 0; i < n; i++) {
        if (depth < max_depth && R(3) == 0) {
            build_tree(s, depth + 1, max_depth, max_children);
        } else {
            g_string_append(s, LEAVES[R(G_N_ELEMENTS(LEAVES))]);
        }
        if (R(3) == 0) g_string_append_c(s, '\n');
    }
    g_string_append_printf(s, "</%s>", tag);
}

static gchar* random_xml(gint it) {
    if (it < (gint)G_N_ELEMENTS(BAD_SAMPLES)) {
        return g_strdup(BAD_SAMPLES[it]);
    }
    if (it == (gint)G_N_ELEMENTS(BAD_SAMPLES)) {
        /* Exceed MAX_DEPTH (256) */
        GString* deep = g_string_new(NULL);
        for (gint i = 0; i < 260; i++) g_string_append(deep, "<a>");
        for (gint i = 0; i < 260; i++) g_string_append(deep, "</a>");
        return g_string_free(deep, FALSE);
    }
    if (it == (gint)G_N_ELEMENTS(BAD_SAMPLES) + 1) {
        /* Large document (> XML_VIEW_MAX_LINES) to test auto-folding and line cap */
        GString* big = g_string_new("<list>");
        for (gint i = 0; i < 2500; i++) {
            g_string_append_printf(big, "<item id=\"%d\"><a>1</a><b><c>2</c></b></item>", i);
        }
        g_string_append(big, "</list>");
        return g_string_free(big, FALSE);
    }
    if (R(8) == 0) {
        return g_strdup(BAD_SAMPLES[R(G_N_ELEMENTS(BAD_SAMPLES))]);
    }
    GString* s = g_string_new(NULL);
    if (R(6) == 0) g_string_append(s, "\xEF\xBB\xBF");
    if (R(2) == 0) g_string_append(s, "<?xml version=\"1.0\"?>\n");
    if (R(4) == 0) g_string_append(s, "<!DOCTYPE note [ <!ENTITY a \"x>y\"> ]>\n");
    if (R(3) == 0) g_string_append(s, "<!-- header -->\n");
    build_tree(s, 0, 3, 4);
    if (R(5) == 0) g_string_append(s, "\n<!-- tail -->");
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
            XmlViewInfo ic = { 99, "xxx", 99, 99 }, ir = { 99, "xxx", 99, 99 };
            bc = c_xml_view_append(dc, text, len, cut, f, &ic, &ec);
            br = xml_view_append(dr, text, len, cut, f, &ir, &er);
            g_free(xc);
            g_free(xr);
            xc = bc ? g_strdup_printf("%u|%s|%d|%d|", ic.n_elements, ic.root, ic.level, ic.cut) : g_strdup("");
            xr = br ? g_strdup_printf("%u|%s|%d|%d|", ir.n_elements, ir.root, ir.level, ir.cut) : g_strdup("");
        } else if (mode == 1) {
            bc = c_xml_view_build(dc, text, len, cut, f, note, &ec);
            br = xml_view_build(dr, text, len, cut, f, note, &er);
        } else {
            bc = c_xml_view_build_tree(dc, text, len, cut, f, note, &ec);
            br = xml_view_build_tree(dr, text, len, cut, f, note, &er);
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
    g_hash_table_add(toggled, (gpointer)"/r/one");
    g_hash_table_add(toggled, (gpointer)"/item/s:item[1]");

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
        for (gint d = 0; d < 300 && len > 0; d++) {
            gsize n;
            gchar* bad = damage(data, len, TRUE, &n);
            check_doc(bad, n, R(3) == 0, &fold, R(2) ? "(cut)" : NULL);
            g_free(bad);
        }
        g_free(data);
    }

    for (gint it = 0; it < iters; it++) {
        gchar* text = random_xml(it);
        gsize len = strlen(text);
        if (it > (gint)G_N_ELEMENTS(BAD_SAMPLES) + 2 && R(8) == 0 && len > 0) {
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
