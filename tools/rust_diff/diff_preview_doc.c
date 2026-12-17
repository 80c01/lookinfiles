/* Differential test of preview_doc (tools/rust_difftest.sh
 * src/preview/preview_doc.c): the old C (c_*, built with its own header,
 * where preview_doc_appendf() was a variadic function) and the Rust (its
 * appendf now static inline in the header) build documents with the same
 * random calls; the whole documents are compared after each call.
 *
 * Calls: new, new_source (every format, invalid UTF-8), append_len (invalid
 * UTF-8, a NUL inside with a length, -1, 0, NULL), append and appendf (every
 * style, out of range ones), spans with and without an argument (empty and
 * reversed ranges), paragraph spans, append_doc, font files, images and
 * pixels (sizes that do not fit), title, section, field and field_styled
 * (label widths 0 to 22, NULL labels, wide characters,
 * multi-line values), item, note, folds (add, fold_at, fold_find), value
 * paths (path_at), size, and tables (header or not, cells with numbers,
 * currencies, exponents, percents, wide and combining characters, invalid
 * UTF-8, tabs and newlines, NULL cells, short rows, row numbers, right
 * alignment, cell widths 0 to 50). Compared: text, n_chars, every span,
 * image, fold, path and font file, the other fields, and every result.
 * Also, on their own: paragraph_parse (malformed, overflowing, out of range
 * alignment), symbol_text (symbol fonts, private-use characters, invalid
 * text), the colour functions (contrast compared bit for bit), count,
 * text_width, cell_is_number, the fold states (toggle, copy, is_folded,
 * signature).
 *
 * usage (O: a folder holding preview/preview_doc.h of <old>):
 *   EXTRA_CFLAGS="-iquote O" tools/rust_difftest.sh src/preview/preview_doc.c <old>
 *   tools/rust_diff/diff_preview_doc.c <rounds> <seed> */
#include "preview/preview_doc.h"

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

PreviewDoc* c_preview_doc_new(void);
PreviewDoc* c_preview_doc_new_source(PreviewDocFormat format, gchar* source);
void c_preview_doc_free(PreviewDoc* doc);
gint c_preview_doc_offset(const PreviewDoc* doc);
void c_preview_doc_append_len(PreviewDoc* doc, const gchar* text, gssize len);
void c_preview_doc_append(PreviewDoc* doc, PreviewStyle style, const gchar* text);
void c_preview_doc_appendf(PreviewDoc* doc, PreviewStyle style, const gchar* format, ...) G_GNUC_PRINTF(3, 4);
void c_preview_doc_add_span(PreviewDoc* doc, gint start, gint end, PreviewStyle style);
void c_preview_doc_add_font_span(PreviewDoc* doc, gint start, gint end, const gchar* description);
void c_preview_doc_add_arg_span(PreviewDoc* doc, gint start, gint end, PreviewStyle style, const gchar* arg);
void c_preview_doc_add_paragraph_span(PreviewDoc* doc, gint start, gint end, const PreviewParagraph* para);
gboolean c_preview_paragraph_parse(const gchar* arg, PreviewParagraph* para);
void c_preview_doc_append_doc(PreviewDoc* doc, const PreviewDoc* other);
gchar* c_preview_symbol_text(const gchar* text, const gchar* font);
gchar* c_preview_color_format(guint32 rgb);
gboolean c_preview_color_parse(const gchar* text, guint32* rgb);
gdouble c_preview_color_contrast(guint32 a, guint32 b);
guint32 c_preview_color_readable(guint32 color, guint32 background, guint32 text);
void c_preview_doc_add_font_file(PreviewDoc* doc, const gchar* path);
void c_preview_doc_add_image(PreviewDoc* doc, GBytes* data, gint max_width);
void c_preview_doc_add_pixels(PreviewDoc* doc, GBytes* pixels, gint width, gint height, gint stride, gint max_width);
void c_preview_doc_title(PreviewDoc* doc, const gchar* title, const gchar* subtitle);
void c_preview_doc_section(PreviewDoc* doc, const gchar* title);
void c_preview_doc_field(PreviewDoc* doc, const gchar* label, const gchar* value);
void c_preview_doc_field_styled(PreviewDoc* doc, const gchar* label, const gchar* value, PreviewStyle value_style);
void c_preview_doc_item(PreviewDoc* doc, const gchar* text);
void c_preview_doc_note(PreviewDoc* doc, const gchar* text);
PreviewFold* c_preview_fold_new(gint level);
PreviewFold* c_preview_fold_copy(const PreviewFold* fold);
void c_preview_fold_free(PreviewFold* fold);
void c_preview_fold_toggle(PreviewFold* fold, const gchar* id);
gboolean c_preview_fold_is_folded(const PreviewFold* fold, const gchar* id, gint depth, gint level);
gchar* c_preview_fold_signature(const PreviewFold* fold);
void c_preview_doc_add_fold(PreviewDoc* doc, gint start, gint end, const gchar* id, gboolean folded);
const PreviewFoldPoint* c_preview_doc_fold_at(const PreviewDoc* doc, gint offset);
const PreviewFoldPoint* c_preview_doc_fold_find(const PreviewDoc* doc, const gchar* id);
void c_preview_doc_add_path(PreviewDoc* doc, gint start, const gchar* path);
const gchar* c_preview_doc_path_at(const PreviewDoc* doc, gint offset);
gchar* c_preview_doc_count(guint64 n);
gsize c_preview_doc_size(const PreviewDoc* doc);
PreviewTable* c_preview_table_new(guint n_cols);
void c_preview_table_free(PreviewTable* table);
guint c_preview_table_get_n_cols(const PreviewTable* table);
guint c_preview_table_get_n_rows(const PreviewTable* table);
void c_preview_table_set_header(PreviewTable* table, const gchar* const* cells);
void c_preview_table_add_row(PreviewTable* table, const gchar* const* cells, guint n_cells);
void c_preview_table_set_row_numbers(PreviewTable* table, gboolean row_numbers);
void c_preview_table_set_right_aligned(PreviewTable* table, guint col);
void c_preview_table_set_max_cell_width(PreviewTable* table, guint width);
guint c_preview_text_width(const gchar* text);
gboolean c_preview_cell_is_number(const gchar* cell);
void c_preview_doc_add_table(PreviewDoc* doc, const PreviewTable* table);

static GRand* rnd;
static guint64 comparisons, differences;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static const gchar* const TEXTS[] = { "", "plain", "été ☃", "a\nb\n", "\n", "wide 漢字 ok", "e\xcc\x81", "tab\there",
                                      "bad \xff\xfe bytes", "\xc3", "12", "-3.5", "1,234", "45%", "1e9", "1e", "$12",
                                      "€ 3", "£4", "+.5", "  7  ", "1_000", ".", "x\ny\nz", "\xf0\x9f\x98\x80 emoji",
                                      "%s %d %%", NULL };

static const gchar* text_pick(void) {
    return TEXTS[pick(G_N_ELEMENTS(TEXTS))];
}

static void dump_str(GString* out, const gchar* s) {
    if (s == NULL) {
        g_string_append(out, "(null)");
        return;
    }
    gchar* e = g_strescape(s, NULL);
    g_string_append_printf(out, "\"%s\"", e);
    g_free(e);
}

static void dump_doc(GString* out, const PreviewDoc* d) {
    g_string_append_printf(out, "\nfmt=%d n=%d mono=%d wrap=%d lw=%d end=%d pages=%u paged=%d drawn=%u parts=%u zoom=%a ",
                           d->format, d->n_chars, d->monospace, d->wrap, d->label_width, d->scroll_to_end, d->pages,
                           d->paged, d->parts_drawn, d->parts, d->image_zoom);
    g_string_append_printf(out, "len=%zu ", d->text->len);
    gchar* e = g_strescape(d->text->str, NULL);
    g_string_append(out, e);
    g_free(e);
    for (guint i = 0; i < d->spans->len; i++) {
        const PreviewSpan* s = &g_array_index(d->spans, PreviewSpan, i);
        g_string_append_printf(out, "\n span %d-%d %d ", s->start, s->end, s->style);
        dump_str(out, s->arg);
    }
    for (guint i = 0; i < d->images->len; i++) {
        const PreviewImage* im = &g_array_index(d->images, PreviewImage, i);
        gsize n = 0;
        const guint8* p = g_bytes_get_data(im->data, &n);
        g_string_append_printf(out, "\n image @%d max=%d %dx%d/%d bytes=%zu first=%d", im->offset, im->max_width,
                               im->width, im->height, im->stride, n, n > 0 ? p[0] : -1);
    }
    for (guint i = 0; i < d->folds->len; i++) {
        const PreviewFoldPoint* f = &g_array_index(d->folds, PreviewFoldPoint, i);
        g_string_append_printf(out, "\n fold %d-%d %d ", f->start, f->end, f->folded);
        dump_str(out, f->id);
    }
    for (guint i = 0; i < d->paths->len; i++) {
        const PreviewPathPoint* p = &g_array_index(d->paths, PreviewPathPoint, i);
        g_string_append_printf(out, "\n path %d ", p->start);
        dump_str(out, p->path);
    }
    if (d->font_files != NULL) {
        g_string_append_printf(out, "\n fonts %u:", d->font_files->len);
        for (guint i = 0; i < d->font_files->len; i++) g_string_append_printf(out, " %s", (gchar*)d->font_files->pdata[i]);
    }
}

static void compare(const gchar* what, guint round, GString* a, GString* b) {
    comparisons++;
    if (strcmp(a->str, b->str) != 0) {
        differences++;
        if (differences <= 10) printf("DIFF round %u %s\n  C:    %s\n  Rust: %s\n", round, what, a->str, b->str);
    }
}

static void compare_str(const gchar* what, guint round, const gchar* a, const gchar* b) {
    comparisons++;
    if (g_strcmp0(a, b) != 0) {
        differences++;
        if (differences <= 10) printf("DIFF round %u %s: [%s] [%s]\n", round, what, a ? a : "NULL", b ? b : "NULL");
    }
}

/* ------------------------------------------------------------------------- */

static gchar** random_cells(guint n) {
    gchar** cells = g_new0(gchar*, n + 1);
    for (guint i = 0; i < n; i++) {
        if (pick(8) == 0) {
            cells[i] = NULL;
            continue;
        }
        if (pick(3) == 0) {
            cells[i] = g_strdup_printf("%d%s", pick(100000) - 500, pick(4) == 0 ? ".25" : "");
        } else if (pick(10) == 0) {
            GString* s = g_string_new(NULL);
            for (gint k = pick(60); k > 0; k--) g_string_append(s, pick(4) ? "x" : "漢");
            cells[i] = g_string_free(s, FALSE);
        } else {
            const gchar* t = text_pick();
            cells[i] = g_strdup(t != NULL ? t : "");
        }
    }
    return cells;
}

typedef struct {
    gint op;
    gint a, b, c, d, e;
    const gchar* t1;
    const gchar* t2;
    guint n_cols;
    gint n_rows;
    gchar*** rows;
    guint* n_cells;
    gchar** header;
    gboolean row_numbers;
    gint right_col;
    gint max_width;
    guint8 bytes[64];
    gsize n_bytes;
} Op;

enum { OP_APPEND_LEN, OP_APPEND, OP_APPENDF, OP_SPAN, OP_ARG_SPAN, OP_FONT_SPAN, OP_PARA_SPAN, OP_APPEND_DOC,
       OP_FONT_FILE, OP_IMAGE, OP_PIXELS, OP_TITLE, OP_SECTION, OP_FIELD, OP_FIELD_STYLED, OP_ITEM, OP_NOTE,
       OP_FOLD, OP_PATH, OP_TABLE, OP_LABEL_WIDTH, N_OPS };

static void make_op(Op* o) {
    memset(o, 0, sizeof *o);
    o->op = pick(N_OPS);
    o->a = pick(60) - 5;
    o->b = pick(60) - 5;
    o->c = pick(52) - 2; /* styles: some out of range */
    o->d = pick(30) - 10;
    o->e = pick(5);
    o->t1 = text_pick();
    o->t2 = text_pick();
    o->n_bytes = (gsize)pick(20);
    for (gsize i = 0; i < o->n_bytes; i++) o->bytes[i] = (guint8)(pick(3) == 0 ? pick(256) : 'a' + pick(26));
    if (o->op == OP_TABLE) {
        o->n_cols = (guint)pick(5);
        o->n_rows = pick(7);
        o->rows = g_new0(gchar**, o->n_rows);
        o->n_cells = g_new0(guint, o->n_rows);
        guint cols = MAX(o->n_cols, 1);
        for (gint r = 0; r < o->n_rows; r++) {
            o->n_cells[r] = (guint)pick((gint)cols + 2);
            o->rows[r] = random_cells(o->n_cells[r]);
        }
        o->header = pick(2) ? random_cells(cols) : NULL;
        o->row_numbers = pick(2);
        o->right_col = pick(6) - 1;
        o->max_width = pick(4) == 0 ? pick(51) : -1;
    }
}

static void free_op(Op* o) {
    for (gint r = 0; r < o->n_rows; r++) g_strfreev(o->rows[r]);
    g_free(o->rows);
    g_free(o->n_cells);
    g_strfreev(o->header);
}

/* Run o on doc (side 0: C, 1: Rust); other: a second document of the side */
static void run_op(int side, PreviewDoc* doc, PreviewDoc* other, const Op* o, GString* res) {
    switch (o->op) {
    case OP_APPEND_LEN:
        if (o->e == 0) {
            (side ? preview_doc_append_len : c_preview_doc_append_len)(doc, NULL, 3);
        } else if (o->e == 1) {
            (side ? preview_doc_append_len : c_preview_doc_append_len)(doc, o->t1 ? o->t1 : "", -1);
        } else {
            (side ? preview_doc_append_len : c_preview_doc_append_len)(doc, (const gchar*)o->bytes, (gssize)o->n_bytes);
        }
        break;
    case OP_APPEND: (side ? preview_doc_append : c_preview_doc_append)(doc, (PreviewStyle)o->c, o->t1); break;
    case OP_APPENDF:
        if (side) {
            preview_doc_appendf(doc, (PreviewStyle)o->c, "[%s|%d|%5.2f]", o->t1 ? o->t1 : "-", o->a, o->d / 3.0);
        } else {
            c_preview_doc_appendf(doc, (PreviewStyle)o->c, "[%s|%d|%5.2f]", o->t1 ? o->t1 : "-", o->a, o->d / 3.0);
        }
        break;
    case OP_SPAN: (side ? preview_doc_add_span : c_preview_doc_add_span)(doc, o->a, o->b, (PreviewStyle)o->c); break;
    case OP_ARG_SPAN:
        (side ? preview_doc_add_arg_span : c_preview_doc_add_arg_span)(doc, o->a, o->b, (PreviewStyle)o->c, o->t1);
        break;
    case OP_FONT_SPAN: (side ? preview_doc_add_font_span : c_preview_doc_add_font_span)(doc, o->a, o->b, o->t1); break;
    case OP_PARA_SPAN: {
        PreviewParagraph p = { (PreviewAlign)o->e, o->a, o->b, o->d, -o->a, o->c };
        (side ? preview_doc_add_paragraph_span : c_preview_doc_add_paragraph_span)(doc, o->a, o->b, &p);
        break;
    }
    case OP_APPEND_DOC: (side ? preview_doc_append_doc : c_preview_doc_append_doc)(doc, other); break;
    case OP_FONT_FILE: (side ? preview_doc_add_font_file : c_preview_doc_add_font_file)(doc, o->t1 ? o->t1 : "f.ttf"); break;
    case OP_IMAGE: {
        GBytes* b = o->e == 0 ? NULL : g_bytes_new(o->bytes, o->n_bytes);
        (side ? preview_doc_add_image : c_preview_doc_add_image)(doc, b, o->a);
        if (b != NULL) g_bytes_unref(b);
        break;
    }
    case OP_PIXELS: {
        GBytes* b = o->e == 0 ? NULL : g_bytes_new(o->bytes, o->n_bytes);
        gint w = o->e, h = pick(1) + (o->a & 3), stride = o->d + 8;
        (side ? preview_doc_add_pixels : c_preview_doc_add_pixels)(doc, b, w - 1, h, stride, o->b);
        if (b != NULL) g_bytes_unref(b);
        break;
    }
    case OP_TITLE: (side ? preview_doc_title : c_preview_doc_title)(doc, o->t1, o->t2); break;
    case OP_SECTION: (side ? preview_doc_section : c_preview_doc_section)(doc, o->t1); break;
    case OP_FIELD: (side ? preview_doc_field : c_preview_doc_field)(doc, o->t1, o->t2); break;
    case OP_FIELD_STYLED:
        (side ? preview_doc_field_styled : c_preview_doc_field_styled)(doc, o->t1, o->t2, (PreviewStyle)o->c);
        break;
    case OP_ITEM: (side ? preview_doc_item : c_preview_doc_item)(doc, o->t1); break;
    case OP_NOTE: (side ? preview_doc_note : c_preview_doc_note)(doc, o->t1); break;
    case OP_FOLD: {
        (side ? preview_doc_add_fold : c_preview_doc_add_fold)(doc, o->a, o->a + o->e * 7, o->t1, o->c & 1);
        const PreviewFoldPoint* at = (side ? preview_doc_fold_at : c_preview_doc_fold_at)(doc, o->b);
        const PreviewFoldPoint* found = (side ? preview_doc_fold_find : c_preview_doc_fold_find)(doc, o->t2);
        g_string_append_printf(res, " at=%d find=%d",
                               at ? (gint)(at - &g_array_index(doc->folds, PreviewFoldPoint, 0)) : -1,
                               found ? (gint)(found - &g_array_index(doc->folds, PreviewFoldPoint, 0)) : -1);
        break;
    }
    case OP_PATH: {
        gint start = doc->paths->len > 0 ? g_array_index(doc->paths, PreviewPathPoint, doc->paths->len - 1).start : 0;
        (side ? preview_doc_add_path : c_preview_doc_add_path)(doc, start + o->e, o->t1);
        for (gint off = -2; off < start + 8; off += 3) {
            const gchar* p = (side ? preview_doc_path_at : c_preview_doc_path_at)(doc, off);
            g_string_append(res, " ");
            dump_str(res, p);
        }
        break;
    }
    case OP_TABLE: {
        PreviewTable* t = (side ? preview_table_new : c_preview_table_new)(o->n_cols);
        guint cols = (side ? preview_table_get_n_cols : c_preview_table_get_n_cols)(t);
        if (o->header != NULL) (side ? preview_table_set_header : c_preview_table_set_header)(t, (const gchar* const*)o->header);
        for (gint r = 0; r < o->n_rows; r++) {
            (side ? preview_table_add_row : c_preview_table_add_row)(t, (const gchar* const*)o->rows[r], o->n_cells[r]);
        }
        (side ? preview_table_set_row_numbers : c_preview_table_set_row_numbers)(t, o->row_numbers);
        if (o->right_col >= 0) (side ? preview_table_set_right_aligned : c_preview_table_set_right_aligned)(t, (guint)o->right_col);
        if (o->max_width >= 0) {
            (side ? preview_table_set_max_cell_width : c_preview_table_set_max_cell_width)(t, (guint)o->max_width);
        }
        g_string_append_printf(res, " cols=%u rows=%u", cols, (side ? preview_table_get_n_rows : c_preview_table_get_n_rows)(t));
        (side ? preview_doc_add_table : c_preview_doc_add_table)(doc, t);
        (side ? preview_table_free : c_preview_table_free)(t);
        break;
    }
    case OP_LABEL_WIDTH: doc->label_width = pick(23); break;
    }
    g_string_append_printf(res, " offset=%d size=%zu", (side ? preview_doc_offset : c_preview_doc_offset)(doc),
                           (side ? preview_doc_size : c_preview_doc_size)(doc));
}

static void doc_round(guint round) {
    PreviewDoc* docs[2];
    PreviewDoc* others[2];
    gint start = pick(5);
    gchar* source = start == 4 ? NULL : g_strdup(text_pick());
    for (int side = 0; side < 2; side++) {
        if (start < 3) {
            docs[side] = (side ? preview_doc_new_source : c_preview_doc_new_source)((PreviewDocFormat)start,
                                                                                    g_strdup(source));
        } else {
            docs[side] = (side ? preview_doc_new : c_preview_doc_new)();
        }
        others[side] = (side ? preview_doc_new : c_preview_doc_new)();
    }
    g_free(source);
    gint n = pick(30);
    for (gint i = 0; i < n; i++) {
        Op o;
        make_op(&o);
        gint label_width = pick(23); /* negative ones make both loop for ever */
        GString* res[2];
        for (int side = 0; side < 2; side++) {
            res[side] = g_string_new(NULL);
            /* the same random draws for both sides */
            GRand* saved = g_rand_copy(rnd);
            if (o.op == OP_LABEL_WIDTH) docs[side]->label_width = label_width;
            else run_op(side, docs[side], others[side], &o, res[side]);
            if (side == 0) {
                g_rand_free(rnd);
                rnd = saved;
            } else {
                g_rand_free(saved);
            }
            dump_doc(res[side], docs[side]);
        }
        gchar* what = g_strdup_printf("op %d", o.op);
        compare(what, round, res[0], res[1]);
        g_free(what);
        g_string_free(res[0], TRUE);
        g_string_free(res[1], TRUE);
        if (pick(4) == 0) { /* grow the other document too */
            for (int side = 0; side < 2; side++) {
                (side ? preview_doc_append : c_preview_doc_append)(others[side], PREVIEW_STYLE_BOLD, "other\n");
                (side ? preview_doc_add_fold : c_preview_doc_add_fold)(others[side], 0, 3, "$.o", TRUE);
                (side ? preview_doc_add_path : c_preview_doc_add_path)(others[side], 1, "$.p");
                (side ? preview_doc_add_font_file : c_preview_doc_add_font_file)(others[side], "o.ttf");
                GBytes* b = g_bytes_new("img", 3);
                (side ? preview_doc_add_image : c_preview_doc_add_image)(others[side], b, 9);
                g_bytes_unref(b);
            }
        }
        free_op(&o);
    }
    for (int side = 0; side < 2; side++) {
        (side ? preview_doc_free : c_preview_doc_free)(docs[side]);
        (side ? preview_doc_free : c_preview_doc_free)(others[side]);
    }
}

/* ------------------------------------------------------------------------- */

static void pure_round(guint round) {
    static const gchar* const PARAS[] = { NULL, "", "0 1 2 3 4 5", "3 -1 -2 -3 -4 -5", "4 0 0 0 0 0", "-1 0 0 0 0 0",
                                          "1 2 3", "  2   10 20 30 40 50 junk", "1 99999999999 0 0 0 0", "x 1 2 3 4 5",
                                          "2 1 2 3 4 5 6", "1\t2\n3 4 5 6", "+1 +2 -0 3 4 5" };
    for (guint i = 0; i < G_N_ELEMENTS(PARAS); i++) {
        PreviewParagraph a, b;
        memset(&a, 0x55, sizeof a);
        memset(&b, 0x55, sizeof b);
        gboolean ra = c_preview_paragraph_parse(PARAS[i], &a), rb = preview_paragraph_parse(PARAS[i], &b);
        comparisons++;
        if (ra != rb || memcmp(&a, &b, sizeof a) != 0) {
            differences++;
            printf("DIFF paragraph [%s]\n", PARAS[i] ? PARAS[i] : "NULL");
        }
    }
    static const gchar* const FONTS[] = { NULL, "Symbol", "symbol MT", "Wingdings 2", "Courier New", "courier", "Arial", "" };
    static const gchar* const SYMS[] = { NULL, "", "\xef\x82\xb7", "\xc2\xb7", "\xc2\xa7", "n", "q", "v", "\xc3\x98", "\xc3\xbc",
                                         "\xc2\xa8", "l", "w", "o", "x", "\xef\x83\xbf", "\xef\x80\x80", "\xff", "\xc3", "ok" };
    for (gint i = 0; i < 6; i++) {
        const gchar* t = SYMS[pick(G_N_ELEMENTS(SYMS))];
        const gchar* f = FONTS[pick(G_N_ELEMENTS(FONTS))];
        gchar* a = c_preview_symbol_text(t, f);
        gchar* b = preview_symbol_text(t, f);
        compare_str("symbol", round, a, b);
        g_free(a);
        g_free(b);
    }
    for (gint i = 0; i < 20; i++) {
        guint32 x = g_rand_int(rnd) & 0xFFFFFF, y = pick(3) == 0 ? (pick(2) ? 0xFFFFFF : 0) : g_rand_int(rnd) & 0xFFFFFF;
        guint32 z = g_rand_int(rnd);
        if (pick(4) == 0) x = (x & 0xF0F0F0) | 0x080808; /* greys */
        gchar* a = c_preview_color_format(z);
        gchar* b = preview_color_format(z);
        compare_str("color_format", round, a, b);
        guint32 pa = 7, pb = 7;
        static const gchar* const C[] = { NULL, "", "#", "#12345", "#1234567", "abcdef", "#ABCDEF", "#12g456", "12 456", "#0a0B0c" };
        const gchar* text = pick(3) == 0 ? C[pick(G_N_ELEMENTS(C))] : a;
        gboolean ra = c_preview_color_parse(text, &pa), rb = preview_color_parse(text, &pb);
        comparisons++;
        if (ra != rb || pa != pb) {
            differences++;
            printf("DIFF color_parse [%s]\n", text ? text : "NULL");
        }
        g_free(a);
        g_free(b);
        gdouble ca = c_preview_color_contrast(x, y), cb = preview_color_contrast(x, y);
        comparisons++;
        if (memcmp(&ca, &cb, sizeof ca) != 0) {
            differences++;
            printf("DIFF contrast %06x %06x: %a %a\n", x, y, ca, cb);
        }
        guint32 text_color = pick(2) ? 0xFFFFFF : 0x111111;
        comparisons++;
        if (c_preview_color_readable(x, y, text_color) != preview_color_readable(x, y, text_color)) {
            differences++;
            printf("DIFF readable %06x %06x\n", x, y);
        }
        guint64 v = pick(3) == 0 ? G_MAXUINT64 - (guint64)pick(3) : (guint64)g_rand_int(rnd) << pick(33);
        a = c_preview_doc_count(v);
        b = preview_doc_count(v);
        compare_str("count", round, a, b);
        g_free(a);
        g_free(b);
    }
    for (guint i = 0; i < G_N_ELEMENTS(TEXTS); i++) {
        comparisons += 2;
        if (c_preview_text_width(TEXTS[i]) != preview_text_width(TEXTS[i])) {
            differences++;
            printf("DIFF text_width %u\n", i);
        }
        if (TEXTS[i] != NULL && c_preview_cell_is_number(TEXTS[i]) != preview_cell_is_number(TEXTS[i])) {
            differences++;
            printf("DIFF is_number [%s]\n", TEXTS[i]);
        }
    }
    static const gchar* const NUMS[] = { "1", " 1 ", "-1", "+1", "1.", ".1", "1.2.3", "1e5", "1E-5", "1e+", "1e+x",
                                         "50%", "50 %", "%", "$", "$5", "€", "€5", "€ 5", "£5", "£ 5", "-$5", "1,2,3",
                                         "1_2", " ", "", "a1", "1a", "١٢", "--1", "1-", "12 34" };
    for (guint i = 0; i < G_N_ELEMENTS(NUMS); i++) {
        comparisons++;
        if (c_preview_cell_is_number(NUMS[i]) != preview_cell_is_number(NUMS[i])) {
            differences++;
            printf("DIFF is_number [%s]\n", NUMS[i]);
        }
    }
    /* Fold states */
    gint fold_level = pick(4);
    PreviewFold* f[2] = { c_preview_fold_new(fold_level), preview_fold_new(fold_level) };
    static const gchar* const IDS[] = { "$", "$.a", "$.b[2]", "x", "" };
    for (gint i = 0; i < 12; i++) {
        const gchar* id = IDS[pick(G_N_ELEMENTS(IDS))];
        gint depth = pick(5), level = pick(6) == 0 ? G_MAXINT : pick(4);
        if (pick(2)) {
            c_preview_fold_toggle(f[0], id);
            preview_fold_toggle(f[1], id);
        }
        const gchar* qid = pick(5) == 0 ? NULL : id;
        gboolean with = pick(6) != 0;
        gboolean a = c_preview_fold_is_folded(with ? f[0] : NULL, qid, depth, level);
        gboolean b = preview_fold_is_folded(with ? f[1] : NULL, qid, depth, level);
        comparisons++;
        if (a != b) {
            differences++;
            printf("DIFF is_folded\n");
        }
        PreviewFold* ca = c_preview_fold_copy(f[0]);
        PreviewFold* cb = preview_fold_copy(f[1]);
        gchar* sa = c_preview_fold_signature(ca);
        gchar* sb = preview_fold_signature(cb);
        compare_str("signature", round, sa, sb);
        g_free(sa);
        g_free(sb);
        c_preview_fold_free(ca);
        preview_fold_free(cb);
    }
    gchar* sa = c_preview_fold_signature(NULL);
    gchar* sb = preview_fold_signature(NULL);
    compare_str("signature NULL", round, sa, sb);
    g_free(sa);
    g_free(sb);
    comparisons++;
    if (c_preview_fold_copy(NULL) != NULL || preview_fold_copy(NULL) != NULL) differences++;
    c_preview_fold_free(f[0]);
    preview_fold_free(f[1]);
    c_preview_fold_free(NULL);
    preview_fold_free(NULL);
    comparisons++;
    if (c_preview_doc_size(NULL) != preview_doc_size(NULL) || c_preview_doc_path_at(NULL, 1) != preview_doc_path_at(NULL, 1) ||
        c_preview_doc_fold_at(NULL, 1) != preview_doc_fold_at(NULL, 1) ||
        c_preview_doc_fold_find(NULL, "x") != preview_doc_fold_find(NULL, "x")) {
        differences++;
        printf("DIFF NULL documents\n");
    }
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <rounds> <seed>\n", argv[0]);
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    for (guint round = 0; round < rounds; round++) {
        doc_round(round);
        pure_round(round);
    }
    printf("%u rounds, %" G_GUINT64_FORMAT " comparisons, %" G_GUINT64_FORMAT " differences\n", rounds, comparisons,
           differences);
    return differences == 0 ? 0 : 1;
}
