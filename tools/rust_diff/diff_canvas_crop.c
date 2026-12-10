/* Differential test of canvas_crop (tools/rust_difftest.sh
 * src/canvas/canvas_crop.c), on the frame of gtk_side.h (each side in a
 * process and an X server of its own; the pointer through XTest with
 * xdotool).
 *
 * Each round: a PNG picture of random size (narrow ones often; with alpha
 * or not, random pixels) and a window of random size with the dialog overlay of
 * widgets/dialog.h. Random steps:
 * - canvas_draw_cropped_image() into an image surface: the picture, a
 *   missing file, NULL; NULL cairo; crops from -0.5 to 1.5; destination
 *   sizes from -5 up, 0 and 1 often (the pixels compared);
 * - the Crop dialog shown (on the window or NULL, for the picture, a
 *   missing file or NULL, a start rectangle valid or not, to the edge or
 *   a hair past it; the callbacks
 *   logging, a destroy notify or NULL), then in it: the pointer moved over
 *   the picture (a corner of the picture, a point in it, outside it), a
 *   drag from such a point by a random offset (in a few moves), Reset,
 *   Cancel, Apply, OK or another response, or Escape; the window resized
 *   (a few pixels taller or shorter, or to another size).
 * Compared after each step: the dialog's widget tree (title, size label,
 * buttons, the area's size and cursor), what its area draws (the pixels),
 * the callbacks logged with the rectangle, the destroy notifies; every
 * message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_crop.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

#include <gdk-pixbuf/gdk-pixbuf.h>

void c_canvas_draw_cropped_image(cairo_t* cr, const gchar* full_path, double crop_x, double crop_y, double crop_w,
                                 double crop_h, int dest_w, int dest_h);
void c_canvas_crop_dialog_show(GtkWindow* parent_window, const gchar* full_path, double x, double y, double w,
                               double h, CanvasCropCallback on_done, gpointer user_data, GDestroyNotify destroy);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* log_s;

static void on_done(double x, double y, double w, double h, gpointer data) {
    g_string_append_printf(log_s, " done(%.6f, %.6f, %.6f, %.6f, %d)", x, y, w, h, GPOINTER_TO_INT(data));
}

static void on_destroy(gpointer data) {
    g_string_append_printf(log_s, " destroy(%d)", GPOINTER_TO_INT(data));
}

typedef struct {
    GtkWidget* win;
    gchar* path;
    gchar* missing;
    gint pw, ph;
} World;

/* A picture of random pixels */
static void make_picture(World* w) {
    w->pw = gtk_side_pick(3) == 0 ? 3 + gtk_side_pick(10) : 5 + gtk_side_pick(400);
    w->ph = 5 + gtk_side_pick(300);
    gboolean alpha = gtk_side_pick(2);
    GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, alpha, 8, w->pw, w->ph);
    guchar* px = gdk_pixbuf_get_pixels(pb);
    gint stride = gdk_pixbuf_get_rowstride(pb), n = gdk_pixbuf_get_n_channels(pb);
    guint32 seed = (guint32)gtk_side_pick(1 << 30);
    for (gint y = 0; y < w->ph; y++) {
        for (gint x = 0; x < w->pw; x++) {
            seed = seed * 1103515245u + 12345u;
            guchar* p = px + y * stride + x * n;
            p[0] = (guchar)(x * 255 / w->pw);
            p[1] = (guchar)(y * 255 / w->ph);
            p[2] = (guchar)(seed >> 24);
            if (alpha) p[3] = (guchar)(128 + ((seed >> 16) & 127));
        }
    }
    gdk_pixbuf_save(pb, w->path, "png", NULL, NULL);
    g_object_unref(pb);
}

static AppDialog* the_dialog(World* w) {
    GtkWidget* d = widget_dump_nth(w->win, APP_TYPE_DIALOG, 0);
    return d != NULL ? APP_DIALOG(d) : NULL;
}

static GtkWidget* the_area(World* w) {
    return widget_dump_nth(w->win, GTK_TYPE_DRAWING_AREA, 0);
}

static gchar* state_text(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    AppDialog* d = the_dialog(w);
    if (d != NULL) {
        gchar* dump = widget_dump(GTK_WIDGET(d));
        g_string_append(s, dump);
        g_free(dump);
    } else {
        g_string_append(s, "no dialog\n");
    }
    return g_string_free(s, FALSE);
}

/* A point of the area: a corner of the picture shown, a point in it, or
 * anywhere (outside it too) */
static gboolean area_point(World* w, GtkWidget* area, gint* wx, gint* wy) {
    gint aw = gtk_widget_get_width(area), ah = gtk_widget_get_height(area);
    if (aw <= 2 || ah <= 2) return FALSE;
    gdouble sw = MAX(1.0, aw - 28.0), sh = MAX(1.0, ah - 28.0);
    gdouble scale = MIN(sw / w->pw, sh / w->ph);
    gdouble ox = (aw - w->pw * scale) / 2.0, oy = (ah - w->ph * scale) / 2.0;
    gdouble x, y;
    gint k = gtk_side_pick(3);
    if (k == 0) {
        gint c = gtk_side_pick(4);
        x = ox + ((c == 1 || c == 2) ? w->pw * scale : 0) + gtk_side_pick(17) - 8;
        y = oy + ((c >= 2) ? w->ph * scale : 0) + gtk_side_pick(17) - 8;
    } else if (k == 1) {
        x = ox + g_rand_double(gtk_side_rnd) * w->pw * scale;
        y = oy + g_rand_double(gtk_side_rnd) * w->ph * scale;
    } else {
        x = 1 + g_rand_double(gtk_side_rnd) * (aw - 2);
        y = 1 + g_rand_double(gtk_side_rnd) * (ah - 2);
    }
    x = CLAMP(x, 1, aw - 2);
    y = CLAMP(y, 1, ah - 2);
    return gtk_side_window_point(area, x, y, wx, wy);
}

static void xdo(World* w, const gchar* cmd, gint wx, gint wy) {
    wx = MAX(wx, 0);
    wy = MAX(wy, 0);
    gchar* sx = g_strdup_printf("%d", wx);
    gchar* sy = g_strdup_printf("%d", wy);
    if (g_strcmp0(cmd, "mousemove") == 0) {
        const gchar* args[] = {"mousemove", "--window", "%w", sx, sy, NULL};
        gtk_side_xdotool(w->win, args);
    } else {
        const gchar* args[] = {cmd, "1", NULL};
        gtk_side_xdotool(w->win, args);
    }
    g_free(sx);
    g_free(sy);
    gtk_side_wait(w->win, 30);
}

static void cropped(World* w, GString* s) {
    cairo_surface_t* surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, 200, 200);
    cairo_t* cr = cairo_create(surface);
    gint which = gtk_side_pick(6);
    const gchar* path = which == 0 ? NULL : which == 1 ? w->missing : w->path;
    gdouble v[4];
    for (gint i = 0; i < 4; i++) {
        v[i] = gtk_side_pick(4) == 0 ? (gdouble)(gtk_side_pick(5)) / 4.0 : g_rand_double_range(gtk_side_rnd, -0.5, 1.5);
    }
    gint dw = gtk_side_pick(200) - 5, dh = gtk_side_pick(200) - 5;
    /* Often 0 or 1 */
    if (gtk_side_pick(5) == 0) dw = gtk_side_pick(2);
    if (gtk_side_pick(5) == 0) dh = gtk_side_pick(2);
    gboolean null_cr = gtk_side_pick(12) == 0;
    g_string_append_printf(s, "cropped %s %.4f,%.4f,%.4f,%.4f to %dx%d%s", which == 0 ? "NULL" : which == 1 ? "missing" : "picture",
                           v[0], v[1], v[2], v[3], dw, dh, null_cr ? " (NULL cairo)" : "");
    CALL(canvas_draw_cropped_image)(null_cr ? NULL : cr, path, v[0], v[1], v[2], v[3], dw, dh);
    cairo_surface_flush(surface);
    gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, cairo_image_surface_get_data(surface),
                                             (gsize)cairo_image_surface_get_stride(surface) * 200);
    g_string_append_printf(s, " pixels %s status %d", sum, cairo_status(cr));
    g_free(sum);
    cairo_destroy(cr);
    cairo_surface_destroy(surface);
}

static void run(guint rounds) {
    log_s = g_string_new(NULL);
    gint made = 0;
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        /* Each side its own files: both sides run at once in DIFF_DIR */
        gchar* side = g_strdup_printf("crop-test-%d.png", gtk_side_me);
        w.path = g_build_filename(gtk_side_dir, side, NULL);
        g_free(side);
        w.missing = g_build_filename(gtk_side_dir, "no-such-picture.png", NULL);
        make_picture(&w);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 300 + gtk_side_pick(700), 250 + gtk_side_pick(500));
        gtk_window_set_child(GTK_WINDOW(w.win), app_dialog_window_overlay_new(gtk_label_new("page")));
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state_text, &w);
        gtk_side_wait(w.win, 100);
        GString* s = g_string_new(NULL);
        gboolean down = FALSE;
        gint steps = 4 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            AppDialog* d = the_dialog(&w);
            GtkWidget* area = the_area(&w);
            gint what = gtk_side_pick(d != NULL ? 13 : 4);
            g_string_append_printf(s, "step %d: ", what);
            if (down && what != 6) {
                /* A drag left pressed ends first */
                gint wx = 0, wy = 0;
                xdo(&w, "mouseup", wx, wy);
                down = FALSE;
                g_string_append(s, "(released) ");
            }
            switch (what) {
            case 0:
                cropped(&w, s);
                break;
            case 1:
            case 2:
            case 3: {
                gint which = gtk_side_pick(6);
                const gchar* path = which == 0 ? NULL : which == 1 ? w.missing : w.path;
                gboolean parent = gtk_side_pick(8) != 0;
                gdouble v[4];
                for (gint k = 0; k < 4; k++) {
                    v[k] = gtk_side_pick(3) == 0 ? g_rand_double_range(gtk_side_rnd, -0.3, 1.3)
                                                 : g_rand_double_range(gtk_side_rnd, 0.0, 0.5);
                }
                /* Right to the edge, or past it by less than 0.0001 */
                for (gint k = 0; k < 2; k++) {
                    if (gtk_side_pick(4) == 0) v[k + 2] = 1.0 - v[k] + gtk_side_pick(3) * 0.00004;
                }
                gboolean notify = gtk_side_pick(4) != 0;
                gboolean destroy = gtk_side_pick(4) != 0;
                made++;
                g_string_append_printf(s, "show %d on %s, %s, %.4f,%.4f,%.4f,%.4f%s%s", made,
                                       parent ? "window" : "NULL",
                                       which == 0 ? "NULL" : which == 1 ? "missing" : "picture", v[0], v[1], v[2],
                                       v[3], notify ? "" : " no callback", destroy ? "" : " no destroy");
                CALL(canvas_crop_dialog_show)(parent ? GTK_WINDOW(w.win) : NULL, path, v[0], v[1], v[2], v[3],
                                              notify ? on_done : NULL, GINT_TO_POINTER(made),
                                              destroy ? on_destroy : NULL);
                break;
            }
            case 4:
            case 5: {
                gint wx, wy;
                if (area == NULL || !area_point(&w, area, &wx, &wy)) {
                    g_string_append(s, "move: no area");
                    break;
                }
                g_string_append(s, "move");
                xdo(&w, "mousemove", wx, wy);
                break;
            }
            case 6:
            case 7:
            case 8: {
                gint wx, wy;
                if (area == NULL || !area_point(&w, area, &wx, &wy)) {
                    g_string_append(s, "drag: no area");
                    break;
                }
                gint dx = gtk_side_pick(301) - 150, dy = gtk_side_pick(301) - 150;
                gboolean release = gtk_side_pick(5) != 0;
                g_string_append_printf(s, "drag by %d,%d%s", dx, dy, release ? "" : " (held)");
                xdo(&w, "mousemove", wx, wy);
                xdo(&w, "mousedown", 0, 0);
                gint moves = 1 + gtk_side_pick(3);
                for (gint k = 1; k <= moves; k++) xdo(&w, "mousemove", wx + dx * k / moves, wy + dy * k / moves);
                if (release) {
                    xdo(&w, "mouseup", 0, 0);
                } else {
                    down = TRUE;
                }
                break;
            }
            case 9:
            case 10: {
                static const gint RESPONSES[] = {APP_RESPONSE_REJECT, APP_RESPONSE_CANCEL, APP_RESPONSE_APPLY,
                                                 APP_RESPONSE_OK, APP_RESPONSE_REJECT, APP_RESPONSE_APPLY, 77};
                gint r = RESPONSES[gtk_side_pick(G_N_ELEMENTS(RESPONSES))];
                g_string_append_printf(s, "response %d", r);
                app_dialog_response(d, r);
                break;
            }
            case 11: {
                /* The window a few pixels taller or shorter, or another size */
                gint ww = gtk_widget_get_width(w.win), wh = gtk_widget_get_height(w.win);
                if (gtk_side_pick(3) == 0) {
                    ww = 300 + gtk_side_pick(700);
                    wh = 250 + gtk_side_pick(500);
                } else {
                    wh = MAX(250, wh + gtk_side_pick(9) - 4);
                }
                g_string_append_printf(s, "window %dx%d", ww, wh);
                gchar* sw = g_strdup_printf("%d", ww);
                gchar* sh = g_strdup_printf("%d", wh);
                const gchar* args[] = {"windowsize", "%w", sw, sh, NULL};
                gtk_side_xdotool(w.win, args);
                g_free(sw);
                g_free(sh);
                gtk_side_wait(w.win, 60);
                break;
            }
            default: {
                g_string_append(s, "escape");
                const gchar* args[] = {"key", "--window", "%w", "Escape", NULL};
                gtk_side_xdotool(w.win, args);
                break;
            }
            }
            gtk_side_wait(w.win, 40);
            gchar* st = state_text(&w);
            g_string_append_printf(s, "\n%s", st);
            g_free(st);
            area = the_area(&w);
            if (area != NULL) {
                gchar* r = widget_dump_render(area);
                g_string_append_printf(s, "%s\n", r);
                g_free(r);
            }
            g_string_append_printf(s, "log%s\n", log_s->str);
            g_string_truncate(log_s, 0);
            gchar* label = g_strdup_printf("round %u step %d", round, i);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        if (down) xdo(&w, "mouseup", 0, 0);
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        g_string_append_printf(s, "closed: log%s\n", log_s->str);
        g_string_truncate(log_s, 0);
        gchar* label = g_strdup_printf("round %u closed", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_free(s, TRUE);
        g_remove(w.path);
        g_free(w.path);
        g_free(w.missing);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_crop", run);
}
