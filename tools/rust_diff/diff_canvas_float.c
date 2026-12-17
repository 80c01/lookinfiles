/* Differential test of canvas_float (tools/rust_difftest.sh
 * src/canvas/canvas_float.c), on the frame of gtk_side.h and the page of
 * canvas_bar_side.h.
 *
 * Each round: a bar (a box of buttons made by canvas_float_button(), each
 * logging its clicks, and separators) floating over the page with its
 * blocks and its two obstacles. Random steps: the bar shown for a block
 * (a removed one: NULL) or hidden, the steps of the page (blocks moved,
 * resized or removed, the page scrolled, the window resized, the
 * obstacles shown, hidden, moved), a button clicked, the bar given more
 * buttons (it grows), the bar freed and made again over the same box.
 * Compared after each step: the bar's widget tree (its margins: where it
 * floats, its visibility, the buttons' classes, focus flags and
 * tooltips), the blocks' boxes, the clicks logged; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_float.h"
#include "canvas_bar_side.h"

CanvasFloat* c_canvas_float_new(GtkWidget* box);
void c_canvas_float_free(CanvasFloat* f);
void c_canvas_float_show_for(CanvasFloat* f, GtkWidget* target);
GtkWidget* c_canvas_float_button(GtkWidget* child, const gchar* tip, GCallback cb, gpointer data);
void c_canvas_float_add_separator(GtkWidget* bar);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* clicks;

static void on_click(GtkButton* b, gpointer data) {
    (void)b;
    g_string_append_printf(clicks, " %d", GPOINTER_TO_INT(data));
}

static const gchar* const TIPS[] = {"Bold (Ctrl+B)", "Insert Row Above", "Delete Column", "a tip of no catalog", ""};

static void add_buttons(GtkWidget* box, gint n, gint* count) {
    for (gint i = 0; i < n; i++) {
        if (gtk_side_pick(4) == 0) CALL(canvas_float_add_separator)(box);
        GtkWidget* child = gtk_side_pick(2) ? gtk_label_new("B") : gtk_image_new_from_icon_name("edit-copy");
        GtkWidget* b = CALL(canvas_float_button)(child, GTK_SIDE_SOME(TIPS), G_CALLBACK(on_click),
                                                 GINT_TO_POINTER(*count));
        (*count)++;
        gtk_box_append(GTK_BOX(box), b);
    }
}

static void run(guint rounds) {
    clicks = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        BarPage p = {0};
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 1);
        gint count = 0;
        add_buttons(box, 1 + gtk_side_pick(8), &count);
        CanvasFloat* f = CALL(canvas_float_new)(box);
        bar_page_build(&p, box);
        GString* s = g_string_new("build\n");
        bar_page_state(&p, s);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 4 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(15);
            g_string_append_printf(s, "step %d: ", what);
            if (!bar_page_step(&p, what, s)) {
                switch (what) {
                case 8:
                case 9:
                case 10: {
                    gint k = gtk_side_pick(BAR_BLOCKS);
                    g_string_append_printf(s, "show for %d", k);
                    CALL(canvas_float_show_for)(f, p.blocks[k]);
                    break;
                }
                case 11:
                    g_string_append(s, "hide");
                    CALL(canvas_float_show_for)(f, NULL);
                    if (gtk_side_pick(4) == 0) CALL(canvas_float_show_for)(NULL, NULL);
                    break;
                case 12: {
                    gint n = 0;
                    for (GtkWidget* c = gtk_widget_get_first_child(box); c != NULL; c = gtk_widget_get_next_sibling(c)) n++;
                    gint k = gtk_side_pick(n);
                    GtkWidget* c = gtk_widget_get_first_child(box);
                    while (k-- > 0) c = gtk_widget_get_next_sibling(c);
                    g_string_append(s, "click");
                    if (GTK_IS_BUTTON(c)) g_signal_emit_by_name(c, "clicked");
                    break;
                }
                case 13:
                    g_string_append(s, "more buttons");
                    add_buttons(box, 1 + gtk_side_pick(4), &count);
                    break;
                default:
                    g_string_append(s, "free, new");
                    CALL(canvas_float_show_for)(f, NULL);
                    CALL(canvas_float_free)(f);
                    CALL(canvas_float_free)(NULL);
                    f = CALL(canvas_float_new)(box);
                    break;
                }
            }
            gtk_side_wait(p.win, 40);
            g_string_append_c(s, '\n');
            bar_page_state(&p, s);
            g_string_append_printf(s, "clicks%s\n", clicks->str);
            g_string_truncate(clicks, 0);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        CALL(canvas_float_show_for)(f, NULL);
        bar_page_destroy(&p);
        CALL(canvas_float_free)(f);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_float", run);
}
