/* Unit tests of code_diag (rust/lookin/src/code/code_diag.rs), with
 * editor_find_tab() faked (wrapped): diagnostics stored for a file are
 * known, listed, counted, found at a position (Markdown, escaped) and on a
 * line (one plain line, the most severe), stepped through (wrapping);
 * underlines cover their range, a word for an empty range, the line of an
 * error; a task's messages join them (character columns made bytes, the
 * same line and severity as the server's dropped), sorted in the snapshot;
 * forget and a new task drop them; every change is announced. Needs a
 * display: skipped without one. */
#include "code/code_diag.h"
#include "core/app_events.h"
#include "display_test.h"

#include <string.h>

static GString* log_;

EditorTab* __wrap_editor_find_tab(AppData* app, const gchar* path);
EditorTab* __wrap_editor_find_tab(AppData* app, const gchar* path) {
    gchar* want = g_canonicalize_filename(path, NULL);
    EditorTab* found = NULL;
    for (GList* l = app->editors; l != NULL && found == NULL; l = l->next) {
        EditorTab* t = l->data;
        if (g_strcmp0(t->path, want) == 0) found = t;
    }
    g_free(want);
    return found;
}

static void on_status(AppData* app) {
    (void)app;
    g_string_append(log_, "status;");
}

static void on_diags(AppData* app) {
    (void)app;
    g_string_append(log_, "diags;");
}

static LspDiagnostic* diag(gint line, gint col, gint end_line, gint end_col, LspSeverity sev, const gchar* message,
                           const gchar* source) {
    LspDiagnostic* d = g_new0(LspDiagnostic, 1);
    d->line = line;
    d->column = col;
    d->end_line = end_line;
    d->end_column = end_col;
    d->severity = sev;
    d->message = g_strdup(message);
    d->source = g_strdup(source);
    return d;
}

/* The ranges of a tag, as character offsets "s-e s-e" */
static gchar* ranges(GtkTextBuffer* buf, const gchar* name) {
    GtkTextTag* tag = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buf), name);
    GString* s = g_string_new(NULL);
    if (tag == NULL) return g_string_free(s, FALSE);
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(buf, &it);
    gboolean in = gtk_text_iter_has_tag(&it, tag);
    if (in) g_string_append(s, "0");
    while (gtk_text_iter_forward_to_tag_toggle(&it, tag)) {
        g_string_append_printf(s, "%s%d", in ? "-" : s->len > 0 ? " " : "", gtk_text_iter_get_offset(&it));
        in = !in;
    }
    return g_string_free(s, FALSE);
}

#define ASSERT_RANGES(buf, name, expected)                                                                             \
    do {                                                                                                               \
        gchar* r_ = ranges(buf, name);                                                                                 \
        g_assert_cmpstr(r_, ==, expected);                                                                             \
        g_free(r_);                                                                                                    \
    } while (0)

/* "int x = y\nfoo bar\n\nend" */
static const gchar* const TEXT = "int x = y\nfoo bar\n\nend";

static void test_store(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    log_ = g_string_new(NULL);
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
    app_events_subscribe(app, APP_EVENT_DIAGNOSTICS_CHANGED, on_diags);
    EditorTab* tab = g_new0(EditorTab, 1);
    tab->path = g_strdup("/p/a.c");
    tab->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(tab->buffer, TEXT, -1);
    app->editors = g_list_append(NULL, tab);

    g_assert_false(code_diag_known(app, "/p/a.c"));
    g_assert_null(code_diag_file(app, "/p/a.c"));
    GPtrArray* d = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_diagnostic_free);
    g_ptr_array_add(d, diag(1, 4, 1, 7, LSP_SEVERITY_WARNING, "unused *bar*", "clang"));
    g_ptr_array_add(d, diag(0, 9, 0, 9, LSP_SEVERITY_ERROR, "expected ';'\nafter y", NULL)); /* line end */
    g_ptr_array_add(d, diag(1, 0, 1, 0, LSP_SEVERITY_HINT, "hint", NULL));                   /* a word */
    code_diag_store(app, "/p/a.c", NULL, d);
    g_assert_cmpstr(log_->str, ==, "status;diags;");
    g_assert_true(code_diag_known(app, "/p/a.c"));
    g_assert_false(code_diag_known(app, "/p/b.c"));

    /* Underlines: the range, the word before a line end, the word at an empty range; the error's line */
    ASSERT_RANGES(tab->buffer, "lsp-warning", "14-17");
    ASSERT_RANGES(tab->buffer, "lsp-error", "4-9"); /* "y" starts a word: back to the one before (as the C) */
    ASSERT_RANGES(tab->buffer, "lsp-hint", "10-13");
    ASSERT_RANGES(tab->buffer, "lsp-error-line", "0-10");

    guint errors = 9, warnings = 9;
    code_diag_count(app, tab, &errors, &warnings);
    g_assert_cmpuint(errors, ==, 1);
    g_assert_cmpuint(warnings, ==, 1);

    gchar* at = code_diag_at(app, tab, 1, 5);
    g_assert_cmpstr(at, ==, "**warning** (clang): unused \\*bar\\*");
    g_free(at);
    at = code_diag_at(app, tab, 1, 0); /* the hint, one past an empty range */
    g_assert_cmpstr(at, ==, "**hint**: hint");
    g_free(at);
    g_assert_null(code_diag_at(app, tab, 2, 0));

    LspSeverity sev = 0;
    gchar* line = code_diag_line(app, tab, 1, &sev);
    g_assert_cmpstr(line, ==, "unused *bar* [clang]"); /* the warning before the hint */
    g_assert_cmpint(sev, ==, LSP_SEVERITY_WARNING);
    g_free(line);
    line = code_diag_line(app, tab, 0, &sev);
    g_assert_cmpstr(line, ==, "expected ';' after y");
    g_assert_cmpint(sev, ==, LSP_SEVERITY_ERROR);
    g_free(line);
    g_assert_null(code_diag_line(app, tab, 3, &sev));

    /* Steps: forward from the start, then wrapping; backward */
    gint l = -1, c = -1;
    LspDiagnostic* got = NULL;
    g_assert_true(code_diag_step(app, tab, 0, 0, TRUE, &l, &c, &got));
    g_assert_cmpint(l, ==, 0);
    g_assert_cmpint(c, ==, 9);
    g_assert_cmpstr(got->message, ==, "expected ';'\nafter y");
    lsp_diagnostic_free(got);
    g_assert_true(code_diag_step(app, tab, 1, 0, TRUE, &l, &c, NULL));
    g_assert_cmpint(c, ==, 4);
    g_assert_true(code_diag_step(app, tab, 1, 4, TRUE, &l, &c, NULL)); /* wraps */
    g_assert_cmpint(l, ==, 0);
    g_assert_true(code_diag_step(app, tab, 1, 4, FALSE, &l, &c, NULL));
    g_assert_cmpint(l, ==, 1);
    g_assert_cmpint(c, ==, 0);
    g_assert_true(code_diag_step(app, tab, 0, 0, FALSE, &l, &c, NULL)); /* wraps */
    g_assert_cmpint(c, ==, 4);

    /* A task: character columns made bytes; the same line and severity as the server's dropped */
    gtk_text_buffer_set_text(tab->buffer, "é x = y\nfoo bar\n\nend", -1);
    GPtrArray* entries = g_ptr_array_new_with_free_func((GDestroyNotify)code_diag_entry_free);
    CodeDiagEntry* e = g_new0(CodeDiagEntry, 1);
    e->path = g_strdup("/p/./a.c");
    e->diag = (LspDiagnostic){.line = 0, .column = 2, .severity = LSP_SEVERITY_WARNING, .message = g_strdup("task")};
    g_ptr_array_add(entries, e);
    e = g_new0(CodeDiagEntry, 1);
    e->path = g_strdup("/p/a.c");
    e->diag = (LspDiagnostic){.line = 1, .column = 1, .severity = LSP_SEVERITY_WARNING, .message = g_strdup("same")};
    g_ptr_array_add(entries, e);
    e = g_new0(CodeDiagEntry, 1);
    e->path = g_strdup("/q/z.c");
    e->diag = (LspDiagnostic){.line = 4, .column = 7, .severity = LSP_SEVERITY_ERROR, .message = g_strdup("closed"),
                              .source = g_strdup("gcc")};
    g_ptr_array_add(entries, e);
    g_string_truncate(log_, 0);
    code_diag_set_task(app, entries);
    g_ptr_array_unref(entries);
    g_assert_cmpstr(log_->str, ==, "status;diags;");
    g_assert_true(code_diag_known(app, "/q/z.c"));
    GPtrArray* all = code_diag_all(app);
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < all->len; i++) {
        CodeDiagEntry* x = g_ptr_array_index(all, i);
        g_string_append_printf(s, "%s %d:%d %s;", x->path, x->diag.line, x->diag.column, x->diag.message);
    }
    g_assert_cmpstr(s->str, ==,
                    "/p/a.c 0:3 task;/p/a.c 0:9 expected ';'\nafter y;/p/a.c 1:0 hint;/p/a.c 1:4 unused *bar*;"
                    "/q/z.c 4:7 closed;");
    g_string_free(s, TRUE);
    g_ptr_array_unref(all);
    code_diag_count(app, tab, &errors, &warnings);
    g_assert_cmpuint(warnings, ==, 2);

    /* Forget the server's; an empty task drops the task's */
    g_string_truncate(log_, 0);
    code_diag_forget(app, "/p/a.c");
    code_diag_forget(app, "/p/a.c"); /* nothing left: not announced */
    g_assert_cmpstr(log_->str, ==, "status;diags;");
    g_assert_true(code_diag_known(app, "/p/a.c"));
    code_diag_set_task(app, NULL);
    g_assert_false(code_diag_known(app, "/p/a.c"));
    ASSERT_RANGES(tab->buffer, "lsp-warning", "");
    all = code_diag_all(app);
    g_assert_cmpuint(all->len, ==, 0);
    g_ptr_array_unref(all);
    g_string_truncate(log_, 0);
    code_diag_set_task(app, NULL); /* nothing before, nothing now: quiet */
    g_assert_cmpstr(log_->str, ==, "");

    code_diag_shutdown(app);
    g_assert_null(app->code_diag);
    g_list_free(app->editors);
    g_object_unref(tab->buffer);
    g_free(tab->path);
    g_free(tab);
    g_string_free(log_, TRUE);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/code_diag/store", test_store);
    return g_test_run();
}
