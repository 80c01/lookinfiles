/* Unit tests of code_highlight (rust/lookin/src/code/code_highlight.rs),
 * with the real code_intel and a fake language server (fake_lsp.h): without a
 * server
 * the whole words equal to the one at the cursor are marked after the
 * delay (not inside other words); a selection or a text file marks
 * nothing; the server's ranges are marked when it answers, its failure
 * falls back to whole words, a stale answer is ignored; an edit clears the
 * marks; a passive view moving the cursor does nothing; detach stops it.
 * Needs a display (text buffers): skipped without one. */
#include "code/code_highlight.h"
#include "code/code_intel.h"
#include "display_test.h"
#include "fake_lsp.h"

#include <string.h>

static gchar* project;

typedef struct {
    AppData* app;
    EditorTab* tab;
    GtkWidget* win;
} World;

static void world_new(World* w, const gchar* name, const gchar* text) {
    w->app = g_new0(AppData, 1);
    w->tab = g_new0(EditorTab, 1);
    w->tab->name = g_strdup(name);
    w->tab->path = g_build_filename(project, name, NULL);
    w->tab->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(w->tab->buffer, text, -1);
    w->tab->view = gtk_text_view_new_with_buffer(w->tab->buffer);
    g_object_ref_sink(w->tab->view);
    w->app->editors = g_list_append(NULL, w->tab);
    w->win = display_test_window(w->tab->view);
    fake_lsp_reset();
    fake_lsp_caps("{\"positionEncoding\":\"utf-8\",\"documentHighlightProvider\":true}");
    code_highlight_attach(w->app, w->tab);
}

static void world_free(World* w) {
    code_highlight_detach(w->tab);
    code_intel_shutdown(w->app);
    gtk_window_destroy(GTK_WINDOW(w->win));
    g_list_free(w->app->editors);
    g_object_unref(w->tab->view);
    g_object_unref(w->tab->buffer);
    g_free(w->tab->path);
    g_free(w->tab->name);
    g_free(w->tab);
    g_free(w->app);
}

static void wait_ms(gint ms) {
    gint64 end = g_get_monotonic_time() + ms * 1000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
}

static void cursor_at(World* w, gint offset) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(w->tab->buffer, &it, offset);
    gtk_text_buffer_place_cursor(w->tab->buffer, &it);
}

/* The occurrence ranges as "[s e]..." in character offsets */
static gchar* marks(World* w) {
    GString* s = g_string_new(NULL);
    GtkTextTag* tag = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(w->tab->buffer), "code-occurrence");
    if (tag == NULL) return g_string_free(s, FALSE);
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(w->tab->buffer, &it);
    do {
        if (gtk_text_iter_starts_tag(&it, tag)) g_string_append_printf(s, "[%d", gtk_text_iter_get_offset(&it));
        else if (gtk_text_iter_ends_tag(&it, tag)) g_string_append_printf(s, " %d]", gtk_text_iter_get_offset(&it));
    } while (gtk_text_iter_forward_to_tag_toggle(&it, tag));
    return g_string_free(s, FALSE);
}

#define ASSERT_MARKS(w, expected)                                                                                      \
    do {                                                                                                               \
        gchar* m_ = marks(w);                                                                                          \
        g_assert_cmpstr(m_, ==, expected);                                                                             \
        g_free(m_);                                                                                                    \
    } while (0)

static const gchar* const CODE = "int count = 0;\ncount++;\nint counter = count;\nrecount\n";

static void test_words(void) {
    if (no_display()) return;
    World w;
    world_new(&w, "main.c", CODE);
    cursor_at(&w, 6); /* in "count" */
    wait_ms(100);
    ASSERT_MARKS(&w, ""); /* the delay */
    wait_ms(300);
    ASSERT_MARKS(&w, "[4 9][15 20][38 43]"); /* not "counter" nor "recount" */
    g_assert_cmpuint(fake_lsp_count("initialize"), ==, 0); /* no server started */
    /* An edit clears them, then they come back */
    GtkTextIter end;
    gtk_text_buffer_get_end_iter(w.tab->buffer, &end);
    gtk_text_buffer_insert(w.tab->buffer, &end, "count\n", -1);
    ASSERT_MARKS(&w, "");
    cursor_at(&w, 6);
    wait_ms(400);
    ASSERT_MARKS(&w, "[4 9][15 20][38 43][53 58]");
    /* Off a word: cleared */
    cursor_at(&w, 11);
    wait_ms(400);
    ASSERT_MARKS(&w, "");
    /* A selection marks nothing */
    GtkTextIter a, b;
    gtk_text_buffer_get_iter_at_offset(w.tab->buffer, &a, 4);
    gtk_text_buffer_get_iter_at_offset(w.tab->buffer, &b, 7);
    gtk_text_buffer_select_range(w.tab->buffer, &a, &b);
    wait_ms(400);
    ASSERT_MARKS(&w, "");
    /* A passive view moving the cursor does nothing */
    w.tab->view_passive = TRUE;
    cursor_at(&w, 16);
    w.tab->view_passive = FALSE;
    wait_ms(400);
    ASSERT_MARKS(&w, "");
    /* Detached: nothing more */
    code_highlight_detach(w.tab);
    cursor_at(&w, 17);
    wait_ms(400);
    ASSERT_MARKS(&w, "");
    world_free(&w);

    world_new(&w, "notes.txt", "word word\n");
    cursor_at(&w, 1);
    wait_ms(400);
    ASSERT_MARKS(&w, "");
    world_free(&w);
}

#define HIGHLIGHT "textDocument/documentHighlight"

/* The answer to the nth highlight request, read by the client */
static void answer(guint nth, const gchar* json) {
    fake_lsp_reply(fake_lsp_wait(HIGHLIGHT, nth, NULL), json);
    fake_lsp_barrier();
}

static void test_server(void) {
    if (no_display()) return;
    World w;
    world_new(&w, "main.c", CODE);
    fake_lsp_ready(w.app, w.tab);
    cursor_at(&w, 16); /* "count" of line 1 */
    gchar* params_json = NULL;
    fake_lsp_wait(HIGHLIGHT, 0, &params_json);
    g_assert_nonnull(strstr(params_json, "\"line\":1"));
    g_assert_nonnull(strstr(params_json, "\"character\":0")); /* the word's start */
    g_free(params_json);
    ASSERT_MARKS(&w, ""); /* until it answers */
    answer(0, "[{\"range\":{\"start\":{\"line\":0,\"character\":4},\"end\":{\"line\":0,\"character\":9}}},"
              "{\"range\":{\"start\":{\"line\":2,\"character\":4},\"end\":{\"line\":2,\"character\":4}}},"
              "{\"range\":{\"start\":{\"line\":9,\"character\":0},\"end\":{\"line\":9,\"character\":3}}},"
              "{\"range\":{\"start\":{\"line\":1,\"character\":0},\"end\":{\"line\":1,\"character\":50}}}]");
    ASSERT_MARKS(&w, "[4 9][15 23]"); /* the empty and past-the-end ranges left out, the long one clamped */

    /* A failure: whole words */
    cursor_at(&w, 38);
    fake_lsp_wait(HIGHLIGHT, 1, NULL);
    g_assert_cmpuint(fake_lsp_count("$/cancelRequest"), ==, 0); /* the last one was answered */
    answer(1, "{\"bad\":1}");
    ASSERT_MARKS(&w, "[4 9][15 20][38 43]");

    /* A stale answer (the cursor moved on): ignored */
    cursor_at(&w, 30); /* "counter" */
    fake_lsp_wait(HIGHLIGHT, 2, NULL);
    cursor_at(&w, 2); /* "int" */
    fake_lsp_wait(HIGHLIGHT, 3, NULL);
    answer(2, "[{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,\"character\":3}}}]");
    ASSERT_MARKS(&w, "");
    answer(3, "[{\"range\":{\"start\":{\"line\":2,\"character\":0},\"end\":{\"line\":2,\"character\":3}}}]");
    ASSERT_MARKS(&w, "[24 27]");
    world_free(&w);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    fake_lsp_init("clangd", "c");
    project = g_dir_make_tmp("highlight-test-XXXXXX", NULL);
    g_test_add_func("/code_highlight/words", test_words);
    g_test_add_func("/code_highlight/server", test_server);
    gint rc = g_test_run();
    fake_lsp_cleanup();
    g_rmdir(project);
    return rc;
}
