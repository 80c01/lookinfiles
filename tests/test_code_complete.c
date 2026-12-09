/* Unit tests of code_complete (rust/lookin/src/code/code_complete.rs), with
 * the language server faked (code_intel_completion, code_intel_cancel and
 * code_intel_completion_triggers wrapped): without a server, Ctrl+Space
 * lists the buffer's identifiers with the prefix and Tab inserts the
 * chosen one; typing two word characters asks after the delay; the
 * server's items are ranked (prefix, then case-insensitive prefix, then
 * substring; sort text), the arrows and Ctrl+N/P wrap, the documentation
 * shows flattened, a text edit replaces its range (extended to the
 * cursor); a trigger character asks at once with it; Escape and a newline
 * hide; a stale answer is ignored; can_auto FALSE does not ask. Needs a
 * display: skipped without one. */
#include "code/code_complete.h"
#include "code/code_intel.h"
#include "code/lsp_protocol.h"
#include "display_test.h"

#include <string.h>

static GString* log_;
static gboolean completion_on;
static const gchar* triggers;
static gboolean auto_ok = TRUE;
static CodeIntelCompletionFunc pending_func;
static gpointer pending_data;
static gint64 next_id;

gint64 __wrap_code_intel_completion(AppData* app, EditorTab* tab, gint line, gint index, const gchar* trigger_char,
                                    CodeIntelCompletionFunc func, gpointer data);
gint64 __wrap_code_intel_completion(AppData* app, EditorTab* tab, gint line, gint index, const gchar* trigger_char,
                                    CodeIntelCompletionFunc func, gpointer data) {
    (void)app;
    (void)tab;
    g_string_append_printf(log_, "completion %d:%d %s;", line, index, trigger_char != NULL ? trigger_char : "-");
    if (!completion_on) return 0;
    pending_func = func;
    pending_data = data;
    return ++next_id;
}

void __wrap_code_intel_cancel(AppData* app, EditorTab* tab, gint64 req_id);
void __wrap_code_intel_cancel(AppData* app, EditorTab* tab, gint64 req_id) {
    (void)app;
    (void)tab;
    g_string_append_printf(log_, "cancel %" G_GINT64_FORMAT ";", req_id);
}

const gchar* __wrap_code_intel_completion_triggers(AppData* app, EditorTab* tab);
const gchar* __wrap_code_intel_completion_triggers(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
    return triggers;
}

static gboolean can_auto(EditorTab* tab) {
    (void)tab;
    return auto_ok;
}

typedef struct {
    AppData* app;
    EditorTab* tab;
    GtkWidget* win;
} World;

static void world_new(World* w, const gchar* text) {
    w->app = g_new0(AppData, 1);
    w->tab = g_new0(EditorTab, 1);
    w->tab->name = g_strdup("main.c");
    w->tab->path = g_strdup("/p/main.c");
    w->tab->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(w->tab->buffer, text, -1);
    GtkTextIter end;
    gtk_text_buffer_get_end_iter(w->tab->buffer, &end);
    gtk_text_buffer_place_cursor(w->tab->buffer, &end);
    w->tab->view = gtk_text_view_new_with_buffer(w->tab->buffer);
    g_object_ref_sink(w->tab->view);
    w->tab->container = gtk_overlay_new();
    gtk_overlay_set_child(GTK_OVERLAY(w->tab->container), w->tab->view);
    w->app->editors = g_list_append(NULL, w->tab);
    w->win = display_test_window(w->tab->container);
    gtk_widget_grab_focus(w->tab->view);
    /* Answers are shown only while the view has the focus: the window active */
    gint64 until = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    while (!gtk_widget_has_focus(w->tab->view) && g_get_monotonic_time() < until) {
        gtk_window_present(GTK_WINDOW(w->win));
        g_main_context_iteration(NULL, FALSE);
    }
    g_assert_true(gtk_widget_has_focus(w->tab->view));
    log_ = g_string_new(NULL);
    completion_on = FALSE;
    triggers = NULL;
    auto_ok = TRUE;
    pending_func = NULL;
    code_complete_attach(w->app, w->tab, can_auto);
}

static void world_free(World* w) {
    code_complete_detach(w->tab);
    gtk_window_destroy(GTK_WINDOW(w->win));
    g_list_free(w->app->editors);
    g_object_unref(w->tab->view);
    g_object_unref(w->tab->buffer);
    g_free(w->tab->path);
    g_free(w->tab->name);
    /* tab and app leak: the view's data may still point at them */
    g_string_free(log_, TRUE);
}

static void wait_ms(gint ms) {
    gint64 end = g_get_monotonic_time() + ms * 1000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
}

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (root == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_type(c, type);
        if (found != NULL) return found;
    }
    return NULL;
}

static GtkWidget* popover_of(World* w) {
    for (GtkWidget* c = gtk_widget_get_first_child(w->tab->container); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) return c;
    }
    return NULL;
}

static gboolean shown(World* w) {
    GtkWidget* p = popover_of(w);
    return p != NULL && gtk_widget_get_visible(p);
}

static GtkSingleSelection* model_of(World* w) {
    GtkWidget* list = find_type(popover_of(w), GTK_TYPE_LIST_VIEW);
    return GTK_SINGLE_SELECTION(gtk_list_view_get_model(GTK_LIST_VIEW(list)));
}

/* The labels of the rows shown, "a,b,c" (the rows' second label) */
static gchar* rows(World* w) {
    wait_ms(50);
    GString* s = g_string_new(NULL);
    GtkWidget* list = find_type(popover_of(w), GTK_TYPE_LIST_VIEW);
    for (GtkWidget* row = gtk_widget_get_first_child(list); row != NULL; row = gtk_widget_get_next_sibling(row)) {
        GtkWidget* box = gtk_widget_get_first_child(row);
        if (box == NULL || !GTK_IS_BOX(box)) continue;
        GtkWidget* kind = gtk_widget_get_first_child(box);
        GtkWidget* label = gtk_widget_get_next_sibling(kind);
        if (s->len > 0) g_string_append_c(s, ',');
        g_string_append_printf(s, "%s %s", gtk_label_get_text(GTK_LABEL(kind)), gtk_label_get_text(GTK_LABEL(label)));
    }
    return g_string_free(s, FALSE);
}

static gchar* text_of(World* w) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(w->tab->buffer, &a, &b);
    return gtk_text_buffer_get_text(w->tab->buffer, &a, &b, TRUE);
}

#define ASSERT_STR(expr, expected)                                                                                     \
    do {                                                                                                               \
        gchar* v_ = (expr);                                                                                            \
        g_assert_cmpstr(v_, ==, expected);                                                                             \
        g_free(v_);                                                                                                    \
    } while (0)

/* The prefix first, then the prefix in another case, then a substring, whatever their names */
static void test_rank(void) {
    if (no_display()) return;
    World w;
    world_new(&w, "int acount;\nint count;\nint Acorn;\nint Cobalt;\nco");
    code_complete_trigger(w.app, w.tab);
    ASSERT_STR(rows(&w), "var count,var Cobalt,var Acorn,var acount");
    world_free(&w);
}

static void test_fallback(void) {
    if (no_display()) return;
    World w;
    world_new(&w, "int counter;\nint count_all;\nint xcount;\nco");
    code_complete_trigger(w.app, w.tab);
    g_assert_cmpstr(log_->str, ==, "completion 3:2 -;");
    g_assert_true(shown(&w));
    ASSERT_STR(rows(&w), "var count_all,var counter,var xcount"); /* not "co" itself; "xcount" last */
    g_assert_true(code_complete_handle_key(w.tab, GDK_KEY_Down, 0));
    g_assert_true(code_complete_handle_key(w.tab, GDK_KEY_Down, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(model_of(&w)), ==, 2);
    g_assert_true(code_complete_handle_key(w.tab, GDK_KEY_Down, 0)); /* wraps */
    g_assert_cmpuint(gtk_single_selection_get_selected(model_of(&w)), ==, 0);
    g_assert_true(code_complete_handle_key(w.tab, GDK_KEY_p, GDK_CONTROL_MASK)); /* wraps */
    g_assert_cmpuint(gtk_single_selection_get_selected(model_of(&w)), ==, 2);
    g_assert_true(code_complete_handle_key(w.tab, GDK_KEY_Up, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(model_of(&w)), ==, 1);
    g_assert_false(code_complete_handle_key(w.tab, GDK_KEY_Return, GDK_CONTROL_MASK));
    g_assert_true(code_complete_handle_key(w.tab, GDK_KEY_Tab, 0));
    ASSERT_STR(text_of(&w), "int counter;\nint count_all;\nint xcount;\ncounter");
    g_assert_false(shown(&w));
    g_assert_false(code_complete_handle_key(w.tab, GDK_KEY_Tab, 0)); /* hidden: not consumed */

    /* Typing two word characters asks after the delay */
    g_string_truncate(log_, 0);
    gtk_text_buffer_insert_at_cursor(w.tab->buffer, "\n", -1);
    gtk_text_buffer_insert_at_cursor(w.tab->buffer, "i", -1);
    gtk_text_buffer_insert_at_cursor(w.tab->buffer, "n", -1);
    g_assert_cmpstr(log_->str, ==, "");
    wait_ms(250);
    g_assert_cmpstr(log_->str, ==, "completion 4:2 -;");
    g_assert_true(shown(&w));
    ASSERT_STR(rows(&w), "var int");
    /* Escape hides; a newline hides */
    g_assert_true(code_complete_handle_key(w.tab, GDK_KEY_Escape, 0));
    g_assert_false(shown(&w));
    code_complete_trigger(w.app, w.tab);
    g_assert_true(shown(&w));
    gtk_text_buffer_insert_at_cursor(w.tab->buffer, "\n", -1);
    g_assert_false(shown(&w));

    /* can_auto FALSE: typing asks nothing */
    auto_ok = FALSE;
    g_string_truncate(log_, 0);
    gtk_text_buffer_insert_at_cursor(w.tab->buffer, "cou", -1);
    wait_ms(250);
    g_assert_cmpstr(log_->str, ==, "");
    world_free(&w);
}

static LspCompletionItem* item(const gchar* label, const gchar* sort, CodeSymbolKind kind) {
    LspCompletionItem* it = g_new0(LspCompletionItem, 1);
    it->label = g_strdup(label);
    it->sort_text = g_strdup(sort);
    it->kind = kind;
    return it;
}

static void answer(World* w, LspCompletionList* list) {
    CodeIntelCompletionFunc f = pending_func;
    g_assert_nonnull(f);
    pending_func = NULL;
    f(w->app, w->tab, list, pending_data);
}

static void test_server(void) {
    if (no_display()) return;
    World w;
    world_new(&w, "x.Co");
    completion_on = TRUE;
    code_complete_trigger(w.app, w.tab);
    g_assert_cmpstr(log_->str, ==, "completion 0:4 -;");
    g_assert_false(shown(&w));
    LspCompletionList list = {g_ptr_array_new_with_free_func((GDestroyNotify)lsp_completion_item_free), FALSE};
    g_ptr_array_add(list.items, item("color", NULL, CODE_SYM_VARIABLE));      /* case-insensitive prefix: 1 */
    g_ptr_array_add(list.items, item("Count", "b", CODE_SYM_FUNCTION));       /* prefix: 0 */
    g_ptr_array_add(list.items, item("Code", "a", CODE_SYM_CLASS));           /* prefix: 0, sorted first */
    g_ptr_array_add(list.items, item("decode", NULL, CODE_SYM_METHOD));       /* substring: 2 */
    g_ptr_array_add(list.items, item("other", NULL, CODE_SYM_FIELD));         /* left out */
    LspCompletionItem* doc = g_ptr_array_index(list.items, 2);
    doc->documentation = g_strdup("  Line one\nline two  ");
    LspCompletionItem* edit = g_ptr_array_index(list.items, 1);
    edit->has_edit = TRUE;
    edit->edit_start_line = 0;
    edit->edit_start_col = 2;
    edit->edit_end_line = 0;
    edit->edit_end_col = 3; /* "C": extended to the cursor */
    edit->edit_text = g_strdup("Counted");
    answer(&w, &list);
    g_assert_true(shown(&w));
    ASSERT_STR(rows(&w), "cls Code,fn Count,var color,mtd decode");
    GtkWidget* doc_label = gtk_widget_get_last_child(gtk_popover_get_child(GTK_POPOVER(popover_of(&w))));
    g_assert_true(gtk_widget_get_visible(doc_label));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(doc_label)), ==, "Line one line two");
    g_assert_true(code_complete_handle_key(w.tab, GDK_KEY_Up, 0)); /* wraps to the last */
    g_assert_cmpuint(gtk_single_selection_get_selected(model_of(&w)), ==, 3);
    g_assert_false(gtk_widget_get_visible(doc_label));
    g_assert_true(code_complete_handle_key(w.tab, GDK_KEY_Page_Up, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(model_of(&w)), ==, 0);
    g_assert_true(code_complete_handle_key(w.tab, GDK_KEY_n, GDK_CONTROL_MASK));
    g_assert_true(code_complete_handle_key(w.tab, GDK_KEY_Return, 0));
    ASSERT_STR(text_of(&w), "x.Counted");
    g_ptr_array_unref(list.items);

    /* A trigger character asks at once with it */
    triggers = ".";
    g_string_truncate(log_, 0);
    gtk_text_buffer_insert_at_cursor(w.tab->buffer, ".", -1);
    wait_ms(100);
    g_assert_cmpstr(log_->str, ==, "completion 0:10 .;");

    /* A stale answer (asked again meanwhile) is ignored */
    CodeIntelCompletionFunc f = pending_func;
    gpointer d = pending_data;
    code_complete_trigger(w.app, w.tab);
    LspCompletionList one = {g_ptr_array_new_with_free_func((GDestroyNotify)lsp_completion_item_free), FALSE};
    g_ptr_array_add(one.items, item("member", NULL, CODE_SYM_FIELD));
    f(w.app, w.tab, &one, d);
    g_assert_false(shown(&w));
    answer(&w, &one);
    g_assert_true(shown(&w));
    ASSERT_STR(rows(&w), "fld member");
    g_ptr_array_unref(one.items);
    /* No item from the server and a manual request without prefix: hidden */
    code_complete_trigger(w.app, w.tab);
    answer(&w, NULL);
    g_assert_false(shown(&w));
    world_free(&w);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/code_complete/fallback", test_fallback);
    g_test_add_func("/code_complete/rank", test_rank);
    g_test_add_func("/code_complete/server", test_server);
    return g_test_run();
}
