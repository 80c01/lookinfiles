/* Unit tests of code_actions (rust/lookin/src/code/code_actions.rs), with
 * the language server faked (code_intel_supports, code_intel_format,
 * code_intel_code_actions, code_intel_resolve_action and
 * code_intel_execute_command wrapped), edits applied for real: the
 * indentation guessed from the buffer; formatting refused without a
 * server, a range sent for a selection (the whole file when the server
 * formats whole files only), the edits applied with the
 * cursor kept on its line, "formatted already", a failure; the actions
 * listed in a popover (number, title, kind; disabled dimmed), a number key
 * applies one (its edit, then its command), a disabled one says why, one
 * without edit is resolved first; no actions. Needs a display: skipped
 * without one. */
#include "code/code_actions.h"
#include "code/code_edits.h"
#include "code/code_intel.h"
#include "code/lsp_actions.h"
#include "code/lsp_protocol.h"
#include "display_test.h"

#include <string.h>

static GString* log_;
static guint supports_mask;
static CodeIntelEditsFunc format_func;
static gpointer format_data;
static CodeIntelActionsFunc actions_func;
static gpointer actions_data;
static CodeIntelActionFunc resolve_func;
static gpointer resolve_data;

gboolean __wrap_code_intel_supports(AppData* app, EditorTab* tab, CodeIntelFeature feature);
gboolean __wrap_code_intel_supports(AppData* app, EditorTab* tab, CodeIntelFeature feature) {
    (void)app;
    (void)tab;
    return (supports_mask & (1u << feature)) != 0;
}

gboolean __wrap_code_intel_format(AppData* app, EditorTab* tab, gint sl, gint si, gint el, gint ei, gint tab_size,
                                  gboolean insert_spaces, CodeIntelEditsFunc func, gpointer data);
gboolean __wrap_code_intel_format(AppData* app, EditorTab* tab, gint sl, gint si, gint el, gint ei, gint tab_size,
                                  gboolean insert_spaces, CodeIntelEditsFunc func, gpointer data) {
    (void)app;
    (void)tab;
    g_string_append_printf(log_, "format %d:%d-%d:%d %d %d;", sl, si, el, ei, tab_size, insert_spaces);
    format_func = func;
    format_data = data;
    return TRUE;
}

gboolean __wrap_code_intel_code_actions(AppData* app, EditorTab* tab, gint sl, gint si, gint el, gint ei,
                                        CodeIntelActionsFunc func, gpointer data);
gboolean __wrap_code_intel_code_actions(AppData* app, EditorTab* tab, gint sl, gint si, gint el, gint ei,
                                        CodeIntelActionsFunc func, gpointer data) {
    (void)app;
    (void)tab;
    g_string_append_printf(log_, "actions %d:%d-%d:%d;", sl, si, el, ei);
    actions_func = func;
    actions_data = data;
    return TRUE;
}

gboolean __wrap_code_intel_resolve_action(AppData* app, EditorTab* tab, const LspCodeAction* action,
                                          CodeIntelActionFunc func, gpointer data);
gboolean __wrap_code_intel_resolve_action(AppData* app, EditorTab* tab, const LspCodeAction* action,
                                          CodeIntelActionFunc func, gpointer data) {
    (void)app;
    (void)tab;
    g_string_append_printf(log_, "resolve %s;", action->title);
    resolve_func = func;
    resolve_data = data;
    return TRUE;
}

gboolean __wrap_code_intel_execute_command(AppData* app, EditorTab* tab, const gchar* command, const gchar* arguments);
gboolean __wrap_code_intel_execute_command(AppData* app, EditorTab* tab, const gchar* command, const gchar* arguments) {
    (void)app;
    (void)tab;
    g_string_append_printf(log_, "execute %s %s;", command, arguments != NULL ? arguments : "-");
    return TRUE;
}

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
    w.tab->path = g_strdup("/p/main.c");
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
    supports_mask = 7;
    return w;
}

static void world_free(World* w) {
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
    supports_mask = 4;
    code_actions_format(w.app, w.tab, FALSE, on_message);
    g_assert_cmpstr(log_->str, ==,
                    "message main.c: Formatting requires a running language server that formats this file;");
    /* A selection, the server formats whole files only: the whole file */
    supports_mask = 1;
    GtkTextIter a, b;
    gtk_text_buffer_get_iter_at_line(w.tab->buffer, &a, 0);
    gtk_text_buffer_get_iter_at_line(w.tab->buffer, &b, 1);
    gtk_text_buffer_select_range(w.tab->buffer, &a, &b);
    g_string_truncate(log_, 0);
    code_actions_format(w.app, w.tab, FALSE, on_message);
    g_assert_cmpstr(log_->str, ==, "format -1:0-0:0 4 1;");
    format_func(w.app, w.tab, TRUE, NULL, TRUE, format_data);
    g_assert_cmpstr(log_->str, ==, "format -1:0-0:0 4 1;message main.c: The file is formatted already;");
    /* A range */
    supports_mask = 3;
    g_string_truncate(log_, 0);
    code_actions_format(w.app, w.tab, FALSE, on_message);
    g_assert_cmpstr(log_->str, ==, "format 0:0-1:0 4 1;");
    format_func(w.app, w.tab, TRUE, NULL, TRUE, format_data);
    g_assert_cmpstr(log_->str, ==, "format 0:0-1:0 4 1;message main.c: The selection is formatted already;");
    /* The whole file: edits applied, the cursor stays on its line */
    place(&w, 1, 5);
    g_string_truncate(log_, 0);
    code_actions_format(w.app, w.tab, TRUE, on_message);
    g_assert_cmpstr(log_->str, ==, "format -1:0-0:0 4 1;");
    GPtrArray* edits = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_text_edit_free);
    LspTextEdit* e = g_new0(LspTextEdit, 1);
    e->start_line = 0;
    e->start_col = 3;
    e->end_line = 0;
    e->end_col = 5;
    e->new_text = g_strdup(" ");
    g_ptr_array_add(edits, e);
    e = g_new0(LspTextEdit, 1);
    e->start_line = 1;
    e->start_col = 0;
    e->end_line = 1;
    e->end_col = 6;
    e->new_text = g_strdup("y;");
    g_ptr_array_add(edits, e);
    g_string_truncate(log_, 0);
    format_func(w.app, w.tab, TRUE, edits, TRUE, format_data);
    g_ptr_array_unref(edits);
    g_assert_cmpstr(log_->str, ==, "message main.c: Formatted: 2 changes;");
    gchar* t = text_of(w.tab->buffer);
    g_assert_cmpstr(t, ==, "int x;\ny;\n");
    g_free(t);
    GtkTextIter cur;
    gtk_text_buffer_get_iter_at_mark(w.tab->buffer, &cur, gtk_text_buffer_get_insert(w.tab->buffer));
    g_assert_cmpint(gtk_text_iter_get_line(&cur), ==, 1);
    g_assert_cmpint(gtk_text_iter_get_line_offset(&cur), ==, 2); /* the end of the shorter line */
    /* A failure */
    code_actions_format(w.app, w.tab, TRUE, on_message);
    g_string_truncate(log_, 0);
    format_func(w.app, w.tab, FALSE, NULL, TRUE, format_data);
    g_assert_cmpstr(log_->str, ==, "message main.c: The language server could not format the file;");
    world_free(&w);
}

/* When set, an action's edit changes this file (missing: it fails) */
static const gchar* edit_missing;

static LspCodeAction* action_new(const gchar* title, const gchar* kind, const gchar* disabled, gboolean edit,
                                 const gchar* command) {
    LspCodeAction* a = g_new0(LspCodeAction, 1);
    a->title = g_strdup(title);
    a->kind = g_strdup(kind);
    a->disabled = g_strdup(disabled);
    if (edit) {
        a->edit = g_new0(LspWorkspaceEdit, 1);
        a->edit->files = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_file_edits_free);
        if (edit_missing != NULL) { /* one edit of a file that cannot be changed */
            LspFileEdits* fe = g_new0(LspFileEdits, 1);
            fe->path = g_strdup(edit_missing);
            fe->edits = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_text_edit_free);
            LspTextEdit* te = g_new0(LspTextEdit, 1);
            te->new_text = g_strdup("x");
            g_ptr_array_add(fe->edits, te);
            g_ptr_array_add(a->edit->files, fe);
        }
    }
    a->command = g_strdup(command);
    a->json = g_strdup("{}");
    return a;
}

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

static void show_actions(World* w, GPtrArray* actions) {
    code_actions_show(w->app, w->tab, on_message);
    actions_func(w->app, w->tab, actions, TRUE, actions_data);
    spin(50);
}

static void test_actions(void) {
    if (no_display()) return;
    World w = world_new("int x;\n");
    place(&w, 0, 4);
    GPtrArray* actions = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_code_action_free);
    g_ptr_array_add(actions, action_new("Fix", "quickfix", NULL, TRUE, "apply.fix"));
    g_ptr_array_add(actions, action_new("Extract", "refactor.extract", "No selection", FALSE, NULL));
    g_ptr_array_add(actions, action_new("Organize", NULL, NULL, FALSE, NULL));
    show_actions(&w, actions);
    g_assert_cmpstr(log_->str, ==, "actions 0:4-0:4;");
    GtkWidget* p = popover_of(&w);
    g_assert_nonnull(p);
    gchar* rows = rows_of(p);
    g_assert_cmpstr(rows, ==, "1 Fix quickfix|2 Extract refactor.extract (dim)|3 Organize");
    g_free(rows);
    /* 1: its edit, then its command */
    g_string_truncate(log_, 0);
    g_assert_true(press(p, GDK_KEY_1));
    g_assert_cmpstr(log_->str, ==, "message main.c: Applied: Fix;execute apply.fix -;");
    spin(50);
    g_assert_null(popover_of(&w));
    /* 2: disabled */
    show_actions(&w, actions);
    p = popover_of(&w);
    g_string_truncate(log_, 0);
    g_assert_true(press(p, GDK_KEY_KP_2));
    g_assert_cmpstr(log_->str, ==, "message main.c: Not available: No selection;");
    spin(50);
    /* 3: resolved first; some files failed */
    show_actions(&w, actions);
    p = popover_of(&w);
    g_string_truncate(log_, 0);
    g_assert_false(press(p, GDK_KEY_a));
    g_assert_true(press(p, GDK_KEY_3));
    g_assert_cmpstr(log_->str, ==, "resolve Organize;");
    edit_missing = "/nonexistent-code-actions-test/main.c";
    LspCodeAction* resolved = action_new("Organize", NULL, NULL, TRUE, NULL);
    edit_missing = NULL;
    resolve_func(w.app, w.tab, resolved, FALSE, resolve_data);
    lsp_code_action_free(resolved);
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC; /* written in the background */
    while (strstr(log_->str, "could not") == NULL && g_get_monotonic_time() < end) spin(10);
    g_assert_cmpstr(log_->str, ==,
                    "resolve Organize;message main.c: Applied: Organize;message main.c: 1 file could "
                    "not be changed;");
    /* Resolved to nothing */
    spin(50);
    show_actions(&w, actions);
    p = popover_of(&w);
    press(p, GDK_KEY_3);
    g_string_truncate(log_, 0);
    resolve_func(w.app, w.tab, NULL, TRUE, resolve_data);
    g_assert_cmpstr(log_->str, ==, "message main.c: The language server gave no change for this action;");
    spin(50);
    g_ptr_array_unref(actions);
    /* None */
    g_string_truncate(log_, 0);
    actions = g_ptr_array_new();
    show_actions(&w, actions);
    g_ptr_array_unref(actions);
    g_assert_cmpstr(log_->str, ==, "actions 0:4-0:4;message main.c: No code actions here;");
    g_assert_null(popover_of(&w));
    /* No server */
    supports_mask = 3;
    g_string_truncate(log_, 0);
    code_actions_show(w.app, w.tab, on_message);
    g_assert_cmpstr(log_->str, ==, "message main.c: Code actions require a running language server;");
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    log_ = g_string_new(NULL);
    g_test_add_func("/code_actions/indent", test_indent);
    g_test_add_func("/code_actions/format", test_format);
    g_test_add_func("/code_actions/actions", test_actions);
    return g_test_run();
}
