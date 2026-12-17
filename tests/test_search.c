/* Unit tests of search (rust/lookin/src/search/search.rs): case-insensitive
 * matching by characters (utf8_ci_find_from), the explorer bar in Notepad
 * mode (typing selects the first matching row, the selected row kept while
 * it matches, Enter and F3 / Shift+F3 move, a failing text says so,
 * Escape closes and gives the focus back, Find Next clicked), the viewer
 * bar in Emacs mode (matches tagged, the current one apart, [n/total]
 * count, Wrapped prompt, C-g back where it started, the match selected
 * when the bar closes), Vim mode (/ and ? prompts, E486, the wrap
 * message), one bar at a time, the mode changed closing the bar, the
 * explorer search cleared, the viewer match forgotten. Needs a display:
 * skipped without one. */
#include "search/search.h"
#include "explorer/explorer_tree.h"
#include "explorer/tree_nav.h"
#include "display_test.h"

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* bars[2]; /* explorer, viewer */
    ExplorerRow* rows[5];
} Fixture;

/* Rows alpha, Beta, gamma, ALPHABET, delta; the text of the viewer */
static void setup(Fixture* fx, gint mode, const gchar* text) {
    g_setenv("LANGUAGE", "C", TRUE);
    fx->app = g_new0(AppData, 1);
    fx->app->default_editor_mode = mode;
    fx->app->tree = explorer_tree_new();
    fx->app->tree_view = explorer_tree_get_widget(fx->app->tree);
    ExplorerRow* root = explorer_tree_get_root(fx->app->tree);
    const gchar* names[] = {"alpha", "Beta", "gamma", "ALPHABET", "delta"};
    for (gint i = 0; i < 5; i++) {
        gchar* path = g_strdup_printf("/%s", names[i]);
        fx->rows[i] = explorer_row_append(root, "file", names[i], names[i], path);
        g_free(path);
    }
    fx->app->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(fx->app->buffer, text, -1);
    fx->app->text_view = gtk_text_view_new_with_buffer(fx->app->buffer);
    search_init(fx->app);
    GtkWidget* hbox = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    for (gint k = 0; k < 2; k++) {
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_widget_set_size_request(scroll, 200, 120);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), k == 0 ? fx->app->tree_view : fx->app->text_view);
        gtk_box_append(GTK_BOX(box), scroll);
        fx->bars[k] = search_bar_new(fx->app, k);
        gtk_box_append(GTK_BOX(box), fx->bars[k]);
        gtk_box_append(GTK_BOX(hbox), box);
    }
    fx->win = display_test_window(hbox);
    spin(50);
}

static void teardown(Fixture* fx) {
    gtk_window_destroy(GTK_WINDOW(fx->win));
    spin(20);
    search_free(fx->app);
    g_assert_null(fx->app->search);
    g_object_unref(fx->app->buffer);
    g_object_unref(fx->app->tree);
    g_free(fx->app);
}

/* The n-th widget of type t in w, depth first */
static GtkWidget* nth(GtkWidget* w, GType t, gint* n) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t) && (*n)-- == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = nth(c, t, n);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* find(GtkWidget* w, GType t, gint n) {
    return nth(w, t, &n);
}

static GtkWidget* entry(Fixture* fx, gint k) {
    return find(fx->bars[k], GTK_TYPE_ENTRY, 0);
}

static const gchar* prompt(Fixture* fx, gint k) {
    return gtk_label_get_text(GTK_LABEL(find(fx->bars[k], GTK_TYPE_LABEL, 0)));
}

/* The message after the entry or below the buttons: NULL when hidden */
static const gchar* echo(Fixture* fx, gint k) {
    GtkWidget* row = gtk_widget_get_first_child(fx->bars[k]);
    GtkWidget* entry_w = entry(fx, k);
    GtkWidget* e = gtk_widget_get_next_sibling(entry_w);
    if (e == NULL || !GTK_IS_LABEL(e)) e = gtk_widget_get_next_sibling(row);
    g_assert_true(GTK_IS_LABEL(e));
    return gtk_widget_get_visible(e) ? gtk_label_get_text(GTK_LABEL(e)) : NULL;
}

static gboolean key(Fixture* fx, gint k, guint keyval, GdkModifierType state) {
    GListModel* ctl = gtk_widget_observe_controllers(entry(fx, k));
    GtkEventController* keys = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GtkEventController* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) && gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE) keys = c;
        g_object_unref(c);
    }
    g_object_unref(ctl);
    g_assert_nonnull(keys);
    gboolean handled = FALSE;
    g_signal_emit_by_name(keys, "key-pressed", keyval, 0, state, &handled);
    return handled;
}

static const gchar* selected(Fixture* fx) {
    ExplorerRow* row = tree_nav_selected(fx->app);
    return row != NULL ? row->name : NULL;
}

static gboolean has_focus(Fixture* fx, GtkWidget* w) {
    GtkWidget* f = gtk_root_get_focus(GTK_ROOT(fx->win));
    return f != NULL && (f == w || gtk_widget_is_ancestor(f, w));
}

/* "a-b c-d" ranges of the tag named name */
static gchar* ranges(Fixture* fx, const gchar* name) {
    GtkTextTag* tag = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(fx->app->buffer), name);
    GString* s = g_string_new(NULL);
    if (tag == NULL) return g_string_free(s, FALSE);
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(fx->app->buffer, &it);
    while (gtk_text_iter_starts_tag(&it, tag) || gtk_text_iter_forward_to_tag_toggle(&it, tag)) {
        gint a = gtk_text_iter_get_offset(&it);
        gtk_text_iter_forward_to_tag_toggle(&it, tag);
        g_string_append_printf(s, "%s%d-%d", s->len > 0 ? " " : "", a, gtk_text_iter_get_offset(&it));
    }
    return g_string_free(s, FALSE);
}

static void assert_selection(Fixture* fx, gint from, gint to) {
    GtkTextIter a, b;
    gtk_text_buffer_get_selection_bounds(fx->app->buffer, &a, &b);
    g_assert_cmpint(gtk_text_iter_get_offset(&a), ==, from);
    g_assert_cmpint(gtk_text_iter_get_offset(&b), ==, to);
}

static void test_find_from(void) {
    g_assert_cmpint(utf8_ci_find_from("Hello World", "WORLD", 0), ==, 6);
    g_assert_cmpint(utf8_ci_find_from("Hello World", "o", 5), ==, 7);
    g_assert_cmpint(utf8_ci_find_from("Hello World", "o", 8), ==, -1);
    g_assert_cmpint(utf8_ci_find_from("Café CAFÉ", "café", 1), ==, 5); /* offsets in characters */
    g_assert_cmpint(utf8_ci_find_from("abc", "", 0), ==, -1);
    g_assert_cmpint(utf8_ci_find_from("", "a", 0), ==, -1);
    g_assert_cmpint(utf8_ci_find_from("abc", "abcd", 0), ==, -1);
    g_assert_cmpint(utf8_ci_find_from("abc", "c", -1), ==, -1);
    g_assert_cmpint(utf8_ci_find_from("abc", "c", 2), ==, 2);
    g_assert_cmpint(utf8_ci_find_from("aab", "ab", 0), ==, 1);
    g_assert_cmpint(utf8_ci_find_from("STRASSE", "straße", 0), ==, -1); /* by characters, not casefold */
}

static void test_explorer_notepad(void) {
    if (no_display()) return;
    Fixture fx;
    setup(&fx, EDITOR_MODE_NOTEPAD, "");
    show_search(fx.app, FALSE, FALSE);
    g_assert_true(gtk_widget_get_visible(fx.bars[0]));
    g_assert_false(gtk_widget_get_visible(fx.bars[1]));
    g_assert_true(has_focus(&fx, fx.bars[0]));
    g_assert_cmpstr(prompt(&fx, 0), ==, "Find:");
    g_assert_true(gtk_widget_has_css_class(fx.bars[0], "notepad-bar"));
    g_assert_true(gtk_widget_is_visible(find(fx.bars[0], GTK_TYPE_BUTTON, 0)));
    gtk_editable_set_text(GTK_EDITABLE(entry(&fx, 0)), "alp");
    g_assert_cmpstr(selected(&fx), ==, "alpha");
    g_assert_null(echo(&fx, 0));
    /* Longer text still matching: the row stays */
    gtk_editable_set_text(GTK_EDITABLE(entry(&fx, 0)), "alpha");
    g_assert_cmpstr(selected(&fx), ==, "alpha");
    g_assert_true(key(&fx, 0, GDK_KEY_Return, 0));
    g_assert_cmpstr(selected(&fx), ==, "ALPHABET");
    g_assert_true(key(&fx, 0, GDK_KEY_F3, 0)); /* wraps */
    g_assert_cmpstr(selected(&fx), ==, "alpha");
    g_assert_true(key(&fx, 0, GDK_KEY_F3, GDK_SHIFT_MASK));
    g_assert_cmpstr(selected(&fx), ==, "ALPHABET");
    g_assert_false(key(&fx, 0, GDK_KEY_a, 0));
    /* Find Next clicked */
    g_signal_emit_by_name(find(fx.bars[0], GTK_TYPE_BUTTON, 0), "clicked");
    g_assert_cmpstr(selected(&fx), ==, "alpha");
    g_assert_true(has_focus(&fx, fx.bars[0]));
    /* No match: said so, the selection stays */
    gtk_editable_set_text(GTK_EDITABLE(entry(&fx, 0)), "zz");
    g_assert_cmpstr(echo(&fx, 0), ==, "Cannot find \"zz\"");
    g_assert_cmpstr(selected(&fx), ==, "alpha");
    /* The message on a row of its own below the buttons */
    g_assert_true(GTK_IS_BOX(gtk_widget_get_next_sibling(entry(&fx, 0))));
    g_assert_true(GTK_IS_LABEL(gtk_widget_get_next_sibling(gtk_widget_get_first_child(fx.bars[0]))));
    gtk_editable_set_text(GTK_EDITABLE(entry(&fx, 0)), "");
    g_assert_null(echo(&fx, 0));
    /* Escape closes, the tree has the focus again */
    gtk_editable_set_text(GTK_EDITABLE(entry(&fx, 0)), "gam");
    g_assert_cmpstr(selected(&fx), ==, "gamma");
    g_assert_true(key(&fx, 0, GDK_KEY_Escape, 0));
    g_assert_false(gtk_widget_get_visible(fx.bars[0]));
    g_assert_true(has_focus(&fx, fx.app->tree_view));
    /* n / N (do_search) after the bar closed */
    do_search(fx.app, +1);
    g_assert_cmpstr(selected(&fx), ==, "gamma");
    select_row(fx.app, fx.rows[0]);
    do_search(fx.app, -1);
    g_assert_cmpstr(selected(&fx), ==, "gamma");
    /* The listing changed: the search is forgotten */
    search_clear_explorer(fx.app);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(entry(&fx, 0))), ==, "");
    select_row(fx.app, fx.rows[0]);
    search_again(fx.app, +1);
    g_assert_cmpstr(selected(&fx), ==, "alpha");
    teardown(&fx);
}

static void test_explorer_emacs(void) {
    if (no_display()) return;
    Fixture fx;
    setup(&fx, EDITOR_MODE_EMACS, "");
    select_row(fx.app, fx.rows[1]);
    show_search(fx.app, FALSE, FALSE);
    g_assert_cmpstr(prompt(&fx, 0), ==, "I-search: ");
    g_assert_true(gtk_widget_has_css_class(fx.bars[0], "emacs-minibuffer"));
    g_assert_false(gtk_widget_is_visible(find(fx.bars[0], GTK_TYPE_BUTTON, 0)));
    g_assert_true(GTK_IS_LABEL(gtk_widget_get_next_sibling(entry(&fx, 0)))); /* the count after the entry */
    gtk_editable_set_text(GTK_EDITABLE(entry(&fx, 0)), "a");
    /* Beta matches: kept, 2nd of the 5 rows with an a */
    g_assert_cmpstr(selected(&fx), ==, "Beta");
    g_assert_cmpstr(echo(&fx, 0), ==, "[2/5]");
    gtk_editable_set_text(GTK_EDITABLE(entry(&fx, 0)), "alpha");
    g_assert_cmpstr(selected(&fx), ==, "ALPHABET");
    g_assert_cmpstr(echo(&fx, 0), ==, "[2/2]");
    g_assert_true(key(&fx, 0, GDK_KEY_s, GDK_CONTROL_MASK));
    g_assert_cmpstr(selected(&fx), ==, "alpha");
    g_assert_cmpstr(prompt(&fx, 0), ==, "Wrapped I-search: ");
    g_assert_cmpstr(echo(&fx, 0), ==, "[1/2]");
    gtk_editable_set_text(GTK_EDITABLE(entry(&fx, 0)), "alphaz");
    g_assert_cmpstr(prompt(&fx, 0), ==, "Failing I-search: ");
    g_assert_cmpstr(echo(&fx, 0), ==, "[?/0]");
    /* C-g: back to the row selected when the bar opened */
    g_assert_true(key(&fx, 0, GDK_KEY_g, GDK_CONTROL_MASK));
    g_assert_cmpstr(selected(&fx), ==, "Beta");
    g_assert_false(gtk_widget_get_visible(fx.bars[0]));
    /* C-r opens it backward */
    show_search(fx.app, FALSE, TRUE);
    g_assert_cmpstr(prompt(&fx, 0), ==, "I-search backward: ");
    gtk_editable_set_text(GTK_EDITABLE(entry(&fx, 0)), "lta");
    g_assert_cmpstr(selected(&fx), ==, "delta"); /* upward from Beta, wrapped */
    g_assert_cmpstr(prompt(&fx, 0), ==, "Wrapped I-search backward: ");
    /* Mode changed: the bar closes */
    fx.app->default_editor_mode = EDITOR_MODE_VIM;
    search_mode_changed(fx.app);
    g_assert_false(gtk_widget_get_visible(fx.bars[0]));
    teardown(&fx);
}

static void test_viewer_emacs(void) {
    if (no_display()) return;
    Fixture fx;
    setup(&fx, EDITOR_MODE_EMACS, "one Two tWo three two");
    show_search(fx.app, FALSE, FALSE);
    show_search(fx.app, TRUE, FALSE); /* one bar at a time */
    g_assert_false(gtk_widget_get_visible(fx.bars[0]));
    g_assert_true(gtk_widget_get_visible(fx.bars[1]));
    g_assert_true(has_focus(&fx, fx.bars[1]));
    gtk_editable_set_text(GTK_EDITABLE(entry(&fx, 1)), "two");
    gchar* all = ranges(&fx, "viewer-search-match");
    gchar* cur = ranges(&fx, "viewer-search-current");
    g_assert_cmpstr(all, ==, "4-7 8-11 18-21");
    g_assert_cmpstr(cur, ==, "4-7");
    g_free(all);
    g_free(cur);
    assert_selection(&fx, 4, 4); /* tagged, not selected, while the bar is open */
    g_assert_cmpstr(echo(&fx, 1), ==, "[1/3]");
    g_assert_true(key(&fx, 1, GDK_KEY_s, GDK_CONTROL_MASK));
    g_assert_cmpstr(echo(&fx, 1), ==, "[2/3]");
    g_assert_true(key(&fx, 1, GDK_KEY_s, GDK_CONTROL_MASK));
    g_assert_true(key(&fx, 1, GDK_KEY_s, GDK_CONTROL_MASK));
    g_assert_cmpstr(echo(&fx, 1), ==, "[1/3]");
    g_assert_cmpstr(prompt(&fx, 1), ==, "Wrapped I-search: ");
    g_assert_true(key(&fx, 1, GDK_KEY_r, GDK_CONTROL_MASK));
    g_assert_cmpstr(echo(&fx, 1), ==, "[3/3]");
    cur = ranges(&fx, "viewer-search-current");
    g_assert_cmpstr(cur, ==, "18-21");
    g_free(cur);
    /* Enter closes: the match selected, the tags gone, the focus back */
    g_assert_true(key(&fx, 1, GDK_KEY_Return, 0));
    g_assert_false(gtk_widget_get_visible(fx.bars[1]));
    assert_selection(&fx, 18, 21);
    all = ranges(&fx, "viewer-search-match");
    g_assert_cmpstr(all, ==, "");
    g_free(all);
    g_assert_true(has_focus(&fx, fx.app->text_view));
    /* n from the viewer: the next one, selected */
    do_viewer_search(fx.app, +1);
    assert_selection(&fx, 4, 7);
    /* Forgotten: from the top again */
    search_forget_viewer_match(fx.app);
    do_viewer_search(fx.app, -1);
    assert_selection(&fx, 18, 21);
    /* C-g: no selection, the bar closed */
    show_search(fx.app, TRUE, FALSE);
    gtk_editable_set_text(GTK_EDITABLE(entry(&fx, 1)), "three");
    g_assert_true(key(&fx, 1, GDK_KEY_g, GDK_CONTROL_MASK));
    g_assert_false(gtk_widget_get_visible(fx.bars[1]));
    GtkTextIter a, b;
    g_assert_false(gtk_text_buffer_get_selection_bounds(fx.app->buffer, &a, &b));
    /* An empty text: failing */
    gtk_text_buffer_set_text(fx.app->buffer, "", -1);
    show_search(fx.app, TRUE, FALSE);
    gtk_editable_set_text(GTK_EDITABLE(entry(&fx, 1)), "x");
    g_assert_cmpstr(prompt(&fx, 1), ==, "Failing I-search: ");
    hide_search(fx.app);
    teardown(&fx);
}

static void test_viewer_vim(void) {
    if (no_display()) return;
    Fixture fx;
    setup(&fx, EDITOR_MODE_VIM, "ab ab ab");
    show_search(fx.app, TRUE, FALSE);
    g_assert_cmpstr(prompt(&fx, 1), ==, "/");
    g_assert_true(gtk_widget_has_css_class(fx.bars[1], "vim-commandline"));
    g_assert_true(gtk_widget_has_css_class(entry(&fx, 1), "flat"));
    gtk_editable_set_text(GTK_EDITABLE(entry(&fx, 1)), "xy");
    g_assert_cmpstr(echo(&fx, 1), ==, "E486: Pattern not found: xy");
    gtk_editable_set_text(GTK_EDITABLE(entry(&fx, 1)), "ab");
    g_assert_null(echo(&fx, 1));
    search_again(fx.app, +1);
    search_again(fx.app, +1);
    g_assert_null(echo(&fx, 1));
    search_again(fx.app, +1);
    g_assert_cmpstr(echo(&fx, 1), ==, "search hit BOTTOM, continuing at TOP");
    g_assert_false(key(&fx, 1, GDK_KEY_s, GDK_CONTROL_MASK)); /* Emacs keys do nothing here */
    g_assert_true(key(&fx, 1, GDK_KEY_Escape, 0));
    g_assert_false(gtk_widget_get_visible(fx.bars[1]));
    assert_selection(&fx, 0, 2);
    show_search(fx.app, TRUE, TRUE);
    g_assert_cmpstr(prompt(&fx, 1), ==, "?");
    gtk_editable_set_text(GTK_EDITABLE(entry(&fx, 1)), ""); /* the same text again would not be a change */
    gtk_editable_set_text(GTK_EDITABLE(entry(&fx, 1)), "ab");
    g_assert_cmpstr(echo(&fx, 1), ==, "search hit TOP, continuing at BOTTOM");
    /* Notepad now: the look follows at the next opening */
    fx.app->default_editor_mode = EDITOR_MODE_NOTEPAD;
    search_mode_changed(fx.app);
    show_search(fx.app, TRUE, FALSE);
    g_assert_cmpstr(prompt(&fx, 1), ==, "Find:");
    g_assert_false(gtk_widget_has_css_class(entry(&fx, 1), "flat"));
    g_assert_false(gtk_widget_has_css_class(fx.bars[1], "vim-commandline"));
    g_signal_emit_by_name(find(fx.bars[1], GTK_TYPE_BUTTON, 2), "clicked"); /* close */
    g_assert_false(gtk_widget_get_visible(fx.bars[1]));
    teardown(&fx);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/search/find_from", test_find_from);
    g_test_add_func("/search/explorer_notepad", test_explorer_notepad);
    g_test_add_func("/search/explorer_emacs", test_explorer_emacs);
    g_test_add_func("/search/viewer_emacs", test_viewer_emacs);
    g_test_add_func("/search/viewer_vim", test_viewer_vim);
    return g_test_run();
}
