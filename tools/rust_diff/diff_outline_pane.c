/* Differential test of outline_pane (tools/rust_difftest.sh
 * src/widgets/outline_pane.c), on the frame of gtk_side.h (each side in a
 * process and an X server of its own; keys and clicks through XTest with
 * xdotool).
 *
 * Each round: a window of random size, a text view as the content, a box
 * below it (a command line host), the pane between, its width shared (0 or
 * a width), a loading text. The callbacks record their calls; the cursor
 * line and the mode (Notepad, Vim, Emacs) are the world's. Then random
 * steps: entries given (symbols of random kinds, names, details,
 * containers, declarations, or headings of random levels; none at times);
 * shown, hidden; placed; the cursor moved and followed; the list focused
 * and keys typed (the keys of each mode, sequences, a name searched,
 * Enter, Escape, s, c, q, panel keys); a row clicked; the header's buttons
 * clicked; the search bar moved to the host or back; a footer; the handle
 * dragged; the mode changed; the pane detached (keys then do nothing).
 * Compared after each step: the rows bound (indent, expander, name, its
 * classes, detail, tooltip), the number of rows, the selection, the scroll
 * position; the header (title, its tooltip, the buttons shown, sensitive,
 * their tooltips); the page shown (list or empty) and the empty text; the
 * search bar (shown, where, classes, prompt, text, message and its
 * classes); the handle's position, the width shared; has_entries, shown,
 * has_focus, grouped; the focus; the callbacks' calls; every message
 * logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "widgets/outline_pane.h"
#include "gtk_side.h"

OutlinePane* c_outline_pane_new(GtkWidget* content, gint* width, const gchar* loading,
                                const OutlinePaneCallbacks* callbacks, gpointer data);
GtkWidget* c_outline_pane_widget(OutlinePane* pane);
void c_outline_pane_detach(OutlinePane* pane);
void c_outline_pane_set_entries(OutlinePane* pane, GPtrArray* entries, gboolean headings, const gchar* source);
gboolean c_outline_pane_has_entries(OutlinePane* pane);
void c_outline_pane_follow_cursor(OutlinePane* pane);
void c_outline_pane_set_shown(OutlinePane* pane, gboolean shown);
void c_outline_pane_place(OutlinePane* pane);
gboolean c_outline_pane_shown(OutlinePane* pane);
void c_outline_pane_focus(OutlinePane* pane);
gboolean c_outline_pane_has_focus(OutlinePane* pane);
GtkWidget* c_outline_pane_list(OutlinePane* pane);
gboolean c_outline_pane_grouped(OutlinePane* pane);
void c_outline_pane_set_footer(OutlinePane* pane, GtkWidget* footer);
GtkWidget* c_outline_pane_search_bar(OutlinePane* pane);
void c_outline_pane_set_search_host(OutlinePane* pane, GtkWidget* host);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const NAMES[] = {"main", "parse", "Parser", "init", "draw_line", "drawLine", "x", "Élan",
                                     "count", "PARSE_MAX", "node", "free_all", "Tree", "read"};
static const gchar* const DETAILS[] = {NULL, NULL, "int (void)", "char*", "struct", "(a, b)"};

typedef struct {
    GtkWidget* win;
    GtkWidget* content;
    GtkWidget* host;
    OutlinePane* pane;
    gint width;
    gint cursor;
    gint style;
    gboolean detached;
    GPtrArray* entries;
} World;

static GString* calls;

static void cb_go_to(gpointer data, const CodeOutlineEntry* e) {
    (void)data;
    g_string_append_printf(calls, "go_to %s %d; ", e->name, e->line);
}
static gint cb_cursor_line(gpointer data) {
    return ((World*)data)->cursor;
}
static void cb_escape(gpointer data) {
    (void)data;
    g_string_append(calls, "escape; ");
}
static void cb_close(gpointer data) {
    (void)data;
    g_string_append(calls, "close; ");
}
static NavStyle cb_nav_style(gpointer data) {
    return (NavStyle)((World*)data)->style;
}
static void cb_panel_action(gpointer data, NavAction action) {
    (void)data;
    g_string_append_printf(calls, "panel %d; ", action);
}
static void cb_sort_changed(gpointer data) {
    (void)data;
    g_string_append(calls, "sort_changed; ");
}

static GPtrArray* some_entries(gboolean headings) {
    GPtrArray* a = code_outline_entries_new();
    gint n = gtk_side_pick(10) == 0 ? 0 : 1 + gtk_side_pick(40);
    gint line = 0;
    for (gint i = 0; i < n; i++) {
        line += gtk_side_pick(4);
        if (headings) {
            gchar* text = g_strdup_printf("%s %d", GTK_SIDE_SOME(NAMES), i);
            CodeOutlineEntry* e = code_outline_heading_new(text, 1 + gtk_side_pick(4), line);
            g_free(text);
            if (e != NULL) g_ptr_array_add(a, e);
            continue;
        }
        const gchar* container = gtk_side_pick(4) == 0 && i > 0 ? GTK_SIDE_SOME(NAMES) : NULL;
        CodeOutlineEntry* e = code_outline_entry_new(GTK_SIDE_SOME(NAMES), GTK_SIDE_SOME(DETAILS), container,
                                                     (CodeSymbolKind)gtk_side_pick(12), line, gtk_side_pick(8));
        e->declaration = gtk_side_pick(6) == 0;
        g_ptr_array_add(a, e);
    }
    code_outline_sort(a);
    return a;
}

static const gchar* widget_name(GtkWidget* w) {
    return w == NULL ? "-" : G_OBJECT_TYPE_NAME(w);
}

static void dump_classes(GString* s, GtkWidget* w) {
    gchar** classes = gtk_widget_get_css_classes(w);
    g_string_append_c(s, '[');
    for (gint i = 0; classes[i] != NULL; i++) g_string_append_printf(s, "%s%s", i ? " " : "", classes[i]);
    g_string_append_c(s, ']');
    g_strfreev(classes);
}

static const gchar* tip(GtkWidget* w) {
    const gchar* t = gtk_widget_get_tooltip_text(w);
    return t != NULL ? t : "-";
}

/* The panel: the end child of the paned */
static GtkWidget* panel_of(World* w) {
    return gtk_paned_get_end_child(GTK_PANED(CALL(outline_pane_widget)(w->pane)));
}

static void dump_rows(World* w, GString* s, GtkWidget* list) {
    GtkSelectionModel* model = gtk_list_view_get_model(GTK_LIST_VIEW(list));
    guint n = model != NULL ? g_list_model_get_n_items(G_LIST_MODEL(model)) : 0;
    guint sel = model != NULL ? gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(model)) : 0;
    g_string_append_printf(s, "rows %u selected %d\n", n, (gint)sel);
    for (guint i = 0; i < n; i++) {
        GtkTreeListRow* row = g_list_model_get_item(G_LIST_MODEL(model), i);
        g_string_append_printf(s, " %u: depth %u expandable %d expanded %d\n", i, gtk_tree_list_row_get_depth(row),
                               gtk_tree_list_row_is_expandable(row), gtk_tree_list_row_get_expanded(row));
        g_object_unref(row);
    }
    (void)w;
    /* The rows bound: their widgets */
    for (GtkWidget* c = gtk_widget_get_first_child(list); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* expander = gtk_widget_get_first_child(c);
        if (!GTK_IS_TREE_EXPANDER(expander)) continue;
        GtkWidget* box = gtk_tree_expander_get_child(GTK_TREE_EXPANDER(expander));
        GtkTreeListRow* row = gtk_tree_expander_get_list_row(GTK_TREE_EXPANDER(expander));
        if (box == NULL || row == NULL) continue;
        GtkWidget* name = gtk_widget_get_first_child(box);
        GtkWidget* detail = gtk_widget_get_next_sibling(name);
        g_string_append_printf(s, " row %u '%s' ", gtk_tree_list_row_get_position(row),
                               gtk_label_get_text(GTK_LABEL(name)));
        dump_classes(s, name);
        g_string_append_printf(s, " '%s' tip %s\n", gtk_label_get_text(GTK_LABEL(detail)), tip(box));
    }
    GtkAdjustment* adj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(list));
    g_string_append_printf(s, "scroll %.0f of %.0f\n", adj != NULL ? gtk_adjustment_get_value(adj) : -1.0,
                           adj != NULL ? gtk_adjustment_get_upper(adj) : -1.0);
}

static void dump_search(World* w, GString* s) {
    GtkWidget* bar = CALL(outline_pane_search_bar)(w->pane);
    GtkWidget* parent = gtk_widget_get_parent(bar);
    GtkWidget* row = gtk_widget_get_first_child(bar);
    GtkWidget* prompt = gtk_widget_get_first_child(row);
    GtkWidget* entry = gtk_widget_get_next_sibling(prompt);
    GtkWidget* echo = gtk_widget_get_next_sibling(row);
    g_string_append_printf(s, "search: visible %d in %s ", gtk_widget_get_visible(bar),
                           parent == w->host ? "host" : parent == panel_of(w) ? "panel" : "?");
    dump_classes(s, bar);
    g_string_append_printf(s, " prompt '%s' ", gtk_label_get_text(GTK_LABEL(prompt)));
    dump_classes(s, prompt);
    g_string_append_printf(s, " margin %d entry '%s' ", gtk_widget_get_margin_end(prompt),
                           gtk_editable_get_text(GTK_EDITABLE(entry)));
    dump_classes(s, entry);
    g_string_append_printf(s, " echo %d '%s' ", gtk_widget_get_visible(echo), gtk_label_get_text(GTK_LABEL(echo)));
    dump_classes(s, echo);
    g_string_append_c(s, '\n');
}

static void light_state(World* w, GString* s) {
    GtkWidget* paned = CALL(outline_pane_widget)(w->pane);
    GtkWidget* panel = panel_of(w);
    GtkWidget* header = gtk_widget_get_first_child(panel);
    GtkWidget* title = gtk_widget_get_first_child(header);
    GtkWidget* sort = gtk_widget_get_next_sibling(title);
    GtkWidget* collapse = gtk_widget_get_next_sibling(sort);
    GtkWidget* stack = gtk_widget_get_next_sibling(header);
    g_string_append_printf(s, "panel %d pos %d width %d title '%s' tip %s\n", gtk_widget_get_visible(panel),
                           gtk_paned_get_position(GTK_PANED(paned)), w->width, gtk_label_get_text(GTK_LABEL(title)),
                           tip(title));
    g_string_append_printf(s, "sort %d %s collapse %d %d %s\n", gtk_widget_get_visible(sort), tip(sort),
                           gtk_widget_get_visible(collapse), gtk_widget_get_sensitive(collapse), tip(collapse));
    GtkWidget* empty = gtk_stack_get_child_by_name(GTK_STACK(stack), "empty");
    g_string_append_printf(s, "page %s empty '%s'\n", gtk_stack_get_visible_child_name(GTK_STACK(stack)),
                           gtk_label_get_text(GTK_LABEL(empty)));
    dump_rows(w, s, CALL(outline_pane_list)(w->pane));
    dump_search(w, s);
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(w->win));
    g_string_append_printf(s, "focus %s%s\n", widget_name(focus),
                           focus == NULL ? ""
                           : gtk_widget_is_ancestor(focus, CALL(outline_pane_list)(w->pane)) ||
                                   focus == CALL(outline_pane_list)(w->pane)
                               ? " (list)"
                               : "");
}

static gchar* watch_state(gpointer data) {
    GString* s = g_string_new(NULL);
    light_state(data, s);
    return g_string_free(s, FALSE);
}

static void state(World* w, GString* s) {
    light_state(w, s);
    g_string_append_printf(s, "has_entries %d shown %d has_focus %d grouped %d\ncalls: %s\n",
                           CALL(outline_pane_has_entries)(w->pane), CALL(outline_pane_shown)(w->pane),
                           CALL(outline_pane_has_focus)(w->pane), CALL(outline_pane_grouped)(w->pane), calls->str);
    g_string_truncate(calls, 0);
}

static void build(World* w) {
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    w->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w->win), 500 + gtk_side_pick(300), 250 + gtk_side_pick(300));
    GtkWidget* outer = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    w->content = gtk_text_view_new();
    w->width = gtk_side_pick(3) == 0 ? 0 : 100 + gtk_side_pick(200);
    w->style = gtk_side_pick(3);
    w->cursor = -1;
    OutlinePaneCallbacks cb = {cb_go_to, cb_cursor_line, cb_escape, cb_close, cb_nav_style,
                               gtk_side_pick(4) ? cb_panel_action : NULL, gtk_side_pick(3) ? cb_sort_changed : NULL};
    if (gtk_side_pick(5) == 0) cb.nav_style = NULL;
    w->pane = CALL(outline_pane_new)(w->content, &w->width, gtk_side_pick(2) ? "Loading…" : "", &cb, w);
    gtk_box_append(GTK_BOX(outer), CALL(outline_pane_widget)(w->pane));
    w->host = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(outer), w->host);
    gtk_window_set_child(GTK_WINDOW(w->win), outer);
    if (gtk_side_pick(6)) CALL(outline_pane_set_shown)(w->pane, TRUE);
    if (gtk_side_pick(6)) {
        gboolean headings = gtk_side_pick(4) == 0;
        w->entries = some_entries(headings);
        CALL(outline_pane_set_entries)(w->pane, w->entries, headings, gtk_side_pick(2) ? "ctags" : NULL);
    }
    gtk_window_present(GTK_WINDOW(w->win));
    gtk_side_wait(w->win, 150);
    const gchar* focus[] = {"windowfocus", "--sync", "%w", NULL};
    gtk_side_xdotool(w->win, focus);
    gtk_side_wait(w->win, 30);
    gtk_side_set_state(watch_state, w);
}

static void destroy(World* w) {
    gtk_side_set_state(NULL, NULL);
    CALL(outline_pane_detach)(w->pane);
    gtk_window_destroy(GTK_WINDOW(w->win));
    gtk_side_wait(NULL, 30);
    g_clear_pointer(&w->entries, g_ptr_array_unref);
}

/* Keys of each mode; NULL ends a sequence */
static const gchar* const KEYS[] = {
    "Down", "Up", "Home", "End", "ctrl+Home", "ctrl+End", "Page_Down", "Page_Up", "Left", "Right", "Return",
    "Escape", "s", "c", "q", "j", "k", "h", "l", "g", "G", "z", "t", "b", "slash", "n", "N", "F3", "shift+F3",
    "ctrl+f", "ctrl+s", "ctrl+r", "ctrl+n", "ctrl+p", "ctrl+l", "ctrl+g", "ctrl+w", "ctrl+x", "o", "F6", "shift+F6",
    "ctrl+Page_Down", "ctrl+Page_Up", "ctrl+F4", "question", "alt+v", "ctrl+v", "alt+less", "alt+greater", "a", "r",
    "i", "e", "BackSpace", "space"};

static void type_keys(World* w, GString* s, gint n) {
    for (gint i = 0; i < n; i++) {
        const gchar* key = GTK_SIDE_SOME(KEYS);
        g_string_append_printf(s, "%s ", key);
        const gchar* args[] = {"key", "--clearmodifiers", key, NULL};
        gtk_side_xdotool(w->win, args);
        gtk_side_settle(w->win);
    }
}

/* A search typed: its opening key in the mode, a part of a name, then
 * keys of the bar */
static void type_search(World* w, GString* s) {
    static const gchar* const OPEN[] = {"slash", "question", "ctrl+s", "ctrl+r", "ctrl+f"};
    static const gchar* const TERMS[] = {"ar", "dra", "e", "zz", "PARSE", "é", "x", "Tre", "main"};
    static const gchar* const BAR[] = {"Return", "Escape", "ctrl+g", "ctrl+s", "ctrl+r", "F3", "shift+F3",
                                       "BackSpace", "n", "ctrl+s", "ctrl+s", "ctrl+r"};
    const gchar* open = GTK_SIDE_SOME(OPEN);
    const gchar* term = GTK_SIDE_SOME(TERMS);
    gint n = gtk_side_pick(4);
    g_string_append_printf(s, "search %s '%s' then", open, term);
    const gchar* k1[] = {"key", "--clearmodifiers", open, NULL};
    gtk_side_xdotool(w->win, k1);
    gtk_side_settle(w->win);
    const gchar* t[] = {"type", "--delay", "30", term, NULL};
    gtk_side_xdotool(w->win, t);
    gtk_side_settle(w->win);
    for (gint i = 0; i < n; i++) {
        const gchar* key = GTK_SIDE_SOME(BAR);
        g_string_append_printf(s, " %s", key);
        const gchar* k[] = {"key", "--clearmodifiers", key, NULL};
        gtk_side_xdotool(w->win, k);
        gtk_side_settle(w->win);
    }
}

static void click_at(World* w, GtkWidget* widget, gdouble x, gdouble y) {
    gint wx, wy;
    if (widget == NULL || !gtk_widget_get_mapped(widget) || !gtk_side_window_point(widget, x, y, &wx, &wy)) return;
    gchar* sx = g_strdup_printf("%d", wx);
    gchar* sy = g_strdup_printf("%d", wy);
    const gchar* move[] = {"mousemove", "--window", "%w", sx, sy, NULL};
    gtk_side_xdotool(w->win, move);
    gtk_side_settle(w->win);
    const gchar* click[] = {"click", "1", NULL};
    gtk_side_xdotool(w->win, click);
    gtk_side_settle(w->win);
    const gchar* away[] = {"mousemove", "--window", "%w", "1", "1", NULL};
    gtk_side_xdotool(w->win, away);
    gtk_side_settle(w->win);
    g_free(sx);
    g_free(sy);
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        build(&w);
        GString* s = g_string_new("build\n");
        state(&w, s);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 8 + gtk_side_pick(12);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(21);
            g_string_append_printf(s, "step %d: ", what);
            if (w.detached && what >= 10) what = 6; /* after a detach: keys only, then the next round */
            switch (what) {
            case 0:
            case 1: { /* entries */
                gboolean headings = gtk_side_pick(3) == 0;
                g_clear_pointer(&w.entries, g_ptr_array_unref);
                w.entries = some_entries(headings);
                g_string_append_printf(s, "entries %u headings %d", w.entries->len, headings);
                if (!w.detached) {
                    CALL(outline_pane_set_entries)(w.pane, w.entries, headings, gtk_side_pick(2) ? "ctags" : NULL);
                }
                gtk_side_settle(w.win);
                break;
            }
            case 2: { /* shown or hidden */
                gboolean shown = gtk_side_pick(4) != 0;
                g_string_append_printf(s, "shown %d", shown);
                CALL(outline_pane_set_shown)(w.pane, shown);
                gtk_side_settle(w.win);
                break;
            }
            case 3: /* the shared width changed elsewhere, placed */
                w.width = gtk_side_pick(3) == 0 ? 50 : 100 + gtk_side_pick(250);
                g_string_append_printf(s, "width %d placed", w.width);
                CALL(outline_pane_place)(w.pane);
                gtk_side_settle(w.win);
                break;
            case 4: /* the cursor moved, followed */
                w.cursor = (gint)gtk_side_pick(130) - 5;
                g_string_append_printf(s, "cursor %d", w.cursor);
                if (!w.detached) CALL(outline_pane_follow_cursor)(w.pane);
                gtk_side_settle(w.win);
                break;
            case 5:
            case 6:
            case 7: /* keys in the list */
                g_string_append(s, "keys ");
                if (!w.detached) CALL(outline_pane_focus)(w.pane);
                gtk_side_settle(w.win);
                type_keys(&w, s, 1 + gtk_side_pick(5));
                break;
            case 8:
            case 9: /* a search */
                if (!w.detached) CALL(outline_pane_focus)(w.pane);
                gtk_side_settle(w.win);
                type_search(&w, s);
                break;
            case 10: { /* a row clicked */
                GtkWidget* list = CALL(outline_pane_list)(w.pane);
                gint k = gtk_side_pick(12);
                g_string_append_printf(s, "click row %d", k);
                GtkWidget* c = gtk_widget_get_first_child(list);
                for (gint j = 0; j < k && c != NULL; j++) c = gtk_widget_get_next_sibling(c);
                if (c != NULL) click_at(&w, c, gtk_widget_get_width(c) * 0.6, gtk_widget_get_height(c) / 2.0);
                break;
            }
            case 11: { /* a button of the header */
                gint k = gtk_side_pick(3);
                g_string_append_printf(s, "header button %d", k);
                GtkWidget* b = gtk_widget_get_next_sibling(gtk_widget_get_first_child(
                    gtk_widget_get_first_child(panel_of(&w))));
                for (gint j = 0; j < k && b != NULL; j++) b = gtk_widget_get_next_sibling(b);
                if (b != NULL && gtk_widget_get_visible(b)) g_signal_emit_by_name(b, "clicked");
                gtk_side_settle(w.win);
                break;
            }
            case 12: { /* the search bar's host */
                gboolean host = gtk_side_pick(2);
                g_string_append_printf(s, "search host %d", host);
                CALL(outline_pane_set_search_host)(w.pane, host ? w.host : NULL);
                gtk_side_settle(w.win);
                break;
            }
            case 13: /* a footer */
                g_string_append(s, "footer");
                CALL(outline_pane_set_footer)(w.pane, gtk_label_new("footer"));
                gtk_side_settle(w.win);
                break;
            case 14: { /* the handle dragged */
                GtkWidget* paned = CALL(outline_pane_widget)(w.pane);
                gint by = (gint)gtk_side_pick(161) - 80;
                g_string_append_printf(s, "drag by %d", by);
                GtkWidget* handle = gtk_widget_get_next_sibling(gtk_widget_get_first_child(paned));
                gint wx, wy;
                if (handle == NULL || !gtk_widget_get_mapped(handle) ||
                    !gtk_side_window_point(handle, gtk_widget_get_width(handle) / 2.0, 30, &wx, &wy)) {
                    break;
                }
                gchar* sx = g_strdup_printf("%d", wx);
                gchar* sy = g_strdup_printf("%d", wy);
                gchar* d = g_strdup_printf("%d", by);
                const gchar* move[] = {"mousemove", "--window", "%w", sx, sy, NULL};
                gtk_side_xdotool(w.win, move);
                gtk_side_settle(w.win);
                const gchar* down[] = {"mousedown", "1", NULL};
                gtk_side_xdotool(NULL, down);
                gtk_side_settle(w.win);
                const gchar* rel[] = {"mousemove_relative", "--", d, "0", NULL};
                gtk_side_xdotool(NULL, rel);
                gtk_side_settle(w.win);
                const gchar* up[] = {"mouseup", "1", NULL};
                gtk_side_xdotool(NULL, up);
                gtk_side_settle(w.win);
                const gchar* away[] = {"mousemove", "--window", "%w", "1", "1", NULL};
                gtk_side_xdotool(w.win, away);
                gtk_side_settle(w.win);
                g_free(sx);
                g_free(sy);
                g_free(d);
                break;
            }
            case 15:
                if (!w.detached && gtk_side_pick(2)) { /* Vim: down some rows, then h until the top */
                    w.style = NAV_STYLE_VIM;
                    g_string_append(s, "climb ");
                    CALL(outline_pane_focus)(w.pane);
                    gtk_side_settle(w.win);
                    static const gchar* const DOWN[] = {"j", NULL};
                    static const gchar* const UP[] = {"h", NULL};
                    gint down = 1 + gtk_side_pick(10), up = 2 + gtk_side_pick(3);
                    for (gint k = 0; k < down; k++) {
                        const gchar* key[] = {"key", "--clearmodifiers", DOWN[0], NULL};
                        gtk_side_xdotool(w.win, key);
                        gtk_side_settle(w.win);
                    }
                    for (gint k = 0; k < up; k++) {
                        const gchar* key[] = {"key", "--clearmodifiers", UP[0], NULL};
                        gtk_side_xdotool(w.win, key);
                        gtk_side_settle(w.win);
                    }
                    g_string_append_printf(s, "j x%d h x%d", down, up);
                    break;
                }
                /* fall through */
            case 16:
                if (!w.detached && w.entries != NULL && gtk_side_pick(2)) {
                    /* Emacs: a name no other name holds, then C-s on it
                     * again (the search wraps onto its only match) */
                    const gchar* unique = NULL;
                    for (guint k = 0; k < w.entries->len && unique == NULL; k++) {
                        const CodeOutlineEntry* e = g_ptr_array_index(w.entries, k);
                        gchar* fe = g_utf8_casefold(e->name, -1);
                        gboolean alone = TRUE;
                        for (guint j = 0; j < w.entries->len && alone; j++) {
                            const CodeOutlineEntry* o = g_ptr_array_index(w.entries, j);
                            gchar* fo = g_utf8_casefold(o->name, -1);
                            if (j != k && strstr(fo, fe) != NULL) alone = FALSE;
                            g_free(fo);
                        }
                        g_free(fe);
                        if (alone) unique = e->name;
                    }
                    if (unique != NULL) {
                        w.style = NAV_STYLE_EMACS;
                        g_string_append_printf(s, "emacs search of '%s' then C-s twice", unique);
                        CALL(outline_pane_focus)(w.pane);
                        gtk_side_settle(w.win);
                        const gchar* open[] = {"key", "--clearmodifiers", "ctrl+s", NULL};
                        gtk_side_xdotool(w.win, open);
                        gtk_side_settle(w.win);
                        const gchar* t[] = {"type", "--delay", "30", unique, NULL};
                        gtk_side_xdotool(w.win, t);
                        gtk_side_settle(w.win);
                        for (gint k = 0; k < 2; k++) {
                            gtk_side_xdotool(w.win, open);
                            gtk_side_settle(w.win);
                        }
                        break;
                    }
                }
                /* fall through */
            case 17: /* the mode */
                w.style = gtk_side_pick(3);
                g_string_append_printf(s, "style %d", w.style);
                break;
            case 18: /* the content focused */
                g_string_append(s, "content focused");
                gtk_widget_grab_focus(w.content);
                gtk_side_settle(w.win);
                break;
            case 19:
                if (gtk_side_pick(4) == 0) { /* detached: no more calls of the owner but keys */
                    g_string_append(s, "detach");
                    CALL(outline_pane_detach)(w.pane);
                    CALL(outline_pane_detach)(NULL);
                    w.detached = TRUE;
                    break;
                }
                /* fall through */
            default: /* the list focused, a sequence of moves */
                g_string_append(s, "moves ");
                if (!w.detached) CALL(outline_pane_focus)(w.pane);
                gtk_side_settle(w.win);
                type_keys(&w, s, 3 + gtk_side_pick(6));
                break;
            }
            g_string_append_c(s, '\n');
            state(&w, s);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        destroy(&w);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "outline_pane", run);
}
