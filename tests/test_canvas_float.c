/* Unit tests of canvas_float (rust/lookin/src/canvas/canvas_float.rs): the
 * bar hidden until shown, placed above its block at its left, below it
 * when there is no room above, moved right of an obstacle in the way,
 * following the block as it moves, hidden when the block goes; its buttons
 * (class, no focus, translated tooltip, the callback) and separators.
 * Needs a display: skipped without one. */
#include "canvas/canvas_float.h"
#include "display_test.h"

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static gint clicked;

static void on_click(GtkButton* b, gpointer data) {
    (void)b;
    clicked += GPOINTER_TO_INT(data);
}

typedef struct {
    GtkWidget* win;
    GtkWidget* overlay;
    GtkWidget* page;
    GtkWidget* block;
    GtkWidget* obstacle;
    GtkWidget* box;
    CanvasFloat* f;
} Fixture;

static void setup(Fixture* x) {
    x->overlay = gtk_overlay_new();
    gtk_widget_set_size_request(x->overlay, 600, 400);
    x->page = gtk_fixed_new();
    gtk_overlay_set_child(GTK_OVERLAY(x->overlay), x->page);
    x->block = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_size_request(x->block, 120, 60);
    gtk_fixed_put(GTK_FIXED(x->page), x->block, 100, 200);
    x->obstacle = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_widget_set_size_request(x->obstacle, 150, 40);
    gtk_widget_set_halign(x->obstacle, GTK_ALIGN_START);
    gtk_widget_set_valign(x->obstacle, GTK_ALIGN_START);
    gtk_widget_set_visible(x->obstacle, FALSE);
    gtk_overlay_add_overlay(GTK_OVERLAY(x->overlay), x->obstacle);
    x->box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 1);
    gtk_widget_set_size_request(x->box, 100, 30);
    x->f = canvas_float_new(x->box);
    gtk_overlay_add_overlay(GTK_OVERLAY(x->overlay), x->box);
    x->win = display_test_window(x->overlay);
    spin(100);
}

static void teardown(Fixture* x) {
    canvas_float_show_for(x->f, NULL);
    gtk_window_destroy(GTK_WINDOW(x->win));
    spin(30);
    canvas_float_free(x->f);
}

static void test_new(void) {
    if (no_display()) return;
    GtkWidget* box = g_object_ref_sink(gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0));
    CanvasFloat* f = canvas_float_new(box);
    g_assert_true(gtk_widget_has_css_class(box, "canvas-float-bar"));
    g_assert_false(gtk_widget_get_visible(box));
    g_assert_cmpint(gtk_widget_get_halign(box), ==, GTK_ALIGN_START);
    g_assert_cmpint(gtk_widget_get_valign(box), ==, GTK_ALIGN_START);
    canvas_float_show_for(NULL, box);
    canvas_float_free(f);
    canvas_float_free(NULL);
    g_object_unref(box);
}

static void test_button(void) {
    if (no_display()) return;
    g_setenv("LANGUAGE", "C", TRUE);
    GtkWidget* bar = g_object_ref_sink(gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0));
    GtkWidget* child = gtk_label_new("x");
    GtkWidget* b = canvas_float_button(child, "Delete Row", G_CALLBACK(on_click), GINT_TO_POINTER(3));
    gtk_box_append(GTK_BOX(bar), b);
    canvas_float_add_separator(bar);
    g_assert_true(GTK_IS_BUTTON(b));
    g_assert_true(gtk_button_get_child(GTK_BUTTON(b)) == child);
    g_assert_true(gtk_widget_has_css_class(b, "canvas-fmt"));
    g_assert_false(gtk_widget_get_focusable(b));
    g_assert_false(gtk_widget_get_focus_on_click(b));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(b), ==, "Delete Row");
    GtkWidget* sep = gtk_widget_get_last_child(bar);
    g_assert_true(GTK_IS_SEPARATOR(sep));
    g_assert_true(gtk_widget_has_css_class(sep, "canvas-fmt-sep"));
    g_assert_cmpint(gtk_orientable_get_orientation(GTK_ORIENTABLE(sep)), ==, GTK_ORIENTATION_VERTICAL);
    clicked = 0;
    g_signal_emit_by_name(b, "clicked");
    g_assert_cmpint(clicked, ==, 3);
    g_object_unref(bar);
}

static void test_place(void) {
    if (no_display()) return;
    Fixture x;
    setup(&x);
    canvas_float_show_for(x.f, x.block);
    spin(100);
    g_assert_true(gtk_widget_get_visible(x.box));
    /* Above the block (200 - 30 - 6), at its left */
    g_assert_cmpint(gtk_widget_get_margin_start(x.box), ==, 100);
    g_assert_cmpint(gtk_widget_get_margin_top(x.box), ==, 164);
    /* It follows the block */
    gtk_fixed_move(GTK_FIXED(x.page), x.block, 300, 250);
    spin(150);
    g_assert_cmpint(gtk_widget_get_margin_start(x.box), ==, 300);
    g_assert_cmpint(gtk_widget_get_margin_top(x.box), ==, 214);
    /* No room above: below the block (10 + 60 + 6) */
    gtk_fixed_move(GTK_FIXED(x.page), x.block, 2, 10);
    spin(150);
    g_assert_cmpint(gtk_widget_get_margin_start(x.box), ==, 8);
    g_assert_cmpint(gtk_widget_get_margin_top(x.box), ==, 76);
    /* An obstacle too wide to pass on its right there: below it (70 + 40 + 6) */
    gtk_widget_set_size_request(x.obstacle, 560, 40);
    gtk_widget_set_margin_top(x.obstacle, 70);
    gtk_widget_set_visible(x.obstacle, TRUE);
    spin(150);
    g_assert_cmpint(gtk_widget_get_margin_start(x.box), ==, 8);
    g_assert_cmpint(gtk_widget_get_margin_top(x.box), ==, 116);
    gtk_widget_set_visible(x.obstacle, FALSE);
    gtk_widget_set_size_request(x.obstacle, 150, 40);
    /* An obstacle in the way above: moved right of it */
    gtk_fixed_move(GTK_FIXED(x.page), x.block, 20, 100);
    gtk_widget_set_margin_top(x.obstacle, 50);
    gtk_widget_set_visible(x.obstacle, TRUE);
    spin(150);
    g_assert_cmpint(gtk_widget_get_margin_top(x.box), ==, 64);
    g_assert_cmpint(gtk_widget_get_margin_start(x.box), ==, 156);
    /* The block goes: the bar hides */
    gtk_fixed_remove(GTK_FIXED(x.page), x.block);
    spin(150);
    g_assert_false(gtk_widget_get_visible(x.box));
    teardown(&x);
}

static void test_hide(void) {
    if (no_display()) return;
    Fixture x;
    setup(&x);
    canvas_float_show_for(x.f, x.block);
    spin(50);
    canvas_float_show_for(x.f, NULL);
    g_assert_false(gtk_widget_get_visible(x.box));
    gint m = gtk_widget_get_margin_top(x.box);
    gtk_fixed_move(GTK_FIXED(x.page), x.block, 300, 300);
    spin(100);
    g_assert_cmpint(gtk_widget_get_margin_top(x.box), ==, m);
    teardown(&x);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_float/new", test_new);
    g_test_add_func("/canvas_float/button", test_button);
    g_test_add_func("/canvas_float/place", test_place);
    g_test_add_func("/canvas_float/hide", test_hide);
    return g_test_run();
}
