/* Differential test: old C json_view (c_*) vs the Rust port.
 * usage: run <iterations> <seed> [JSON files...]: random documents, then
 * each file whole, cut and damaged (300 copies). Compares the four views
 * (text, spans, folds, paths, info, errors) and the JsonValue API on every
 * node of the tree. */
#include "formats/json_view.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

gboolean c_json_view_append(PreviewDoc* doc, const gchar* text, gsize len, JsonViewInfo* info, GError** error);
gboolean c_json_view_append_folded(PreviewDoc* doc, const gchar* text, gsize len, gboolean cut,
                                   const PreviewFold* fold, JsonViewInfo* info, GError** error);
gboolean c_json_view_build(PreviewDoc* doc, const gchar* text, gsize len, gboolean cut, const PreviewFold* fold,
                           const gchar* note, GError** error);
gboolean c_json_view_build_tree(PreviewDoc* doc, const gchar* text, gsize len, gboolean cut,
                                const PreviewFold* fold, const gchar* note, GError** error);
JsonValue* c_json_value_parse(const gchar* text, gsize len, GError** error);
void c_json_value_free(JsonValue* value);
JsonValueType c_json_value_get_type(const JsonValue* value);
const JsonValue* c_json_value_get(const JsonValue* value, const gchar* key);
guint c_json_value_get_length(const JsonValue* value);
const JsonValue* c_json_value_get_item(const JsonValue* value, guint index);
gchar* c_json_value_dup_key(const JsonValue* member);
gchar* c_json_value_dup_string(const JsonValue* value);
gchar* c_json_value_dup_text(const JsonValue* value);
gdouble c_json_value_get_number(const JsonValue* value);
gchar* c_json_value_to_json(const JsonValue* value);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;
static glong compared, parsed_views, parsed_values;

static void same(const gchar* what, const gchar* input, gsize len, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 120 ? i - 120 : 0;
        printf("DIFF %s at %zu\n  input: %.*s\n  C:    %.300s\n  Rust: %.300s\n", what, i, (int)MIN(len, 600),
               input, c + from, r + from);
    }
    g_free(c);
    g_free(r);
}

/* A damaged copy of data[0..len): 1 to 4 random bytes replaced, inserted or
 * removed, often bytes that matter (invalid UTF-8, NUL, controls, syntax).
 * Returns a NUL-terminated copy, its length in *out_len. */
static gchar* damage(const gchar* data, gsize len, gsize* out_len) {
    static const guchar SPECIAL[] = { 0, 0xff, 0xc3, 0xe2, 0xf0, 0x80, '\t', '\r', '\n', '"', '\'', '[', ']',
                                      '{', '}', ':', ',', '-', '/', '*', ' ', '\\', 'u', 'e', '.', 0xEF };
    gchar* copy = g_malloc(len + 8);
    memcpy(copy, data, len);
    gsize n = len;
    for (gint k = 1 + R(4); k > 0 && n > 0; k--) {
        gsize at = (gsize)R((gint)n);
        guchar b = R(2) ? SPECIAL[R(sizeof SPECIAL)] : (guchar)R(256);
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

static void dump_error(GString* s, GError* e) {
    g_string_append_printf(s, "err=%s:%d:%s|", e ? g_quark_to_string(e->domain) : "-", e ? e->code : 0,
                           e ? e->message : "-");
}

static gchar* dump_doc(gboolean ok, PreviewDoc* d, GError* e, const gchar* extra) {
    GString* s = g_string_new(extra);
    g_string_append_printf(s, "%d ", ok);
    dump_error(s, e);
    g_string_append_printf(s, "mono %d wrap %d: ", d->monospace, d->wrap);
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

static void check_views(const gchar* text, gsize len, gboolean cut, const PreviewFold* fold, const gchar* note) {
    for (gint mode = 0; mode < 4; mode++) {
        PreviewDoc* dc = preview_doc_new();
        PreviewDoc* dr = preview_doc_new();
        if (R(5) == 0) {
            preview_doc_append(dc, PREVIEW_STYLE_BOLD, "Before\n");
            preview_doc_append(dr, PREVIEW_STYLE_BOLD, "Before\n");
        }
        GError *ec = NULL, *er = NULL;
        gboolean bc, br;
        gchar *xc = NULL, *xr = NULL;
        if (mode <= 1) {
            JsonViewInfo ic = { 7, 7, 7, 7, 7, 7 }, ir = { 7, 7, 7, 7, 7, 7 };
            if (mode == 0) {
                bc = c_json_view_append(dc, text, len, &ic, &ec);
                br = json_view_append(dr, text, len, &ir, &er);
            } else {
                gboolean no_info = R(5) == 0;
                bc = c_json_view_append_folded(dc, text, len, cut, fold, no_info ? NULL : &ic, &ec);
                br = json_view_append_folded(dr, text, len, cut, fold, no_info ? NULL : &ir, &er);
            }
            xc = g_strdup_printf("%d|%u|%d|%u|%d|%d|", ic.lines, ic.n_values, ic.root, ic.n_root_items, ic.level, ic.cut);
            xr = g_strdup_printf("%d|%u|%d|%u|%d|%d|", ir.lines, ir.n_values, ir.root, ir.n_root_items, ir.level, ir.cut);
        } else if (mode == 2) {
            bc = c_json_view_build(dc, text, len, cut, fold, note, &ec);
            br = json_view_build(dr, text, len, cut, fold, note, &er);
        } else {
            bc = c_json_view_build_tree(dc, text, len, cut, fold, note, &ec);
            br = json_view_build_tree(dr, text, len, cut, fold, note, &er);
        }
        parsed_views += bc;
        static const gchar* NAMES[] = { "append", "append_folded", "build", "tree" };
        same(NAMES[mode], text, len, dump_doc(bc, dc, ec, xc), dump_doc(br, dr, er, xr));
        g_free(xc);
        g_free(xr);
        g_clear_error(&ec);
        g_clear_error(&er);
        preview_doc_free(dc);
        preview_doc_free(dr);
    }
}

/* The JsonValue API through function pointers, for both versions */
typedef struct {
    JsonValueType (*get_type)(const JsonValue*);
    const JsonValue* (*get)(const JsonValue*, const gchar*);
    guint (*get_length)(const JsonValue*);
    const JsonValue* (*get_item)(const JsonValue*, guint);
    gchar* (*dup_key)(const JsonValue*);
    gchar* (*dup_string)(const JsonValue*);
    gchar* (*dup_text)(const JsonValue*);
    gdouble (*get_number)(const JsonValue*);
    gchar* (*to_json)(const JsonValue*);
} Api;

static const Api C_API = { c_json_value_get_type, c_json_value_get, c_json_value_get_length, c_json_value_get_item,
                           c_json_value_dup_key, c_json_value_dup_string, c_json_value_dup_text,
                           c_json_value_get_number, c_json_value_to_json };
static const Api RUST_API = { json_value_get_type, json_value_get, json_value_get_length, json_value_get_item,
                              json_value_dup_key, json_value_dup_string, json_value_dup_text,
                              json_value_get_number, json_value_to_json };

static void append_owned(GString* s, const gchar* label, gchar* text) {
    g_string_append_printf(s, "%s=%s|", label, text != NULL ? text : "(null)");
    g_free(text);
}

/* Index of found among the items of v, -1 if NULL, -2 if not an item */
static gint index_of(const Api* api, const JsonValue* v, const JsonValue* found) {
    if (found == NULL) return -1;
    for (guint i = 0; i < api->get_length(v); i++) {
        if (api->get_item(v, i) == found) return (gint)i;
    }
    return -2;
}

static void dump_value(const Api* api, GString* s, const JsonValue* v, guint depth) {
    g_string_append_printf(s, "(t%d n%u ", api->get_type(v), api->get_length(v));
    append_owned(s, "k", api->dup_key(v));
    append_owned(s, "s", api->dup_string(v));
    append_owned(s, "x", api->dup_text(v));
    g_string_append_printf(s, "num=%.17g|", api->get_number(v));
    if (depth < 3) append_owned(s, "j", api->to_json(v));
    static const gchar* KEYS[] = { "a", "b", "cells", "source", "", "x y", "é" };
    for (guint k = 0; k < G_N_ELEMENTS(KEYS); k++) {
        g_string_append_printf(s, "g%u=%d|", k, index_of(api, v, api->get(v, KEYS[k])));
    }
    guint n = api->get_length(v);
    for (guint i = 0; i <= n; i++) {
        const JsonValue* child = api->get_item(v, i);
        if (child == NULL) {
            g_string_append(s, "-");
            continue;
        }
        gchar* key = api->dup_key(child);
        if (key != NULL) g_string_append_printf(s, "get=%d|", index_of(api, v, api->get(v, key)));
        g_free(key);
        dump_value(api, s, child, depth + 1);
    }
    g_string_append_c(s, ')');
}

static void check_values(const gchar* text, gsize len) {
    GError *ec = NULL, *er = NULL;
    JsonValue* vc = c_json_value_parse(text, len, &ec);
    JsonValue* vr = json_value_parse(text, len, &er);
    GString* sc = g_string_new(NULL);
    GString* sr = g_string_new(NULL);
    dump_error(sc, ec);
    dump_error(sr, er);
    parsed_values += vc != NULL;
    if (vc != NULL) dump_value(&C_API, sc, vc, 0);
    if (vr != NULL) dump_value(&RUST_API, sr, vr, 0);
    append_owned(sc, "null", c_json_value_to_json(NULL));
    append_owned(sr, "null", json_value_to_json(NULL));
    g_string_append_printf(sc, "%d%d%u", c_json_value_get(NULL, "a") == NULL, c_json_value_get_item(NULL, 0) == NULL,
                           c_json_value_get_length(NULL));
    g_string_append_printf(sr, "%d%d%u", json_value_get(NULL, "a") == NULL, json_value_get_item(NULL, 0) == NULL,
                           json_value_get_length(NULL));
    same("values", text, len, g_string_free(sc, FALSE), g_string_free(sr, FALSE));
    c_json_value_free(vc);
    json_value_free(vr);
    g_clear_error(&ec);
    g_clear_error(&er);
}

static GHashTable* toggled;

static void check(const gchar* text, gsize len) {
    gboolean cut = R(3) == 0;
    PreviewFold fold = { R(3) == 0 ? R(4) : PREVIEW_FOLD_AUTO, toggled };
    if (R(6) == 0) fold.level = PREVIEW_FOLD_OPEN;
    check_views(text, len, cut, R(4) == 0 ? NULL : &fold, R(3) == 0 ? "(cut)" : NULL);
    check_values(text, len);
}

static const gchar* KEYS[] = { "a", "b", "\"a\"", "'b'", "\"x y\"", "cells", "source", "$id", "_k", "\"é\"",
                               "\"\\u0041\"", "\"\"", "1x", "\"a\\\"b\"" };
static const gchar* SCALARS[] = {
    "1", "-2.5e3", "+.5", "0x1F", "1_000", "true", "false", "null", "NaN", "Infinity", "-Infinity", "\"str\"",
    "'single'", "\"esc \\n\\t\\\\ \\\" \\/ \\b\\f\\r\"", "\"\\u00e9\\u20AC\"", "\"\\ud83d\\ude00\"", "\"\\ud83d x\"",
    "\"\\udc00\"", "\"\\u0000z\"", "\"\\u12\"", "\"\\u 0x1\"", "\"\\u-001\"", "\"tab\there\"", "\"é ✓\"", "\"\"",
    "\"a\\\"", "\"\\\\\"", "trueish", "Nan", "\"unterminated", "1.e", "-", "\"\xff\xfe\"",
};
static const gchar* JUNK[] = { " ", "\n", "\r\n", "\t", "// c\n", "/* c */", "/* open", ",", "\xEF\xBB\xBF", "" };

static void random_value(GString* s, gint depth) {
    if (R(8) == 0) g_string_append(s, JUNK[R(G_N_ELEMENTS(JUNK))]);
    gint kind = depth > 4 ? 2 : R(4);
    if (kind == 0 || kind == 1) {
        gboolean object = kind == 0;
        g_string_append_c(s, object ? '{' : '[');
        gint n = R(6);
        for (gint i = 0; i < n; i++) {
            if (i > 0) g_string_append(s, R(10) ? "," : "");
            if (R(4) == 0) g_string_append(s, R(2) ? "\n  " : " ");
            if (object) {
                g_string_append(s, KEYS[R(G_N_ELEMENTS(KEYS))]);
                g_string_append(s, R(10) ? ": " : " ");
            }
            random_value(s, depth + 1);
        }
        if (R(6) == 0) g_string_append_c(s, ',');
        if (R(20)) g_string_append_c(s, object ? '}' : ']');
    } else {
        g_string_append(s, SCALARS[R(G_N_ELEMENTS(SCALARS))]);
    }
    if (R(8) == 0) g_string_append(s, JUNK[R(G_N_ELEMENTS(JUNK))]);
}

static gchar* random_json(gint it, gsize* len) {
    GString* s = g_string_new(NULL);
    if (it == 0) {
        for (gint i = 0; i < 300; i++) g_string_append_c(s, '[');  /* deeper than MAX_DEPTH */
    } else if (it == 1 || it == 2) {
        /* Long documents: auto-folding, the line cap */
        g_string_append(s, "{\"list\": [");
        for (gint i = 0; i < (it == 1 ? 3000 : 12000); i++) {
            g_string_append_printf(s, "%s{\"id\": %d, \"tags\": [\"a\", \"b\"], \"m\": {\"x\": [1, {\"y\": 2}]}}",
                                   i ? "," : "", i);
        }
        g_string_append(s, "]}");
    } else if (R(5) == 0) {
        gint n = 1 + R(5); /* JSON Lines */
        for (gint i = 0; i < n; i++) {
            random_value(s, 1);
            g_string_append(s, R(8) ? "\n" : " ");
        }
    } else {
        random_value(s, 0);
    }
    *len = s->len;
    if (R(8) == 0 && s->len > 0) *len = (gsize)R((gint)s->len + 1);
    return g_string_free(s, FALSE);
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 20000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 1);
    toggled = g_hash_table_new(g_str_hash, g_str_equal);
    g_hash_table_add(toggled, (gpointer) "$.a");
    g_hash_table_add(toggled, (gpointer) "$[1]");
    g_hash_table_add(toggled, (gpointer) "$.list[3].m");

    for (gint it = 0; it < iters; it++) {
        gsize len;
        gchar* text = random_json(it, &len);
        check(text, len);
        if (R(4) == 0) {
            gsize n;
            gchar* bad = damage(text, len, &n);
            check(bad, n);
            g_free(bad);
        }
        g_free(text);
    }
    gint files = 0;
    for (gint a = 3; a < argc; a++) {
        gchar* data = NULL;
        gsize len = 0;
        if (!g_file_get_contents(argv[a], &data, &len, NULL)) continue;
        files++;
        check(data, len);
        for (gint d = 0; d < 10 && len > 0; d++) check(data, (gsize)R((gint)len));
        for (gint d = 0; d < 300 && len > 0; d++) {
            gsize n;
            gchar* bad = damage(data, len, &n);
            check(bad, n);
            g_free(bad);
        }
        g_free(data);
    }
    printf("%d iterations, %d files, %ld comparisons (parsed: %ld views, %ld values), %d differences\n", iters, files,
           compared, parsed_views, parsed_values, failures);
    return failures != 0;
}
