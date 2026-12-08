/* Unit tests of outline_pane (rust/lookin/src/widgets/outline_pane.rs and
 * outline_keys.rs): symbols grouped by kind and in file order (s), the
 * headings, the rows collapsed (c) and kept collapsed across a refresh,
 * the cursor followed (the entry gone to when several share a line), the
 * keys of a mode (Vim moves, Escape, q), the search bar of each mode (the
 * match, the wrap, the failure, Escape back to where it started), the bar
 * moved to a host, a detached pane. Keys go to the key controllers as GTK
 * would send them. Needs a display: skipped without one. */
#include "widgets/outline_pane.h"
#include "display_test.h"

typedef struct {
    GtkWidget* win;
    GtkWidget* outer;
    GtkWidget* host;
    OutlinePane* pane;
    gint width;
    gint cursor;
    NavStyle style;
    GString* calls;
    GPtrArray* entries;
} World;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void cb_go_to(gpointer data, const CodeOutlineEntry* e) {
    g_string_append_printf(((World*)data)->calls, "go_to %s;", e->name);
}
static gint cb_cursor_line(gpointer data) {
    return ((World*)data)->cursor;
}
static void cb_escape(gpointer data) {
    g_string_append(((World*)data)->calls, "escape;");
}
static void cb_close(gpointer data) {
    g_string_append(((World*)data)->calls, "close;");
}
static NavStyle cb_nav_style(gpointer data) {
    return ((World*)data)->style;
}
static void cb_panel_action(gpointer data, NavAction action) {
    g_string_append_printf(((World*)data)->calls, "panel %d;", action);
}
static void cb_sort_changed(gpointer data) {
    g_string_append(((World*)data)->calls, "sort;");
}

static const OutlinePaneCallbacks CALLBACKS = {cb_go_to,        cb_cursor_line,  cb_escape,      cb_close,
                                               cb_nav_style,    cb_panel_action, cb_sort_changed};

/* parse (function, 0), Parser (type, 2), read (method of Parser, 4),
 * main (function, 8), draw (function, 8, column 10) */
static GPtrArray* symbols(void) {
    GPtrArray* a = code_outline_entries_new();
    g_ptr_array_add(a, code_outline_entry_new("parse", "int (void)", NULL, CODE_SYM_FUNCTION, 0, 0));
    g_ptr_array_add(a, code_outline_entry_new("Parser", NULL, NULL, CODE_SYM_TYPE, 2, 0));
    g_ptr_array_add(a, code_outline_entry_new("read", NULL, "Parser", CODE_SYM_METHOD, 4, 0));
    g_ptr_array_add(a, code_outline_entry_new("main", NULL, NULL, CODE_SYM_FUNCTION, 8, 0));
    g_ptr_array_add(a, code_outline_entry_new("draw", NULL, NULL, CODE_SYM_FUNCTION, 8, 10));
    code_outline_sort(a);
    return a;
}

static World* world(void) {
    World* w = g_new0(World, 1);
    w->calls = g_string_new(NULL);
    w->cursor = -1;
    w->style = NAV_STYLE_VIM;
    w->outer = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_size_request(w->outer, 600, 400);
    w->pane = outline_pane_new(gtk_text_view_new(), &w->width, "Loading", &CALLBACKS, w);
    gtk_box_append(GTK_BOX(w->outer), outline_pane_widget(w->pane));
    w->host = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(w->outer), w->host);
    outline_pane_set_shown(w->pane, TRUE);
    w->entries = symbols();
    outline_pane_set_entries(w->pane, w->entries, FALSE, "ctags");
    w->win = display_test_window(w->outer);
    spin(50);
    return w;
}

static void world_free(World* w) {
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(20);
    g_ptr_array_unref(w->entries);
    g_string_free(w->calls, TRUE);
    g_free(w);
}

static GtkSingleSelection* selection(World* w) {
    return GTK_SINGLE_SELECTION(gtk_list_view_get_model(GTK_LIST_VIEW(outline_pane_list(w->pane))));
}

static guint n_rows(World* w) {
    return g_list_model_get_n_items(G_LIST_MODEL(selection(w)));
}

/* "depth:expandable" of row i */
static gchar* row_name(World* w, guint i) {
    GtkTreeListRow* row = g_list_model_get_item(G_LIST_MODEL(selection(w)), i);
    GObject* item = gtk_tree_list_row_get_item(row);
    gchar* out = g_strdup_printf("%u:%d", gtk_tree_list_row_get_depth(row), gtk_tree_list_row_is_expandable(row));
    g_object_unref(item);
    g_object_unref(row);
    return out;
}

/* The text of the selected row's name label, through the widget bound to it */
static const gchar* selected_name(World* w) {
    gpointer selected = gtk_single_selection_get_selected_item(selection(w));
    if (selected == NULL) return "-";
    GtkWidget* list = outline_pane_list(w->pane);
    for (GtkWidget* c = gtk_widget_get_first_child(list); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* expander = gtk_widget_get_first_child(c);
        if (!GTK_IS_TREE_EXPANDER(expander)) continue;
        GtkTreeListRow* row = gtk_tree_expander_get_list_row(GTK_TREE_EXPANDER(expander));
        if (row != selected) continue;
        GtkWidget* box = gtk_tree_expander_get_child(GTK_TREE_EXPANDER(expander));
        return gtk_label_get_text(GTK_LABEL(gtk_widget_get_first_child(box)));
    }
    return "?";
}

/* Press a key on the capture-phase key controller of widget */
static gboolean press(GtkWidget* widget, guint keyval, GdkModifierType state) {
    GListModel* controllers = gtk_widget_observe_controllers(widget);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(controllers); i++) {
        GtkEventController* c = g_list_model_get_item(controllers, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) &&
            gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE) {
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, state, &handled);
        }
        g_object_unref(c);
    }
    g_object_unref(controllers);
    spin(20);
    return handled;
}

static gboolean list_key(World* w, guint keyval, GdkModifierType state) {
    return press(outline_pane_list(w->pane), keyval, state);
}

static GtkWidget* bar_entry(World* w) {
    GtkWidget* row = gtk_widget_get_first_child(outline_pane_search_bar(w->pane));
    return gtk_widget_get_next_sibling(gtk_widget_get_first_child(row));
}

static const gchar* bar_prompt(World* w) {
    GtkWidget* row = gtk_widget_get_first_child(outline_pane_search_bar(w->pane));
    return gtk_label_get_text(GTK_LABEL(gtk_widget_get_first_child(row)));
}

static const gchar* bar_echo(World* w) {
    GtkWidget* echo = gtk_widget_get_next_sibling(gtk_widget_get_first_child(outline_pane_search_bar(w->pane)));
    return gtk_widget_get_visible(echo) ? gtk_label_get_text(GTK_LABEL(echo)) : "";
}

static void type_in_bar(World* w, const gchar* text) {
    gtk_editable_set_text(GTK_EDITABLE(bar_entry(w)), text);
    spin(20);
}

static void test_grouped_and_sorted(void) {
    if (no_display()) return;
    World* w = world();
    g_assert_true(outline_pane_has_entries(w->pane));
    g_assert_true(outline_pane_grouped(w->pane));
    /* Types (Parser (read)), Functions (parse, main, draw) */
    g_assert_cmpuint(n_rows(w), ==, 7);
    gchar* top = row_name(w, 0);
    g_assert_cmpstr(top, ==, "0:1");
    g_free(top);
    outline_pane_focus(w->pane);
    g_assert_true(list_key(w, GDK_KEY_s, 0));
    g_assert_cmpstr(w->calls->str, ==, "sort;");
    g_assert_false(outline_pane_grouped(w->pane));
    /* File order: parse, Parser (read), main, draw */
    g_assert_cmpuint(n_rows(w), ==, 5);
    gchar* first = row_name(w, 0);
    g_assert_cmpstr(first, ==, "0:0");
    g_free(first);
    /* Headings: no sort, never grouped, s does nothing */
    GPtrArray* h = code_outline_entries_new();
    g_ptr_array_add(h, code_outline_heading_new("Intro", 1, 0));
    g_ptr_array_add(h, code_outline_heading_new("Detail", 2, 3));
    g_ptr_array_add(h, code_outline_heading_new("Next", 1, 6));
    outline_pane_set_entries(w->pane, h, TRUE, NULL);
    spin(20);
    g_assert_false(outline_pane_grouped(w->pane));
    g_assert_cmpuint(n_rows(w), ==, 3);
    g_string_truncate(w->calls, 0);
    list_key(w, GDK_KEY_s, 0);
    g_assert_cmpstr(w->calls->str, ==, "");
    g_ptr_array_unref(h);
    /* No entries: the empty page */
    GPtrArray* none = code_outline_entries_new();
    outline_pane_set_entries(w->pane, none, FALSE, NULL);
    g_assert_cmpuint(n_rows(w), ==, 0);
    g_ptr_array_unref(none);
    world_free(w);
}

static void test_collapse(void) {
    if (no_display()) return;
    World* w = world();
    outline_pane_focus(w->pane);
    g_assert_true(list_key(w, GDK_KEY_c, 0));
    spin(20);
    /* Every row collapsed: the two groups */
    g_assert_cmpuint(n_rows(w), ==, 2);
    /* Kept collapsed when the outline comes again */
    outline_pane_set_entries(w->pane, w->entries, FALSE, "ctags");
    spin(20);
    g_assert_cmpuint(n_rows(w), ==, 2);
    /* c again: everything open, every level */
    list_key(w, GDK_KEY_c, 0);
    spin(20);
    g_assert_cmpuint(n_rows(w), ==, 7);
    /* Vim h on a child goes to its parent, h on it closes it */
    w->cursor = 4; /* read, in Types > Parser */
    outline_pane_follow_cursor(w->pane);
    g_assert_cmpstr(selected_name(w), ==, "read");
    list_key(w, GDK_KEY_h, 0);
    g_assert_cmpstr(selected_name(w), ==, "Parser");
    list_key(w, GDK_KEY_h, 0);
    g_assert_cmpuint(n_rows(w), ==, 6);
    g_assert_cmpstr(selected_name(w), ==, "Parser");
    /* h on it closed: to its parent */
    list_key(w, GDK_KEY_h, 0);
    g_assert_cmpstr(selected_name(w), ==, "Types");
    list_key(w, GDK_KEY_j, 0);
    /* l opens it again */
    list_key(w, GDK_KEY_l, 0);
    g_assert_cmpuint(n_rows(w), ==, 7);
    world_free(w);
}

static void test_follow_and_go(void) {
    if (no_display()) return;
    World* w = world();
    w->cursor = 1;
    outline_pane_follow_cursor(w->pane);
    g_assert_cmpstr(selected_name(w), ==, "parse");
    w->cursor = 9; /* main and draw on line 8: the last one */
    outline_pane_follow_cursor(w->pane);
    g_assert_cmpstr(selected_name(w), ==, "draw");
    /* main gone to: followed on its line, not draw */
    outline_pane_focus(w->pane);
    list_key(w, GDK_KEY_k, 0);
    g_assert_cmpstr(selected_name(w), ==, "main");
    g_signal_emit_by_name(outline_pane_list(w->pane), "activate",
                          gtk_single_selection_get_selected(selection(w)));
    g_assert_cmpstr(w->calls->str, ==, "go_to main;");
    gtk_single_selection_set_selected(selection(w), GTK_INVALID_LIST_POSITION);
    outline_pane_follow_cursor(w->pane);
    g_assert_cmpstr(selected_name(w), ==, "main");
    /* Before every entry: nothing selected */
    w->cursor = -1;
    outline_pane_follow_cursor(w->pane);
    g_assert_cmpstr(selected_name(w), ==, "-");
    world_free(w);
}

static void test_keys(void) {
    if (no_display()) return;
    World* w = world();
    outline_pane_focus(w->pane);
    list_key(w, GDK_KEY_j, 0);
    g_assert_cmpuint(gtk_single_selection_get_selected(selection(w)), ==, 0);
    list_key(w, GDK_KEY_G, GDK_SHIFT_MASK);
    g_assert_cmpuint(gtk_single_selection_get_selected(selection(w)), ==, 6);
    list_key(w, GDK_KEY_k, 0);
    g_assert_cmpuint(gtk_single_selection_get_selected(selection(w)), ==, 5);
    list_key(w, GDK_KEY_g, 0);
    list_key(w, GDK_KEY_g, 0);
    g_assert_cmpuint(gtk_single_selection_get_selected(selection(w)), ==, 0);
    g_assert_true(list_key(w, GDK_KEY_Escape, 0));
    g_assert_true(list_key(w, GDK_KEY_q, 0));
    g_assert_cmpstr(w->calls->str, ==, "escape;close;");
    /* Detached: no more calls */
    outline_pane_detach(w->pane);
    outline_pane_detach(NULL);
    g_string_truncate(w->calls, 0);
    g_assert_false(list_key(w, GDK_KEY_Escape, 0));
    g_assert_cmpstr(w->calls->str, ==, "");
    world_free(w);
}

static void test_search(void) {
    if (no_display()) return;
    World* w = world();
    GtkWidget* bar = outline_pane_search_bar(w->pane);
    /* Notepad: Ctrl+F, the match, F3 to the next one with the wrap */
    w->style = NAV_STYLE_NOTEPAD;
    outline_pane_focus(w->pane);
    list_key(w, GDK_KEY_f, GDK_CONTROL_MASK);
    g_assert_true(gtk_widget_get_visible(bar));
    g_assert_cmpstr(bar_prompt(w), ==, "Find:");
    /* Rows: Types, Parser, read, Functions, parse, main, draw */
    type_in_bar(w, "PAR");
    g_assert_cmpstr(selected_name(w), ==, "Parser");
    press(bar_entry(w), GDK_KEY_F3, 0);
    g_assert_cmpstr(selected_name(w), ==, "parse");
    g_assert_cmpstr(bar_echo(w), ==, "");
    press(bar_entry(w), GDK_KEY_F3, 0);
    g_assert_cmpstr(selected_name(w), ==, "Parser");
    type_in_bar(w, "zz");
    g_assert_cmpstr(bar_echo(w), ==, "Cannot find \"zz\"");
    /* The text replaced: emptied first, back where the search started */
    g_assert_cmpstr(selected_name(w), ==, "-");
    /* Escape: closed where it is */
    press(bar_entry(w), GDK_KEY_Escape, 0);
    g_assert_false(gtk_widget_get_visible(bar));
    g_assert_cmpstr(selected_name(w), ==, "-");
    /* Vim: / then n, N (the other way); E486 for nothing */
    w->style = NAV_STYLE_VIM;
    list_key(w, GDK_KEY_slash, 0);
    g_assert_cmpstr(bar_prompt(w), ==, "/");
    type_in_bar(w, "ma");
    g_assert_cmpstr(selected_name(w), ==, "main");
    press(bar_entry(w), GDK_KEY_Return, 0);
    g_assert_false(gtk_widget_get_visible(bar));
    g_assert_cmpstr(selected_name(w), ==, "main");
    list_key(w, GDK_KEY_slash, 0);
    type_in_bar(w, "r");
    g_assert_cmpstr(selected_name(w), ==, "draw");
    press(bar_entry(w), GDK_KEY_Return, 0);
    list_key(w, GDK_KEY_n, 0);
    g_assert_cmpstr(selected_name(w), ==, "Parser");
    list_key(w, GDK_KEY_N, GDK_SHIFT_MASK);
    g_assert_cmpstr(selected_name(w), ==, "draw");
    list_key(w, GDK_KEY_slash, 0);
    type_in_bar(w, "qq");
    g_assert_cmpstr(bar_echo(w), ==, "E486: Pattern not found: qq");
    press(bar_entry(w), GDK_KEY_Escape, 0);
    /* Emacs: C-s, the failing and wrapped prompts, C-g back */
    w->style = NAV_STYLE_EMACS;
    list_key(w, GDK_KEY_s, GDK_CONTROL_MASK);
    g_assert_cmpstr(bar_prompt(w), ==, "I-search: ");
    type_in_bar(w, "xyz");
    g_assert_cmpstr(bar_prompt(w), ==, "Failing I-search: ");
    type_in_bar(w, "parse");
    g_assert_cmpstr(selected_name(w), ==, "Parser");
    g_assert_cmpstr(bar_prompt(w), ==, "Wrapped I-search: ");
    press(bar_entry(w), GDK_KEY_s, GDK_CONTROL_MASK);
    g_assert_cmpstr(selected_name(w), ==, "parse");
    g_assert_cmpstr(bar_prompt(w), ==, "I-search: ");
    press(bar_entry(w), GDK_KEY_g, GDK_CONTROL_MASK);
    g_assert_false(gtk_widget_get_visible(bar));
    g_assert_cmpstr(selected_name(w), ==, "draw");
    /* One match: C-s comes back on it, wrapped */
    list_key(w, GDK_KEY_s, GDK_CONTROL_MASK);
    type_in_bar(w, "main");
    g_assert_cmpstr(selected_name(w), ==, "main");
    g_assert_cmpstr(bar_prompt(w), ==, "Wrapped I-search: ");
    press(bar_entry(w), GDK_KEY_s, GDK_CONTROL_MASK);
    g_assert_cmpstr(selected_name(w), ==, "main");
    g_assert_cmpstr(bar_prompt(w), ==, "Wrapped I-search: ");
    press(bar_entry(w), GDK_KEY_Return, 0);
    world_free(w);
}

static void test_search_host(void) {
    if (no_display()) return;
    World* w = world();
    GtkWidget* bar = outline_pane_search_bar(w->pane);
    GtkWidget* panel = gtk_widget_get_parent(bar);
    outline_pane_set_search_host(w->pane, w->host);
    g_assert_true(gtk_widget_get_parent(bar) == w->host);
    /* A search being typed is closed when the bar moves */
    outline_pane_focus(w->pane);
    list_key(w, GDK_KEY_slash, 0);
    g_assert_true(gtk_widget_get_visible(bar));
    outline_pane_set_search_host(w->pane, NULL);
    g_assert_false(gtk_widget_get_visible(bar));
    g_assert_true(gtk_widget_get_parent(bar) == panel);
    /* Left in the host: the pane gives it back when it goes */
    outline_pane_set_search_host(w->pane, w->host);
    world_free(w);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/outline_pane/grouped_and_sorted", test_grouped_and_sorted);
    g_test_add_func("/outline_pane/collapse", test_collapse);
    g_test_add_func("/outline_pane/follow_and_go", test_follow_and_go);
    g_test_add_func("/outline_pane/keys", test_keys);
    g_test_add_func("/outline_pane/search", test_search);
    g_test_add_func("/outline_pane/search_host", test_search_host);
    return g_test_run();
}
