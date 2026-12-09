/* Unit tests of ipynb_complete (rust/lookin/src/jupyter/ipynb_complete.rs):
 * completion by the kernel in a tab made by hand (ipynb_test_tab.h), with
 * a real kernel (ipynb_kernel.h) whose bridge says it is idle and reads the
 * requests without answering: the test answers in its place. Tab and
 * Ctrl+Space, where they ask and where not; one match put in at once,
 * several in a list filtered as you type, the keys of the list, the kinds'
 * tags; answers to an old request, no match, code erased while waiting.
 * Needs a display: skipped without one. */
#include "display_test.h"
#include "ipynb_test_tab.h"
#include "jupyter/ipynb_kernel.h"

static const gchar DOC[] =
    "{\"cells\": [{\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [],"
    " \"source\": \"x = 1\\npr\"}, {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": \"pr\"}],"
    " \"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 5}";

/* A kernel whose bridge says it is idle (state: else it says nothing) */
static IpynbKernel* kernel_new(gboolean idle) {
    IpynbKernel* k = ipynb_kernel_new(NULL, NULL);
    const gchar* argv[] = {"sh", "-c",
                           idle ? "printf '%s\\n' '{\"ev\": \"status\", \"state\": \"idle\"}'; cat > /dev/null"
                                : "cat > /dev/null",
                           NULL};
    g_assert_true(ipynb_kernel_start(k, argv, NULL, "", g_get_tmp_dir(), NULL));
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (idle && ipynb_kernel_get_state(k) != IPYNB_KERNEL_IDLE && g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, TRUE);
    }
    return k;
}

static IpynbTab* setup(GtkWidget** win, gboolean kernel) {
    g_setenv("LANGUAGE", "C", TRUE);
    IpynbTab* t = ipynb_test_tab(DOC, win);
    ipynb_complete_attach(t, g_ptr_array_index(t->views, 0));
    if (kernel) {
        t->kernel = kernel_new(TRUE);
        g_assert_cmpint(ipynb_kernel_get_state(t->kernel), ==, IPYNB_KERNEL_IDLE);
    }
    ipynb_test_spin(30);
    return t;
}

static void teardown(IpynbTab* t, GtkWidget* win) {
    ipynb_complete_release(t);
    g_assert_null(t->complete);
    ipynb_test_spin(10);
    g_clear_pointer((IpynbKernel**)&t->kernel, ipynb_kernel_free);
    gtk_window_destroy(GTK_WINDOW(win));
    ipynb_test_spin(20);
}

static GtkTextBuffer* buffer_of(IpynbTab* t, guint index) {
    return gtk_text_view_get_buffer(g_ptr_array_index(t->views, index));
}

/* Focus the view at index, the cursor at offset (-1: the end) */
static void focus_at(IpynbTab* t, guint index, gint offset) {
    GtkWidget* view = g_ptr_array_index(t->views, index);
    gtk_widget_grab_focus(view);
    GtkTextIter at;
    if (offset < 0) {
        gtk_text_buffer_get_end_iter(buffer_of(t, index), &at);
    } else {
        gtk_text_buffer_get_iter_at_offset(buffer_of(t, index), &at, offset);
    }
    gtk_text_buffer_place_cursor(buffer_of(t, index), &at);
    ipynb_test_spin(10);
}

static void assert_text(IpynbTab* t, guint index, const gchar* expected) {
    GtkTextIter start, end;
    gtk_text_buffer_get_bounds(buffer_of(t, index), &start, &end);
    gchar* text = gtk_text_buffer_get_text(buffer_of(t, index), &start, &end, TRUE);
    g_assert_cmpstr(text, ==, expected);
    g_free(text);
}

/* The list's popover on the tab's root, or NULL */
static GtkWidget* list_popover(IpynbTab* t) {
    for (GtkWidget* c = gtk_widget_get_first_child(t->root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c) && gtk_widget_has_css_class(c, "ipynb-complete")) return c;
    }
    return NULL;
}

static gboolean list_shown(IpynbTab* t) {
    GtkWidget* p = list_popover(t);
    return p != NULL && gtk_widget_get_visible(p);
}

/* The labels of the list's rows with class, joined by spaces */
static void collect(GtkWidget* w, const gchar* klass, GString* out) {
    if (GTK_IS_LABEL(w) && gtk_widget_has_css_class(w, klass) && gtk_widget_get_visible(w)) {
        g_string_append_printf(out, "%s%s", out->len > 0 ? " " : "", gtk_label_get_text(GTK_LABEL(w)));
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        collect(c, klass, out);
    }
}

static void assert_rows(IpynbTab* t, const gchar* klass, const gchar* expected) {
    ipynb_test_spin(60);
    GString* s = g_string_new(NULL);
    collect(list_popover(t), klass, s);
    g_assert_cmpstr(s->str, ==, expected);
    g_string_free(s, TRUE);
}

static const gchar* const MATCHES[] = {"print", "property", "Pr_x", NULL};
static const gchar* const KINDS[] = {"function", "property", "", NULL};

static void test_list(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = setup(&win, TRUE);
    focus_at(t, 0, -1);
    g_assert_true(ipynb_complete_key(t, GDK_KEY_Tab, 0));
    /* Nothing typed since: every match, under the word */
    ipynb_complete_reply(t, 1, MATCHES, KINDS, 6, 8);
    g_assert_true(list_shown(t));
    assert_rows(t, "ipynb-complete-name", "print property Pr_x");
    assert_rows(t, "ipynb-complete-kind", "fn prop");
    /* Down, then Enter puts the match in place of the word */
    g_assert_true(ipynb_complete_key(t, GDK_KEY_Down, 0));
    g_assert_true(ipynb_complete_key(t, GDK_KEY_Return, 0));
    g_assert_false(list_shown(t));
    assert_text(t, 0, "x = 1\nproperty");

    /* Typing filters the list (case folded); Page Down stops at the last */
    gtk_text_buffer_set_text(buffer_of(t, 0), "x = 1\npr", -1);
    focus_at(t, 0, -1);
    g_assert_true(ipynb_complete_key(t, GDK_KEY_space, GDK_CONTROL_MASK));
    ipynb_complete_reply(t, 2, MATCHES, KINDS, 6, 8);
    g_assert_true(list_shown(t));
    gtk_text_buffer_insert_at_cursor(buffer_of(t, 0), "_", -1);
    ipynb_test_spin(20);
    assert_rows(t, "ipynb-complete-name", "Pr_x");
    g_assert_true(ipynb_complete_key(t, GDK_KEY_Page_Down, 0));
    g_assert_true(ipynb_complete_key(t, GDK_KEY_Tab, 0));
    assert_text(t, 0, "x = 1\nPr_x");

    /* A space typed, Escape, Left: the list goes */
    gtk_text_buffer_set_text(buffer_of(t, 0), "pr", -1);
    focus_at(t, 0, -1);
    g_assert_true(ipynb_complete_key(t, GDK_KEY_Tab, 0));
    ipynb_complete_reply(t, 3, MATCHES, KINDS, 0, 2);
    g_assert_true(list_shown(t));
    gtk_text_buffer_insert_at_cursor(buffer_of(t, 0), " ", -1);
    ipynb_test_spin(20);
    g_assert_false(list_shown(t));
    g_assert_true(ipynb_complete_key(t, GDK_KEY_space, GDK_CONTROL_MASK));
    ipynb_complete_reply(t, 4, MATCHES, KINDS, 3, 3);
    g_assert_true(list_shown(t));
    g_assert_true(ipynb_complete_key(t, GDK_KEY_Escape, 0));
    g_assert_false(list_shown(t));
    g_assert_true(ipynb_complete_key(t, GDK_KEY_space, GDK_CONTROL_MASK));
    ipynb_complete_reply(t, 5, MATCHES, KINDS, 3, 3);
    /* A capital typed keeps it, Left and Shift+Enter hide it, not taken */
    g_assert_false(ipynb_complete_key(t, GDK_KEY_P, GDK_SHIFT_MASK));
    g_assert_true(list_shown(t));
    g_assert_false(ipynb_complete_key(t, GDK_KEY_Left, 0));
    g_assert_false(list_shown(t));
    g_assert_true(ipynb_complete_key(t, GDK_KEY_space, GDK_CONTROL_MASK));
    ipynb_complete_reply(t, 6, MATCHES, KINDS, 3, 3);
    g_assert_true(list_shown(t));
    g_assert_false(ipynb_complete_key(t, GDK_KEY_Return, GDK_SHIFT_MASK));
    g_assert_false(list_shown(t));
    assert_text(t, 0, "pr ");

    /* Capitals typed filter case folded too; a space ends the word even
     * when a match goes on with one */
    static const gchar* const SPACED[] = {"PRint", "pr all", "pr any", NULL};
    static const gchar* const NO_KINDS[] = {"", "", "", NULL};
    gtk_text_buffer_set_text(buffer_of(t, 0), "PR", -1);
    focus_at(t, 0, -1);
    g_assert_true(ipynb_complete_key(t, GDK_KEY_space, GDK_CONTROL_MASK));
    ipynb_complete_reply(t, 7, SPACED, NO_KINDS, 0, 2);
    assert_rows(t, "ipynb-complete-name", "PRint pr all pr any");
    gtk_text_buffer_insert_at_cursor(buffer_of(t, 0), "I", -1);
    ipynb_test_spin(20);
    g_assert_true(list_shown(t));
    assert_rows(t, "ipynb-complete-name", "PRint");
    gtk_text_buffer_set_text(buffer_of(t, 0), "pr", -1);
    focus_at(t, 0, -1);
    g_assert_true(ipynb_complete_key(t, GDK_KEY_space, GDK_CONTROL_MASK));
    ipynb_complete_reply(t, 8, SPACED, NO_KINDS, 0, 2);
    g_assert_true(list_shown(t));
    gtk_text_buffer_insert_at_cursor(buffer_of(t, 0), " ", -1);
    ipynb_test_spin(20);
    g_assert_false(list_shown(t));
    teardown(t, win);
}

static void test_one_match(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = setup(&win, TRUE);
    focus_at(t, 0, -1);
    static const gchar* const ONE[] = {"print", NULL};
    static const gchar* const ONE_KIND[] = {"function", NULL};
    g_assert_true(ipynb_complete_key(t, GDK_KEY_Tab, 0));
    ipynb_complete_reply(t, 1, ONE, ONE_KIND, 6, 8);
    g_assert_false(list_shown(t));
    assert_text(t, 0, "x = 1\nprint");
    /* Typed since the request: shown in the list, not put in */
    gtk_text_buffer_set_text(buffer_of(t, 0), "x = 1\npr", -1);
    focus_at(t, 0, -1);
    g_assert_true(ipynb_complete_key(t, GDK_KEY_Tab, 0));
    gtk_text_buffer_insert_at_cursor(buffer_of(t, 0), "i", -1);
    ipynb_complete_reply(t, 2, ONE, ONE_KIND, 6, 8);
    g_assert_true(list_shown(t));
    assert_text(t, 0, "x = 1\npri");
    /* Enter: the word and what was typed since replaced */
    g_assert_true(ipynb_complete_key(t, GDK_KEY_KP_Enter, 0));
    assert_text(t, 0, "x = 1\nprint");
    teardown(t, win);
}

static void test_where_it_asks(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = setup(&win, FALSE);
    /* No kernel: Tab indents, Ctrl+Space says why */
    focus_at(t, 0, -1);
    g_assert_false(ipynb_complete_key(t, GDK_KEY_Tab, 0));
    g_assert_true(ipynb_complete_key(t, GDK_KEY_space, GDK_CONTROL_MASK));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(t->status)), ==, "Completion asks the kernel: run a cell to start it");
    /* A kernel starting: not yet */
    t->kernel = kernel_new(FALSE);
    gtk_label_set_text(GTK_LABEL(t->status), "");
    g_assert_true(ipynb_complete_key(t, GDK_KEY_space, GDK_CONTROL_MASK));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(t->status)), ==, "Completion asks the kernel: run a cell to start it");
    ipynb_kernel_free(t->kernel);
    t->kernel = kernel_new(TRUE);
    /* Tab at the start of a line, after a space, with a selection: indents */
    focus_at(t, 0, 0);
    g_assert_false(ipynb_complete_key(t, GDK_KEY_Tab, 0));
    focus_at(t, 0, 2);
    g_assert_false(ipynb_complete_key(t, GDK_KEY_Tab, 0));
    GtkTextIter a, z;
    gtk_text_buffer_get_iter_at_offset(buffer_of(t, 0), &a, 7);
    gtk_text_buffer_get_iter_at_offset(buffer_of(t, 0), &z, 8);
    gtk_text_buffer_select_range(buffer_of(t, 0), &a, &z);
    g_assert_false(ipynb_complete_key(t, GDK_KEY_Tab, 0));
    /* Not in a Markdown cell, nor with another modifier */
    focus_at(t, 1, -1);
    g_assert_false(ipynb_complete_key(t, GDK_KEY_Tab, 0));
    g_assert_false(ipynb_complete_key(t, GDK_KEY_space, GDK_CONTROL_MASK));
    focus_at(t, 0, -1);
    g_assert_false(ipynb_complete_key(t, GDK_KEY_Tab, GDK_CONTROL_MASK));
    g_assert_false(ipynb_complete_key(t, GDK_KEY_space, 0));
    g_assert_true(ipynb_complete_key(t, GDK_KEY_Tab, 0));
    teardown(t, win);
}

static void test_answers_dropped(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = setup(&win, TRUE);
    focus_at(t, 0, -1);
    g_assert_true(ipynb_complete_key(t, GDK_KEY_Tab, 0));
    g_assert_true(ipynb_complete_key(t, GDK_KEY_Tab, 0));
    /* The first request: replaced by the second */
    ipynb_complete_reply(t, 1, MATCHES, KINDS, 6, 8);
    g_assert_false(list_shown(t));
    ipynb_complete_reply(t, 0, MATCHES, KINDS, 6, 8);
    g_assert_false(list_shown(t));
    /* No match: said so */
    static const gchar* const NONE[] = {NULL};
    ipynb_complete_reply(t, 2, NONE, NONE, 6, 8);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(t->status)), ==, "No completions");
    /* Answered once only */
    ipynb_complete_reply(t, 2, MATCHES, KINDS, 6, 8);
    g_assert_false(list_shown(t));
    /* Code erased while waiting: the answer is for other code */
    g_assert_true(ipynb_complete_key(t, GDK_KEY_Tab, 0));
    GtkTextIter end;
    gtk_text_buffer_get_end_iter(buffer_of(t, 0), &end);
    gtk_text_buffer_backspace(buffer_of(t, 0), &end, TRUE, TRUE);
    ipynb_complete_reply(t, 3, MATCHES, KINDS, 6, 7);
    g_assert_false(list_shown(t));
    assert_text(t, 0, "x = 1\np");
    /* The view lost the focus: dropped too */
    g_assert_true(ipynb_complete_key(t, GDK_KEY_Tab, 0));
    focus_at(t, 1, -1);
    ipynb_complete_reply(t, 4, MATCHES, KINDS, 6, 7);
    g_assert_false(list_shown(t));
    /* Hidden while waiting: dropped */
    focus_at(t, 0, -1);
    g_assert_true(ipynb_complete_key(t, GDK_KEY_Tab, 0));
    ipynb_complete_hide(t);
    ipynb_complete_reply(t, 5, MATCHES, KINDS, 6, 7);
    g_assert_false(list_shown(t));
    /* The list goes when the view loses the focus */
    g_assert_true(ipynb_complete_key(t, GDK_KEY_Tab, 0));
    ipynb_complete_reply(t, 6, MATCHES, KINDS, 6, 7);
    g_assert_true(list_shown(t));
    focus_at(t, 1, -1);
    g_assert_false(list_shown(t));
    teardown(t, win);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/ipynb_complete/list", test_list);
    g_test_add_func("/ipynb_complete/one_match", test_one_match);
    g_test_add_func("/ipynb_complete/where_it_asks", test_where_it_asks);
    g_test_add_func("/ipynb_complete/answers_dropped", test_answers_dropped);
    return g_test_run();
}
