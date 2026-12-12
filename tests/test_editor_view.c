/* Unit tests of editor_view (rust/lookin/src/editor/editor_view.rs): the
 * widgets editor_view_build() makes (scrolled text view with its margins,
 * minimap, window and status line by mode, the preferences of new tabs,
 * the mode hook, folding attached), the views of a split file (one active, the
 * others passive with their own cursor saved and given back),
 * editor_view_active() / _twin(), the focus taken, the key controller
 * (a key claimed by the mode, a stuck drag ended without a button down),
 * the cursor kept clear of the edges, the revalidation queued once, the
 * scroll watch (follow_cursor kept), editor_view_release() (the twin takes
 * the cursor back, marks and handlers gone, NULL and twice). The modes
 * (editor_modes, Rust) are real: their state and bars made, the status
 * refreshed on focus, the keys they take; code_intel_provides() says no
 * (folds from the built-in scan). Needs a display (GTK): skipped without
 * one. */
#include "editor/editor_view.h"
#include "code/code_intel.h"
#include "editor/editor_modes.h"
#include "editor/editor_modes_private.h"
#include "widgets/color_column.h"
#include "widgets/diff_gutter.h"
#include "display_test.h"
#include <math.h>
#ifdef HAVE_GSV
#include <gtksourceview/gtksource.h>
#endif


/* No language server: the folds come from the built-in scan */
gboolean __wrap_code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider);
gboolean __wrap_code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider) {
    (void)app;
    (void)tab;
    (void)when;
    (void)provider;
    return FALSE;
}

static GtkTextBuffer* buffer_new(const gchar* text) {
#ifdef HAVE_GSV
    GtkTextBuffer* b = GTK_TEXT_BUFFER(gtk_source_buffer_new(NULL));
#else
    GtkTextBuffer* b = gtk_text_buffer_new(NULL);
#endif
    gtk_text_buffer_set_text(b, text, -1);
    return b;
}

static EditorTab* tab_new(AppData* app, const gchar* name, EditorMode mode, GtkTextBuffer* b) {
    EditorTab* t = g_new0(EditorTab, 1);
    t->app = app;
    t->name = g_strdup(name);
    t->mode = mode;
    editor_view_build(app, t, b);
    g_object_ref_sink(t->container);
    app->editors = g_list_append(app->editors, t);
    return t;
}

static void tab_free(AppData* app, EditorTab* t) {
    app->editors = g_list_remove(app->editors, t);
    editor_view_release(t);
    g_object_unref(t->container);
    editor_modes_free_tab(t);
    g_free(t->name);
    g_free(t);
}

static void wait_ms(guint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
}

static gint offset_of(GtkTextBuffer* b, GtkTextMark* m) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(b, &it, m);
    return gtk_text_iter_get_offset(&it);
}

static void select_offsets(GtkTextBuffer* b, gint ins, gint bound) {
    GtkTextIter a, e;
    gtk_text_buffer_get_iter_at_offset(b, &a, ins);
    gtk_text_buffer_get_iter_at_offset(b, &e, bound);
    gtk_text_buffer_select_range(b, &a, &e);
}

static const gchar* status_text(EditorTab* t) {
    return gtk_label_get_text(GTK_LABEL(g_object_get_data(G_OBJECT(t->status_bar), "label")));
}

static GtkEventController* controller(GtkWidget* view, GType type, GtkPropagationPhase phase) {
    GListModel* ctl = gtk_widget_observe_controllers(view);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(ctl) && found == NULL; i++) {
        GtkEventController* c = g_list_model_get_item(ctl, i);
        if (G_TYPE_CHECK_INSTANCE_TYPE(c, type) && gtk_event_controller_get_propagation_phase(c) == phase) found = c;
        g_object_unref(c);
    }
    g_object_unref(ctl);
    return found;
}

/* ------------------------------------------------------------------------- */

static void test_build(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    GtkTextBuffer* b = buffer_new("one\ntwo\n");
    EditorTab* t = tab_new(app, "a.c", EDITOR_MODE_NOTEPAD, b);
    /* The modes' state made, their bars in the container */
    g_assert_nonnull(t->mode_state);
    g_assert_true(gtk_widget_get_parent(t->mode_state->np_box) == t->container);
    g_assert_true(gtk_widget_get_visible(t->mode_state->np_box));
    g_assert_nonnull(g_object_get_data(G_OBJECT(b), "editor-fold")); /* folding attached */
    g_assert_true(t->buffer == b);
    g_assert_true(gtk_text_view_get_buffer(GTK_TEXT_VIEW(t->view)) == b);
#ifdef HAVE_GSV
    g_assert_true(GTK_SOURCE_IS_VIEW(t->view));
#endif
    g_assert_true(gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(t->scroll)) == t->view);
    g_assert_true(gtk_text_view_get_editable(GTK_TEXT_VIEW(t->view)));
    g_assert_cmpint(gtk_text_view_get_left_margin(GTK_TEXT_VIEW(t->view)), ==, PREVIEW_TEXT_PADDING_X);
    g_assert_cmpint(gtk_text_view_get_right_margin(GTK_TEXT_VIEW(t->view)), ==,
                    PREVIEW_TEXT_PADDING_X + TEXT_SCROLLBAR_CLEARANCE);
    g_assert_cmpint(gtk_text_view_get_top_margin(GTK_TEXT_VIEW(t->view)), ==, PREVIEW_TEXT_PADDING_Y);
    g_assert_cmpint(gtk_text_view_get_bottom_margin(GTK_TEXT_VIEW(t->view)), ==,
                    PREVIEW_TEXT_PADDING_Y + TEXT_SCROLLBAR_CLEARANCE);
    g_assert_true(gtk_widget_has_css_class(t->view, "monospace"));
    g_assert_cmpint(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(t->view)), ==, GTK_WRAP_NONE);
    g_assert_false(diff_gutter_get_line_numbers(t->view));
    g_assert_cmpint(color_column_get(t->view), ==, 0);
    g_assert_nonnull(t->minimap);
    g_assert_true(gtk_widget_is_ancestor(t->view, t->window));
    g_assert_true(gtk_widget_is_ancestor(t->minimap, t->window));
    g_assert_true(gtk_widget_is_ancestor(t->window, t->container));
    g_assert_true(gtk_widget_get_parent(t->status_bar) == t->container);
    g_assert_true(gtk_widget_has_css_class(t->status_bar, "editor-statusbar"));
    g_assert_cmpstr(status_text(t), ==, "Notepad mode");
    /* Its own cursor marks, the first view active */
    g_assert_nonnull(t->view_insert);
    g_assert_false(t->view_passive);
    g_assert_true(editor_view_active(t) == t);
    g_assert_null(editor_view_twin(app, t));
    g_assert_nonnull(controller(t->view, GTK_TYPE_EVENT_CONTROLLER_KEY, GTK_PHASE_CAPTURE));
    g_assert_nonnull(controller(t->view, GTK_TYPE_EVENT_CONTROLLER_LEGACY, GTK_PHASE_CAPTURE));
    /* A new view watched from the start (not following the cursor) */
    g_assert_nonnull(g_object_get_data(G_OBJECT(t->view), "editor-scroll-watch"));

    /* Each mode's status line; preferences of new tabs */
    app->settings.wrap = TRUE;
    app->settings.line_numbers = TRUE;
    app->settings.color_column = 81;
    EditorTab* vim = tab_new(app, "b.c", EDITOR_MODE_VIM, buffer_new(""));
    g_assert_cmpstr(status_text(vim), ==, "VIM -- NORMAL --");
    g_assert_cmpint(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(vim->view)), ==, GTK_WRAP_WORD_CHAR);
    g_assert_true(diff_gutter_get_line_numbers(vim->view));
    g_assert_cmpint(color_column_get(vim->view), ==, 81);
    EditorTab* emacs = tab_new(app, "c.c", EDITOR_MODE_EMACS, buffer_new(""));
    g_assert_cmpstr(status_text(emacs), ==, "Emacs mode");
    EditorTab* org = tab_new(app, "d.org", EDITOR_MODE_NOTEPAD, buffer_new(""));
    g_assert_true(g_str_has_prefix(status_text(org), "Org-mode (Emacs keys)"));
    EditorTab* org2 = tab_new(app, "e.txt", EDITOR_MODE_ORGMODE, buffer_new(""));
    g_assert_true(g_str_has_prefix(status_text(org2), "Org-mode (Emacs keys)"));
    EditorTab* list[] = {vim, emacs, org, org2};
    for (gsize i = 0; i < G_N_ELEMENTS(list); i++) {
        GtkTextBuffer* own = list[i]->buffer;
        tab_free(app, list[i]);
        g_object_unref(own);
    }
    tab_free(app, t);
    g_object_unref(b);
    g_free(app);
}

static void test_split(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    GtkTextBuffer* b = buffer_new("0123456789\nabcdefghij\n");
    EditorTab* a = tab_new(app, "a", EDITOR_MODE_NOTEPAD, b);
    select_offsets(b, 3, 5);
    EditorTab* c = tab_new(app, "c", EDITOR_MODE_NOTEPAD, b);
    /* The second view is passive until focused, its marks at the cursor */
    g_assert_true(c->view_passive);
    g_assert_false(a->view_passive);
    g_assert_cmpint(offset_of(b, c->view_insert), ==, 3);
    g_assert_cmpint(offset_of(b, c->view_bound), ==, 5);
    g_assert_true(editor_view_active(c) == a);
    g_assert_true(editor_view_twin(app, a) == c);
    g_assert_true(editor_view_twin(app, c) == a);
    g_assert_null(editor_view_twin(NULL, a));
    g_assert_null(editor_view_twin(app, NULL));
    g_assert_null(editor_view_active(NULL));
    /* No view with the cursor recorded: the tab itself */
    g_object_set_data(G_OBJECT(b), "editor-active-view", NULL);
    g_assert_true(editor_view_active(c) == c);
    g_object_set_data(G_OBJECT(b), "editor-active-view", a);

    /* c moves its own cursor while a has it; activated, it gets its own */
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(b, &it, 14);
    gtk_text_buffer_move_mark(b, c->view_insert, &it);
    gtk_text_buffer_move_mark(b, c->view_bound, &it);
    select_offsets(b, 7, 2);
    editor_view_activate(c);
    g_assert_true(a->view_passive);
    g_assert_false(c->view_passive);
    g_assert_true(editor_view_active(a) == c);
    g_assert_cmpint(offset_of(b, a->view_insert), ==, 7);
    g_assert_cmpint(offset_of(b, a->view_bound), ==, 2);
    g_assert_cmpint(offset_of(b, gtk_text_buffer_get_insert(b)), ==, 14);
    g_assert_cmpint(offset_of(b, gtk_text_buffer_get_selection_bound(b)), ==, 14);
    /* Again: nothing moves (its own marks kept as they were) */
    select_offsets(b, 1, 1);
    editor_view_activate(c);
    g_assert_cmpint(offset_of(b, a->view_insert), ==, 7);
    g_assert_cmpint(offset_of(b, c->view_insert), ==, 14);
    g_assert_false(c->view_passive);
    g_assert_cmpint(offset_of(b, gtk_text_buffer_get_insert(b)), ==, 1);
    /* Back to a: its selection again */
    editor_view_activate(a);
    g_assert_cmpint(offset_of(b, gtk_text_buffer_get_insert(b)), ==, 7);
    g_assert_cmpint(offset_of(b, gtk_text_buffer_get_selection_bound(b)), ==, 2);
    g_assert_cmpint(offset_of(b, c->view_insert), ==, 1);
    g_assert_true(c->view_passive);
    editor_view_activate(NULL);

    /* The focus taken: activated, last focused, status updated */
    GtkLabel* info = GTK_LABEL(c->mode_state->np_info_label);
    gtk_label_set_text(info, "-");
    /* (each focus controller of the view: the modes add theirs) */
    GListModel* ctl = gtk_widget_observe_controllers(c->view);
    guint focus_ctls = 0;
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GtkEventController* f = g_list_model_get_item(ctl, i);
        if (GTK_IS_EVENT_CONTROLLER_FOCUS(f) && gtk_event_controller_get_propagation_phase(f) == GTK_PHASE_BUBBLE) {
            g_signal_emit_by_name(f, "enter");
            focus_ctls++;
        }
        g_object_unref(f);
    }
    g_object_unref(ctl);
    g_assert_cmpuint(focus_ctls, >=, 1);
    g_assert_true(editor_view_active(a) == c);
    g_assert_true(app->last_focused_editor == c);
    g_assert_cmpstr(gtk_label_get_text(info), !=, "-"); /* the status refreshed */
    g_assert_cmpint(offset_of(b, gtk_text_buffer_get_insert(b)), ==, 1);

    /* c closed while active: a takes its cursor back */
    gtk_label_set_text(info, "-");
    app->editors = g_list_remove(app->editors, c);
    editor_view_release(c);
    g_assert_cmpstr(gtk_label_get_text(info), ==, "-");
    g_assert_true(editor_view_active(a) == a);
    g_assert_false(a->view_passive);
    g_assert_cmpint(offset_of(b, gtk_text_buffer_get_insert(b)), ==, 7);
    g_assert_cmpint(offset_of(b, gtk_text_buffer_get_selection_bound(b)), ==, 2);
    g_assert_null(c->view_insert);
    g_assert_null(c->view_bound);
    /* Released, it cannot take the cursor */
    editor_view_activate(c);
    g_assert_true(editor_view_active(a) == a);
    g_assert_false(a->view_passive);
    /* Twice: nothing more */
    editor_view_release(c);
    editor_view_release(NULL);
    g_object_unref(c->container);
    editor_modes_free_tab(c);
    g_free(c->name);
    g_free(c);

    /* The last view closed: no view left with the cursor */
    tab_free(app, a);
    g_assert_null(g_object_get_data(G_OBJECT(b), "editor-active-view"));
    g_object_unref(b);
    g_free(app);
}

static void test_handlers_released(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    GtkTextBuffer* b = buffer_new("text\n");
    EditorTab* a = tab_new(app, "a", EDITOR_MODE_NOTEPAD, b);
    EditorTab* c = tab_new(app, "c", EDITOR_MODE_NOTEPAD, b);
    GtkWidget* view = c->view;
    /* mark-set and changed among those on the view (the gutter, minimap...) */
    guint on_view = g_signal_handlers_block_matched(b, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, view);
    g_assert_cmpuint(on_view, >=, 2);
    g_signal_handlers_unblock_matched(b, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, view);
    guint on_a = g_signal_handlers_block_matched(b, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, a->view);
    g_assert_cmpuint(on_a, ==, on_view);
    g_signal_handlers_unblock_matched(b, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, a->view);
    app->editors = g_list_remove(app->editors, c);
    editor_view_release(c);
    g_assert_cmpuint(g_signal_handlers_block_matched(b, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, view), ==, 0);
    g_assert_cmpuint(g_signal_handlers_block_matched(b, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, c), ==, 0);
    /* a's are still there */
    g_assert_cmpuint(g_signal_handlers_block_matched(b, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, a->view), ==, on_a);
    g_signal_handlers_unblock_matched(b, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, a->view);
    g_object_unref(c->container);
    editor_modes_free_tab(c);
    g_free(c->name);
    g_free(c);
    tab_free(app, a);
    g_object_unref(b);
    g_free(app);
}

static void test_keys(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    GtkTextBuffer* b = buffer_new("text\n");
    EditorTab* t = tab_new(app, "k", EDITOR_MODE_NOTEPAD, b);
    GtkEventController* keys = controller(t->view, GTK_TYPE_EVENT_CONTROLLER_KEY, GTK_PHASE_CAPTURE);
    gboolean handled = FALSE;
    /* Ctrl+F taken by Notepad (its find bar), Down not */
    GtkWidget* find = t->mode_state->np_find_bar;
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_f, 0, GDK_CONTROL_MASK, &handled);
    g_assert_true(handled);
    g_assert_true(gtk_widget_get_visible(find));
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Down, 0, 0, &handled);
    g_assert_false(handled);
    gtk_widget_set_visible(find, FALSE);
    /* A key with no button down ends a press left behind; held, kept */
    g_object_set_data(G_OBJECT(t->view), "editor-pointer-down", GINT_TO_POINTER(1));
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Down, 0, GDK_BUTTON1_MASK, &handled);
    g_assert_nonnull(g_object_get_data(G_OBJECT(t->view), "editor-pointer-down"));
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Down, 0, GDK_BUTTON3_MASK, &handled);
    g_assert_nonnull(g_object_get_data(G_OBJECT(t->view), "editor-pointer-down"));
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Down, 0, GDK_CONTROL_MASK, &handled);
    g_assert_null(g_object_get_data(G_OBJECT(t->view), "editor-pointer-down"));
    /* A tab without app: the mode is not asked */
    t->app = NULL;
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_f, 0, GDK_CONTROL_MASK, &handled);
    g_assert_false(handled);
    g_assert_false(gtk_widget_get_visible(find));
    t->app = app;
    tab_free(app, t);
    g_object_unref(b);
    g_free(app);
}

/* The cursor's place in buffer coordinates at offset k of line */
static GdkRectangle cursor_at(EditorTab* t, gint line, gint k) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line_offset(t->buffer, &it, line, k);
    GdkRectangle c;
    gtk_text_view_get_cursor_locations(GTK_TEXT_VIEW(t->view), &it, &c, NULL);
    return c;
}

static void place(EditorTab* t, gint line, gint k) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line_offset(t->buffer, &it, line, k);
    gtk_text_buffer_place_cursor(t->buffer, &it);
    wait_ms(300);
}

static gdouble value(EditorTab* t, gboolean vertical) {
    GtkScrollable* s = GTK_SCROLLABLE(t->view);
    return gtk_adjustment_get_value(vertical ? gtk_scrollable_get_vadjustment(s) : gtk_scrollable_get_hadjustment(s));
}

static void set_value(EditorTab* t, gboolean vertical, gdouble v) {
    GtkScrollable* s = GTK_SCROLLABLE(t->view);
    gtk_adjustment_set_value(vertical ? gtk_scrollable_get_vadjustment(s) : gtk_scrollable_get_hadjustment(s), v);
    wait_ms(100);
}

#define LONG_LINE 30

static void test_cursor_clear(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    GString* text = g_string_new(NULL);
    for (gint i = 0; i < 60; i++) {
        g_string_append_printf(text, "line %d", i);
        if (i == LONG_LINE) {
            for (gint k = 0; k < 40; k++) g_string_append(text, " long long long");
        }
        g_string_append_c(text, '\n');
    }
    GtkTextBuffer* b = buffer_new(text->str);
    g_string_free(text, TRUE);
    EditorTab* t = tab_new(app, "long", EDITOR_MODE_NOTEPAD, b);
    EditorTab* p = tab_new(app, "passive", EDITOR_MODE_NOTEPAD, b); /* a split: passive */
    /* (the modes' bars hidden: their labels, refreshed as the cursor moves,
     * would change the width of the views) */
    gtk_widget_set_visible(t->mode_state->np_box, FALSE);
    gtk_widget_set_visible(p->mode_state->np_box, FALSE);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_widget_set_size_request(t->container, 400, 300);
    gtk_widget_set_size_request(p->container, 400, 300);
    gtk_box_append(GTK_BOX(box), t->container);
    gtk_box_append(GTK_BOX(box), p->container);
    GtkWidget* win = display_test_window(box);
    wait_ms(300);
    GtkAdjustment* h = gtk_scrollable_get_hadjustment(GTK_SCROLLABLE(t->view));
    const gint pad_right = PREVIEW_TEXT_PADDING_X + TEXT_SCROLLBAR_CLEARANCE;
    gdouble hp = gtk_adjustment_get_page_size(h);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(b, &it, LONG_LINE);
    gint len = gtk_text_iter_get_chars_in_line(&it) - 1;

    /* The end of the long line: its right side clear of the scrollbar,
     * within the adjustment's range */
    place(t, LONG_LINE, len);
    GdkRectangle c = cursor_at(t, LONG_LINE, len);
    gdouble hv = value(t, FALSE);
    gdouble max = gtk_adjustment_get_upper(h) - hp;
    g_assert_cmpfloat(hv, >, 0);
    g_assert_cmpfloat(hv, <=, max);
    g_assert_cmpfloat(hv, ==, MIN(max, c.x + MAX(c.width, 2) + pad_right - hp));
    /* The passive view stays where it is */
    g_assert_cmpfloat(value(p, FALSE), ==, 0);
    /* Typed there: the same */
    gtk_text_buffer_insert_at_cursor(b, " more", -1);
    wait_ms(300);
    g_assert_cmpfloat(value(p, FALSE), ==, 0);
    g_assert_cmpfloat(value(t, FALSE), >, 0);

    /* Back to the line start: the line start shown with its padding */
    place(t, LONG_LINE + 1, 0);
    g_assert_cmpfloat(value(t, FALSE), ==, gtk_adjustment_get_lower(h));

    /* A place that fits in the page, but not with its padding: scrolled by
     * the difference */
    gint fit = -1;
    for (gint k = 0; k < len && fit < 0; k++) {
        GdkRectangle r = cursor_at(t, LONG_LINE, k);
        gint right = r.x + MAX(r.width, 2);
        if (right <= hp && right + pad_right > hp) fit = k;
    }
    g_assert_cmpint(fit, >=, 0);
    place(t, LONG_LINE, fit);
    c = cursor_at(t, LONG_LINE, fit);
    g_assert_cmpfloat(value(t, FALSE), ==, c.x + MAX(c.width, 2) + pad_right - hp);

    /* Left of the page (scrolled to the line end): its left padding kept */
    place(t, LONG_LINE, len);
    hv = value(t, FALSE);
    gint left = -1;
    for (gint k = len; k > 0 && left < 0; k--) {
        GdkRectangle r = cursor_at(t, LONG_LINE, k);
        if (r.x < hv - 50 && r.x > hp) left = k;
    }
    g_assert_cmpint(left, >, 0);
    place(t, LONG_LINE, left);
    c = cursor_at(t, LONG_LINE, left);
    g_assert_cmpfloat(value(t, FALSE), ==, c.x - PREVIEW_TEXT_PADDING_X);

    /* Below and above the page: the padding kept under and over it */
    set_value(t, TRUE, 0);
    place(t, 59, 0);
    c = cursor_at(t, 59, 0);
    GtkAdjustment* v = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(t->view));
    gdouble vmax = gtk_adjustment_get_upper(v) - gtk_adjustment_get_page_size(v);
    g_assert_cmpfloat(value(t, TRUE), ==,
                      MIN(vmax, c.y + c.height + PREVIEW_TEXT_PADDING_Y + TEXT_SCROLLBAR_CLEARANCE -
                                    gtk_adjustment_get_page_size(v)));
    place(t, 20, 0);
    c = cursor_at(t, 20, 0);
    g_assert_cmpfloat(value(t, TRUE), ==, c.y - PREVIEW_TEXT_PADDING_Y);

    /* Placed with the mouse (a button down): the view left where it is */
    set_value(t, FALSE, 0);
    g_object_set_data(G_OBJECT(t->view), "editor-pointer-down", GINT_TO_POINTER(1));
    place(t, LONG_LINE, len);
    g_assert_cmpfloat(value(t, FALSE), ==, 0);
    g_object_set_data(G_OBJECT(t->view), "editor-pointer-down", NULL);
    gtk_window_destroy(GTK_WINDOW(win));
    tab_free(app, p);
    tab_free(app, t);
    g_object_unref(b);
    g_free(app);
}

static void count_value_changed(GtkAdjustment* adj, gpointer data) {
    (void)adj;
    (*(gint*)data)++;
}

static void test_revalidate(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    GtkTextBuffer* b = buffer_new("a\nb\n");
    EditorTab* t = tab_new(app, "r", EDITOR_MODE_NOTEPAD, b);
    GtkWidget* win = display_test_window(t->container);
    wait_ms(100);
    GtkAdjustment* v = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(t->view));
    gint changed = 0;
    gulong id = g_signal_connect(v, "value-changed", G_CALLBACK(count_value_changed), &changed);
    /* Queued once however many times asked */
    editor_view_queue_revalidate(t->view);
    editor_view_queue_revalidate(t->view);
    g_assert_nonnull(g_object_get_data(G_OBJECT(t->view), "editor-revalidate"));
    wait_ms(100);
    g_assert_cmpint(changed, ==, 1);
    g_assert_null(g_object_get_data(G_OBJECT(t->view), "editor-revalidate"));
    /* Asked again later: again */
    editor_view_queue_revalidate(t->view);
    wait_ms(100);
    g_assert_cmpint(changed, ==, 2);
    /* An edit queues one */
    gtk_text_buffer_insert_at_cursor(b, "x", -1);
    g_assert_nonnull(g_object_get_data(G_OBJECT(t->view), "editor-revalidate"));
    wait_ms(100);
    g_assert_cmpint(changed, >=, 3);
    g_assert_null(g_object_get_data(G_OBJECT(t->view), "editor-revalidate"));
    g_signal_handler_disconnect(v, id);
    gtk_window_destroy(GTK_WINDOW(win));
    tab_free(app, t);
    g_object_unref(b);
    g_free(app);
}

typedef struct {
    guint frames;
    gboolean follow_cursor;
} ScrollWatch;

static void wait_watch_ended(EditorTab* t) {
    gint64 end = g_get_monotonic_time() + 8 * G_USEC_PER_SEC;
    while (g_object_get_data(G_OBJECT(t->view), "editor-scroll-watch") != NULL && g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, FALSE);
    }
    g_assert_null(g_object_get_data(G_OBJECT(t->view), "editor-scroll-watch"));
}

/* The view scrolled to y while its adjustment says 0 (GtkTextView lost
 * track of it) */
static void desync(EditorTab* t, gdouble y) {
    GtkAdjustment* v = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(t->view));
    set_value(t, TRUE, y);
    g_signal_handlers_block_matched(v, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, t->view);
    gtk_adjustment_set_value(v, 0);
    g_signal_handlers_unblock_matched(v, G_SIGNAL_MATCH_DATA, 0, 0, NULL, NULL, t->view);
    GdkRectangle r;
    gtk_text_view_get_visible_rect(GTK_TEXT_VIEW(t->view), &r);
    g_assert_cmpint(r.y, >, 100);
}

/* Where the cursor's line is in the page, 0 to 1 */
static gdouble cursor_in_page(EditorTab* t) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(t->buffer, &it, gtk_text_buffer_get_insert(t->buffer));
    gint y = 0, h = 0;
    gtk_text_view_get_line_yrange(GTK_TEXT_VIEW(t->view), &it, &y, &h);
    GdkRectangle r;
    gtk_text_view_get_visible_rect(GTK_TEXT_VIEW(t->view), &r);
    return (gdouble)(y - r.y) / r.height;
}

static void test_watch_scroll(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    GString* text = g_string_new(NULL);
    for (gint i = 0; i < 300; i++) g_string_append_printf(text, "line %d\n", i);
    GtkTextBuffer* b = buffer_new(text->str);
    g_string_free(text, TRUE);
    EditorTab* t = tab_new(app, "w", EDITOR_MODE_NOTEPAD, b);
    ScrollWatch* w = g_object_get_data(G_OBJECT(t->view), "editor-scroll-watch");
    g_assert_nonnull(w);
    g_assert_false(w->follow_cursor);
    /* Following the cursor, kept when asked again without */
    w->frames = 7;
    editor_view_watch_scroll(t, TRUE);
    g_assert_true(g_object_get_data(G_OBJECT(t->view), "editor-scroll-watch") == w);
    g_assert_cmpuint(w->frames, ==, 0);
    g_assert_true(w->follow_cursor);
    editor_view_watch_scroll(t, FALSE);
    g_assert_true(w->follow_cursor);
    editor_view_watch_scroll(NULL, TRUE);
    /* No view: nothing */
    GtkWidget* view = t->view;
    t->view = NULL;
    editor_view_watch_scroll(t, FALSE);
    t->view = view;

    /* Shown: watched for its first 60 frames, then left */
    gtk_widget_set_size_request(t->container, 300, 300);
    GtkWidget* win = display_test_window(t->container);
    gint frames = 0;
    gtk_widget_add_tick_callback(t->view, display_test_tick, &frames, NULL);
    wait_watch_ended(t);
    g_assert_cmpint(frames, >=, 55);

    /* Lost track of: put back on the cursor (at the top: the view back at
     * the start) */
    place(t, 0, 0);
    desync(t, 1500);
    editor_view_watch_scroll(t, FALSE);
    w = g_object_get_data(G_OBJECT(t->view), "editor-scroll-watch");
    g_assert_nonnull(w);
    g_assert_false(w->follow_cursor);
    wait_ms(300);
    GdkRectangle r;
    gtk_text_view_get_visible_rect(GTK_TEXT_VIEW(t->view), &r);
    g_assert_cmpint(r.y, <=, 0); /* (its top margin above) */
    wait_watch_ended(t);
    /* The cursor in the middle of the text: in the middle of the page, or
     * at a third when following the cursor */
    place(t, 150, 0);
    desync(t, 3000);
    editor_view_watch_scroll(t, FALSE);
    wait_ms(300);
    g_assert_cmpfloat(fabs(cursor_in_page(t) - 0.5), <, 0.08);
    wait_watch_ended(t);
    /* (a cursor at 0.4 of a page from the top: at the top unless aligned
     * at a third) */
    GdkRectangle page;
    gtk_text_view_get_visible_rect(GTK_TEXT_VIEW(t->view), &page);
    GtkTextIter it;
    gtk_text_view_get_line_at_y(GTK_TEXT_VIEW(t->view), &it, (gint)(0.4 * page.height), NULL);
    gtk_text_buffer_place_cursor(b, &it);
    wait_ms(300);
    desync(t, 3000);
    editor_view_watch_scroll(t, TRUE);
    wait_ms(300);
    g_assert_cmpfloat(fabs(cursor_in_page(t) - 0.3), <, 0.05);
    wait_watch_ended(t);

    /* Following the cursor: an off-screen cursor brought back; else not */
    place(t, 150, 0);
    set_value(t, TRUE, 0);
    editor_view_watch_scroll(t, FALSE);
    wait_ms(300);
    g_assert_cmpfloat(value(t, TRUE), ==, 0);
    editor_view_watch_scroll(t, TRUE);
    wait_ms(300);
    g_assert_cmpfloat(fabs(cursor_in_page(t) - 0.3), <, 0.08);
    gtk_window_destroy(GTK_WINDOW(win));
    tab_free(app, t);
    g_object_unref(b);
    g_free(app);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/editor_view/build", test_build);
    g_test_add_func("/editor_view/split", test_split);
    g_test_add_func("/editor_view/handlers_released", test_handlers_released);
    g_test_add_func("/editor_view/keys", test_keys);
    g_test_add_func("/editor_view/cursor_clear", test_cursor_clear);
    g_test_add_func("/editor_view/revalidate", test_revalidate);
    g_test_add_func("/editor_view/watch_scroll", test_watch_scroll);
    return g_test_run();
}
