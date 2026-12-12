/* Differential test of search (tools/rust_difftest.sh src/search/search.c),
 * on the frame of gtk_side.h. The explorer tree, tree_nav, nav_keys and
 * panels are Rust on both sides.
 *
 * Each round: an AppData with a tree of random rows (names of mixed case,
 * accents, ß and İ, repeated across levels; some folders expanded) in a
 * scrolled window, a text view of a small random height whose buffer holds
 * random words (or nothing), both search bars (search_bar_new) under them,
 * the global mode random (Notepad, Vim, Emacs, Org). Random steps:
 * show_search (explorer or viewer, backward or not), text set in the open
 * bar's entry or typed into it a character at a time (into the closed one
 * too), the entry's keys (Enter, Shift+Enter, F3, Shift+F3, Escape, C-s,
 * C-r, C-g, a letter) sent to its key controller, the entry activated, the
 * Find Next / Find Prev / close buttons clicked, do_search,
 * do_viewer_search, search_again, hide_search, search_mode_changed after
 * the mode changed, search_clear_explorer, search_forget_viewer_match, a
 * row selected, the buffer's text replaced, the viewer scrolled, and
 * utf8_ci_find_from on random words. Compared after each step: both bars
 * (widget_dump: classes, prompt, echo and its place, buttons, entry text),
 * the selected row, the buffer's selection, the ranges and priorities of
 * the match tags, the viewer's scroll, which widget has the focus, the
 * return values; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "search/search.h"
#include "explorer/explorer_tree.h"
#include "explorer/tree_nav.h"
#include "gtk_side.h"

void c_search_init(AppData* app);
void c_search_free(AppData* app);
GtkWidget* c_search_bar_new(AppData* app, gboolean in_viewer);
void c_search_forget_viewer_match(AppData* app);
void c_show_search(AppData* app, gboolean from_viewer, gboolean backward);
void c_hide_search(AppData* app);
void c_search_mode_changed(AppData* app);
void c_search_clear_explorer(AppData* app);
void c_search_again(AppData* app, gint direction);
void c_do_search(AppData* app, gint direction);
gint c_utf8_ci_find_from(const gchar* hay, const gchar* needle, gint start);
void c_do_viewer_search(AppData* app, gint direction);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    GtkWidget* win;
    AppData* app;
    GtkWidget* bars[2]; /* explorer, viewer */
    GtkWidget* scroll;  /* of the text view */
} World;

static guint serial;

static const gchar* const WORDS[] = {"a", "ab", "Abc", "abc", "B", "straße", "STRASSE", "ss", "İx", "ix", "é", "É",
                                     "café", "CAFÉ", "x.c", "src", "Src", "aaa", "the", "The", "\t", "  "};

static gchar* some_text(gint words) {
    GString* s = g_string_new(NULL);
    for (gint i = 0; i < words; i++) {
        g_string_append(s, GTK_SIDE_SOME(WORDS));
        g_string_append(s, gtk_side_pick(6) == 0 ? "\n" : gtk_side_pick(4) == 0 ? "" : " ");
    }
    return g_string_free(s, FALSE);
}

/* A search term: a word, part of one, two, empty */
static gchar* some_term(GtkTextBuffer* buf, gboolean viewer) {
    switch (viewer && gtk_side_pick(2) ? 3 : gtk_side_pick(8)) {
    case 0: return g_strdup("");
    case 1: return some_text(2);
    case 2: return g_strdup("zz");
    case 3: { /* the buffer's first or last characters */
        GtkTextIter a, b;
        gtk_text_buffer_get_bounds(buf, &a, &b);
        gint n = 1 + gtk_side_pick(4);
        if (gtk_side_pick(2)) {
            b = a;
            gtk_text_iter_forward_chars(&b, n);
        } else {
            a = b;
            gtk_text_iter_backward_chars(&a, n);
        }
        return gtk_text_buffer_get_text(buf, &a, &b, FALSE);
    }
    default: return g_strdup(GTK_SIDE_SOME(WORDS));
    }
}

static void fill(ExplorerRow* parent, gint depth) {
    gint n = 1 + gtk_side_pick(depth == 0 ? (gtk_side_pick(3) == 0 ? 2 : 8) : 4);
    for (gint i = 0; i < n; i++) {
        gboolean container = depth < 2 && gtk_side_pick(3) == 0;
        gchar* name = gtk_side_pick(3) == 0 ? some_text(1 + gtk_side_pick(2)) : g_strdup(GTK_SIDE_SOME(WORDS));
        g_strstrip(name);
        gchar* path = g_strdup_printf("/p/%u", serial);
        gchar* label = g_strdup_printf("%s %u", name, serial++);
        ExplorerRow* row = container ? explorer_row_append_container(parent, "dir", name, label, path)
                                     : explorer_row_append(parent, "file", name, label, path);
        g_free(name);
        g_free(path);
        g_free(label);
        if (container) fill(row, depth + 1);
    }
}

static void all_rows(ExplorerRow* row, GPtrArray* out) {
    for (guint i = 0; i < explorer_row_n_children(row); i++) {
        ExplorerRow* c = explorer_row_child(row, i);
        g_ptr_array_add(out, c);
        all_rows(c, out);
    }
}

static ExplorerRow* some_row(World* w) {
    if (gtk_side_pick(10) == 0) return NULL;
    GPtrArray* rows = g_ptr_array_new();
    all_rows(explorer_tree_get_root(w->app->tree), rows);
    ExplorerRow* row = rows->len > 0 ? g_ptr_array_index(rows, gtk_side_pick((gint)rows->len)) : NULL;
    g_ptr_array_free(rows, TRUE);
    return row;
}

static GtkWidget* entry_of(World* w, gint k) {
    return widget_dump_nth(w->bars[k], GTK_TYPE_ENTRY, 0);
}

static void tag_ranges(GString* s, GtkTextBuffer* buf, const gchar* name) {
    GtkTextTag* tag = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buf), name);
    if (tag == NULL) {
        g_string_append_printf(s, " %s none", name);
        return;
    }
    g_string_append_printf(s, " %s prio %d:", name, gtk_text_tag_get_priority(tag));
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(buf, &it);
    if (!gtk_text_iter_starts_tag(&it, tag) && !gtk_text_iter_forward_to_tag_toggle(&it, tag)) return;
    for (gint n = 0; n < 30000; n++) {
        gint a = gtk_text_iter_get_offset(&it);
        if (!gtk_text_iter_forward_to_tag_toggle(&it, tag)) {
            g_string_append_printf(s, " %d-end", a);
            return;
        }
        g_string_append_printf(s, " %d-%d", a, gtk_text_iter_get_offset(&it));
        if (!gtk_text_iter_forward_to_tag_toggle(&it, tag)) return;
    }
}

static const gchar* focus_name(World* w) {
    GtkWidget* f = gtk_root_get_focus(GTK_ROOT(w->win));
    if (f == NULL) return "none";
    if (gtk_widget_is_ancestor(f, w->bars[0]) || f == w->bars[0]) return "explorer bar";
    if (gtk_widget_is_ancestor(f, w->bars[1]) || f == w->bars[1]) return "viewer bar";
    if (f == w->app->text_view) return "text view";
    if (f == w->app->tree_view || gtk_widget_is_ancestor(f, w->app->tree_view)) return "tree";
    return G_OBJECT_TYPE_NAME(f);
}

static gchar* state_of(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    ExplorerRow* sel = tree_nav_selected(w->app);
    g_string_append_printf(s, "selected %s focus %s\n", sel != NULL ? sel->label : "(null)", focus_name(w));
    GtkTextIter a, b;
    gtk_text_buffer_get_selection_bounds(w->app->buffer, &a, &b);
    g_string_append_printf(s, "sel %d-%d", gtk_text_iter_get_offset(&a), gtk_text_iter_get_offset(&b));
    tag_ranges(s, w->app->buffer, "viewer-search-match");
    tag_ranges(s, w->app->buffer, "viewer-search-current");
    GtkAdjustment* vadj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w->app->text_view));
    g_string_append_printf(s, "\nvadj %.1f %.1f\n", gtk_adjustment_get_value(vadj), gtk_adjustment_get_upper(vadj));
    for (gint k = 0; k < 2; k++) {
        gchar* d = widget_dump(w->bars[k]);
        g_string_append(s, d);
        g_free(d);
    }
    return g_string_free(s, FALSE);
}

/* The key controller of the entry (the one search_bar_new adds) */
static GtkEventController* keys_of(GtkWidget* entry) {
    GListModel* ctl = gtk_widget_observe_controllers(entry);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GtkEventController* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) && gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE) found = c;
        g_object_unref(c);
    }
    g_object_unref(ctl);
    return found;
}

static void set_buffer(World* w) {
    gint k = gtk_side_pick(10);
    gchar* text = k == 0 ? g_strdup("") : some_text(k == 1 ? 1200 + gtk_side_pick(400) : gtk_side_pick(200));
    if (gtk_side_pick(2)) g_strchomp(text);
    gtk_text_buffer_set_text(w->app->buffer, text, -1);
    g_free(text);
}

static void run(guint rounds) {
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    static const guint KEYS[][2] = {
        {GDK_KEY_Return, 0}, {GDK_KEY_Return, GDK_SHIFT_MASK}, {GDK_KEY_KP_Enter, 0}, {GDK_KEY_F3, 0},
        {GDK_KEY_F3, GDK_SHIFT_MASK}, {GDK_KEY_Escape, 0}, {GDK_KEY_s, GDK_CONTROL_MASK}, {GDK_KEY_r, GDK_CONTROL_MASK},
        {GDK_KEY_g, GDK_CONTROL_MASK}, {GDK_KEY_G, GDK_CONTROL_MASK | GDK_SHIFT_MASK}, {GDK_KEY_a, 0},
        {GDK_KEY_Return, GDK_CONTROL_MASK},
    };
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        serial = 0;
        w.app = g_new0(AppData, 1);
        w.app->default_editor_mode = gtk_side_pick(4);
        w.app->tree = explorer_tree_new();
        w.app->tree_view = explorer_tree_get_widget(w.app->tree);
        fill(explorer_tree_get_root(w.app->tree), 0);
        w.app->buffer = gtk_text_buffer_new(NULL);
        w.app->text_view = gtk_text_view_new_with_buffer(w.app->buffer);
        set_buffer(&w);
        CALL(search_init)(w.app);

        GtkWidget* hbox = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        GtkWidget* left = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        GtkWidget* right = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_hexpand(left, TRUE);
        gtk_widget_set_hexpand(right, TRUE);
        GtkWidget* tscroll = gtk_scrolled_window_new();
        gtk_widget_set_vexpand(tscroll, TRUE);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(tscroll), w.app->tree_view);
        w.scroll = gtk_scrolled_window_new();
        gtk_widget_set_vexpand(w.scroll, TRUE);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(w.scroll), w.app->text_view);
        gtk_box_append(GTK_BOX(left), tscroll);
        gtk_box_append(GTK_BOX(right), w.scroll);
        gint order = gtk_side_pick(2);
        for (gint i = 0; i < 2; i++) {
            gint k = order ? 1 - i : i;
            w.bars[k] = CALL(search_bar_new)(w.app, k);
        }
        gtk_box_append(GTK_BOX(left), w.bars[0]);
        gtk_box_append(GTK_BOX(right), w.bars[1]);
        gtk_box_append(GTK_BOX(hbox), left);
        gtk_box_append(GTK_BOX(hbox), right);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 500, 80 + gtk_side_pick(300));
        gtk_window_set_child(GTK_WINDOW(w.win), hbox);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state_of, &w);
        gtk_side_wait(w.win, 100);
        gchar* st = state_of(&w);
        gchar* label = g_strdup_printf("round %u build (mode %d)", round, w.app->default_editor_mode);
        gtk_side_record(label, st);
        g_free(label);
        g_free(st);
        gint steps = 5 + gtk_side_pick(30);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(31);
            GString* r = g_string_new(NULL);
            g_string_append_printf(r, "step %d: ", what);
            switch (what) {
            case 0:
            case 1:
            case 2: {
                gboolean v = gtk_side_pick(2), back = gtk_side_pick(3) == 0;
                CALL(show_search)(w.app, v, back);
                g_string_append_printf(r, "show %d %d", v, back);
                break;
            }
            case 3:
            case 4: {
                gint k = gtk_side_pick(5) == 0 ? gtk_side_pick(2) : -1;
                GtkWidget* entry = NULL;
                if (k < 0) { /* the open bar's, else the explorer's */
                    k = gtk_widget_get_visible(w.bars[1]) ? 1 : 0;
                }
                entry = entry_of(&w, k);
                ExplorerRow* sel = tree_nav_selected(w.app);
                gchar* term = k == 0 && sel != NULL && gtk_side_pick(3) == 0 ? g_strdup(sel->name) /* often its only match */
                                                                           : some_term(w.app->buffer, k == 1);
                gtk_editable_set_text(GTK_EDITABLE(entry), term);
                g_string_append_printf(r, "set text %d [%s]", k, term);
                g_free(term);
                break;
            }
            case 5:
            case 6: {
                gint k = gtk_widget_get_visible(w.bars[1]) ? 1 : 0;
                GtkWidget* entry = entry_of(&w, k);
                const gchar* word = GTK_SIDE_SOME(WORDS);
                gint n = 1 + gtk_side_pick(8);
                g_string_append_printf(r, "type %d [%.*s]", k, n, word);
                for (const gchar* p = word; *p != '\0' && p - word < n; p = g_utf8_next_char(p)) {
                    gint pos = -1;
                    gtk_editable_insert_text(GTK_EDITABLE(entry), p, (gint)(g_utf8_next_char(p) - p), &pos);
                    gtk_editable_set_position(GTK_EDITABLE(entry), -1);
                }
                break;
            }
            case 7:
            case 8:
            case 9: {
                gint k = gtk_side_pick(6) == 0 ? gtk_side_pick(2) : gtk_widget_get_visible(w.bars[1]) ? 1 : 0;
                gint key = gtk_side_pick(G_N_ELEMENTS(KEYS));
                gboolean handled = FALSE;
                g_signal_emit_by_name(keys_of(entry_of(&w, k)), "key-pressed", KEYS[key][0], 0, KEYS[key][1], &handled);
                g_string_append_printf(r, "key %d in %d: %d", key, k, handled);
                break;
            }
            case 10: {
                gint k = gtk_side_pick(2);
                g_signal_emit_by_name(entry_of(&w, k), "activate");
                g_string_append_printf(r, "activate %d", k);
                break;
            }
            case 11: {
                gint k = gtk_side_pick(2), b = gtk_side_pick(3);
                g_signal_emit_by_name(widget_dump_nth(w.bars[k], GTK_TYPE_BUTTON, b), "clicked");
                g_string_append_printf(r, "button %d of %d", b, k);
                break;
            }
            case 12: {
                gint d = gtk_side_pick(2) ? 1 : -1;
                CALL(do_search)(w.app, d);
                g_string_append_printf(r, "do_search %d", d);
                break;
            }
            case 13: {
                gint d = gtk_side_pick(2) ? 1 : -1;
                CALL(do_viewer_search)(w.app, d);
                g_string_append_printf(r, "do_viewer_search %d", d);
                break;
            }
            case 14:
            case 24:
            case 25:
            case 26: {
                /* a few times in a row (n, C-s held): around the end */
                gint d = gtk_side_pick(2) ? 1 : -1, times = 1 + gtk_side_pick(5);
                g_string_append_printf(r, "again %d x%d", d, times);
                for (gint t = 0; t < times; t++) {
                    CALL(search_again)(w.app, d);
                    if (t + 1 < times) {
                        gtk_side_settle(w.win);
                        gchar* mid = state_of(&w);
                        g_string_append_printf(r, "\n(%d) %s", t, mid);
                        g_free(mid);
                    }
                }
                break;
            }
            case 29:
            case 30: { /* the bar opened and a text typed in one go */
                gboolean v = gtk_side_pick(3) != 0, back = gtk_side_pick(3) == 0;
                CALL(show_search)(w.app, v, back);
                ExplorerRow* sel = tree_nav_selected(w.app);
                gchar* term = !v && sel != NULL && gtk_side_pick(2) ? g_strdup(sel->name) : some_term(w.app->buffer, v);
                gtk_editable_set_text(GTK_EDITABLE(entry_of(&w, v)), term);
                g_string_append_printf(r, "show %d %d and [%s]", v, back, term);
                g_free(term);
                break;
            }
            case 27:
            case 15:
                CALL(hide_search)(w.app);
                g_string_append(r, "hide");
                break;
            case 16:
                w.app->default_editor_mode = gtk_side_pick(4);
                CALL(search_mode_changed)(w.app);
                g_string_append_printf(r, "mode %d", w.app->default_editor_mode);
                break;
            case 17:
                CALL(search_clear_explorer)(w.app);
                g_string_append(r, "clear explorer");
                break;
            case 18:
                CALL(search_forget_viewer_match)(w.app);
                g_string_append(r, "forget");
                break;
            case 19: {
                ExplorerRow* row = some_row(&w);
                select_row(w.app, row);
                g_string_append_printf(r, "select %s", row != NULL ? row->label : "(null)");
                break;
            }
            case 20:
                set_buffer(&w);
                if (gtk_side_pick(2)) CALL(search_forget_viewer_match)(w.app);
                g_string_append(r, "buffer");
                break;
            case 21: {
                GtkAdjustment* vadj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w.app->text_view));
                gtk_adjustment_set_value(vadj, gtk_side_pick(400));
                g_string_append(r, "scroll");
                break;
            }
            case 22: {
                gchar* hay = some_text(gtk_side_pick(8));
                gint kind = gtk_side_pick(4);
                gchar* needle = kind == 0 ? g_strdup("") : kind == 1 ? some_text(1)
                                : g_utf8_strup(g_utf8_offset_to_pointer(hay, MAX(0, (glong)g_utf8_strlen(hay, -1) - 1 - gtk_side_pick(3))), -1);
                gint start = gtk_side_pick(10) - 2;
                gint found = CALL(utf8_ci_find_from)(hay, needle, start);
                g_string_append_printf(r, "find [%s] in [%s] from %d: %d", needle, hay, start, found);
                g_free(hay);
                g_free(needle);
                break;
            }
            default: {
                /* a folder expanded or collapsed */
                ExplorerRow* row = some_row(&w);
                if (row != NULL && row->children != NULL) {
                    gboolean e = gtk_side_pick(2);
                    explorer_tree_set_expanded(w.app->tree, row, e);
                    g_string_append_printf(r, "expand %s %d", row->label, e);
                }
                break;
            }
            }
            gtk_side_settle(w.win);
            g_string_append_c(r, '\n');
            st = state_of(&w);
            g_string_append(r, st);
            g_free(st);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, r->str);
            g_free(label);
            g_string_free(r, TRUE);
        }
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        CALL(search_free)(w.app);
        g_object_unref(w.app->buffer);
        g_object_unref(w.app->tree);
        g_free(w.app);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "search", run);
}
