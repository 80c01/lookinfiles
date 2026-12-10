/* Differential test of canvas_text (tools/rust_difftest.sh
 * src/canvas/canvas_text.c), on the frame of gtk_side.h.
 *
 * Each round: a text view in a window, its buffer some lines of random
 * words, list items ("- ", "* ", "12. ", "- [ ] ", "- [X] "), checkboxes
 * in the middle of lines, accented text and tabs; the tags made with
 * canvas_text_ensure_tags() or not (made on demand); some styles applied
 * on random ranges (the last flag often). Random steps: the
 * cursor or a selection moved, style_tag (any index, past the end too),
 * styles_at at each offset, apply_styles of a random range and mask,
 * active_styles with a pending mask, toggle_style of a flag (none, two),
 * apply_preset, indent up and down, toggle_checkbox, click_checkbox at a
 * random point of the view (a box line clicked at its box often),
 * insert_list (NULL too), handle_enter, key (Return, Space, C, 1, 2, 0,
 * Q, B, I, U, S, E, H, others, with random modifiers); a selection
 * styled with one flag then toggled; two indent tags put on a line from
 * outside, then the line indented. Compared after each step: the results,
 * the pending mask, the buffer's text, cursor and selection, the tags and
 * styles_at at each character, active_styles (with the pending mask, and
 * with the styles at the cursor added), the indent tag of each line,
 * every tag of the table with its properties (weight, style, underline,
 * strikethrough, family, scale, colours, left margin); every message
 * logged.
 *
 * The table of tag names compared once.
 *
 * usage: run <rounds> <seed> (gtk_side.h); built with
 * EXTRA_CFLAGS=-DCANVAS_TEXT_STYLE_TAGS=C_CANVAS_TEXT_STYLE_TAGS */
#include "canvas/canvas_text.h"
#include "gtk_side.h"

void c_canvas_text_ensure_tags(GtkTextBuffer* buffer);
GtkTextTag* c_canvas_text_style_tag(GtkTextBuffer* buffer, guint bit_index);
guint c_canvas_text_styles_at(GtkTextBuffer* buffer, const GtkTextIter* iter);
void c_canvas_text_apply_styles(GtkTextBuffer* buffer, gint start, gint end, guint styles);
guint c_canvas_text_active_styles(GtkTextBuffer* buffer, guint pending);
void c_canvas_text_toggle_style(GtkTextBuffer* buffer, guint* pending, guint style);
void c_canvas_text_apply_preset(GtkTextBuffer* buffer, CanvasPreset preset);
gboolean c_canvas_text_toggle_checkbox(GtkTextBuffer* buffer);
gboolean c_canvas_text_click_checkbox(GtkTextView* view, gdouble x, gdouble y);
void c_canvas_text_insert_list(GtkTextBuffer* buffer, const gchar* prefix);
void c_canvas_text_indent(GtkTextBuffer* buffer, gint step);
gboolean c_canvas_text_handle_enter(GtkTextView* view);
gboolean c_canvas_text_key(GtkTextView* view, guint* pending, guint keyval, GdkModifierType state);

/* The old C's table, renamed (EXTRA_CFLAGS=-DCANVAS_TEXT_STYLE_TAGS=C_CANVAS_TEXT_STYLE_TAGS) */
extern const gchar* const C_CANVAS_TEXT_STYLE_TAGS[CANVAS_TEXT_STYLE_COUNT];

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const LINES[] = {"plain words here", "- bullet item", "* star item", "12. numbered",
                                     "- [ ] open task", "- [X] done task", "- [x] lower done", "  - indented",
                                     "text with [ ] inside", "été à côté [X] fin", "\tTabbed", "", "- ",
                                     "3. ", "- [ ] ", "9x. not a list", "1234567. far dot", "*no space"};

static void tag_state(GtkTextTag* tag, gpointer data) {
    GString* s = data;
    gchar* name = NULL;
    gint weight, style, underline, margin;
    gboolean strike, weight_set, fg_set, bg_set, family_set, scale_set;
    gdouble scale;
    gchar* family = NULL;
    GdkRGBA* fg = NULL;
    GdkRGBA* bg = NULL;
    g_object_get(tag, "name", &name, "weight", &weight, "style", &style, "underline", &underline, "left-margin",
                 &margin, "strikethrough", &strike, "weight-set", &weight_set, "foreground-set", &fg_set,
                 "background-set", &bg_set, "family-set", &family_set, "scale-set", &scale_set, "scale", &scale,
                 "family", &family, "foreground-rgba", &fg, "background-rgba", &bg, NULL);
    gchar* fgs = fg != NULL ? gdk_rgba_to_string(fg) : g_strdup("-");
    gchar* bgs = bg != NULL ? gdk_rgba_to_string(bg) : g_strdup("-");
    g_string_append_printf(s, "tag %s w %d/%d st %d ul %d strike %d margin %d scale %.3f/%d family %s/%d fg %s/%d bg %s/%d prio %d\n",
                           name, weight, weight_set, style, underline, strike, margin, scale, scale_set,
                           family != NULL ? family : "-", family_set, fgs, fg_set, bgs, bg_set,
                           gtk_text_tag_get_priority(tag));
    g_free(fgs);
    g_free(bgs);
    if (fg != NULL) gdk_rgba_free(fg);
    if (bg != NULL) gdk_rgba_free(bg);
    g_free(family);
    g_free(name);
}

static gint compare_lines(gconstpointer a, gconstpointer b) {
    return strcmp(*(const gchar* const*)a, *(const gchar* const*)b);
}

static void buffer_state(GtkTextBuffer* buf, GString* s, guint pending) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buf, &a, &b);
    gchar* text = gtk_text_buffer_get_text(buf, &a, &b, TRUE);
    g_string_append_printf(s, "text [%s]\n", text);
    g_free(text);
    gtk_text_buffer_get_selection_bounds(buf, &a, &b);
    g_string_append_printf(s, "cursor %d %d\nstyles", gtk_text_iter_get_offset(&a), gtk_text_iter_get_offset(&b));
    /* The styles, read here (not by the module under test) */
    GtkTextTagTable* table = gtk_text_buffer_get_tag_table(buf);
    gtk_text_buffer_get_start_iter(buf, &a);
    while (!gtk_text_iter_is_end(&a)) {
        GSList* tags = gtk_text_iter_get_tags(&a);
        g_string_append_c(s, ' ');
        for (GSList* l = tags; l != NULL; l = l->next) {
            gchar* name = NULL;
            g_object_get(l->data, "name", &name, NULL);
            g_string_append_printf(s, "%s,", name);
            g_free(name);
        }
        g_slist_free(tags);
        gtk_text_iter_forward_char(&a);
    }
    /* The styles as the module reads them, and the active ones (with the
     * pending mask, with the styles at the cursor as pending) */
    g_string_append(s, "\nstyles at");
    gtk_text_buffer_get_start_iter(buf, &a);
    do {
        g_string_append_printf(s, " %x", CALL(canvas_text_styles_at)(buf, &a));
    } while (gtk_text_iter_forward_char(&a));
    gtk_text_buffer_get_iter_at_mark(buf, &a, gtk_text_buffer_get_insert(buf));
    guint here = CALL(canvas_text_styles_at)(buf, &a);
    g_string_append_printf(s, "\nactive %x %x\n", CALL(canvas_text_active_styles)(buf, pending),
                           CALL(canvas_text_active_styles)(buf, here | pending));
    GPtrArray* dumps = g_ptr_array_new_with_free_func(g_free);
    GString* one = g_string_new(NULL);
    gtk_text_tag_table_foreach(table, (GtkTextTagTableForeach)tag_state, one);
    gchar** lines = g_strsplit(one->str, "\n", -1);
    for (gchar** l = lines; *l != NULL; l++) {
        if (**l) g_ptr_array_add(dumps, g_strdup(*l));
    }
    g_strfreev(lines);
    g_string_free(one, TRUE);
    g_ptr_array_sort(dumps, compare_lines);
    for (guint i = 0; i < dumps->len; i++) g_string_append_printf(s, "%s\n", (gchar*)g_ptr_array_index(dumps, i));
    g_ptr_array_unref(dumps);
}

static void random_range(GtkTextBuffer* buf, gint* start, gint* end) {
    gint n = gtk_text_buffer_get_char_count(buf);
    *start = gtk_side_pick(n + 1);
    *end = *start + gtk_side_pick(n - *start + 1);
}

static guint random_mask(void) {
    switch (gtk_side_pick(4)) {
    case 0: return 1u << gtk_side_pick(18);
    case 1: return (guint)g_rand_int(gtk_side_rnd) & 0x3ffff;
    case 2: return 0;
    default: return (1u << gtk_side_pick(17)) | (1u << gtk_side_pick(17));
    }
}

static const guint KEYS[] = {GDK_KEY_Return, GDK_KEY_KP_Enter, GDK_KEY_space, GDK_KEY_c, GDK_KEY_C, GDK_KEY_1,
                             GDK_KEY_KP_1, GDK_KEY_2, GDK_KEY_KP_2, GDK_KEY_0, GDK_KEY_KP_0, GDK_KEY_q, GDK_KEY_Q,
                             GDK_KEY_b, GDK_KEY_B, GDK_KEY_i, GDK_KEY_I, GDK_KEY_u, GDK_KEY_U, GDK_KEY_s, GDK_KEY_S,
                             GDK_KEY_e, GDK_KEY_E, GDK_KEY_h, GDK_KEY_H, GDK_KEY_x, GDK_KEY_Tab, GDK_KEY_3};

static void run(guint rounds) {
    /* The tag names */
    GString* names = g_string_new(NULL);
    for (gint k = 0; k < CANVAS_TEXT_STYLE_COUNT; k++) {
        g_string_append_printf(names, "%s ", C ? C_CANVAS_TEXT_STYLE_TAGS[k] : CANVAS_TEXT_STYLE_TAGS[k]);
    }
    gtk_side_record("tag names", names->str);
    g_string_free(names, TRUE);
    for (guint round = 0; round < rounds; round++) {
        GtkWidget* win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 400, 300);
        GtkWidget* view = gtk_text_view_new();
        gtk_text_view_set_wrap_mode(GTK_TEXT_VIEW(view), GTK_WRAP_WORD_CHAR);
        gtk_window_set_child(GTK_WINDOW(win), view);
        GtkTextBuffer* buf = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
        GString* text = g_string_new(NULL);
        gint n = 1 + gtk_side_pick(7);
        for (gint i = 0; i < n; i++) {
            if (i > 0) g_string_append_c(text, '\n');
            g_string_append(text, GTK_SIDE_SOME(LINES));
        }
        gtk_text_buffer_set_text(buf, text->str, -1);
        g_string_free(text, TRUE);
        if (gtk_side_pick(3) != 0) CALL(canvas_text_ensure_tags)(buf);
        /* Some styles from the start, the last flag (yellow) often */
        for (gint k = gtk_side_pick(3); k > 0; k--) {
            gint from = gtk_side_pick(gtk_text_buffer_get_char_count(buf) + 1);
            gint to = from + 1 + gtk_side_pick(20);
            CALL(canvas_text_apply_styles)(buf, from, to, random_mask() | (gtk_side_pick(2) ? 1u << 16 : 0));
        }
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_wait(win, 60);
        guint pending = 0;
        GString* s = g_string_new("build\n");
        gint steps = 5 + gtk_side_pick(16);
        for (gint i = -1; i < steps; i++) {
            if (i >= 0) {
                gint what = gtk_side_pick(19);
                g_string_append_printf(s, "step %d: ", what);
                switch (what) {
                case 0: {
                    gint a, b;
                    random_range(buf, &a, &b);
                    if (gtk_side_pick(2)) b = a;
                    if (gtk_side_pick(3) == 0) {
                        /* A line start (after a newline) */
                        GtkTextIter ls;
                        gtk_text_buffer_get_iter_at_line(buf, &ls, gtk_side_pick(gtk_text_buffer_get_line_count(buf)));
                        a = b = gtk_text_iter_get_offset(&ls);
                    }
                    g_string_append_printf(s, "select %d %d", a, b);
                    GtkTextIter ia, ib;
                    gtk_text_buffer_get_iter_at_offset(buf, &ia, a);
                    gtk_text_buffer_get_iter_at_offset(buf, &ib, b);
                    if (gtk_side_pick(2)) gtk_text_buffer_select_range(buf, &ia, &ib);
                    else gtk_text_buffer_select_range(buf, &ib, &ia);
                    break;
                }
                case 1: {
                    guint k = (guint)gtk_side_pick(20);
                    GtkTextTag* t = CALL(canvas_text_style_tag)(buf, k);
                    gchar* name = NULL;
                    if (t != NULL) g_object_get(t, "name", &name, NULL);
                    g_string_append_printf(s, "style tag %u: %s", k, name != NULL ? name : "(null)");
                    g_free(name);
                    break;
                }
                case 2: {
                    g_string_append(s, "styles at");
                    GtkTextIter it;
                    gtk_text_buffer_get_start_iter(buf, &it);
                    do {
                        g_string_append_printf(s, " %x", CALL(canvas_text_styles_at)(buf, &it));
                    } while (gtk_text_iter_forward_char(&it));
                    break;
                }
                case 3: {
                    gint a, b;
                    random_range(buf, &a, &b);
                    guint m = random_mask();
                    g_string_append_printf(s, "apply %d %d %x", a, b, m);
                    CALL(canvas_text_apply_styles)(buf, a, b, m);
                    break;
                }
                case 4: {
                    guint p = gtk_side_pick(2) ? pending : random_mask();
                    g_string_append_printf(s, "active %x: %x", p, CALL(canvas_text_active_styles)(buf, p));
                    break;
                }
                case 5: {
                    guint m = random_mask();
                    gboolean null_pending = gtk_side_pick(5) == 0;
                    g_string_append_printf(s, "toggle %x null %d", m, null_pending);
                    CALL(canvas_text_toggle_style)(buf, null_pending ? NULL : &pending, m);
                    break;
                }
                case 6: {
                    gint p = gtk_side_pick(5);
                    g_string_append_printf(s, "preset %d", p);
                    CALL(canvas_text_apply_preset)(buf, (CanvasPreset)p);
                    break;
                }
                case 7: {
                    gint step = gtk_side_pick(2) ? 1 : -1;
                    if (gtk_side_pick(6) == 0) step *= 3;
                    gint times = gtk_side_pick(3) == 0 ? 1 + gtk_side_pick(9) : 1;
                    g_string_append_printf(s, "indent %d x%d", step, times);
                    for (gint t = 0; t < times; t++) CALL(canvas_text_indent)(buf, step);
                    break;
                }
                case 15: {
                    /* A selection styled all along, then its style toggled */
                    gint a, b;
                    random_range(buf, &a, &b);
                    guint bit = 1u << gtk_side_pick(17);
                    g_string_append_printf(s, "styled %d %d toggle %x", a, b, bit);
                    GtkTextIter ia, ib;
                    gtk_text_buffer_get_iter_at_offset(buf, &ia, a);
                    gtk_text_buffer_get_iter_at_offset(buf, &ib, b);
                    gtk_text_buffer_select_range(buf, &ia, &ib);
                    CALL(canvas_text_apply_styles)(buf, a, b, bit);
                    CALL(canvas_text_toggle_style)(buf, &pending, bit);
                    break;
                }
                case 16: {
                    /* Two indent tags on a line (from outside) */
                    gint line = gtk_side_pick(gtk_text_buffer_get_line_count(buf));
                    gint l1 = 1 + gtk_side_pick(6), l2 = 1 + gtk_side_pick(6);
                    g_string_append_printf(s, "indent tags %d %d on %d", l1, l2, line);
                    CALL(canvas_text_ensure_tags)(buf);
                    GtkTextIter ia, ib;
                    gtk_text_buffer_get_iter_at_line(buf, &ia, line);
                    ib = ia;
                    if (!gtk_text_iter_ends_line(&ib)) gtk_text_iter_forward_to_line_end(&ib);
                    gchar* n1 = g_strdup_printf("indent_%d", l1);
                    gchar* n2 = g_strdup_printf("indent_%d", l2);
                    if (gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buf), n1) != NULL)
                        gtk_text_buffer_apply_tag_by_name(buf, n1, &ia, &ib);
                    if (gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buf), n2) != NULL)
                        gtk_text_buffer_apply_tag_by_name(buf, n2, &ia, &ib);
                    g_free(n1);
                    g_free(n2);
                    gtk_text_buffer_place_cursor(buf, &ia);
                    gint step = gtk_side_pick(2) ? 1 : -1;
                    g_string_append_printf(s, " indent %d", step);
                    CALL(canvas_text_indent)(buf, step);
                    break;
                }
                case 8:
                    g_string_append_printf(s, "toggle checkbox %d", CALL(canvas_text_toggle_checkbox)(buf));
                    break;
                case 9:
                case 17: {
                    gdouble x = gtk_side_pick(400), y = gtk_side_pick(300);
                    if (gtk_side_pick(4) != 0) {
                        /* At the box of a line (a line with a box, often) */
                        gint lines = gtk_text_buffer_get_line_count(buf);
                        gint line = gtk_side_pick(lines), at = gtk_side_pick(8);
                        for (gint t = 0; t < lines && gtk_side_pick(4) != 0; t++) {
                            GtkTextIter ls, le;
                            gtk_text_buffer_get_iter_at_line(buf, &ls, (line + t) % lines);
                            le = ls;
                            if (!gtk_text_iter_ends_line(&le)) gtk_text_iter_forward_to_line_end(&le);
                            gchar* lt = gtk_text_iter_get_text(&ls, &le);
                            const gchar* box = strchr(lt, '[');
                            gboolean has = box != NULL;
                            if (has) at = MAX(0, (gint)g_utf8_pointer_to_offset(lt, box) + (gtk_side_pick(3) == 0 ? 3 : gtk_side_pick(6) - 1));
                            g_free(lt);
                            if (has) {
                                line = (line + t) % lines;
                                break;
                            }
                        }
                        GtkTextIter it;
                        gtk_text_buffer_get_iter_at_line(buf, &it, line);
                        gtk_text_iter_forward_chars(&it, at);
                        GdkRectangle r;
                        gtk_text_view_get_iter_location(GTK_TEXT_VIEW(view), &it, &r);
                        gint wx, wy;
                        gtk_text_view_buffer_to_window_coords(GTK_TEXT_VIEW(view), GTK_TEXT_WINDOW_WIDGET, r.x, r.y, &wx, &wy);
                        x = wx + 1;
                        y = wy + 2;
                    }
                    g_string_append_printf(s, "click %.0f,%.0f: %d", x, y,
                                           CALL(canvas_text_click_checkbox)(GTK_TEXT_VIEW(view), x, y));
                    break;
                }
                case 10: {
                    static const gchar* const PREFIXES[] = {"- ", "1. ", "- [ ] ", NULL};
                    const gchar* p = PREFIXES[gtk_side_pick(4)];
                    g_string_append_printf(s, "list %s", p != NULL ? p : "(null)");
                    CALL(canvas_text_insert_list)(buf, p);
                    break;
                }
                case 11:
                case 18:
                    if (gtk_side_pick(2)) {
                        /* At the end of a line first */
                        GtkTextIter it;
                        gtk_text_buffer_get_iter_at_line(buf, &it, gtk_side_pick(gtk_text_buffer_get_line_count(buf)));
                        if (!gtk_text_iter_ends_line(&it)) gtk_text_iter_forward_to_line_end(&it);
                        gtk_text_buffer_place_cursor(buf, &it);
                        g_string_append_printf(s, "at %d: ", gtk_text_iter_get_offset(&it));
                    }
                    g_string_append_printf(s, "enter %d", CALL(canvas_text_handle_enter)(GTK_TEXT_VIEW(view)));
                    break;
                default: {
                    static const guint STYLE_KEYS[] = {GDK_KEY_s, GDK_KEY_S, GDK_KEY_b, GDK_KEY_e, GDK_KEY_u};
                    guint key = gtk_side_pick(4) == 0 ? STYLE_KEYS[gtk_side_pick(G_N_ELEMENTS(STYLE_KEYS))]
                                                      : KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                    GdkModifierType mods = 0;
                    if (gtk_side_pick(3) != 0) mods |= GDK_CONTROL_MASK;
                    if (gtk_side_pick(3) == 0) mods |= GDK_SHIFT_MASK;
                    if (gtk_side_pick(3) == 0) mods |= GDK_ALT_MASK;
                    gboolean null_pending = gtk_side_pick(6) == 0;
                    g_string_append_printf(s, "key %x mods %x null %d: %d", key, mods, null_pending,
                                           CALL(canvas_text_key)(GTK_TEXT_VIEW(view), null_pending ? NULL : &pending,
                                                                 key, mods));
                    break;
                }
                }
                gtk_side_wait(win, 10);
            }
            g_string_append_printf(s, "\npending %x\n", pending);
            buffer_state(buf, s, pending);
            gchar* label = i < 0 ? g_strdup_printf("round %u build", round) : g_strdup_printf("round %u step %d", round, i);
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
    return gtk_side_main(argc, argv, "canvas_text", run);
}
