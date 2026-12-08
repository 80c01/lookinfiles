/* Unit tests of ipynb_fold (rust/lookin/src/jupyter/ipynb_fold.rs): folding
 * over a tab made by hand (ipynb_test_tab.h), the functions of ipynb_tab.c
 * wrapped (TEST_WRAP_test_ipynb_fold): sections under headings (folded and
 * unfolded by the arrow, the note, cycle_all, reveal; the current cell
 * moved to the heading; step over hidden cells), the code of a cell folded
 * to its first line (the focus going to the note and back), the outputs
 * folded under their head; the flags kept in the notebook, which is marked
 * changed. Needs a display: skipped without one. */
#include "display_test.h"
#include "ipynb_test_tab.h"

void __wrap_ipynb_tab_focus_cell(IpynbTab* t, guint index) {
    ipynb_test_log("focus(%u)", index);
    if (index < t->views->len) t->current = index;
}

void __wrap_ipynb_tab_track_focus(IpynbTab* t, GtkWidget* widget, guint index) {
    (void)t;
    ipynb_test_log("track(%s,%u)", G_OBJECT_TYPE_NAME(widget), index);
}

void __wrap_ipynb_tab_set_status(IpynbTab* t, const gchar* text, gboolean error) {
    (void)t;
    ipynb_test_log("status(%s,%d)", text, error);
}

static void assert_calls(const gchar* expected) {
    gchar* calls = ipynb_test_take_calls();
    g_assert_cmpstr(calls, ==, expected);
    g_free(calls);
}

static const gchar DOC[] =
    "{\"cells\": [{\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"# A\"]},"
    " {\"cell_type\": \"code\", \"execution_count\": 3, \"metadata\": {}, \"outputs\": [], \"source\": [\"\\n\", \"  \\n\", \"first\\n\", \"second\\n\", \"third\"]},"
    " {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"## B\"]},"
    " {\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [], \"source\": [\"one\"]},"
    " {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"# C\"]},"
    " {\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [], \"source\": []}],"
    " \"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 5}";

static GtkWidget* outputs_of[6];

/* The tab's cells built as the tab does: headings, code (2 outputs each) */
static IpynbTab* fold_tab(GtkWidget** win) {
    IpynbTab* t = ipynb_test_tab(DOC, win);
    for (guint i = 0; i < t->views->len; i++) {
        GtkWidget* view = g_ptr_array_index(t->views, i);
        GtkWidget* cell = gtk_widget_get_parent(view);
        GtkWidget* head = gtk_widget_get_first_child(cell);
        if (ipynb_doc_cell_type(t->doc, i) == IPYNB_CELL_MARKDOWN) {
            ipynb_fold_add_heading(t, i, view, head, cell);
        } else {
            ipynb_fold_add_source(t, i, view, head, cell);
            outputs_of[i] = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
            gtk_box_append(GTK_BOX(outputs_of[i]), gtk_label_new("out 1"));
            gtk_box_append(GTK_BOX(outputs_of[i]), gtk_label_new("out 2"));
            gtk_box_append(GTK_BOX(cell), ipynb_fold_outputs_wrap(t, i, view, outputs_of[i]));
            ipynb_fold_refresh_outputs(t, i, 2);
        }
    }
    ipynb_fold_apply(t);
    return t;
}

static void done(IpynbTab* t, GtkWidget* win) {
    if (t->save_source != 0) g_source_remove(t->save_source);
    t->save_source = 0;
    gtk_window_destroy(GTK_WINDOW(win));
}

static GtkWidget* cell_of(IpynbTab* t, guint i) {
    return gtk_widget_get_parent(g_ptr_array_index(t->views, i));
}

/* The first button of w (or w) with css_class */
static GtkWidget* find_class(GtkWidget* w, const gchar* css_class) {
    if (GTK_IS_BUTTON(w) && gtk_widget_has_css_class(w, css_class)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_class(c, css_class);
        if (f != NULL) return f;
    }
    return NULL;
}

static const gchar* arrow_icon(GtkWidget* arrow) {
    GtkWidget* image = GTK_IS_BUTTON(arrow) ? gtk_button_get_child(GTK_BUTTON(arrow)) : arrow;
    return gtk_image_get_icon_name(GTK_IMAGE(image));
}

/* Which cells show, as 0 / 1 */
static gchar* shown(IpynbTab* t) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < t->views->len; i++) g_string_append_c(s, gtk_widget_get_visible(cell_of(t, i)) ? '1' : '0');
    return g_string_free(s, FALSE);
}

static void assert_shown(IpynbTab* t, const gchar* expected) {
    gchar* got = shown(t);
    g_assert_cmpstr(got, ==, expected);
    g_free(got);
}

static void test_sections(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = fold_tab(&win);
    ipynb_test_take_calls();
    assert_shown(t, "111111");
    GtkWidget* arrow = find_class(gtk_widget_get_first_child(cell_of(t, 0)), "ipynb-fold");
    GtkWidget* note = find_class(cell_of(t, 0), "ipynb-fold-note");
    g_assert_true(gtk_widget_get_visible(arrow));
    g_assert_cmpstr(arrow_icon(arrow), ==, "pan-down-symbolic");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(arrow), ==, "Fold Section (Tab)");
    g_assert_false(gtk_widget_get_visible(note));
    /* Folded by its arrow: the section up to the next heading of its level,
     * the current cell in it moved to the heading */
    t->current = 2;
    g_signal_emit_by_name(arrow, "clicked");
    assert_calls("status(Modified,0) focus(0)");
    assert_shown(t, "100011");
    g_assert_true(ipynb_doc_cell_flag(t->doc, 0, IPYNB_FLAG_HEADING_COLLAPSED));
    g_assert_true(t->dirty);
    g_assert_cmpstr(arrow_icon(arrow), ==, "pan-end-symbolic");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(arrow), ==, "Unfold Section (Tab)");
    g_assert_true(gtk_widget_get_visible(note));
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(note)), ==, "3 cells hidden");
    /* Steps go over the hidden cells */
    g_assert_cmpuint(ipynb_fold_step(t, 0, 1), ==, 4);
    g_assert_cmpuint(ipynb_fold_step(t, 4, -1), ==, 0);
    g_assert_cmpuint(ipynb_fold_step(t, 5, 1), ==, 5);
    /* Unfolded by its note; a code cell has no section */
    g_signal_emit_by_name(note, "clicked");
    assert_calls("status(Modified,0)");
    assert_shown(t, "111111");
    ipynb_fold_toggle_section(t, 1);
    assert_calls("");
    /* A sub-section folded, then revealed by a cell in it */
    ipynb_fold_toggle_section(t, 2);
    assert_shown(t, "111011");
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(find_class(cell_of(t, 2), "ipynb-fold-note"))), ==, "1 cell hidden");
    ipynb_test_take_calls();
    g_assert_true(ipynb_fold_reveal(t, 3));
    assert_shown(t, "111111");
    g_assert_false(ipynb_fold_reveal(t, 3));
    g_assert_false(ipynb_fold_reveal(t, 9));
    /* Only the sections holding the cell unfolded */
    ipynb_fold_toggle_section(t, 2);
    ipynb_fold_toggle_section(t, 4);
    assert_shown(t, "111010");
    g_assert_true(ipynb_fold_reveal(t, 5));
    assert_shown(t, "111011");
    ipynb_fold_toggle_section(t, 2);
    assert_shown(t, "111111");
    /* Every heading folded, then every one unfolded */
    t->current = 3;
    ipynb_test_take_calls();
    ipynb_fold_cycle_all(t);
    assert_shown(t, "100010");
    assert_calls("status(Modified,0) status(Modified,0) status(Modified,0) focus(0)");
    ipynb_fold_cycle_all(t);
    assert_shown(t, "111111");
    g_assert_false(ipynb_doc_cell_flag(t->doc, 4, IPYNB_FLAG_HEADING_COLLAPSED));
    ipynb_test_take_calls();
    done(t, win);
}

static void test_source(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = fold_tab(&win);
    /* Each code note tracked for the focus */
    assert_calls("track(GtkButton,1) track(GtkButton,3) track(GtkButton,5)");
    GtkWidget* view = g_ptr_array_index(t->views, 1);
    GtkWidget* arrow = find_class(gtk_widget_get_first_child(cell_of(t, 1)), "ipynb-fold");
    GtkWidget* note = find_class(cell_of(t, 1), "ipynb-src-note");
    g_assert_cmpstr(arrow_icon(arrow), ==, "pan-down-symbolic");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(arrow), ==, "Hide Code");
    g_assert_false(gtk_widget_get_visible(note));
    g_assert_null(ipynb_fold_source_note(t, 1));
    /* Folded with the focus in the code: the focus goes to the note */
    ipynb_test_spin(50);
    gtk_widget_grab_focus(view);
    g_assert_true(gtk_widget_has_focus(view));
    g_signal_emit_by_name(arrow, "clicked");
    assert_calls("status(Modified,0)");
    g_assert_true(ipynb_doc_cell_flag(t->doc, 1, IPYNB_FLAG_SOURCE_HIDDEN));
    g_assert_false(gtk_widget_get_visible(view));
    g_assert_true(ipynb_fold_source_note(t, 1) == note);
    g_assert_true(gtk_widget_has_focus(note));
    g_assert_cmpstr(arrow_icon(arrow), ==, "pan-end-symbolic");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(arrow), ==, "Show Code");
    GtkWidget* row = gtk_button_get_child(GTK_BUTTON(note));
    GtkWidget* first = gtk_widget_get_first_child(row);
    GtkWidget* more = gtk_widget_get_next_sibling(first);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(first)), ==, "first");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(more)), ==, "… 2 more lines");
    /* One line, none */
    ipynb_doc_set_source(t->doc, 1, "\n  only\n\n");
    ipynb_fold_refresh_source(t, 1);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(first)), ==, "  only");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(more)), ==, "…");
    ipynb_doc_set_source(t->doc, 1, " \n");
    ipynb_fold_refresh_source(t, 1);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(first)), ==, "");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(more)), ==, "(empty)");
    /* Unfolded from the note: typing goes on in the code */
    g_signal_emit_by_name(note, "clicked");
    assert_calls("status(Modified,0)");
    g_assert_true(gtk_widget_get_visible(view));
    g_assert_false(gtk_widget_get_visible(note));
    g_assert_true(gtk_widget_has_focus(view));
    /* Folded by the notebook (as read): shown folded once refreshed */
    ipynb_doc_set_cell_flag(t->doc, 3, IPYNB_FLAG_SOURCE_HIDDEN, TRUE);
    ipynb_fold_refresh_source(t, 3);
    g_assert_nonnull(ipynb_fold_source_note(t, 3));
    g_assert_null(ipynb_fold_source_note(t, 0)); /* a heading */
    g_assert_null(ipynb_fold_source_note(t, 9));
    done(t, win);
}

static void test_outputs(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = fold_tab(&win);
    ipynb_test_take_calls();
    GtkWidget* area = gtk_widget_get_parent(outputs_of[1]);
    GtkWidget* head = find_class(area, "ipynb-out-head");
    g_assert_true(gtk_widget_has_css_class(area, "ipynb-outputs"));
    g_assert_true(gtk_widget_has_css_class(outputs_of[1], "ipynb-out-box"));
    g_assert_true(gtk_widget_get_visible(area));
    GtkWidget* row = gtk_button_get_child(GTK_BUTTON(head));
    GtkWidget* arrow = gtk_widget_get_first_child(row);
    GtkWidget* prompt = gtk_widget_get_next_sibling(arrow);
    GtkWidget* note = gtk_widget_get_next_sibling(prompt);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(prompt)), ==, "Out [3]:");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(head), ==, "Hide Outputs");
    g_assert_cmpstr(arrow_icon(arrow), ==, "pan-down-symbolic");
    g_assert_false(gtk_widget_get_visible(note));
    /* Folded by its head */
    g_signal_emit_by_name(head, "clicked");
    assert_calls("status(Modified,0)");
    g_assert_true(ipynb_doc_cell_flag(t->doc, 1, IPYNB_FLAG_OUTPUTS_HIDDEN));
    g_assert_false(gtk_widget_get_visible(outputs_of[1]));
    g_assert_true(gtk_widget_get_visible(note));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(note)), ==, "2 outputs hidden");
    g_assert_true(gtk_widget_has_css_class(head, "ipynb-folded"));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(head), ==, "Show Outputs");
    g_assert_cmpstr(arrow_icon(arrow), ==, "pan-end-symbolic");
    ipynb_fold_refresh_outputs(t, 1, 1);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(note)), ==, "1 output hidden");
    /* Unfolded: the count kept by the last refresh */
    g_signal_emit_by_name(head, "clicked");
    g_assert_true(gtk_widget_get_visible(outputs_of[1]));
    g_assert_false(gtk_widget_has_css_class(head, "ipynb-folded"));
    /* No outputs: no area; no execution count: Out: */
    ipynb_fold_refresh_outputs(t, 1, 0);
    g_assert_false(gtk_widget_get_visible(area));
    GtkWidget* prompt3 = gtk_widget_get_next_sibling(
        gtk_widget_get_first_child(gtk_button_get_child(GTK_BUTTON(find_class(gtk_widget_get_parent(outputs_of[3]), "ipynb-out-head")))));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(prompt3)), ==, "Out:");
    ipynb_doc_set_execution_count(t->doc, 3, 0);
    ipynb_fold_refresh_outputs(t, 3, 2);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(prompt3)), ==, "Out [0]:");
    ipynb_test_take_calls();
    done(t, win);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/ipynb_fold/sections", test_sections);
    g_test_add_func("/ipynb_fold/source", test_source);
    g_test_add_func("/ipynb_fold/outputs", test_outputs);
    return g_test_run();
}
