/* Unit tests of diff_tab (rust/lookin/src/preview/diff_tab.rs): the file
 * selected for compare (its notice), Diff tabs of two texts (titles,
 * headers, stats, hunk counter, buttons; identical texts), hunk navigation
 * by buttons and keys (]c, [c, Alt+Down/Up, M-n/M-p), Split / Unified,
 * Swap, of two files (errors: missing, binary, too large; Latin-1
 * converted), against Git HEAD (a temporary repository made with git:
 * working tree, buffer text, outside a repository), Refresh and F5 after a
 * change on disk, Edit / Enter opening the file at the line (the editor's
 * open hook: a stand-in tab), the views scrolled together, closing (Ctrl+W
 * by focus or by the page shown, middle click, a tab closed while it
 * compares), the workspaces (hidden, shown, removed). Every comparison is
 * polled for (up to 10 s). Needs a display: skipped without one. */
#include "preview/diff_tab.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "display_test.h"
#include "diff_tab_spy.h"

#include <glib/gstdio.h>
#include <string.h>

static gchar* tmp;
static GString* opened;

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* other; /* an entry outside the tabs */
} World;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* The editor: a stand-in tab per file (300 lines, no view), the opening noted */
static gboolean on_open(AppData* app, const gchar* name, const gchar* full, gboolean dedicated) {
    (void)dedicated;
    g_string_append_printf(opened, "[open %s]", name);
    for (GList* l = app->editors; l != NULL; l = l->next) {
        if (g_strcmp0(((EditorTab*)l->data)->path, full) == 0) return TRUE;
    }
    EditorTab* t = g_new0(EditorTab, 1);
    t->app = app;
    t->name = g_strdup(name);
    t->path = g_strdup(full);
    t->buffer = gtk_text_buffer_new(NULL);
    GString* s = g_string_new(NULL);
    for (gint i = 0; i < 300; i++) g_string_append_printf(s, "line %d\n", i);
    gtk_text_buffer_set_text(t->buffer, s->str, -1);
    g_string_free(s, TRUE);
    app->editors = g_list_append(app->editors, t);
    return TRUE;
}

/* The cursor line of the stand-in tab of name, -1 without one */
static gint editor_line(World* w, const gchar* name) {
    for (GList* l = w->app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        if (g_strcmp0(t->name, name) == 0) {
            GtkTextIter it;
            gtk_text_buffer_get_iter_at_mark(t->buffer, &it, gtk_text_buffer_get_insert(t->buffer));
            return gtk_text_iter_get_line(&it);
        }
    }
    return -1;
}

/* The stand-in tab of name put on line */
static void set_editor_line(World* w, const gchar* name, gint line) {
    for (GList* l = w->app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        if (g_strcmp0(t->name, name) == 0) {
            GtkTextIter it;
            gtk_text_buffer_get_iter_at_line(t->buffer, &it, line);
            gtk_text_buffer_place_cursor(t->buffer, &it);
        }
    }
}

static void on_status(AppData* app) {
    g_string_append_printf(opened, "[notice %s]", app_notice_get(app, NULL, NULL));
}

static World world(void) {
    World w = {g_new0(AppData, 1), gtk_window_new(), gtk_entry_new()};
    w.app->window = GTK_WINDOW(w.win);
    w.app->num_workspaces = 2;
    gtk_window_set_default_size(GTK_WINDOW(w.win), 900, 500);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    w.app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_hexpand(w.app->viewer_box, TRUE);
    w.app->notebook = gtk_notebook_new();
    gtk_widget_set_vexpand(w.app->notebook, TRUE);
    gtk_notebook_append_page(GTK_NOTEBOOK(w.app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
    gtk_box_append(GTK_BOX(w.app->viewer_box), w.app->notebook);
    gtk_box_append(GTK_BOX(box), w.app->viewer_box);
    w.app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0); /* hidden: the tabs go to the preview */
    gtk_widget_set_visible(w.app->editor_box, FALSE);
    gtk_box_append(GTK_BOX(box), w.app->editor_box);
    gtk_box_append(GTK_BOX(box), w.other);
    gtk_window_set_child(GTK_WINDOW(w.win), box);
    gtk_window_present(GTK_WINDOW(w.win));
    app_events_subscribe(w.app, APP_EVENT_STATUS_CHANGED, on_status);
    g_string_truncate(opened, 0);
    return w;
}

static void world_free(World* w) {
    for (gint k = 0; k < 2; k++) g_clear_pointer(&w->app->workspaces[k].diff_pages, g_ptr_array_unref);
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(20);
    for (guint i = 0; w->app->diff_pages != NULL && i < w->app->diff_pages->len; i++) {
        g_assert_null(gtk_widget_get_parent(g_ptr_array_index(w->app->diff_pages, i))); /* closed */
    }
    g_clear_pointer(&w->app->diff_pages, g_ptr_array_unref);
    for (GList* l = w->app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        g_object_unref(t->buffer);
        g_free(t->name);
        g_free(t->path);
        g_free(t);
    }
    g_list_free(w->app->editors);
    app_events_free(w->app);
    g_free(w->app);
}

static gchar* path_of(const gchar* name) {
    return g_build_filename(tmp, name, NULL);
}

static void put(const gchar* name, const gchar* data, gssize len) {
    gchar* p = path_of(name);
    g_assert_true(g_file_set_contents(p, data, len, NULL));
    g_free(p);
}

/* The Diff tab shown last in the preview notebook, its comparison done */
static GtkWidget* last_tab(World* w) {
    GtkNotebook* nb = GTK_NOTEBOOK(w->app->notebook);
    GtkWidget* page = gtk_notebook_get_nth_page(nb, gtk_notebook_get_n_pages(nb) - 1);
    g_assert_nonnull(g_object_get_data(G_OBJECT(page), "diff-tab"));
    g_assert_true(diff_tab_spy_wait(page));
    return page;
}

static gint n_pages(World* w) {
    return gtk_notebook_get_n_pages(GTK_NOTEBOOK(w->app->notebook));
}

static const gchar* stats(GtkWidget* page) {
    return gtk_label_get_text(GTK_LABEL(diff_tab_spy_stats(page)));
}

static const gchar* hunk_label(GtkWidget* page) {
    return gtk_label_get_text(GTK_LABEL(gtk_widget_get_next_sibling(diff_tab_spy_stats(page))));
}

static const gchar* header(GtkWidget* page, gboolean right) {
    return gtk_label_get_text(GTK_LABEL(gtk_widget_get_first_child(diff_tab_spy_side(page, right))));
}

static const gchar* title(World* w, GtkWidget* page) {
    return gtk_widget_get_tooltip_text(gtk_notebook_get_tab_label(GTK_NOTEBOOK(w->app->notebook), page));
}

/* The bar's buttons: 0 previous, 1 next, 2 Split, 3 Unified, 4 Swap, 5 Refresh, 6 Edit */
static GtkWidget* button(GtkWidget* page, gint n) {
    GtkWidget* found[8] = {0};
    gint k = 0;
    GPtrArray* todo = g_ptr_array_new();
    g_ptr_array_add(todo, gtk_widget_get_first_child(page));
    while (todo->len > 0) {
        GtkWidget* x = g_ptr_array_steal_index(todo, 0);
        if (GTK_IS_BUTTON(x)) {
            if (k < 8) found[k++] = x;
            continue;
        }
        for (GtkWidget* c = gtk_widget_get_first_child(x); c != NULL; c = gtk_widget_get_next_sibling(c)) {
            g_ptr_array_add(todo, c);
        }
    }
    g_ptr_array_unref(todo);
    /* breadth first: the bar's own buttons (Swap, Refresh, Edit) before the linked ones */
    GtkWidget* order[7] = {found[3], found[4], found[5], found[6], found[0], found[1], found[2]};
    return order[n];
}

/* The text of view n: 0 left, 1 right, 2 unified */
static GtkWidget* view(GtkWidget* page, gint n) {
    if (n < 2) return diff_tab_spy_find(diff_tab_spy_side(page, n == 1), GTK_TYPE_TEXT_VIEW);
    GtkWidget* stack = gtk_widget_get_last_child(page);
    return diff_tab_spy_find(gtk_stack_get_child_by_name(GTK_STACK(stack), "unified"), GTK_TYPE_TEXT_VIEW);
}

static gchar* text(GtkWidget* page, gint n) {
    return diff_tab_spy_text(view(page, n));
}

static void assert_text(GtkWidget* page, gint n, const gchar* want) {
    gchar* t = text(page, n);
    g_assert_cmpstr(t, ==, want);
    g_free(t);
}

static gint cursor_line(GtkWidget* page, gint n) {
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view(page, n)));
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(b, &it, gtk_text_buffer_get_insert(b));
    return gtk_text_iter_get_line(&it);
}

/* A key through the tab's key controller: its answer */
static gboolean key(GtkWidget* page, guint keyval, GdkModifierType state) {
    GListModel* list = gtk_widget_observe_controllers(page);
    GtkEventController* keys = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list) && keys == NULL; i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) keys = GTK_EVENT_CONTROLLER(c);
        g_object_unref(c);
    }
    g_object_unref(list);
    g_assert_nonnull(keys);
    gboolean done = FALSE;
    g_signal_emit_by_name(keys, "key-pressed", keyval, 0, state, &done);
    return done;
}

static const gchar LEFT[] = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n";
static const gchar RIGHT[] = "a\nB\nc\nd\ne\nf\ng\nh\ni\nj\nk\nL\nm\n";

static void test_select(void) {
    if (no_display()) return;
    World w = world();
    diff_tab_select_for_compare(NULL, "/x/one.txt");
    g_assert_cmpstr(diff_tab_selected_for_compare(NULL), ==, "/x/one.txt");
    g_assert_cmpstr(opened->str, ==, "");
    diff_tab_select_for_compare(w.app, "/x/dir/two.c");
    g_assert_cmpstr(diff_tab_selected_for_compare(w.app), ==, "/x/dir/two.c");
    g_assert_cmpstr(opened->str, ==, "[notice Selected “two.c” for compare]");
    g_string_truncate(opened, 0);
    diff_tab_select_for_compare(w.app, "");
    g_assert_null(diff_tab_selected_for_compare(w.app));
    diff_tab_select_for_compare(w.app, NULL);
    g_assert_null(diff_tab_selected_for_compare(w.app));
    g_assert_cmpstr(opened->str, ==, "");
    diff_tab_select_for_compare(NULL, "/x/three");
    diff_tab_free(w.app);
    g_assert_null(diff_tab_selected_for_compare(NULL));
    world_free(&w);
}

static void test_texts(void) {
    if (no_display()) return;
    World w = world();
    /* No app, no notebook: nothing */
    diff_tab_open_texts(NULL, "t", NULL, NULL, LEFT, NULL, NULL, RIGHT, NULL);
    GtkWidget* nb = w.app->notebook;
    w.app->notebook = NULL;
    diff_tab_open_texts(w.app, "t", NULL, NULL, LEFT, NULL, NULL, RIGHT, NULL);
    w.app->notebook = nb;
    g_assert_cmpint(n_pages(&w), ==, 1);

    diff_tab_open_texts(w.app, "Saved ↔ Buffer of a long name", "Saved", NULL, LEFT, "Buffer", NULL, RIGHT, "x.c");
    g_assert_cmpint(n_pages(&w), ==, 2);
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(nb)), ==, 1);
    GtkWidget* page = last_tab(&w);
    g_assert_cmpuint(w.app->diff_pages->len, ==, 1);
    g_assert_true(g_ptr_array_index(w.app->diff_pages, 0) == page);
    g_assert_cmpstr(title(&w, page), ==, "Saved ↔ Buffer of a long name");
    GtkWidget* tab = gtk_notebook_get_tab_label(GTK_NOTEBOOK(nb), page);
    GtkWidget* label = gtk_widget_get_last_child(tab);
    g_assert_cmpint(gtk_label_get_width_chars(GTK_LABEL(label)), ==, 24);
    g_assert_cmpint(gtk_label_get_max_width_chars(GTK_LABEL(label)), ==, 24);
    g_assert_true(gtk_notebook_get_tab_reorderable(GTK_NOTEBOOK(nb), page));
    g_assert_cmpstr(header(page, FALSE), ==, "Saved");
    g_assert_cmpstr(header(page, TRUE), ==, "Buffer");
    g_assert_cmpstr(stats(page), ==, "+3  -2  · 2 hunks");
    g_assert_true(g_str_has_prefix(gtk_label_get_label(GTK_LABEL(diff_tab_spy_stats(page))), "<span foreground=\"#"));
    g_assert_cmpstr(hunk_label(page), ==, "1/2");
    g_assert_true(gtk_widget_get_sensitive(button(page, 0)));
    g_assert_true(gtk_widget_get_sensitive(button(page, 1)));
    g_assert_false(gtk_widget_get_visible(button(page, 5))); /* texts: no Refresh */
    g_assert_false(gtk_widget_get_visible(button(page, 6))); /* no path: no Edit */
    g_assert_cmpstr(gtk_widget_get_tooltip_text(button(page, 4)), ==, "Swap Left and Right Sides");
    assert_text(page, 0, "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n");
    assert_text(page, 1, "a\nB\nc\nd\ne\nf\ng\nh\ni\nj\nk\nL\nm");
    g_assert_cmpint(cursor_line(page, 1), ==, 1); /* the first hunk */
    g_assert_cmpint(cursor_line(page, 0), ==, 1);
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(w.win)) == view(page, 1));

    /* Hunks: buttons, keys, around the ends */
    g_signal_emit_by_name(button(page, 1), "clicked");
    g_assert_cmpstr(hunk_label(page), ==, "2/2");
    g_assert_cmpint(cursor_line(page, 1), ==, 11);
    g_signal_emit_by_name(button(page, 1), "clicked");
    g_assert_cmpstr(hunk_label(page), ==, "1/2");
    g_signal_emit_by_name(button(page, 0), "clicked");
    g_assert_cmpstr(hunk_label(page), ==, "2/2");
    g_assert_true(key(page, GDK_KEY_bracketleft, 0));
    g_assert_true(key(page, GDK_KEY_c, 0));
    g_assert_cmpstr(hunk_label(page), ==, "1/2");
    g_assert_true(key(page, GDK_KEY_bracketright, 0));
    g_assert_true(key(page, GDK_KEY_c, 0));
    g_assert_cmpstr(hunk_label(page), ==, "2/2");
    g_assert_true(key(page, GDK_KEY_bracketright, 0));
    g_assert_false(key(page, GDK_KEY_x, 0)); /* ] then another key: dropped, not handled */
    g_assert_cmpstr(hunk_label(page), ==, "2/2");
    g_assert_true(key(page, GDK_KEY_Down, GDK_ALT_MASK));
    g_assert_cmpstr(hunk_label(page), ==, "1/2");
    g_assert_true(key(page, GDK_KEY_Up, GDK_ALT_MASK));
    g_assert_cmpstr(hunk_label(page), ==, "2/2");
    g_assert_true(key(page, GDK_KEY_p, GDK_ALT_MASK));
    g_assert_cmpstr(hunk_label(page), ==, "1/2");
    g_assert_true(key(page, GDK_KEY_n, GDK_ALT_MASK));
    g_assert_cmpstr(hunk_label(page), ==, "2/2");
    g_assert_false(key(page, GDK_KEY_Down, GDK_ALT_MASK | GDK_SHIFT_MASK));
    g_assert_false(key(page, GDK_KEY_F5, 0)); /* texts: no refresh */
    g_assert_false(key(page, GDK_KEY_a, 0));

    /* Unified: its own hunks, none current */
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(button(page, 3)), TRUE);
    g_assert_cmpstr(gtk_stack_get_visible_child_name(GTK_STACK(gtk_widget_get_last_child(page))), ==, "unified");
    g_assert_cmpstr(hunk_label(page), ==, "0/2");
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(w.win)) == view(page, 2));
    gchar* u = text(page, 2);
    g_assert_nonnull(strstr(u, "\n    2       - b\n"));
    g_assert_nonnull(strstr(u, "\n          2 + B\n"));
    g_free(u);
    g_signal_emit_by_name(button(page, 0), "clicked");
    g_assert_cmpstr(hunk_label(page), ==, "2/2");
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(button(page, 2)), TRUE);
    g_assert_cmpstr(hunk_label(page), ==, "0/2");
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(w.win)) == view(page, 1));

    /* Swap: the sides and their headers exchanged */
    g_signal_emit_by_name(button(page, 4), "clicked");
    g_assert_true(diff_tab_spy_wait(page));
    g_assert_cmpstr(header(page, FALSE), ==, "Buffer");
    g_assert_cmpstr(header(page, TRUE), ==, "Saved");
    g_assert_cmpstr(stats(page), ==, "+2  -3  · 2 hunks");
    assert_text(page, 1, "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n");

    /* Defaults; identical texts */
    diff_tab_open_texts(w.app, NULL, NULL, NULL, "same\n", NULL, NULL, "same\n", NULL);
    page = last_tab(&w);
    g_assert_cmpstr(title(&w, page), ==, "Diff");
    g_assert_cmpint(gtk_label_get_width_chars(GTK_LABEL(gtk_widget_get_last_child(
                        gtk_notebook_get_tab_label(GTK_NOTEBOOK(nb), page)))), ==, 4);
    g_assert_cmpstr(header(page, FALSE), ==, "Left");
    g_assert_cmpstr(header(page, TRUE), ==, "Right");
    g_assert_cmpstr(stats(page), ==, "Files are identical");
    g_assert_cmpstr(hunk_label(page), ==, "");
    g_assert_false(gtk_widget_get_sensitive(button(page, 0)));
    g_assert_false(gtk_widget_get_sensitive(button(page, 1)));
    g_signal_emit_by_name(button(page, 1), "clicked");
    g_assert_cmpstr(hunk_label(page), ==, "");
    /* NULL texts: empty; one hunk */
    diff_tab_open_texts(w.app, "one", NULL, NULL, NULL, NULL, NULL, "x\n", NULL);
    page = last_tab(&w);
    g_assert_cmpstr(stats(page), ==, "+1  -0  · 1 hunk");
    g_assert_cmpuint(w.app->diff_pages->len, ==, 3);
    world_free(&w);
}

static void test_files(void) {
    if (no_display()) return;
    World w = world();
    put("l.txt", LEFT, -1);
    put("r.txt", RIGHT, -1);
    gchar* l = path_of("l.txt");
    gchar* r = path_of("r.txt");
    diff_tab_open_files(w.app, l, NULL);
    diff_tab_open_files(w.app, NULL, r);
    diff_tab_open_files(NULL, l, r);
    g_assert_cmpint(n_pages(&w), ==, 1);
    diff_tab_open_files(w.app, l, r);
    GtkWidget* page = last_tab(&w);
    g_assert_cmpstr(title(&w, page), ==, "l.txt ↔ r.txt");
    g_assert_cmpstr(header(page, FALSE), ==, l);
    g_assert_cmpstr(header(page, TRUE), ==, r);
    g_assert_cmpstr(stats(page), ==, "+3  -2  · 2 hunks");
    g_assert_true(gtk_widget_get_visible(button(page, 5)));
    g_assert_true(gtk_widget_get_visible(button(page, 6)));

    /* Refresh after a change on disk; F5 */
    put("r.txt", "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\nz\n", -1);
    g_signal_emit_by_name(button(page, 5), "clicked");
    g_assert_cmpstr(stats(page), ==, "Comparing…");
    g_assert_true(diff_tab_spy_wait(page));
    g_assert_cmpstr(stats(page), ==, "+1  -0  · 1 hunk");
    put("r.txt", LEFT, -1);
    g_assert_true(key(page, GDK_KEY_F5, 0));
    g_assert_true(diff_tab_spy_wait(page));
    g_assert_cmpstr(stats(page), ==, "Files are identical");
    put("r.txt", RIGHT, -1);
    g_assert_false(key(page, GDK_KEY_F5, GDK_SHIFT_MASK));
    g_assert_cmpstr(stats(page), ==, "Files are identical");
    g_assert_true(key(page, GDK_KEY_F5, 0));
    g_assert_true(diff_tab_spy_wait(page));

    /* Edit / Enter / double click: the file at the line of the cursor */
    g_signal_emit_by_name(button(page, 6), "clicked");
    g_assert_cmpstr(opened->str, ==, "[open r.txt]");
    g_assert_cmpint(editor_line(&w, "r.txt"), ==, 1); /* row of hunk 1: line 2 */
    g_signal_emit_by_name(button(page, 1), "clicked");
    g_assert_true(key(page, GDK_KEY_Return, 0));
    g_assert_cmpint(editor_line(&w, "r.txt"), ==, 11);
    /* The left view focused: the left file, its line */
    gtk_widget_grab_focus(view(page, 0));
    g_assert_true(key(page, GDK_KEY_KP_Enter, 0));
    g_assert_cmpint(editor_line(&w, "l.txt"), ==, 11);
    /* An added row on the left: the right line */
    GtkTextBuffer* lb = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view(page, 0)));
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(lb, &it, 12);
    gtk_text_buffer_place_cursor(lb, &it);
    g_assert_true(key(page, GDK_KEY_Return, 0));
    g_assert_cmpint(editor_line(&w, "l.txt"), ==, 12);
    /* Unified: the source line of the unified line */
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(button(page, 3)), TRUE);
    g_signal_emit_by_name(button(page, 1), "clicked");
    GtkTextBuffer* ub = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view(page, 2)));
    gtk_text_buffer_get_iter_at_mark(ub, &it, gtk_text_buffer_get_insert(ub));
    gtk_text_iter_forward_lines(&it, 2); /* "@@", "a", then "- b": the left file */
    gtk_text_buffer_place_cursor(ub, &it);
    g_assert_true(key(page, GDK_KEY_Return, 0));
    g_assert_cmpint(editor_line(&w, "l.txt"), ==, 1);
    gtk_text_iter_forward_line(&it); /* "+ B" */
    gtk_text_buffer_place_cursor(ub, &it);
    g_assert_true(key(page, GDK_KEY_Return, 0));
    g_assert_cmpint(editor_line(&w, "r.txt"), ==, 1);
    gtk_text_buffer_get_end_iter(ub, &it); /* the last line, "+ m": line 13 of the right file */
    gtk_text_buffer_place_cursor(ub, &it);
    g_assert_true(key(page, GDK_KEY_Return, 0));
    g_assert_cmpint(editor_line(&w, "r.txt"), ==, 12);
    /* Swapped: Edit opens the other side */
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(button(page, 2)), TRUE);
    g_signal_emit_by_name(button(page, 4), "clicked");
    g_assert_true(diff_tab_spy_wait(page));
    set_editor_line(&w, "l.txt", 200);
    set_editor_line(&w, "r.txt", 200);
    g_signal_emit_by_name(button(page, 6), "clicked");
    g_assert_cmpint(editor_line(&w, "l.txt"), ==, 1);
    g_assert_cmpint(editor_line(&w, "r.txt"), ==, 200);

    /* Errors */
    gchar* missing = path_of("missing.txt");
    diff_tab_open_files(w.app, missing, r);
    page = last_tab(&w);
    g_assert_cmpstr(stats(page), ==, "Cannot read missing.txt");
    assert_text(page, 0, "Cannot read missing.txt");
    assert_text(page, 2, "Cannot read missing.txt");
    g_assert_cmpstr(hunk_label(page), ==, "");
    put("bin.dat", "\x00\x01\x02\x00\xff\xfe", 6);
    gchar* bin = path_of("bin.dat");
    diff_tab_open_files(w.app, l, bin);
    g_assert_cmpstr(stats(last_tab(&w)), ==, "bin.dat is a binary file: cannot compare as text");
    gchar* big = g_malloc(4 * 1024 * 1024 + 1);
    memset(big, 'x', 4 * 1024 * 1024 + 1);
    put("big.txt", big, 4 * 1024 * 1024 + 1);
    put("max.txt", big, 4 * 1024 * 1024);
    g_free(big);
    gchar* bigp = path_of("big.txt");
    diff_tab_open_files(w.app, bigp, l);
    g_assert_cmpstr(stats(last_tab(&w)), ==, "big.txt is too large to compare");
    gchar* maxp = path_of("max.txt");
    diff_tab_open_files(w.app, maxp, maxp);
    g_assert_cmpstr(stats(last_tab(&w)), ==, "Files are identical");
    diff_tab_open_files(w.app, tmp, l);
    gchar* base = g_path_get_basename(tmp);
    gchar* want = g_strdup_printf("Cannot read %s", base);
    g_assert_cmpstr(stats(last_tab(&w)), ==, want);
    g_free(want);
    g_free(base);
    /* Latin-1: converted */
    put("lat.txt", "caf\xe9 cr\xe8me br\xfbl\xe9\x65 na\xefve\n", -1);
    gchar* lat = path_of("lat.txt");
    diff_tab_open_files(w.app, lat, l);
    page = last_tab(&w);
    assert_text(page, 0, "café crème brûlée naïve\n\n\n\n\n\n\n\n\n\n\n");
    g_free(lat);
    g_free(maxp);
    g_free(bigp);
    g_free(bin);
    g_free(missing);
    g_free(l);
    g_free(r);
    world_free(&w);
}

static void git(const gchar* repo, const gchar* a, const gchar* b) {
    const gchar* argv[] = {"git", "-c", "user.name=Test", "-c", "user.email=test@example.com", "-C", repo, a, b, NULL};
    gint status = -1;
    g_assert_true(g_spawn_sync(NULL, (gchar**)argv, NULL,
                               G_SPAWN_SEARCH_PATH | G_SPAWN_STDOUT_TO_DEV_NULL | G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL,
                               NULL, NULL, &status, NULL));
    g_assert_cmpint(status, ==, 0);
}

static void test_head(void) {
    if (no_display()) return;
    if (!g_find_program_in_path("git")) {
        g_test_skip("no git");
        return;
    }
    World w = world();
    gchar* repo = path_of("repo");
    g_mkdir(repo, 0700);
    git(repo, "init", "-q");
    put("repo/f.txt", "one\ntwo\nthree\n", -1);
    git(repo, "add", "f.txt");
    git(repo, "commit", "-qminit");
    put("repo/f.txt", "one\n2\nthree\nfour\n", -1);
    gchar* f = path_of("repo/f.txt");
    diff_tab_open_head(NULL, f, NULL);
    diff_tab_open_head(w.app, NULL, NULL);
    g_assert_cmpint(n_pages(&w), ==, 1);
    diff_tab_open_head(w.app, f, NULL);
    GtkWidget* page = last_tab(&w);
    g_assert_cmpstr(title(&w, page), ==, "f.txt (HEAD)");
    g_assert_cmpstr(header(page, FALSE), ==, "f.txt (HEAD)");
    g_assert_cmpstr(header(page, TRUE), ==, "f.txt (Working Tree)");
    g_assert_cmpstr(stats(page), ==, "+2  -1  · 2 hunks");
    assert_text(page, 0, "one\ntwo\nthree\n");
    assert_text(page, 1, "one\n2\nthree\nfour");
    g_assert_true(gtk_widget_get_visible(button(page, 5)));
    g_assert_true(gtk_widget_get_visible(button(page, 6)));
    /* A change on disk, refreshed */
    put("repo/f.txt", "one\ntwo\nthree\n", -1);
    g_assert_true(key(page, GDK_KEY_F5, 0));
    g_assert_true(diff_tab_spy_wait(page));
    g_assert_cmpstr(stats(page), ==, "Files are identical");
    /* Edit: the working file (the HEAD side has no path), swapped too */
    g_signal_emit_by_name(button(page, 4), "clicked");
    g_assert_true(diff_tab_spy_wait(page));
    g_assert_cmpstr(header(page, FALSE), ==, "f.txt (Working Tree)");
    g_signal_emit_by_name(button(page, 6), "clicked");
    g_assert_cmpstr(opened->str, ==, "[open f.txt]");
    /* A buffer's text */
    diff_tab_open_head(w.app, f, "one\nthree\n");
    page = last_tab(&w);
    g_assert_cmpstr(header(page, TRUE), ==, "f.txt (Buffer)");
    g_assert_cmpstr(stats(page), ==, "+0  -1  · 1 hunk");
    /* Outside a repository: an empty HEAD side */
    put("out.txt", "x\n", -1);
    gchar* out = path_of("out.txt");
    diff_tab_open_head(w.app, out, NULL);
    page = last_tab(&w);
    g_assert_cmpstr(stats(page), ==, "+1  -0  · 1 hunk");
    assert_text(page, 0, "");
    /* Not committed and gone: HEAD empty, the file unreadable */
    gchar* gone = path_of("repo/gone.txt");
    diff_tab_open_head(w.app, gone, NULL);
    g_assert_cmpstr(stats(last_tab(&w)), ==, "Cannot read gone.txt");
    g_free(gone);
    g_free(out);
    g_free(f);
    g_free(repo);
    world_free(&w);
}

static void test_scroll(void) {
    if (no_display()) return;
    World w = world();
    GString* a = g_string_new(NULL);
    GString* b = g_string_new(NULL);
    for (gint i = 0; i < 400; i++) {
        g_string_append_printf(a, "line %d %s\n", i, i % 50 == 0 ? "x" : "");
        g_string_append_printf(b, "line %d %s\n", i, i % 70 == 0 ? "y and a much longer text to scroll across, wider than the view" : "");
    }
    diff_tab_open_texts(w.app, "scroll", NULL, NULL, a->str, NULL, NULL, b->str, NULL);
    GtkWidget* page = last_tab(&w);
    GtkAdjustment* lv = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(gtk_widget_get_parent(view(page, 0))));
    GtkAdjustment* rv = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(gtk_widget_get_parent(view(page, 1))));
    GtkAdjustment* rh = gtk_scrolled_window_get_hadjustment(GTK_SCROLLED_WINDOW(gtk_widget_get_parent(view(page, 1))));
    GtkAdjustment* lh = gtk_scrolled_window_get_hadjustment(GTK_SCROLLED_WINDOW(gtk_widget_get_parent(view(page, 0))));
    /* Laid out (polled) */
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end && (gtk_adjustment_get_upper(lv) < 1000 || gtk_adjustment_get_upper(rv) < 1000 ||
                                            gtk_adjustment_get_upper(rh) <= gtk_adjustment_get_page_size(rh))) {
        spin(20);
    }
    gtk_adjustment_set_value(lv, 500);
    g_assert_cmpfloat(gtk_adjustment_get_value(rv), ==, 500);
    gtk_adjustment_set_value(rv, 300);
    g_assert_cmpfloat(gtk_adjustment_get_value(lv), ==, 300);
    /* Clamped to the other side's range */
    gtk_adjustment_set_value(rh, 40);
    g_assert_cmpfloat(gtk_adjustment_get_value(lh), ==,
                      MIN(40, MAX(0, gtk_adjustment_get_upper(lh) - gtk_adjustment_get_page_size(lh))));
    g_string_free(a, TRUE);
    g_string_free(b, TRUE);
    world_free(&w);
}

static GtkGesture* tab_gesture(GtkWidget* tab, guint b) {
    GListModel* list = gtk_widget_observe_controllers(tab);
    GtkGesture* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == b) found = GTK_GESTURE(c);
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

/* The button of w whose first label is text */
static GtkWidget* button_labelled(GtkWidget* w, const gchar* text) {
    if (GTK_IS_BUTTON(w)) {
        GtkWidget* l = diff_tab_spy_find(w, GTK_TYPE_LABEL);
        return l != NULL && g_strcmp0(gtk_label_get_text(GTK_LABEL(l)), text) == 0 ? w : NULL;
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = button_labelled(c, text);
        if (f != NULL) return f;
    }
    return NULL;
}

static void test_close(void) {
    if (no_display()) return;
    World w = world();
    g_assert_false(diff_tab_close_shown(NULL));
    g_assert_false(diff_tab_close_shown(w.app)); /* no Diff tab */
    diff_tab_open_texts(w.app, "one", NULL, NULL, "a\n", NULL, NULL, "b\n", NULL);
    diff_tab_open_texts(w.app, "two", NULL, NULL, "a\n", NULL, NULL, "c\n", NULL);
    GtkWidget* two = last_tab(&w);
    GtkWidget* one = gtk_notebook_get_nth_page(GTK_NOTEBOOK(w.app->notebook), 1);
    diff_tab_spy_wait(one);
    /* The focused one */
    gtk_widget_grab_focus(view(one, 0));
    g_assert_true(diff_tab_close_shown(w.app));
    g_assert_cmpint(n_pages(&w), ==, 2);
    g_assert_true(gtk_notebook_get_nth_page(GTK_NOTEBOOK(w.app->notebook), 1) == two);
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (w.app->diff_pages->len != 1 && g_get_monotonic_time() < end) spin(10);
    g_assert_cmpuint(w.app->diff_pages->len, ==, 1); /* destroyed */
    /* Not focused: the page shown, once mapped */
    gtk_widget_grab_focus(w.other);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(w.app->notebook), 1);
    end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!gtk_widget_get_mapped(two) && g_get_monotonic_time() < end) spin(10);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(w.app->notebook), 0);
    g_assert_false(diff_tab_close_shown(w.app)); /* the preview page shown */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(w.app->notebook), 1);
    g_assert_true(diff_tab_close_shown(w.app));
    g_assert_cmpint(n_pages(&w), ==, 1);
    g_assert_cmpuint(w.app->diff_pages->len, ==, 0);
    /* Hidden notebook page: not mapped, not closed */
    diff_tab_open_texts(w.app, "three", NULL, NULL, "a\n", NULL, NULL, "b\n", NULL);
    GtkWidget* three = last_tab(&w);
    gtk_widget_grab_focus(w.other);
    gtk_widget_set_visible(w.app->viewer_box, FALSE);
    spin(30);
    g_assert_false(diff_tab_close_shown(w.app));
    gtk_widget_set_visible(w.app->viewer_box, TRUE);
    /* Middle click on its tab */
    GtkWidget* tab = gtk_notebook_get_tab_label(GTK_NOTEBOOK(w.app->notebook), three);
    g_signal_emit_by_name(tab_gesture(tab, GDK_BUTTON_MIDDLE), "released", 1, 1.0, 1.0);
    g_assert_cmpint(n_pages(&w), ==, 1);
    spin(50);
    /* Closed while comparing: nothing left to call */
    for (gint i = 0; i < 5; i++) {
        diff_tab_open_texts(w.app, "busy", NULL, NULL, "a\n", NULL, NULL, "b\n", NULL);
        gtk_notebook_remove_page(GTK_NOTEBOOK(w.app->notebook), 1);
    }
    spin(200);
    g_assert_cmpint(n_pages(&w), ==, 1);
    gint64 until = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (w.app->diff_pages->len > 0 && g_get_monotonic_time() < until) spin(10);
    g_assert_cmpuint(w.app->diff_pages->len, ==, 0);
    /* Its menu (Move, Close Tab): dismissed. The menu keeps the page
     * (editor_tab_menu's PageMenu) as long as GTK keeps the popover */
    diff_tab_open_texts(w.app, "four", NULL, NULL, "a\n", NULL, NULL, "b\n", NULL);
    GtkWidget* four = last_tab(&w);
    tab = gtk_notebook_get_tab_label(GTK_NOTEBOOK(w.app->notebook), four);
    end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (gtk_widget_get_width(tab) <= 0 && g_get_monotonic_time() < end) spin(10);
    g_signal_emit_by_name(tab_gesture(tab, GDK_BUTTON_SECONDARY), "pressed", 1, 1.0, 1.0);
    spin(30);
    GtkWidget* pop = NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(tab); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) pop = c;
    }
    g_assert_nonnull(pop);
    /* Shown (its "closed" lets the page go) */
    end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!gtk_widget_get_mapped(pop) && g_get_monotonic_time() < end) spin(10);
    GtkWidget* close = button_labelled(pop, "Close Tab");
    g_assert_nonnull(close);
    /* (its Close Tab is the menu's own, the editor_tab_menu suite: dismissed here) */
    gtk_popover_popdown(GTK_POPOVER(pop));
    spin(50);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(w.app->notebook), 1);
    g_assert_true(diff_tab_close_shown(w.app));
    g_assert_cmpint(n_pages(&w), ==, 1);
    gint64 gone = g_get_monotonic_time() + G_USEC_PER_SEC;
    while (w.app->diff_pages->len > 1 && g_get_monotonic_time() < gone) spin(10);
    g_assert_cmpuint(w.app->diff_pages->len, <=, 1);
    g_assert_null(gtk_widget_get_parent(four));
    world_free(&w);
}

static void test_workspaces(void) {
    if (no_display()) return;
    World w = world();
    diff_tab_open_texts(w.app, "one", NULL, NULL, "a\n", NULL, NULL, "b\n", NULL);
    GtkWidget* one = last_tab(&w);
    diff_tab_open_texts(w.app, "two", NULL, NULL, "a\n", NULL, NULL, "c\n", NULL);
    GtkWidget* two = last_tab(&w);
    diff_tab_workspace_hidden(NULL, &w.app->workspaces[0]);
    diff_tab_workspace_hidden(w.app, NULL);
    g_assert_cmpint(n_pages(&w), ==, 3);
    diff_tab_workspace_hidden(w.app, &w.app->workspaces[0]);
    g_assert_cmpint(n_pages(&w), ==, 1);
    g_assert_cmpuint(w.app->workspaces[0].diff_pages->len, ==, 2);
    g_assert_true(g_ptr_array_index(w.app->workspaces[0].diff_pages, 0) == one);
    g_assert_true(g_ptr_array_index(w.app->workspaces[0].diff_pages, 1) == two);
    g_assert_cmpuint(w.app->diff_pages->len, ==, 2); /* still alive */
    diff_tab_workspace_shown(w.app, &w.app->workspaces[1]); /* nothing kept there */
    diff_tab_workspace_shown(w.app, &w.app->workspaces[0]);
    g_assert_null(w.app->workspaces[0].diff_pages);
    g_assert_cmpint(n_pages(&w), ==, 3);
    GtkNotebook* nb = GTK_NOTEBOOK(w.app->notebook);
    g_assert_true(gtk_notebook_get_nth_page(nb, 1) == one);
    g_assert_true(gtk_notebook_get_nth_page(nb, 2) == two);
    g_assert_true(gtk_notebook_get_tab_reorderable(nb, two));
    g_assert_true(gtk_notebook_get_tab_detachable(nb, two));
    g_assert_cmpstr(title(&w, two), ==, "two");
    /* Another workspace removed: the shown tabs stay */
    w.app->current_ws = 0;
    diff_tab_workspace_removed(w.app, &w.app->workspaces[1]);
    g_assert_cmpint(n_pages(&w), ==, 3);
    diff_tab_workspace_removed(NULL, &w.app->workspaces[0]);
    g_assert_cmpint(n_pages(&w), ==, 3);
    /* The current one removed: its tabs go */
    diff_tab_workspace_removed(w.app, &w.app->workspaces[0]);
    g_assert_cmpint(n_pages(&w), ==, 1);
    g_assert_null(w.app->workspaces[0].diff_pages);
    spin(20);
    g_assert_cmpuint(w.app->diff_pages->len, ==, 0);
    /* Hidden tabs removed with their workspace */
    diff_tab_open_texts(w.app, "three", NULL, NULL, "a\n", NULL, NULL, "b\n", NULL);
    last_tab(&w);
    diff_tab_workspace_hidden(w.app, &w.app->workspaces[0]);
    w.app->current_ws = 1;
    diff_tab_workspace_removed(w.app, &w.app->workspaces[0]);
    g_assert_null(w.app->workspaces[0].diff_pages);
    g_assert_cmpuint(w.app->diff_pages->len, ==, 0);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    tmp = g_dir_make_tmp("diff_tab-XXXXXX", NULL);
    gchar* data = g_build_filename(tmp, ".data", NULL);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    g_setenv("XDG_CONFIG_HOME", data, TRUE);
    g_setenv("GIT_CONFIG_NOSYSTEM", "1", TRUE);
    opened = g_string_new(NULL);
    editor_set_open_hook(on_open);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/diff_tab/select", test_select);
    g_test_add_func("/diff_tab/texts", test_texts);
    g_test_add_func("/diff_tab/files", test_files);
    g_test_add_func("/diff_tab/head", test_head);
    g_test_add_func("/diff_tab/scroll", test_scroll);
    g_test_add_func("/diff_tab/close", test_close);
    g_test_add_func("/diff_tab/workspaces", test_workspaces);
    int status = g_test_run();
    const gchar* rm_argv[] = {"rm", "-rf", tmp, NULL};
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(data);
    g_string_free(opened, TRUE);
    return status;
}
