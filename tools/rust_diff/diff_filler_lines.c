/* Differential test of filler_lines (tools/rust_difftest.sh
 * src/widgets/filler_lines.c), run under xvfb-run: the old C
 * (c_filler_lines_*) and the Rust each wrap a text view of their own (the
 * same text, font, margins, wrap and size), side by side in one window.
 * Each round: a random text (0 to 60 lines, mostly about a view's
 * height; long lines, an empty last line), a font size, margins, a left
 * gutter or not, wrapping or not (a horizontal scrollbar), overlay or
 * classic scrollbars (the view then ends above the area), a scrolled
 * window of a random height; then random steps: show or hide the lines,
 * scroll (to the end half the time), edit the text (lines added or
 * removed), resize, filler_lines_set() on a view not wrapped and on NULL.
 * Compared after each step: the overlay and its drawing area
 * (tools/rust_diff/widget_dump.h) and what the area draws (its current
 * render node: a redraw one side misses shows; and drawn again on request
 * it must be the same, or it is marked stale).
 *
 * usage: run <rounds> <seed> */
#include "widgets/filler_lines.h"
#include "widget_dump.h"

GtkWidget* c_filler_lines_wrap(GtkWidget* child, GtkWidget* view);
void c_filler_lines_set(GtkWidget* view, gboolean shown);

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
    /* Mostly about a view's height: lines below the text and scrolling */
    gint lines = pick(4) == 0 ? 0 : pick(4) == 0 ? pick(60) : pick(25);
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

static gchar* state(Side* s) {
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
    gchar* out = g_strdup_printf("%s%s\n", tree, render);
    g_free(tree);
    g_free(render);
    return out;
}

static void compare(const gchar* what, guint round, Side* sides) {
    widget_dump_settle();
    gchar* c = state(&sides[0]);
    gchar* r = state(&sides[1]);
    same(what, round, c, r);
    g_free(c);
    g_free(r);
}

static void test_one(guint round) {
    gchar* text = random_text();
    gint size = 8 + pick(12);
    gint margin = pick(3) == 0 ? pick(30) : 0;
    gboolean gutter = pick(3) == 0, wrap = pick(2), mono = pick(2), overlay_bars = pick(2);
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
        if (gutter) {
            GtkWidget* g = gtk_label_new("123");
            gtk_text_view_set_gutter(GTK_TEXT_VIEW(s->view), GTK_TEXT_WINDOW_LEFT, g);
        }
        s->scroll = gtk_scrolled_window_new();
        /* Classic scrollbars take room: the view ends above the area */
        gtk_scrolled_window_set_overlay_scrolling(GTK_SCROLLED_WINDOW(s->scroll), overlay_bars);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(s->scroll), s->view);
        gtk_widget_set_size_request(s->scroll, width, height);
        s->overlay = k == 0 ? c_filler_lines_wrap(s->scroll, s->view) : filler_lines_wrap(s->scroll, s->view);
        gtk_box_append(GTK_BOX(box), s->overlay);
    }
    GtkWidget* win = widget_dump_window(box);
    compare("wrapped", round, sides);
    for (gint step = 1 + pick(8); step > 0; step--) {
        gint what = pick(7);
        gint a = pick(1000);
        gchar* more = what == 2 ? random_text() : NULL;
        for (gint k = 0; k < 2; k++) {
            Side* s = &sides[k];
            void (*set)(GtkWidget*, gboolean) = k == 0 ? c_filler_lines_set : filler_lines_set;
            GtkTextBuffer* buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(s->view));
            GtkAdjustment* v = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(s->scroll));
            switch (what) {
            case 0: set(s->view, TRUE); break;
            case 1: set(s->view, FALSE); break;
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
                /* To the end half the time: the lines below the text */
                gtk_adjustment_set_value(v, a % 2 ? gtk_adjustment_get_upper(v) : gtk_adjustment_get_upper(v) * (a / 1000.0));
                break;
            case 5:
                gtk_widget_set_size_request(s->scroll, width, 60 + a % 300);
                break;
            default: {
                /* Ignored: a view not wrapped, NULL */
                GtkWidget* other = gtk_text_view_new();
                g_object_ref_sink(other);
                set(other, TRUE);
                set(NULL, TRUE);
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
