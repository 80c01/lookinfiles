/* Unit tests of canvas_rough_draw (rust/lookin/src/canvas/canvas_rough_draw.rs):
 * what a shape block draws into an image surface (stroke, fills, colours
 * of the palette, lines and arrows through their points, pencil strokes,
 * the hand-drawn style), the cairo state it leaves, and the handles of a
 * selected line. Run with the display tests (palette from the theme). */
#include "canvas/canvas_rough_draw.h"
#include "theme/palette.h"
#include "display_test.h"

#define SIZE 100

typedef struct {
    cairo_surface_t* surface;
    cairo_t* cr;
} Pic;

static Pic pic_new(void) {
    Pic p;
    p.surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, SIZE, SIZE);
    p.cr = cairo_create(p.surface);
    return p;
}

static void pic_free(Pic* p) {
    cairo_destroy(p->cr);
    cairo_surface_destroy(p->surface);
}

/* Pixel (x, y): alpha and colour (premultiplied, 0..255) */
static guint32 pixel(Pic* p, gint x, gint y) {
    cairo_surface_flush(p->surface);
    const guchar* data = cairo_image_surface_get_data(p->surface);
    return *(const guint32*)(data + y * cairo_image_surface_get_stride(p->surface) + 4 * x);
}

static guint alpha(Pic* p, gint x, gint y) {
    return pixel(p, x, y) >> 24;
}

static gboolean empty(Pic* p) {
    for (gint y = 0; y < SIZE; y++) {
        for (gint x = 0; x < SIZE; x++) {
            if (pixel(p, x, y) != 0) return FALSE;
        }
    }
    return TRUE;
}

static gint painted(Pic* p) {
    gint n = 0;
    for (gint y = 0; y < SIZE; y++) {
        for (gint x = 0; x < SIZE; x++) n += pixel(p, x, y) != 0;
    }
    return n;
}

/* a and b within one step of 255 (cairo's rounding) */
#define assert_near(a, b) g_assert_cmpint(ABS((gint)(a) - (gint)(b)), <=, 1)

/* Expected premultiplied red of colour r at alpha a */
static guint red_of(double r, double a) {
    return (guint)(r * a * 255.0 + 0.5);
}

static CanvasBlock* shape(CanvasDoc* doc, CanvasShapeType type, CanvasFillStyle fill, gboolean rough) {
    CanvasBlock* b = canvas_doc_add_shape(doc, 0, 0, SIZE, SIZE, type);
    b->fill_style = fill;
    b->rough = rough;
    b->stroke_width = 2;
    g_free(b->stroke_color);
    b->stroke_color = g_strdup("fg");
    if (b->points != NULL) g_array_set_size(b->points, 0);
    return b;
}

static void set_points(CanvasBlock* b, const gdouble* xy, guint n) {
    if (b->points == NULL) b->points = g_array_new(FALSE, FALSE, sizeof(CanvasPoint));
    g_array_set_size(b->points, 0);
    for (guint i = 0; i < n; i++) {
        CanvasPoint p = {xy[2 * i], xy[2 * i + 1]};
        g_array_append_val(b->points, p);
    }
}

static void test_nothing(void) {
    if (no_display()) return;
    CanvasDoc* doc = canvas_doc_new();
    Pic p = pic_new();
    CanvasBlock* text = canvas_doc_add_text(doc, 0, 0, SIZE, "text");
    canvas_rough_draw_shape(p.cr, text, SIZE, SIZE);
    CanvasBlock* b = shape(doc, CANVAS_SHAPE_RECT, CANVAS_FILL_SOLID, FALSE);
    canvas_rough_draw_shape(NULL, b, SIZE, SIZE);
    canvas_rough_draw_shape(p.cr, NULL, SIZE, SIZE);
    canvas_rough_draw_line_handles(NULL, b, SIZE, SIZE, 0);
    canvas_rough_draw_line_handles(p.cr, NULL, SIZE, SIZE, 0);
    /* Too small inside its padding of 6 on each side: 14 wide is 2 inside */
    canvas_rough_draw_shape(p.cr, b, 14, SIZE);
    canvas_rough_draw_shape(p.cr, b, SIZE, 14);
    g_assert_true(empty(&p));
    canvas_rough_draw_shape(p.cr, b, 15, SIZE);
    g_assert_false(empty(&p));
    pic_free(&p);
    canvas_doc_free(doc);
}

static void test_rect(void) {
    if (no_display()) return;
    CanvasDoc* doc = canvas_doc_new();
    double r, g, bl;
    palette_rgb(PAL_FG, &r, &g, &bl);
    /* Clean, no fill: a stroke 6 in from the sides, the inside empty */
    Pic p = pic_new();
    CanvasBlock* b = shape(doc, CANVAS_SHAPE_RECT, CANVAS_FILL_NONE, FALSE);
    canvas_rough_draw_shape(p.cr, b, SIZE, SIZE);
    assert_near(alpha(&p, 6, 50), red_of(1.0, 0.95));
    assert_near(alpha(&p, 50, 93), red_of(1.0, 0.95));
    g_assert_cmpuint(alpha(&p, 4, 50), ==, 0);
    g_assert_cmpuint(alpha(&p, 50, 50), ==, 0);
    assert_near((pixel(&p, 6, 50) >> 16) & 0xff, red_of(r, 0.95));
    /* The state left: the stroke width, round caps and joins */
    g_assert_cmpfloat(cairo_get_line_width(p.cr), ==, 2.0);
    g_assert_cmpint(cairo_get_line_cap(p.cr), ==, CAIRO_LINE_CAP_ROUND);
    g_assert_cmpint(cairo_get_line_join(p.cr), ==, CAIRO_LINE_JOIN_ROUND);
    pic_free(&p);
    /* No stroke width: 2; a width of 5 */
    p = pic_new();
    b->stroke_width = 0;
    canvas_rough_draw_shape(p.cr, b, SIZE, SIZE);
    g_assert_cmpfloat(cairo_get_line_width(p.cr), ==, 2.0);
    b->stroke_width = 5;
    canvas_rough_draw_shape(p.cr, b, SIZE, SIZE);
    g_assert_cmpfloat(cairo_get_line_width(p.cr), ==, 5.0);
    pic_free(&p);
    /* Solid fill: the inside at 0.20 */
    p = pic_new();
    b->stroke_width = 2;
    b->fill_style = CANVAS_FILL_SOLID;
    canvas_rough_draw_shape(p.cr, b, SIZE, SIZE);
    assert_near(alpha(&p, 50, 50), red_of(1.0, 0.20));
    pic_free(&p);
    /* Sketch fill: lines 8 apart at 0.45, some of the inside left empty */
    p = pic_new();
    b->fill_style = CANVAS_FILL_SKETCH;
    canvas_rough_draw_shape(p.cr, b, SIZE, SIZE);
    gint drawn = 0, blank = 0;
    for (gint x = 20; x < 80; x++) {
        if (alpha(&p, x, 50) != 0) drawn++;
        else blank++;
    }
    g_assert_cmpint(drawn, >, 5);
    g_assert_cmpint(blank, >, 20);
    /* Every 8 pixels along a row, the same */
    for (gint x = 20; x < 72; x++) g_assert_cmpuint(alpha(&p, x, 50), ==, alpha(&p, x + 8, 50));
    pic_free(&p);
    canvas_doc_free(doc);
}

static void test_colors(void) {
    if (no_display()) return;
    static const struct {
        const gchar* name;
        PaletteRole role;
    } CASES[] = {
        {"accent", PAL_ACCENT},    {"@accent", PAL_ACCENT},   {"danger", PAL_ERROR},
        {"error", PAL_ERROR},      {"warning", PAL_WARNING},  {"success", PAL_SUCCESS},
        {"muted", PAL_FG_SUBTLE},  {"@fg_subtle", PAL_FG_SUBTLE}, {"bogus", PAL_FG},
        {"", PAL_FG},              {NULL, PAL_FG},
    };
    CanvasDoc* doc = canvas_doc_new();
    CanvasBlock* b = shape(doc, CANVAS_SHAPE_RECT, CANVAS_FILL_NONE, FALSE);
    for (guint i = 0; i < G_N_ELEMENTS(CASES); i++) {
        g_free(b->stroke_color);
        b->stroke_color = g_strdup(CASES[i].name);
        Pic p = pic_new();
        canvas_rough_draw_shape(p.cr, b, SIZE, SIZE);
        double r, g, bl, sr, sg, sb, sa;
        palette_rgb(CASES[i].role, &r, &g, &bl);
        cairo_pattern_get_rgba(cairo_get_source(p.cr), &sr, &sg, &sb, &sa);
        g_assert_cmpfloat_with_epsilon(sr, r, 1e-9);
        g_assert_cmpfloat_with_epsilon(sg, g, 1e-9);
        g_assert_cmpfloat_with_epsilon(sb, bl, 1e-9);
        g_assert_cmpfloat_with_epsilon(sa, 0.95, 1e-9);
        pic_free(&p);
    }
    canvas_doc_free(doc);
}

static void test_shapes(void) {
    if (no_display()) return;
    CanvasDoc* doc = canvas_doc_new();
    /* Ellipse: through the middles of the sides, not the corners */
    Pic p = pic_new();
    CanvasBlock* b = shape(doc, CANVAS_SHAPE_ELLIPSE, CANVAS_FILL_NONE, FALSE);
    canvas_rough_draw_shape(p.cr, b, SIZE, SIZE);
    g_assert_cmpuint(alpha(&p, 50, 6), >, 100);
    g_assert_cmpuint(alpha(&p, 6, 50), >, 100);
    g_assert_cmpuint(alpha(&p, 8, 8), ==, 0);
    /* Its scale undone */
    cairo_matrix_t m;
    cairo_get_matrix(p.cr, &m);
    g_assert_cmpfloat(m.xx, ==, 1.0);
    g_assert_cmpfloat(m.x0, ==, 0.0);
    pic_free(&p);
    /* On a moved context: moved back as it was */
    p = pic_new();
    cairo_translate(p.cr, 10, 5);
    canvas_rough_draw_shape(p.cr, b, SIZE - 10, SIZE - 5);
    cairo_get_matrix(p.cr, &m);
    g_assert_cmpfloat(m.x0, ==, 10.0);
    g_assert_cmpfloat(m.y0, ==, 5.0);
    g_assert_cmpfloat(m.yy, ==, 1.0);
    b->rough = TRUE;
    canvas_rough_draw_shape(p.cr, b, SIZE - 10, SIZE - 5);
    cairo_get_matrix(p.cr, &m);
    g_assert_cmpfloat(m.x0, ==, 10.0);
    g_assert_cmpfloat(m.xx, ==, 1.0);
    b->rough = FALSE;
    pic_free(&p);
    /* Diamond: closed (its last side drawn up to the top) */
    p = pic_new();
    b = shape(doc, CANVAS_SHAPE_DIAMOND, CANVAS_FILL_NONE, FALSE);
    canvas_rough_draw_shape(p.cr, b, SIZE, SIZE);
    g_assert_cmpuint(alpha(&p, 28, 28), >, 100);
    g_assert_cmpuint(alpha(&p, 72, 72), >, 100);
    g_assert_cmpuint(alpha(&p, 50, 50), ==, 0);
    pic_free(&p);
    /* Line without points: the diagonal of the block; an arrow, its head */
    Pic line = pic_new(), arrow = pic_new();
    b = shape(doc, CANVAS_SHAPE_LINE, CANVAS_FILL_NONE, FALSE);
    canvas_rough_draw_shape(line.cr, b, SIZE, SIZE);
    b->shape_type = CANVAS_SHAPE_ARROW;
    canvas_rough_draw_shape(arrow.cr, b, SIZE, SIZE);
    g_assert_cmpuint(alpha(&line, 50, 50), >, 100);
    g_assert_cmpuint(alpha(&arrow, 50, 50), >, 100);
    g_assert_cmpint(painted(&arrow), >, painted(&line) + 20);
    pic_free(&line);
    pic_free(&arrow);
    /* Rough: not the clean drawing */
    Pic clean = pic_new(), rough = pic_new();
    b = shape(doc, CANVAS_SHAPE_RECT, CANVAS_FILL_NONE, FALSE);
    canvas_rough_draw_shape(clean.cr, b, SIZE, SIZE);
    b->rough = TRUE;
    canvas_rough_draw_shape(rough.cr, b, SIZE, SIZE);
    cairo_surface_flush(clean.surface);
    cairo_surface_flush(rough.surface);
    g_assert_true(memcmp(cairo_image_surface_get_data(clean.surface), cairo_image_surface_get_data(rough.surface),
                         (gsize)cairo_image_surface_get_stride(clean.surface) * SIZE) != 0);
    pic_free(&clean);
    pic_free(&rough);
    canvas_doc_free(doc);
}

static void test_points(void) {
    if (no_display()) return;
    CanvasDoc* doc = canvas_doc_new();
    /* Two points on a row: a level line through the middle, 16 in from the
     * sides (the box of the points fills the block) */
    static const gdouble FLAT[] = {0, 10, 10, 10};
    Pic p = pic_new();
    CanvasBlock* b = shape(doc, CANVAS_SHAPE_LINE, CANVAS_FILL_NONE, FALSE);
    set_points(b, FLAT, 2);
    canvas_rough_draw_shape(p.cr, b, SIZE, SIZE);
    g_assert_cmpuint(alpha(&p, 20, 50), >, 100);
    g_assert_cmpuint(alpha(&p, 82, 50), >, 100);
    g_assert_cmpuint(alpha(&p, 12, 50), ==, 0);
    g_assert_cmpuint(alpha(&p, 50, 45), ==, 0);
    g_assert_cmpuint(alpha(&p, 8, 8), ==, 0); /* not the diagonal */
    pic_free(&p);
    /* One point: the diagonal */
    p = pic_new();
    set_points(b, FLAT, 1);
    canvas_rough_draw_shape(p.cr, b, SIZE, SIZE);
    g_assert_cmpuint(alpha(&p, 8, 8), >, 100);
    pic_free(&p);
    /* The arrow's head at the end of the line, 12 long (6 times the width,
     * 10 at least, 24 at most), 0.85 half-turn back from it */
    p = pic_new();
    set_points(b, FLAT, 2);
    b->shape_type = CANVAS_SHAPE_ARROW;
    canvas_rough_draw_shape(p.cr, b, SIZE, SIZE);
    double a = G_PI * 0.85;
    gint hx = (gint)(84 + 9 * cos(a)), hy1 = (gint)(50 + 9 * sin(a)), hy2 = (gint)(50 - 9 * sin(a));
    g_assert_cmpuint(alpha(&p, hx, hy1), >, 60);
    g_assert_cmpuint(alpha(&p, hx, hy2), >, 60);
    g_assert_cmpuint(alpha(&p, (gint)(84 + 16 * cos(a)), (gint)(50 - 16 * sin(a))), ==, 0);
    pic_free(&p);
    p = pic_new();
    b->stroke_width = 8; /* 48: 24 */
    canvas_rough_draw_shape(p.cr, b, SIZE, SIZE);
    g_assert_cmpuint(alpha(&p, (gint)(84 + 22 * cos(a)), (gint)(50 + 22 * sin(a))), >, 60);
    g_assert_cmpuint(alpha(&p, (gint)(84 + 29 * cos(a)), (gint)(50 + 29 * sin(a))), ==, 0);
    pic_free(&p);
    p = pic_new();
    b->stroke_width = 4; /* 24: 24 */
    canvas_rough_draw_shape(p.cr, b, SIZE, SIZE);
    g_assert_cmpuint(alpha(&p, (gint)lround(84 + 23.5 * cos(a)), (gint)lround(50 + 23.5 * sin(a))), >, 60);
    g_assert_cmpuint(alpha(&p, (gint)lround(84 + 28 * cos(a)), (gint)lround(50 + 28 * sin(a))), ==, 0);
    pic_free(&p);
    b->stroke_width = 2;
    /* Pencil stroke: from its first point to its last, through the middles */
    static const gdouble PENCIL[] = {0, 0, 10, 0, 10, 10};
    p = pic_new();
    b->shape_type = CANVAS_SHAPE_FREEHAND;
    set_points(b, PENCIL, 3);
    canvas_rough_draw_shape(p.cr, b, SIZE, SIZE);
    g_assert_cmpuint(alpha(&p, 17, 16), >, 100);
    g_assert_cmpuint(alpha(&p, 83, 80), >, 100); /* the last segment, to the end */
    g_assert_cmpuint(alpha(&p, 50, 16), >, 100);
    g_assert_cmpuint(alpha(&p, 16, 83), ==, 0);
    pic_free(&p);
    canvas_doc_free(doc);
}

static void test_handles(void) {
    if (no_display()) return;
    CanvasDoc* doc = canvas_doc_new();
    double fr, fg, fb, br, bg, bb;
    palette_rgb(PAL_FOCUS_RING, &fr, &fg, &fb);
    palette_rgb(PAL_BG_VIEW, &br, &bg, &bb);
    static const gdouble FLAT[] = {0, 10, 10, 10};
    CanvasBlock* b = shape(doc, CANVAS_SHAPE_LINE, CANVAS_FILL_NONE, FALSE);
    /* Fewer than two points: none */
    Pic p = pic_new();
    set_points(b, FLAT, 1);
    canvas_rough_draw_line_handles(p.cr, b, SIZE, SIZE, 0);
    g_assert_true(empty(&p));
    pic_free(&p);
    /* A dot on each point (the active one filled with the focus colour, the
     * other with the background), a fainter one in the middle */
    p = pic_new();
    set_points(b, FLAT, 2);
    canvas_rough_draw_line_handles(p.cr, b, SIZE, SIZE, 1);
    g_assert_cmpuint(alpha(&p, 16, 50), ==, 255);
    assert_near((pixel(&p, 16, 50) >> 16) & 0xff, red_of(br, 1.0));
    assert_near((pixel(&p, 84, 50) >> 16) & 0xff, red_of(fr, 1.0));
    assert_near(alpha(&p, 50, 50), red_of(1.0, 0.45));
    g_assert_cmpfloat(cairo_get_line_width(p.cr), ==, 1.5);
    pic_free(&p);
    /* None active; a short segment (under 32): no middle dot */
    p = pic_new();
    canvas_rough_draw_line_handles(p.cr, b, 60, SIZE, -1);
    assert_near((pixel(&p, 16, 50) >> 16) & 0xff, red_of(br, 1.0));
    assert_near((pixel(&p, 44, 50) >> 16) & 0xff, red_of(br, 1.0));
    g_assert_cmpuint(alpha(&p, 30, 50), ==, 0);
    pic_free(&p);
    canvas_doc_free(doc);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_rough_draw/nothing", test_nothing);
    g_test_add_func("/canvas_rough_draw/rect", test_rect);
    g_test_add_func("/canvas_rough_draw/colors", test_colors);
    g_test_add_func("/canvas_rough_draw/shapes", test_shapes);
    g_test_add_func("/canvas_rough_draw/points", test_points);
    g_test_add_func("/canvas_rough_draw/handles", test_handles);
    return g_test_run();
}
