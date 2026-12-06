/* Differential test of add_button (tools/rust_difftest.sh
 * src/widgets/add_button.c), run under xvfb-run: the old C (c_add_button_*)
 * and the Rust.
 * - add_button_draw(): the same random boxes (x, y, w, h from negative to
 *   large, fractional, zero; hover or not) on a random palette (the roles
 *   it uses set to random colours, or the defaults), drawn on surfaces of
 *   random sizes holding a random pattern first, with a random transform;
 *   compared: every pixel and the state of the context after (source,
 *   line width, current point, status).
 * - add_button_new(): tooltip NULL, empty, text, markup characters, UTF-8;
 *   compared: the reference handed over, the widget tree
 *   (tools/rust_diff/widget_dump.h), and, side by side in a window, what
 *   they draw, hovered or not (the prelight state set and unset), on a
 *   random palette changed or not in between (no redraw for that).
 *
 * usage: run <rounds> <seed> */
#include "widgets/add_button.h"
#include "theme/palette.h"
#include "widget_dump.h"

void c_add_button_draw(cairo_t* cr, gdouble x, gdouble y, gdouble w, gdouble h, gboolean hover);
GtkWidget* c_add_button_new(const gchar* tooltip);

static GRand* rnd;
static guint64 checks, differences;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static gdouble coord(void) {
    switch (pick(6)) {
    case 0: return 0;
    case 1: return pick(60) - 10;
    case 2: return g_rand_double_range(rnd, -20, 80);
    case 3: return pick(8) * 0.5;
    case 4: return g_rand_double_range(rnd, -1e4, 1e4);
    default: return pick(30);
    }
}

static void same(const gchar* what, guint round, const gchar* c, const gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0) {
        differences++;
        if (differences < 6) g_print("DIFF %s round %u\n  C:    %.1500s\n  Rust: %.1500s\n", what, round, c, r);
    }
}

static const PaletteRole ROLES[] = {PAL_BG_BAR,    PAL_BG_SELECTED, PAL_BG_WINDOW, PAL_ACCENT,
                                    PAL_BORDER_STRONG, PAL_FG_BRIGHT, PAL_FG_MUTED};

static void random_palette(void) {
    palette_reset();
    if (pick(3) == 0) return;
    for (guint i = 0; i < G_N_ELEMENTS(ROLES); i++) {
        if (pick(2) == 0) continue;
        gchar* v = g_strdup_printf("#%06x", g_rand_int(rnd) & 0xffffff);
        palette_set(ROLES[i], v);
        g_free(v);
    }
}

/* Pixels and context state after a draw */
static gchar* drawn(void (*draw)(cairo_t*, gdouble, gdouble, gdouble, gdouble, gboolean), gint sw, gint sh,
                    guint32 fill, const cairo_matrix_t* m, gdouble x, gdouble y, gdouble w, gdouble h,
                    gboolean hover) {
    cairo_surface_t* s = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, sw, sh);
    cairo_t* cr = cairo_create(s);
    cairo_set_source_rgba(cr, (fill & 0xff) / 255.0, ((fill >> 8) & 0xff) / 255.0, ((fill >> 16) & 0xff) / 255.0,
                          (fill >> 24) / 255.0);
    cairo_paint(cr);
    cairo_set_source_rgb(cr, 0.5, 0.25, 0.75);
    cairo_set_line_width(cr, 7);
    if (fill & 1) cairo_move_to(cr, 3, 4);
    cairo_set_matrix(cr, m);
    draw(cr, x, y, w, h, hover);
    gdouble r = -1, g = -1, b = -1, a = -1, px = -1, py = -1;
    cairo_pattern_get_rgba(cairo_get_source(cr), &r, &g, &b, &a);
    gboolean has_point = cairo_has_current_point(cr);
    if (has_point) cairo_get_current_point(cr, &px, &py);
    gchar* state = g_strdup_printf("source %.17g %.17g %.17g %.17g width %.17g point %d %.17g %.17g status %d", r, g,
                                   b, a, cairo_get_line_width(cr), has_point, px, py, cairo_status(cr));
    cairo_destroy(cr);
    cairo_surface_flush(s);
    gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, cairo_image_surface_get_data(s),
                                             (gsize)cairo_image_surface_get_stride(s) * sh);
    gchar* out = g_strdup_printf("%s %s", state, sum);
    g_free(sum);
    g_free(state);
    cairo_surface_destroy(s);
    return out;
}

static void test_draw(guint round) {
    random_palette();
    gint sw = 1 + pick(80), sh = 1 + pick(60);
    guint32 fill = g_rand_int(rnd);
    cairo_matrix_t m;
    switch (pick(4)) {
    case 0: cairo_matrix_init_scale(&m, g_rand_double_range(rnd, 0.3, 3), g_rand_double_range(rnd, 0.3, 3)); break;
    case 1: cairo_matrix_init_rotate(&m, g_rand_double_range(rnd, -3, 3)); break;
    default: cairo_matrix_init_translate(&m, pick(9) - 4, pick(9) - 4); break;
    }
    gdouble x = coord(), y = coord(), w = coord(), h = coord();
    gboolean hover = pick(2);
    gchar* c = drawn(c_add_button_draw, sw, sh, fill, &m, x, y, w, h, hover);
    gchar* r = drawn(add_button_draw, sw, sh, fill, &m, x, y, w, h, hover);
    same("draw", round, c, r);
    g_free(c);
    g_free(r);
}

static gchar* widget_state(GtkWidget* b, const gchar* head) {
    gchar* tree = widget_dump(b);
    gchar* s = g_strdup_printf("%s\n%s", head, tree);
    g_free(tree);
    return s;
}

static void test_new(guint round) {
    static const gchar* const TIPS[] = {NULL, "", "New Tab", "New Terminal (Ctrl+T)", "a <b> & c", "Nouvel onglet é ✓"};
    const gchar* tip = TIPS[pick(G_N_ELEMENTS(TIPS))];
    random_palette();
    GtkWidget* b[2] = {c_add_button_new(tip), add_button_new(tip)};
    gchar* st[2];
    for (gint k = 0; k < 2; k++) {
        gchar* head = g_strdup_printf("floating %d refs %u", g_object_is_floating(b[k]), G_OBJECT(b[k])->ref_count);
        st[k] = widget_state(b[k], head);
        g_free(head);
    }
    same("new", round, st[0], st[1]);
    g_free(st[0]);
    g_free(st[1]);
    /* One window: its state changes (focus, backdrop) reach both alike */
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(box), b[0]);
    gtk_box_append(GTK_BOX(box), b[1]);
    GtkWidget* win = widget_dump_window(box);
    for (gint step = pick(4) + 1; step > 0; step--) {
        gboolean hover = pick(2);
        if (pick(3) == 0) random_palette();
        for (gint k = 0; k < 2; k++) {
            if (hover) gtk_widget_set_state_flags(b[k], GTK_STATE_FLAG_PRELIGHT, FALSE);
            else gtk_widget_unset_state_flags(b[k], GTK_STATE_FLAG_PRELIGHT);
        }
        /* The state change asks for a redraw: the area alone, after it */
        for (gint k = 0; k < 2; k++) {
            widget_dump_settle();
            GtkWidget* area = gtk_button_get_child(GTK_BUTTON(b[k]));
            st[k] = widget_dump_render(area);
        }
        same("render", round, st[0], st[1]);
        g_free(st[0]);
        g_free(st[1]);
    }
    gtk_window_destroy(GTK_WINDOW(win));
    widget_dump_settle();
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    if (rounds == 0) return 0;
    if (!widget_dump_init()) {
        g_printerr("no display: run under xvfb-run\n");
        return 2;
    }
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    for (guint round = 0; round < rounds; round++) {
        test_draw(round);
        if (round % 10 == 0) test_new(round);
    }
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}
