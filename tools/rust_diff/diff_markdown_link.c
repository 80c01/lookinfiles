/* Differential test of markdown_link (tools/rust_difftest.sh
 * src/markup/markdown_link.c), on the frame of gtk_side.h.
 *
 * Each round: a window with a text view of random lines, links attached to
 * it or not (also attach with a NULL handler or view). Random steps: links
 * added on random ranges (a NULL URL too, a NULL buffer), cleared, read
 * back (markdown_link_get() in and out of range, with and without iters),
 * looked up at random offsets, activated (NULL view or URL too), a table
 * label connected and its link activated, the view's click gesture
 * released over a random character (one or two presses, with a selection
 * or not), the pointer moved over one. Compared after each step: the
 * return values, every recorded link (index, offsets, URL), the calls the
 * handler got, the view's cursor, its controllers (widget_dump), every
 * message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "markup/markdown_link.h"
#include "gtk_side.h"

void c_markdown_link_attach(GtkTextView* view, MarkdownLinkFunc func, gpointer data);
gboolean c_markdown_link_enabled(GtkTextBuffer* buffer);
void c_markdown_link_clear(GtkTextBuffer* buffer);
void c_markdown_link_add(GtkTextBuffer* buffer, const GtkTextIter* start, const GtkTextIter* end, const gchar* url);
void c_markdown_link_connect_label(GtkWidget* label, GtkTextView* view);
guint c_markdown_link_count(GtkTextBuffer* buffer);
const gchar* c_markdown_link_get(GtkTextBuffer* buffer, guint i, GtkTextIter* start, GtkTextIter* end);
gint c_markdown_link_index_at(GtkTextBuffer* buffer, const GtkTextIter* iter);
void c_markdown_link_activate(GtkTextView* view, const gchar* url);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;

static void on_link(GtkTextView* view, const gchar* url, gpointer data) {
    g_string_append_printf(calls, "[call view %d url %s data %s]", view != NULL, url, (const gchar*)data);
}

static const gchar* const URLS[] = {"https://example.org", "#heading", "other.md", "file:///tmp/x", "", "ü/ß",
                                    "mailto:a@b"};
static const gchar* const WORDS[] = {"alpha", "beta ", "gamma\n", "δέλτα ", "x", "\n", "a link here ", "🙂 "};

static GtkEventController* controller(GtkWidget* view, GType type, gboolean primary) {
    GListModel* list = gtk_widget_observe_controllers(view);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (G_TYPE_CHECK_INSTANCE_TYPE(c, type) &&
            (!primary || gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == GDK_BUTTON_PRIMARY) && found == NULL) {
            found = c; /* the newest: the module's (the view's own come after) */
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

/* The widget point over character offset */
static void point_of(GtkTextView* view, gint offset, gdouble* x, gdouble* y) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(gtk_text_view_get_buffer(view), &it, offset);
    GdkRectangle r;
    gtk_text_view_get_iter_location(view, &it, &r);
    gint wx = 0, wy = 0;
    gtk_text_view_buffer_to_window_coords(view, GTK_TEXT_WINDOW_WIDGET, r.x, r.y, &wx, &wy);
    *x = wx + 1 + gtk_side_pick(2);
    *y = wy + r.height / 2;
}

static void state(GtkTextView* view, GString* s) {
    GtkTextBuffer* buf = gtk_text_view_get_buffer(view);
    guint n = CALL(markdown_link_count)(buf);
    g_string_append_printf(s, "enabled %d count %u:", CALL(markdown_link_enabled)(buf), n);
    for (guint i = 0; i < n + 1; i++) {
        GtkTextIter a, b;
        const gchar* url = CALL(markdown_link_get)(buf, i, &a, &b);
        if (url != NULL) g_string_append_printf(s, " %u=%d-%d %s", i, gtk_text_iter_get_offset(&a),
                                                gtk_text_iter_get_offset(&b), url);
        else g_string_append_printf(s, " %u=none", i);
    }
    g_string_append_printf(s, "\ncalls %s\n", calls->str);
    g_string_truncate(calls, 0);
    gchar* d = widget_dump(GTK_WIDGET(view));
    g_string_append(s, d);
    g_free(d);
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        GtkWidget* win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 400, 300);
        GtkWidget* sw = gtk_scrolled_window_new();
        GtkWidget* tv = gtk_text_view_new();
        GtkTextView* view = GTK_TEXT_VIEW(tv);
        gtk_text_view_set_wrap_mode(view, GTK_WRAP_WORD_CHAR);
        gtk_text_view_set_editable(view, FALSE);
        GtkTextBuffer* buf = gtk_text_view_get_buffer(view);
        GString* text = g_string_new(NULL);
        gint words = 5 + gtk_side_pick(40);
        for (gint i = 0; i < words; i++) g_string_append(text, GTK_SIDE_SOME(WORDS));
        gtk_text_buffer_set_text(buf, text->str, -1);
        g_string_free(text, TRUE);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), tv);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_vexpand(sw, TRUE);
        gtk_box_append(GTK_BOX(box), sw);
        gtk_window_set_child(GTK_WINDOW(win), box);
        gint how = gtk_side_pick(6);
        if (how < 4) CALL(markdown_link_attach)(view, on_link, (gpointer) "d");
        else if (how == 4) CALL(markdown_link_attach)(view, NULL, NULL);
        else CALL(markdown_link_attach)(NULL, on_link, NULL);
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_wait(win, 80);
        GString* s = g_string_new(NULL);
        g_string_append_printf(s, "build %d\n", how);
        state(view, s);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 4 + gtk_side_pick(16);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(12);
            gint chars = gtk_text_buffer_get_char_count(buf);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
            case 1:
            case 2: { /* a link added */
                gint a = gtk_side_pick(chars + 1), b = gtk_side_pick(chars + 1);
                GtkTextIter ia, ib;
                gtk_text_buffer_get_iter_at_offset(buf, &ia, MIN(a, b));
                gtk_text_buffer_get_iter_at_offset(buf, &ib, MAX(a, b));
                gint u = gtk_side_pick(G_N_ELEMENTS(URLS) + 2);
                const gchar* url = u < (gint)G_N_ELEMENTS(URLS) ? URLS[u] : NULL;
                g_string_append_printf(s, "add %d-%d %s", MIN(a, b), MAX(a, b), url);
                CALL(markdown_link_add)(gtk_side_pick(10) == 0 ? NULL : buf, &ia, &ib, url);
                break;
            }
            case 3: /* cleared */
                g_string_append(s, "clear");
                CALL(markdown_link_clear)(gtk_side_pick(5) == 0 ? NULL : buf);
                break;
            case 4: { /* looked up */
                g_string_append(s, "index_at:");
                for (gint k = 0; k <= chars; k++) {
                    GtkTextIter it;
                    gtk_text_buffer_get_iter_at_offset(buf, &it, k);
                    g_string_append_printf(s, " %d", CALL(markdown_link_index_at)(buf, &it));
                }
                GtkTextIter it;
                gtk_text_buffer_get_start_iter(buf, &it);
                g_string_append_printf(s, " null %d", CALL(markdown_link_index_at)(NULL, &it));
                g_string_append_printf(s, " count(NULL) %u enabled(NULL) %d", CALL(markdown_link_count)(NULL),
                                       CALL(markdown_link_enabled)(NULL));
                const gchar* u = CALL(markdown_link_get)(buf, (guint)gtk_side_pick(4), NULL, NULL);
                g_string_append_printf(s, " get %s", u != NULL ? u : "NULL");
                break;
            }
            case 5: { /* activated */
                gint k = gtk_side_pick(4);
                const gchar* url = GTK_SIDE_SOME(URLS);
                g_string_append_printf(s, "activate %d", k);
                CALL(markdown_link_activate)(k == 0 ? NULL : view, k == 1 ? NULL : url);
                break;
            }
            case 6: { /* a table label */
                GtkWidget* l = gtk_label_new(NULL);
                gtk_label_set_markup(GTK_LABEL(l), "a <a href=\"cell.md\">cell</a>");
                CALL(markdown_link_connect_label)(l, view);
                gboolean ret = FALSE;
                g_signal_emit_by_name(l, "activate-link", "cell.md", &ret);
                g_string_append_printf(s, "label ret %d", ret);
                g_object_ref_sink(l);
                g_object_unref(l);
                break;
            }
            case 7:
            case 8:
            case 9: { /* a click */
                GtkEventController* click = controller(tv, GTK_TYPE_GESTURE_CLICK, TRUE);
                gint off = gtk_side_pick(chars + 1);
                guint nl = CALL(markdown_link_count)(buf);
                if (nl > 0 && gtk_side_pick(3) > 0) { /* on a link, mostly */
                    GtkTextIter ls, le;
                    CALL(markdown_link_get)(buf, (guint)gtk_side_pick((gint)nl), &ls, &le);
                    gint a0 = gtk_text_iter_get_offset(&ls), a1 = gtk_text_iter_get_offset(&le);
                    off = a1 > a0 ? a0 + gtk_side_pick(a1 - a0) : a0;
                }
                gint n_press = gtk_side_pick(3) == 0 ? 2 : 1;
                gboolean sel = gtk_side_pick(3) == 0;
                GtkTextIter a, b;
                gtk_text_buffer_get_iter_at_offset(buf, &a, 0);
                gtk_text_buffer_get_iter_at_offset(buf, &b, sel ? MIN(3, chars) : 0);
                gtk_text_buffer_select_range(buf, &a, &b);
                gdouble x, y;
                point_of(view, off, &x, &y);
                g_string_append_printf(s, "click at %d n %d sel %d gesture %d", off, n_press, sel, click != NULL);
                if (click != NULL) g_signal_emit_by_name(click, "released", n_press, x, y);
                break;
            }
            case 10: { /* the pointer over a character */
                GtkEventController* motion = controller(tv, GTK_TYPE_EVENT_CONTROLLER_MOTION, FALSE);
                gint off = gtk_side_pick(chars + 1);
                gdouble x, y;
                point_of(view, off, &x, &y);
                if (gtk_side_pick(5) == 0) y = -50;
                g_string_append_printf(s, "motion at %d", off);
                if (motion != NULL) g_signal_emit_by_name(motion, "motion", x, y);
                break;
            }
            default: { /* attached again */
                g_string_append(s, "attach again");
                CALL(markdown_link_attach)(view, on_link, (gpointer) "e");
                break;
            }
            }
            g_string_append_c(s, '\n');
            state(view, s);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 20);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "markdown_link", run);
}
