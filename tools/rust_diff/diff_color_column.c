/* Differential test of color_column (tools/rust_difftest.sh
 * src/widgets/color_column.c), run under xvfb-run: the old C
 * (c_color_column_*) and the Rust each wrap a text view of their own (the
 * same text, font, margins, wrap and size), side by side in one window,
 * hidden on a change of the buffer or not (color_column_hide_on_change(),
 * also called twice). Each round: a random text (0 to 60 lines, long
 * lines), a font size, margins, a left gutter shown, hidden or none,
 * wrapping or not (a horizontal scrollbar), overlay or classic scrollbars
 * (the area then wider than the view), a scrolled window of a random
 * size, a column set from the start or not; then random steps: set the
 * column (negative, 0, 1 to 200, mostly up to 60), scroll either way, edit
 * the text, resize, show or hide the gutter, color_column_set() and color_column_get() on a view
 * not wrapped and on NULL. Compared after each step: color_column_get(),
 * the overlay and its drawing area (tools/rust_diff/widget_dump.h) and
 * what the area draws (its current render node: a redraw one side misses
 * shows; and drawn again on request it must be the same, or it is marked
 * stale).
 *
 * usage: run <rounds> <seed> */
#include "widgets/color_column.h"
#include "widget_dump.h"

GtkWidget* c_color_column_wrap(GtkWidget* scroll, GtkWidget* view);
void c_color_column_set(GtkWidget* view, gint column);
gint c_color_column_get(GtkWidget* view);
void c_color_column_hide_on_change(GtkWidget* view);

static GRand* rnd;
static guint64 checks, differences;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static void same(const gchar* what, guint round, const gchar* c, const gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0) {
        differences++;
        if (differences < 6) g_print("DIFF %s round %u\n  C:    %.2000s\n  Rust: %.2000s\n", what, round, c, r);
    }
}

static gchar* random_text(void) {
    GString* s = g_string_new(NULL);
    gint lines = pick(4) == 0 ? 0 : pick(60);
    for (gint i = 0; i < lines; i++) {
        gint len = pick(5) == 0 ? 80 + pick(100) : pick(30);
        for (gint k = 0; k < len; k++) g_string_append_c(s, "abc xyz_01"[pick(10)]);
        if (i + 1 < lines || pick(2)) g_string_append_c(s, '\n');
    }
    return g_string_free(s, FALSE);
}

typedef struct {
    GtkWidget* view;
    GtkWidget* scroll;
    GtkWidget* overlay;
} Side;

static gchar* state(Side* s, gint k) {
    gint column = k == 0 ? c_color_column_get(s->view) : color_column_get(s->view);
    /* The overlay and the area (not the scrolled window: its gestures
     * change with its allocation) */
    GtkWidget* area = gtk_widget_get_last_child(s->overlay);
    gchar* top = widget_dump_one(s->overlay);
    gchar* sub = widget_dump(area);
    gchar* tree = g_strconcat(top, sub, NULL);
    g_free(top);
    g_free(sub);
    gchar* render = widget_dump_render(area);
    /* Current: drawn again on request, it is the same */
    gtk_widget_queue_draw(area);
    gchar* again = widget_dump_render(area);
    if (g_strcmp0(render, again) != 0) {
        gchar* both = g_strdup_printf("%s, stale (drawn again: %s)", render, again);
        g_free(render);
        render = both;
    }
    g_free(again);
    gchar* out = g_strdup_printf("column %d\n%s%s\n", column, tree, render);
    g_free(tree);
    g_free(render);
    return out;
}

static void compare(const gchar* what, guint round, Side* sides) {
    widget_dump_settle();
    gchar* c = state(&sides[0], 0);
    gchar* r = state(&sides[1], 1);
    same(what, round, c, r);
    g_free(c);
    g_free(r);
}

static void test_one(guint round) {
    gchar* text = random_text();
    gint size = 8 + pick(12);
    gint margin = pick(3) == 0 ? pick(30) : 0;
    gint gutter = pick(4); /* 0, 1: none; 2 shown; 3 hidden */
    gboolean wrap = pick(2), mono = pick(2), overlay_bars = pick(2);
    gint hide = pick(3); /* hide on change: no, once, twice */
    gint height = 60 + pick(300), width = 120 + pick(200);
    gchar* css = g_strdup_printf("textview { font-size: %dpt; }", size);
    GtkCssProvider* provider = gtk_css_provider_new();
    gtk_css_provider_load_from_string(provider, css);
    g_free(css);
    gtk_style_context_add_provider_for_display(gdk_display_get_default(), GTK_STYLE_PROVIDER(provider),
                                               GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);
    Side sides[2];
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    for (gint k = 0; k < 2; k++) {
        Side* s = &sides[k];
        s->view = gtk_text_view_new();
        gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(s->view)), text, -1);
        gtk_text_view_set_monospace(GTK_TEXT_VIEW(s->view), mono);
        gtk_text_view_set_left_margin(GTK_TEXT_VIEW(s->view), margin);
        gtk_text_view_set_top_margin(GTK_TEXT_VIEW(s->view), margin / 2);
        gtk_text_view_set_wrap_mode(GTK_TEXT_VIEW(s->view), wrap ? GTK_WRAP_WORD_CHAR : GTK_WRAP_NONE);
        if (gutter >= 2) {
            GtkWidget* g = gtk_label_new("123");
            gtk_text_view_set_gutter(GTK_TEXT_VIEW(s->view), GTK_TEXT_WINDOW_LEFT, g);
        }
        /* The gutter's own widget (its child is the label) */
        if (gutter == 3) gtk_widget_set_visible(gtk_text_view_get_gutter(GTK_TEXT_VIEW(s->view), GTK_TEXT_WINDOW_LEFT), FALSE);
        s->scroll = gtk_scrolled_window_new();
        /* Classic scrollbars take room: the area is wider than the view */
        gtk_scrolled_window_set_overlay_scrolling(GTK_SCROLLED_WINDOW(s->scroll), overlay_bars);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(s->scroll), s->view);
        gtk_widget_set_size_request(s->scroll, width, height);
        s->overlay = k == 0 ? c_color_column_wrap(s->scroll, s->view) : color_column_wrap(s->scroll, s->view);
        for (gint h = 0; h < hide; h++) (k == 0 ? c_color_column_hide_on_change : color_column_hide_on_change)(s->view);
        gtk_box_append(GTK_BOX(box), s->overlay);
    }
    GtkWidget* win = widget_dump_window(box);
    /* A column from the start, two rounds in three, mostly within sight */
    if (pick(3) > 0) {
        gint column = pick(5) == 0 ? 1 + pick(200) : 1 + pick(60);
        c_color_column_set(sides[0].view, column);
        color_column_set(sides[1].view, column);
    }
    compare("wrapped", round, sides);
    for (gint step = 1 + pick(8); step > 0; step--) {
        gint what = pick(8);
        gint a = pick(1000);
        gchar* more = what == 2 ? random_text() : NULL;
        for (gint k = 0; k < 2; k++) {
            Side* s = &sides[k];
            void (*set)(GtkWidget*, gint) = k == 0 ? c_color_column_set : color_column_set;
            gint (*get)(GtkWidget*) = k == 0 ? c_color_column_get : color_column_get;
            GtkAdjustment* hadj = gtk_scrolled_window_get_hadjustment(GTK_SCROLLED_WINDOW(s->scroll));
            GtkTextBuffer* buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(s->view));
            GtkAdjustment* v = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(s->scroll));
            switch (what) {
            case 0: set(s->view, a % 7 == 0 ? -(a % 5) : a % 5 == 0 ? 1 + a % 200 : 1 + a % 60); break;
            case 1:
                if (a % 2) set(s->view, 0);
                else gtk_adjustment_set_value(hadj, gtk_adjustment_get_upper(hadj) * (a / 1000.0));
                break;
            case 2: {
                GtkTextIter at;
                gtk_text_buffer_get_iter_at_offset(buffer, &at, a % (gtk_text_buffer_get_char_count(buffer) + 1));
                gtk_text_buffer_insert(buffer, &at, more, -1);
                break;
            }
            case 3: {
                GtkTextIter from, to;
                gint n = gtk_text_buffer_get_char_count(buffer);
                gtk_text_buffer_get_iter_at_offset(buffer, &from, a % (n + 1));
                gtk_text_buffer_get_iter_at_offset(buffer, &to, a % (n + 1) + a % 200);
                gtk_text_buffer_delete(buffer, &from, &to);
                break;
            }
            case 4:
                gtk_adjustment_set_value(v, gtk_adjustment_get_upper(v) * (a / 1000.0));
                break;
            case 7: {
                /* The gutter shown or hidden after it was drawn */
                GtkWidget* g = gtk_text_view_get_gutter(GTK_TEXT_VIEW(s->view), GTK_TEXT_WINDOW_LEFT);
                if (g != NULL) gtk_widget_set_visible(g, a % 2);
                break;
            }
            case 5:
                gtk_widget_set_size_request(s->scroll, width, 60 + a % 300);
                break;
            default: {
                /* Ignored: a view not wrapped, NULL */
                GtkWidget* other = gtk_text_view_new();
                g_object_ref_sink(other);
                set(other, 40);
                set(NULL, 40);
                if (get(other) != 0 || get(NULL) != 0) differences++;
                g_object_unref(other);
                break;
            }
            }
        }
        g_free(more);
        gchar* label = g_strdup_printf("step %d", what);
        compare(label, round, sides);
        g_free(label);
    }
    gtk_window_destroy(GTK_WINDOW(win));
    gtk_style_context_remove_provider_for_display(gdk_display_get_default(), GTK_STYLE_PROVIDER(provider));
    g_object_unref(provider);
    widget_dump_settle();
    g_free(text);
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
    for (guint round = 0; round < rounds; round++) test_one(round);
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}
