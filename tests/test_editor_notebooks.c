/* Unit tests of editor_notebooks (rust/lookin/src/editor/editor_notebooks.rs)
 * in a window made by hand: the explorer box, the preview box and the
 * editor panel in a GtkPaned, a terminal box; editor tabs (a box with a
 * text view and a tab label) and movable pages; the editor's current tab
 * and switch-page handler are real. The page data; the notebook
 * tree; new notebooks (their setup, the hook, the tab drop); the target
 * notebook; splits on each side; the cleanup of an empty notebook (in a
 * box, in a paned in a box or a paned, the focus kept); the panel's
 * visibility (the explorer brought back, the workspace flags, the events);
 * the page-reordered handler; the Git tab left; moves of tabs (to a
 * notebook, to the panel and back, in each direction: a neighbour, the
 * preview, a split, nothing) and of pages (the same, from the terminal
 * panel never); pages added, moved out, removed; the drops of tabs and
 * pages dragged with the module's own drag (LOOKIN_INTERNAL_TAB_DRAG=1):
 * into a notebook, on the tab bar, near an edge (a split), the notebook
 * left empty removed after the drop. Needs a display: skipped without one. */
#include "editor/editor.h"
#include "editor/editor_private.h"
#include "core/app_events.h"
#include "git/git_tab.h"
#include "display_test.h"

#include <string.h>

static GString* log_;
static void on_chrome(AppData* app) {
    (void)app;
    g_string_append(log_, "chrome;");
}
static void on_layout(AppData* app) {
    (void)app;
    g_string_append(log_, "layout;");
}
static void on_rebuilt(AppData* app) {
    (void)app;
    g_string_append(log_, "rebuilt;");
}

static gint hooked;
static void hook(AppData* app, GtkNotebook* nb) {
    (void)app;
    hooked++;
    g_object_set_data(G_OBJECT(nb), "hooked", GINT_TO_POINTER(hooked));
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* term_nb;
} World;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static World world_new(void) {
    World w;
    AppData* app = w.app = g_new0(AppData, 1);
    app->num_workspaces = 2;
    app->current_ws = 0;
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
    GtkWidget* root = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    app->tree_view = gtk_button_new_with_label("tree");
    gtk_box_append(GTK_BOX(app->left_vbox), app->tree_view);
    gtk_box_append(GTK_BOX(root), app->left_vbox);
    app->editor_paned = gtk_paned_new(GTK_ORIENTATION_HORIZONTAL);
    gtk_widget_set_hexpand(app->editor_paned, TRUE);
    gtk_box_append(GTK_BOX(root), app->editor_paned);
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    app->notebook = gtk_notebook_new();
    gtk_widget_set_vexpand(app->notebook, TRUE);
    gtk_widget_set_size_request(app->notebook, 300, 300);
    gtk_notebook_set_group_name(GTK_NOTEBOOK(app->notebook), "editor-tabs");
    GtkWidget* first = gtk_label_new("preview");
    gtk_widget_set_name(first, "preview");
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), first, NULL);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_hexpand(app->editor_box, TRUE);
    gtk_widget_set_size_request(app->editor_box, 400, 300);
    gtk_paned_set_start_child(GTK_PANED(app->editor_paned), app->viewer_box);
    gtk_paned_set_end_child(GTK_PANED(app->editor_paned), app->editor_box);
    app->term_scroll = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    w.term_nb = gtk_notebook_new();
    gtk_notebook_set_group_name(GTK_NOTEBOOK(w.term_nb), "editor-tabs");
    gtk_box_append(GTK_BOX(app->term_scroll), w.term_nb);
    gtk_box_append(GTK_BOX(root), app->term_scroll);
    GtkWidget* overlay = gtk_overlay_new();
    gtk_overlay_set_child(GTK_OVERLAY(overlay), root);
    w.win = display_test_window(overlay);
    gtk_window_set_default_size(GTK_WINDOW(w.win), 1100, 500);
    app->window = GTK_WINDOW(w.win);
    editor_notebook_enable_tab_drop(app, app->notebook);
    editor_notebook_enable_tab_drop(app, w.term_nb); /* as the terminal panel's */
    g_string_truncate(log_, 0);
    spin(50);
    return w;
}

static void world_free(World* w) {
    g_clear_pointer(&w->app->editors, g_list_free);
    w->app->last_focused_editor = NULL;
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(20);
    /* app and tabs leak: an idle may still hold them */
}

/* An editor tab named name in nb (NULL: none), in app->editors */
static EditorTab* tab_new(AppData* app, const gchar* name, GtkWidget* nb) {
    EditorTab* t = g_new0(EditorTab, 1);
    t->app = app;
    t->name = g_strdup(name);
    t->container = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_name(t->container, name);
    t->view = gtk_text_view_new();
    gtk_box_append(GTK_BOX(t->container), t->view);
    g_object_ref_sink(t->container);
    t->tab_label = g_object_ref_sink(gtk_label_new(name));
    if (nb != NULL) {
        gtk_notebook_append_page(GTK_NOTEBOOK(nb), t->container, t->tab_label);
        editor_page_set_draggable(GTK_NOTEBOOK(nb), t->container);
    }
    t->nb = nb;
    app->editors = g_list_append(app->editors, t);
    return t;
}

/* A movable page (focusable) named name in nb (NULL: none) */
static GtkWidget* page_new(const gchar* name, GtkWidget* nb) {
    GtkWidget* p = gtk_button_new_with_label(name);
    gtk_widget_set_name(p, name);
    editor_page_set_movable(p);
    if (nb != NULL) {
        gtk_notebook_append_page(GTK_NOTEBOOK(nb), p, gtk_label_new(name));
        editor_page_set_draggable(GTK_NOTEBOOK(nb), p);
    }
    return p;
}

/* The pages of nb by name, "*" after the current one */
static gchar* pages_of(GtkWidget* nb) {
    GString* s = g_string_new(NULL);
    for (gint i = 0; i < gtk_notebook_get_n_pages(GTK_NOTEBOOK(nb)); i++) {
        if (i > 0) g_string_append_c(s, ' ');
        g_string_append(s, gtk_widget_get_name(gtk_notebook_get_nth_page(GTK_NOTEBOOK(nb), i)));
        if (i == gtk_notebook_get_current_page(GTK_NOTEBOOK(nb))) g_string_append_c(s, '*');
    }
    return g_string_free(s, FALSE);
}

#define ASSERT_PAGES(nb, expected)                                                                                     \
    do {                                                                                                               \
        gchar* p_ = pages_of(GTK_WIDGET(nb));                                                                          \
        g_assert_cmpstr(p_, ==, expected);                                                                             \
        g_free(p_);                                                                                                    \
    } while (0)

static void assert_log(const gchar* expected) {
    g_assert_cmpstr(log_->str, ==, expected);
    g_string_truncate(log_, 0);
}

/* A new editor notebook appended to the editor box */
static GtkWidget* panel_notebook(AppData* app) {
    GtkWidget* nb = editor_notebook_new(app);
    gtk_box_append(GTK_BOX(app->editor_box), nb);
    return nb;
}

static guint n_notebooks(AppData* app) {
    GPtrArray* a = editor_get_all_notebooks(app);
    guint n = a->len;
    g_ptr_array_unref(a);
    return n;
}

/* ------------------------------------------------------------------------- */

static void test_page_data(void) {
    if (no_display()) return;
    GtkWidget* p = g_object_ref_sink(gtk_label_new("p"));
    g_assert_false(editor_page_is_movable(p));
    g_assert_false(editor_page_is_movable(NULL));
    editor_page_set_movable(p);
    g_assert_true(editor_page_is_movable(p));
    g_assert_null(editor_page_file(p));
    g_assert_null(editor_page_file(NULL));
    editor_page_set_file(p, "/a/b.c");
    g_assert_cmpstr(editor_page_file(p), ==, "/a/b.c");
    editor_page_set_file(p, NULL);
    g_assert_null(editor_page_file(p));
    g_assert_null(editor_page_layout_key(p));
    g_assert_null(editor_page_layout_key(NULL));
    static const gchar KEY[] = "problems";
    editor_page_set_layout_key(p, KEY);
    g_assert_true(editor_page_layout_key(p) == KEY); /* kept, not copied */
    g_object_unref(p);
#ifdef HAVE_VTE
    GtkWidget* term = g_object_ref_sink(vte_terminal_new());
    g_assert_true(editor_page_is_movable(term)); /* a terminal always moves */
    g_object_unref(term);
#endif
    /* The notebook of a page: not of a widget inside one */
    GtkWidget* nb = g_object_ref_sink(gtk_notebook_new());
    GtkWidget* page = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* inner = gtk_label_new("inner");
    gtk_box_append(GTK_BOX(page), inner);
    gtk_notebook_append_page(GTK_NOTEBOOK(nb), page, NULL);
    g_assert_true(editor_notebook_of_page(page) == GTK_NOTEBOOK(nb));
    g_assert_null(editor_notebook_of_page(inner));
    g_object_unref(nb);
}

static void test_notebooks(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    GPtrArray* none = editor_get_all_notebooks(NULL);
    g_assert_cmpuint(none->len, ==, 0);
    g_ptr_array_unref(none);
    g_assert_cmpuint(n_notebooks(app), ==, 0);
    /* A new notebook: its setup, the hook, the tab drop */
    editor_set_notebook_hook(hook);
    hooked = 0;
    GtkWidget* nb = panel_notebook(app);
    g_assert_cmpstr(gtk_widget_get_name(nb), ==, "editor-notebook");
    g_assert_true(gtk_widget_get_hexpand(nb) && gtk_widget_get_vexpand(nb));
    g_assert_true(gtk_notebook_get_scrollable(GTK_NOTEBOOK(nb)));
    g_assert_cmpstr(gtk_notebook_get_group_name(GTK_NOTEBOOK(nb)), ==, "editor-tabs");
    g_assert_cmpint(GPOINTER_TO_INT(g_object_get_data(G_OBJECT(nb), "hooked")), ==, 1);
    g_assert_nonnull(g_object_get_data(G_OBJECT(nb), "tab-drop"));
    g_assert_nonnull(g_object_get_data(G_OBJECT(app->notebook), "tab-drop"));
    editor_set_notebook_hook(NULL);
    GtkWidget* nb2 = editor_notebook_new(app);
    g_object_ref_sink(nb2);
    g_assert_cmpint(hooked, ==, 1);
    g_object_unref(nb2);
    /* The switch-page handler connected (the real one: the tab shown is the
     * last focused one) */
    page_new("x", nb);
    EditorTab* ty = tab_new(app, "y", nb);
    app->last_focused_editor = NULL;
    g_string_truncate(log_, 0);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(nb), 1);
    g_assert_true(app->last_focused_editor == ty);
    assert_log("");
    gtk_notebook_remove_page(GTK_NOTEBOOK(nb), 1);
    app->editors = g_list_remove(app->editors, ty);
    app->last_focused_editor = NULL;
    page_new("y", nb);
    /* The tree: boxes and paneds walked, in order */
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* paned = gtk_paned_new(GTK_ORIENTATION_HORIZONTAL);
    GtkWidget* a = gtk_notebook_new();
    GtkWidget* b = gtk_notebook_new();
    gtk_paned_set_start_child(GTK_PANED(paned), a);
    gtk_paned_set_end_child(GTK_PANED(paned), b);
    gtk_box_append(GTK_BOX(box), gtk_label_new("not one"));
    gtk_box_append(GTK_BOX(box), paned);
    gtk_box_append(GTK_BOX(app->editor_box), box);
    GPtrArray* all = editor_get_all_notebooks(app);
    g_assert_cmpuint(all->len, ==, 3);
    g_assert_true(g_ptr_array_index(all, 0) == nb);
    g_assert_true(g_ptr_array_index(all, 1) == a);
    g_assert_true(g_ptr_array_index(all, 2) == b);
    g_ptr_array_unref(all);
    /* Pages inside a notebook's page are not walked */
    gtk_notebook_append_page(GTK_NOTEBOOK(a), gtk_notebook_new(), NULL);
    g_assert_cmpuint(n_notebooks(app), ==, 3);
    /* notebook_of_page */
    GtkWidget* x = gtk_notebook_get_nth_page(GTK_NOTEBOOK(nb), 0);
    g_assert_true(editor_notebook_of_page(x) == GTK_NOTEBOOK(nb));
    g_assert_null(editor_notebook_of_page(app->tree_view));
    g_assert_null(editor_notebook_of_page(app->left_vbox)); /* no notebook above */
    GtkWidget* loose = g_object_ref_sink(gtk_label_new("loose"));
    g_assert_null(editor_notebook_of_page(loose));
    g_object_unref(loose);
    world_free(&w);
}

static void test_target(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    g_assert_null(editor_target_notebook(NULL));
    g_assert_true(editor_target_notebook(app) == GTK_NOTEBOOK(app->notebook));
    GtkWidget* a = panel_notebook(app);
    GtkWidget* b = panel_notebook(app);
    g_assert_true(editor_target_notebook(app) == GTK_NOTEBOOK(a)); /* the first */
    app->editor_notebook = b;
    g_assert_true(editor_target_notebook(app) == GTK_NOTEBOOK(b));
    gtk_widget_set_visible(app->editor_box, FALSE); /* hidden: the preview */
    g_assert_true(editor_target_notebook(app) == GTK_NOTEBOOK(app->notebook));
    gtk_widget_set_visible(app->editor_box, TRUE);
    /* The tab last focused, while open */
    EditorTab* t = tab_new(app, "t", a);
    app->last_focused_editor = t;
    g_assert_true(editor_target_notebook(app) == GTK_NOTEBOOK(a));
    g_assert_true(editor_tab_notebook(app, t) == GTK_NOTEBOOK(a));
    g_assert_true(editor_tab_notebook(app, NULL) == GTK_NOTEBOOK(a));
    t->nb = NULL; /* no notebook: not it, kept */
    g_assert_true(editor_target_notebook(app) == GTK_NOTEBOOK(b));
    g_assert_true(app->last_focused_editor == t);
    g_assert_true(editor_tab_notebook(app, t) == GTK_NOTEBOOK(b));
    t->nb = a;
    app->editors = g_list_remove(app->editors, t); /* closed: forgotten */
    g_assert_true(editor_target_notebook(app) == GTK_NOTEBOOK(b));
    g_assert_null(app->last_focused_editor);
    app->editor_notebook = NULL;
    g_assert_true(editor_target_notebook(app) == GTK_NOTEBOOK(a));
    GtkWidget* preview = app->notebook;
    gtk_box_remove(GTK_BOX(app->editor_box), a);
    gtk_box_remove(GTK_BOX(app->editor_box), b);
    app->notebook = NULL;
    g_assert_null(editor_target_notebook(app));
    app->notebook = preview;
    world_free(&w);
}

static void test_split(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    GtkWidget* nb = panel_notebook(app);
    static const struct {
        PaneZone side;
        GtkOrientation orient;
        gboolean new_first;
    } SIDES[] = {{PANE_ZONE_RIGHT, GTK_ORIENTATION_HORIZONTAL, FALSE},
                 {PANE_ZONE_LEFT, GTK_ORIENTATION_HORIZONTAL, TRUE},
                 {PANE_ZONE_BOTTOM, GTK_ORIENTATION_VERTICAL, FALSE},
                 {PANE_ZONE_TOP, GTK_ORIENTATION_VERTICAL, TRUE},
                 {PANE_ZONE_CENTER, GTK_ORIENTATION_VERTICAL, TRUE}};
    for (guint i = 0; i < G_N_ELEMENTS(SIDES); i++) {
        GtkWidget* parent = gtk_widget_get_parent(nb);
        gboolean was_start = GTK_IS_PANED(parent) && gtk_paned_get_start_child(GTK_PANED(parent)) == nb;
        GtkWidget* made = editor_split_notebook(app, GTK_NOTEBOOK(nb), SIDES[i].side);
        g_assert_nonnull(made);
        g_assert_cmpstr(gtk_widget_get_name(made), ==, "editor-notebook");
        GtkWidget* paned = gtk_widget_get_parent(nb);
        g_assert_true(GTK_IS_PANED(paned));
        g_assert_true(gtk_widget_get_parent(made) == paned);
        g_assert_true(gtk_widget_get_hexpand(paned) && gtk_widget_get_vexpand(paned));
        g_assert_cmpint(gtk_orientable_get_orientation(GTK_ORIENTABLE(paned)), ==, SIDES[i].orient);
        GtkPaned* p = GTK_PANED(paned);
        g_assert_true(gtk_paned_get_start_child(p) == (SIDES[i].new_first ? made : nb));
        g_assert_true(gtk_paned_get_end_child(p) == (SIDES[i].new_first ? nb : made));
        g_assert_true(gtk_paned_get_resize_start_child(p) && gtk_paned_get_resize_end_child(p));
        g_assert_true(gtk_paned_get_shrink_start_child(p) && gtk_paned_get_shrink_end_child(p));
        /* the paned took nb's place */
        if (i == 0) {
            g_assert_true(gtk_widget_get_parent(paned) == app->editor_box);
        } else if (was_start) {
            g_assert_true(gtk_paned_get_start_child(GTK_PANED(parent)) == paned);
        } else {
            g_assert_true(gtk_paned_get_end_child(GTK_PANED(parent)) == paned);
        }
    }
    g_assert_cmpuint(n_notebooks(app), ==, 6);
    g_assert_true(editor_notebook_split(app, GTK_NOTEBOOK(nb), TRUE) != NULL);
    g_assert_cmpint(gtk_orientable_get_orientation(GTK_ORIENTABLE(gtk_widget_get_parent(nb))), ==,
                    GTK_ORIENTATION_VERTICAL);
    g_assert_true(gtk_paned_get_start_child(GTK_PANED(gtk_widget_get_parent(nb))) == nb);
    g_assert_true(editor_notebook_split(app, GTK_NOTEBOOK(nb), FALSE) != NULL);
    g_assert_cmpint(gtk_orientable_get_orientation(GTK_ORIENTABLE(gtk_widget_get_parent(nb))), ==,
                    GTK_ORIENTATION_HORIZONTAL);
    /* In no parent: nothing */
    GtkWidget* loose = g_object_ref_sink(gtk_notebook_new());
    g_assert_null(editor_split_notebook(app, GTK_NOTEBOOK(loose), PANE_ZONE_RIGHT));
    g_object_unref(loose);
    world_free(&w);
}

static void test_cleanup(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    /* Ignored: the preview, NULL, no parent */
    editor_cleanup_notebook(app, app->notebook);
    editor_cleanup_notebook(app, NULL);
    editor_cleanup_notebook(NULL, app->notebook);
    g_assert_true(gtk_widget_get_parent(app->notebook) == app->viewer_box);
    GtkWidget* loose = g_object_ref_sink(gtk_notebook_new());
    editor_cleanup_notebook(app, loose);
    g_object_unref(loose);
    /* In the box: removed, editor_notebook cleared */
    GtkWidget* a = panel_notebook(app);
    app->editor_notebook = a;
    editor_cleanup_notebook(app, a);
    g_assert_null(gtk_widget_get_first_child(app->editor_box));
    g_assert_null(app->editor_notebook);
    /* In a paned in the box: the sibling takes the paned's place; the
     * focus kept; editor_notebook the first one left */
    a = panel_notebook(app);
    EditorTab* t = tab_new(app, "t", a);
    GtkWidget* b = editor_split_notebook(app, GTK_NOTEBOOK(a), PANE_ZONE_RIGHT);
    GtkWidget* c = editor_split_notebook(app, GTK_NOTEBOOK(b), PANE_ZONE_BOTTOM);
    spin(30);
    gtk_widget_grab_focus(t->view);
    app->editor_notebook = b;
    editor_cleanup_notebook(app, b); /* in a paned in a paned */
    GtkWidget* top = gtk_widget_get_first_child(app->editor_box);
    g_assert_true(GTK_IS_PANED(top));
    g_assert_true(gtk_paned_get_start_child(GTK_PANED(top)) == a);
    g_assert_true(gtk_paned_get_end_child(GTK_PANED(top)) == c);
    g_assert_true(app->editor_notebook == a);
    g_assert_true(gtk_root_get_focus(GTK_ROOT(w.win)) == t->view);
    /* the start child going, as the end child: the other kept */
    GtkWidget* d = editor_split_notebook(app, GTK_NOTEBOOK(c), PANE_ZONE_TOP);
    editor_cleanup_notebook(app, d);
    g_assert_true(gtk_paned_get_end_child(GTK_PANED(top)) == c);
    app->editor_notebook = c;
    editor_cleanup_notebook(app, a);
    g_assert_true(gtk_widget_get_first_child(app->editor_box) == c);
    g_assert_null(gtk_widget_get_next_sibling(c));
    g_assert_true(app->editor_notebook == c); /* not the one removed */
    /* The focus in the notebook removed: none after */
    EditorTab* x = tab_new(app, "x", c);
    spin(20);
    gtk_widget_grab_focus(x->view);
    g_assert_true(gtk_root_get_focus(GTK_ROOT(w.win)) == x->view);
    GtkWidget* e = editor_split_notebook(app, GTK_NOTEBOOK(c), PANE_ZONE_RIGHT);
    (void)e;
    editor_cleanup_notebook(app, c);
    g_assert_null(gtk_root_get_focus(GTK_ROOT(w.win)));
    world_free(&w);
}

static void test_visibility(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    editor_update_panel_visibilities(NULL);
    /* Nothing in the panel: hidden */
    editor_update_panel_visibilities(app);
    g_assert_false(gtk_widget_get_visible(app->editor_box));
    g_assert_false(app->editor_dedicated);
    g_assert_false(app->workspaces[0].editor_dedicated);
    g_assert_true(gtk_widget_get_visible(app->editor_paned)); /* the preview shows */
    assert_log("chrome;rebuilt;");
    /* A tab there: shown */
    GtkWidget* nb = panel_notebook(app);
    EditorTab* t = tab_new(app, "t", nb);
    editor_update_panel_visibilities(app);
    g_assert_true(gtk_widget_get_visible(app->editor_box));
    g_assert_true(app->editor_dedicated);
    g_assert_true(app->workspaces[0].editor_dedicated);
    g_assert_false(app->workspaces[1].editor_dedicated);
    /* a tab of the preview does not count */
    t->nb = app->notebook;
    editor_update_panel_visibilities(app);
    g_assert_true(gtk_widget_get_visible(app->editor_box)); /* its page is still there */
    gtk_notebook_remove_page(GTK_NOTEBOOK(nb), 0);
    t->nb = NULL;
    editor_update_panel_visibilities(app);
    g_assert_false(gtk_widget_get_visible(app->editor_box));
    /* A page other than a tab keeps it */
    page_new("term", nb);
    editor_update_panel_visibilities(app);
    g_assert_true(gtk_widget_get_visible(app->editor_box));
    gtk_notebook_remove_page(GTK_NOTEBOOK(nb), 0);
    /* A tab in a notebook outside the box counts */
    t->nb = w.term_nb;
    app->workspaces[0].editor_dedicated = FALSE;
    app->current_ws = 2; /* no such workspace (two): its flags untouched */
    editor_update_panel_visibilities(app);
    g_assert_true(app->editor_dedicated);
    g_assert_false(app->workspaces[0].editor_dedicated);
    g_assert_false(app->workspaces[2].editor_dedicated);
    t->nb = NULL;
    app->current_ws = -1;
    editor_update_panel_visibilities(app);
    g_assert_false(app->editor_dedicated);
    app->current_ws = 0;
    /* The panel was all that showed: the explorer back, focused */
    gtk_widget_set_visible(app->left_vbox, FALSE);
    gtk_widget_set_visible(app->viewer_box, FALSE);
    gtk_widget_set_visible(app->term_scroll, FALSE);
    g_string_truncate(log_, 0);
    gtk_root_set_focus(GTK_ROOT(w.win), NULL);
    editor_update_panel_visibilities(app);
    g_assert_true(gtk_widget_get_visible(app->left_vbox));
    g_assert_true(app->workspaces[0].files_vis);
    g_assert_false(app->workspaces[1].files_vis);
    g_assert_true(app_layout_held(app));
    g_assert_true(gtk_root_get_focus(GTK_ROOT(w.win)) == app->tree_view);
    app_layout_release(app);
    spin(20);
    g_assert_false(gtk_widget_get_visible(app->editor_paned)); /* neither preview nor panel */
    assert_log("chrome;rebuilt;");
    /* Not while a workspace switches; not when another panel shows */
    struct {
        gboolean switching, viewer, terms, left;
    } KEEP[] = {{TRUE, FALSE, FALSE, FALSE}, {FALSE, TRUE, FALSE, FALSE}, {FALSE, FALSE, TRUE, FALSE},
                {FALSE, FALSE, FALSE, TRUE}};
    for (guint i = 0; i < G_N_ELEMENTS(KEEP); i++) {
        gtk_widget_set_visible(app->left_vbox, KEEP[i].left);
        app->workspaces[0].files_vis = FALSE;
        app->switching_ws = KEEP[i].switching;
        gtk_widget_set_visible(app->viewer_box, KEEP[i].viewer);
        gtk_widget_set_visible(app->term_scroll, KEEP[i].terms);
        editor_update_panel_visibilities(app);
        g_assert_cmpint(gtk_widget_get_visible(app->left_vbox), ==, KEEP[i].left);
        g_assert_false(app->workspaces[0].files_vis);
        g_assert_false(app_layout_held(app));
        g_assert_cmpint(gtk_widget_get_visible(app->editor_paned), ==, KEEP[i].viewer);
    }
    app->switching_ws = FALSE;
    /* Without the boxes: no crash; the explorer box alone */
    GtkWidget* viewer = app->viewer_box;
    GtkWidget* terms = app->term_scroll;
    GtkWidget* tree = app->tree_view;
    app->viewer_box = app->term_scroll = app->tree_view = NULL;
    editor_update_panel_visibilities(app);
    g_assert_true(gtk_widget_get_visible(app->left_vbox));
    app->viewer_box = viewer;
    app->term_scroll = terms;
    app->tree_view = tree;
    world_free(&w);
}

static void test_reordered(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    GtkWidget* nb = panel_notebook(app);
    EditorTab* a = tab_new(app, "a", nb);
    EditorTab* b = tab_new(app, "b", nb);
    a->nb = NULL;
    b->nb = app->notebook;
    gtk_notebook_reorder_child(GTK_NOTEBOOK(nb), a->container, 1);
    g_assert_true(a->nb == nb);
    g_assert_true(b->nb == nb);
    /* NULL app or notebook, no tabs: nothing */
    a->nb = NULL;
    on_notebook_page_reordered(GTK_NOTEBOOK(nb), a->container, 0, NULL);
    on_notebook_page_reordered(NULL, a->container, 0, app);
    g_assert_null(a->nb);
    GList* editors = app->editors;
    app->editors = NULL;
    on_notebook_page_reordered(GTK_NOTEBOOK(nb), a->container, 0, app);
    g_assert_null(a->nb);
    app->editors = editors;
    world_free(&w);
}

static void test_git_page(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    editor_after_current_removed(app, nb, TRUE); /* no Git tab */
    git_tab_init(app);
    GtkWidget* git = git_tab_page(app);
    g_assert_nonnull(git);
    gtk_widget_set_visible(git, TRUE); /* (hidden without a repository) */
    page_new("x", app->notebook);
    gint gp = gtk_notebook_page_num(nb, git);
    gtk_notebook_set_current_page(nb, gp);
    editor_after_current_removed(app, nb, FALSE);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, gp);
    GtkWidget* other = panel_notebook(app);
    editor_after_current_removed(app, GTK_NOTEBOOK(other), TRUE);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, gp);
    editor_after_current_removed(app, nb, TRUE); /* the Git tab came in front: the first page */
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 0);
    gtk_notebook_set_current_page(nb, 2);
    editor_after_current_removed(app, nb, TRUE);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 2);
    /* Removing the current page in front of the Git tab */
    GtkWidget* x = gtk_notebook_get_nth_page(nb, 2);
    gtk_notebook_set_current_page(nb, 2);
    editor_remove_page(app, x);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 0);
    /* Moving the current tab away from in front of it: the same */
    EditorTab* t = tab_new(app, "t", app->notebook);
    gtk_notebook_set_current_page(nb, gtk_notebook_page_num(nb, t->container));
    editor_move_tab_to(app, t, GTK_NOTEBOOK(panel_notebook(app)), -1, TRUE);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 0);
    world_free(&w);
}

static void test_move_tab(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    GtkWidget* a = panel_notebook(app);
    GtkWidget* b = panel_notebook(app);
    EditorTab* t = tab_new(app, "t", a);
    EditorTab* u = tab_new(app, "u", a);
    EditorTab* v = tab_new(app, "v", b);
    spin(30);
    /* NULL arguments, the same notebook: nothing */
    editor_move_tab_to(NULL, t, GTK_NOTEBOOK(b), -1, TRUE);
    editor_move_tab_to(app, NULL, GTK_NOTEBOOK(b), -1, TRUE);
    editor_move_tab_to(app, t, NULL, -1, TRUE);
    editor_move_tab_to(app, t, GTK_NOTEBOOK(a), -1, TRUE);
    ASSERT_PAGES(a, "t* u");
    g_string_truncate(log_, 0);
    /* Into b at 0: current there, focused, last focused; draggable */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(a), 0);
    editor_move_tab_to(app, t, GTK_NOTEBOOK(b), 0, TRUE);
    ASSERT_PAGES(a, "u*");
    ASSERT_PAGES(b, "t* v");
    g_assert_true(t->nb == b);
    g_assert_true(app->last_focused_editor == t);
    g_assert_true(gtk_notebook_get_tab_label(GTK_NOTEBOOK(b), t->container) == t->tab_label);
    g_assert_true(gtk_notebook_get_tab_reorderable(GTK_NOTEBOOK(b), t->container));
    g_assert_true(gtk_notebook_get_tab_detachable(GTK_NOTEBOOK(b), t->container));
    spin(20);
    g_assert_true(gtk_root_get_focus(GTK_ROOT(w.win)) == t->view);
    g_assert_true(g_str_has_suffix(log_->str, "chrome;rebuilt;"));
    /* Appended; the notebook left empty goes (cleanup) */
    editor_move_tab_to(app, u, GTK_NOTEBOOK(b), -1, TRUE);
    ASSERT_PAGES(b, "t v u*");
    g_assert_cmpuint(n_notebooks(app), ==, 1);
    /* Left empty without cleanup: kept */
    GtkWidget* c = panel_notebook(app);
    editor_move_tab_to(app, v, GTK_NOTEBOOK(c), -1, FALSE);
    editor_move_tab_to(app, t, GTK_NOTEBOOK(c), -1, FALSE);
    editor_move_tab_to(app, u, GTK_NOTEBOOK(c), -1, FALSE);
    g_assert_cmpuint(n_notebooks(app), ==, 2);
    ASSERT_PAGES(b, "");
    ASSERT_PAGES(c, "v t u*");
    /* The preview left empty of tabs is never removed */
    editor_move_tab_to(app, t, GTK_NOTEBOOK(app->notebook), -1, TRUE);
    editor_move_tab_to(app, t, GTK_NOTEBOOK(c), 1, TRUE);
    g_assert_true(gtk_widget_get_parent(app->notebook) == app->viewer_box);
    ASSERT_PAGES(c, "v t* u");
    /* Its notebook wrong: found in the preview */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(c), 0);
    editor_move_tab_to(app, v, GTK_NOTEBOOK(app->notebook), -1, TRUE);
    v->nb = c;
    editor_move_tab_to(app, v, GTK_NOTEBOOK(b), -1, TRUE);
    ASSERT_PAGES(b, "v*");
    g_assert_cmpint(gtk_notebook_page_num(GTK_NOTEBOOK(app->notebook), v->container), ==, -1);
    /* Not in its notebook nor the preview: nothing */
    v->nb = c;
    editor_move_tab_to(app, v, GTK_NOTEBOOK(app->notebook), -1, TRUE);
    ASSERT_PAGES(b, "v*");
    v->nb = b;
    /* A tab not detachable is removed the same */
    gtk_notebook_set_tab_detachable(GTK_NOTEBOOK(b), v->container, FALSE);
    editor_move_tab_to(app, v, GTK_NOTEBOOK(c), -1, TRUE);
    ASSERT_PAGES(c, "t u v*");
    g_assert_cmpuint(n_notebooks(app), ==, 1);
    world_free(&w);
}

static void test_dedicated(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    EditorTab* t = tab_new(app, "t", app->notebook);
    EditorTab* u = tab_new(app, "u", app->notebook);
    editor_move_tab_dedicated(NULL, t);
    GList* editors = app->editors;
    app->editors = NULL;
    editor_move_tab_dedicated(app, NULL); /* no current tab (no tab at all) */
    app->editors = editors;
    g_assert_cmpuint(n_notebooks(app), ==, 0);
    /* To the panel: its notebook made, the preview back on its first page;
     * the current tab (the real editor_current_tab(): the last focused) */
    app->last_focused_editor = t;
    editor_move_tab_dedicated(app, NULL);
    g_assert_nonnull(app->editor_notebook);
    g_assert_true(gtk_widget_get_parent(app->editor_notebook) == app->editor_box);
    ASSERT_PAGES(app->editor_notebook, "t*");
    ASSERT_PAGES(app->notebook, "preview* u");
    g_assert_true(gtk_widget_get_visible(app->editor_box));
    /* The panel's first notebook when editor_notebook is unset */
    GtkWidget* first = app->editor_notebook;
    app->editor_notebook = NULL;
    editor_move_tab_dedicated(app, u);
    ASSERT_PAGES(first, "t u*");
    g_assert_null(app->editor_notebook);
    app->editor_notebook = first;
    /* Back to the preview; the empty notebook goes */
    editor_move_tab_dedicated(app, u);
    editor_move_tab_dedicated(app, t);
    ASSERT_PAGES(app->notebook, "preview u t*");
    g_assert_cmpuint(n_notebooks(app), ==, 0);
    g_assert_false(gtk_widget_get_visible(app->editor_box));
    /* No notebook at all: nothing */
    t->nb = NULL;
    GtkWidget* preview = app->notebook;
    app->notebook = NULL;
    editor_move_tab_dedicated(app, t);
    app->notebook = preview;
    world_free(&w);
}

static void test_directions(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    EditorTab* t = tab_new(app, "t", app->notebook);
    EditorTab* u = tab_new(app, "u", app->notebook);
    spin(30);
    editor_move_tab_direction(NULL, t, EDITOR_MOVE_RIGHT);
    GList* editors = app->editors;
    app->editors = NULL;
    editor_move_tab_direction(app, NULL, EDITOR_MOVE_RIGHT); /* no current tab */
    app->editors = editors;
    /* From the preview: toward it nothing, else the panel */
    editor_move_tab_direction(app, t, EDITOR_MOVE_LEFT);
    g_assert_true(t->nb == app->notebook);
    app->last_focused_editor = t;
    editor_move_tab_direction(app, NULL, EDITOR_MOVE_UP);
    GtkWidget* a = app->editor_notebook;
    g_assert_true(t->nb == a);
    /* A lone tab of a notebook with no neighbour: no split */
    editor_move_tab_direction(app, t, EDITOR_MOVE_RIGHT);
    editor_move_tab_direction(app, t, EDITOR_MOVE_DOWN);
    g_assert_true(t->nb == a);
    g_assert_true(gtk_widget_get_parent(a) == app->editor_box);
    /* Two tabs: split right, then the neighbour back left */
    editor_move_tab_direction(app, u, EDITOR_MOVE_RIGHT);
    g_assert_true(u->nb == a);
    editor_move_tab_direction(app, t, EDITOR_MOVE_RIGHT);
    GtkWidget* b = t->nb;
    g_assert_true(b != a);
    GtkWidget* paned = gtk_widget_get_parent(a);
    g_assert_true(gtk_paned_get_end_child(GTK_PANED(paned)) == b);
    g_assert_cmpint(gtk_orientable_get_orientation(GTK_ORIENTABLE(paned)), ==, GTK_ORIENTATION_HORIZONTAL);
    spin(50);
    g_assert_true(editor_neighbor_notebook(app, GTK_NOTEBOOK(a), EDITOR_MOVE_RIGHT) == b);
    g_assert_true(editor_neighbor_notebook(app, GTK_NOTEBOOK(b), EDITOR_MOVE_LEFT) == a);
    g_assert_null(editor_neighbor_notebook(app, GTK_NOTEBOOK(a), EDITOR_MOVE_LEFT));
    g_assert_null(editor_neighbor_notebook(app, GTK_NOTEBOOK(a), EDITOR_MOVE_UP));
    g_assert_null(editor_neighbor_notebook(app, GTK_NOTEBOOK(a), EDITOR_MOVE_DOWN));
    g_assert_true(editor_neighbor_notebook(app, GTK_NOTEBOOK(app->notebook), EDITOR_MOVE_RIGHT) == a); /* from outside */
    /* Up and down: splits of b, the neighbours above and below */
    EditorTab* v = tab_new(app, "v", b);
    editor_move_tab_direction(app, v, EDITOR_MOVE_UP);
    GtkWidget* c = v->nb;
    GtkWidget* vp = gtk_widget_get_parent(c);
    g_assert_cmpint(gtk_orientable_get_orientation(GTK_ORIENTABLE(vp)), ==, GTK_ORIENTATION_VERTICAL);
    g_assert_true(gtk_paned_get_start_child(GTK_PANED(vp)) == c);
    spin(50);
    g_assert_true(editor_neighbor_notebook(app, GTK_NOTEBOOK(b), EDITOR_MOVE_UP) == c);
    g_assert_true(editor_neighbor_notebook(app, GTK_NOTEBOOK(c), EDITOR_MOVE_DOWN) == b);
    editor_move_tab_direction(app, v, EDITOR_MOVE_DOWN); /* to the neighbour; c goes */
    g_assert_true(v->nb == b);
    g_assert_cmpuint(n_notebooks(app), ==, 2);
    editor_move_tab_direction(app, v, EDITOR_MOVE_DOWN); /* split below */
    GtkWidget* d = v->nb;
    g_assert_true(gtk_paned_get_end_child(GTK_PANED(gtk_widget_get_parent(d))) == d);
    /* Left past the last pane: into the preview */
    spin(50);
    editor_move_tab_direction(app, u, EDITOR_MOVE_LEFT);
    g_assert_true(u->nb == app->notebook);
    /* The preview on the right (swapped): right goes to it, left splits */
    app->workspaces[0].editor_first = TRUE;
    editor_move_tab_direction(app, u, EDITOR_MOVE_RIGHT);
    g_assert_true(u->nb == app->notebook);
    editor_move_tab_direction(app, u, EDITOR_MOVE_LEFT);
    g_assert_true(u->nb != app->notebook);
    world_free(&w);
}

static void test_pages(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    /* Added: to a notebook (the preview's without the layout event) */
    GtkWidget* p = page_new("p", NULL);
    editor_add_page_to(NULL, GTK_NOTEBOOK(app->notebook), p, NULL);
    editor_add_page_to(app, NULL, p, NULL);
    editor_add_page_to(app, GTK_NOTEBOOK(app->notebook), NULL, NULL);
    g_assert_null(gtk_widget_get_parent(p));
    g_string_truncate(log_, 0);
    editor_add_page_to(app, GTK_NOTEBOOK(app->notebook), p, gtk_label_new("p"));
    ASSERT_PAGES(app->notebook, "preview p*");
    g_assert_true(gtk_notebook_get_tab_detachable(GTK_NOTEBOOK(app->notebook), p));
    assert_log("chrome;rebuilt;"); /* (no switch handler on this preview) */
    GtkWidget* q = g_object_ref_sink(gtk_label_new("q"));
    gtk_widget_set_name(q, "q");
    GtkWidget* nb = panel_notebook(app);
    editor_add_page_to(app, GTK_NOTEBOOK(nb), q, gtk_label_new("q"));
    g_assert_true(editor_page_is_movable(q)); /* made movable */
    g_assert_true(g_str_has_prefix(log_->str, "layout;"));
    /* add_page: the panel's notebook (of the tab last used, else the
     * first, made when there is none) */
    GtkWidget* r = page_new("r", NULL);
    editor_add_page(NULL, r, NULL);
    editor_add_page(app, NULL, NULL);
    g_assert_null(gtk_widget_get_parent(r));
    editor_add_page(app, r, gtk_label_new("r"));
    ASSERT_PAGES(nb, "q r*");
    g_assert_true(app->editor_notebook == nb);
    GtkWidget* nb2 = editor_split_notebook(app, GTK_NOTEBOOK(nb), PANE_ZONE_RIGHT);
    EditorTab* t = tab_new(app, "t", nb2);
    app->last_focused_editor = t;
    editor_add_page(app, page_new("s", NULL), gtk_label_new("s"));
    ASSERT_PAGES(nb2, "t s*");
    t->nb = app->notebook; /* in the preview: not that one */
    editor_add_page(app, page_new("s2", NULL), gtk_label_new("s2"));
    ASSERT_PAGES(nb, "q r s2*");
    app->editors = g_list_remove(app->editors, t); /* closed: not that one */
    t->nb = nb2;
    app->editor_notebook = NULL;
    editor_add_page(app, page_new("s3", NULL), gtk_label_new("s3"));
    ASSERT_PAGES(nb, "q r s2 s3*");
    app->editors = g_list_append(app->editors, t);
    /* add_page_like_file: the target notebook; the preview shown */
    app->last_focused_editor = NULL;
    app->editor_notebook = NULL;
    GtkWidget* f = page_new("f", NULL);
    editor_add_page_like_file(app, f, gtk_label_new("f"));
    ASSERT_PAGES(nb, "q r s2 s3 f*"); /* the panel's first */
    editor_add_page_like_file(NULL, f, NULL);
    editor_add_page_like_file(app, NULL, NULL);
    gtk_widget_set_visible(app->editor_box, FALSE);
    gtk_widget_set_visible(app->viewer_box, FALSE);
    g_string_truncate(log_, 0);
    GtkWidget* g = page_new("g", NULL);
    editor_add_page_like_file(app, g, gtk_label_new("g"));
    ASSERT_PAGES(app->notebook, "preview p g*");
    g_assert_true(gtk_widget_get_visible(app->viewer_box));
    g_assert_true(app_layout_held(app));
    app_layout_release(app);
    g_assert_true(g_str_has_suffix(log_->str, "layout;chrome;rebuilt;"));
    g_assert_true(gtk_widget_get_visible(app->editor_box)); /* the panel's pages shown again */
    gtk_widget_set_visible(app->editor_box, FALSE);
    g_string_truncate(log_, 0);
    editor_add_page_like_file(app, page_new("h", NULL), gtk_label_new("h"));
    g_assert_cmpstr(log_->str, ==, "chrome;rebuilt;"); /* the preview shown already */
    /* No editor box: nothing */
    GtkWidget* box = app->editor_box;
    app->editor_box = NULL;
    GtkWidget* none = page_new("none", NULL);
    editor_add_page(app, none, NULL);
    editor_add_page_like_file(app, none, NULL);
    g_assert_null(gtk_widget_get_parent(none));
    app->editor_box = box;
    gtk_widget_set_visible(app->editor_box, TRUE);
    /* Moved: with its label, current, draggable */
    GtkWidget* label = gtk_notebook_get_tab_label(GTK_NOTEBOOK(app->notebook), g);
    editor_move_page_to(app, g, GTK_NOTEBOOK(nb2), 0);
    ASSERT_PAGES(nb2, "g* t s");
    g_assert_true(gtk_notebook_get_tab_label(GTK_NOTEBOOK(nb2), g) == label);
    g_assert_true(gtk_notebook_get_tab_reorderable(GTK_NOTEBOOK(nb2), g));
    editor_move_page_to(app, g, GTK_NOTEBOOK(nb2), -1); /* the same notebook: nothing */
    editor_move_page_to(NULL, g, GTK_NOTEBOOK(app->notebook), -1);
    editor_move_page_to(app, NULL, GTK_NOTEBOOK(app->notebook), -1);
    editor_move_page_to(app, g, NULL, -1);
    editor_move_page_to(app, none, GTK_NOTEBOOK(nb2), -1); /* in no notebook */
    ASSERT_PAGES(nb2, "g* t s");
    gtk_notebook_set_tab_detachable(GTK_NOTEBOOK(nb2), g, FALSE);
    editor_move_page_to(app, g, GTK_NOTEBOOK(app->notebook), -1);
    ASSERT_PAGES(app->notebook, "preview p h g*");
    /* Removed: the notebook left empty goes */
    editor_remove_page(NULL, g);
    editor_remove_page(app, NULL);
    editor_remove_page(app, none);
    editor_remove_page(app, g);
    ASSERT_PAGES(app->notebook, "preview p h*");
    gtk_notebook_set_tab_detachable(GTK_NOTEBOOK(nb), q, FALSE);
    editor_remove_page(app, q);
    ASSERT_PAGES(nb, "r s2 s3 f*");
    GtkWidget* only = page_new("only", NULL);
    GtkWidget* nb3 = editor_split_notebook(app, GTK_NOTEBOOK(nb2), PANE_ZONE_BOTTOM);
    editor_add_page_to(app, GTK_NOTEBOOK(nb3), only, gtk_label_new("o"));
    g_assert_cmpuint(n_notebooks(app), ==, 3);
    editor_remove_page(app, only);
    g_assert_cmpuint(n_notebooks(app), ==, 2);
    gtk_notebook_remove_page(GTK_NOTEBOOK(app->notebook), 2);
    gtk_notebook_remove_page(GTK_NOTEBOOK(app->notebook), 1);
    editor_remove_page(app, gtk_notebook_get_nth_page(GTK_NOTEBOOK(app->notebook), 0));
    g_assert_true(gtk_widget_get_parent(app->notebook) == app->viewer_box); /* the preview stays */
    g_object_unref(q);
    world_free(&w);
}

static void test_other_pages(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    g_assert_false(editor_has_dockable_tabs(NULL));
    g_assert_false(editor_has_dockable_tabs(app));
    GtkWidget* fixed = gtk_label_new("fixed");
    gtk_widget_set_name(fixed, "fixed");
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), fixed, NULL); /* not movable */
    g_assert_false(editor_has_dockable_tabs(app));
    EditorTab* t = tab_new(app, "t", app->notebook);
    g_assert_true(editor_has_dockable_tabs(app)); /* a tab */
    app->editors = NULL;
    g_assert_false(editor_has_dockable_tabs(app)); /* no tabs: its page is not movable */
    page_new("a", app->notebook);
    page_new("b", app->notebook);
    g_assert_true(editor_has_dockable_tabs(app));
    app->editors = g_list_append(NULL, t);
    editor_page_set_movable(t->container); /* still a tab: never taken */
    editor_move_other_pages(NULL, TRUE);
    /* To the panel: the pages but the tabs; the preview on its first page */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 2);
    editor_move_other_pages(app, TRUE);
    GtkWidget* nb = app->editor_notebook;
    g_assert_nonnull(nb);
    ASSERT_PAGES(nb, "a b*");
    ASSERT_PAGES(app->notebook, "preview* fixed t");
    app->editors = NULL;
    g_assert_true(editor_has_dockable_tabs(app)); /* in the panel */
    app->editors = g_list_append(NULL, t);
    /* Back: the panel's notebooks left empty go */
    GtkWidget* nb2 = editor_split_notebook(app, GTK_NOTEBOOK(nb), PANE_ZONE_RIGHT);
    page_new("c", nb2);
    EditorTab* u = tab_new(app, "u", nb2);
    editor_move_other_pages(app, FALSE);
    ASSERT_PAGES(app->notebook, "preview fixed t a b c*");
    g_assert_cmpuint(n_notebooks(app), ==, 1);
    g_assert_true(u->nb == nb2);
    /* Nothing to move: the preview's page kept */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 1);
    editor_move_other_pages(app, FALSE);
    editor_move_tab_to(app, u, GTK_NOTEBOOK(app->notebook), -1, TRUE);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 1);
    gtk_notebook_remove_page(GTK_NOTEBOOK(app->notebook), 5);
    gtk_notebook_remove_page(GTK_NOTEBOOK(app->notebook), 4);
    gtk_notebook_remove_page(GTK_NOTEBOOK(app->notebook), 3);
    editor_move_other_pages(app, TRUE);
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)), ==, 1);
    /* No editor box: nothing */
    page_new("d", app->notebook);
    GtkWidget* box = app->editor_box;
    app->editor_box = NULL;
    editor_move_other_pages(app, TRUE);
    app->editor_box = box;
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook)), ==, 5);
    world_free(&w);
}

static void test_page_directions(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    GtkWidget* p = page_new("p", app->notebook);
    EditorTab* t = tab_new(app, "t", app->notebook);
    GtkWidget* term = page_new("term", w.term_nb);
    GtkWidget* fixed = gtk_label_new("fixed");
    gtk_widget_set_name(fixed, "fixed");
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), fixed, NULL);
    spin(30);
    /* Refused: NULL, a tab, not movable, in no notebook, the terminal panel */
    g_assert_false(editor_move_page_direction(NULL, p, EDITOR_MOVE_RIGHT));
    g_assert_false(editor_move_page_direction(app, NULL, EDITOR_MOVE_RIGHT));
    g_assert_false(editor_move_page_direction(app, t->container, EDITOR_MOVE_RIGHT));
    editor_page_set_movable(t->container);
    g_assert_false(editor_move_page_direction(app, t->container, EDITOR_MOVE_RIGHT));
    g_assert_false(editor_move_page_direction(app, fixed, EDITOR_MOVE_RIGHT));
    GtkWidget* loose = page_new("loose", NULL);
    g_object_ref_sink(loose);
    g_assert_false(editor_move_page_direction(app, loose, EDITOR_MOVE_RIGHT));
    g_object_unref(loose);
    g_assert_false(editor_move_page_direction(app, term, EDITOR_MOVE_RIGHT));
    GtkWidget* box = app->editor_box;
    app->editor_box = NULL;
    g_assert_false(editor_move_page_direction(app, term, EDITOR_MOVE_RIGHT));
    app->editor_box = box;
    g_string_truncate(log_, 0);
    /* From the preview: toward it nothing (but handled) */
    g_assert_true(editor_move_page_direction(app, p, EDITOR_MOVE_LEFT));
    ASSERT_PAGES(app->notebook, "preview* p t fixed");
    g_assert_true(g_str_has_prefix(log_->str, "layout;"));
    /* Else into the panel, the preview on its first page (not the next) */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 1);
    g_assert_true(editor_move_page_direction(app, p, EDITOR_MOVE_UP));
    GtkWidget* a = app->editor_notebook;
    ASSERT_PAGES(a, "p*");
    ASSERT_PAGES(app->notebook, "preview* t fixed");
    spin(20);
    g_assert_true(gtk_root_get_focus(GTK_ROOT(w.win)) == p);
    /* Alone: no split; toward the preview: back into it, its notebook gone */
    g_assert_true(editor_move_page_direction(app, p, EDITOR_MOVE_RIGHT));
    ASSERT_PAGES(a, "p*");
    g_assert_true(editor_move_page_direction(app, p, EDITOR_MOVE_LEFT));
    ASSERT_PAGES(app->notebook, "preview t fixed p*");
    g_assert_cmpuint(n_notebooks(app), ==, 0);
    g_assert_false(gtk_widget_get_visible(app->editor_box));
    /* Two pages: splits, then to the neighbours */
    g_assert_true(editor_move_page_direction(app, p, EDITOR_MOVE_DOWN));
    a = app->editor_notebook;
    GtkWidget* q = page_new("q", a);
    g_assert_true(editor_move_page_direction(app, q, EDITOR_MOVE_RIGHT));
    GtkWidget* b = GTK_WIDGET(editor_notebook_of_page(q));
    g_assert_true(b != a);
    g_assert_cmpint(gtk_orientable_get_orientation(GTK_ORIENTABLE(gtk_widget_get_parent(b))), ==,
                    GTK_ORIENTATION_HORIZONTAL);
    page_new("r", b);
    g_assert_true(editor_move_page_direction(app, q, EDITOR_MOVE_UP));
    GtkWidget* c = GTK_WIDGET(editor_notebook_of_page(q));
    g_assert_true(gtk_paned_get_start_child(GTK_PANED(gtk_widget_get_parent(c))) == c);
    spin(50);
    g_assert_true(editor_move_page_direction(app, q, EDITOR_MOVE_DOWN)); /* the neighbour; c goes */
    g_assert_true(editor_notebook_of_page(q) == GTK_NOTEBOOK(b));
    g_assert_cmpuint(n_notebooks(app), ==, 2);
    g_assert_true(editor_move_page_direction(app, q, EDITOR_MOVE_DOWN)); /* a split below */
    GtkWidget* d = GTK_WIDGET(editor_notebook_of_page(q));
    g_assert_true(gtk_paned_get_end_child(GTK_PANED(gtk_widget_get_parent(d))) == d);
    spin(50);
    g_assert_true(editor_move_page_direction(app, q, EDITOR_MOVE_LEFT)); /* the neighbour a */
    g_assert_true(editor_notebook_of_page(q) == GTK_NOTEBOOK(a));
    /* No preview notebook: left stays */
    GtkWidget* preview = app->notebook;
    app->notebook = NULL;
    spin(50);
    g_assert_true(editor_move_page_direction(app, q, EDITOR_MOVE_LEFT));
    g_assert_true(editor_notebook_of_page(q) == GTK_NOTEBOOK(a));
    app->notebook = preview;
    world_free(&w);
}

/* ------------------------------------------------------------------------- */
/* Drops (the module's own tab drag)                                          */
/* ------------------------------------------------------------------------- */

static GtkGesture* drag_gesture(GtkWidget* nb) {
    GListModel* ctrls = gtk_widget_observe_controllers(nb);
    GtkGesture* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(ctrls) && found == NULL; i++) {
        GObject* c = g_list_model_get_item(ctrls, i);
        if (GTK_IS_GESTURE_DRAG(c)) found = GTK_GESTURE(c);
        g_object_unref(c);
    }
    g_object_unref(ctrls);
    return found;
}

/* The tab of child in from pressed, dragged to (fx, fy) of to (fractions of
 * its size; fy < 0: its tab bar), released */
static GtkWidget* refill; /* a page put into this notebook right at the drop */

static void drag(GtkWidget* from, GtkWidget* child, GtkWidget* to, gdouble fx, gdouble fy) {
    GtkGesture* g = drag_gesture(from);
    g_assert_nonnull(g);
    GtkWidget* tab = gtk_notebook_get_tab_label(GTK_NOTEBOOK(from), child);
    /* A page just added or moved: wait for its tab's layout (slow under load) */
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while ((gtk_widget_get_width(tab) == 0 || gtk_widget_get_height(to) == 0 || !gtk_widget_get_mapped(tab))
           && g_get_monotonic_time() < end) {
        spin(20);
    }
    graphene_point_t start, at;
    g_assert_true(gtk_widget_compute_point(tab, from,
                                           &GRAPHENE_POINT_INIT(gtk_widget_get_width(tab) / 2.0f,
                                                                gtk_widget_get_height(tab) / 2.0f),
                                           &start));
    gfloat x = (gfloat)(fx * gtk_widget_get_width(to));
    gfloat y = fy < 0 ? 10.0f : (gfloat)(fy * gtk_widget_get_height(to));
    g_assert_true(gtk_widget_compute_point(to, from, &GRAPHENE_POINT_INIT(x, y), &at));
    g_signal_emit_by_name(g, "drag-begin", (gdouble)start.x, (gdouble)start.y);
    g_signal_emit_by_name(g, "drag-update", 0.0, 2.0);
    g_signal_emit_by_name(g, "drag-update", 0.0, 150.0); /* away from the tab bar: the drag starts */
    g_signal_emit_by_name(g, "drag-update", (gdouble)(at.x - start.x), (gdouble)(at.y - start.y));
    spin(20);
    g_signal_emit_by_name(g, "drag-end", (gdouble)(at.x - start.x), (gdouble)(at.y - start.y));
    if (refill != NULL) page_new("refill", refill);
    refill = NULL;
    spin(20);
}

static void test_drops(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    EditorTab* t = tab_new(app, "t", app->notebook);
    tab_new(app, "u", app->notebook);
    GtkWidget* a = panel_notebook(app);
    EditorTab* v = tab_new(app, "v", a);
    spin(80);
    /* A tab onto a notebook's page: moved into it */
    drag(app->notebook, t->container, a, 0.5, 0.5);
    ASSERT_PAGES(a, "v t*");
    g_assert_true(t->nb == a);
    /* Onto the tab bar of its own notebook: reordered there */
    drag(a, t->container, a, 0.02, -1);
    ASSERT_PAGES(a, "t* v");
    /* Near an edge of the panel's notebook: a split, the tab in it */
    drag(a, v->container, a, 0.97, 0.5);
    GtkWidget* b = v->nb;
    g_assert_true(b != a);
    g_assert_true(gtk_paned_get_end_child(GTK_PANED(gtk_widget_get_parent(a))) == b);
    spin(50);
    /* The last tab of a notebook dropped elsewhere: that notebook goes
     * after the drop */
    drag(b, v->container, a, 0.5, 0.5);
    ASSERT_PAGES(a, "t v*");
    spin(50);
    g_assert_cmpuint(n_notebooks(app), ==, 1);
    g_assert_true(gtk_widget_get_parent(a) == app->editor_box);
    /* Its only tab near its own edge: nothing */
    GtkWidget* c = editor_split_notebook(app, GTK_NOTEBOOK(a), PANE_ZONE_BOTTOM);
    editor_move_tab_to(app, v, GTK_NOTEBOOK(c), -1, TRUE);
    spin(50);
    drag(c, v->container, c, 0.97, 0.5);
    g_assert_true(v->nb == c);
    g_assert_cmpuint(n_notebooks(app), ==, 2);
    /* Onto the preview: into it (no splits there) */
    drag(c, v->container, app->notebook, 0.97, 0.5);
    g_assert_true(v->nb == app->notebook);
    spin(50);
    g_assert_cmpuint(n_notebooks(app), ==, 1);
    /* A movable page: into a notebook, near an edge (a split), back on its
     * own tab bar; the source left empty goes */
    GtkWidget* p = page_new("p", w.term_nb); /* the terminal panel's: accepted */
    spin(30);
    drag(w.term_nb, p, a, 0.5, 0.5);
    ASSERT_PAGES(a, "t p*");
    g_assert_true(gtk_root_get_focus(GTK_ROOT(w.win)) == p);
    drag(a, p, a, 0.5, 0.97);
    GtkWidget* d = GTK_WIDGET(editor_notebook_of_page(p));
    g_assert_true(d != a);
    g_assert_true(gtk_paned_get_end_child(GTK_PANED(gtk_widget_get_parent(d))) == d);
    spin(50);
    drag(d, p, d, 0.5, 0.97); /* alone: nothing */
    g_assert_true(editor_notebook_of_page(p) == GTK_NOTEBOOK(d));
    page_new("q", d);
    spin(30);
    drag(d, p, d, 0.9, -1); /* the tab bar of its own: reordered */
    ASSERT_PAGES(d, "q p*");
    drag(d, p, app->notebook, 0.5, 0.5);
    ASSERT_PAGES(app->notebook, "preview u v p*");
    GtkWidget* q = gtk_notebook_get_nth_page(GTK_NOTEBOOK(d), 0);
    refill = d; /* not empty any more when its cleanup comes: kept */
    drag(d, q, app->notebook, 0.5, 0.5);
    spin(50);
    g_assert_cmpuint(n_notebooks(app), ==, 2);
    GtkWidget* r = gtk_notebook_get_nth_page(GTK_NOTEBOOK(d), 0);
    drag(d, r, app->notebook, 0.5, 0.5);
    spin(50);
    g_assert_cmpuint(n_notebooks(app), ==, 1);
    /* A page neither a tab nor movable: not taken by another group, stays */
    GtkWidget* fixed = gtk_label_new("fixed");
    gtk_widget_set_name(fixed, "fixed");
    GtkWidget* other = gtk_notebook_new();
    gtk_notebook_set_group_name(GTK_NOTEBOOK(other), "other");
    gtk_box_append(GTK_BOX(app->term_scroll), other);
    gtk_notebook_append_page(GTK_NOTEBOOK(other), fixed, gtk_label_new("fixed"));
    gtk_notebook_append_page(GTK_NOTEBOOK(other), gtk_label_new("second"), gtk_label_new("2"));
    gtk_notebook_set_tab_detachable(GTK_NOTEBOOK(other), fixed, TRUE);
    editor_notebook_enable_tab_drop(app, other);
    spin(50);
    drag(other, fixed, a, 0.5, 0.5);
    g_assert_true(editor_notebook_of_page(fixed) == GTK_NOTEBOOK(other));
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_setenv("LOOKIN_INTERNAL_TAB_DRAG", "1", TRUE);
    g_test_init(&argc, &argv, NULL);
    /* An empty notebook shown (until the cleanup after a drop) makes GTK
     * warn about its tab bar under Xvfb (GtkGizmo min height -3): warnings
     * not fatal, criticals still */
    g_log_set_always_fatal(G_LOG_FATAL_MASK | G_LOG_LEVEL_CRITICAL);
    log_ = g_string_new(NULL);
    g_test_add_func("/editor_notebooks/page_data", test_page_data);
    g_test_add_func("/editor_notebooks/notebooks", test_notebooks);
    g_test_add_func("/editor_notebooks/target", test_target);
    g_test_add_func("/editor_notebooks/split", test_split);
    g_test_add_func("/editor_notebooks/cleanup", test_cleanup);
    g_test_add_func("/editor_notebooks/visibility", test_visibility);
    g_test_add_func("/editor_notebooks/reordered", test_reordered);
    g_test_add_func("/editor_notebooks/git_page", test_git_page);
    g_test_add_func("/editor_notebooks/move_tab", test_move_tab);
    g_test_add_func("/editor_notebooks/dedicated", test_dedicated);
    g_test_add_func("/editor_notebooks/directions", test_directions);
    g_test_add_func("/editor_notebooks/pages", test_pages);
    g_test_add_func("/editor_notebooks/other_pages", test_other_pages);
    g_test_add_func("/editor_notebooks/page_directions", test_page_directions);
    g_test_add_func("/editor_notebooks/drops", test_drops);
    return g_test_run();
}
