/* Unit tests of task_page (rust/lookin/src/tasks/task_page.rs): the Build
 * page opened empty (its note), begun (inserted after the result pages,
 * in front or not, its header running with the counts), its output shown
 * in batches and cut past its limit, its messages (rows: icon of the kind,
 * text, the file relative to the folder, line and column), finished
 * (done, failed with a status, stopped, the counts and the time), the
 * header's buttons (the actions set), F8 without a place to go, the page
 * closed (button, middle click, Ctrl+W only when shown), the workspaces'
 * pages put aside, back and removed; calls on NULL. Needs a display:
 * skipped without one. */
#include "tasks/task_page.h"
#include "display_test.h"
#include "theme/palette.h"

#include <string.h>

static GString* calls;

static void act_again(AppData* app) {
    g_string_append_printf(calls, "[again %d]", app != NULL);
}

static void act_stop(AppData* app) {
    g_string_append_printf(calls, "[stop %d]", app != NULL);
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static GtkWidget* nth(GtkWidget* w, GType type, gint* k) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type) && (*k)-- == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = nth(c, type, k);
        if (found != NULL) return found;
    }
    return NULL;
}

static GtkWidget* find(GtkWidget* w, GType type, gint k) {
    return nth(w, type, &k);
}

static gboolean has_label(GtkWidget* w, const gchar* text);

static const gchar* header(GtkWidget* page) {
    return gtk_label_get_label(GTK_LABEL(find(page, GTK_TYPE_LABEL, 0)));
}

static gchar* output(GtkWidget* page) {
    GtkTextBuffer* buf = gtk_text_view_get_buffer(GTK_TEXT_VIEW(find(page, GTK_TYPE_TEXT_VIEW, 0)));
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buf, &a, &b);
    return gtk_text_buffer_get_text(buf, &a, &b, TRUE);
}

static guint rows(GtkWidget* page) {
    GtkWidget* list = find(page, GTK_TYPE_LIST_VIEW, 0);
    return g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list))));
}

/* fmt with %s for the subtle colour (each one) */
static gchar* sub(const gchar* fmt) {
    GString* s = g_string_new(NULL);
    for (const gchar* c = fmt; *c != '\0'; c++) {
        if (c[0] == '%' && c[1] == 's') {
            g_string_append(s, palette_color(PAL_FG_SUBTLE));
            c++;
        } else {
            g_string_append_c(s, *c);
        }
    }
    return g_string_free(s, FALSE);
}

static void assert_header(GtkWidget* page, const gchar* fmt) {
    gchar* want = sub(fmt);
    g_assert_cmpstr(header(page), ==, want);
    g_free(want);
}

static gboolean has_markup(GtkWidget* w, const gchar* fmt) {
    gchar* want = sub(fmt);
    gboolean found = has_label(w, want);
    g_free(want);
    return found;
}

static gboolean has_label(GtkWidget* w, const gchar* text) {
    if (GTK_IS_LABEL(w) && strcmp(gtk_label_get_label(GTK_LABEL(w)), text) == 0) return TRUE;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (has_label(c, text)) return TRUE;
    }
    return FALSE;
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* refs;
} World;

static void world_new(World* w) {
    calls = g_string_new(NULL);
    w->app = g_new0(AppData, 1);
    w->win = gtk_window_new();
    w->app->window = GTK_WINDOW(w->win);
    gtk_window_set_default_size(GTK_WINDOW(w->win), 800, 600);
    w->app->notebook = gtk_notebook_new();
    GtkNotebook* nb = GTK_NOTEBOOK(w->app->notebook);
    for (gint i = 0; i < 4; i++) gtk_notebook_append_page(nb, gtk_label_new("p"), gtk_label_new("t"));
    w->refs = gtk_notebook_get_nth_page(nb, 2);
    w->app->refs_page = w->refs;
    w->app->num_workspaces = 2;
    gtk_window_set_child(GTK_WINDOW(w->win), w->app->notebook);
    gtk_window_present(GTK_WINDOW(w->win));
    spin(50);
}

static void world_free(World* w) {
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(30);
    g_string_free(calls, TRUE);
}

static void test_run(void) {
    if (no_display()) return;
    World w;
    world_new(&w);
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    task_page_set_actions(act_again, act_stop);
    /* Opened empty */
    GtkWidget* page = task_page_open(app);
    g_assert_nonnull(page);
    g_assert_true(page == app->build_page);
    g_assert_true(gtk_widget_has_css_class(page, "task-build"));
    g_assert_cmpint(gtk_notebook_page_num(nb, page), ==, 3); /* after the references */
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 0);
    g_assert_true(gtk_notebook_get_tab_reorderable(nb, page));
    g_assert_true(gtk_notebook_get_tab_detachable(nb, page));
    g_assert_true(has_label(gtk_notebook_get_tab_label(nb, page), "Build"));
    assert_header(page, "<span foreground=\"%s\">No task run yet — press F7 to build the project</span>");
    g_assert_true(task_page_open(app) == page);
    GtkWidget* again = find(page, GTK_TYPE_BUTTON, 0);
    GtkWidget* stop = find(page, GTK_TYPE_BUTTON, 1);
    GtkWidget* close = find(page, GTK_TYPE_BUTTON, 2);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(again), ==, "Run Again (F7)");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(stop), ==, "Stop (Ctrl+F7)");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(close), ==, "Close Build");
    g_assert_false(gtk_widget_get_sensitive(stop));

    /* Begun in front */
    gchar* dir = g_build_filename(g_get_home_dir(), "proj", NULL);
    GtkWidget* run = task_page_begin(app, "make <x>", dir, TRUE);
    g_assert_true(run == page);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 3);
    g_assert_true(gtk_widget_get_sensitive(stop));
    assert_header(page, "<b>make &lt;x&gt;</b>  <span foreground=\"%s\">~/proj</span>  running…");
    g_signal_emit_by_name(again, "clicked");
    g_signal_emit_by_name(stop, "clicked");
    g_assert_cmpstr(calls->str, ==, "[again 1][stop 1]");

    /* Output: shown in a batch */
    task_page_append_output(run, "one\ntwo\n");
    task_page_append_output(run, NULL);
    gchar* text = output(page);
    g_assert_cmpstr(text, ==, "");
    g_free(text);
    spin(250);
    text = output(page);
    g_assert_cmpstr(text, ==, "one\ntwo\n");
    g_free(text);

    /* Messages */
    gchar* file = g_build_filename(dir, "src", "a.c", NULL);
    TaskMessage m = {TASK_MSG_ERROR, file, 3, 4, "bad <thing>", 1};
    task_page_add_message(run, &m);
    assert_header(page, "<b>make &lt;x&gt;</b>  <span foreground=\"%s\">~/proj</span>  running… 1 error");
    TaskMessage m2 = {TASK_MSG_WARNING, "/elsewhere/b.c", 5, 0, "meh", 0};
    task_page_add_message(run, &m2);
    task_page_add_message(run, &m2);
    TaskMessage m3 = {TASK_MSG_NOTE, NULL, 0, 0, "note", 0};
    task_page_add_message(run, &m3);
    task_page_add_message(run, NULL);
    task_page_add_message(NULL, &m3);
    assert_header(page, "<b>make &lt;x&gt;</b>  <span foreground=\"%s\">~/proj</span>  running… 1 error, 2 warnings");
    g_assert_cmpuint(rows(page), ==, 4);
    cairo_surface_destroy(display_test_render(page));
    spin(50);
    g_assert_true(has_markup(page, "bad &lt;thing&gt;  <span foreground=\"%s\">src/a.c:3:4</span>"));
    g_assert_true(has_markup(page, "meh  <span foreground=\"%s\">/elsewhere/b.c:5</span>"));
    g_assert_true(has_markup(page, "note  <span foreground=\"%s\"></span>"));
    /* A row activated: the output line of its message (no editor: no file there) */
    task_page_append_output(run, "a\nb\nc\n");
    task_page_finish(run, TRUE, 0, FALSE, 0, 0, 0);
    task_page_begin(app, "make <x>", dir, FALSE);
    g_object_unref(run);
    GtkTextBuffer* buf = gtk_text_view_get_buffer(GTK_TEXT_VIEW(find(page, GTK_TYPE_TEXT_VIEW, 0)));
    task_page_append_output(run, "l0\nl1\nl2\n");
    TaskMessage n1 = {TASK_MSG_NOTE, NULL, 0, 0, "n1", 1};
    TaskMessage n9 = {TASK_MSG_NOTE, NULL, 0, 0, "n9", 9};
    TaskMessage e2 = {TASK_MSG_ERROR, "/nowhere/e.c", 2, 0, "e", 2};
    TaskMessage w0 = {TASK_MSG_WARNING, "/nowhere/w.c", 0, 0, "w", 0};
    TaskMessage nf = {TASK_MSG_NOTE, "/nowhere/n.c", 1, 0, "nf", 0};
    task_page_add_message(run, &n1);
    task_page_add_message(run, &e2);
    task_page_add_message(run, &nf);
    task_page_add_message(run, &w0);
    task_page_add_message(run, &n9);
    task_page_add_message(run, &e2);
    task_page_finish(run, TRUE, 0, FALSE, 0, 2, 1);
    GtkWidget* list = find(page, GTK_TYPE_LIST_VIEW, 0);
    GtkSingleSelection* sel = GTK_SINGLE_SELECTION(gtk_list_view_get_model(GTK_LIST_VIEW(list)));
    GtkTextIter at;
    g_signal_emit_by_name(list, "activate", 0);
    gtk_text_buffer_get_iter_at_mark(buf, &at, gtk_text_buffer_get_insert(buf));
    g_assert_cmpint(gtk_text_iter_get_line(&at), ==, 1);
    g_signal_emit_by_name(list, "activate", 4); /* past the output: stays */
    gtk_text_buffer_get_iter_at_mark(buf, &at, gtk_text_buffer_get_insert(buf));
    g_assert_cmpint(gtk_text_iter_get_line(&at), ==, 1);
    g_signal_emit_by_name(list, "activate", 1);
    gtk_text_buffer_get_iter_at_mark(buf, &at, gtk_text_buffer_get_insert(buf));
    g_assert_cmpint(gtk_text_iter_get_line(&at), ==, 2);
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, GTK_INVALID_LIST_POSITION);
    /* F8 and Shift+F8: the messages with a file, notes left out, round */
    g_assert_true(task_page_step(app, TRUE));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 1);
    g_assert_true(task_page_step(app, TRUE));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 3);
    gtk_text_buffer_get_iter_at_mark(buf, &at, gtk_text_buffer_get_insert(buf));
    g_assert_cmpint(gtk_text_iter_get_line(&at), ==, 0);
    g_assert_true(task_page_step(app, TRUE));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 5);
    g_assert_true(task_page_step(app, TRUE));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 1);
    g_assert_true(task_page_step(app, FALSE));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 5);
    g_assert_true(task_page_step(app, FALSE));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 3);
    task_page_begin(app, "make <x>", dir, FALSE);
    g_object_unref(run);
    g_assert_false(task_page_step(app, TRUE));
    task_page_append_output(run, "one\ntwo\n");
    task_page_add_message(run, &m);
    task_page_add_message(run, &m2);
    task_page_add_message(run, &m2);
    task_page_add_message(run, &m3);

    /* Finished: output flushed, the counts given, the time */
    task_page_append_output(run, "three\n");
    task_page_finish(run, FALSE, 2, FALSE, 1500000, 1, 2);
    text = output(page);
    g_assert_cmpstr(text, ==, "one\ntwo\nthree\n");
    g_free(text);
    g_assert_false(gtk_widget_get_sensitive(stop));
    assert_header(page, "<b>make &lt;x&gt;</b>  <span foreground=\"%s\">~/proj</span>  "
                                      "1 error, 2 warnings, failed (exit status 2) · 1.5s");
    task_page_finish(run, TRUE, 0, FALSE, 0, 0, 0);
    g_assert_true(g_str_has_suffix(header(page), "  done · 0.0s"));
    task_page_finish(run, FALSE, -1, FALSE, 0, 0, 0);
    g_assert_true(g_str_has_suffix(header(page), "  failed · 0.0s"));
    task_page_finish(run, TRUE, 0, TRUE, 0, 0, 1);
    g_assert_true(g_str_has_suffix(header(page), "  1 warning, stopped · 0.0s"));
    /* A message after the end: the header stays */
    task_page_add_message(run, &m);
    g_assert_true(g_str_has_suffix(header(page), "  1 warning, stopped · 0.0s"));

    /* Begun again, behind: emptied, not in front */
    gtk_notebook_set_current_page(nb, 0);
    GtkWidget* run2 = task_page_begin(app, NULL, "/x", FALSE);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 0);
    g_assert_cmpuint(rows(page), ==, 0);
    assert_header(page, "<b></b>  <span foreground=\"%s\">/x</span>  running…");
    text = output(page);
    g_assert_cmpstr(text, ==, "");
    g_free(text);
    /* Past the limit: cut, said once */
    GString* big = g_string_new(NULL);
    for (gint i = 0; i < 20001; i++) g_string_append(big, "x\n");
    task_page_append_output(run2, big->str);
    task_page_append_output(run2, "more\n");
    g_string_free(big, TRUE);
    task_page_finish(run2, TRUE, 0, FALSE, 0, 0, 0);
    text = output(page);
    g_assert_true(g_str_has_suffix(text, "x\n(the rest of the output is not shown)\n"));
    g_free(text);
    task_page_present(run2);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 3);
    task_page_present(NULL);
    /* F8 over notes only: nothing */
    g_object_unref(task_page_begin(app, "t", "/x", FALSE));
    task_page_add_message(run2, &m3);
    g_assert_false(task_page_step(app, TRUE));
    g_assert_false(task_page_step(app, FALSE));
    g_object_unref(run2);

    /* Ctrl+W: only when current */
    gtk_notebook_set_current_page(nb, 0);
    spin(30);
    g_assert_false(task_page_close_shown(app));
    gtk_notebook_set_current_page(nb, 3);
    spin(30);
    g_assert_true(task_page_close_shown(app));
    g_assert_null(app->build_page);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 4);
    g_assert_false(task_page_close_shown(app));
    g_assert_false(task_page_step(app, TRUE));
    /* The run still writes to its page, out of the notebook */
    task_page_append_output(run, "late\n");
    task_page_finish(run, TRUE, 0, FALSE, 0, 0, 0);
    g_object_unref(run);

    /* Ctrl+W: not when shown in another notebook (not the preview's) */
    page = task_page_open(app);
    GtkWidget* other = gtk_notebook_new();
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    g_object_ref(app->notebook);
    gtk_window_set_child(GTK_WINDOW(w.win), box);
    gtk_box_append(GTK_BOX(box), app->notebook);
    g_object_unref(app->notebook);
    gtk_box_append(GTK_BOX(box), other);
    g_object_ref(page);
    gtk_notebook_remove_page(nb, gtk_notebook_page_num(nb, page));
    gtk_notebook_append_page(GTK_NOTEBOOK(other), page, gtk_label_new("b"));
    g_object_unref(page);
    gtk_notebook_set_current_page(nb, 0);
    spin(30);
    g_assert_true(gtk_widget_get_mapped(page));
    g_assert_false(task_page_close_shown(app));
    g_assert_true(app->build_page == page);
    g_object_ref(page);
    gtk_notebook_remove_page(GTK_NOTEBOOK(other), 0);
    gtk_notebook_append_page(nb, page, gtk_label_new("b"));
    g_object_unref(page);
    task_page_close(app);
    g_assert_null(app->build_page);

    /* The close button; the middle click on the tab */
    page = task_page_open(app);
    g_signal_emit_by_name(find(page, GTK_TYPE_BUTTON, 2), "clicked");
    g_assert_null(app->build_page);
    page = task_page_open(app);
    GListModel* ctrls = gtk_widget_observe_controllers(gtk_notebook_get_tab_label(nb, page));
    for (guint i = 0; i < g_list_model_get_n_items(ctrls); i++) {
        GtkEventController* c = g_list_model_get_item(ctrls, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == GDK_BUTTON_MIDDLE) {
            g_signal_emit_by_name(c, "released", 1, 2.0, 2.0);
        }
        g_object_unref(c);
    }
    g_object_unref(ctrls);
    g_assert_null(app->build_page);
    task_page_close(app);
    task_page_close(NULL);
    g_assert_null(task_page_open(NULL));
    g_free(file);
    g_free(dir);
    world_free(&w);
}

static void test_workspaces(void) {
    if (no_display()) return;
    World w;
    world_new(&w);
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    GtkWidget* page = task_page_open(app);
    task_page_workspace_hidden(app, &app->workspaces[0]);
    g_assert_null(app->build_page);
    g_assert_true(app->workspaces[0].build_page == page);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 4);
    task_page_workspace_shown(app, &app->workspaces[1]); /* none there */
    g_assert_null(app->build_page);
    task_page_workspace_shown(app, &app->workspaces[0]);
    g_assert_true(app->build_page == page);
    g_assert_null(app->workspaces[0].build_page);
    g_assert_cmpint(gtk_notebook_page_num(nb, page), ==, 3);
    /* Removed: the one shown takes its page away */
    app->current_ws = 1;
    task_page_workspace_removed(app, &app->workspaces[0]);
    g_assert_true(app->build_page == page);
    task_page_workspace_removed(app, &app->workspaces[1]);
    g_assert_null(app->build_page);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 4);
    page = task_page_open(app);
    task_page_workspace_hidden(app, &app->workspaces[0]);
    task_page_workspace_removed(app, &app->workspaces[0]);
    g_assert_null(app->workspaces[0].build_page);
    /* Calls on NULL; no notebook */
    task_page_workspace_hidden(NULL, &app->workspaces[0]);
    task_page_workspace_hidden(app, NULL);
    task_page_workspace_shown(app, NULL);
    task_page_workspace_removed(NULL, NULL);
    g_assert_false(task_page_close_shown(NULL));
    GtkWidget* notebook = app->notebook;
    app->notebook = NULL;
    g_assert_null(task_page_open(app));
    g_assert_null(task_page_begin(app, "x", "/x", TRUE));
    app->notebook = notebook;
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/task_page/run", test_run);
    g_test_add_func("/task_page/workspaces", test_workspaces);
    return g_test_run();
}
