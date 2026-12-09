/* Unit tests of code_highlight (rust/lookin/src/code/code_highlight.rs),
 * with the language server faked (code_intel_provides, code_intel_request,
 * code_intel_cancel and the column conversions wrapped): without a server
 * the whole words equal to the one at the cursor are marked after the
 * delay (not inside other words); a selection or a text file marks
 * nothing; the server's ranges are marked when it answers, its failure
 * falls back to whole words, a stale answer is ignored; an edit clears the
 * marks; a passive view moving the cursor does nothing; detach stops it.
 * Needs a display (text buffers): skipped without one. */
#include "code/code_highlight.h"
#include "code/code_intel.h"
#include "formats/json_view.h"
#include "display_test.h"

#include <string.h>

static GString* log_;
static gboolean provides;
static gchar* params_json;
static CodeIntelResultFunc pending_func;
static gpointer pending_data;
static GDestroyNotify pending_destroy;
static gint64 next_id;

gboolean __wrap_code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider);
gboolean __wrap_code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider) {
    (void)app;
    (void)tab;
    (void)when;
    g_string_append_printf(log_, "provides %s;", provider);
    return provides;
}

static void drop_pending(void) {
    if (pending_func != NULL && pending_destroy != NULL) pending_destroy(pending_data);
    pending_func = NULL;
}

gint64 __wrap_code_intel_request(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider,
                                 const gchar* method, CodeIntelParamsFunc params, CodeIntelResultFunc func,
                                 gpointer data, GDestroyNotify destroy);
gint64 __wrap_code_intel_request(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider,
                                 const gchar* method, CodeIntelParamsFunc params, CodeIntelResultFunc func,
                                 gpointer data, GDestroyNotify destroy) {
    (void)when;
    (void)provider;
    g_string_append_printf(log_, "request %s;", method);
    g_free(params_json);
    params_json = params(app, tab, tab->path, TRUE, data);
    drop_pending();
    pending_func = func;
    pending_data = data;
    pending_destroy = destroy;
    return ++next_id;
}

void __wrap_code_intel_cancel(AppData* app, EditorTab* tab, gint64 req_id);
void __wrap_code_intel_cancel(AppData* app, EditorTab* tab, gint64 req_id) {
    (void)app;
    (void)tab;
    g_string_append_printf(log_, "cancel %" G_GINT64_FORMAT ";", req_id);
}

gint __wrap_code_intel_server_column(AppData* app, const gchar* path, gint line, gint index, gboolean utf8);
gint __wrap_code_intel_server_column(AppData* app, const gchar* path, gint line, gint index, gboolean utf8) {
    (void)app;
    (void)path;
    (void)line;
    (void)utf8;
    return index + 100;
}

gint __wrap_code_intel_byte_index(AppData* app, const gchar* path, gint line, gint column, gboolean utf8);
gint __wrap_code_intel_byte_index(AppData* app, const gchar* path, gint line, gint column, gboolean utf8) {
    (void)app;
    (void)path;
    (void)line;
    (void)utf8;
    return column;
}

typedef struct {
    AppData* app;
    EditorTab* tab;
    GtkWidget* win;
} World;

static void world_new(World* w, const gchar* name, const gchar* text) {
    w->app = g_new0(AppData, 1);
    w->tab = g_new0(EditorTab, 1);
    w->tab->name = g_strdup(name);
    w->tab->path = g_strdup_printf("/p/%s", name);
    w->tab->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(w->tab->buffer, text, -1);
    w->tab->view = gtk_text_view_new_with_buffer(w->tab->buffer);
    g_object_ref_sink(w->tab->view);
    w->app->editors = g_list_append(NULL, w->tab);
    w->win = display_test_window(w->tab->view);
    log_ = g_string_new(NULL);
    provides = FALSE;
    pending_func = NULL;
    code_highlight_attach(w->app, w->tab);
}

static void world_free(World* w) {
    code_highlight_detach(w->tab);
    drop_pending();
    gtk_window_destroy(GTK_WINDOW(w->win));
    g_list_free(w->app->editors);
    g_object_unref(w->tab->view);
    g_object_unref(w->tab->buffer);
    g_free(w->tab->path);
    g_free(w->tab->name);
    g_free(w->tab);
    g_free(w->app);
    g_string_free(log_, TRUE);
    g_clear_pointer(&params_json, g_free);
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
    g_assert_cmpstr(log_->str, ==, "provides documentHighlightProvider;");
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

static void answer(World* w, const gchar* json) {
    CodeIntelResultFunc f = pending_func;
    g_assert_nonnull(f);
    pending_func = NULL;
    JsonValue* v = json_value_parse(json, strlen(json), NULL);
    f(w->app, w->tab, v, TRUE, pending_data);
    if (pending_destroy != NULL) pending_destroy(pending_data);
    json_value_free(v);
}

static void test_server(void) {
    if (no_display()) return;
    World w;
    world_new(&w, "main.c", CODE);
    provides = TRUE;
    cursor_at(&w, 16); /* "count" of line 1 */
    wait_ms(400);
    g_assert_cmpstr(log_->str, ==, "provides documentHighlightProvider;request textDocument/documentHighlight;");
    g_assert_nonnull(strstr(params_json, "\"line\":1"));
    g_assert_nonnull(strstr(params_json, "\"character\":100")); /* the word's start, 0 */
    ASSERT_MARKS(&w, ""); /* until it answers */
    answer(&w, "[{\"range\":{\"start\":{\"line\":0,\"character\":4},\"end\":{\"line\":0,\"character\":9}}},"
               "{\"range\":{\"start\":{\"line\":2,\"character\":4},\"end\":{\"line\":2,\"character\":4}}},"
               "{\"range\":{\"start\":{\"line\":9,\"character\":0},\"end\":{\"line\":9,\"character\":3}}},"
               "{\"range\":{\"start\":{\"line\":1,\"character\":0},\"end\":{\"line\":1,\"character\":50}}}]");
    ASSERT_MARKS(&w, "[4 9][15 23]"); /* the empty and past-the-end ranges left out, the long one clamped */

    /* A failure: whole words */
    cursor_at(&w, 38);
    wait_ms(400);
    g_assert_null(strstr(log_->str, "cancel")); /* the last one was answered */
    answer(&w, "{\"bad\":1}");
    ASSERT_MARKS(&w, "[4 9][15 20][38 43]");

    /* A stale answer (the cursor moved on): ignored */
    cursor_at(&w, 30); /* "counter" */
    wait_ms(400);
    CodeIntelResultFunc f = pending_func;
    gpointer d = pending_data;
    GDestroyNotify destroy = pending_destroy;
    pending_func = NULL;
    cursor_at(&w, 2); /* "int" */
    wait_ms(400);
    JsonValue* v = json_value_parse("[{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,"
                                    "\"character\":3}}}]",
                                    strlen("[{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,"
                                           "\"character\":3}}}]"),
                                    NULL);
    f(w.app, w.tab, v, TRUE, d);
    destroy(d);
    ASSERT_MARKS(&w, "");
    answer(&w, "[{\"range\":{\"start\":{\"line\":2,\"character\":0},\"end\":{\"line\":2,\"character\":3}}}]");
    ASSERT_MARKS(&w, "[24 27]");
    json_value_free(v);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/code_highlight/words", test_words);
    g_test_add_func("/code_highlight/server", test_server);
    return g_test_run();
}
