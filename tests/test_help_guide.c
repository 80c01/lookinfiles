/* Unit tests of help_guide (rust/lookin/src/chrome/help_guide.rs), on the
 * real user guide and Markdown renderer: the Help tab goes after the Git,
 * References and Search pages, shows the contents, then a page asked for
 * (history: Back / Forward, Shift+H / Shift+L), a page that does not exist,
 * search results with the searched words highlighted (n / N, F3); its keys
 * scroll, Tab selects links, Enter follows them; close_shown, the Close
 * button, a middle click on the tab; workspaces hidden, shown and removed.
 * Needs a display: skipped without one. */
#include "chrome/help_guide.h"
#include "chrome/help.h"
#include "core/app_events.h"
#include "markup/markdown_link.h"
#include "display_test.h"

#include <string.h>

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* entry;
} World;

static guint chrome_events;

static void on_chrome(AppData* app) {
    (void)app;
    chrome_events++;
}

static void settle(void) {
    gint64 end = g_get_monotonic_time() + 150 * 1000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
}

static GtkWidget* named_page(const gchar* name) {
    GtkWidget* p = gtk_label_new(name);
    gtk_widget_set_name(p, name);
    return p;
}

static void world_new(World* w) {
    AppData* app = w->app = g_new0(AppData, 1);
    chrome_events = 0;
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app->num_workspaces = 2;
    app->default_editor_mode = EDITOR_MODE_VIM;
    app->notebook = gtk_notebook_new();
    gtk_widget_set_vexpand(app->notebook, TRUE);
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), named_page("preview"), NULL);
    app->refs_page = named_page("refs");
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), app->refs_page, NULL);
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), named_page("other"), NULL);
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_hexpand(app->viewer_box, TRUE);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    w->entry = gtk_entry_new();
    gtk_box_append(GTK_BOX(box), w->entry);
    gtk_box_append(GTK_BOX(box), app->viewer_box);
    create_help_panel(NULL, app);
    gtk_box_append(GTK_BOX(box), app->help_window);
    w->win = display_test_window(box);
    gtk_window_set_default_size(GTK_WINDOW(w->win), 1000, 800);
    app->window = GTK_WINDOW(w->win);
    settle();
}

static void world_free(World* w) {
    for (gint k = 0; k < w->app->num_workspaces; k++) g_clear_object(&w->app->workspaces[k].help_page);
    gtk_window_destroy(GTK_WINDOW(w->win));
    settle();
    app_events_free(w->app);
}

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, type);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* header_child(AppData* app, gint n) {
    GtkWidget* c = gtk_widget_get_first_child(gtk_widget_get_first_child(app->help_page));
    for (gint i = 0; i < n; i++) c = gtk_widget_get_next_sibling(c);
    return c;
}

static const gchar* title_of(AppData* app) {
    return gtk_label_get_text(GTK_LABEL(header_child(app, 3)));
}

static GtkWidget* view_of(AppData* app) {
    return find_type(app->help_page, GTK_TYPE_TEXT_VIEW);
}

static gchar* text_of(AppData* app) {
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view_of(app)));
    GtkTextIter s, e;
    gtk_text_buffer_get_bounds(b, &s, &e);
    return gtk_text_buffer_get_text(b, &s, &e, FALSE);
}

static gint tag_count(AppData* app, const gchar* name) {
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view_of(app)));
    GtkTextTag* tag = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(b), name);
    if (tag == NULL) return 0;
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(b, &it);
    gint n = gtk_text_iter_starts_tag(&it, tag) ? 1 : 0;
    while (gtk_text_iter_forward_to_tag_toggle(&it, tag)) {
        if (gtk_text_iter_starts_tag(&it, tag)) n++;
    }
    return n;
}

static gboolean press(AppData* app, guint key, GdkModifierType mods) {
    GListModel* ctls = gtk_widget_observe_controllers(view_of(app));
    GtkEventController* c = NULL;
    for (guint k = 0; k < g_list_model_get_n_items(ctls) && c == NULL; k++) {
        GtkEventController* x = g_list_model_get_item(ctls, k);
        if (GTK_IS_EVENT_CONTROLLER_KEY(x) && gtk_event_controller_get_propagation_phase(x) == GTK_PHASE_CAPTURE) c = x;
        g_object_unref(x);
    }
    g_object_unref(ctls);
    gboolean handled = FALSE;
    g_signal_emit_by_name(c, "key-pressed", key, 0, mods, &handled);
    settle();
    return handled;
}

static void test_pages(void) {
    if (no_display()) return;
    World w;
    world_new(&w);
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    g_assert_false(help_guide_is_open(app));
    help_guide_show(app, NULL);
    settle();
    g_assert_true(help_guide_is_open(app));
    /* After the References page */
    g_assert_cmpint(gtk_notebook_page_num(nb, app->help_page), ==, 2);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 2);
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(w.win)) == view_of(app));
    g_assert_cmpstr(title_of(app), ==, "LookinFiles User Guide");
    g_assert_false(gtk_widget_get_sensitive(header_child(app, 0)));
    g_assert_false(gtk_widget_get_sensitive(header_child(app, 1)));
    /* A page: Back now */
    help_guide_show(app, "user-guide/vim.md");
    settle();
    gchar* vim_title = g_strdup(title_of(app));
    g_assert_cmpstr(vim_title, !=, "LookinFiles User Guide");
    g_assert_true(gtk_widget_get_sensitive(header_child(app, 0)));
    g_assert_true(press(app, GDK_KEY_H, GDK_SHIFT_MASK));
    g_assert_cmpstr(title_of(app), ==, "LookinFiles User Guide");
    g_assert_true(gtk_widget_get_sensitive(header_child(app, 1)));
    g_signal_emit_by_name(header_child(app, 1), "clicked");
    settle();
    g_assert_cmpstr(title_of(app), ==, vim_title);
    g_free(vim_title);
    /* A page that does not exist */
    help_guide_show(app, "user-guide/nothing.md");
    settle();
    g_assert_cmpstr(title_of(app), ==, "Page Not Found");
    gchar* text = text_of(app);
    g_assert_nonnull(strstr(text, "user-guide/nothing.md"));
    g_free(text);
    /* Contents */
    g_signal_emit_by_name(header_child(app, 2), "clicked");
    settle();
    g_assert_cmpstr(title_of(app), ==, "LookinFiles User Guide");
    /* Tab selects the first link, Enter follows it */
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view_of(app)));
    g_assert_cmpuint(markdown_link_count(b), >, 3);
    g_assert_true(press(app, GDK_KEY_Tab, 0));
    GtkTextIter s, e, ls, le;
    gtk_text_buffer_get_selection_bounds(b, &s, &e);
    markdown_link_get(b, 0, &ls, &le);
    g_assert_true(gtk_text_iter_equal(&s, &ls) && gtk_text_iter_equal(&e, &le));
    g_assert_true(press(app, GDK_KEY_Return, 0));
    g_assert_cmpstr(title_of(app), !=, "LookinFiles User Guide");
    /* A new page forgets the link: Tab starts again from the first one */
    b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view_of(app)));
    g_assert_cmpuint(markdown_link_count(b), >, 1);
    g_assert_true(press(app, GDK_KEY_Tab, 0));
    gtk_text_buffer_get_selection_bounds(b, &s, &e);
    markdown_link_get(b, 0, &ls, &le);
    g_assert_true(gtk_text_iter_equal(&s, &ls) && gtk_text_iter_equal(&e, &le));
    /* j: scrolled down */
    GtkAdjustment* adj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(view_of(app)));
    g_assert_true(press(app, GDK_KEY_G, GDK_SHIFT_MASK));
    g_assert_cmpfloat(gtk_adjustment_get_value(adj), >, 0.0);
    /* Back returns to the place left, a new page then clears Forward */
    GdkRectangle r;
    GtkTextIter top;
    gtk_text_view_get_visible_rect(GTK_TEXT_VIEW(view_of(app)), &r);
    gtk_text_view_get_iter_at_location(GTK_TEXT_VIEW(view_of(app)), &top, 0, r.y);
    gint left = gtk_text_iter_get_offset(&top);
    g_assert_cmpint(left, >, 0);
    gchar* here = g_strdup(title_of(app));
    help_guide_show(app, "user-guide/git.md");
    settle();
    g_assert_true(press(app, GDK_KEY_H, GDK_SHIFT_MASK));
    g_assert_cmpstr(title_of(app), ==, here);
    g_free(here);
    gtk_text_buffer_get_iter_at_mark(b, &top, gtk_text_buffer_get_mark(b, "help-target"));
    g_assert_cmpint(gtk_text_iter_get_offset(&top), ==, left);
    g_assert_true(gtk_widget_get_sensitive(header_child(app, 1)));
    help_guide_show(app, "user-guide/vim.md");
    settle();
    g_assert_false(gtk_widget_get_sensitive(header_child(app, 1)));
    world_free(&w);
}

static void test_search(void) {
    if (no_display()) return;
    World w;
    world_new(&w);
    AppData* app = w.app;
    help_guide_show(app, NULL);
    settle();
    /* n before any search: a notice */
    g_assert_true(press(app, GDK_KEY_n, 0));
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "Search the guide first (the search key of your mode)");
    /* /: the search field */
    g_assert_true(press(app, GDK_KEY_slash, 0));
    GtkWidget* entry = header_child(app, 4);
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(w.win));
    g_assert_true(focus == entry || gtk_widget_is_ancestor(focus, entry));
    gtk_editable_set_text(GTK_EDITABLE(entry), "  minimap  ");
    g_signal_emit_by_name(entry, "activate");
    settle();
    g_assert_cmpstr(title_of(app), ==, "Search: minimap");
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(w.win)) == view_of(app));
    gint matches = tag_count(app, "help-search-match");
    g_assert_cmpint(matches, >, 1);
    g_assert_true(press(app, GDK_KEY_n, 0));
    g_assert_cmpint(tag_count(app, "help-search-current"), ==, 1);
    /* A result followed: the words still highlighted */
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view_of(app)));
    g_assert_cmpuint(markdown_link_count(b), >, 0);
    gchar* url = g_strdup(markdown_link_get(b, 0, NULL, NULL));
    markdown_link_activate(GTK_TEXT_VIEW(view_of(app)), url);
    g_free(url);
    settle();
    g_assert_cmpstr(title_of(app), !=, "Search: minimap");
    g_assert_cmpint(tag_count(app, "help-search-match"), >, 0);
    /* Back: the results again */
    g_assert_true(press(app, GDK_KEY_H, GDK_SHIFT_MASK));
    g_assert_cmpstr(title_of(app), ==, "Search: minimap");
    /* Words in no page */
    gtk_editable_set_text(GTK_EDITABLE(entry), "zzqqxx");
    g_signal_emit_by_name(entry, "activate");
    settle();
    /* only the title of the results page holds them */
    g_assert_cmpint(tag_count(app, "help-search-match"), ==, 1);
    g_assert_true(press(app, GDK_KEY_n, 0));
    g_assert_cmpint(tag_count(app, "help-search-current"), ==, 1);
    /* ?: the cheat sheet */
    g_assert_true(press(app, GDK_KEY_question, GDK_SHIFT_MASK));
    g_assert_true(gtk_widget_get_visible(app->help_window));
    world_free(&w);
}

static void test_close(void) {
    if (no_display()) return;
    World w;
    world_new(&w);
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    help_guide_show(app, NULL);
    settle();
    gtk_notebook_set_current_page(nb, 0);
    settle();
    g_assert_false(help_guide_close_shown(app));
    help_guide_show(app, NULL);
    settle();
    /* Current but not shown (viewer hidden): not closed */
    gtk_widget_set_visible(app->viewer_box, FALSE);
    settle();
    g_assert_false(help_guide_close_shown(app));
    gtk_widget_set_visible(app->viewer_box, TRUE);
    settle();
    g_assert_true(help_guide_close_shown(app));
    g_assert_false(help_guide_is_open(app));
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    /* Close button, middle click */
    help_guide_show(app, NULL);
    settle();
    g_signal_emit_by_name(header_child(app, 6), "clicked");
    settle();
    g_assert_false(help_guide_is_open(app));
    help_guide_show(app, NULL);
    settle();
    GtkWidget* label = gtk_notebook_get_tab_label(nb, app->help_page);
    GListModel* ctls = gtk_widget_observe_controllers(label);
    for (guint k = 0; k < g_list_model_get_n_items(ctls); k++) {
        GtkEventController* c = g_list_model_get_item(ctls, k);
        if (GTK_IS_GESTURE_CLICK(c)) g_signal_emit_by_name(c, "released", 1, 2.0, 2.0);
        g_object_unref(c);
    }
    g_object_unref(ctls);
    settle();
    g_assert_false(help_guide_is_open(app));
    /* Workspaces: put aside with its page, back, removed */
    help_guide_show(app, "user-guide/git.md");
    settle();
    gchar* title = g_strdup(title_of(app));
    GtkWidget* page = app->help_page;
    help_guide_workspace_hidden(app, &app->workspaces[0]);
    g_assert_false(help_guide_is_open(app));
    g_assert_true(app->workspaces[0].help_page == page);
    help_guide_workspace_shown(app, &app->workspaces[0]);
    g_assert_true(app->help_page == page);
    g_assert_cmpstr(title_of(app), ==, title);
    g_free(title);
    app->current_ws = 0;
    help_guide_workspace_removed(app, &app->workspaces[1]);
    g_assert_true(help_guide_is_open(app));
    help_guide_workspace_removed(app, &app->workspaces[0]);
    g_assert_false(help_guide_is_open(app));
    help_guide_show(NULL, NULL);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/help_guide/pages", test_pages);
    g_test_add_func("/help_guide/search", test_search);
    g_test_add_func("/help_guide/close", test_close);
    return g_test_run();
}
