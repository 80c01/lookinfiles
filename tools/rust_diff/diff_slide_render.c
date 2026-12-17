/* Differential test of slide_render (tools/rust_difftest.sh
 * src/office/slide_render.c): the old C (c_slide_*) and the Rust (slide_*).
 * The model: the fields slide_deck_new() (sizes zero, negative or set),
 * slide_new(), slide_shape_new(), slide_paragraph_new(),
 * slide_paragraph_add_run() (text NULL, invalid UTF-8, a length) and
 * slide_table_new() (0 to 4 rows and columns) set, and slide_table_cell()
 * in and out of range. The drawing: random decks built by the C model or
 * the Rust one (each frees its own) of 0 to 4 slides: backgrounds solid,
 * gradient, a picture stretched or tiled; titles NULL, empty, with new
 * lines; notes; 0 to 6 shapes of every geometry (and an unknown one,
 * paths of random steps and units), rotated, flipped, filled solid or with
 * gradients at any angle, outlined (dashed, any width), opacities from
 * -0.2 to 1.3, shadows, pictures (PNG with or without alpha, one shared by
 * many shapes, broken data) stretched or tiled, paragraphs of 0 to 4 runs
 * (fonts, sizes, bold, italic, underline, strike, superscript, subscript,
 * colours, text empty, long, UTF-8, tabs) with alignments, margins,
 * indents, spacing, line spacing, bullets (fonts, colours, scales),
 * anchors, insets, no wrap, font scales and shrink to fit, tables of 1 to
 * 4 rows and columns with spans, merged cells, fills and borders. Compared:
 * slide_shape_text() of every shape, the pixels of slide_render_pixels()
 * at widths 0 to 5000 (sizes, stride, MD5), slide_render_png() now and
 * then, and the whole PreviewDoc of slide_deck_preview() (max_drawn 0 to
 * 5, zoom 0 to 5): text, spans, flags, counts, zoom, every picture. The
 * C and the Rust do not always draw text the same (a few pixels that
 * depend on what was drawn before: cairo's glyph caches): a drawing that
 * differs is drawn again by both, and counted unstable rather than
 * different when the second drawings agree.
 *
 * usage: run <rounds> <seed> (SHOW=1: print each round's preview) */
#include "office/slide_render.h"

#include <gdk-pixbuf/gdk-pixbuf.h>
#include <string.h>

SlideDeck* c_slide_deck_new(gdouble width, gdouble height);
void c_slide_deck_free(SlideDeck* deck);
Slide* c_slide_new(void);
void c_slide_free(Slide* slide);
SlideShape* c_slide_shape_new(void);
void c_slide_shape_free(SlideShape* shape);
SlideParagraph* c_slide_paragraph_new(void);
void c_slide_paragraph_free(SlideParagraph* para);
SlideRun* c_slide_paragraph_add_run(SlideParagraph* para, const gchar* text, gssize len);
SlideTable* c_slide_table_new(guint rows, guint cols);
void c_slide_table_free(SlideTable* table);
SlideCell* c_slide_table_cell(SlideTable* table, guint row, guint col);
gchar* c_slide_shape_text(const SlideShape* shape);
GBytes* c_slide_render_png(const SlideDeck* deck, const Slide* slide, gint width);
GBytes* c_slide_render_pixels(const SlideDeck* deck, const Slide* slide, gint width, gint* out_width, gint* out_height,
                              gint* out_stride);
PreviewDoc* c_slide_deck_preview(const SlideDeck* deck, const gchar* title, const gchar* subtitle, guint max_drawn,
                                 gdouble zoom);

static GRand* rnd;
static guint64 checks, differences, unstable;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static gdouble pickd(gdouble lo, gdouble hi) {
    return g_rand_double_range(rnd, lo, hi);
}

static void same(const gchar* what, guint round, const gchar* c, const gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0) {
        differences++;
        if (differences < 6) {
            gsize i = 0;
            while (c != NULL && r != NULL && c[i] != '\0' && c[i] == r[i]) i++;
            gsize from = i > 80 ? i - 80 : 0;
            g_print("DIFF %s round %u at %zu\n  C:    %.600s\n  Rust: %.600s\n", what, round, i,
                    c != NULL ? c + MIN(from, strlen(c)) : "(null)", r != NULL ? r + MIN(from, strlen(r)) : "(null)");
        }
    }
}

/* A drawing of the C and of the Rust: when they differ, both draw it again
 * (the Rust, then the C). Text is not always drawn the same: a few pixels
 * depend on what was drawn before (cairo's glyph caches), in the C as in
 * the Rust. When the second drawings agree, the round is unstable, not a
 * difference; else the second drawings are compared. */
static void same_drawing(const gchar* what, guint round, gchar* c, gchar* r, gchar* (*c_again)(gpointer),
                         gchar* (*r_again)(gpointer), gpointer data) {
    if (g_strcmp0(c, r) != 0) {
        gchar* r2 = r_again(data);
        gchar* c2 = c_again(data);
        gboolean stable = g_strcmp0(c2, r2) != 0;
        g_free(c);
        g_free(r);
        c = c2;
        r = r2;
        if (!stable) {
            checks++;
            unstable++;
            g_free(c);
            g_free(r);
            return;
        }
    }
    same(what, round, c, r);
    g_free(c);
    g_free(r);
}

static void same_take(const gchar* what, guint round, gchar* c, gchar* r) {
    same(what, round, c, r);
    g_free(c);
    g_free(r);
}

/* The builder: the C model or the Rust one */
typedef struct {
    SlideDeck* (*deck_new)(gdouble, gdouble);
    void (*deck_free)(SlideDeck*);
    Slide* (*slide_new)(void);
    SlideShape* (*shape_new)(void);
    SlideParagraph* (*para_new)(void);
    SlideRun* (*add_run)(SlideParagraph*, const gchar*, gssize);
    SlideTable* (*table_new)(guint, guint);
    SlideCell* (*cell)(SlideTable*, guint, guint);
} Model;

static const Model c_model = { c_slide_deck_new, c_slide_deck_free, c_slide_new, c_slide_shape_new,
                               c_slide_paragraph_new, c_slide_paragraph_add_run, c_slide_table_new, c_slide_table_cell };
static const Model r_model = { slide_deck_new, slide_deck_free, slide_new, slide_shape_new,
                               slide_paragraph_new, slide_paragraph_add_run, slide_table_new, slide_table_cell };

static GBytes* random_png(void) {
    gint w = 1 + pick(120), h = 1 + pick(MIN(120, 3 * w));
    gboolean alpha = pick(2);
    GdkPixbuf* pix = gdk_pixbuf_new(GDK_COLORSPACE_RGB, alpha, 8, w, h);
    guint8* p = gdk_pixbuf_get_pixels(pix);
    gint stride = gdk_pixbuf_get_rowstride(pix), n = gdk_pixbuf_get_n_channels(pix);
    guint8 base[4] = { (guint8)pick(256), (guint8)pick(256), (guint8)pick(256), (guint8)pick(256) };
    for (gint y = 0; y < h; y++) {
        for (gint x = 0; x < w; x++) {
            for (gint c = 0; c < n; c++) p[y * stride + x * n + c] = (guint8)(base[c] + x * (c + 1) + y * 5);
        }
    }
    gchar* buf = NULL;
    gsize len = 0;
    gdk_pixbuf_save_to_buffer(pix, &buf, &len, "png", NULL, NULL);
    g_object_unref(pix);
    return g_bytes_new_take(buf, len);
}

static GBytes* shared_png;

static GBytes* random_picture(void) {
    gint k = pick(6);
    if (k == 0) return g_bytes_new_static("broken", 6);
    if (k < 3) return g_bytes_ref(shared_png);
    return random_png();
}

static guint32 random_color(void) {
    return (guint32)g_rand_int(rnd) & 0xFFFFFF;
}

static guint32 maybe_color(gint chance) {
    return pick(chance) == 0 ? random_color() : SLIDE_NO_COLOR;
}

static const gchar* fonts[] = { "DejaVu Serif", "DejaVu Sans", "No Such Font", "DejaVu Sans Mono", "" };

static gchar* random_text(void) {
    static const gchar* words[] = { "Lorem", "ipsum", "dolor", "sit", "amet,", "élan", "\t", "日本語", "x", " ", "—",
                                    "Supercalifragilisticexpialidocious", "  spaced  ", "\n", "1.5" };
    GString* s = g_string_new(NULL);
    for (gint i = pick(4) == 0 ? 0 : pick(15) + 1; i > 0; i--) {
        if (s->len > 0) g_string_append_c(s, ' ');
        g_string_append(s, words[pick(G_N_ELEMENTS(words))]);
    }
    return g_string_free(s, FALSE);
}

static SlideParagraph* random_paragraph(const Model* m) {
    SlideParagraph* p = m->para_new();
    if (pick(3) == 0) p->size = pickd(4, 60);
    p->align = pick(4);
    if (pick(2) == 0) {
        p->left = pickd(0, 60);
        p->indent = pickd(-40, 30);
    }
    if (pick(3) == 0) {
        p->space_before = pickd(0, 20);
        p->space_after = pickd(0, 20);
    }
    if (pick(3) == 0) p->line_spacing = (gdouble[]){ 0, 1, 1.005, 0.8, 1.5, 2 }[pick(6)];
    if (pick(3) == 0) {
        static const gchar* bullets[] = { "•", "–", "1.", "" };
        p->bullet = g_strdup(bullets[pick(G_N_ELEMENTS(bullets))]);
        p->bullet_color = maybe_color(2);
        p->bullet_scale = (gdouble[]){ 0, 0.5, 0.8, 1, 1.3 }[pick(5)];
        if (pick(3) == 0) p->bullet_font = g_strdup(fonts[pick(G_N_ELEMENTS(fonts))]);
    }
    for (gint k = pick(5); k > 0; k--) {
        gchar* t = random_text();
        SlideRun* r = pick(10) == 0 ? m->add_run(p, pick(2) ? NULL : "ab\xff\xfe" "cd", pick(2) ? -1 : 3)
                                    : m->add_run(p, t, -1);
        g_free(t);
        if (pick(3) == 0) r->font = g_strdup(fonts[pick(G_N_ELEMENTS(fonts))]);
        if (pick(3) == 0) r->size = pickd(0, 70);
        r->bold = pick(4) == 0;
        r->italic = pick(4) == 0;
        r->underline = pick(6) == 0;
        r->strike = pick(8) == 0;
        r->baseline = pick(6) == 0 ? (pick(2) ? 1 : -1) : 0;
        r->color = random_color();
    }
    return p;
}

static void random_paragraphs(const Model* m, GPtrArray* into, gint max) {
    for (gint k = pick(max + 1); k > 0; k--) g_ptr_array_add(into, random_paragraph(m));
}

static SlideTable* random_table(const Model* m) {
    guint rows = 1 + pick(4), cols = 1 + pick(4);
    SlideTable* t = m->table_new(rows, cols);
    for (guint c = 0; c < cols; c++) t->col_widths[c] = pickd(0, 200);
    for (guint r = 0; r < rows; r++) t->row_heights[r] = pickd(0, 60);
    t->border = pick(3) == 0 ? SLIDE_NO_COLOR : random_color();
    for (guint r = 0; r < rows; r++) {
        for (guint c = 0; c < cols; c++) {
            SlideCell* cell = m->cell(t, r, c);
            cell->fill = maybe_color(2);
            if (pick(5) == 0) cell->col_span = pick(4);
            if (pick(5) == 0) cell->row_span = pick(4);
            cell->merged = pick(6) == 0;
            cell->anchor = pick(3);
            random_paragraphs(m, cell->paragraphs, 2);
        }
    }
    return t;
}

static SlideShape* random_shape(const Model* m) {
    SlideShape* s = m->shape_new();
    s->x = pickd(-100, 700);
    s->y = pickd(-100, 500);
    s->w = pick(10) == 0 ? (pick(2) ? 0 : -20) : pickd(1, 500);
    s->h = pick(10) == 0 ? (pick(2) ? 0 : -20) : pickd(1, 400);
    if (pick(3) == 0) s->rotation = pickd(-360, 360);
    s->flip_h = pick(4) == 0;
    s->flip_v = pick(4) == 0;
    s->geometry = pick(17);
    if (s->geometry == SLIDE_GEOM_PATH && pick(5) > 0) {
        s->path = g_array_new(FALSE, FALSE, sizeof(SlidePathStep));
        s->path_w = pick(5) == 0 ? 0 : pickd(1, 100);
        s->path_h = pickd(1, 100);
        for (gint k = pick(10); k > 0; k--) {
            SlidePathStep st = { (SlidePathOp)pick(5), { pickd(0, 100), pickd(0, 100), pickd(0, 100) },
                                 { pickd(0, 100), pickd(0, 100), pickd(0, 100) } };
            g_array_append_val(s->path, st);
        }
    }
    s->fill = maybe_color(2);
    if (pick(3) == 0) {
        s->fill_end = random_color();
        s->gradient_angle = pickd(-360, 360);
    }
    s->line = maybe_color(2);
    if (pick(2) == 0) s->line_width = pickd(0, 12);
    if (pick(3) == 0) s->fill_opacity = pickd(-0.2, 1.3);
    if (pick(3) == 0) s->line_opacity = pickd(-0.2, 1.3);
    s->line_dashed = pick(4) == 0;
    if (pick(4) == 0) {
        s->shadow = random_color();
        s->shadow_dx = pickd(-10, 10);
        s->shadow_dy = pickd(-10, 10);
        s->shadow_opacity = pickd(-0.2, 1.3);
    }
    if (pick(4) == 0) {
        s->picture = random_picture();
        if (pick(3) == 0) {
            s->picture_tile_w = pickd(-5, 80);
            s->picture_tile_h = pickd(-5, 80);
        }
    }
    random_paragraphs(m, s->paragraphs, 3);
    s->anchor = pick(3);
    if (pick(3) == 0) {
        s->inset_left = pickd(0, 30);
        s->inset_top = pickd(0, 30);
        s->inset_right = pickd(0, 30);
        s->inset_bottom = pickd(0, 30);
    }
    s->no_wrap = pick(5) == 0;
    if (pick(4) == 0) s->font_scale = pickd(0.2, 1.2);
    s->shrink_to_fit = pick(4) == 0;
    if (pick(8) == 0) s->table = random_table(m);
    return s;
}

static SlideDeck* random_deck(const Model* m) {
    static const gdouble sizes[] = { 0, -5, 720, 960, 300 };
    SlideDeck* deck = m->deck_new(sizes[pick(G_N_ELEMENTS(sizes))], (gdouble[]){ 0, -1, 540, 405, 1000 }[pick(5)]);
    if (pick(3) == 0) deck->font = g_strdup(fonts[pick(G_N_ELEMENTS(fonts))]);
    for (gint i = pick(5); i > 0; i--) {
        Slide* sl = m->slide_new();
        sl->background = random_color();
        if (pick(3) == 0) sl->background_end = random_color();
        if (pick(5) == 0) {
            sl->background_picture = random_picture();
            if (pick(2) == 0) {
                sl->background_tile_w = pickd(-5, 100);
                sl->background_tile_h = pickd(-5, 100);
            }
        }
        static const gchar* titles[] = { NULL, "", "Intro", "Two\nlines", "Résumé %s %d" };
        const gchar* t = titles[pick(G_N_ELEMENTS(titles))];
        sl->title = t != NULL ? g_strdup(t) : NULL;
        if (pick(3) == 0) sl->notes = pick(4) == 0 ? g_strdup("") : random_text();
        for (gint k = pick(7); k > 0; k--) g_ptr_array_add(sl->shapes, random_shape(m));
        g_ptr_array_add(deck->slides, sl);
    }
    return deck;
}

static gchar* doc_text(PreviewDoc* doc) {
    GString* s = g_string_new(NULL);
    gchar* text = g_strescape(doc->text->str, NULL);
    g_string_append_printf(s, "text[%s] n %d spans", text, doc->n_chars);
    g_free(text);
    for (guint i = 0; i < doc->spans->len; i++) {
        const PreviewSpan* sp = &g_array_index(doc->spans, PreviewSpan, i);
        g_string_append_printf(s, " %d-%d:%d:%s", sp->start, sp->end, sp->style, sp->arg != NULL ? sp->arg : "-");
    }
    g_string_append_printf(s, "\npaged %d zoom %g fmt %d mono %d wrap %d parts %u/%u\n", doc->paged, doc->image_zoom,
                           doc->format, doc->monospace, doc->wrap, doc->parts_drawn, doc->parts);
    for (guint i = 0; i < doc->images->len; i++) {
        const PreviewImage* img = &g_array_index(doc->images, PreviewImage, i);
        gsize n = 0;
        const guchar* d = img->data != NULL ? g_bytes_get_data(img->data, &n) : NULL;
        gchar* sum = d != NULL ? g_compute_checksum_for_data(G_CHECKSUM_MD5, d, n) : g_strdup("-");
        g_string_append_printf(s, "img %d %dx%d stride %d max %d %zu %s\n", img->offset, img->width, img->height,
                               img->stride, img->max_width, n, sum);
        g_free(sum);
    }
    return g_string_free(s, FALSE);
}

static gchar* bytes_text(GBytes* b, gint w, gint h, gint stride) {
    if (b == NULL) return g_strdup("NULL");
    gchar* sum = g_compute_checksum_for_bytes(G_CHECKSUM_MD5, b);
    gchar* out = g_strdup_printf("%dx%d stride %d %zu %s", w, h, stride, g_bytes_get_size(b), sum);
    g_free(sum);
    g_bytes_unref(b);
    return out;
}

/* The fields the constructors set (the pointers' presence) */
static gchar* shape_defaults(SlideShape* s) {
    gchar* out = g_strdup_printf("%g %g %g %g %g %d %d %d %p %g %g %x %x %g %x %g %g %g %d %x %g %g %g %p %g %g %u %d "
                                 "%g %g %g %g %d %g %d %p",
                                 s->x, s->y, s->w, s->h, s->rotation, s->flip_h, s->flip_v, s->geometry,
                                 (void*)s->path, s->path_w, s->path_h, s->fill, s->fill_end, s->gradient_angle,
                                 s->line, s->line_width, s->fill_opacity, s->line_opacity, s->line_dashed, s->shadow,
                                 s->shadow_dx, s->shadow_dy, s->shadow_opacity, (void*)s->picture, s->picture_tile_w,
                                 s->picture_tile_h, s->paragraphs->len, s->anchor, s->inset_left, s->inset_top,
                                 s->inset_right, s->inset_bottom, s->no_wrap, s->font_scale, s->shrink_to_fit,
                                 (void*)s->table);
    return out;
}

static gchar* para_defaults(SlideParagraph* p) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%u %d %g %g %g %g %g %s %x %g %s %g", p->runs->len, p->align, p->left, p->indent,
                           p->space_before, p->space_after, p->line_spacing, p->bullet ? p->bullet : "-",
                           p->bullet_color, p->bullet_scale, p->bullet_font ? p->bullet_font : "-", p->size);
    for (guint i = 0; i < p->runs->len; i++) {
        SlideRun* r = g_ptr_array_index(p->runs, i);
        g_string_append_printf(s, " [%s|%s %g %d %d %d %d %d %x]", r->text, r->font ? r->font : "-", r->size, r->bold,
                               r->italic, r->underline, r->strike, r->baseline, r->color);
    }
    return g_string_free(s, FALSE);
}

static gchar* table_defaults(SlideTable* t, SlideCell* (*cell)(SlideTable*, guint, guint)) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%u %u %x", t->rows, t->cols, t->border);
    for (guint i = 0; i < MAX(t->cols, 1); i++) g_string_append_printf(s, " w%g", t->col_widths[i]);
    for (guint i = 0; i < MAX(t->rows, 1); i++) g_string_append_printf(s, " h%g", t->row_heights[i]);
    for (guint r = 0; r <= t->rows; r++) {
        for (guint c = 0; c <= t->cols; c++) {
            SlideCell* cl = cell(t, r, c);
            if (cl == NULL) {
                g_string_append(s, " -");
                continue;
            }
            g_string_append_printf(s, " %td:%u/%x/%u/%u/%d/%d", cl - t->cells, cl->paragraphs->len, cl->fill,
                                   cl->col_span, cl->row_span, cl->merged, cl->anchor);
        }
    }
    return g_string_free(s, FALSE);
}

static void test_model(guint round) {
    gdouble w = (gdouble[]){ 0, -3, 1, 800 }[pick(4)], h = (gdouble[]){ 0, -3, 1, 600 }[pick(4)];
    SlideDeck* cd = c_slide_deck_new(w, h);
    SlideDeck* rd = slide_deck_new(w, h);
    same_take("deck", round, g_strdup_printf("%g %g %p %u", cd->width, cd->height, (void*)cd->font, cd->slides->len),
              g_strdup_printf("%g %g %p %u", rd->width, rd->height, (void*)rd->font, rd->slides->len));
    c_slide_deck_free(cd);
    slide_deck_free(rd);
    Slide* cs = c_slide_new();
    Slide* rs = slide_new();
    same_take("slide", round,
              g_strdup_printf("%p %x %x %p %g %g %u %p", (void*)cs->title, cs->background, cs->background_end,
                              (void*)cs->background_picture, cs->background_tile_w, cs->background_tile_h,
                              cs->shapes->len, (void*)cs->notes),
              g_strdup_printf("%p %x %x %p %g %g %u %p", (void*)rs->title, rs->background, rs->background_end,
                              (void*)rs->background_picture, rs->background_tile_w, rs->background_tile_h,
                              rs->shapes->len, (void*)rs->notes));
    c_slide_free(cs);
    slide_free(rs);
    SlideShape* csh = c_slide_shape_new();
    SlideShape* rsh = slide_shape_new();
    same_take("shape", round, shape_defaults(csh), shape_defaults(rsh));
    c_slide_shape_free(csh);
    slide_shape_free(rsh);
    SlideParagraph* cp = c_slide_paragraph_new();
    SlideParagraph* rp = slide_paragraph_new();
    if (pick(2)) cp->size = rp->size = pickd(1, 40);
    static const gchar* texts[] = { NULL, "", "plain", "bad\xff\xc3", "é\xe2\x82" "z" };
    for (gint k = pick(4); k > 0; k--) {
        const gchar* t = texts[pick(G_N_ELEMENTS(texts))];
        gssize len = pick(2) ? -1 : (t != NULL ? (gssize)pick((gint)strlen(t) + 1) : -1);
        c_slide_paragraph_add_run(cp, t, len);
        slide_paragraph_add_run(rp, t, len);
    }
    same_take("paragraph", round, para_defaults(cp), para_defaults(rp));
    c_slide_paragraph_free(cp);
    slide_paragraph_free(rp);
    guint rows = pick(5), cols = pick(5);
    SlideTable* ct = c_slide_table_new(rows, cols);
    SlideTable* rt = slide_table_new(rows, cols);
    same_take("table", round, table_defaults(ct, c_slide_table_cell), table_defaults(rt, slide_table_cell));
    c_slide_table_free(ct);
    slide_table_free(rt);
}

typedef struct {
    SlideDeck* deck;
    Slide* slide;
    gint width;
    const gchar *title, *subtitle;
    guint max_drawn;
    gdouble zoom;
} Drawing;

static gchar* c_pixels(gpointer data) {
    const Drawing* d = data;
    gint w = 0, h = 0, s = 0;
    GBytes* b = c_slide_render_pixels(d->deck, d->slide, d->width, &w, &h, &s);
    return bytes_text(b, w, h, s);
}

static gchar* r_pixels(gpointer data) {
    const Drawing* d = data;
    gint w = 0, h = 0, s = 0;
    GBytes* b = slide_render_pixels(d->deck, d->slide, d->width, &w, &h, &s);
    return bytes_text(b, w, h, s);
}

static gchar* r_png(gpointer data) {
    const Drawing* d = data;
    return bytes_text(slide_render_png(d->deck, d->slide, d->width), 0, 0, 0);
}

static gchar* r_preview(gpointer data) {
    const Drawing* d = data;
    PreviewDoc* doc = slide_deck_preview(d->deck, d->title, d->subtitle, d->max_drawn, d->zoom);
    gchar* t = doc_text(doc);
    preview_doc_free(doc);
    return t;
}

static gchar* c_png(gpointer data) {
    const Drawing* d = data;
    return bytes_text(c_slide_render_png(d->deck, d->slide, d->width), 0, 0, 0);
}

static gchar* c_preview(gpointer data) {
    const Drawing* d = data;
    PreviewDoc* doc = c_slide_deck_preview(d->deck, d->title, d->subtitle, d->max_drawn, d->zoom);
    gchar* t = doc_text(doc);
    preview_doc_free(doc);
    return t;
}

static void test_one(guint round) {
    test_model(round);
    const Model* m = pick(2) ? &c_model : &r_model;
    SlideDeck* deck = random_deck(m);
    for (guint i = 0; i < deck->slides->len; i++) {
        Slide* sl = g_ptr_array_index(deck->slides, i);
        for (guint k = 0; k < sl->shapes->len; k++) {
            SlideShape* s = g_ptr_array_index(sl->shapes, k);
            same_take("text", round, c_slide_shape_text(s), slide_shape_text(s));
        }
    }
    if (deck->slides->len > 0) {
        Drawing d = { deck, g_ptr_array_index(deck->slides, pick((gint)deck->slides->len)),
                      (gint[]){ 0, 16, 50, 120, 333, 5000 }[pick(6)], NULL, NULL, 0, 0 };
        gchar* r = r_pixels(&d);
        same_drawing("pixels", round, c_pixels(&d), r, c_pixels, r_pixels, &d);
        if (pick(8) == 0) {
            d.width = 100;
            gchar* r = r_png(&d);
            same_drawing("png", round, c_png(&d), r, c_png, r_png, &d);
        }
    }
    if (pick(2) == 0) {
        static const gchar* titles[] = { NULL, "", "Deck", "Tëst" };
        const gchar* title = titles[pick(G_N_ELEMENTS(titles))];
        const gchar* subtitle = titles[pick(G_N_ELEMENTS(titles))];
        guint max_drawn = (guint)pick(6);
        gdouble zoom = (gdouble[]){ 0, -1, 0.1, 0.25, 0.5, 5 }[pick(6)];
        Drawing d = { deck, NULL, 0, title, subtitle, max_drawn, zoom };
        gchar* tb = r_preview(&d);
        if (g_getenv("SHOW") != NULL) g_print("---- round %u\n%.400s\n", round, tb);
        same_drawing("preview", round, c_preview(&d), tb, c_preview, r_preview, &d);
    }
    m->deck_free(deck);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    shared_png = random_png();
    for (guint round = 0; round < rounds; round++) test_one(round);
    g_bytes_unref(shared_png);
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks (%" G_GUINT64_FORMAT " unstable: equal when drawn again), %" G_GUINT64_FORMAT
            " differences\n", rounds, checks, unstable, differences);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}
