/* Unit tests of code_help (rust/lookin/src/code/code_help.rs), with the
 * language server faked (code_intel_hover, code_intel_signature and
 * code_intel_signature_triggers wrapped; the index looks in a project on
 * disk; the problems stored in code_diag): help on a word shows the server's hover (its
 * headings flattened, "#" without a space kept), or the index's declaration, documentation, kind
 * and place when the server has none; nothing found, no identifier, a text
 * file are said; a problem at the place comes first or alone; a stale
 * answer is ignored; signature help shows the label with the active
 * parameter and the overloads, as a message in Emacs mode; outside a call
 * it is said; Escape hides the card; a trigger character asks after the
 * delay. Needs a display: skipped without one. */
#include "code/code_help.h"
#include "code/code_diag.h"
#include "code/code_intel.h"
#include "code/lsp_protocol.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static GString* log_;
static gboolean hover_on, signature_on;
static CodeIntelTextFunc hover_func;
static gpointer hover_data;
static CodeIntelSignatureFunc sig_func;
static gpointer sig_data;
/* A project on disk for the index: src/a.c defines add() */
static gchar* project;

gboolean __wrap_code_intel_hover(AppData* app, EditorTab* tab, gint line, gint index, CodeIntelTextFunc func,
                                 gpointer data);
gboolean __wrap_code_intel_hover(AppData* app, EditorTab* tab, gint line, gint index, CodeIntelTextFunc func,
                                 gpointer data) {
    (void)app;
    (void)tab;
    g_string_append_printf(log_, "hover %d:%d;", line, index);
    hover_func = func;
    hover_data = data;
    return hover_on;
}

gboolean __wrap_code_intel_signature(AppData* app, EditorTab* tab, gint line, gint index,
                                     CodeIntelSignatureFunc func, gpointer data);
gboolean __wrap_code_intel_signature(AppData* app, EditorTab* tab, gint line, gint index,
                                     CodeIntelSignatureFunc func, gpointer data) {
    (void)app;
    (void)tab;
    g_string_append_printf(log_, "signature %d:%d;", line, index);
    sig_func = func;
    sig_data = data;
    return signature_on;
}

const gchar* __wrap_code_intel_signature_triggers(AppData* app, EditorTab* tab);
const gchar* __wrap_code_intel_signature_triggers(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
    return "(,";
}

static void on_message(EditorTab* tab, const gchar* message) {
    (void)tab;
    g_string_append_printf(log_, "message %s;", message);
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
    w->tab->path = g_build_filename(project, name, NULL);
    w->tab->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(w->tab->buffer, text, -1);
    w->tab->view = gtk_text_view_new_with_buffer(w->tab->buffer);
    g_object_ref_sink(w->tab->view);
    w->tab->container = gtk_overlay_new();
    gtk_overlay_set_child(GTK_OVERLAY(w->tab->container), w->tab->view);
    w->app->editors = g_list_append(NULL, w->tab);
    w->win = display_test_window(w->tab->container);
    gtk_widget_grab_focus(w->tab->view);
    gint64 until = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    while (!gtk_widget_has_focus(w->tab->view) && g_get_monotonic_time() < until) {
        gtk_window_present(GTK_WINDOW(w->win));
        g_main_context_iteration(NULL, FALSE);
    }
    log_ = g_string_new(NULL);
    hover_on = TRUE;
    signature_on = TRUE;
    hover_func = NULL;
    sig_func = NULL;
    code_help_attach(w->app, w->tab, on_message);
}

/* A problem over the whole first line (code_diag, the real one), or none */
static void set_diag(World* w, LspSeverity severity, const gchar* message) {
    if (message == NULL) {
        code_diag_forget(w->app, w->tab->path);
        return;
    }
    GPtrArray* diags = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_diagnostic_free);
    LspDiagnostic* d = g_new0(LspDiagnostic, 1);
    d->end_column = 40;
    d->severity = severity;
    d->message = g_strdup(message);
    g_ptr_array_add(diags, d);
    code_diag_store(w->app, w->tab->path, w->tab->buffer, diags);
}

static void world_free(World* w) {
    code_diag_shutdown(w->app);
    code_help_detach(w->tab);
    gtk_window_destroy(GTK_WINDOW(w->win));
    g_list_free(w->app->editors);
    g_object_unref(w->tab->view);
    g_object_unref(w->tab->buffer);
    /* tab and app leak: the view's data may still point at them */
    g_string_free(log_, TRUE);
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

/* The card's text */
static gchar* card(World* w) {
    GtkWidget* scroll = gtk_popover_get_child(GTK_POPOVER(popover_of(w)));
    GtkWidget* text = gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(scroll));
    if (GTK_IS_VIEWPORT(text)) text = gtk_viewport_get_child(GTK_VIEWPORT(text));
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(text));
    GtkTextIter x, y;
    gtk_text_buffer_get_bounds(b, &x, &y);
    return gtk_text_buffer_get_text(b, &x, &y, TRUE);
}

#define ASSERT_CARD(w, expected)                                                                                       \
    do {                                                                                                               \
        gchar* c_ = card(w);                                                                                           \
        g_assert_cmpstr(c_, ==, expected);                                                                             \
        g_free(c_);                                                                                                    \
    } while (0)

static const gchar* const CODE = "int add(int a, int b);\nint main(void) {\n    return add(1, 2);\n}\n";

/* Waits for the index (the real code_nav_find(), in a worker) to answer:
 * the card shown or a message said */
static void wait_index(World* w) {
    gint64 until = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!shown(w) && strstr(log_->str, "message") == NULL && g_get_monotonic_time() < until) {
        g_main_context_iteration(NULL, FALSE);
    }
}

static void test_help(void) {
    if (no_display()) return;
    World w;
    world_new(&w, "main.c", CODE);
    cursor_at(&w, 5); /* "add" */
    code_help_show(w.app, w.tab);
    g_assert_cmpstr(log_->str, ==, "hover 0:4;");
    g_assert_false(shown(&w));
    CodeIntelTextFunc f = hover_func;
    f(w.app, w.tab, "# Adds\ntwo *numbers*", hover_data);
    g_assert_true(shown(&w));
    ASSERT_CARD(&w, "Adds two numbers"); /* the heading as a bold line of the paragraph */
    /* Escape hides; a modifier does not */
    code_help_on_key(w.tab, GDK_KEY_Shift_L);
    g_assert_true(shown(&w));
    code_help_on_key(w.tab, GDK_KEY_Escape);
    g_assert_false(shown(&w));
    /* "#" without a space is no heading */
    g_string_truncate(log_, 0);
    code_help_show(w.app, w.tab);
    f = hover_func;
    f(w.app, w.tab, "#include it", hover_data);
    ASSERT_CARD(&w, "#include it");
    code_help_on_key(w.tab, GDK_KEY_Escape);

    /* No hover: the index, its declaration and documentation, then what and where */
    g_string_truncate(log_, 0);
    code_help_show(w.app, w.tab);
    f = hover_func;
    f(w.app, w.tab, NULL, hover_data);
    g_assert_cmpstr(log_->str, ==, "hover 0:4;");
    wait_index(&w);
    g_assert_true(shown(&w));
    /* The code block keeps its padding lines */
    ASSERT_CARD(&w, " \nint add(int a, int b)\n \n\nAdds *two*.\n\nfunction · src/a.c:5");

    /* Nothing found: said */
    code_help_on_key(w.tab, GDK_KEY_Escape);
    gtk_text_buffer_set_text(w.tab->buffer, "int x = sub(1);\n", -1);
    cursor_at(&w, 9); /* "sub" */
    g_string_truncate(log_, 0);
    code_help_show(w.app, w.tab);
    f = hover_func;
    f(w.app, w.tab, NULL, hover_data);
    wait_index(&w);
    g_assert_cmpstr(log_->str, ==, "hover 0:8;message No information found for sub;");
    gtk_text_buffer_set_text(w.tab->buffer, CODE, -1);
    cursor_at(&w, 5);

    /* A stale answer (asked again meanwhile) is ignored */
    code_help_show(w.app, w.tab);
    CodeIntelTextFunc stale = hover_func;
    gpointer stale_data = hover_data;
    code_help_show(w.app, w.tab);
    stale(w.app, w.tab, "stale", stale_data);
    g_assert_false(shown(&w));

    /* A problem here comes first */
    set_diag(&w, LSP_SEVERITY_ERROR, "bad");
    code_help_show(w.app, w.tab);
    f = hover_func;
    f(w.app, w.tab, "Hover", hover_data);
    ASSERT_CARD(&w, "error: bad\n\n\n \n\n\nHover"); /* then the rule */

    /* No identifier: said, or the problem alone */
    set_diag(&w, LSP_SEVERITY_ERROR, NULL);
    g_string_truncate(log_, 0);
    cursor_at(&w, 14); /* the space after "," */
    code_help_show(w.app, w.tab);
    g_assert_cmpstr(log_->str, ==, "message No identifier under the cursor;");
    set_diag(&w, LSP_SEVERITY_WARNING, "here");
    code_help_show(w.app, w.tab);
    g_assert_true(shown(&w));
    ASSERT_CARD(&w, "warning: here");
    world_free(&w);

    /* A text file */
    world_new(&w, "notes.txt", "word\n");
    code_help_show(w.app, w.tab);
    g_assert_cmpstr(log_->str, ==, "message No code information for this file type;");
    world_free(&w);
}

static void test_signature(void) {
    if (no_display()) return;
    World w;
    world_new(&w, "main.c", CODE);
    cursor_at(&w, 58); /* after "add(1, " */
    code_help_signature(w.app, w.tab);
    g_assert_cmpstr(log_->str, ==, "signature 2:18;");
    LspSignature sig = {.label = "int add(int a, int b)", .documentation = NULL, .param_start = 15, .param_end = 20,
                        .count = 2};
    CodeIntelSignatureFunc f = sig_func;
    f(w.app, w.tab, &sig, sig_data);
    g_assert_true(shown(&w));
    ASSERT_CARD(&w, "int add(int a, int b)  (1 of 2)");

    /* Emacs: a message, the parameter in brackets */
    w.tab->mode = EDITOR_MODE_EMACS;
    g_string_truncate(log_, 0);
    code_help_signature(w.app, w.tab);
    f = sig_func;
    f(w.app, w.tab, &sig, sig_data);
    g_assert_cmpstr(log_->str, ==, "signature 2:18;message int add(int a, [int b]);");
    w.tab->mode = EDITOR_MODE_NOTEPAD;

    /* No server: the index's signature, the argument in bold */
    code_help_on_key(w.tab, GDK_KEY_Escape);
    signature_on = FALSE;
    g_string_truncate(log_, 0);
    code_help_signature(w.app, w.tab);
    g_assert_cmpstr(log_->str, ==, "signature 2:18;");
    wait_index(&w);
    ASSERT_CARD(&w, "int add(int a, int b)\n\nAdds *two*.");

    /* Outside a call: said */
    g_string_truncate(log_, 0);
    cursor_at(&w, 2);
    code_help_signature(w.app, w.tab);
    g_assert_cmpstr(log_->str, ==, "message The cursor is not in a function call;");

    /* A trigger character asks after the delay */
    signature_on = TRUE;
    cursor_at(&w, 58); /* after "add(1, " */
    g_string_truncate(log_, 0);
    gtk_text_buffer_insert_at_cursor(w.tab->buffer, ",", -1);
    g_assert_cmpstr(log_->str, ==, "");
    wait_ms(250);
    g_assert_cmpstr(log_->str, ==, "signature 2:19;");
    world_free(&w);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/code_help/help", test_help);
    g_test_add_func("/code_help/signature", test_signature);
    project = g_dir_make_tmp("code-help-XXXXXX", NULL);
    gchar* git = g_build_filename(project, ".git", NULL);
    g_mkdir(git, 0755);
    gchar* src = g_build_filename(project, "src", NULL);
    g_mkdir(src, 0755);
    gchar* a = g_build_filename(src, "a.c", NULL);
    g_file_set_contents(a, "#include <stdio.h>\n\nstatic int unused;\n/* Adds *two*. */\nint add(int a, int b) {\n"
                           "    return a + b;\n}\n", -1, NULL);
    int rc = g_test_run();
    g_remove(a);
    g_rmdir(src);
    g_rmdir(git);
    g_rmdir(project);
    g_free(a);
    g_free(src);
    g_free(git);
    g_free(project);
    return rc;
}
