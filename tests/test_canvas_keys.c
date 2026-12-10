/* Unit tests of canvas_keys (rust/lookin/src/canvas/canvas_keys.rs): the
 * zoom keys; on the page or a selected block: the tool letters and Esc,
 * Space held to move the view, the arrows (Shift: further), Delete (a
 * point of a line), Return, Esc, Tab, Ctrl+A / C / X / D / V / G / ] / [ /
 * Shift+K / Enter / Z / Y, keypad Enter, Ctrl+Alt left alone, the
 * shortcuts of blocks with the page focused, V, the
 * letters with another widget focused; while
 * typing: Esc and Tab (not with Ctrl or Alt), the format keys (the format
 * bar showing them), undo left to the text or the cell, Ctrl+V of blocks
 * left to the text, of a picture alone taken; Esc in a cell. Keys emitted on the page's key controller. Needs
 * a display: skipped without one. */
#include "display_test.h"

#include "canvas/canvas_keys.h"
#include "canvas/canvas_viewport.h"
#include "canvas_page_test.h"

static GtkEventController* controller(PageTest* t) {
    GListModel* list = gtk_widget_observe_controllers(t->page->root);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) {
            g_assert_null(found);
            found = GTK_EVENT_CONTROLLER(c);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    g_assert_nonnull(found);
    g_assert_cmpint(gtk_event_controller_get_propagation_phase(found), ==, GTK_PHASE_CAPTURE);
    return found;
}

static gboolean key(PageTest* t, guint keyval, GdkModifierType state) {
    gboolean ret = FALSE;
    g_signal_emit_by_name(controller(t), "key-pressed", keyval, 0, state, &ret);
    page_test_run(30);
    return ret;
}

static void release(PageTest* t, guint keyval) {
    g_signal_emit_by_name(controller(t), "key-released", keyval, 0, 0);
}

static CanvasItem* item(PageTest* t, guint i) {
    CanvasItem* items[32];
    guint n = page_test_items(t, items, 32);
    g_assert_cmpuint(i, <, n);
    return items[i];
}

static guint n_items(PageTest* t) {
    CanvasItem* items[32];
    return page_test_items(t, items, 32);
}

static GtkWidget* focus(PageTest* t) {
    return gtk_root_get_focus(GTK_ROOT(t->win));
}

static const gchar* cursor_name(GtkWidget* w) {
    GdkCursor* c = gtk_widget_get_cursor(w);
    return c != NULL ? gdk_cursor_get_name(c) : NULL;
}

/* A rectangle, an ellipse, a text box, a line of three points */
static void open_page(PageTest* t) {
    CanvasDoc* doc = canvas_doc_new();
    canvas_doc_add_shape(doc, 100, 100, 80, 60, CANVAS_SHAPE_RECT);
    canvas_doc_add_shape(doc, 300, 100, 60, 60, CANVAS_SHAPE_ELLIPSE);
    canvas_doc_add_text(doc, 100, 300, 200, "Hello");
    CanvasBlock* line = canvas_doc_add_shape(doc, 400, 300, 100, 100, CANVAS_SHAPE_LINE);
    static const CanvasPoint PTS[] = {{10, 10}, {50, 80}, {90, 20}};
    g_array_append_vals(line->points, PTS, 3);
    page_test_open(t, doc);
}

static void test_zoom_step(void) {
    const GdkModifierType CTRL = GDK_CONTROL_MASK, SHIFT = GDK_SHIFT_MASK, ALT = GDK_ALT_MASK;
    g_assert_cmpint(canvas_keys_zoom_step(GDK_KEY_equal, CTRL), ==, 1);
    g_assert_cmpint(canvas_keys_zoom_step(GDK_KEY_plus, CTRL | SHIFT), ==, 1);
    g_assert_cmpint(canvas_keys_zoom_step(GDK_KEY_KP_Add, CTRL), ==, 1);
    g_assert_cmpint(canvas_keys_zoom_step(GDK_KEY_minus, CTRL), ==, -1);
    g_assert_cmpint(canvas_keys_zoom_step(GDK_KEY_KP_Subtract, CTRL), ==, -1);
    g_assert_cmpint(canvas_keys_zoom_step(GDK_KEY_minus, CTRL | SHIFT), ==, G_MININT);
    g_assert_cmpint(canvas_keys_zoom_step(GDK_KEY_0, CTRL), ==, 0);
    g_assert_cmpint(canvas_keys_zoom_step(GDK_KEY_KP_0, CTRL), ==, 0);
    g_assert_cmpint(canvas_keys_zoom_step(GDK_KEY_0, CTRL | SHIFT), ==, G_MININT);
    g_assert_cmpint(canvas_keys_zoom_step(GDK_KEY_equal, 0), ==, G_MININT);
    g_assert_cmpint(canvas_keys_zoom_step(GDK_KEY_equal, CTRL | ALT), ==, G_MININT);
    g_assert_cmpint(canvas_keys_zoom_step(GDK_KEY_equal, ALT), ==, G_MININT);
    g_assert_cmpint(canvas_keys_zoom_step(GDK_KEY_equal, CTRL | GDK_SUPER_MASK), ==, 1);
    g_assert_cmpint(canvas_keys_zoom_step(GDK_KEY_1, CTRL), ==, G_MININT);
}

static void test_page_keys(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    canvas_page_selection_clear(p);
    gtk_widget_grab_focus(p->surface);
    /* Tool letters, Esc back to Select */
    g_assert_true(key(&t, GDK_KEY_r, 0));
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_RECT);
    g_assert_true(key(&t, GDK_KEY_E, GDK_SHIFT_MASK));
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_ERASER);
    g_assert_false(key(&t, GDK_KEY_r, GDK_ALT_MASK));
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_ERASER);
    g_assert_true(key(&t, GDK_KEY_Escape, 0));
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_SELECT);
    g_assert_false(key(&t, GDK_KEY_Escape, 0));
    g_assert_false(key(&t, GDK_KEY_q, 0));
    /* Zoom */
    g_assert_true(key(&t, GDK_KEY_equal, GDK_CONTROL_MASK));
    g_assert_cmpfloat(canvas_viewport_get_scale(p->viewport), >, 1.0);
    g_assert_true(key(&t, GDK_KEY_0, GDK_CONTROL_MASK));
    g_assert_cmpfloat_with_epsilon(canvas_viewport_get_scale(p->viewport), 1.0, 1e-9);
    g_assert_true(key(&t, GDK_KEY_minus, GDK_CONTROL_MASK));
    g_assert_cmpfloat(canvas_viewport_get_scale(p->viewport), <, 1.0);
    key(&t, GDK_KEY_0, GDK_CONTROL_MASK);
    /* Space held: the view moves with a drag (grab cursor), until released */
    GtkWidget* view = p->surface; /* the cursor shows on the page */
    const gchar* before = cursor_name(view);
    g_assert_true(key(&t, GDK_KEY_space, 0));
    g_assert_cmpstr(cursor_name(view), ==, "grab");
    release(&t, GDK_KEY_a);
    g_assert_cmpstr(cursor_name(view), ==, "grab");
    release(&t, GDK_KEY_space);
    g_assert_cmpstr(cursor_name(view), ==, before);
    g_assert_false(key(&t, GDK_KEY_space, GDK_SHIFT_MASK));
    /* Ctrl+A: every block */
    g_assert_true(key(&t, GDK_KEY_a, GDK_CONTROL_MASK));
    GPtrArray* sel = canvas_page_selected(p);
    g_assert_cmpuint(sel->len, ==, 4);
    g_ptr_array_unref(sel);
    g_assert_false(key(&t, GDK_KEY_a, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    /* Ctrl+Enter: a new text box */
    canvas_page_selection_clear(p);
    canvas_page_deselect(p);
    gtk_widget_grab_focus(p->surface);
    g_assert_true(key(&t, GDK_KEY_Return, GDK_CONTROL_MASK));
    g_assert_cmpuint(n_items(&t), ==, 5);
    g_assert_cmpint(item(&t, 4)->kind, ==, CANVAS_BLOCK_TEXT);
    /* Ctrl+Z: undone on the page; Ctrl+Shift+Z and Ctrl+Y: redone */
    gtk_widget_grab_focus(p->surface);
    g_assert_true(key(&t, GDK_KEY_z, GDK_CONTROL_MASK));
    g_assert_cmpuint(n_items(&t), ==, 4);
    g_assert_true(key(&t, GDK_KEY_Z, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    g_assert_cmpuint(n_items(&t), ==, 5);
    gtk_widget_grab_focus(p->surface);
    key(&t, GDK_KEY_z, GDK_CONTROL_MASK);
    g_assert_cmpuint(n_items(&t), ==, 4);
    g_assert_true(key(&t, GDK_KEY_y, GDK_CONTROL_MASK));
    g_assert_cmpuint(n_items(&t), ==, 5);
    g_assert_false(key(&t, GDK_KEY_Y, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    g_assert_false(key(&t, GDK_KEY_z, GDK_CONTROL_MASK | GDK_ALT_MASK));
    /* No note: no key */
    gchar* dir = p->dir;
    p->dir = NULL;
    gtk_widget_grab_focus(p->surface);
    g_assert_false(key(&t, GDK_KEY_r, 0));
    g_assert_false(key(&t, GDK_KEY_equal, GDK_CONTROL_MASK));
    p->dir = dir;
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_SELECT);
    page_test_close(&t);
}

static void test_block_keys(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    CanvasItem* rect = item(&t, 0);
    canvas_item_select(rect);
    g_assert_true(focus(&t) == rect->frame);
    /* The arrows: 8, Shift: 40 */
    g_assert_true(key(&t, GDK_KEY_Right, 0));
    g_assert_cmpint(rect->x, ==, 108);
    g_assert_true(key(&t, GDK_KEY_Down, GDK_SHIFT_MASK));
    g_assert_cmpint(rect->y, ==, 140);
    g_assert_true(key(&t, GDK_KEY_Left, GDK_SHIFT_MASK));
    g_assert_cmpint(rect->x, ==, 68);
    g_assert_true(key(&t, GDK_KEY_Up, 0));
    g_assert_cmpint(rect->y, ==, 132);
    g_assert_false(key(&t, GDK_KEY_Up, GDK_ALT_MASK));
    g_assert_cmpint(rect->y, ==, 132);
    /* A tool letter on a block too */
    g_assert_true(key(&t, GDK_KEY_o, 0));
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_ELLIPSE);
    key(&t, GDK_KEY_Escape, 0);
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_SELECT);
    /* Tab: the next block, Shift+Tab back */
    canvas_item_select(rect);
    g_assert_true(key(&t, GDK_KEY_Tab, 0));
    g_assert_true(focus(&t) == item(&t, 1)->frame);
    g_assert_true(key(&t, GDK_KEY_ISO_Left_Tab, GDK_SHIFT_MASK));
    g_assert_true(focus(&t) == rect->frame);
    /* Esc: deselected */
    g_assert_true(key(&t, GDK_KEY_Escape, 0));
    g_assert_false(canvas_page_is_selected(p, rect));
    /* Ctrl+D: a copy; Ctrl+C then Ctrl+V: pasted; Ctrl+X: cut */
    canvas_item_select(rect);
    g_assert_true(key(&t, GDK_KEY_d, GDK_CONTROL_MASK));
    g_assert_cmpuint(n_items(&t), ==, 5);
    g_assert_cmpint(item(&t, 4)->x, ==, 68 + 16);
    g_assert_true(key(&t, GDK_KEY_c, GDK_CONTROL_MASK));
    g_assert_true(key(&t, GDK_KEY_v, GDK_CONTROL_MASK));
    page_test_run(200);
    g_assert_cmpuint(n_items(&t), ==, 6);
    g_assert_true(key(&t, GDK_KEY_x, GDK_CONTROL_MASK));
    g_assert_cmpuint(n_items(&t), ==, 5);
    /* Ctrl+G: grouped; Ctrl+Shift+G: ungrouped */
    canvas_item_select(rect);
    canvas_page_select_toggle(p, item(&t, 1));
    canvas_item_select(rect);
    g_assert_true(key(&t, GDK_KEY_g, GDK_CONTROL_MASK));
    g_assert_cmpint(rect->group, >, 0);
    g_assert_cmpint(item(&t, 1)->group, ==, rect->group);
    g_assert_true(key(&t, GDK_KEY_G, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    g_assert_cmpint(rect->group, ==, 0);
    /* Ctrl+Shift+K: locked, again: unlocked */
    canvas_item_select(rect);
    g_assert_true(key(&t, GDK_KEY_K, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    g_assert_true(rect->locked);
    g_assert_true(key(&t, GDK_KEY_k, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    g_assert_false(rect->locked);
    g_assert_false(key(&t, GDK_KEY_k, GDK_CONTROL_MASK));
    /* Ctrl+] one step up, Ctrl+Shift+] to the front, Ctrl+[ back */
    canvas_page_selection_clear(p);
    canvas_item_select(rect);
    g_assert_true(key(&t, GDK_KEY_bracketright, GDK_CONTROL_MASK));
    g_assert_true(item(&t, 1) == rect);
    g_assert_true(key(&t, GDK_KEY_braceright, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    g_assert_true(item(&t, n_items(&t) - 1) == rect);
    g_assert_true(key(&t, GDK_KEY_bracketleft, GDK_CONTROL_MASK));
    g_assert_true(item(&t, n_items(&t) - 2) == rect);
    g_assert_true(key(&t, GDK_KEY_braceleft, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    g_assert_true(item(&t, 0) == rect);
    /* Delete: removed */
    canvas_item_select(rect);
    guint n = n_items(&t);
    g_assert_true(key(&t, GDK_KEY_Delete, 0));
    g_assert_cmpuint(n_items(&t), ==, n - 1);
    /* Delete on a line with its middle point active: that point */
    CanvasItem* line = NULL;
    for (guint i = 0; i < n_items(&t); i++) {
        if (item(&t, i)->shape_type == CANVAS_SHAPE_LINE && item(&t, i)->kind == CANVAS_BLOCK_SHAPE) line = item(&t, i);
    }
    g_assert_nonnull(line);
    canvas_item_select(line);
    line->active_point = 1;
    g_assert_true(key(&t, GDK_KEY_BackSpace, 0));
    g_assert_cmpuint(line->points->len, ==, 2);
    g_assert_cmpuint(n_items(&t), ==, n - 1);
    /* Its end active: the line goes */
    line->active_point = 0;
    g_assert_true(key(&t, GDK_KEY_KP_Delete, 0));
    g_assert_cmpuint(n_items(&t), ==, n - 2);
    /* Return: edits the block (the text box typed in) */
    CanvasItem* text = NULL;
    for (guint i = 0; i < n_items(&t); i++) {
        if (item(&t, i)->kind == CANVAS_BLOCK_TEXT) text = item(&t, i);
    }
    canvas_item_select(text);
    g_assert_true(key(&t, GDK_KEY_Return, 0));
    g_assert_true(focus(&t) == text->content);
    page_test_close(&t);
}

static void test_typing(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    CanvasItem* text = item(&t, 2);
    canvas_item_edit(text);
    g_assert_true(focus(&t) == text->content);
    /* Letters, Space, Ctrl+A, Ctrl+Z are the text's */
    g_assert_false(key(&t, GDK_KEY_r, 0));
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_SELECT);
    g_assert_false(key(&t, GDK_KEY_space, 0));
    g_assert_false(key(&t, GDK_KEY_a, GDK_CONTROL_MASK));
    g_assert_false(key(&t, GDK_KEY_z, GDK_CONTROL_MASK));
    g_assert_false(key(&t, GDK_KEY_Delete, 0));
    g_assert_cmpuint(n_items(&t), ==, 4);
    /* Ctrl+B with no selection: bold pending */
    g_assert_true(key(&t, GDK_KEY_b, GDK_CONTROL_MASK));
    g_assert_cmpuint(text->pending, !=, 0);
    /* Tab: the next block; back to the text, Esc selects it */
    g_assert_true(key(&t, GDK_KEY_Tab, 0));
    g_assert_true(focus(&t) == item(&t, 3)->frame);
    canvas_item_edit(text);
    g_assert_true(key(&t, GDK_KEY_ISO_Left_Tab, GDK_SHIFT_MASK));
    g_assert_true(focus(&t) == item(&t, 1)->frame);
    canvas_item_edit(text);
    g_assert_true(key(&t, GDK_KEY_Escape, 0));
    g_assert_true(focus(&t) == text->frame);
    /* Ctrl+V with a picture and text in the clipboard while typing: the
     * text's paste; on the block: a picture */
    GdkClipboard* clip = gtk_widget_get_clipboard(p->root);
    GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 12, 9);
    gdk_pixbuf_fill(pb, 0x123456ff);
    GdkTexture* tex = gdk_texture_new_for_pixbuf(pb);
    GdkContentProvider* both[2] = {gdk_content_provider_new_typed(GDK_TYPE_TEXTURE, tex),
                                   gdk_content_provider_new_typed(G_TYPE_STRING, "text")};
    GdkContentProvider* u = gdk_content_provider_new_union(both, 2);
    gdk_clipboard_set_content(clip, u);
    g_object_unref(u);
    canvas_item_edit(text);
    g_assert_false(key(&t, GDK_KEY_v, GDK_CONTROL_MASK));
    page_test_run(200);
    g_assert_cmpuint(n_items(&t), ==, 4);
    canvas_item_select(text);
    g_assert_true(key(&t, GDK_KEY_V, GDK_CONTROL_MASK));
    page_test_run(300);
    g_assert_cmpuint(n_items(&t), ==, 5);
    CanvasItem* pic = item(&t, 4);
    g_assert_cmpint(pic->kind, ==, CANVAS_BLOCK_IMAGE);
    /* Below the text box it was on */
    g_assert_cmpint(pic->x, ==, 100);
    g_assert_cmpint(pic->y, >, 300 + 24);
    /* At the pointer when it is over the page */
    p->pointer_in = TRUE;
    p->pointer_x = 33.5;
    p->pointer_y = 44.5;
    gtk_widget_grab_focus(p->surface);
    g_assert_true(key(&t, GDK_KEY_v, GDK_CONTROL_MASK));
    page_test_run(300);
    g_assert_cmpuint(n_items(&t), ==, 6);
    g_assert_cmpint(item(&t, 5)->x, ==, 33);
    g_assert_cmpint(item(&t, 5)->y, ==, 44);
    /* Nothing to paste: not taken */
    gdk_clipboard_set_content(clip, NULL);
    g_assert_false(key(&t, GDK_KEY_v, GDK_CONTROL_MASK));
    g_object_unref(tex);
    g_object_unref(pb);
    page_test_close(&t);
}

/* Buttons shown as pressed under w (the format bar's styles) */
static guint n_pressed(GtkWidget* w) {
    guint n = GTK_IS_BUTTON(w) && (gtk_widget_get_state_flags(w) & GTK_STATE_FLAG_CHECKED) != 0;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) n += n_pressed(c);
    return n;
}

static GtkWidget* first_text(GtkWidget* w) {
    if (GTK_IS_TEXT(w)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = first_text(c);
        if (f != NULL) return f;
    }
    return NULL;
}

static void test_more(void) {
    if (no_display()) return;
    PageTest t;
    CanvasDoc* doc = canvas_doc_new();
    canvas_doc_add_shape(doc, 100, 100, 80, 60, CANVAS_SHAPE_RECT);
    canvas_doc_add_shape(doc, 300, 100, 60, 60, CANVAS_SHAPE_ELLIPSE);
    canvas_doc_add_text(doc, 100, 300, 200, "Hello");
    CanvasBlock* tb = canvas_doc_add_table(doc, 400, 300, 2, 2);
    canvas_table_set_cell(tb, 0, 0, "cell");
    page_test_open(&t, doc);
    CanvasPage* p = t.page;
    CanvasItem* rect = item(&t, 0);
    CanvasItem* text = item(&t, 2);
    CanvasItem* table = item(&t, 3);
    /* Keypad Enter on a block edits it too */
    canvas_item_select(text);
    g_assert_true(key(&t, GDK_KEY_KP_Enter, 0));
    g_assert_true(focus(&t) == text->content);
    /* Typing: Ctrl+Esc and Alt+Tab are not the block's */
    key(&t, GDK_KEY_Escape, GDK_CONTROL_MASK);
    g_assert_true(focus(&t) == text->content);
    key(&t, GDK_KEY_Tab, GDK_ALT_MASK);
    g_assert_true(focus(&t) == text->content);
    /* Ctrl+I: italic pending, pressed on the format bar */
    canvas_page_update_props(p);
    guint pressed = n_pressed(p->root);
    g_assert_true(key(&t, GDK_KEY_i, GDK_CONTROL_MASK));
    g_assert_cmpuint(n_pressed(p->root), ==, pressed + 1);
    /* Blocks in the clipboard, Ctrl+V while typing: the text's */
    canvas_page_selection_clear(p);
    canvas_item_select(rect);
    g_assert_true(key(&t, GDK_KEY_c, GDK_CONTROL_MASK));
    page_test_run(100);
    canvas_item_edit(text);
    g_assert_false(key(&t, GDK_KEY_v, GDK_CONTROL_MASK));
    page_test_run(200);
    g_assert_cmpuint(n_items(&t), ==, 4);
    /* A picture alone in the clipboard, Ctrl+V while typing: a picture */
    GdkClipboard* clip = gtk_widget_get_clipboard(p->root);
    GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 12, 9);
    gdk_pixbuf_fill(pb, 0x123456ff);
    GdkTexture* tex = gdk_texture_new_for_pixbuf(pb);
    gdk_clipboard_set_texture(clip, tex);
    g_object_unref(tex);
    g_object_unref(pb);
    canvas_item_edit(text);
    g_assert_true(key(&t, GDK_KEY_v, GDK_CONTROL_MASK));
    page_test_run(300);
    g_assert_cmpuint(n_items(&t), ==, 5);
    g_assert_cmpint(item(&t, 4)->kind, ==, CANVAS_BLOCK_IMAGE);
    /* Space on a block: the view moved by the pointer */
    canvas_item_select(rect);
    g_assert_true(key(&t, GDK_KEY_space, 0));
    g_assert_cmpstr(cursor_name(p->surface), ==, "grab");
    release(&t, GDK_KEY_space);
    /* Ctrl+Alt+A, Ctrl+Alt+D, Ctrl+Alt+Enter: not the page's */
    canvas_item_select(rect);
    g_assert_false(key(&t, GDK_KEY_a, GDK_CONTROL_MASK | GDK_ALT_MASK));
    g_assert_false(key(&t, GDK_KEY_d, GDK_CONTROL_MASK | GDK_ALT_MASK));
    g_assert_false(key(&t, GDK_KEY_Return, GDK_CONTROL_MASK | GDK_ALT_MASK));
    g_assert_cmpuint(n_items(&t), ==, 5);
    /* Ctrl+Alt+G on a block, Ctrl+Shift+K on the page: not taken */
    canvas_page_selection_clear(p);
    canvas_item_select(rect);
    canvas_page_select_toggle(p, item(&t, 1));
    canvas_item_select(rect);
    g_assert_false(key(&t, GDK_KEY_g, GDK_CONTROL_MASK | GDK_ALT_MASK));
    g_assert_cmpint(rect->group, ==, 0);
    gtk_widget_grab_focus(p->surface);
    g_assert_false(key(&t, GDK_KEY_K, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    g_assert_false(rect->locked);
    /* The page focused with a block selected: Ctrl+C / X / D are not
     * taken */
    canvas_page_selection_clear(p);
    canvas_page_select_toggle(p, rect);
    gtk_widget_grab_focus(p->surface);
    g_assert_true(canvas_page_is_selected(p, rect));
    g_assert_false(key(&t, GDK_KEY_d, GDK_CONTROL_MASK));
    g_assert_false(key(&t, GDK_KEY_x, GDK_CONTROL_MASK));
    g_assert_cmpuint(n_items(&t), ==, 5);
    /* Ctrl+keypad Enter: a text box, not at the pointer */
    p->pointer_in = TRUE;
    p->pointer_x = 33.5;
    p->pointer_y = 44.5;
    gtk_widget_grab_focus(p->surface);
    g_assert_true(key(&t, GDK_KEY_KP_Enter, GDK_CONTROL_MASK));
    g_assert_cmpuint(n_items(&t), ==, 6);
    g_assert_cmpint(item(&t, 5)->kind, ==, CANVAS_BLOCK_TEXT);
    g_assert_cmpint(item(&t, 5)->x, !=, 33);
    p->pointer_in = FALSE;
    /* V: back to Select; a letter with the zoom button focused: not taken */
    gtk_widget_grab_focus(p->surface);
    g_assert_true(key(&t, GDK_KEY_r, 0));
    g_assert_true(key(&t, GDK_KEY_v, 0));
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_SELECT);
    gtk_widget_grab_focus(p->zoom_button);
    g_assert_false(key(&t, GDK_KEY_r, 0));
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_SELECT);
    /* A table cell typed in: Ctrl+Z is the cell's, Shift+Esc too; Esc
     * selects the table */
    GtkWidget* cell = first_text(table->frame);
    g_assert_nonnull(cell);
    gtk_widget_grab_focus(cell);
    g_assert_true(focus(&t) == cell);
    g_assert_false(key(&t, GDK_KEY_z, GDK_CONTROL_MASK));
    g_assert_cmpuint(n_items(&t), ==, 6);
    g_assert_false(key(&t, GDK_KEY_Escape, GDK_SHIFT_MASK));
    g_assert_true(focus(&t) == cell);
    g_assert_true(key(&t, GDK_KEY_Escape, 0));
    g_assert_true(focus(&t) == table->frame);
    page_test_close(&t);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_keys/zoom_step", test_zoom_step);
    g_test_add_func("/canvas_keys/page", test_page_keys);
    g_test_add_func("/canvas_keys/block", test_block_keys);
    g_test_add_func("/canvas_keys/typing", test_typing);
    g_test_add_func("/canvas_keys/more", test_more);
    return g_test_run();
}
