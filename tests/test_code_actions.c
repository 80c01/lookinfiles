/* Unit tests of code_actions (rust/lookin/src/code/code_actions.rs), with
 * the real code_intel and a fake language server (fake_lsp.h), edits
 * applied for real: the
 * indentation guessed from the buffer; formatting refused without a
 * server, a range sent for a selection (the whole file when the server
 * formats whole files only), the edits applied with the
 * cursor kept on its line, "formatted already", a failure; the actions
 * listed in a popover (number, title, kind; disabled dimmed, last), a number key
 * applies one (its edit, then its command), a disabled one says why, one
 * without edit is resolved first; no actions. Needs a display: skipped
 * without one. */
#include "code/code_actions.h"
#include "code/code_edits.h"
#include "code/code_intel.h"
#include "code/lsp_actions.h"
#include "code/lsp_protocol.h"
#include "display_test.h"
#include "fake_lsp.h"

#include <stdarg.h>
#include <string.h>

static GString* log_;
static gchar* project;

#define CAPS_ALL                                                                                                   \
    "{\"positionEncoding\":\"utf-8\",\"documentFormattingProvider\":true,\"documentRangeFormattingProvider\":true," \
    "\"codeActionProvider\":{\"resolveProvider\":true},\"executeCommandProvider\":{\"commands\":[]}}"

static void on_message(EditorTab* tab, const gchar* message) {
    g_string_append_printf(log_, "message %s: %s;", tab->name, message);
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

typedef struct {
    AppData* app;
    EditorTab* tab;
    GtkWidget* win;
} World;

static World world_new(const gchar* text) {
    World w;
    w.app = g_new0(AppData, 1);
    w.tab = g_new0(EditorTab, 1);
    w.tab->name = g_strdup("main.c");
    w.tab->path = g_build_filename(project, "main.c", NULL);
    w.tab->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(w.tab->buffer, text, -1);
    w.tab->view = gtk_text_view_new_with_buffer(w.tab->buffer);
    w.tab->container = gtk_overlay_new();
    gtk_overlay_set_child(GTK_OVERLAY(w.tab->container), w.tab->view);
    w.app->editors = g_list_append(NULL, w.tab);
    w.win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w.win), 600, 400);
    gtk_window_set_child(GTK_WINDOW(w.win), w.tab->container);
    gtk_window_present(GTK_WINDOW(w.win));
    spin(50);
    g_string_truncate(log_, 0);
    fake_lsp_reset();
    fake_lsp_caps(CAPS_ALL);
    fake_lsp_ready(w.app, w.tab);
    return w;
}

/* The server restarted with capabilities caps */
static void restart(World* w, const gchar* caps) {
    code_intel_shutdown(w->app);
    fake_lsp_reset();
    fake_lsp_caps(caps);
    fake_lsp_ready(w->app, w->tab);
}

/* The nth request of method: its parameters checked to hold each of
 * the NULL-terminated strings, then answered with result (NULL: an error) */
static void answer(const gchar* method, guint nth, const gchar* result, ...) {
    gchar* params = NULL;
    gint64 id = fake_lsp_wait(method, nth, &params);
    va_list ap;
    va_start(ap, result);
    for (const gchar* part = va_arg(ap, const gchar*); part != NULL; part = va_arg(ap, const gchar*)) {
        if (strstr(params, part) == NULL) g_error("%s not in %s", part, params);
    }
    va_end(ap);
    g_free(params);
    fake_lsp_reply(id, result);
}

#define FORMAT "textDocument/formatting"
#define RANGE_FORMAT "textDocument/rangeFormatting"
#define ACTIONS "textDocument/codeAction"
#define RESOLVE "codeAction/resolve"
#define EXECUTE "workspace/executeCommand"
#define POS(l, c) "{\"line\":" #l ",\"character\":" #c "}"

static void world_free(World* w) {
    code_intel_shutdown(w->app);
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(30);
    g_list_free(w->app->editors);
    g_free(w->tab->name);
    g_free(w->tab->path);
    g_object_unref(w->tab->buffer);
    g_free(w->tab);
    g_free(w->app);
}

static gchar* text_of(GtkTextBuffer* buf) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buf, &a, &b);
    return gtk_text_buffer_get_text(buf, &a, &b, TRUE);
}

static void place(World* w, gint line, gint offset) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line_offset(w->tab->buffer, &it, line, offset);
    gtk_text_buffer_place_cursor(w->tab->buffer, &it);
}

static void test_indent(void) {
    if (no_display()) return;
    GtkTextBuffer* buf = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(buf, "a\n    b\n", -1);
    gint size = 0;
    g_assert_true(code_actions_indent_spaces(buf, &size));
    g_assert_cmpint(size, ==, 4);
    gtk_text_buffer_set_text(buf, "a\n\tb\n", -1);
    g_assert_false(code_actions_indent_spaces(buf, &size));
    g_assert_cmpint(size, ==, 8);
    g_assert_true(code_actions_indent_spaces(NULL, &size));
    g_object_unref(buf);
}

static void test_format(void) {
    if (no_display()) return;
    World w = world_new("int  x;\nint y;\n");
    /* No server formats */
    restart(&w, "{\"codeActionProvider\":true}");
    code_actions_format(w.app, w.tab, FALSE, on_message);
    g_assert_cmpstr(log_->str, ==,
                    "message main.c: Formatting requires a running language server that formats this file;");
    /* A selection, the server formats whole files only: the whole file */
    restart(&w, "{\"documentFormattingProvider\":true}");
    GtkTextIter a, b;
    gtk_text_buffer_get_iter_at_line(w.tab->buffer, &a, 0);
    gtk_text_buffer_get_iter_at_line(w.tab->buffer, &b, 1);
    gtk_text_buffer_select_range(w.tab->buffer, &a, &b);
    g_string_truncate(log_, 0);
    code_actions_format(w.app, w.tab, FALSE, on_message);
    answer(FORMAT, 0, "[]", "\"tabSize\":4,\"insertSpaces\":true", NULL);
    FAKE_LSP_SPIN_UNTIL(log_->len > 0);
    g_assert_cmpstr(log_->str, ==, "message main.c: The file is formatted already;");
    /* A range */
    restart(&w, "{\"documentFormattingProvider\":true,\"documentRangeFormattingProvider\":true}");
    g_string_truncate(log_, 0);
    code_actions_format(w.app, w.tab, FALSE, on_message);
    answer(RANGE_FORMAT, 0, "null", "\"start\":" POS(0, 0) ",\"end\":" POS(1, 0), "\"tabSize\":4,\"insertSpaces\":true",
           NULL);
    FAKE_LSP_SPIN_UNTIL(log_->len > 0);
    g_assert_cmpstr(log_->str, ==, "message main.c: The selection is formatted already;");
    /* The whole file: edits applied, the cursor stays on its line */
    place(&w, 1, 5);
    g_string_truncate(log_, 0);
    code_actions_format(w.app, w.tab, TRUE, on_message);
    answer(FORMAT, 0, "[{\"range\":{\"start\":" POS(0, 3) ",\"end\":" POS(0, 5) "},\"newText\":\" \"},"
                      "{\"range\":{\"start\":" POS(1, 0) ",\"end\":" POS(1, 6) "},\"newText\":\"y;\"}]",
           "\"tabSize\":4,\"insertSpaces\":true", NULL);
    FAKE_LSP_SPIN_UNTIL(log_->len > 0);
    g_assert_cmpstr(log_->str, ==, "message main.c: Formatted: 2 changes;");
    gchar* t = text_of(w.tab->buffer);
    g_assert_cmpstr(t, ==, "int x;\ny;\n");
    g_free(t);
    GtkTextIter cur;
    gtk_text_buffer_get_iter_at_mark(w.tab->buffer, &cur, gtk_text_buffer_get_insert(w.tab->buffer));
    g_assert_cmpint(gtk_text_iter_get_line(&cur), ==, 1);
    g_assert_cmpint(gtk_text_iter_get_line_offset(&cur), ==, 2); /* the end of the shorter line */
    /* A failure */
    g_string_truncate(log_, 0);
    code_actions_format(w.app, w.tab, TRUE, on_message);
    answer(FORMAT, 1, NULL, NULL);
    FAKE_LSP_SPIN_UNTIL(log_->len > 0);
    g_assert_cmpstr(log_->str, ==, "message main.c: The language server could not format the file;");
    world_free(&w);
}

/* The actions the server gives */
#define ACTIONS_JSON                                                                                               \
    "[{\"title\":\"Fix\",\"kind\":\"quickfix\",\"edit\":{\"changes\":{}},\"command\":{\"title\":\"Fix\","          \
    "\"command\":\"apply.fix\"}},"                                                                                    \
    "{\"title\":\"Extract\",\"kind\":\"refactor.extract\",\"disabled\":{\"reason\":\"No selection\"}},"           \
    "{\"title\":\"Organize\",\"data\":7}]"

static GtkWidget* popover_of(World* w) {
    for (GtkWidget* c = gtk_widget_get_first_child(w->tab->container); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c) && gtk_widget_get_visible(c)) return c;
    }
    return NULL;
}

static gboolean press(GtkWidget* popover, guint keyval) {
    gboolean handled = FALSE;
    GListModel* list = gtk_widget_observe_controllers(popover);
    for (guint i = 0; i < g_list_model_get_n_items(list) && !handled; i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) g_signal_emit_by_name(c, "key-pressed", keyval, 0, 0, &handled);
        g_object_unref(c);
    }
    g_object_unref(list);
    return handled;
}

/* The labels of the popover's rows: "1 Fix quickfix|2 ..." */
static gchar* rows_of(GtkWidget* popover) {
    GString* s = g_string_new(NULL);
    GtkWidget* box = gtk_popover_get_child(GTK_POPOVER(popover));
    for (GtkWidget* btn = gtk_widget_get_first_child(box); btn != NULL; btn = gtk_widget_get_next_sibling(btn)) {
        if (s->len > 0) g_string_append_c(s, '|');
        GtkWidget* row = gtk_button_get_child(GTK_BUTTON(btn));
        for (GtkWidget* l = gtk_widget_get_first_child(row); l != NULL; l = gtk_widget_get_next_sibling(l)) {
            if (l != gtk_widget_get_first_child(row)) g_string_append_c(s, ' ');
            g_string_append(s, gtk_label_get_text(GTK_LABEL(l)));
        }
        if (gtk_widget_has_css_class(btn, "dim-label")) g_string_append(s, " (dim)");
    }
    return g_string_free(s, FALSE);
}

static guint n_actions; /* code action requests so far */

/* The popover of the actions the server answers (JSON) */
static void show_actions(World* w, const gchar* actions) {
    code_actions_show(w->app, w->tab, on_message);
    answer(ACTIONS, n_actions++, actions, "\"start\":" POS(0, 4) ",\"end\":" POS(0, 4), NULL);
    FAKE_LSP_SPIN_UNTIL(popover_of(w) != NULL || log_->len > 0);
    spin(50);
}

static void test_actions(void) {
    if (no_display()) return;
    World w = world_new("int x;\n");
    n_actions = 0;
    place(&w, 0, 4);
    show_actions(&w, ACTIONS_JSON);
    g_assert_cmpstr(log_->str, ==, "");
    GtkWidget* p = popover_of(&w);
    g_assert_nonnull(p);
    gchar* rows = rows_of(p);
    g_assert_cmpstr(rows, ==, "1 Fix quickfix|2 Organize|3 Extract refactor.extract (dim)"); /* disabled last */
    g_free(rows);
    /* 1: its edit, then its command */
    g_string_truncate(log_, 0);
    g_assert_true(press(p, GDK_KEY_1));
    g_assert_cmpstr(log_->str, ==, "message main.c: Applied: Fix;");
    gchar* params = NULL;
    fake_lsp_wait(EXECUTE, 0, &params);
    g_assert_nonnull(strstr(params, "\"command\":\"apply.fix\""));
    g_free(params);
    spin(50);
    g_assert_null(popover_of(&w));
    /* 3: disabled */
    show_actions(&w, ACTIONS_JSON);
    p = popover_of(&w);
    g_string_truncate(log_, 0);
    g_assert_true(press(p, GDK_KEY_KP_3));
    g_assert_cmpstr(log_->str, ==, "message main.c: Not available: No selection;");
    spin(50);
    /* 2: resolved first; some files failed */
    show_actions(&w, ACTIONS_JSON);
    p = popover_of(&w);
    g_string_truncate(log_, 0);
    g_assert_false(press(p, GDK_KEY_a));
    g_assert_true(press(p, GDK_KEY_2));
    g_assert_cmpstr(log_->str, ==, "");
    answer(RESOLVE, 0,
           "{\"title\":\"Organize\",\"edit\":{\"changes\":{\"file:///nonexistent-code-actions-test/main.c\":"
           "[{\"range\":{\"start\":" POS(0, 0) ",\"end\":" POS(0, 0) "},\"newText\":\"x\"}]}}}",
           "\"title\":\"Organize\"", "\"data\":7", NULL);
    FAKE_LSP_SPIN_UNTIL(strstr(log_->str, "could not") != NULL); /* written in the background */
    g_assert_cmpstr(log_->str, ==,
                    "message main.c: Applied: Organize;message main.c: 1 file could not be changed;");
    /* Resolved to nothing */
    spin(50);
    show_actions(&w, ACTIONS_JSON);
    p = popover_of(&w);
    press(p, GDK_KEY_2);
    g_string_truncate(log_, 0);
    answer(RESOLVE, 1, NULL, NULL);
    FAKE_LSP_SPIN_UNTIL(log_->len > 0);
    g_assert_cmpstr(log_->str, ==, "message main.c: The language server gave no change for this action;");
    spin(50);
    /* None */
    g_string_truncate(log_, 0);
    show_actions(&w, "[]");
    g_assert_cmpstr(log_->str, ==, "message main.c: No code actions here;");
    g_assert_null(popover_of(&w));
    /* No server */
    restart(&w, "{\"documentFormattingProvider\":true,\"documentRangeFormattingProvider\":true}");
    g_string_truncate(log_, 0);
    code_actions_show(w.app, w.tab, on_message);
    g_assert_cmpstr(log_->str, ==, "message main.c: Code actions require a running language server;");
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    fake_lsp_init("clangd", "c");
    project = g_dir_make_tmp("code-actions-test-XXXXXX", NULL);
    log_ = g_string_new(NULL);
    g_test_add_func("/code_actions/indent", test_indent);
    g_test_add_func("/code_actions/format", test_format);
    g_test_add_func("/code_actions/actions", test_actions);
    gint rc = g_test_run();
    fake_lsp_cleanup();
    g_rmdir(project);
    return rc;
}
