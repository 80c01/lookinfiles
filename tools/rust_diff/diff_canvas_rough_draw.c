/* Differential test of canvas_rough_draw (tools/rust_difftest.sh
 * src/canvas/canvas_rough_draw.c), on the frame of gtk_side.h.
 *
 * Each round: a few blocks drawn into an image surface, each a random shape
 * block (any shape type, arrows often, one out of range too; fill none, solid, sketch or
 * out of range; stroke width -1..5; rough or clean; a stroke colour of the
 * palette, an alias, "@"-prefixed, unknown, empty or NULL; for lines,
 * arrows and freehand: no points, one, or up to 7 at random, duplicates
 * too; a size of the block from negative to 300, 14 or 15 at times) or now and then a text
 * block; its line handles drawn too with an active point from -1 past the
 * end; the surface scaled and moved at times. Compared after each block:
 * a checksum of the pixels, the cairo status, the source colour, line
 * width, cap, join, dash count, matrix and current point left after the call (a
 * missing cairo_restore() shows); NULL cairo and NULL blocks too.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_doc.h"
#include "canvas/canvas_rough_draw.h"
#include "gtk_side.h"

void c_canvas_rough_draw_shape(cairo_t* cr, const CanvasBlock* b, gint width, gint height);
void c_canvas_rough_draw_line_handles(cairo_t* cr, const CanvasBlock* b, gint width, gint height, gint active);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define SIZE 340

static const gchar* const COLORS[] = {"fg",      "@accent", "accent", "danger",     "error", "warning", "success",
                                      "muted",   "bogus",   "",       "@fg_subtle", "focus_ring", "@",  NULL};

static void cairo_state(GString* s, cairo_t* cr, cairo_surface_t* surface) {
    cairo_surface_flush(surface);
    gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, cairo_image_surface_get_data(surface),
                                             (gsize)cairo_image_surface_get_stride(surface) * SIZE);
    double r = 0, g = 0, b = 0, a = 0;
    cairo_pattern_get_rgba(cairo_get_source(cr), &r, &g, &b, &a);
    cairo_matrix_t m;
    cairo_get_matrix(cr, &m);
    double px = 0, py = 0;
    gboolean has_point = cairo_has_current_point(cr);
    if (has_point) cairo_get_current_point(cr, &px, &py);
    g_string_append_printf(s, " pixels %s status %d source %.4f,%.4f,%.4f,%.4f width %.4f cap %d join %d dashes %d"
                              " matrix %.3f,%.3f,%.3f,%.3f,%.3f,%.3f point %d %.3f,%.3f",
                           sum, cairo_status(cr), r, g, b, a, cairo_get_line_width(cr), cairo_get_line_cap(cr),
                           cairo_get_line_join(cr), cairo_get_dash_count(cr),
                           m.xx, m.yx, m.xy, m.yy, m.x0, m.y0, has_point, px, py);
    g_free(sum);
}

static gdouble coord(void) {
    return (gdouble)(gtk_side_pick(4000) - 500) / 10.0;
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        cairo_surface_t* surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, SIZE, SIZE);
        cairo_t* cr = cairo_create(surface);
        cairo_set_source_rgb(cr, 0.5, 0.25, 0.125);
        cairo_set_line_width(cr, 3.0);
        CanvasDoc* doc = canvas_doc_new();
        GString* s = g_string_new(NULL);
        gint n = 2 + gtk_side_pick(6);
        for (gint i = 0; i < n; i++) {
            gint w = gtk_side_pick(320) - 20, h = gtk_side_pick(320) - 20;
            if (gtk_side_pick(8) == 0) w = 0;
            /* Room of 2 or 3 inside the pad of 6 */
            if (gtk_side_pick(10) == 0) w = 14 + gtk_side_pick(2);
            if (gtk_side_pick(10) == 0) h = 14 + gtk_side_pick(2);
            CanvasBlock* b;
            if (gtk_side_pick(10) == 0) {
                b = canvas_doc_add_text(doc, 0, 0, w, "text");
            } else {
                gint type = gtk_side_pick(3) == 0 ? CANVAS_SHAPE_ARROW : gtk_side_pick(8);
                b = canvas_doc_add_shape(doc, 0, 0, w, h, (CanvasShapeType)type);
                b->fill_style = (CanvasFillStyle)gtk_side_pick(4);
                b->stroke_width = gtk_side_pick(7) - 1;
                b->rough = gtk_side_pick(2);
                g_free(b->stroke_color);
                b->stroke_color = g_strdup(GTK_SIDE_SOME(COLORS));
                if (gtk_side_pick(5) != 0) {
                    if (b->points != NULL) g_array_unref(b->points);
                    b->points = NULL;
                    if (gtk_side_pick(6) != 0) {
                        b->points = g_array_new(FALSE, FALSE, sizeof(CanvasPoint));
                        gint np = gtk_side_pick(8);
                        for (gint k = 0; k < np; k++) {
                            CanvasPoint pt = {coord(), coord()};
                            if (k > 0 && gtk_side_pick(6) == 0) pt = g_array_index(b->points, CanvasPoint, k - 1);
                            g_array_append_val(b->points, pt);
                        }
                    }
                }
            }
            g_string_append_printf(s, "block %d: kind %d type %d fill %d stroke %d rough %d color %s points %d size %dx%d",
                                   i, b->kind, b->shape_type, b->fill_style, b->stroke_width, b->rough,
                                   b->stroke_color != NULL ? b->stroke_color : "(null)",
                                   b->points != NULL ? (gint)b->points->len : -1, w, h);
            /* Now and then moved or scaled first */
            cairo_save(cr);
            if (gtk_side_pick(3) == 0) cairo_translate(cr, gtk_side_pick(40), gtk_side_pick(40));
            if (gtk_side_pick(4) == 0) cairo_scale(cr, 0.5 + gtk_side_pick(4) * 0.25, 0.5 + gtk_side_pick(4) * 0.25);
            if (gtk_side_pick(4) == 0) cairo_move_to(cr, 3, 4);
            CALL(canvas_rough_draw_shape)(cr, b, w, h);
            g_string_append(s, "\n shape");
            cairo_state(s, cr, surface);
            if (gtk_side_pick(2)) {
                gint active = gtk_side_pick(10) - 1;
                CALL(canvas_rough_draw_line_handles)(cr, b, w, h, active);
                g_string_append_printf(s, "\n handles %d", active);
                cairo_state(s, cr, surface);
            }
            cairo_restore(cr);
            gchar* label = g_strdup_printf("round %u block %d", round, i);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        /* NULL cairo, NULL block */
        CanvasBlock* any = g_ptr_array_index(doc->blocks, 0);
        CALL(canvas_rough_draw_shape)(NULL, any, 10, 10);
        CALL(canvas_rough_draw_shape)(cr, NULL, 10, 10);
        CALL(canvas_rough_draw_line_handles)(NULL, any, 10, 10, 0);
        CALL(canvas_rough_draw_line_handles)(cr, NULL, 10, 10, 0);
        g_string_append(s, "nulls");
        cairo_state(s, cr, surface);
        gchar* label = g_strdup_printf("round %u nulls", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_free(s, TRUE);
        canvas_doc_free(doc);
        cairo_destroy(cr);
        cairo_surface_destroy(surface);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_rough_draw", run);
}
