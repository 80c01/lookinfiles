/* Differential test of canvas_export (tools/rust_difftest.sh
 * src/canvas/canvas_export.c), on the frame of gtk_side.h.
 *
 * Each round: a window with a page surface (a GtkFixed) and blocks added by
 * canvas_item_add() at random places (shapes of every type, some turned,
 * text boxes, tables; none at all now and then; a widget that is not a
 * block on the surface too), shown (waited for until active) or not. Random
 * steps: the page exported as PNG or SVG to a file of the side's folder, or
 * to a path that cannot be written (an error back, or NULL for the error);
 * a block moved or turned. Compared after each step: the result, the error
 * (domain, code, message), the bytes written (PNG: size and the file's
 * checksum; SVG: its size, checksum and header lines); every message
 * logged. The text cursor does not blink, nothing is animated.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_export.h"
#include "canvas/canvas_item.h"
#include "gtk_side.h"

gboolean c_canvas_export_picture(GtkWidget* surface, const gchar* path, gboolean svg, GError** error);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static void png_state(GString* s, const gchar* path) {
    cairo_surface_t* img = cairo_image_surface_create_from_png(path);
    if (cairo_surface_status(img) != CAIRO_STATUS_SUCCESS) {
        g_string_append_printf(s, " png: %s", cairo_status_to_string(cairo_surface_status(img)));
        cairo_surface_destroy(img);
        return;
    }
    gint w = cairo_image_surface_get_width(img), h = cairo_image_surface_get_height(img);
    cairo_surface_destroy(img);
    /* The checksum of the file: the unused byte of the pixels of an opaque
     * picture read back is not set */
    gchar* data = NULL;
    gsize len = 0;
    g_file_get_contents(path, &data, &len, NULL);
    gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, (const guchar*)data, len);
    g_string_append_printf(s, " png %dx%d %s", w, h, sum);
    g_free(sum);
    g_free(data);
}

static void svg_state(GString* s, const gchar* path) {
    gchar* data = NULL;
    gsize len = 0;
    if (!g_file_get_contents(path, &data, &len, NULL)) {
        g_string_append(s, " svg: none");
        return;
    }
    /* The header: up to the first drawing */
    gchar** lines = g_strsplit(data, "\n", 4);
    gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, (const guchar*)data, len);
    g_string_append_printf(s, " svg %s, %" G_GSIZE_FORMAT " bytes %s", len > 0 ? "written" : "empty", len, sum);
    g_free(sum);
    for (gint i = 0; lines[i] != NULL && i < 3; i++) {
        gchar* esc = g_strescape(lines[i], NULL);
        g_string_append_printf(s, " [%s]", esc);
        g_free(esc);
    }
    g_strfreev(lines);
    g_free(data);
}

static void run(guint rounds) {
    gchar* dir = g_strdup_printf("%s/export-%d", gtk_side_dir, gtk_side_me);
    g_mkdir_with_parents(dir, 0755);
    /* A text cursor or a focus ring drawn the same by the time of an
     * export: no blinking, no transitions */
    g_object_set(gtk_settings_get_default(), "gtk-cursor-blink", FALSE, "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        GtkWidget* win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 500 + gtk_side_pick(200), 400 + gtk_side_pick(200));
        GtkWidget* fixed = gtk_fixed_new();
        gtk_window_set_child(GTK_WINDOW(win), fixed);
        CanvasDoc* doc = canvas_doc_new();
        gint n = gtk_side_pick(6) == 0 ? 0 : 1 + gtk_side_pick(5);
        CanvasItem* items[6];
        for (gint k = 0; k < n; k++) {
            gint x = gtk_side_pick(450), y = gtk_side_pick(350);
            CanvasBlock* b;
            gint kind = gtk_side_pick(6);
            if (kind == 0) {
                b = canvas_doc_add_text(doc, x, y, 60 + gtk_side_pick(150), "Some text");
            } else if (kind == 1) {
                b = canvas_doc_add_table(doc, x, y, 2, 2);
            } else {
                b = canvas_doc_add_shape(doc, x, y, 16 + gtk_side_pick(150), 16 + gtk_side_pick(120),
                                         (CanvasShapeType)gtk_side_pick(4));
                if (gtk_side_pick(2)) b->angle = gtk_side_pick(360);
                b->rough = FALSE;
                b->fill_style = (CanvasFillStyle)gtk_side_pick(2);
            }
            items[k] = canvas_item_add(NULL, fixed, NULL, b, NULL, TRUE);
        }
        if (gtk_side_pick(4) == 0) gtk_fixed_put(GTK_FIXED(fixed), gtk_label_new("not a block"), 10, 10);
        gboolean shown = gtk_side_pick(8) != 0;
        if (shown) {
            gtk_window_present(GTK_WINDOW(win));
            gtk_side_wait(win, 100);
            /* (a text box focused, its cursor drawn, once the window is active) */
            for (gint t = 0; t < 100 && !gtk_window_is_active(GTK_WINDOW(win)); t++) gtk_side_wait(win, 20);
            gtk_side_wait(win, 40);
        }
        GString* s = g_string_new(NULL);
        gint steps = 2 + gtk_side_pick(5);
        for (gint i = 0; i < steps; i++) {
            if (n > 0 && gtk_side_pick(3) == 0) {
                CanvasItem* it = items[gtk_side_pick(n)];
                it->x = gtk_side_pick(450);
                it->y = gtk_side_pick(350);
                if (gtk_side_pick(2)) it->angle = gtk_side_pick(360);
                canvas_item_place(it);
                g_string_append_printf(s, "moved to %d,%d angle %.1f; ", it->x, it->y, it->angle);
                if (shown) gtk_side_wait(win, 40);
            }
            gboolean svg = gtk_side_pick(2);
            gint where = gtk_side_pick(6);
            gchar* path = where == 0 ? g_strdup("/nonexistent/folder/page.png")
                                     : g_strdup_printf("%s/page-%u-%d.%s", dir, round, i, svg ? "svg" : "png");
            GError* error = NULL;
            gboolean null_error = gtk_side_pick(8) == 0;
            gboolean ok = CALL(canvas_export_picture)(fixed, path, svg, null_error ? NULL : &error);
            g_string_append_printf(s, "export %s %s: %d", svg ? "svg" : "png", where == 0 ? "bad path" : "file", ok);
            if (error != NULL) {
                g_string_append_printf(s, " error %s %d [%s]", g_quark_to_string(error->domain), error->code,
                                       error->message);
                g_error_free(error);
            }
            if (g_file_test(path, G_FILE_TEST_EXISTS)) {
                if (svg) {
                    svg_state(s, path);
                } else {
                    png_state(s, path);
                }
                g_remove(path);
            }
            g_free(path);
            gchar* label = g_strdup_printf("round %u step %d", round, i);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 20);
        canvas_doc_free(doc);
    }
    g_free(dir);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_export", run);
}
