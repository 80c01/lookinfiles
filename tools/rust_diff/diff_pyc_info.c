/* Differential test: old C pyc_info (c_*) vs the Rust port */
#include "formats/pyc_info.h"

#include <stdio.h>
#include <string.h>

PycInfo* c_pyc_info_parse(const guchar* data, gsize len, GError** error);
void c_pyc_info_free(PycInfo* info);
gboolean c_pyc_info_append(PreviewDoc* doc, const guchar* data, gsize len, GError** error);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;
static guint16 magic;

static void same(const gchar* what, gchar* c, gchar* r) {
    if (g_strcmp0(c, r) != 0 && failures++ < 5) printf("DIFF %s\n  C:    %s\n  Rust: %s\n", what, c, r);
    g_free(c);
    g_free(r);
}

#define S(x) ((x) ? (x) : "NULL")

static gchar* dump(PycInfo* i, GError* e) {
    if (i == NULL) return g_strdup_printf("NULL %s", e ? e->message : "-");
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%u %s %u %d %d %" G_GINT64_FORMAT " %u %s %s %s %u %u %u", i->magic, i->python_version,
                           i->flags, i->hash_based, i->check_hash, i->source_mtime, i->source_size, S(i->hash_hex),
                           S(i->filename), S(i->main_name), i->main_firstlineno, i->main_argcount, i->main_flags);
    for (guint k = 0; k < i->functions->len; k++) {
        PycFunction* f = g_ptr_array_index(i->functions, k);
        g_string_append_printf(s, " F(%s|%s|%u|%u|%u)", S(f->name), S(f->qualname), f->firstlineno, f->argcount, f->flags);
    }
    for (guint k = 0; k < i->names->len; k++) g_string_append_printf(s, " N(%s)", (gchar*)g_ptr_array_index(i->names, k));
    for (guint k = 0; k < i->varnames->len; k++) g_string_append_printf(s, " V(%s)", (gchar*)g_ptr_array_index(i->varnames, k));
    return g_string_free(s, FALSE);
}

static gchar* dump_doc(gboolean ok, PreviewDoc* d, GError* e) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%d %s mono %d wrap %d: ", ok, e ? e->message : "-", d->monospace, d->wrap);
    g_string_append_len(s, d->text->str, (gssize)d->text->len);
    for (guint i = 0; i < d->spans->len; i++) {
        PreviewSpan* sp = &g_array_index(d->spans, PreviewSpan, i);
        g_string_append_printf(s, " [%d-%d %d]", sp->start, sp->end, sp->style);
    }
    return g_string_free(s, FALSE);
}

static void i32(GByteArray* b, guint32 v) {
    guint8 x[4] = { (guint8)v, (guint8)(v >> 8), (guint8)(v >> 16), (guint8)(v >> 24) };
    g_byte_array_append(b, x, 4);
}

static void tag(GByteArray* b, guint8 t) {
    if (R(6) == 0) t |= 0x80; /* a ref */
    g_byte_array_append(b, &t, 1);
}

static void str_obj(GByteArray* b) {
    static const gchar* W[] = { "main", "foo", "Bar.baz", "x", "", "self", "print", "é", "a\0b", "\xff\xfe", "<lambda>", "os.path",
                                "very_long_identifier_name_for_wrapping_tests" };
    const gchar* w = W[R(G_N_ELEMENTS(W))];
    gsize n = w[0] == 'a' && w[1] == '\0' ? 3 : strlen(w);
    if (R(2)) {
        tag(b, "zZ"[R(2)]);
        guint8 l = (guint8)n;
        g_byte_array_append(b, &l, 1);
    } else {
        tag(b, "suaAt"[R(5)]);
        i32(b, R(30) ? (guint32)n : g_rand_int(rnd));
    }
    g_byte_array_append(b, (const guint8*)w, (guint)n);
}

static void object(GByteArray* b, gint depth);

static void tuple_of(GByteArray* b, gint depth, gboolean strings) {
    gint n = R(6);
    if (R(2)) {
        tag(b, ')');
        guint8 l = (guint8)n;
        g_byte_array_append(b, &l, 1);
    } else {
        tag(b, "([<>"[R(4)]);
        i32(b, R(40) ? (guint32)n : g_rand_int(rnd));
    }
    for (gint i = 0; i < n; i++) {
        if (strings && R(4)) str_obj(b);
        else object(b, depth + 1);
    }
}

static void code(GByteArray* b, gint depth) {
    tag(b, 'c');
    i32(b, R(5));
    if (magic >= 3410) { i32(b, 0); i32(b, 0); }
    else if (magic >= 3000) i32(b, 0);
    if (magic < 3495) i32(b, 3); /* nlocals */
    i32(b, 4);
    i32(b, R(3) ? 0x43 : g_rand_int(rnd));
    tag(b, 'y' - 6); /* 's' bytes code */
    i32(b, 2);
    g_byte_array_append(b, (const guint8*)"\x64\x00", 2);
    tuple_of(b, depth, FALSE); /* consts */
    tuple_of(b, depth, TRUE);  /* names */
    tuple_of(b, depth, TRUE);  /* varnames / localsplusnames */
    if (magic >= 3495) {
        str_obj(b); /* kinds */
    } else {
        tuple_of(b, depth, TRUE);
        tuple_of(b, depth, TRUE);
    }
    str_obj(b); /* filename */
    str_obj(b); /* name */
    if (magic >= 3495) str_obj(b); /* qualname */
    i32(b, R(10) ? (guint32)R(500) : g_rand_int(rnd));
    str_obj(b);
    if (magic >= 3495) str_obj(b);
}

static void object(GByteArray* b, gint depth) {
    if (depth > 6) {
        tag(b, 'N');
        return;
    }
    switch (R(16)) {
    case 0: case 1: case 2: code(b, depth); break;
    case 3: tuple_of(b, depth, FALSE); break;
    case 4: str_obj(b); break;
    case 5: tag(b, 'i'); i32(b, g_rand_int(rnd)); break;
    case 6: tag(b, 'r'); i32(b, (guint32)R(8)); break;
    case 7: tag(b, '{'); object(b, depth + 1); object(b, depth + 1); tag(b, '0'); break;
    case 8: tag(b, 'l'); i32(b, R(10) ? (guint32)R(4) : g_rand_int(rnd)); g_byte_array_append(b, (const guint8*)"\1\0\2\0\3\0", 6); break;
    case 9: tag(b, 'g'); g_byte_array_append(b, (const guint8*)"12345678", 8); break;
    case 10: tag(b, 'f'); g_byte_array_append(b, (const guint8*)"\0031.5", 4); break;
    case 11: tag(b, 'x'); g_byte_array_append(b, (const guint8*)"\0011\0012", 4); break;
    case 12: tag(b, 'y'); g_byte_array_append(b, (const guint8*)"0123456789abcdef", 16); break;
    case 13: tag(b, 'R'); i32(b, 1); break;
    case 14: tag(b, "NFTS.0I?"[R(8)]); break;
    default: tag(b, 'N'); break;
    }
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 20000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 42);
    static const guint16 MAGICS[] = { 62211, 3000, 3150, 3180, 3310, 3379, 3394, 3413, 3439, 3495, 3531, 3571, 3600, 3700, 3395, 3100, 100 };
    gint parsed = 0;
    for (gint it = 0; it < iters; it++) {
        magic = MAGICS[R(G_N_ELEMENTS(MAGICS))];
        GByteArray* b = g_byte_array_new();
        guint8 h[2] = { (guint8)magic, (guint8)(magic >> 8) };
        g_byte_array_append(b, h, 2);
        g_byte_array_append(b, (const guint8*)(R(20) ? "\r\n" : "\n\r"), 2);
        if (magic >= 3390) {
            i32(b, R(2) ? (guint32)R(4) : 0);
            i32(b, g_rand_int(rnd));
            i32(b, g_rand_int(rnd));
        } else if (magic >= 3180) {
            i32(b, g_rand_int(rnd));
            i32(b, g_rand_int(rnd));
        } else {
            i32(b, g_rand_int(rnd));
        }
        if (R(8)) code(b, 0);
        else object(b, 0);
        /* mutations and cuts */
        gint muts = R(3) == 0 ? R(5) : 0;
        for (gint m = 0; m < muts && b->len > 0; m++) b->data[R((gint)b->len)] = (guint8)R(256);
        if (R(6) == 0) g_byte_array_set_size(b, (guint)R((gint)b->len + 1));
        const guchar* data = R(100) ? b->data : NULL;

        GError *ec = NULL, *er = NULL;
        PycInfo* ic = c_pyc_info_parse(data, b->len, &ec);
        PycInfo* ir = pyc_info_parse(data, b->len, &er);
        parsed += ic != NULL;
        same("parse", dump(ic, ec), dump(ir, er));
        c_pyc_info_free(ic);
        pyc_info_free(ir);
        g_clear_error(&ec);
        g_clear_error(&er);

        PreviewDoc* dc = preview_doc_new();
        PreviewDoc* dr = preview_doc_new();
        gboolean bc = c_pyc_info_append(dc, data, b->len, &ec);
        gboolean br = pyc_info_append(dr, data, b->len, &er);
        same("append", dump_doc(bc, dc, ec), dump_doc(br, dr, er));
        g_clear_error(&ec);
        g_clear_error(&er);
        preview_doc_free(dc);
        preview_doc_free(dr);
        g_byte_array_unref(b);
    }
    printf("%d iterations, %d differences (%d parsed)\n", iters, failures, parsed);
    return failures != 0;
}
