/* Unit tests of tab_drop (rust/lookin/src/widgets/tab_drop.rs), through
 * its own tab drag (the Windows one, LOOKIN_INTERNAL_TAB_DRAG=1 here): the
 * drag gesture of a notebook called as GTK would. A tab dropped on another
 * notebook's page, on its tab bar (the index, after fixed tabs), near an
 * edge (a split), back on its own page (nothing), refused by the accept
 * function or by the groups; the highlight while dragging, the window's
 * cursor, the done function; a fixed tab never dragged; the calls the
 * module refuses. Needs a display: skipped without one. */
#include "widgets/tab_drop.h"
#include "display_test.h"

typedef struct {
    GtkWidget* win;
    GtkWidget* overlay;
    GtkWidget* nb[2];
    GString* calls;
    gboolean accept;
} World;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static gint nb_index(World* w, GtkNotebook* nb) {
    return GTK_WIDGET(nb) == w->nb[0] ? 0 : GTK_WIDGET(nb) == w->nb[1] ? 1 : -1;
}

static void on_drop(GtkNotebook* target, GtkWidget* child, PaneZone zone, gint index, gpointer data) {
    World* w = data;
    g_string_append_printf(w->calls, "drop %d %s zone %d index %d;", nb_index(w, target), gtk_widget_get_name(child),
                           zone, index);
}

static void on_done(GtkNotebook* source, gpointer data) {
    World* w = data;
    g_string_append_printf(w->calls, "done %d;", nb_index(w, source));
}

static gboolean on_accept(GtkNotebook* target, GtkNotebook* source, GtkWidget* child, gpointer data) {
    (void)target;
    (void)source;
    (void)child;
    return ((World*)data)->accept;
}

static void add_page(GtkNotebook* nb, const gchar* name, gboolean fixed) {
    GtkWidget* page = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_name(page, name);
    GtkWidget* label = gtk_label_new(name);
    gtk_widget_set_size_request(label, 60, -1);
    gtk_notebook_append_page(nb, page, label);
    gtk_notebook_set_tab_detachable(nb, page, !fixed);
}

static World* world(gboolean can_split, const gchar* group1) {
    World* w = g_new0(World, 1);
    w->calls = g_string_new(NULL);
    w->accept = TRUE;
    GtkWidget* row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    for (gint i = 0; i < 2; i++) {
        w->nb[i] = gtk_notebook_new();
        gtk_widget_set_size_request(w->nb[i], 400, 300);
        gtk_notebook_set_group_name(GTK_NOTEBOOK(w->nb[i]), i == 0 ? "g" : group1);
        gtk_box_append(GTK_BOX(row), w->nb[i]);
    }
    add_page(GTK_NOTEBOOK(w->nb[0]), "a", FALSE);
    add_page(GTK_NOTEBOOK(w->nb[0]), "b", FALSE);
    add_page(GTK_NOTEBOOK(w->nb[1]), "fixed", TRUE);
    add_page(GTK_NOTEBOOK(w->nb[1]), "c", FALSE);
    add_page(GTK_NOTEBOOK(w->nb[1]), "d", FALSE);
    for (gint i = 0; i < 2; i++) tab_drop_attach(GTK_NOTEBOOK(w->nb[i]), can_split, on_drop, on_done, w);
    w->overlay = gtk_overlay_new();
    gtk_overlay_set_child(GTK_OVERLAY(w->overlay), row);
    w->win = display_test_window(w->overlay);
    spin(50);
    return w;
}

static void world_free(World* w) {
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(20);
    g_string_free(w->calls, TRUE);
    g_free(w);
}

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

static GtkWidget* tab_of(GtkWidget* nb, gint i) {
    return gtk_notebook_get_tab_label(GTK_NOTEBOOK(nb), gtk_notebook_get_nth_page(GTK_NOTEBOOK(nb), i));
}

/* The center of widget in nb's coordinates */
static graphene_point_t center_in(GtkWidget* widget, GtkWidget* nb) {
    graphene_point_t p;
    g_assert_true(gtk_widget_compute_point(widget, nb,
                                           &GRAPHENE_POINT_INIT(gtk_widget_get_width(widget) / 2.0f,
                                                                gtk_widget_get_height(widget) / 2.0f),
                                           &p));
    return p;
}

/* Tab i of nb[from] pressed, dragged to (x, y) of nb[to]; the highlight
 * seen there returned in *shown before the release */
static void drag(World* w, gint from, gint i, gint to, gdouble x, gdouble y, gboolean* shown) {
    GtkGesture* g = drag_gesture(w->nb[from]);
    graphene_point_t start = center_in(tab_of(w->nb[from], i), w->nb[from]);
    graphene_point_t at;
    g_assert_true(gtk_widget_compute_point(w->nb[to], w->nb[from], &GRAPHENE_POINT_INIT((float)x, (float)y), &at));
    g_signal_emit_by_name(g, "drag-begin", (gdouble)start.x, (gdouble)start.y);
    g_signal_emit_by_name(g, "drag-update", 0.0, 2.0); /* still on the tab bar: nothing yet */
    g_signal_emit_by_name(g, "drag-update", (gdouble)(at.x - start.x), (gdouble)(at.y - start.y));
    spin(20);
    GtkWidget* ind = g_object_get_data(G_OBJECT(w->overlay), "tab-drop-indicator");
    *shown = ind != NULL && gtk_widget_get_visible(ind);
    g_signal_emit_by_name(g, "drag-end", (gdouble)(at.x - start.x), (gdouble)(at.y - start.y));
    spin(20);
}

static void test_drop_on_page(void) {
    if (no_display()) return;
    World* w = world(FALSE, "g");
    gboolean shown = FALSE;
    drag(w, 0, 1, 1, 200, 200, &shown);
    g_assert_true(shown);
    g_assert_cmpstr(w->calls->str, ==, "drop 1 b zone 0 index -1;done 0;");
    g_string_truncate(w->calls, 0);
    /* Near an edge without splits: into the notebook all the same */
    drag(w, 0, 0, 1, 6, 200, &shown);
    g_assert_cmpstr(w->calls->str, ==, "drop 1 a zone 0 index -1;done 0;");
    /* The cursor given back, the highlight hidden */
    g_assert_null(gtk_widget_get_cursor(w->win));
    GtkWidget* ind = g_object_get_data(G_OBJECT(w->overlay), "tab-drop-indicator");
    g_assert_false(gtk_widget_get_visible(ind));
    world_free(w);
}

static void test_tab_bar(void) {
    if (no_display()) return;
    World* w = world(TRUE, "g");
    gboolean shown = FALSE;
    /* Before the fixed tab: after it */
    graphene_point_t fixed = center_in(tab_of(w->nb[1], 0), w->nb[1]);
    drag(w, 0, 0, 1, fixed.x - 20, fixed.y, &shown);
    g_assert_cmpstr(w->calls->str, ==, "drop 1 a zone 0 index 1;done 0;");
    g_string_truncate(w->calls, 0);
    /* Past the last tab: at the end */
    graphene_point_t last = center_in(tab_of(w->nb[1], 2), w->nb[1]);
    drag(w, 0, 0, 1, last.x + 25, last.y, &shown);
    g_assert_cmpstr(w->calls->str, ==, "drop 1 a zone 0 index 3;done 0;");
    g_string_truncate(w->calls, 0);
    /* Along its own tab bar: never away from it, no drag of ours
     * (GtkNotebook's own reordering) */
    graphene_point_t c = center_in(tab_of(w->nb[1], 2), w->nb[1]);
    drag(w, 1, 1, 1, c.x + 25, c.y, &shown);
    g_assert_cmpstr(w->calls->str, ==, "");
    /* From its page area back onto its own tab bar, after the next tab:
     * one less (its slot left first) */
    GtkGesture* g = drag_gesture(w->nb[1]);
    graphene_point_t start = center_in(tab_of(w->nb[1], 1), w->nb[1]);
    g_signal_emit_by_name(g, "drag-begin", (gdouble)start.x, (gdouble)start.y);
    g_signal_emit_by_name(g, "drag-update", 0.0, 150.0); /* away: the drag starts */
    g_signal_emit_by_name(g, "drag-update", (gdouble)(c.x + 25 - start.x), 0.0);
    g_assert_cmpstr(gdk_cursor_get_name(gtk_widget_get_cursor(w->win)), ==, "grabbing");
    g_signal_emit_by_name(g, "drag-end", (gdouble)(c.x + 25 - start.x), 0.0);
    g_assert_cmpstr(w->calls->str, ==, "drop 1 c zone 0 index 2;done 1;");
    g_string_truncate(w->calls, 0);
    /* Back on the left half of its own tab: where it was, nothing */
    gint at = gtk_notebook_page_num(GTK_NOTEBOOK(w->nb[1]), gtk_notebook_get_nth_page(GTK_NOTEBOOK(w->nb[1]), 2));
    graphene_point_t own = center_in(tab_of(w->nb[1], at), w->nb[1]);
    g_signal_emit_by_name(g, "drag-begin", (gdouble)own.x, (gdouble)own.y);
    g_signal_emit_by_name(g, "drag-update", 0.0, 150.0);
    g_signal_emit_by_name(g, "drag-update", -10.0, 0.0);
    g_signal_emit_by_name(g, "drag-end", -10.0, 0.0);
    g_assert_cmpstr(w->calls->str, ==, "done 1;");
    world_free(w);
}

static void test_split(void) {
    if (no_display()) return;
    World* w = world(TRUE, "g");
    gboolean shown = FALSE;
    drag(w, 0, 0, 1, 6, 200, &shown); /* the left edge of the page */
    g_assert_true(shown);
    g_assert_cmpstr(w->calls->str, ==, "drop 1 a zone 1 index -1;done 0;");
    g_string_truncate(w->calls, 0);
    /* Back on its own page, in the middle: nothing moves */
    drag(w, 0, 0, 0, 200, 200, &shown);
    g_assert_false(shown);
    g_assert_cmpstr(w->calls->str, ==, "done 0;");
    g_string_truncate(w->calls, 0);
    /* Near its own edge: a split of its notebook (two pages there) */
    drag(w, 0, 0, 0, 394, 200, &shown);
    g_assert_cmpstr(w->calls->str, ==, "drop 0 a zone 2 index -1;done 0;");
    world_free(w);
}

static void test_refused(void) {
    if (no_display()) return;
    World* w = world(FALSE, "other");
    gboolean shown = FALSE;
    drag(w, 0, 0, 1, 200, 200, &shown); /* another group */
    g_assert_false(shown);
    g_assert_cmpstr(w->calls->str, ==, "done 0;");
    g_string_truncate(w->calls, 0);
    /* An accept function takes it, then refuses it */
    tab_drop_set_accept(GTK_NOTEBOOK(w->nb[1]), on_accept);
    drag(w, 0, 0, 1, 200, 200, &shown);
    g_assert_cmpstr(w->calls->str, ==, "drop 1 a zone 0 index -1;done 0;");
    g_string_truncate(w->calls, 0);
    w->accept = FALSE;
    drag(w, 0, 0, 1, 200, 200, &shown);
    g_assert_cmpstr(w->calls->str, ==, "done 0;");
    g_string_truncate(w->calls, 0);
    /* A fixed tab is never dragged */
    drag(w, 1, 0, 0, 200, 200, &shown);
    g_assert_cmpstr(w->calls->str, ==, "");
    world_free(w);
}

static void test_refused_calls(void) {
    if (no_display()) return;
    GtkWidget* nb = g_object_ref_sink(gtk_notebook_new());
    g_test_expect_message(NULL, G_LOG_LEVEL_CRITICAL, "*tab_drop_set_accept*td != NULL*");
    tab_drop_set_accept(GTK_NOTEBOOK(nb), on_accept);
    g_test_expect_message(NULL, G_LOG_LEVEL_CRITICAL, "*tab_drop_set_swap*td != NULL*");
    tab_drop_set_swap(GTK_NOTEBOOK(nb), NULL);
    g_test_expect_message(NULL, G_LOG_LEVEL_CRITICAL, "*tab_drop_attach*on_drop_func != NULL*");
    tab_drop_attach(GTK_NOTEBOOK(nb), TRUE, NULL, NULL, NULL);
    g_test_assert_expected_messages();
    g_assert_null(g_object_get_data(G_OBJECT(nb), "tab-drop"));
    g_object_unref(nb);
}

int main(int argc, char** argv) {
    g_setenv("LOOKIN_INTERNAL_TAB_DRAG", "1", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/tab_drop/drop_on_page", test_drop_on_page);
    g_test_add_func("/tab_drop/tab_bar", test_tab_bar);
    g_test_add_func("/tab_drop/split", test_split);
    g_test_add_func("/tab_drop/refused", test_refused);
    g_test_add_func("/tab_drop/refused_calls", test_refused_calls);
    return g_test_run();
}
