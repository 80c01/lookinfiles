/* Differential test of xls_reader (tools/rust_difftest.sh src/office/xls_reader.c):
 * the old C (c_*) and the Rust read the same random Excel workbooks.
 *
 * Each round builds a compound file (tests/ole_builder.h) with a Workbook
 * (BIFF8) or Book (BIFF5) stream, sometimes the wrong one or none: a BOF
 * (right, short, missing), code pages (1252, 65001, 1251, 1200, 10000,
 * 32768, 932, 0, unknown), the 1904 date system, FILEPASS, FORMAT records
 * (decimals, dates in and out of quotes and brackets, colours, LibreOffice
 * booleans, sections of quoted text right and wrong), XF records, an SST
 * (8-bit and UTF-16 strings, rich runs, extended data, lone surrogates,
 * NULs, counts past the strings) split at random places over CONTINUE
 * records, BOUNDSHEET records (worksheets, charts, names in both formats,
 * positions right, wrong and past the stream); then the sheets: LABELSST
 * (indices in and past the table), LABEL and RSTRING (lengths past the
 * record), NUMBER (NaN, infinities, dates), RK (integers, hundredths,
 * floats), MULRK, BOOLERR, FORMULA (numbers, strings with their STRING
 * record, booleans, errors), short records, rows past max_rows, columns
 * past 100, an EOF or none. The fixture budget.xls too, whole and with
 * bytes changed. Compared: NULL and the error message, the encrypted flag,
 * or the format, every sheet (name, rows of cells, columns, truncated,
 * loaded).
 *
 * usage: run <rounds> <seed> [.xls files...] */
#include "office/xls_reader.h"

#include "../../tests/ole_builder.h"

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

Workbook* c_xls_reader_read(OleReader* ole, guint max_sheets, guint max_rows, gboolean* encrypted, GError** error);

static GRand* rnd;
static gint failures;
static glong checks;
static GPtrArray* fixtures;
static glong seen_books, seen_cells;

static gint pick(gint n) {
    return n <= 1 ? 0 : g_rand_int_range(rnd, 0, n);
}

#define ANY(v) (v)[pick(G_N_ELEMENTS(v))]

static void same(const gchar* what, gint round, gchar* c, gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0 && failures++ < 10) {
        fprintf(stderr, "DIFF %s (round %d)\n--- C:\n%.3000s\n--- Rust:\n%.3000s\n", what, round, c ? c : "(NULL)",
                r ? r : "(NULL)");
    }
    g_free(c);
    g_free(r);
}

static gchar* book_text(Workbook* book, gboolean encrypted, GError* error, gboolean count) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "encrypted %d\n", encrypted);
    if (book == NULL) {
        g_string_append_printf(s, "NULL %s\n", error != NULL ? error->message : "-");
        g_clear_error(&error);
        return g_string_free(s, FALSE);
    }
    seen_books += count;
    g_string_append_printf(s, "format [%s]\n", book->format);
    for (guint i = 0; i < book->sheets->len; i++) {
        Sheet* sh = book->sheets->pdata[i];
        g_string_append_printf(s, "sheet [%s] %u %d %d\n", sh->name, sh->n_cols, sh->truncated, sh->loaded);
        for (guint r = 0; sh->rows != NULL && r < sh->rows->len; r++) {
            gchar** cells = sh->rows->pdata[r];
            for (guint c = 0; c < sh->n_cols; c++) {
                g_string_append_printf(s, "[%s]", cells[c]);
                seen_cells += count && cells[c][0] != '\0';
            }
            g_string_append_c(s, '\n');
        }
    }
    workbook_free(book);
    return g_string_free(s, FALSE);
}

/* ---- random workbooks ---- */

static void put8(GByteArray* b, guint v) {
    guint8 x = (guint8)v;
    g_byte_array_append(b, &x, 1);
}

static void put16(GByteArray* b, guint v) {
    guint8 x[2] = { (guint8)v, (guint8)(v >> 8) };
    g_byte_array_append(b, x, 2);
}

static void put32(GByteArray* b, guint32 v) {
    guint8 x[4] = { (guint8)v, (guint8)(v >> 8), (guint8)(v >> 16), (guint8)(v >> 24) };
    g_byte_array_append(b, x, 4);
}

static void put_f64(GByteArray* b, gdouble v) {
    guint64 bits;
    memcpy(&bits, &v, sizeof bits);
    put32(b, (guint32)bits);
    put32(b, (guint32)(bits >> 32));
}

static void record(GByteArray* out, guint type, GByteArray* d) {
    put16(out, type);
    put16(out, pick(60) == 0 ? d->len + 50 : d->len);
    g_byte_array_append(out, d->data, d->len);
    g_byte_array_set_size(d, 0);
}

static const gchar* const TEXTS[] = { "Total", "  padded  ", "", "Caf\xc3\xa9", "\xe2\x82\xac 12", "a\nb",
                                      "Qu\xc3\xa9" "bec", "\xe6\x97\xa5\xe6\x9c\xac", "x" };

/* A string: BIFF8 XLUnicodeString (cch_bytes 2) or ShortXLUnicodeString
 * (1), BIFF5 counted 8-bit string */
static void put_string(GByteArray* d, gboolean biff8, gint cch_bytes, const gchar* text) {
    glong n = 0;
    gunichar2* w = g_utf8_to_utf16(text, -1, NULL, &n, NULL);
    gboolean high = FALSE;
    for (glong i = 0; i < n; i++) high |= w[i] > 0xFF;
    if (pick(6) == 0) high = TRUE;
    glong cch = n + (pick(12) == 0 ? 30 : 0);
    if (cch_bytes == 2) put16(d, (guint)cch);
    else put8(d, (guint)cch);
    if (!biff8) {
        static const gchar* const B5[] = { "Caf\xe9", "\x80uro", "Total", "\x93q\x94", "a\0b" };
        const gchar* t = ANY(B5);
        g_byte_array_append(d, (const guint8*)t, (guint)MIN((gsize)cch, strlen(t) + (t[0] == 'a' ? 3 : 0)));
        g_free(w);
        return;
    }
    guint8 flags = (guint8)((high ? 1 : 0) | (pick(8) == 0 ? 0x08 : 0) | (pick(10) == 0 ? 0x04 : 0));
    put8(d, flags);
    if (flags & 0x08) put16(d, 1);
    if (flags & 0x04) put32(d, 4);
    for (glong i = 0; i < n; i++) {
        if (high) put16(d, pick(30) == 0 ? (pick(2) ? 0xDC00 : 0xD83D) : pick(40) == 0 ? 0 : w[i]);
        else put8(d, w[i]);
    }
    g_free(w);
}

static const gchar* const FORMATS[] = { "0.00", "yyyy-mm-dd", "\"TRUE\";\"TRUE\";\"FALSE\"", "[Red]0.0", "\"d\"0",
                                        "[h]:mm", "\"yes\";\"no\"", "\"a\"b\"", "#,##0", "\"only\"", "[$-409]d/m",
                                        "\"x\";\"y\";\"z\";\"w\";\"v\"", "\"\"", "General", "0%", "[ss]" };

/* The SST payload: unique count then strings, split over CONTINUE records */
static void sst(GByteArray* out, gint n) {
    GByteArray* all = g_byte_array_new();
    put32(all, (guint32)n);
    put32(all, (guint32)(n + (pick(5) == 0 ? 7 : 0)));
    for (gint i = 0; i < n; i++) {
        const gchar* t = ANY(TEXTS);
        glong len = 0;
        gunichar2* w = g_utf8_to_utf16(t, -1, NULL, &len, NULL);
        gboolean high = pick(3) == 0;
        for (glong k = 0; k < len; k++) high |= w[k] > 0xFF;
        guint8 flags = (guint8)((high ? 1 : 0) | (pick(6) == 0 ? 0x08 : 0) | (pick(8) == 0 ? 0x04 : 0));
        put16(all, (guint)len);
        put8(all, flags);
        guint runs = (guint)pick(3), ext = (guint)pick(6);
        if (flags & 0x08) put16(all, runs);
        if (flags & 0x04) put32(all, ext);
        for (glong k = 0; k < len; k++) {
            if (high) put16(all, pick(25) == 0 ? (pick(2) ? 0xD800 : 0xDFFF) : w[k]);
            else put8(all, w[k]);
        }
        if (flags & 0x08) for (guint k = 0; k < runs * 4; k++) put8(all, 0);
        if (flags & 0x04) for (guint k = 0; k < ext; k++) put8(all, 0xEE);
        g_free(w);
    }
    if (pick(8) == 0 && all->len > 8) g_byte_array_set_size(all, (guint)(8 + pick((gint)all->len - 8)));
    /* Segments: the SST, then CONTINUE records, some starting with a flags byte */
    guint p = 0;
    gboolean firstseg = TRUE;
    GByteArray* d = g_byte_array_new();
    while (p < all->len || firstseg) {
        guint k = MIN(all->len - p, (guint)(pick(3) == 0 ? 4 + pick(20) : 8224));
        if (firstseg && k < 8) k = MIN(all->len - p, 8);
        if (!firstseg && pick(3) == 0) put8(d, (guint)pick(2));
        g_byte_array_append(d, all->data + p, k);
        record(out, firstseg ? 0x00FC : 0x003C, d);
        p += k;
        firstseg = FALSE;
        if (k == 0) break;
    }
    g_byte_array_free(d, TRUE);
    g_byte_array_free(all, TRUE);
}

static void sheet(GByteArray* out, gboolean biff8, gint n_strings) {
    GByteArray* d = g_byte_array_new();
    if (pick(20) != 0) {
        put16(d, biff8 ? 0x0600 : 0x0500);
        put16(d, 0x0010);
        record(out, 0x0809, d);
    }
    gint n = pick(25);
    for (gint i = 0; i < n; i++) {
        guint row = pick(10) == 0 ? (guint)pick(70000) : (guint)pick(12);
        guint col = pick(15) == 0 ? (guint)(95 + pick(10)) : (guint)pick(6);
        guint ixfe = (guint)pick(12);
        put16(d, row);
        put16(d, col);
        put16(d, ixfe);
        guint type;
        switch (pick(12)) {
        case 0:
            type = 0x00FD;
            put32(d, (guint32)(pick(8) == 0 ? n_strings + 3 : pick(MAX(n_strings, 1))));
            break;
        case 1:
            type = pick(3) == 0 ? 0x00D6 : 0x0204;
            put_string(d, biff8, 2, ANY(TEXTS));
            break;
        case 2: {
            type = 0x0203;
            static const gdouble V[] = { 0, 1.5, -2, 45000, 45000.75, 1e300, 0.1, 123456789.125, 44927, -0.5, -7 };
            gdouble v = ANY(V);
            if (pick(15) == 0) v = pick(2) ? NAN : INFINITY;
            put_f64(d, v);
            break;
        }
        case 3: {
            type = 0x027E;
            static const guint32 RK[] = { 0x00000002u | (5u << 2), 0x00000003u | (1234u << 2), 0x3FF00000u, 0x40F00001u,
                                          0xFFFFFFFEu, 0x7FF00000u };
            put32(d, ANY(RK));
            break;
        }
        case 4: {
            type = 0x00BD;
            gint k = pick(5);
            g_byte_array_set_size(d, 4);
            for (gint j = 0; j < k; j++) {
                put16(d, (guint)pick(12));
                put32(d, (guint32)(pick(2) ? (guint32)pick(1000) << 2 | 2 : 0x40590000u));
            }
            put16(d, col + (guint)k);
            break;
        }
        case 5:
            type = 0x0205;
            put8(d, (guint)ANY(((guint[]){ 0, 1, 7, 0x0F, 0x17, 0x1D, 0x24, 0x2A, 0x33 })));
            put8(d, (guint)pick(2));
            break;
        case 6: case 7: {
            type = 0x0006;
            gint kind = pick(5);
            if (kind == 4) {
                put_f64(d, 3.25 * pick(100));
            } else {
                put8(d, (guint)kind);
                put8(d, 0);
                put8(d, (guint)(kind == 2 ? 0x07 : pick(2)));
                put8(d, 0);
                put16(d, 0);
                put16(d, 0xFFFF);
            }
            put16(d, 0);
            put32(d, 0);
            record(out, type, d);
            if (kind == 0 && pick(4) != 0) {
                put_string(d, biff8, 2, ANY(TEXTS));
                record(out, 0x0207, d);
            }
            continue;
        }
        case 8:
            type = 0x0207; /* a STRING with no FORMULA before */
            g_byte_array_set_size(d, 0);
            put_string(d, biff8, 2, "orphan");
            break;
        case 9:
            type = (guint)ANY(((guint[]){ 0x0203, 0x027E, 0x00FD, 0x0205 }));
            g_byte_array_set_size(d, (guint)pick(8)); /* short */
            break;
        default:
            type = (guint)pick(0x300);
            break;
        }
        record(out, type, d);
    }
    if (pick(10) != 0) record(out, 0x000A, d);
    g_byte_array_free(d, TRUE);
}

static GBytes* random_book(void) {
    gboolean biff8 = pick(4) != 0;
    GByteArray* g = g_byte_array_new();
    GByteArray* d = g_byte_array_new();
    if (pick(25) != 0) {
        put16(d, biff8 ? 0x0600 : 0x0500);
        put16(d, 0x0005);
        if (pick(20) == 0) g_byte_array_set_size(d, 2);
        record(g, 0x0809, d);
    }
    if (pick(2)) {
        static const guint CP[] = { 1252, 65001, 1251, 1200, 10000, 32768, 932, 0, 12345 };
        put16(d, ANY(CP));
        record(g, 0x0042, d);
    }
    if (pick(4) == 0) {
        put16(d, 1);
        record(g, 0x0022, d);
    }
    if (pick(40) == 0) {
        put16(d, 1);
        record(g, 0x002F, d);
    }
    gint nf = 1 + pick(6);
    for (gint i = 0; i < nf; i++) {
        put16(d, 164 + (guint)pick(4));
        put_string(d, biff8, biff8 ? 2 : 1, ANY(FORMATS));
        record(g, pick(5) == 0 ? 0x001E : 0x041E, d);
    }
    gint nx = 4 + pick(10);
    for (gint i = 0; i < nx; i++) {
        put16(d, 0);
        static const guint IF[] = { 0, 2, 14, 22, 45, 47, 164, 165, 166, 167, 10, 49, 164, 165, 166, 167 };
        put16(d, ANY(IF));
        record(g, 0x00E0, d);
    }
    gint n_strings = pick(10);
    if (pick(3) != 0) sst(g, n_strings);
    gint ns = pick(4);
    guint pos_at[4];
    for (gint i = 0; i < ns; i++) {
        pos_at[i] = g->len + 4;
        put32(d, 0);
        put8(d, 0);
        put8(d, (guint)(pick(5) == 0 ? 2 : 0));
        put_string(d, biff8, 1, i == 0 ? "Sheet1" : ANY(TEXTS));
        record(g, 0x0085, d);
    }
    record(g, 0x000A, d);
    for (gint i = 0; i < ns; i++) {
        guint32 at = g->len;
        if (pick(15) == 0) at = (guint32)pick(100000);
        g->data[pos_at[i]] = (guint8)at;
        g->data[pos_at[i] + 1] = (guint8)(at >> 8);
        g->data[pos_at[i] + 2] = (guint8)(at >> 16);
        g->data[pos_at[i] + 3] = (guint8)(at >> 24);
        sheet(g, biff8, n_strings);
    }
    g_byte_array_free(d, TRUE);
    if (pick(15) == 0) g_byte_array_set_size(g, (guint)pick((gint)g->len + 1));
    OleBuilder* ob = ole_builder_new();
    gint name = pick(12);
    if (name != 0) ole_builder_add(ob, (name == 1) == biff8 ? "Book" : "Workbook", g->data, g->len);
    else ole_builder_add(ob, "Other", "x", 1);
    g_byte_array_free(g, TRUE);
    return ole_builder_finish(ob);
}

static void compare(gint round, GBytes* file) {
    OleReader* ole = ole_reader_new_from_bytes(file, NULL);
    if (ole == NULL) return;
    guint max_sheets = pick(4) == 0 ? (guint)pick(2) : 10;
    guint max_rows = pick(3) == 0 ? (guint)pick(10) : 1000;
    gboolean ec = 7, er = 7;
    GError* errc = NULL;
    GError* errr = NULL;
    gboolean* pec = pick(6) == 0 ? NULL : &ec;
    gboolean* per = pec != NULL ? &er : NULL;
    gboolean with_error = pick(6) != 0;
    Workbook* bc = c_xls_reader_read(ole, max_sheets, max_rows, pec, with_error ? &errc : NULL);
    Workbook* br = xls_reader_read(ole, max_sheets, max_rows, per, with_error ? &errr : NULL);
    same("read", round, book_text(bc, ec, errc, TRUE), book_text(br, er, errr, FALSE));
    ole_reader_free(ole);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <rounds> <seed> [.xls files...]\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)strtoul(argv[2], NULL, 10));
    fixtures = g_ptr_array_new_with_free_func((GDestroyNotify)g_bytes_unref);
    for (gint i = 3; i < argc; i++) {
        gchar* data = NULL;
        gsize len = 0;
        if (g_file_get_contents(argv[i], &data, &len, NULL)) {
            GBytes* f = g_bytes_new_take(data, len);
            compare(-1, f);
            OleReader* ole = ole_reader_new_from_bytes(f, NULL);
            GBytes* stream = ole != NULL ? ole_reader_read(ole, "Workbook", 64 << 20, NULL) : NULL;
            if (stream != NULL) g_ptr_array_add(fixtures, stream);
            if (ole != NULL) ole_reader_free(ole);
            g_bytes_unref(f);
        }
    }
    for (gint round = 0; round < rounds; round++) {
        GBytes* file;
        if (fixtures->len > 0 && pick(6) == 0) {
            GBytes* f = fixtures->pdata[pick((gint)fixtures->len)];
            gsize n = 0;
            const guint8* d = g_bytes_get_data(f, &n);
            guint8* copy = g_memdup2(d, n);
            for (gint k = pick(3) == 0 ? 0 : pick(8); k > 0 && n > 0; k--) copy[pick((gint)n)] = (guint8)pick(256);
            OleBuilder* ob = ole_builder_new();
            ole_builder_add(ob, "Workbook", copy, pick(5) == 0 ? (gsize)pick((gint)n + 1) : n);
            file = ole_builder_finish(ob);
            g_free(copy);
        } else {
            file = random_book();
        }
        compare(round, file);
        g_bytes_unref(file);
    }
    printf("%d rounds, %ld checks, %d differences\n", rounds, checks, failures);
    if (g_getenv("DIFF_VERBOSE") != NULL) printf("workbooks read %ld, cells %ld\n", seen_books, seen_cells);
    g_ptr_array_unref(fixtures);
    return failures == 0 ? 0 : 1;
}
