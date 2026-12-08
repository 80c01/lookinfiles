/* Unit tests of split_menu (rust/lookin/src/widgets/split_menu.rs): the bar
 * of a split handle (shown on the pointer, its buttons, tooltips and
 * place), a share chosen, a side collapsed then expanded back to the share
 * it had, the collapsed mark of a handle, the double click's reset (the
 * default width, the fit, a half), the hide timer, and the hooks saying no.
 * The pointer is the handle's motion controller called as GTK would. Needs
 * a display: skipped without one. */
#include "widgets/split_menu.h"
#include "display_test.h"

typedef struct {
    gint sides;
    SplitShares shares;
    gint def, fit;
    GString* calls;
} Hooks;

static gint hook_sides(GtkWidget* paned, gpointer data) {
    (void)paned;
    return ((Hooks*)data)->sides;
}

static void hook_apply(GtkWidget* paned, gint pos, gpointer data) {
    g_string_append_printf(((Hooks*)data)->calls, "apply %d;", pos);
    gtk_paned_set_position(GTK_PANED(paned), pos);
}

static SplitShares hook_shares(GtkWidget* paned, gpointer data) {
    (void)paned;
    return ((Hooks*)data)->shares;
}

static gint hook_default(GtkWidget* paned, gpointer data) {
    (void)paned;
    return ((Hooks*)data)->def;
}

static gint hook_fit(GtkWidget* paned, gpointer data) {
    (void)paned;
    return ((Hooks*)data)->fit;
}

typedef struct {
    Hooks h;
    SplitMenu* menu;
    GtkWidget* win;
    GtkWidget* overlay;
    GtkWidget* paned;
} World;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static World* world(gint sides, gint def, gint fit) {
    World* w = g_new0(World, 1);
    w->h = (Hooks){sides, SPLIT_SHARES_EVEN, def, fit, g_string_new(NULL)};
    SplitMenuHooks hooks = {hook_sides, hook_apply, hook_shares, hook_default, hook_fit, &w->h};
    w->menu = split_menu_new(&hooks);
    w->overlay = gtk_overlay_new();
    w->paned = gtk_paned_new(GTK_ORIENTATION_HORIZONTAL);
    gtk_paned_set_start_child(GTK_PANED(w->paned), gtk_box_new(GTK_ORIENTATION_VERTICAL, 0));
    gtk_paned_set_end_child(GTK_PANED(w->paned), gtk_box_new(GTK_ORIENTATION_VERTICAL, 0));
    gtk_widget_set_size_request(w->paned, 600, 300);
    gtk_overlay_set_child(GTK_OVERLAY(w->overlay), w->paned);
    split_menu_set_overlay(w->menu, GTK_OVERLAY(w->overlay));
    split_menu_attach(w->menu, w->paned);
    w->win = display_test_window(w->overlay);
    gtk_paned_set_position(GTK_PANED(w->paned), 200); /* not a half: an expand to it is the share kept */
    spin(50);
    return w;
}

static void world_free(World* w) {
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(20);
    split_menu_free(w->menu);
    g_string_free(w->h.calls, TRUE);
    g_free(w);
}

static GtkWidget* handle_of(GtkWidget* paned) {
    for (GtkWidget* c = gtk_widget_get_first_child(paned); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (g_strcmp0(gtk_widget_get_css_name(c), "separator") == 0) return c;
    }
    return NULL;
}

static GtkWidget* bar_of(World* w) {
    for (GtkWidget* c = gtk_widget_get_first_child(w->overlay); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (g_strcmp0(gtk_widget_get_name(c), "split-menu") == 0) return c;
    }
    return NULL;
}

/* Button k of the bar: 0 collapse start, 1 default, 2 fit, 3-5 shares, 6 collapse end */
static GtkWidget* button(World* w, gint k) {
    GtkWidget* b = gtk_widget_get_first_child(bar_of(w));
    for (gint i = 0; i < k && b != NULL; i++) b = gtk_widget_get_next_sibling(b);
    return b;
}

/* The motion controller of the handle sends signal (enter, leave) */
static void pointer(World* w, const gchar* signal) {
    GListModel* ctrls = gtk_widget_observe_controllers(handle_of(w->paned));
    for (guint i = 0; i < g_list_model_get_n_items(ctrls); i++) {
        GObject* c = g_list_model_get_item(ctrls, i);
        if (GTK_IS_EVENT_CONTROLLER_MOTION(c)) {
            if (g_str_equal(signal, "leave")) {
                g_signal_emit_by_name(c, "leave");
            } else {
                g_signal_emit_by_name(c, signal, 1.0, 1.0);
            }
        }
        g_object_unref(c);
    }
    g_object_unref(ctrls);
}

static gint position(World* w) {
    return gtk_paned_get_position(GTK_PANED(w->paned));
}

static gint max_position(World* w) {
    gint max = 0;
    g_object_get(w->paned, "max-position", &max, NULL);
    return max;
}

static void test_bar(void) {
    if (no_display()) return;
    World* w = world(SPLIT_SIDE_START | SPLIT_SIDE_END, 120, -1);
    GtkWidget* bar = bar_of(w);
    g_assert_nonnull(bar);
    g_assert_false(gtk_widget_get_visible(bar));
    pointer(w, "enter");
    g_assert_true(gtk_widget_get_visible(bar));
    /* Along a vertical handle: a vertical bar, beside the line */
    g_assert_cmpint(gtk_orientable_get_orientation(GTK_ORIENTABLE(bar)), ==, GTK_ORIENTATION_VERTICAL);
    g_assert_cmpint(gtk_widget_get_margin_start(bar), >=, 200);
    g_assert_cmpint(gtk_widget_get_margin_top(bar), >, 0);
    g_assert_true(gtk_widget_get_visible(button(w, 0)));
    g_assert_true(gtk_widget_get_visible(button(w, 1))); /* a default width */
    g_assert_false(gtk_widget_get_visible(button(w, 2))); /* no fit */
    g_assert_true(gtk_widget_get_visible(button(w, 6)));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(button(w, 0)), ==, "Collapse the Left Side");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(button(w, 3)), ==, "Left Side a Third, Right Side Two Thirds");
    /* The double click gives the default width, not a half */
    g_assert_cmpstr(gtk_widget_get_tooltip_text(button(w, 4)), ==, "Split in Half");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(button(w, 1)), ==, "Default Width (Double-Click the Border)");
    split_menu_hide(w->menu);
    g_assert_false(gtk_widget_get_visible(bar));

    /* Side shares: a fifth, then a half */
    w->h.shares = SPLIT_SHARES_SIDE;
    pointer(w, "enter");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(button(w, 3)), ==, "Left Side a Fifth, Right Side Four Fifths");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(button(w, 4)), ==, "Split in Half");
    g_assert_false(gtk_widget_get_visible(button(w, 5)));
    split_menu_hide(w->menu);

    /* No bar where the hook says so */
    w->h.sides = -1;
    pointer(w, "enter");
    g_assert_false(gtk_widget_get_visible(bar));
    world_free(w);
}

static void test_shares(void) {
    if (no_display()) return;
    World* w = world(SPLIT_SIDE_START | SPLIT_SIDE_END, -1, -1);
    gint max = max_position(w);
    pointer(w, "enter");
    g_signal_emit_by_name(button(w, 3), "clicked");
    g_assert_false(gtk_widget_get_visible(bar_of(w))); /* hidden after a click */
    g_assert_cmpint(ABS(position(w) - max / 3), <=, 1);
    pointer(w, "enter");
    g_signal_emit_by_name(button(w, 5), "clicked");
    g_assert_cmpint(ABS(position(w) - max * 2 / 3), <=, 1);
    world_free(w);
}

static void test_collapse(void) {
    if (no_display()) return;
    World* w = world(SPLIT_SIDE_START | SPLIT_SIDE_END, -1, -1);
    gint before = position(w);
    pointer(w, "enter");
    g_signal_emit_by_name(button(w, 0), "clicked");
    g_assert_cmpint(position(w), ==, 0);
    spin(20);
    GtkWidget* handle = handle_of(w->paned);
    g_assert_true(gtk_widget_has_css_class(handle, "collapsed"));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(handle), ==, "Left Side Collapsed: Click to Expand");
    /* The same button expands back to the share before */
    pointer(w, "enter");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(button(w, 0)), ==, "Expand the Left Side");
    g_signal_emit_by_name(button(w, 0), "clicked");
    g_assert_cmpint(ABS(position(w) - before), <=, 1);
    g_assert_false(gtk_widget_has_css_class(handle, "collapsed"));
    g_assert_null(gtk_widget_get_tooltip_text(handle));
    /* The end side: collapsed at the far edge */
    pointer(w, "enter");
    g_signal_emit_by_name(button(w, 6), "clicked");
    g_assert_cmpint(position(w), ==, max_position(w));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(handle), ==, "Right Side Collapsed: Click to Expand");
    /* From one collapsed side to the other: the share kept is still the
     * one before the first collapse */
    pointer(w, "enter");
    g_signal_emit_by_name(button(w, 6), "clicked"); /* expand the end side */
    g_assert_cmpint(ABS(position(w) - before), <=, 1);
    pointer(w, "enter");
    g_signal_emit_by_name(button(w, 0), "clicked"); /* collapse the start */
    pointer(w, "enter");
    g_signal_emit_by_name(button(w, 6), "clicked"); /* then the end, from there */
    g_assert_cmpint(position(w), ==, max_position(w));
    pointer(w, "enter");
    g_signal_emit_by_name(button(w, 6), "clicked");
    g_assert_cmpint(ABS(position(w) - before), <=, 1);
    /* A hidden side: no border, no mark */
    gtk_widget_set_visible(gtk_paned_get_start_child(GTK_PANED(w->paned)), FALSE);
    g_assert_false(gtk_widget_has_css_class(handle, "collapsed"));
    world_free(w);
}

static void test_reset(void) {
    if (no_display()) return;
    World* w = world(0, 120, 200);
    split_menu_reset(w->menu, w->paned);
    g_assert_cmpint(position(w), ==, 120); /* the default width first */
    w->h.def = -1;
    split_menu_reset(w->menu, w->paned);
    g_assert_cmpint(position(w), ==, 200); /* then the fit */
    w->h.fit = -1;
    split_menu_reset(w->menu, w->paned);
    g_assert_cmpint(ABS(position(w) - max_position(w) / 2), <=, 1); /* then a half */
    /* An end side that may not shrink: a half of the room with it */
    GtkWidget* end = gtk_paned_get_end_child(GTK_PANED(w->paned));
    gtk_widget_set_size_request(end, 100, -1);
    gtk_paned_set_shrink_end_child(GTK_PANED(w->paned), FALSE);
    spin(50);
    split_menu_reset(w->menu, w->paned);
    g_assert_cmpint(ABS(position(w) - (max_position(w) + 100) / 2), <=, 1);
    /* Not on a paned, nor where the hook says no */
    g_string_truncate(w->h.calls, 0);
    split_menu_reset(w->menu, w->overlay);
    split_menu_reset(w->menu, NULL);
    split_menu_reset(NULL, w->paned);
    w->h.sides = -1;
    split_menu_reset(w->menu, w->paned);
    g_assert_cmpstr(w->h.calls->str, ==, "");
    world_free(w);
}

static void test_hide_timer(void) {
    if (no_display()) return;
    World* w = world(SPLIT_SIDE_START, -1, -1);
    pointer(w, "enter");
    GtkWidget* bar = bar_of(w);
    g_assert_true(gtk_widget_get_visible(bar));
    g_assert_false(gtk_widget_get_visible(button(w, 6))); /* the end side may not collapse */
    pointer(w, "leave");
    spin(500);
    g_assert_true(gtk_widget_get_visible(bar)); /* a second first */
    pointer(w, "enter"); /* back: the timer dropped */
    pointer(w, "leave");
    spin(700);
    g_assert_true(gtk_widget_get_visible(bar));
    spin(500);
    g_assert_false(gtk_widget_get_visible(bar));
    world_free(w);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/split_menu/bar", test_bar);
    g_test_add_func("/split_menu/shares", test_shares);
    g_test_add_func("/split_menu/collapse", test_collapse);
    g_test_add_func("/split_menu/reset", test_reset);
    g_test_add_func("/split_menu/hide_timer", test_hide_timer);
    return g_test_run();
}
