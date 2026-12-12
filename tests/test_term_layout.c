/* Unit tests of term_layout (rust/lookin/src/terminal/term_layout.rs) on
 * the real terminal panel (VTE terminals, their "shell" a fake that
 * waits): the pane tree captured as text (one pane, tab counts, splits
 * with their saved fraction or their position once laid out, clamped,
 * NULL box), applied (running terminals kept in order, new shells for the
 * missing panes, the extra ones stacked in the last pane, invalid text
 * left alone, no box), applied with spare terminals (used after the
 * running ones, the rest given back), snapshots taken and restored
 * (splits, tabs, current tab, a closed terminal skipped, a terminal moved
 * to another notebook brought back, the new ones stacked or set aside),
 * same_panes, detach / attach. Needs a display and VTE: skipped without. */
#include "terminal/terminal_private.h"
#include "display_test.h"
#include <glib/gstdio.h>
#include <math.h>
#include <string.h>

#ifdef HAVE_VTE

static AppData* app;
static GtkWidget* win;
static GtkWidget* other_nb;
static gchar* dir;

static void setup(void) {
    dir = g_dir_make_tmp("test-term-layout-XXXXXX", NULL);
    gchar* shell = g_build_filename(dir, "shell", NULL);
    g_assert_true(g_file_set_contents(shell, "#!/bin/sh\nexec sleep 600\n", -1, NULL));
    g_chmod(shell, 0755);
    g_setenv("SHELL", shell, TRUE);
    g_free(shell);
    app = g_new0(AppData, 1);
    app->base_dir = g_strdup(dir);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    app->term_scroll = gtk_scrolled_window_new();
    gtk_widget_set_hexpand(app->term_scroll, TRUE);
    gtk_box_append(GTK_BOX(box), app->term_scroll);
    other_nb = gtk_notebook_new();
    gtk_box_append(GTK_BOX(box), other_nb);
    terminal_init(app, app->term_scroll);
    app->num_workspaces = 2;
    terminal_workspace_init(app, &app->workspaces[0]);
    terminal_workspace_init(app, &app->workspaces[1]);
    win = display_test_window(box);
    app->window = GTK_WINDOW(win);
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void teardown(void) {
    gtk_window_destroy(GTK_WINDOW(win));
    app->term_scroll = NULL; /* the panel's "close when empty" idle comes after */
    spin(20);
    terminal_free(app);
    g_free(app->base_dir);
    g_free(app);
    gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
    g_assert_cmpint(system(cmd), ==, 0);
    g_free(cmd);
    g_free(dir);
}

static void check_capture(const gchar* want) {
    gchar* got = term_layout_capture(app);
    g_assert_cmpstr(got, ==, want);
    g_free(got);
}

/* The terminals of the panel in order, as their index in panes (0 if absent) */
static gchar* order(GPtrArray* known) {
    GString* s = g_string_new(NULL);
    GPtrArray* panes = term_all_panes(app);
    for (guint i = 0; i < panes->len; i++) {
        guint at = 0;
        gboolean found = g_ptr_array_find(known, g_ptr_array_index(panes, i), &at);
        g_string_append_printf(s, "%s%u", i > 0 ? " " : "", found ? at + 1 : 0);
    }
    g_ptr_array_unref(panes);
    return g_string_free(s, FALSE);
}

static void check_order(GPtrArray* known, const gchar* want) {
    gchar* got = order(known);
    g_assert_cmpstr(got, ==, want);
    g_free(got);
}

static GPtrArray* panes_now(void) {
    return term_all_panes(app);
}

static void test_capture_apply(void) {
    if (no_display()) return;
    setup();
    check_capture("");
    gchar* none = term_layout_capture_box(NULL);
    g_assert_cmpstr(none, ==, "");
    g_free(none);
    g_assert_cmpuint(term_pane_count(app), ==, 0);
    term_spawn_pane(app, FALSE);
    term_spawn_pane(app, FALSE);
    check_capture("T2");
    GPtrArray* first = panes_now();
    /* A split: the two running terminals in the first pane, a new shell in each other */
    term_layout_apply(app, "H:0.300(T2,V:0.990(T,T))");
    g_assert_cmpuint(term_pane_count(app), ==, 4);
    check_order(first, "1 2 0 0");
    /* Each pane's first tab in front */
    g_assert_cmpint(gtk_notebook_get_current_page(term_notebook_of(g_ptr_array_index(first, 0))), ==, 0);
    /* Not laid out yet: the fractions saved, clamped */
    check_capture("H:0.300(T2,V:0.950(T,T))");
    gchar* box = term_layout_capture_box(terminal_workspace_box(&app->workspaces[0]));
    g_assert_cmpstr(box, ==, "H:0.300(T2,V:0.950(T,T))");
    g_free(box);
    /* Laid out: from the positions */
    gtk_window_set_default_size(GTK_WINDOW(win), 800, 600);
    spin(300);
    gchar* laid = term_layout_capture(app);
    g_assert_true(g_str_has_prefix(laid, "H:"));
    g_free(laid);
    /* Fewer panes: the extra terminals stacked in the last one, nothing closes */
    GPtrArray* four = panes_now();
    term_layout_apply(app, "T");
    check_order(four, "1 2 3 4");
    check_capture("T4");
    /* Invalid: left as it is */
    term_layout_apply(app, "H:(T");
    check_capture("T4");
    /* No box (no workspace shown): nothing */
    app->current_ws = -1;
    term_layout_apply(app, "T2");
    app->current_ws = 0;
    check_capture("T4");
    g_ptr_array_unref(first);
    g_ptr_array_unref(four);
    teardown();
}

static void test_apply_spare(void) {
    if (no_display()) return;
    setup();
    term_spawn_pane(app, FALSE);
    GPtrArray* running = panes_now();
    GPtrArray* spare = g_ptr_array_new_with_free_func(g_object_unref);
    for (gint i = 0; i < 3; i++) g_ptr_array_add(spare, g_object_ref_sink(term_new_pane(app, NULL)));
    GPtrArray* known = g_ptr_array_new();
    g_ptr_array_add(known, g_ptr_array_index(running, 0));
    for (guint i = 0; i < spare->len; i++) g_ptr_array_add(known, g_ptr_array_index(spare, i));
    /* Running first, then the spare ones; the spare left goes back */
    term_layout_apply_spare(app, "V:0.500(T,T2)", spare);
    check_order(known, "1 2 3");
    g_assert_cmpuint(spare->len, ==, 1);
    g_assert_true(g_ptr_array_index(spare, 0) == g_ptr_array_index(known, 3));
    check_capture("V:0.500(T,T2)");
    /* Fewer panes with spare: the running ones beyond the tree stacked */
    term_layout_apply_spare(app, "T", spare);
    check_order(known, "1 2 3");
    g_assert_cmpuint(spare->len, ==, 1);
    g_ptr_array_unref(known);
    g_ptr_array_unref(spare);
    g_ptr_array_unref(running);
    teardown();
}

static void test_snapshot(void) {
    if (no_display()) return;
    setup();
    g_assert_null(term_snapshot_take(app));
    term_spawn_pane(app, FALSE);
    term_spawn_pane(app, FALSE);
    term_spawn_pane(app, TRUE);
    GPtrArray* known = panes_now();
    check_capture("V:0.500(T2,T)");
    GtkNotebook* top = term_notebook_of(g_ptr_array_index(known, 0));
    gtk_notebook_set_current_page(top, 1);
    TermSnapshot* snap = term_snapshot_take(app);
    TermSnapshot* same = term_snapshot_take(app);
    g_assert_nonnull(snap);
    g_assert_true(term_snapshot_same_panes(snap, same));
    g_assert_true(term_snapshot_same_panes(snap, snap));
    g_assert_false(term_snapshot_same_panes(snap, NULL));
    g_assert_true(term_snapshot_same_panes(NULL, NULL));

    /* Rearranged: one pane, a terminal moved to another notebook, a new one */
    term_layout_apply(app, "T");
    check_order(known, "1 2 3");
    TermSnapshot* flat = term_snapshot_take(app);
    g_assert_false(term_snapshot_same_panes(snap, flat));
    terminal_move_tab(g_ptr_array_index(known, 1), GTK_NOTEBOOK(other_nb));
    term_spawn_pane(app, FALSE);
    GPtrArray* now = panes_now();
    GtkWidget* added = g_ptr_array_index(now, now->len - 1);
    g_ptr_array_unref(now);
    g_ptr_array_add(known, added);
    /* Put back: splits, tabs (the moved one brought back), the current tab, the new one stacked last */
    term_snapshot_restore(app, snap, NULL);
    check_capture("V:0.500(T2,T2)");
    check_order(known, "1 2 3 4");
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(other_nb)), ==, 0);
    g_assert_cmpint(gtk_notebook_get_current_page(term_notebook_of(g_ptr_array_index(known, 0))), ==, 1);
    g_assert_cmpint(gtk_notebook_get_current_page(term_notebook_of(g_ptr_array_index(known, 2))), ==, 0);

    /* With spare: the terminals not in the snapshot set aside */
    GPtrArray* spare = g_ptr_array_new_with_free_func(g_object_unref);
    term_snapshot_restore(app, snap, spare);
    g_assert_cmpuint(spare->len, ==, 1);
    g_assert_true(g_ptr_array_index(spare, 0) == added);
    check_order(known, "1 2 3");
    /* A terminal closed meanwhile is skipped; a pane left empty goes */
    GtkNotebook* nb3 = term_notebook_of(g_ptr_array_index(known, 2));
    gtk_notebook_remove_page(nb3, gtk_notebook_page_num(nb3, g_ptr_array_index(known, 2)));
    spin(20);
    term_snapshot_restore(app, snap, NULL);
    check_capture("T2");
    /* detach / attach */
    GtkWidget* vte = terminal_detach_tab(g_ptr_array_index(known, 0));
    g_assert_true(vte == g_ptr_array_index(known, 0));
    check_capture("T");
    g_assert_null(terminal_detach_tab(vte));
    g_assert_null(terminal_detach_tab(NULL));
    terminal_attach_tab(vte, GTK_NOTEBOOK(other_nb));
    g_object_unref(vte);
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(other_nb)), ==, 1);
    g_assert_true(gtk_notebook_get_tab_detachable(GTK_NOTEBOOK(other_nb), vte));
    /* Not detachable: removed as a page */
    gtk_notebook_set_tab_detachable(GTK_NOTEBOOK(other_nb), vte, FALSE);
    vte = terminal_detach_tab(vte);
    g_assert_nonnull(vte);
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(other_nb)), ==, 0);
    g_object_unref(vte);
    term_snapshot_free(snap);
    term_snapshot_free(same);
    term_snapshot_free(flat);
    term_snapshot_free(NULL);
    g_ptr_array_unref(spare);
    g_ptr_array_unref(known);
    teardown();
}

/* A pane tree made by the test: a split of fraction frac (< 0: none
 * saved) of a pane of n tabs (0: no start child) and one of three */
static GtkWidget* made_split(gdouble frac, gint n) {
    GtkWidget* paned = gtk_paned_new(GTK_ORIENTATION_HORIZONTAL);
    if (frac >= 0) {
        gdouble* saved = g_new(gdouble, 1);
        *saved = frac;
        g_object_set_data_full(G_OBJECT(paned), "term-paned-frac", saved, g_free);
    }
    for (gint k = 0; k < 2; k++) {
        gint tabs = k == 0 ? n : 3;
        if (tabs == 0) continue;
        GtkWidget* nb = gtk_notebook_new();
        for (gint i = 0; i < tabs; i++) gtk_notebook_append_page(GTK_NOTEBOOK(nb), gtk_label_new("x"), NULL);
        if (k == 0) {
            gtk_paned_set_start_child(GTK_PANED(paned), nb);
        } else {
            gtk_paned_set_end_child(GTK_PANED(paned), nb);
        }
    }
    return paned;
}

static void check_made(gdouble frac, gint n, const gchar* want) {
    GtkWidget* box = g_object_ref_sink(gtk_box_new(GTK_ORIENTATION_VERTICAL, 0));
    gtk_box_append(GTK_BOX(box), made_split(frac, n));
    gchar* got = term_layout_capture_box(box);
    g_assert_cmpstr(got, ==, want);
    g_free(got);
    g_object_unref(box);
}

static void test_capture_made(void) {
    if (no_display()) return;
    /* Never laid out: the saved fraction, clamped; none saved: a half */
    check_made(0.01, 1, "H:0.050(T,T3)");
    check_made(0.99, 2, "H:0.950(T2,T3)");
    check_made(0.3, 1, "H:0.300(T,T3)");
    check_made(-1, 1, "H:0.500(T,T3)");
    /* A split missing a child: the other one */
    check_made(0.3, 0, "T3");
    /* Laid out: from its position */
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* paned = made_split(0.9, 1);
    gtk_widget_set_vexpand(paned, TRUE);
    gtk_box_append(GTK_BOX(box), paned);
    GtkWidget* w = display_test_window(box);
    gtk_window_set_default_size(GTK_WINDOW(w), 400, 300);
    gint64 end = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    while (gtk_widget_get_width(paned) <= 40 && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    gtk_paned_set_position(GTK_PANED(paned), gtk_widget_get_width(paned) / 4);
    end = g_get_monotonic_time() + G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    gchar num[G_ASCII_DTOSTR_BUF_SIZE];
    g_ascii_formatd(num, sizeof num, "%.3f", (gdouble)gtk_paned_get_position(GTK_PANED(paned)) / gtk_widget_get_width(paned));
    gchar* want = g_strdup_printf("H:%s(T,T3)", num);
    gchar* got = term_layout_capture_box(box);
    g_assert_cmpstr(got, ==, want);
    g_assert_cmpstr(num, !=, "0.900");
    g_free(got);
    g_free(want);
    gtk_window_destroy(GTK_WINDOW(w));
}

static void test_snapshot_more(void) {
    if (no_display()) return;
    setup();
    /* Only an empty pane: no snapshot */
    term_spawn_pane(app, FALSE);
    GPtrArray* one = panes_now();
    GtkWidget* a = g_ptr_array_index(one, 0);
    g_ptr_array_unref(one);
    gint64 end = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    while (!gtk_widget_get_realized(a) && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    term_spawn_pane(app, FALSE);
    one = panes_now();
    GtkWidget* b = g_ptr_array_index(one, 1);
    g_ptr_array_unref(one);
    spin(100);
    g_assert_true(terminal_last_focused(app) == b);
    GPtrArray* spare = g_ptr_array_new_with_free_func(g_object_unref);
    g_ptr_array_add(spare, terminal_detach_tab(a));
    g_ptr_array_add(spare, terminal_detach_tab(b));
    g_assert_null(term_snapshot_take(app));
    /* The last focused terminal set aside (it was in spare): forgotten (the
     * panel hidden: a, put back, does not take the focus) */
    g_assert_true(terminal_last_focused(app) == b);
    gtk_widget_set_visible(app->term_scroll, FALSE);
    term_layout_apply_spare(app, "T", spare);
    g_assert_cmpuint(spare->len, ==, 1);
    g_assert_true(g_ptr_array_index(spare, 0) == b);
    spin(50);
    g_assert_null(terminal_last_focused(app));
    gtk_widget_set_visible(app->term_scroll, TRUE);
    /* A split's fraction kept by its snapshot (not laid out yet: the saved one) */
    term_layout_apply_spare(app, "V:0.300(T2,T)", spare);
    TermSnapshot* snap = term_snapshot_take(app);
    GtkWidget* root = gtk_widget_get_first_child(term_current_box(app));
    gdouble* frac = g_object_get_data(G_OBJECT(root), "term-paned-frac");
    g_assert_nonnull(frac);
    gdouble taken = *frac;
    if (gtk_widget_get_height(root) > 40) taken = (gdouble)gtk_paned_get_position(GTK_PANED(root)) / gtk_widget_get_height(root);
    GPtrArray* known = panes_now();
    /* A terminal added in a pane: the others in the same panes still */
    term_spawn_pane(app, FALSE);
    TermSnapshot* more = term_snapshot_take(app);
    g_assert_true(term_snapshot_same_panes(more, snap));
    g_assert_true(term_snapshot_same_panes(snap, more));
    /* Every terminal out of the panel, in spare: put back from there */
    GPtrArray* all = panes_now();
    for (guint i = 0; i < all->len; i++) g_ptr_array_add(spare, terminal_detach_tab(g_ptr_array_index(all, i)));
    g_ptr_array_unref(all);
    g_assert_cmpuint(term_pane_count(app), ==, 0);
    term_snapshot_restore(app, snap, spare);
    check_order(known, "1 2 3");
    g_assert_cmpuint(spare->len, ==, 1); /* the one added */
    root = gtk_widget_get_first_child(term_current_box(app));
    frac = g_object_get_data(G_OBJECT(root), "term-paned-frac");
    g_assert_nonnull(frac);
    g_assert_cmpfloat_with_epsilon(*frac, taken, 1e-9);
    g_assert_cmpfloat(fabs(*frac - 0.5), >, 0.01);
    term_snapshot_free(snap);
    term_snapshot_free(more);
    g_ptr_array_unref(known);
    g_ptr_array_unref(spare);
    teardown();
}

#endif

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    /* An empty notebook shown makes GTK warn about its tab bar under Xvfb
     * (GtkGizmo min height -3): warnings not fatal, criticals still */
    g_log_set_always_fatal(G_LOG_FATAL_MASK | G_LOG_LEVEL_CRITICAL);
#ifdef HAVE_VTE
    g_test_add_func("/term_layout/capture_apply", test_capture_apply);
    g_test_add_func("/term_layout/apply_spare", test_apply_spare);
    g_test_add_func("/term_layout/capture_made", test_capture_made);
    g_test_add_func("/term_layout/snapshot", test_snapshot);
    g_test_add_func("/term_layout/snapshot_more", test_snapshot_more);
#endif
    return g_test_run();
}
