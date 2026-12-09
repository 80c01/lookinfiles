/* Unit tests of code_kind_drop (rust/lookin/src/code/code_kind_drop.rs):
 * the rows (every kind, then the kinds in tagbar order), the mask of the
 * row chosen, the remembered row (kept, and ignored past the last row),
 * the counts shown in the rows without moving the choice or calling back,
 * Alt+K / Alt+Shift+K stepping over the kinds without matches, and the
 * keys it leaves alone. Needs a display: skipped without one. */
#include "code/code_kind_drop.h"
#include "display_test.h"

typedef struct {
    gint changed;
} Calls;

static void on_changed(gpointer data) {
    ((Calls*)data)->changed++;
}

static const gchar* row_text(CodeKindDrop* kd, guint row) {
    GListModel* m = gtk_drop_down_get_model(GTK_DROP_DOWN(code_kind_drop_widget(kd)));
    return gtk_string_list_get_string(GTK_STRING_LIST(m), row);
}

static guint selected(CodeKindDrop* kd) {
    return gtk_drop_down_get_selected(GTK_DROP_DOWN(code_kind_drop_widget(kd)));
}

static void test_rows(void) {
    if (no_display()) return;
    guint remembered = 3;
    Calls calls = {0};
    CodeKindDrop* kd = code_kind_drop_new(&remembered, on_changed, &calls);
    GtkWidget* w = g_object_ref_sink(code_kind_drop_widget(kd));
    GListModel* m = gtk_drop_down_get_model(GTK_DROP_DOWN(w));
    g_assert_cmpuint(g_list_model_get_n_items(m), ==, 13);
    g_assert_cmpstr(row_text(kd, 0), ==, "All kinds");
    g_assert_cmpstr(row_text(kd, 1), ==, "Functions");
    g_assert_cmpstr(row_text(kd, 12), ==, "Bibliography");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(w), ==, "Kind of symbol (Alt+K / Alt+Shift+K)");
    g_assert_false(gtk_widget_get_focus_on_click(w));
    /* Row 3: macros */
    g_assert_cmpuint(selected(kd), ==, 3);
    g_assert_cmpuint(code_kind_drop_kinds(kd), ==, CODE_SYM_KIND_BIT(CODE_SYM_MACRO));
    gtk_drop_down_set_selected(GTK_DROP_DOWN(w), 0);
    g_assert_cmpuint(code_kind_drop_kinds(kd), ==, CODE_SYM_KINDS_ALL);
    g_assert_cmpuint(remembered, ==, 0);
    g_assert_cmpint(calls.changed, ==, 1);
    gtk_drop_down_set_selected(GTK_DROP_DOWN(w), 12);
    g_assert_cmpuint(code_kind_drop_kinds(kd), ==, CODE_SYM_KIND_BIT(CODE_SYM_REFERENCE));
    g_assert_cmpuint(remembered, ==, 12);
    g_object_unref(w);

    /* Past the last row: every kind; no remembered row, no callback */
    remembered = 13;
    kd = code_kind_drop_new(&remembered, NULL, NULL);
    w = g_object_ref_sink(code_kind_drop_widget(kd));
    g_assert_cmpuint(selected(kd), ==, 0);
    g_object_unref(w);
    kd = code_kind_drop_new(NULL, NULL, NULL);
    w = g_object_ref_sink(code_kind_drop_widget(kd));
    gtk_drop_down_set_selected(GTK_DROP_DOWN(w), 2);
    g_assert_cmpuint(code_kind_drop_kinds(kd), ==, CODE_SYM_KIND_BIT(CODE_SYM_METHOD));
    g_object_unref(w);

    GtkWidget* hint = g_object_ref_sink(code_kind_drop_hint_new());
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(hint)), ==, "Alt+K / Alt+Shift+K: next / previous kind");
    g_assert_true(gtk_widget_has_css_class(hint, "dim-label"));
    g_assert_cmpfloat(gtk_label_get_xalign(GTK_LABEL(hint)), ==, 1.0f);
    g_object_unref(hint);
}

static void test_counts(void) {
    if (no_display()) return;
    guint remembered = 2;
    Calls calls = {0};
    CodeKindDrop* kd = code_kind_drop_new(&remembered, on_changed, &calls);
    GtkWidget* w = g_object_ref_sink(code_kind_drop_widget(kd));
    guint counts[CODE_SYM_N_KINDS] = {0};
    counts[CODE_SYM_FUNCTION] = 12;
    counts[CODE_SYM_MACRO] = 3;
    counts[CODE_SYM_FIELD] = 1;
    code_kind_drop_set_counts(kd, counts);
    g_assert_cmpstr(row_text(kd, 0), ==, "All kinds (16)");
    g_assert_cmpstr(row_text(kd, 1), ==, "Functions (12)");
    g_assert_cmpstr(row_text(kd, 2), ==, "Methods (0)");
    g_assert_cmpstr(row_text(kd, 8), ==, "Fields (1)");
    /* The choice kept, nobody told */
    g_assert_cmpuint(selected(kd), ==, 2);
    g_assert_cmpuint(remembered, ==, 2);
    g_assert_cmpint(calls.changed, ==, 0);
    g_object_unref(w);
}

static void test_keys(void) {
    if (no_display()) return;
    guint remembered = 0;
    Calls calls = {0};
    CodeKindDrop* kd = code_kind_drop_new(&remembered, on_changed, &calls);
    GtkWidget* w = g_object_ref_sink(code_kind_drop_widget(kd));
    /* Before any count, every row is a stop */
    g_assert_true(code_kind_drop_key(kd, GDK_KEY_k, GDK_ALT_MASK));
    g_assert_cmpuint(selected(kd), ==, 1);
    g_assert_true(code_kind_drop_key(kd, GDK_KEY_K, GDK_ALT_MASK | GDK_SHIFT_MASK));
    g_assert_cmpuint(selected(kd), ==, 0);
    g_assert_true(code_kind_drop_key(kd, GDK_KEY_K, GDK_ALT_MASK | GDK_SHIFT_MASK));
    g_assert_cmpuint(selected(kd), ==, 12);
    g_assert_cmpint(calls.changed, ==, 3);
    /* Counted: past the kinds without matches */
    guint counts[CODE_SYM_N_KINDS] = {0};
    counts[CODE_SYM_MACRO] = 2;
    counts[CODE_SYM_FIELD] = 5;
    code_kind_drop_set_counts(kd, counts);
    g_assert_true(code_kind_drop_key(kd, GDK_KEY_k, GDK_ALT_MASK));
    g_assert_cmpuint(selected(kd), ==, 0);
    g_assert_true(code_kind_drop_key(kd, GDK_KEY_k, GDK_ALT_MASK));
    g_assert_cmpuint(selected(kd), ==, 3);
    g_assert_true(code_kind_drop_key(kd, GDK_KEY_k, GDK_ALT_MASK));
    g_assert_cmpuint(selected(kd), ==, 8);
    g_assert_true(code_kind_drop_key(kd, GDK_KEY_k, GDK_ALT_MASK));
    g_assert_cmpuint(selected(kd), ==, 0);
    g_assert_true(code_kind_drop_key(kd, GDK_KEY_K, GDK_ALT_MASK | GDK_SHIFT_MASK));
    g_assert_cmpuint(selected(kd), ==, 8);
    g_assert_cmpuint(remembered, ==, 8);
    /* Not ours: without Alt, with Control, another letter */
    g_assert_false(code_kind_drop_key(kd, GDK_KEY_k, 0));
    g_assert_false(code_kind_drop_key(kd, GDK_KEY_k, GDK_ALT_MASK | GDK_CONTROL_MASK));
    g_assert_false(code_kind_drop_key(kd, GDK_KEY_j, GDK_ALT_MASK));
    g_assert_cmpuint(selected(kd), ==, 8);
    g_object_unref(w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/code_kind_drop/rows", test_rows);
    g_test_add_func("/code_kind_drop/counts", test_counts);
    g_test_add_func("/code_kind_drop/keys", test_keys);
    return g_test_run();
}
