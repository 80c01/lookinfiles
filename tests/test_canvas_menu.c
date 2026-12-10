/* Unit tests of canvas_menu (rust/lookin/src/canvas/canvas_menu.rs): the
 * right click on the page (claimed) opens a menu on the page root at that
 * place with Paste (sensitive when there is something to paste); Paste
 * pastes there (zoomed too); the menu goes once closed; nothing pasted on a
 * page closed at the click; no menu on a closed page or one with no note.
 * Needs a display: skipped without one. */
#include "display_test.h"

#include "canvas/canvas_menu.h"
#include "canvas/canvas_viewport.h"
#include "canvas_page_test.h"

/* The right click gesture of the surface */
/* The states set on gestures (GTK's gtk_gesture_set_state() wrapped): a
 * press made by hand has no sequence to set */
gboolean __real_gtk_gesture_set_state(GtkGesture* g, GtkEventSequenceState state);
static GtkGesture* state_gesture;
static gint state_set = -1;

gboolean __wrap_gtk_gesture_set_state(GtkGesture* g, GtkEventSequenceState state) {
    state_gesture = g;
    state_set = state;
    return __real_gtk_gesture_set_state(g, state);
}

static GtkGesture* right_click(PageTest* t) {
    GListModel* list = gtk_widget_observe_controllers(t->page->surface);
    GtkGesture* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == GDK_BUTTON_SECONDARY) {
            g_assert_null(found);
            found = GTK_GESTURE(c);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    g_assert_nonnull(found);
    return found;
}

static guint n_popovers(PageTest* t) {
    guint n = 0;
    for (GtkWidget* c = gtk_widget_get_first_child(t->page->root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) n++;
    }
    return n;
}

static GtkWidget* popover(PageTest* t) {
    for (GtkWidget* c = gtk_widget_get_first_child(t->page->root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) return c;
    }
    return NULL;
}

static GtkWidget* find_type(GtkWidget* w, GType type) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, type);
        if (f != NULL) return f;
    }
    return NULL;
}

static void press(PageTest* t, gdouble x, gdouble y) {
    /* A window with no focus at all makes GTK's popover warn when shown */
    if (gtk_root_get_focus(GTK_ROOT(t->win)) == NULL) gtk_widget_grab_focus(t->page->surface);
    g_assert_nonnull(gtk_root_get_focus(GTK_ROOT(t->win)));
    state_gesture = NULL;
    state_set = -1;
    g_signal_emit_by_name(right_click(t), "pressed", 1, x, y);
    page_test_run(50);
}

static void close_menu(PageTest* t) {
    GtkWidget* pop = popover(t);
    if (pop != NULL) gtk_popover_popdown(GTK_POPOVER(pop));
    page_test_run(100);
    g_assert_cmpuint(n_popovers(t), ==, 0);
}

static void test_menu(void) {
    if (no_display()) return;
    PageTest t;
    CanvasDoc* doc = canvas_doc_new();
    canvas_doc_add_shape(doc, 100, 100, 50, 50, CANVAS_SHAPE_RECT);
    page_test_open(&t, doc);
    /* GTK 4.14 under Xvfb (GitHub CI) lays this popover out on no monitor
     * and fails a GDK assertion; 4.18 does not */
    if (!page_test_has_monitor(&t) || gtk_get_minor_version() < 18) {
        g_test_skip("GTK older than 4.18, or the window is on no monitor");
        page_test_close(&t);
        return;
    }
    CanvasPage* p = t.page;
    GdkClipboard* clip = gtk_widget_get_clipboard(p->root);
    gdk_clipboard_set_content(clip, NULL);
    g_assert_cmpuint(n_popovers(&t), ==, 0);
    /* Nothing to paste: Paste greyed */
    press(&t, 200.6, 150.4);
    g_assert_cmpuint(n_popovers(&t), ==, 1);
    GtkWidget* pop = popover(&t);
    g_assert_true(gtk_widget_get_visible(pop));
    g_assert_false(gtk_popover_get_has_arrow(GTK_POPOVER(pop)));
    g_assert_cmpint(gtk_popover_get_position(GTK_POPOVER(pop)), ==, GTK_POS_BOTTOM);
    g_assert_cmpint(gtk_widget_get_halign(pop), ==, GTK_ALIGN_START);
    /* The press claimed */
    g_assert_true(state_gesture == right_click(&t));
    g_assert_cmpint(state_set, ==, GTK_EVENT_SEQUENCE_CLAIMED);
    /* A column of items */
    GtkWidget* column = gtk_popover_get_child(GTK_POPOVER(pop));
    g_assert_true(GTK_IS_BOX(column));
    g_assert_cmpint(gtk_orientable_get_orientation(GTK_ORIENTABLE(column)), ==, GTK_ORIENTATION_VERTICAL);
    g_assert_cmpint(gtk_box_get_spacing(GTK_BOX(column)), ==, 0);
    /* Pointing at the place, on the page root */
    graphene_point_t at = GRAPHENE_POINT_INIT(200.6f, 150.4f), on_root;
    g_assert_true(gtk_widget_compute_point(p->surface, p->root, &at, &on_root));
    GdkRectangle r;
    g_assert_true(gtk_popover_get_pointing_to(GTK_POPOVER(pop), &r));
    g_assert_cmpint(r.x, ==, (gint)on_root.x);
    g_assert_cmpint(r.y, ==, (gint)on_root.y);
    g_assert_cmpint(r.width, ==, 1);
    g_assert_cmpint(r.height, ==, 1);
    GtkWidget* btn = find_type(pop, GTK_TYPE_BUTTON);
    g_assert_nonnull(btn);
    g_assert_false(gtk_widget_get_sensitive(btn));
    g_assert_false(gtk_button_get_has_frame(GTK_BUTTON(btn)));
    GtkWidget* label = find_type(btn, GTK_TYPE_LABEL);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(label)), ==, "Paste");
    g_assert_true(gtk_widget_get_hexpand(label));
    g_assert_cmpfloat(gtk_label_get_xalign(GTK_LABEL(label)), ==, 0.0f);
    g_assert_cmpint(gtk_box_get_spacing(GTK_BOX(gtk_widget_get_parent(label))), ==, 24);
    GtkWidget* key = gtk_widget_get_next_sibling(label);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(key)), ==, "Ctrl+V");
    g_assert_true(gtk_widget_has_css_class(key, "dim-label"));
    /* Closed: taken off the page */
    close_menu(&t);
    /* Text to paste: Paste makes a text box at the place */
    gdk_clipboard_set_text(clip, "from the menu");
    press(&t, 300.9, 220.2);
    pop = popover(&t);
    btn = find_type(pop, GTK_TYPE_BUTTON);
    g_assert_true(gtk_widget_get_sensitive(btn));
    g_signal_emit_by_name(btn, "clicked");
    page_test_run(300);
    g_assert_cmpuint(n_popovers(&t), ==, 0);
    doc = page_test_doc(&t);
    g_assert_cmpuint(doc->blocks->len, ==, 2);
    CanvasBlock* b = g_ptr_array_index(doc->blocks, 1);
    g_assert_cmpint(b->kind, ==, CANVAS_BLOCK_TEXT);
    g_assert_cmpint(b->x, ==, 300);
    g_assert_cmpint(b->y, ==, 220);
    g_assert_cmpstr(b->text, ==, "from the menu");
    canvas_doc_free(doc);
    /* Zoomed: the place on the root follows the scale */
    canvas_viewport_zoom_step(p->viewport, 2);
    page_test_run(100);
    press(&t, 100, 80);
    pop = popover(&t);
    at = GRAPHENE_POINT_INIT(100, 80);
    g_assert_true(gtk_widget_compute_point(p->surface, p->root, &at, &on_root));
    g_assert_true(gtk_popover_get_pointing_to(GTK_POPOVER(pop), &r));
    g_assert_cmpint(r.x, ==, (gint)on_root.x);
    g_assert_cmpint(r.y, ==, (gint)on_root.y);
    /* Paste there: at the place on the page, not on the root */
    btn = find_type(pop, GTK_TYPE_BUTTON);
    g_signal_emit_by_name(btn, "clicked");
    page_test_run(300);
    doc = page_test_doc(&t);
    g_assert_cmpuint(doc->blocks->len, ==, 3);
    b = g_ptr_array_index(doc->blocks, 2);
    g_assert_cmpint(b->x, ==, 100);
    g_assert_cmpint(b->y, ==, 80);
    canvas_doc_free(doc);
    press(&t, 100, 80);
    pop = popover(&t);
    /* Paste on a page closed at the click (open again before the read):
     * nothing */
    btn = find_type(pop, GTK_TYPE_BUTTON);
    p->closed = TRUE;
    g_signal_emit_by_name(btn, "clicked");
    p->closed = FALSE;
    page_test_run(300);
    g_assert_cmpuint(n_popovers(&t), ==, 0);
    doc = page_test_doc(&t);
    g_assert_cmpuint(doc->blocks->len, ==, 3);
    canvas_doc_free(doc);
    /* A closed page, or one with no note: no menu */
    p->closed = TRUE;
    press(&t, 100, 100);
    p->closed = FALSE;
    g_assert_cmpuint(n_popovers(&t), ==, 0);
    g_assert_cmpint(state_set, ==, -1);
    gchar* dir = p->dir;
    p->dir = NULL;
    press(&t, 100, 100);
    p->dir = dir;
    g_assert_cmpuint(n_popovers(&t), ==, 0);
    page_test_close(&t);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_menu/menu", test_menu);
    return g_test_run();
}
