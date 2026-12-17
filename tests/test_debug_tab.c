/* Unit tests of debug_tab (rust/lookin/src/debug/debug_tab.rs): the tab
 * opened in the preview notebook, its state (status, buttons, entry), the
 * console (tags of each kind, invalid UTF-8 made valid, cleared), an
 * expression entered, the call stack set without calling back and chosen
 * by the user, the scopes unfolded when asked (their children read once),
 * the session's tab closed then reopened as it was, another workspace's
 * tab parked and shown again. Needs a display: skipped without one. */
#include "debug/debug_tab.h"
#include "display_test.h"

#include <string.h>

static GString* calls;

static void act(AppData* app, DebugAction action) {
    (void)app;
    g_string_append_printf(calls, "act %d;", action);
}

static void select_frame(AppData* app, guint index) {
    (void)app;
    g_string_append_printf(calls, "frame %u;", index);
}

static void fetch(AppData* app, gint64 reference, GListStore* store) {
    (void)app;
    g_string_append_printf(calls, "fetch %" G_GINT64_FORMAT ";", reference);
    DebugVar* v = debug_var_new("x", "42", "int", 0);
    g_list_store_append(store, v);
    g_object_unref(v);
}

static void evaluate(AppData* app, const gchar* expression) {
    (void)app;
    g_string_append_printf(calls, "eval %s;", expression);
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* The n-th widget of type t under w, depth first */
static GtkWidget* find(GtkWidget* w, GType t, gint* n) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t) && (*n)-- == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find(c, t, n);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* nth(GtkWidget* w, GType t, gint n) {
    return find(w, t, &n);
}

static GtkWidget* button(GtkWidget* page, const gchar* tip) {
    for (gint i = 0;; i++) {
        GtkWidget* b = nth(page, GTK_TYPE_BUTTON, i);
        g_assert_nonnull(b);
        if (g_strcmp0(gtk_widget_get_tooltip_text(b), tip) == 0) return b;
    }
}

typedef struct {
    AppData* app;
    GtkWidget* win;
} Fixture;

static void setup(Fixture* f) {
    f->app = g_new0(AppData, 1);
    f->app->num_workspaces = 2;
    f->app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(f->app->notebook), gtk_label_new("preview"), NULL);
    f->win = display_test_window(f->app->notebook);
    gtk_window_set_default_size(GTK_WINDOW(f->win), 900, 700);
    f->app->window = GTK_WINDOW(f->win);
    DebugTabActions a = {act, select_frame, fetch, evaluate};
    debug_tab_set_actions(&a);
    g_string_truncate(calls, 0);
}

static void teardown(Fixture* f) {
    debug_tab_set_actions(NULL);
    gtk_window_destroy(GTK_WINDOW(f->win));
    spin(20);
    g_clear_object(&f->app->debug_parked_page);
    for (gint i = 0; i < f->app->num_workspaces; i++) g_clear_object(&f->app->workspaces[i].debug_page);
    /* f->app kept: the page freed later may still point to it */
}

static GtkWidget* status(GtkWidget* page) {
    return nth(page, GTK_TYPE_LABEL, 0);
}

static void test_state(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    debug_tab_show(f.app, TRUE);
    GtkWidget* page = f.app->debug_page;
    g_assert_nonnull(page);
    g_assert_true(f.app->debug_session_page == page);
    GtkNotebook* nb = GTK_NOTEBOOK(f.app->notebook);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 2);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 1);
    g_assert_true(gtk_notebook_get_tab_reorderable(nb, page));
    g_assert_true(gtk_notebook_get_tab_detachable(nb, page));
    g_assert_true(debug_tab_open(f.app) == page);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(status(page))), ==, "Not debugging (F5 starts)");
    GtkWidget* cont = button(page, "Start or Continue (F5)");
    GtkWidget* pause = button(page, "Pause (F6)");
    GtkWidget* over = button(page, "Step Over (F10)");
    GtkWidget* stop = button(page, "Stop (Shift+F5)");
    GtkWidget* entry = nth(page, GTK_TYPE_ENTRY, 0);
    g_assert_true(gtk_widget_has_css_class(entry, "debug-eval"));
    g_assert_true(gtk_widget_get_sensitive(cont));
    g_assert_false(gtk_widget_get_sensitive(pause));
    g_assert_false(gtk_widget_get_sensitive(stop));
    g_assert_false(gtk_widget_get_sensitive(entry));
    debug_tab_set_state(f.app, DEBUG_STATE_RUNNING, "a <b> & c");
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(status(page))), ==, "<b>Running</b>  a &lt;b&gt; &amp; c");
    g_assert_false(gtk_widget_get_sensitive(cont));
    g_assert_true(gtk_widget_get_sensitive(pause));
    g_assert_false(gtk_widget_get_sensitive(over));
    g_assert_true(gtk_widget_get_sensitive(stop));
    debug_tab_set_state(f.app, DEBUG_STATE_STOPPED, "");
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(status(page))), ==, "<b>Paused</b>");
    g_assert_true(gtk_widget_get_sensitive(cont));
    g_assert_false(gtk_widget_get_sensitive(pause));
    g_assert_true(gtk_widget_get_sensitive(over));
    g_assert_true(gtk_widget_get_sensitive(entry));
    debug_tab_set_state(f.app, DEBUG_STATE_STARTING, NULL);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(status(page))), ==, "Starting…");
    /* The buttons call the actions */
    g_signal_emit_by_name(stop, "clicked");
    g_assert_cmpstr(calls->str, ==, "act 6;");
    teardown(&f);
}

static void test_console(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    debug_tab_show(f.app, FALSE);
    GtkWidget* page = f.app->debug_page;
    GtkTextBuffer* buf = gtk_text_view_get_buffer(GTK_TEXT_VIEW(nth(page, GTK_TYPE_TEXT_VIEW, 0)));
    debug_tab_append(f.app, "out\n", DEBUG_OUT_PROGRAM);
    debug_tab_append(f.app, "err\xff\n", DEBUG_OUT_ERROR);
    debug_tab_append(f.app, "info\n", DEBUG_OUT_INFO);
    debug_tab_append(f.app, "res\n", DEBUG_OUT_RESULT);
    debug_tab_append(f.app, NULL, DEBUG_OUT_INFO);
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buf, &a, &b);
    gchar* text = gtk_text_buffer_get_text(buf, &a, &b, FALSE);
    g_assert_cmpstr(text, ==, "out\nerr\xef\xbf\xbd\ninfo\nres\n");
    g_free(text);
    static const gchar* const TAGS[] = {NULL, "debug-error", "debug-info", "debug-result"};
    for (gint line = 0; line < 4; line++) {
        gtk_text_buffer_get_iter_at_line(buf, &a, line);
        GSList* tags = gtk_text_iter_get_tags(&a);
        if (TAGS[line] == NULL) {
            g_assert_null(tags);
        } else {
            g_assert_cmpint(g_slist_length(tags), ==, 1);
            gchar* name = NULL;
            g_object_get(tags->data, "name", &name, NULL);
            g_assert_cmpstr(name, ==, TAGS[line]);
            g_free(name);
        }
        g_slist_free(tags);
    }
    /* An expression: echoed, evaluated, the entry emptied; none when empty */
    debug_tab_set_state(f.app, DEBUG_STATE_STOPPED, NULL);
    GtkWidget* entry = nth(page, GTK_TYPE_ENTRY, 0);
    gtk_editable_set_text(GTK_EDITABLE(entry), "x + 1");
    g_signal_emit_by_name(entry, "activate");
    g_assert_cmpstr(calls->str, ==, "eval x + 1;");
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(entry)), ==, "");
    g_signal_emit_by_name(entry, "activate");
    g_assert_cmpstr(calls->str, ==, "eval x + 1;");
    gtk_text_buffer_get_bounds(buf, &a, &b);
    text = gtk_text_buffer_get_text(buf, &a, &b, FALSE);
    g_assert_true(g_str_has_suffix(text, "res\n> x + 1\n"));
    g_free(text);
    debug_tab_clear(f.app);
    g_assert_cmpint(gtk_text_buffer_get_char_count(buf), ==, 0);
    /* Past 2 M characters, the first half (1 M) goes before the next text
     * (the tab not in front: no layout of it all) */
    gsize len = 800000;
    gchar* big = g_malloc(len + 1);
    memset(big, 'a', len);
    big[len] = '\0';
    for (gint i = 0; i < 3; i++) debug_tab_append(f.app, big, DEBUG_OUT_PROGRAM);
    g_assert_cmpint(gtk_text_buffer_get_char_count(buf), ==, 2400000);
    big[0] = 'z';
    debug_tab_append(f.app, big, DEBUG_OUT_PROGRAM);
    g_assert_cmpint(gtk_text_buffer_get_char_count(buf), ==, 3200000 - 1024 * 1024);
    g_free(big);
    teardown(&f);
}

static void test_frames_scopes(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    debug_tab_show(f.app, TRUE);
    GtkWidget* page = f.app->debug_page;
    spin(30);
    const gchar* frames[] = {"main  main.c:3", "start", NULL};
    debug_tab_set_frames(f.app, frames, 1);
    GtkSelectionModel* fsel = gtk_list_view_get_model(GTK_LIST_VIEW(nth(page, GTK_TYPE_LIST_VIEW, 0)));
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(fsel)), ==, 2);
    g_assert_cmpuint(gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(fsel)), ==, 1);
    g_assert_cmpstr(calls->str, ==, ""); /* set, not chosen */
    gtk_single_selection_set_selected(GTK_SINGLE_SELECTION(fsel), 0);
    g_assert_cmpstr(calls->str, ==, "frame 0;");
    g_string_truncate(calls, 0);
    /* The scopes: the ones to unfold unfolded at once; the children of a
     * variable with a reference read once (the model asks them to know
     * whether a row unfolds), none for a leaf */
    GListStore* scopes = g_list_store_new(DEBUG_TYPE_VAR);
    DebugVar* locals = debug_var_new("Locals", NULL, NULL, 10);
    debug_var_set_unfold(locals, TRUE);
    DebugVar* regs = debug_var_new("Registers", NULL, "", 20);
    DebugVar* leaf = debug_var_new("n", "1", "", 0);
    g_list_store_append(scopes, locals);
    g_list_store_append(scopes, regs);
    g_list_store_append(scopes, leaf);
    g_object_unref(locals);
    g_object_unref(regs);
    g_object_unref(leaf);
    debug_tab_set_scopes(f.app, scopes);
    GListModel* rows = G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(nth(page, GTK_TYPE_LIST_VIEW, 1))));
    g_assert_nonnull(strstr(calls->str, "fetch 10;"));
    g_assert_cmpuint(g_list_model_get_n_items(rows), ==, 4); /* Locals, x, Registers, n */
    GtkTreeListRow* row = g_list_model_get_item(rows, 2);
    g_assert_true(gtk_tree_list_row_is_expandable(row));
    g_assert_false(gtk_tree_list_row_get_expanded(row));
    gtk_tree_list_row_set_expanded(row, TRUE);
    gtk_tree_list_row_set_expanded(row, FALSE);
    gtk_tree_list_row_set_expanded(row, TRUE); /* read once */
    g_assert_cmpuint(g_list_model_get_n_items(rows), ==, 5); /* Locals, x, Registers, x, n */
    g_assert_cmpstr(calls->str, ==, "fetch 10;fetch 20;");
    g_object_unref(row);
    row = g_list_model_get_item(rows, 4);
    g_assert_false(gtk_tree_list_row_is_expandable(row)); /* no reference: a leaf */
    g_object_unref(row);
    debug_tab_set_scopes(f.app, NULL);
    g_assert_cmpuint(g_list_model_get_n_items(rows), ==, 0);
    debug_tab_set_frames(f.app, NULL, 0);
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(fsel)), ==, 0);
    teardown(&f);
}

static void test_close_reopen(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    debug_tab_show(f.app, TRUE);
    GtkWidget* page = f.app->debug_page;
    debug_tab_append(f.app, "kept\n", DEBUG_OUT_INFO);
    spin(30);
    g_assert_true(debug_tab_close_shown(f.app));
    g_assert_null(f.app->debug_page);
    g_assert_true(f.app->debug_parked_page == page);
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(f.app->notebook)), ==, 1);
    g_assert_false(debug_tab_close_shown(f.app));
    debug_tab_append(f.app, "more\n", DEBUG_OUT_INFO); /* still written to */
    debug_tab_reopen_closed(f.app);
    g_assert_true(f.app->debug_page == page);
    g_assert_null(f.app->debug_parked_page);
    GtkTextBuffer* buf = gtk_text_view_get_buffer(GTK_TEXT_VIEW(nth(page, GTK_TYPE_TEXT_VIEW, 0)));
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buf, &a, &b);
    gchar* text = gtk_text_buffer_get_text(buf, &a, &b, FALSE);
    g_assert_cmpstr(text, ==, "kept\nmore\n");
    g_free(text);
    /* Another workspace: the page parked with the one left, back with it */
    debug_tab_workspace_hidden(f.app, &f.app->workspaces[0]);
    g_assert_null(f.app->debug_page);
    g_assert_true(f.app->workspaces[0].debug_page == page);
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(f.app->notebook)), ==, 1);
    f.app->current_ws = 1;
    debug_tab_show(f.app, FALSE); /* a tab of its own takes the session */
    GtkWidget* other = f.app->debug_page;
    g_assert_true(other != NULL && other != page);
    g_assert_true(f.app->debug_session_page == other);
    debug_tab_workspace_hidden(f.app, &f.app->workspaces[1]);
    f.app->current_ws = 0;
    debug_tab_workspace_shown(f.app, &f.app->workspaces[0]);
    g_assert_true(f.app->debug_page == page);
    g_assert_null(f.app->workspaces[0].debug_page);
    debug_tab_workspace_removed(f.app, &f.app->workspaces[1]);
    g_assert_null(f.app->workspaces[1].debug_page);
    debug_tab_close(f.app);
    g_assert_null(f.app->debug_page);
    g_assert_null(f.app->debug_parked_page); /* not the session's: gone */
    teardown(&f);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    calls = g_string_new(NULL);
    g_test_add_func("/debug_tab/state", test_state);
    g_test_add_func("/debug_tab/console", test_console);
    g_test_add_func("/debug_tab/frames_scopes", test_frames_scopes);
    g_test_add_func("/debug_tab/close_reopen", test_close_reopen);
    return g_test_run();
}
