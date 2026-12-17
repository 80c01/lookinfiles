/* Differential test of editor_block_cursor (tools/rust_difftest.sh
 * src/editor/editor_block_cursor.c), on the frame of gtk_side.h.
 *
 * Each round: one or two editor tabs (a split: two views sharing a buffer)
 * with an EditorModeState each, in a window, most with the block cursor on; random text (empty lines, a
 * last line with or without a newline, wide characters). Random steps:
 * emacs_block_cursor_set() on or off (either tab), the cursor moved (mid
 * line, a line end, the end), text typed or deleted, a tab's view made
 * passive or active, the window resized, wrapping toggled, the font zoomed
 * (a CSS class), emacs_block_cursor_free() (the tab's state kept, set again
 * later), the cursor to a line end then at once freed, made passive or
 * another tag created, a tag created alone, the tab's state detached while
 * the window is resized. editor_view_queue_revalidate() is the real one
 * (Rust, never wrapped): its revalidations are counted, the "value-changed"
 * of a view's vertical adjustment emitted from a low-priority idle (GTK
 * emits its own from other priorities). Compared after each step and a wait past the
 * settling frames: the ranges of the block cursor tag and its priority, the
 * views' CSS classes, each state's block fields (on, line-end box shown, its
 * size request and place in the view, tick running, frames counted, view
 * kept), the revalidations counted; every message logged.
 *
 * Build: EXTRA_CFLAGS="-Demacs_block_cursor_set=c_emacs_block_cursor_set
 *   -Demacs_block_cursor_free=c_emacs_block_cursor_free" (no header of its own)
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor_modes_private.h"
#include "editor/editor_view.h"
#include "gtk_side.h"

void c_emacs_block_cursor_set(EditorTab* tab, gboolean on);
void c_emacs_block_cursor_free(EditorTab* tab);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gint revalidates;

/* A revalidation done (editor_view_queue_revalidate()'s idle, at
 * G_PRIORITY_LOW, emits "value-changed" on the view's adjustment) */
static void on_value_changed(GtkAdjustment* adj, gpointer data) {
    (void)adj;
    (void)data;
    GSource* src = g_main_current_source();
    if (src != NULL && g_source_get_priority(src) == G_PRIORITY_LOW) revalidates++;
}

typedef struct {
    EditorTab tab;
    EditorModeState st;
} Side;

static const gchar* const LINES[] = {"", "short", "a longer line of text with words", "tab\there", "wide ＷＩＤＥ chars",
                                      "    indented", "x"};

static void state(GtkTextBuffer* b, Side* sides, gint n, GString* s) {
    GtkTextTag* tag = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(b), "emacs_block_cursor");
    g_string_append_printf(s, "tag %s", tag ? "yes" : "no");
    if (tag != NULL) {
        g_string_append_printf(s, " prio %d of %d ranges", gtk_text_tag_get_priority(tag),
                               gtk_text_tag_table_get_size(gtk_text_buffer_get_tag_table(b)));
        GtkTextIter it;
        gtk_text_buffer_get_start_iter(b, &it);
        do {
            if (gtk_text_iter_starts_tag(&it, tag)) {
                GtkTextIter e = it;
                gtk_text_iter_forward_to_tag_toggle(&e, tag);
                g_string_append_printf(s, " %d-%d", gtk_text_iter_get_offset(&it), gtk_text_iter_get_offset(&e));
            }
        } while (gtk_text_iter_forward_char(&it));
    }
    GtkTextIter c;
    gtk_text_buffer_get_iter_at_mark(b, &c, gtk_text_buffer_get_insert(b));
    g_string_append_printf(s, "\ncursor %d revalidates %d\n", gtk_text_iter_get_offset(&c), revalidates);
    revalidates = 0;
    for (gint i = 0; i < n; i++) {
        EditorModeState* st = &sides[i].st;
        GtkWidget* view = sides[i].tab.view;
        g_string_append_printf(s, "tab %d: on %d passive %d cursor class %d view kept %d tick %d frames %d", i,
                               st->emacs_block_on, sides[i].tab.view_passive,
                               gtk_widget_has_css_class(view, "emacs-block-cursor"), st->emacs_block_view == view,
                               st->emacs_block_tick != 0, st->emacs_block_frames);
        if (st->emacs_block_eol != NULL) {
            gint w = 0, h = 0;
            gtk_widget_get_size_request(st->emacs_block_eol, &w, &h);
            graphene_rect_t r = {0};
            gboolean ok = gtk_widget_compute_bounds(st->emacs_block_eol, view, &r);
            g_string_append_printf(s, " eol shown %d size %dx%d at %d %.0f,%.0f class %d target %d",
                                   gtk_widget_get_visible(st->emacs_block_eol), w, h, ok, r.origin.x, r.origin.y,
                                   gtk_widget_has_css_class(st->emacs_block_eol, "emacs-block-cursor-eol"),
                                   gtk_widget_get_can_target(st->emacs_block_eol));
        } else {
            g_string_append(s, " no eol box");
        }
        g_string_append_c(s, '\n');
    }
}

static GtkCssProvider* zoom;

static void run(guint rounds) {
    zoom = gtk_css_provider_new();
    gtk_css_provider_load_from_string(zoom, "textview.zoomed { font-size: 22px; } textview { font-family: monospace; font-size: 12px; }");
    gtk_style_context_add_provider_for_display(gdk_display_get_default(), GTK_STYLE_PROVIDER(zoom),
                                               GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);
    for (guint round = 0; round < rounds; round++) {
        GtkTextBuffer* b = gtk_text_buffer_new(NULL);
        GString* text = g_string_new(NULL);
        gint nlines = 1 + gtk_side_pick(8);
        for (gint i = 0; i < nlines; i++) {
            g_string_append(text, GTK_SIDE_SOME(LINES));
            if (i + 1 < nlines || gtk_side_pick(2)) g_string_append_c(text, '\n');
        }
        gtk_text_buffer_set_text(b, text->str, -1);
        g_string_free(text, TRUE);
        gint n = 1 + gtk_side_pick(2);
        Side* sides = g_new0(Side, 2);
        GtkWidget* win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 400 + gtk_side_pick(200), 300);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_box_set_homogeneous(GTK_BOX(box), TRUE);
        for (gint i = 0; i < n; i++) {
            sides[i].tab.buffer = b;
            sides[i].tab.mode_state = &sides[i].st;
            sides[i].st.tab = &sides[i].tab;
            sides[i].tab.mode = EDITOR_MODE_EMACS;
            sides[i].tab.view = gtk_text_view_new_with_buffer(b);
            sides[i].tab.view_passive = i == 1;
            GtkWidget* scroll = gtk_scrolled_window_new();
            gtk_widget_set_hexpand(scroll, TRUE);
            gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), sides[i].tab.view);
            g_signal_connect(gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(sides[i].tab.view)), "value-changed",
                             G_CALLBACK(on_value_changed), NULL);
            gtk_box_append(GTK_BOX(box), scroll);
        }
        gtk_window_set_child(GTK_WINDOW(win), box);
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_wait(win, 60);
        GString* s = g_string_new(NULL);
        /* Most rounds start with the block cursor on (an Emacs tab) */
        for (gint i = 0; i < n; i++) {
            if (gtk_side_pick(3) > 0) CALL(emacs_block_cursor_set)(&sides[i].tab, TRUE);
        }
        gtk_side_wait(win, 350); /* past the settling frames */
        gint steps = 4 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(13);
            gint k = gtk_side_pick(n);
            Side* sd = &sides[k];
            g_string_append_printf(s, "step %d tab %d: ", what, k);
            switch (what) {
            case 0:
            case 1: {
                gboolean on = gtk_side_pick(3) > 0;
                g_string_append_printf(s, "set %d", on);
                CALL(emacs_block_cursor_set)(&sd->tab, on);
                break;
            }
            case 2:
            case 3: { /* the cursor moved */
                GtkTextIter it;
                gint how = gtk_side_pick(3);
                if (how == 0) {
                    gtk_text_buffer_get_iter_at_offset(b, &it, gtk_side_pick(gtk_text_buffer_get_char_count(b) + 1));
                } else if (how == 1) {
                    gtk_text_buffer_get_iter_at_line(b, &it, gtk_side_pick(gtk_text_buffer_get_line_count(b)));
                    if (!gtk_text_iter_ends_line(&it)) gtk_text_iter_forward_to_line_end(&it);
                } else {
                    gtk_text_buffer_get_end_iter(b, &it);
                }
                gtk_text_buffer_place_cursor(b, &it);
                g_string_append_printf(s, "cursor to %d", gtk_text_iter_get_offset(&it));
                break;
            }
            case 4: { /* typed or deleted */
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_mark(b, &it, gtk_text_buffer_get_insert(b));
                if (gtk_side_pick(2)) {
                    gtk_text_buffer_insert(b, &it, gtk_side_pick(2) ? "z" : "\n", -1);
                    g_string_append(s, "typed");
                } else {
                    GtkTextIter e = it;
                    if (gtk_text_iter_forward_char(&e)) gtk_text_buffer_delete(b, &it, &e);
                    g_string_append(s, "deleted");
                }
                break;
            }
            case 5:
                if (n == 2) {
                    sides[0].tab.view_passive = !sides[0].tab.view_passive;
                    sides[1].tab.view_passive = !sides[0].tab.view_passive;
                }
                g_string_append_printf(s, "passive %d", sides[0].tab.view_passive);
                break;
            case 6:
                gtk_window_set_default_size(GTK_WINDOW(win), 250 + gtk_side_pick(400), 200 + gtk_side_pick(200));
                g_string_append(s, "resized");
                break;
            case 7:
                gtk_text_view_set_wrap_mode(GTK_TEXT_VIEW(sd->tab.view),
                                            gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(sd->tab.view)) == GTK_WRAP_NONE ? GTK_WRAP_WORD_CHAR : GTK_WRAP_NONE);
                g_string_append(s, "wrap toggled");
                break;
            case 8:
                if (gtk_widget_has_css_class(sd->tab.view, "zoomed")) gtk_widget_remove_css_class(sd->tab.view, "zoomed");
                else gtk_widget_add_css_class(sd->tab.view, "zoomed");
                g_string_append(s, "zoom toggled");
                break;
            case 9: {
                /* the cursor to a line end (the box placed over the next
                 * frames), then at once: freed, made passive, or another tag */
                GtkTextIter it;
                gtk_text_buffer_get_iter_at_line(b, &it, gtk_side_pick(gtk_text_buffer_get_line_count(b)));
                if (!gtk_text_iter_ends_line(&it)) gtk_text_iter_forward_to_line_end(&it);
                gtk_text_buffer_place_cursor(b, &it);
                gint then = gtk_side_pick(3);
                if (then == 0) {
                    CALL(emacs_block_cursor_free)(&sd->tab);
                } else if (then == 1) {
                    sd->tab.view_passive = !sd->tab.view_passive;
                } else {
                    gtk_text_buffer_create_tag(b, NULL, "weight", 700, NULL);
                }
                g_string_append_printf(s, "line end %d then %d", gtk_text_iter_get_offset(&it), then);
                break;
            }
            case 10:
                /* another tag: the block tag no longer the highest until placed again */
                gtk_text_buffer_create_tag(b, NULL, "style", PANGO_STYLE_ITALIC, NULL);
                g_string_append(s, "tag created");
                break;
            case 11: {
                /* the tab's state gone (freed before its view): the view's signals find no tab */
                sd->tab.mode_state = NULL;
                gtk_window_set_default_size(GTK_WINDOW(win), 250 + gtk_side_pick(400), 200 + gtk_side_pick(200));
                gtk_side_wait(win, 200);
                sd->tab.mode_state = &sd->st;
                g_string_append(s, "state detached while resized");
                break;
            }
            default:
                g_string_append(s, "free");
                CALL(emacs_block_cursor_free)(&sd->tab);
                break;
            }
            gtk_side_wait(win, 350);
            g_string_append_c(s, '\n');
            state(b, sides, n, s);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        for (gint i = 0; i < n; i++) CALL(emacs_block_cursor_free)(&sides[i].tab);
        g_signal_handlers_disconnect_matched(b, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, &sides[0].tab);
        g_signal_handlers_disconnect_matched(b, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, &sides[1].tab);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 20);
        g_object_unref(b);
        g_free(sides);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_block_cursor", run);
}
