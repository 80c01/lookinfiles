/* Unit tests for src/office/ppt_reader: PowerPoint 97-2003 streams built in
 * memory (records, drawings, text styles, persist directory) read as
 * slides. */
#include "office/ppt_reader.h"

#include <gio/gio.h>
#include <string.h>

#include "ole_builder.h"

static void a16(GByteArray* a, guint v) {
    guint8 b[2];
    ob_put16(b, v);
    g_byte_array_append(a, b, 2);
}

static void a32(GByteArray* a, guint32 v) {
    guint8 b[4];
    ob_put32(b, v);
    g_byte_array_append(a, b, 4);
}

/* Opens a record; close() sets its length */
static gsize open_rec(GByteArray* a, guint verinst, guint type) {
    a16(a, verinst);
    a16(a, type);
    a32(a, 0);
    return a->len;
}

static void close_rec(GByteArray* a, gsize body) {
    ob_put32(a->data + body - 4, (guint32)(a->len - body));
}

static void atom(GByteArray* a, guint verinst, guint type, const void* data, gsize len) {
    gsize b = open_rec(a, verinst, type);
    g_byte_array_append(a, data, (guint)len);
    close_rec(a, b);
}

static void atom32(GByteArray* a, guint type, guint32 v) {
    guint8 b[4];
    ob_put32(b, v);
    atom(a, 0, type, b, 4);
}

/* TextHeaderAtom and UTF-16 text */
static void text(GByteArray* a, guint32 type, const gunichar2* chars, gsize n) {
    atom32(a, 0x0F9F, type);
    gsize b = open_rec(a, 0, 0x0FA0);
    for (gsize i = 0; i < n; i++) a16(a, chars[i]);
    close_rec(a, b);
}

static void text_utf8(GByteArray* a, guint32 type, const gchar* utf8) {
    glong n = 0;
    gunichar2* w = g_utf8_to_utf16(utf8, -1, NULL, &n, NULL);
    text(a, type, w, (gsize)n);
    g_free(w);
}

/* ClientAnchor (top, left, right, bottom) in master units */
static void client_anchor(GByteArray* a, gint32 l, gint32 t, gint32 r, gint32 b) {
    gsize at = open_rec(a, 0, 0xF010);
    a32(a, (guint32)t);
    a32(a, (guint32)l);
    a32(a, (guint32)r);
    a32(a, (guint32)b);
    close_rec(a, at);
}

static void child_anchor(GByteArray* a, gint32 l, gint32 t, gint32 r, gint32 b) {
    gsize at = open_rec(a, 0, 0xF00F);
    a32(a, (guint32)l);
    a32(a, (guint32)t);
    a32(a, (guint32)r);
    a32(a, (guint32)b);
    close_rec(a, at);
}

static void fsp(GByteArray* a, guint type, guint32 flags) {
    gsize b = open_rec(a, 2 | (type << 4), 0xF00A);
    a32(a, 1);
    a32(a, flags);
    close_rec(a, b);
}

/* OPT with n (id, value) pairs */
static void opt(GByteArray* a, const guint32* pairs, guint n) {
    gsize b = open_rec(a, 3 | (n << 4), 0xF00B);
    for (guint i = 0; i < n; i++) {
        a16(a, pairs[2 * i]);
        a32(a, pairs[2 * i + 1]);
    }
    close_rec(a, b);
}

/* A drawing (PPDrawing > DG > SpgrContainer) to fill; finish with end_drawing() */
static gsize drawing_marks[3];

static void begin_drawing(GByteArray* a) {
    drawing_marks[0] = open_rec(a, 0xF, 0x040C);
    drawing_marks[1] = open_rec(a, 0xF, 0xF002);
    drawing_marks[2] = open_rec(a, 0xF, 0xF003);
}

static void end_drawing(GByteArray* a) {
    for (gint i = 2; i >= 0; i--) close_rec(a, drawing_marks[i]);
}

/* A shape with a text box */
static void text_shape(GByteArray* a, guint32 type, const gchar* utf8, gint32 l, gint32 t, gboolean placeholder) {
    gsize sp = open_rec(a, 0xF, 0xF004);
    fsp(a, 202, 0);
    client_anchor(a, l, t, l + 800, t + 400);
    if (placeholder) {
        gsize cd = open_rec(a, 0xF, 0xF011);
        guint8 ph[8] = { 0 };
        atom(a, 0, 0x0BC3, ph, 8);
        close_rec(a, cd);
    }
    gsize tb = open_rec(a, 0xF, 0xF00D);
    text_utf8(a, type, utf8);
    close_rec(a, tb);
    close_rec(a, sp);
}

static SlideDeck* read_deck(GBytes* stream, GBytes* current_user, GBytes* pictures, gboolean* encrypted,
                            GError** error) {
    OleBuilder* ob = ole_builder_new();
    ole_builder_add(ob, "PowerPoint Document", g_bytes_get_data(stream, NULL), g_bytes_get_size(stream));
    if (current_user != NULL) {
        ole_builder_add(ob, "Current User", g_bytes_get_data(current_user, NULL), g_bytes_get_size(current_user));
    }
    if (pictures != NULL) ole_builder_add(ob, "Pictures", g_bytes_get_data(pictures, NULL), g_bytes_get_size(pictures));
    GBytes* file = ole_builder_finish(ob);
    OleReader* ole = ole_reader_new_from_bytes(file, NULL);
    g_assert_nonnull(ole);
    SlideDeck* deck = ppt_reader_read(ole, encrypted, error);
    ole_reader_free(ole);
    g_bytes_unref(file);
    return deck;
}

static const SlideParagraph* para_of(const SlideShape* s, guint i) {
    return g_ptr_array_index(s->paragraphs, i);
}

static const SlideRun* run_of(const SlideShape* s, guint para, guint run) {
    return g_ptr_array_index(para_of(s, para)->runs, run);
}

static const SlideShape* shape_of(const Slide* s, guint i) {
    return g_ptr_array_index(s->shapes, i);
}

static void test_persist_master(void) {
    GByteArray* s = g_byte_array_new();
    /* Document: size, font, title style, slide list (ids 7 then 3) */
    gsize doc = open_rec(s, 0xF, 0x03E8);
    guint8 da[8];
    ob_put32(da, 4000);
    ob_put32(da + 4, 3000);
    atom(s, 1, 0x03E9, da, 8);
    gsize env = open_rec(s, 0xF, 0x03F2);
    gsize fc = open_rec(s, 0xF, 0x07D5);
    gsize fe = open_rec(s, 0, 0x0FB7);
    const gchar* georgia = "Georgia";
    for (gint k = 0; k < 32; k++) a16(s, k < 7 ? (guint)georgia[k] : 0);
    a32(s, 0);
    close_rec(s, fe);
    close_rec(s, fc);
    /* Title: right aligned, 60 pt (the centred title follows it) */
    gsize ms = open_rec(s, 0, 0x0FA3);
    a16(s, 1);
    a32(s, 0x800);
    a16(s, 2);
    a32(s, 0x20000);
    a16(s, 60);
    close_rec(s, ms);
    close_rec(s, env);
    gsize list = open_rec(s, 0xF, 0x0FF0);
    guint8 persist[20] = { 7 };
    atom(s, 0, 0x03F3, persist, 20);
    text_utf8(s, 6, "First");
    persist[0] = 3;
    atom(s, 0, 0x03F3, persist, 20);
    close_rec(s, list);
    close_rec(s, doc);
    /* Main master: scheme, background (scheme colour 2), an object and a
     * placeholder prompt */
    gsize mm = open_rec(s, 0xF, 0x03F8);
    gsize cs = open_rec(s, 0x10, 0x07F0);
    for (guint i = 0; i < 8; i++) a32(s, 0x10 * i | (0x20 * i) << 8 | (0x30 * i) << 16);
    close_rec(s, cs);
    begin_drawing(s);
    gsize sp = open_rec(s, 0xF, 0xF004);
    fsp(s, 1, 0);
    client_anchor(s, 0, 0, 80, 80);
    close_rec(s, sp);
    text_shape(s, 0, "Click to add title", 0, 0, TRUE);
    sp = open_rec(s, 0xF, 0xF004);
    fsp(s, 1, 0x400);
    static const guint32 BG[] = { 0x0181, 0x08000002 };
    opt(s, BG, 1);
    close_rec(s, sp);
    end_drawing(s);
    close_rec(s, mm);
    /* Slide of id 3: master objects, its own text */
    gsize x_at = s->len;
    gsize sx = open_rec(s, 0xF, 0x03EE);
    guint8 sa[24] = { 0 };
    sa[20] = 0x01;
    atom(s, 2, 0x03EF, sa, 24);
    begin_drawing(s);
    text_shape(s, 4, "Second\vline", 800, 800, FALSE);
    end_drawing(s);
    close_rec(s, sx);
    /* Slide of id 7: no master objects, no drawing */
    gsize y_at = s->len;
    gsize sy = open_rec(s, 0xF, 0x03EE);
    sa[20] = 0;
    atom(s, 2, 0x03EF, sa, 24);
    close_rec(s, sy);
    /* Persist directory, then the user edit "Current User" names */
    gsize dir = s->len;
    gsize pd = open_rec(s, 0, 0x1772);
    a32(s, 3 | (1u << 20));
    a32(s, (guint32)x_at);
    a32(s, 7 | (1u << 20));
    a32(s, (guint32)y_at);
    close_rec(s, pd);
    gsize edit = s->len;
    gsize ue = open_rec(s, 0, 0x0FF5);
    a32(s, 0);
    a32(s, 0);
    a32(s, 0);
    a32(s, (guint32)dir);
    close_rec(s, ue);
    guint8 cu[20] = { 0 };
    ob_put32(cu + 16, (guint32)edit);
    GBytes* current = g_bytes_new(cu, 20);
    GBytes* stream = g_byte_array_free_to_bytes(s);

    GError* err = NULL;
    gboolean enc = TRUE;
    SlideDeck* deck = read_deck(stream, current, NULL, &enc, &err);
    g_assert_no_error(err);
    g_assert_false(enc);
    g_assert_cmpfloat(deck->width, ==, 500);
    g_assert_cmpfloat(deck->height, ==, 375);
    g_assert_cmpstr(deck->font, ==, "Georgia");
    g_assert_cmpuint(deck->slides->len, ==, 2);
    /* In the slide list's order, not the stream's */
    const Slide* first = g_ptr_array_index(deck->slides, 0);
    g_assert_cmpstr(first->title, ==, "First");
    g_assert_cmphex(first->background, ==, 0x204060); /* the master's, scheme colour 2 */
    g_assert_cmpuint(first->shapes->len, ==, 1);      /* the default title box */
    const SlideShape* title = shape_of(first, 0);
    g_assert_cmpfloat(run_of(title, 0, 0)->size, ==, 60);
    g_assert_cmpint(para_of(title, 0)->align, ==, SLIDE_ALIGN_RIGHT);
    g_assert_cmpstr(run_of(title, 0, 0)->font, ==, "Georgia");
    const Slide* second = g_ptr_array_index(deck->slides, 1);
    g_assert_cmpuint(second->shapes->len, ==, 2); /* the master's object, not its prompt */
    g_assert_cmpuint(shape_of(second, 0)->paragraphs->len, ==, 0);
    g_assert_cmpstr(second->title, ==, "Second");
    g_assert_cmpstr(run_of(shape_of(second, 1), 0, 0)->text, ==, "Second\nline");
    slide_deck_free(deck);

    /* Without "Current User": the slides in stream order */
    deck = read_deck(stream, NULL, NULL, NULL, &err);
    g_assert_no_error(err);
    g_assert_cmpstr(((Slide*)g_ptr_array_index(deck->slides, 0))->title, ==, "Second");
    slide_deck_free(deck);
    g_bytes_unref(current);
    g_bytes_unref(stream);
}

static void test_shapes(void) {
    GByteArray* s = g_byte_array_new();
    /* Document: the BStore of one picture at offset 0 */
    gsize doc = open_rec(s, 0xF, 0x03E8);
    gsize g = open_rec(s, 0xF, 0x040B);
    gsize dgg = open_rec(s, 0xF, 0xF000);
    gsize bs = open_rec(s, 0x1F, 0xF001);
    guint8 fbse[36] = { 0 };
    atom(s, 2, 0xF007, fbse, 36);
    close_rec(s, bs);
    close_rec(s, dgg);
    close_rec(s, g);
    close_rec(s, doc);
    gsize sl = open_rec(s, 0xF, 0x03EE);
    begin_drawing(s);
    /* A group mapping its child space 0..100 onto 100 pt from (100, 100) */
    gsize grp = open_rec(s, 0xF, 0xF003);
    gsize sp = open_rec(s, 0xF, 0xF004);
    gsize fg = open_rec(s, 1, 0xF009);
    a32(s, 0);
    a32(s, 0);
    a32(s, 100);
    a32(s, 100);
    close_rec(s, fg);
    fsp(s, 0, 0x05);
    client_anchor(s, 800, 800, 1600, 1600);
    close_rec(s, sp);
    sp = open_rec(s, 0xF, 0xF004);
    fsp(s, 3, 0x40);
    static const guint32 ROT[] = { 0x0004, 90u << 16 };
    opt(s, ROT, 1);
    child_anchor(s, 10, 20, 60, 70);
    close_rec(s, sp);
    close_rec(s, grp);
    /* A LibreOffice text box: its default style not drawn */
    sp = open_rec(s, 0xF, 0xF004);
    fsp(s, 202, 0);
    static const guint32 LO[] = { 0x0181, 0x00CF9F72, 0x01C0, 0x00A46534, 0x0081, 12700, 0x0087, 4, 0x0085, 2 };
    opt(s, LO, 5);
    client_anchor(s, 0, 0, 80, 80);
    close_rec(s, sp);
    /* A picture */
    sp = open_rec(s, 0xF, 0xF004);
    fsp(s, 75, 0);
    static const guint32 PIC[] = { 0x0104, 1 };
    opt(s, PIC, 1);
    client_anchor(s, 0, 0, 80, 80);
    close_rec(s, sp);
    /* Deleted, unanchored */
    sp = open_rec(s, 0xF, 0xF004);
    fsp(s, 1, 0x08);
    client_anchor(s, 0, 0, 80, 80);
    close_rec(s, sp);
    sp = open_rec(s, 0xF, 0xF004);
    fsp(s, 1, 0);
    close_rec(s, sp);
    end_drawing(s);
    close_rec(s, sl);
    /* Notes: "*" (the slide number field) left out */
    gsize nt = open_rec(s, 0xF, 0x03F0);
    begin_drawing(s);
    text_shape(s, 2, "*", 0, 0, FALSE);
    text_shape(s, 2, "Speak up", 0, 400, FALSE);
    end_drawing(s);
    close_rec(s, nt);
    GBytes* stream = g_byte_array_free_to_bytes(s);
    /* A DIB of 8 bits (a 256-colour palette) */
    GByteArray* p = g_byte_array_new();
    gsize blip = open_rec(p, 0, 0xF01F);
    for (gint i = 0; i < 17; i++) g_byte_array_append(p, (const guint8*)"u", 1);
    guint8 dib[48] = { 40 };
    dib[14] = 8;
    g_byte_array_append(p, dib, 48);
    close_rec(p, blip);
    GBytes* pictures = g_byte_array_free_to_bytes(p);

    GError* err = NULL;
    SlideDeck* deck = read_deck(stream, NULL, pictures, NULL, &err);
    g_assert_no_error(err);
    const Slide* slide = g_ptr_array_index(deck->slides, 0);
    g_assert_cmpuint(slide->shapes->len, ==, 3);
    const SlideShape* e = shape_of(slide, 0);
    g_assert_cmpint(e->geometry, ==, SLIDE_GEOM_ELLIPSE);
    g_assert_cmpfloat(e->x, ==, 110);
    g_assert_cmpfloat(e->y, ==, 120);
    g_assert_cmpfloat(e->w, ==, 50);
    g_assert_cmpfloat(e->rotation, ==, 90);
    g_assert_true(e->flip_h && !e->flip_v);
    g_assert_cmphex(e->fill, ==, 0xFFFFFF); /* an autoshape's defaults */
    g_assert_cmphex(e->line, ==, 0);
    g_assert_cmpfloat(e->line_width, ==, 0.75);
    const SlideShape* lo = shape_of(slide, 1);
    g_assert_cmphex(lo->fill, ==, SLIDE_NO_COLOR);
    g_assert_cmphex(lo->line, ==, SLIDE_NO_COLOR);
    g_assert_cmpfloat(lo->inset_left, ==, 1);
    g_assert_cmpint(lo->anchor, ==, SLIDE_ANCHOR_MIDDLE);
    g_assert_true(lo->no_wrap);
    const SlideShape* pic = shape_of(slide, 2);
    g_assert_nonnull(pic->picture);
    gsize n = 0;
    const guint8* bmp = g_bytes_get_data(pic->picture, &n);
    g_assert_cmpuint(n, ==, 14 + 48);
    g_assert_true(bmp[0] == 'B' && bmp[1] == 'M');
    g_assert_cmpuint(bmp[2] | bmp[3] << 8, ==, 62);
    g_assert_cmpuint(bmp[10] | bmp[11] << 8, ==, 14 + 40 + 4 * 256);
    g_assert_cmpstr(slide->notes, ==, "Speak up");
    slide_deck_free(deck);
    g_bytes_unref(pictures);
    g_bytes_unref(stream);
}

static void test_text_styles(void) {
    GByteArray* s = g_byte_array_new();
    gsize sl = open_rec(s, 0xF, 0x03EE);
    begin_drawing(s);
    gsize sp = open_rec(s, 0xF, 0xF004);
    fsp(s, 202, 0);
    client_anchor(s, 0, 0, 800, 800);
    gsize tb = open_rec(s, 0xF, 0xF00D);
    static const gunichar2 CHARS[] = { 'O', 'n', 'e', '\r', 'T', 'w', 'o', 0x0B, 'x', 0xFFFD, 0x01, '\r' };
    text(s, 1, CHARS, G_N_ELEMENTS(CHARS));
    gsize st = open_rec(s, 0, 0x0FA1);
    /* Paragraphs: "One" with a green "-" bullet, the rest at level 1 */
    a32(s, 4);
    a16(s, 0);
    a32(s, 0x01 | 0x04 | 0x20 | 0x80);
    a16(s, 0x05);
    a16(s, '-');
    a32(s, 0xFE00FF00);
    a32(s, 1000);
    a16(s, 1);
    a32(s, 0);
    /* Characters: "On" bold at 30 pt, then red */
    a32(s, 2);
    a32(s, 0x01 | 0x20000);
    a16(s, 1);
    a16(s, 30);
    a32(s, 100);
    a32(s, 0x40000);
    a32(s, 0xFE0000FF);
    close_rec(s, st);
    close_rec(s, tb);
    close_rec(s, sp);
    end_drawing(s);
    close_rec(s, sl);
    GBytes* stream = g_byte_array_free_to_bytes(s);

    GError* err = NULL;
    SlideDeck* deck = read_deck(stream, NULL, NULL, NULL, &err);
    g_assert_no_error(err);
    const Slide* slide = g_ptr_array_index(deck->slides, 0);
    g_assert_cmpstr(slide->title, ==, "One");
    const SlideShape* box = shape_of(slide, 0);
    g_assert_cmpuint(box->paragraphs->len, ==, 2); /* not the empty one after the last CR */
    const SlideParagraph* p0 = para_of(box, 0);
    g_assert_cmpstr(p0->bullet, ==, "-");
    g_assert_cmphex(p0->bullet_color, ==, 0x00FF00);
    g_assert_cmpfloat(p0->left, ==, 27);
    g_assert_cmpfloat(p0->indent, ==, -27);
    g_assert_cmpuint(p0->runs->len, ==, 2);
    g_assert_cmpstr(run_of(box, 0, 0)->text, ==, "On");
    g_assert_true(run_of(box, 0, 0)->bold);
    g_assert_cmpfloat(run_of(box, 0, 0)->size, ==, 30);
    g_assert_cmphex(run_of(box, 0, 1)->color, ==, 0xFF0000);
    g_assert_cmpfloat(run_of(box, 0, 1)->size, ==, 32);
    const SlideParagraph* p1 = para_of(box, 1);
    g_assert_cmpstr(p1->bullet, ==, "•");
    g_assert_cmpfloat(p1->left, ==, 54);
    g_assert_cmpstr(run_of(box, 1, 0)->text, ==, "Two\nx");
    g_assert_cmpfloat(run_of(box, 1, 0)->size, ==, 28);
    slide_deck_free(deck);
    g_bytes_unref(stream);
}

static void test_errors(void) {
    GByteArray* s = g_byte_array_new();
    gsize doc = open_rec(s, 0xF, 0x03E8);
    atom(s, 0, 0x2F14, "", 0);
    close_rec(s, doc);
    GBytes* stream = g_byte_array_free_to_bytes(s);
    GError* err = NULL;
    gboolean enc = FALSE;
    g_assert_null(read_deck(stream, NULL, NULL, &enc, &err));
    g_assert_true(enc);
    g_assert_error(err, G_IO_ERROR, G_IO_ERROR_PERMISSION_DENIED);
    g_clear_error(&err);
    g_bytes_unref(stream);

    stream = g_bytes_new("abc", 3);
    g_assert_null(read_deck(stream, NULL, NULL, &enc, &err));
    g_assert_false(enc);
    g_assert_error(err, G_IO_ERROR, G_IO_ERROR_INVALID_DATA);
    g_clear_error(&err);
    g_bytes_unref(stream);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/ppt_reader/persist_master", test_persist_master);
    g_test_add_func("/ppt_reader/shapes", test_shapes);
    g_test_add_func("/ppt_reader/text_styles", test_text_styles);
    g_test_add_func("/ppt_reader/errors", test_errors);
    return g_test_run();
}
