/* Unit tests of editor_expand (rust/lookin/src/editor/editor_expand.rs):
 * growing with the built-in ranges (word, brackets, line, whole text) and
 * shrinking back to the cursor, counts, an edit or another selection
 * starting afresh, Org-mode and NULL refused; a ready language server (a
 * fake one, fake_lsp.h, asked by the real code_intel): the params asked,
 * the answer's ranges then the whole text, growths and shrinks while it
 * answers, a stale, older or dropped answer ignored, positions clamped,
 * asked at a byte index, a failed answer falling back to the built-in
 * ranges, a server without selection ranges; the buffer let go with the
 * view; the keys of
 * Notepad and Emacs and their messages (the texts the real
 * editor_mode_message() puts in the mode's message label, gtk_label_set_text
 * wrapped to log them); Vim
 * selecting in Visual mode, each step back to the cursor (leaving Visual
 * mode), the engine left alone in another mode (and holding the buffer's
 * selection in Visual mode). Needs a display (GTK): skipped without one. */
#include "editor/editor_expand.h"
#include "code/code_intel.h"
#include "editor/editor_modes.h"
#include "editor/editor_modes_private.h"
#include "vim/vim_engine.h"
#include "vim/vim_keys.h"
#include "display_test.h"
#include "fake_lsp.h"
#include <string.h>

static GString* calls;
static gchar* project;
static guint answered; /* the requests of the server answered, as bits */

#define SELECTION "textDocument/selectionRange"
#define CAPS_SELECTION "{\"positionEncoding\":\"utf-8\",\"selectionRangeProvider\":true}"

/* The message label of the modes (Notepad's status, Emacs' echo, Vim's
 * command line): each text put there logged */
static GtkWidget* msg_label;
void __real_gtk_label_set_text(GtkLabel* label, const gchar* text);
void __wrap_gtk_label_set_text(GtkLabel* label, const gchar* text);
void __wrap_gtk_label_set_text(GtkLabel* label, const gchar* text) {
    __real_gtk_label_set_text(label, text);
    if (msg_label != NULL && GTK_WIDGET(label) == msg_label) g_string_append_printf(calls, "[message %s]", text);
}

/* The newest request not answered yet, waited for (older: the one
 * before it), answered with json (NULL: an error), read by the client */
static void reply(gboolean older, const gchar* json) {
    gint index = -1;
    gint64 end = g_get_monotonic_time() + FAKE_LSP_WAIT_US;
    while (index < 0) {
        gint skip = older ? 1 : 0;
        for (gint i = (gint)fake_lsp_count(SELECTION) - 1; i >= 0 && index < 0; i--) {
            if ((answered & (1u << i)) == 0 && skip-- == 0) index = i;
        }
        if (index >= 0) break;
        g_assert_cmpint(g_get_monotonic_time(), <, end);
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(2000);
    }
    answered |= 1u << index;
    fake_lsp_reply(fake_lsp_find(SELECTION, (guint)index, NULL), json);
    fake_lsp_barrier();
}

static void answer(EditorTab* tab, const gchar* json) {
    (void)tab;
    reply(FALSE, json);
}

static void answer_older(EditorTab* tab, const gchar* json) {
    (void)tab;
    reply(TRUE, json);
}

/* The parameters of the nth request, which must be want (with "@P" the
 * project) */
static void check_request(guint nth, const gchar* want) {
    gchar* params = NULL;
    fake_lsp_wait(SELECTION, nth, &params);
    gchar** parts = g_strsplit(want, "@P", -1);
    gchar* full = g_strjoinv(project, parts);
    g_assert_cmpstr(params, ==, full);
    g_free(full);
    g_strfreev(parts);
    g_free(params);
}

static void check_calls(const gchar* want) {
    g_assert_cmpstr(calls->str, ==, want);
    g_string_truncate(calls, 0);
}

typedef struct {
    AppData app;
    EditorTab tab;
    EditorModeState st;
    GtkWidget* win;
} World;

static GtkWidget* view_window(World* w) {
    w->tab.view = gtk_text_view_new_with_buffer(w->tab.buffer);
    return display_test_window(w->tab.view);
}

static void world_init(World* w, EditorMode mode, const gchar* path, const gchar* text) {
    memset(w, 0, sizeof *w);
    w->tab.app = &w->app;
    w->tab.path = g_build_filename(project, path + 3, NULL); /* "/p/": the project */
    w->app.editors = g_list_append(NULL, &w->tab);
    w->tab.buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(w->tab.buffer, text, -1);
    w->tab.mode = mode;
    w->tab.mode_state = &w->st;
    w->st.tab = &w->tab;
    if (msg_label == NULL) msg_label = g_object_ref_sink(gtk_label_new(NULL));
    w->st.np_status_label = w->st.emacs_mb_echo = w->st.vim_cl_echo = msg_label;
    static const VimHost host = {0};
    if (mode == EDITOR_MODE_VIM) w->st.vim = vim_engine_new(w->tab.buffer, &host, &w->tab);
    w->win = view_window(w);
    fake_lsp_reset();
    answered = 0;
}

/* The fake server started for the tab, ready, with caps */
static void server_start(World* w, const gchar* caps) {
    code_intel_shutdown(&w->app);
    fake_lsp_reset();
    answered = 0;
    fake_lsp_caps(caps);
    fake_lsp_ready(&w->app, &w->tab);
}

static void world_clear(World* w) {
    code_intel_shutdown(&w->app);
    g_list_free(w->app.editors);
    g_free(w->tab.path);
    if (w->st.vim) vim_engine_free(w->st.vim);
    gtk_window_destroy(GTK_WINDOW(w->win));
    while (g_main_context_iteration(NULL, FALSE)) {
    }
    g_object_unref(w->tab.buffer);
    g_string_truncate(calls, 0);
}

static void place(World* w, gint a, gint b) {
    GtkTextIter ia, ib;
    gtk_text_buffer_get_iter_at_offset(w->tab.buffer, &ia, a);
    gtk_text_buffer_get_iter_at_offset(w->tab.buffer, &ib, b);
    gtk_text_buffer_select_range(w->tab.buffer, &ib, &ia);
}

/* "start-end" of the selection (Vim: of the Visual range), "@n" a cursor */
static gchar* sel(World* w) {
    GtkTextIter a, b;
    gboolean any;
    if (w->st.vim != NULL) {
        any = vim_engine_visual_range(w->st.vim, &a, &b);
        if (!any) vim_engine_get_cursor(w->st.vim, &a);
    } else {
        any = gtk_text_buffer_get_selection_bounds(w->tab.buffer, &a, &b);
        if (!any) gtk_text_buffer_get_iter_at_mark(w->tab.buffer, &a, gtk_text_buffer_get_insert(w->tab.buffer));
    }
    if (!any) return g_strdup_printf("@%d", gtk_text_iter_get_offset(&a));
    return g_strdup_printf("%d-%d", gtk_text_iter_get_offset(&a), gtk_text_iter_get_offset(&b));
}

#define CHECK_SEL(w, want)                                                                                             \
    do {                                                                                                               \
        gchar* got_ = sel(w);                                                                                          \
        g_assert_cmpstr(got_, ==, want);                                                                               \
        g_free(got_);                                                                                                  \
    } while (0)

/*                       0123456789012345678 */
static const gchar* const CODE = "int f(a, (bb + 1));\nx;\n";

static void test_builtin(void) {
    if (no_display()) return;
    World w;
    world_init(&w, EDITOR_MODE_NOTEPAD, "/p/main.c", CODE);
    g_assert_false(editor_expand_run(NULL, TRUE, 1));
    /* Nothing to shrink back to */
    place(&w, 11, 11);
    g_assert_false(editor_expand_run(&w.tab, FALSE, 1));
    /* Word, inside the parentheses, the parentheses, ... */
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    CHECK_SEL(&w, "10-12");
    g_assert_true(editor_expand_run(&w.tab, TRUE, 0)); /* count 0: once */
    CHECK_SEL(&w, "10-16");
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    CHECK_SEL(&w, "9-17");
    /* The insert at the end */
    GtkTextIter ins;
    gtk_text_buffer_get_iter_at_mark(w.tab.buffer, &ins, gtk_text_buffer_get_insert(w.tab.buffer));
    g_assert_cmpint(gtk_text_iter_get_offset(&ins), ==, 17);
    g_assert_true(editor_expand_run(&w.tab, TRUE, 2));
    CHECK_SEL(&w, "5-18");
    /* Grown up to the whole text, then nothing larger */
    while (editor_expand_run(&w.tab, TRUE, 1)) {
    }
    CHECK_SEL(&w, "0-23");
    check_calls("");
    /* Shrinking goes back, two at once, then to the cursor */
    g_assert_true(editor_expand_run(&w.tab, FALSE, 2));
    g_assert_true(editor_expand_run(&w.tab, FALSE, 1));
    g_assert_true(editor_expand_run(&w.tab, FALSE, 9));
    CHECK_SEL(&w, "@11");
    g_assert_false(editor_expand_run(&w.tab, FALSE, 1));
    /* Another selection starts afresh (around its start) */
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    place(&w, 20, 20);
    g_assert_false(editor_expand_run(&w.tab, FALSE, 1));
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    CHECK_SEL(&w, "20-21");
    /* An edit too */
    GtkTextIter end;
    gtk_text_buffer_get_end_iter(w.tab.buffer, &end);
    gtk_text_buffer_insert(w.tab.buffer, &end, "y", -1);
    g_assert_false(editor_expand_run(&w.tab, FALSE, 1));
    CHECK_SEL(&w, "20-21");
    /* Org-mode: never */
    w.tab.mode = EDITOR_MODE_ORGMODE;
    g_assert_false(editor_expand_run(&w.tab, TRUE, 1));
    CHECK_SEL(&w, "20-21");
    world_clear(&w);
}

static const gchar* const ANSWER = "[{\"range\":{\"start\":{\"line\":0,\"character\":10},\"end\":{\"line\":0,\"character\":12}},"
                                   "\"parent\":{\"range\":{\"start\":{\"line\":0,\"character\":4},\"end\":{\"line\":0,"
                                   "\"character\":18}},\"parent\":{\"range\":{\"start\":{\"line\":0,\"character\":4},"
                                   "\"end\":{\"line\":0,\"character\":4}}}}}]";

static void test_server(void) {
    if (no_display()) return;
    World w;
    world_init(&w, EDITOR_MODE_NOTEPAD, "/p/main.c", CODE);
    server_start(&w, CAPS_SELECTION);
    place(&w, 11, 11);
    /* Asked; the selection waits for the answer */
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    check_request(0, "{\"textDocument\":{\"uri\":\"file://@P/main.c\"},\"positions\":[{\"line\":0,\"character\":11}]}");
    check_calls("");
    CHECK_SEL(&w, "@11");
    /* Two more growths, one shrink while it answers: grown twice */
    g_assert_true(editor_expand_run(&w.tab, TRUE, 2));
    g_assert_true(editor_expand_run(&w.tab, FALSE, 1));
    answer(&w.tab, ANSWER);
    CHECK_SEL(&w, "4-18");
    /* The empty range skipped, then the whole text */
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    CHECK_SEL(&w, "0-23");
    g_assert_false(editor_expand_run(&w.tab, TRUE, 1));
    check_calls("");
    g_assert_true(editor_expand_run(&w.tab, FALSE, 3));
    CHECK_SEL(&w, "@11");
    /* Shrunk to nothing while it answers: the answer ignored */
    place(&w, 12, 12);
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    g_assert_true(editor_expand_run(&w.tab, FALSE, 3));
    check_request(1, "{\"textDocument\":{\"uri\":\"file://@P/main.c\"},\"positions\":[{\"line\":0,\"character\":12}]}");
    answer(&w.tab, ANSWER);
    CHECK_SEL(&w, "@12");
    check_calls("");
    /* A stale answer (an edit since) ignored */
    place(&w, 1, 1);
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    GtkTextIter end;
    gtk_text_buffer_get_end_iter(w.tab.buffer, &end);
    gtk_text_buffer_insert(w.tab.buffer, &end, "y", -1);
    place(&w, 1, 1);
    answer(&w.tab, ANSWER);
    CHECK_SEL(&w, "@1");
    /* An older answer after a newer request (an edit between): ignored,
     * the newer one used */
    place(&w, 11, 11);
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    gtk_text_buffer_get_end_iter(w.tab.buffer, &end);
    gtk_text_buffer_insert(w.tab.buffer, &end, "y", -1);
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    answer_older(&w.tab, ANSWER);
    CHECK_SEL(&w, "@11");
    answer(&w.tab, ANSWER);
    CHECK_SEL(&w, "10-12");
    place(&w, 1, 1);
    g_string_truncate(calls, 0);
    /* A failed answer: the built-in ranges */
    g_string_truncate(calls, 0);
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    answer(&w.tab, NULL);
    CHECK_SEL(&w, "0-3");
    /* Positions past the text: its end; a range past a line end: clamped */
    place(&w, 21, 21);
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    answer(&w.tab, "[{\"range\":{\"start\":{\"line\":1,\"character\":1},\"end\":{\"line\":1,\"character\":40}},"
                   "\"parent\":{\"range\":{\"start\":{\"line\":1,\"character\":0},\"end\":{\"line\":9,\"character\":0}}}}]");
    CHECK_SEL(&w, "21-22");
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    CHECK_SEL(&w, "20-25");
    /* The line after the last one: the end */
    place(&w, 21, 21);
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    answer(&w.tab, "[{\"range\":{\"start\":{\"line\":1,\"character\":0},\"end\":{\"line\":3,\"character\":2}}}]");
    CHECK_SEL(&w, "20-25");
    /* Nothing larger in the answer: the message */
    place(&w, 0, 25);
    g_string_truncate(calls, 0);
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    answer(&w.tab, ANSWER);
    g_assert_true(g_str_has_suffix(calls->str, "[message No larger selection]"));
    g_string_truncate(calls, 0);
    /* The view gone before the answer: ignored */
    place(&w, 11, 11);
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    gtk_window_destroy(GTK_WINDOW(w.win));
    while (g_main_context_iteration(NULL, FALSE)) {
    }
    w.win = view_window(&w);
    answer(&w.tab, ANSWER);
    CHECK_SEL(&w, "@11");
    check_calls("");
    /* A server without selection ranges: the built-in ranges at once */
    server_start(&w, "{\"hoverProvider\":true}");
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    CHECK_SEL(&w, "10-12");
    g_assert_cmpuint(fake_lsp_count(SELECTION), ==, 0);
    g_assert_true(editor_expand_run(&w.tab, FALSE, 1));
    CHECK_SEL(&w, "@11");
    /* The view destroyed: the buffer no longer followed */
    gtk_window_destroy(GTK_WINDOW(w.win));
    while (g_main_context_iteration(NULL, FALSE)) {
    }
    g_assert_false(g_signal_has_handler_pending(w.tab.buffer, g_signal_lookup("changed", GTK_TYPE_TEXT_BUFFER), 0, FALSE));
    w.win = view_window(&w);
    world_clear(&w);
    /* Asked at a byte index (a wide character before) */
    world_init(&w, EDITOR_MODE_NOTEPAD, "/p/main.c", "s = \"\xc3\xa9\xc3\xa9\" + f(ab)\n");
    server_start(&w, CAPS_SELECTION);
    place(&w, 13, 13);
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    check_request(0, "{\"textDocument\":{\"uri\":\"file://@P/main.c\"},\"positions\":[{\"line\":0,\"character\":15}]}");
    world_clear(&w);
}

static void test_keys(void) {
    if (no_display()) return;
    World w;
    world_init(&w, EDITOR_MODE_NOTEPAD, "/p/main.c", CODE);
    const GdkModifierType as = GDK_ALT_MASK | GDK_SHIFT_MASK;
    g_assert_true(editor_expand_claims_key(&w.tab, GDK_KEY_Right, as));
    g_assert_true(editor_expand_claims_key(&w.tab, GDK_KEY_Left, as));
    g_assert_false(editor_expand_claims_key(&w.tab, GDK_KEY_Left, as | GDK_CONTROL_MASK));
    g_assert_false(editor_expand_claims_key(&w.tab, GDK_KEY_Left, GDK_ALT_MASK));
    g_assert_false(editor_expand_claims_key(&w.tab, GDK_KEY_Up, as));
    g_assert_false(editor_expand_claims_key(&w.tab, GDK_KEY_equal, GDK_CONTROL_MASK));
    g_assert_false(editor_expand_claims_key(NULL, GDK_KEY_Right, as));
    w.tab.mode_state = NULL;
    g_assert_false(editor_expand_claims_key(&w.tab, GDK_KEY_Right, as));
    g_assert_false(editor_expand_handle_key(&w.tab, GDK_KEY_Right, as));
    w.tab.mode_state = &w.st;
    place(&w, 11, 11);
    g_assert_false(editor_expand_handle_key(&w.tab, GDK_KEY_Up, as));
    g_assert_true(editor_expand_handle_key(&w.tab, GDK_KEY_Left, as));
    check_calls("[message No smaller selection]");
    g_assert_true(editor_expand_handle_key(&w.tab, GDK_KEY_Right, as));
    CHECK_SEL(&w, "10-12");
    g_assert_true(editor_expand_handle_key(&w.tab, GDK_KEY_Left, as));
    CHECK_SEL(&w, "@11");
    check_calls("");
    /* Emacs: C-= / C-- */
    w.tab.mode = EDITOR_MODE_EMACS;
    g_assert_false(editor_expand_claims_key(&w.tab, GDK_KEY_Right, as));
    g_assert_false(editor_expand_claims_key(&w.tab, GDK_KEY_equal, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    g_assert_false(editor_expand_claims_key(&w.tab, GDK_KEY_equal, GDK_CONTROL_MASK | GDK_ALT_MASK));
    g_assert_true(editor_expand_handle_key(&w.tab, GDK_KEY_equal, GDK_CONTROL_MASK));
    CHECK_SEL(&w, "10-12");
    g_assert_true(editor_expand_handle_key(&w.tab, GDK_KEY_minus, GDK_CONTROL_MASK));
    CHECK_SEL(&w, "@11");
    place(&w, 0, 24);
    g_string_truncate(calls, 0);
    g_assert_true(editor_expand_handle_key(&w.tab, GDK_KEY_equal, GDK_CONTROL_MASK));
    check_calls("[message No larger selection]");
    /* Other modes: no key */
    w.tab.mode = EDITOR_MODE_VIM;
    g_assert_false(editor_expand_claims_key(&w.tab, GDK_KEY_equal, GDK_CONTROL_MASK));
    g_assert_false(editor_expand_claims_key(&w.tab, GDK_KEY_Right, as));
    world_clear(&w);
}

static void test_vim(void) {
    if (no_display()) return;
    World w;
    world_init(&w, EDITOR_MODE_VIM, "/p/main.c", CODE);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(w.tab.buffer, &it, 11);
    gtk_text_buffer_place_cursor(w.tab.buffer, &it);
    g_assert_true(editor_expand_run(&w.tab, TRUE, 2));
    g_assert_cmpint(vim_engine_mode(w.st.vim), ==, VIM_MODE_VISUAL);
    CHECK_SEL(&w, "10-16");
    g_assert_true(editor_expand_run(&w.tab, FALSE, 1));
    CHECK_SEL(&w, "10-12");
    g_assert_true(editor_expand_run(&w.tab, FALSE, 1));
    g_assert_cmpint(vim_engine_mode(w.st.vim), ==, VIM_MODE_NORMAL);
    CHECK_SEL(&w, "@11");
    /* Up to the whole text and back, each step */
    gint grown = 0;
    while (editor_expand_run(&w.tab, TRUE, 1)) grown++;
    g_assert_cmpint(grown, >=, 4);
    CHECK_SEL(&w, "0-23");
    for (gint i = 0; i < grown; i++) g_assert_true(editor_expand_run(&w.tab, FALSE, 1));
    CHECK_SEL(&w, "@11");
    g_assert_false(editor_expand_run(&w.tab, FALSE, 1));
    /* Another mode, the engine kept: the buffer's selection, Vim untouched */
    w.tab.mode = EDITOR_MODE_NOTEPAD;
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    g_assert_cmpint(vim_engine_mode(w.st.vim), ==, VIM_MODE_NORMAL);
    GtkTextIter a, b;
    g_assert_true(gtk_text_buffer_get_selection_bounds(w.tab.buffer, &a, &b));
    g_assert_cmpint(gtk_text_iter_get_offset(&a), ==, 10);
    g_assert_cmpint(gtk_text_iter_get_offset(&b), ==, 12);
    /* The engine kept in Visual mode: it holds the buffer's selection */
    w.tab.mode = EDITOR_MODE_VIM;
    gtk_text_buffer_place_cursor(w.tab.buffer, &it);
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    w.tab.mode = EDITOR_MODE_NOTEPAD;
    static const gint CURSOR_AFTER[] = {12, 12, 12, 11};
    for (gint i = 0; i < 4; i++) {
        g_assert_true(editor_expand_run(&w.tab, i < 2, 1)); /* grow twice, shrink twice */
        GtkTextIter x, y;
        g_assert_false(gtk_text_buffer_get_selection_bounds(w.tab.buffer, &x, &y));
        g_assert_cmpint(gtk_text_iter_get_offset(&x), ==, CURSOR_AFTER[i]);
    }
    vim_engine_feed(w.st.vim, VIM_KEY_ESC);
    w.tab.mode = EDITOR_MODE_VIM;
    gtk_text_buffer_place_cursor(w.tab.buffer, &it);
    /* A Vim tab without its engine: the buffer's selection */
    VimEngine* vim = w.st.vim;
    w.st.vim = NULL;
    g_assert_true(editor_expand_run(&w.tab, TRUE, 1));
    CHECK_SEL(&w, "10-12");
    w.st.vim = vim;
    world_clear(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    fake_lsp_init("clangd", "c");
    project = g_dir_make_tmp("expand-test-XXXXXX", NULL);
    calls = g_string_new(NULL);
    g_test_add_func("/editor_expand/builtin", test_builtin);
    g_test_add_func("/editor_expand/server", test_server);
    g_test_add_func("/editor_expand/keys", test_keys);
    g_test_add_func("/editor_expand/vim", test_vim);
    gint rc = g_test_run();
    fake_lsp_cleanup();
    g_rmdir(project);
    return rc;
}
