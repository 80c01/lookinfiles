/* Differential test of editor_mx (tools/rust_difftest.sh
 * src/editor/editor_mx.c), on the frame of gtk_side.h.
 *
 * Each round: an AppData with a window holding the preview notebook, one
 * editor tab in it (a view on a buffer, a random selection or cursor) on a C file, a Markdown file, a
 * text file of a small project, or a buffer without a file; no language
 * server. Random steps: editor_mx_is_code() of a command name (each of the
 * list, near misses, upper case, NULL) and of every name of the list, editor_mx_run_code() of one (NULL
 * tab or command too), editor_mx_run_ex() of an Ex name (each of the list,
 * near misses, NULL). The code navigation modules they call are the real
 * ones (Rust on both sides); editor_tagbar_toggle() and
 * editor_mode_message() are fakes (wrapped, still C) recording their
 * calls. Compared after each step: the return values, the calls of the
 * fakes, code_intel_supports() (answering yes or no at random),
 * code_intel_format() and code_intel_provides() (fakes too: the calls the
 * code modules make for each command), the window's widget tree (dialogs, popovers, the Problems page);
 * then the dialogs dismissed and the popovers popped down. Every message
 * logged.
 *
 * Build: EXTRA_LDFLAGS="-Wl,--wrap=editor_tagbar_toggle -Wl,--wrap=editor_mode_message
 *   -Wl,--wrap=code_intel_supports -Wl,--wrap=code_intel_format -Wl,--wrap=code_intel_provides"
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "editor/editor_mx.h"
#include "code/code_intel.h"
#include "editor/editor.h"
#include "editor/editor_tagbar.h"
#include "widgets/dialog.h"
#include "gtk_side.h"

gboolean c_editor_mx_is_code(const gchar* cmd);
void c_editor_mx_run_code(EditorTab* tab, const gchar* cmd);
gboolean c_editor_mx_run_ex(EditorTab* tab, const gchar* name);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static EditorTab* the_tab;

void __wrap_editor_tagbar_toggle(AppData* app, EditorTab* tab, CodeNavMessageFunc message);
void __wrap_editor_tagbar_toggle(AppData* app, EditorTab* tab, CodeNavMessageFunc message) {
    (void)app;
    g_string_append_printf(events, "[tagbar %s msg %s]", tab == the_tab ? "tab" : "other",
                           message == editor_mode_message ? "mode" : message == NULL ? "NULL" : "other");
}

void __wrap_editor_mode_message(EditorTab* tab, const gchar* msg);
void __wrap_editor_mode_message(EditorTab* tab, const gchar* msg) {
    g_string_append_printf(events, "[message %s: %s]", tab == the_tab ? "tab" : "other", msg ? msg : "(null)");
}

static gboolean supports; /* code_intel_supports() answers */

gboolean __wrap_code_intel_supports(AppData* app, EditorTab* tab, CodeIntelFeature feature);
gboolean __wrap_code_intel_supports(AppData* app, EditorTab* tab, CodeIntelFeature feature) {
    (void)app;
    g_string_append_printf(events, "[supports %s %d -> %d]", tab == the_tab ? "tab" : "other", feature, supports);
    return supports;
}

gboolean __wrap_code_intel_format(AppData* app, EditorTab* tab, gint start_line, gint start_index, gint end_line,
                                  gint end_index, gint tab_size, gboolean insert_spaces, CodeIntelEditsFunc func,
                                  gpointer data);
gboolean __wrap_code_intel_format(AppData* app, EditorTab* tab, gint start_line, gint start_index, gint end_line,
                                  gint end_index, gint tab_size, gboolean insert_spaces, CodeIntelEditsFunc func,
                                  gpointer data) {
    (void)app;
    (void)func;
    (void)data;
    g_string_append_printf(events, "[format %s %d:%d-%d:%d size %d spaces %d]", tab == the_tab ? "tab" : "other",
                           start_line, start_index, end_line, end_index, tab_size, insert_spaces);
    return FALSE;
}

gboolean __wrap_code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider);
gboolean __wrap_code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider) {
    (void)app;
    g_string_append_printf(events, "[provides %s %d %s]", tab == the_tab ? "tab" : "other", when, provider);
    return FALSE;
}

static const gchar* const COMMANDS[] = {
    "imenu-list", "imenu-list-smart-toggle", "flymake-show-buffer-diagnostics", "lsp-rename",
    "lsp-format-buffer", "lsp-format-region", "lsp-execute-code-action", "lsp-find-implementation",
    "lsp-find-type-definition", "imenu-listx", "imenu-lis", "flymake-", "flymake-x", "lsp-find-", "lsp-find-x",
    "lsp-format-", "lsp-format-x", "LSP-RENAME", " lsp-rename", "lsp-rename ", "", "save-buffer", "lsp-renam",
};
static const gchar* const NAMES[] = {
    "Symbols", "WSymbols", "TagbarToggle", "References", "Problems", "Rename", "Format", "CodeAction",
    "Implementation", "TypeDefinition", "symbols", "Symbol", "Tagbar", "Refs", "", "T", "I", "Formatx", "w",
};

static gchar* project;

static void make_project(void) {
    project = g_build_filename(gtk_side_dir, "project", NULL);
    g_mkdir_with_parents(project, 0755);
    gchar* git = g_build_filename(project, ".git", NULL);
    g_mkdir_with_parents(git, 0755);
    g_free(git);
    const gchar* files[][2] = {
        {"main.c", "#include <stdio.h>\n\nstatic int helper(int x) {\n    return x * 2;\n}\n\nint main(void) {\n    printf(\"%d\\n\", helper(2));\n    return 0;\n}\n"},
        {"notes.md", "# Title\n\nSome text.\n\n## Section\n\nMore text.\n"},
        {"plain.txt", "just some words\nand another line\n"},
    };
    for (guint i = 0; i < G_N_ELEMENTS(files); i++) {
        gchar* p = g_build_filename(project, files[i][0], NULL);
        g_file_set_contents(p, files[i][1], -1, NULL);
        g_free(p);
    }
}

static void close_all(GtkWidget* win) {
    for (gint i = 0; i < 5 && app_dialog_is_open(GTK_WINDOW(win)); i++) {
        app_dialog_dismiss_top(GTK_WINDOW(win));
        gtk_side_wait(NULL, 5);
    }
    gint n = 0;
    GtkWidget* p;
    while ((p = widget_dump_nth(win, GTK_TYPE_POPOVER, n++)) != NULL) {
        if (gtk_widget_get_visible(p)) gtk_popover_popdown(GTK_POPOVER(p));
    }
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    make_project();
    for (guint round = 0; round < rounds; round++) {
        AppData* app = g_new0(AppData, 1);
        app->base_dir = g_strdup(project);
        app->buffer = gtk_text_buffer_new(NULL);
        GtkWidget* win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 700, 500);
        app->window = GTK_WINDOW(win);
        app->notebook = gtk_notebook_new();
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
        gtk_window_set_child(GTK_WINDOW(win), app->notebook);
        EditorTab* tab = g_new0(EditorTab, 1);
        the_tab = tab;
        tab->app = app;
        static const gchar* const FILES[] = {"main.c", "notes.md", "plain.txt", NULL};
        const gchar* file = FILES[gtk_side_pick(4)];
        gchar* contents = NULL;
        if (file != NULL) {
            tab->path = g_build_filename(project, file, NULL);
            tab->name = g_strdup(file);
            g_file_get_contents(tab->path, &contents, NULL, NULL);
        } else {
            tab->name = g_strdup("*scratch*");
            tab->is_buffer = TRUE;
            contents = g_strdup("scratch words\n");
        }
        tab->buffer = gtk_text_buffer_new(NULL);
        gtk_text_buffer_set_text(tab->buffer, contents, -1);
        g_free(contents);
        GtkTextIter it;
        gtk_text_buffer_get_iter_at_offset(tab->buffer, &it, gtk_side_pick(30));
        gtk_text_buffer_place_cursor(tab->buffer, &it);
        tab->view = gtk_text_view_new_with_buffer(tab->buffer);
        tab->scroll = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(tab->scroll), tab->view);
        tab->container = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_vexpand(tab->scroll, TRUE);
        gtk_box_append(GTK_BOX(tab->container), tab->scroll);
        tab->nb = app->notebook;
        tab->tab_label = gtk_label_new(tab->name);
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), tab->container, tab->tab_label);
        gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 1);
        app->editors = g_list_append(app->editors, tab);
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_wait(win, 50);
        gint steps = 4 + gtk_side_pick(8);
        for (gint i = 0; i < steps; i++) {
            GString* s = g_string_new(NULL);
            gint what = gtk_side_pick(3);
            EditorTab* t = gtk_side_pick(15) == 0 ? NULL : tab;
            supports = gtk_side_pick(2);
            GtkTextIter sa, sb;
            gtk_text_buffer_get_iter_at_offset(tab->buffer, &sa, gtk_side_pick(40));
            gtk_text_buffer_get_iter_at_offset(tab->buffer, &sb, gtk_side_pick(3) == 0 ? gtk_side_pick(40) : gtk_text_iter_get_offset(&sa));
            gtk_text_buffer_select_range(tab->buffer, &sa, &sb);
            static const gchar* const FIND[] = {"lsp-find-implementation", "lsp-find-type-definition", "Implementation",
                                                "TypeDefinition"};
            const gchar* arg = gtk_side_pick(20) == 0 ? NULL
                               : gtk_side_pick(4) == 0 ? FIND[(what == 2 ? 2 : 0) + gtk_side_pick(2)]
                               : what == 2 ? GTK_SIDE_SOME(NAMES) : GTK_SIDE_SOME(COMMANDS);
            g_string_append_printf(s, "file %s step %d tab %s arg '%s': ", file ? file : "(buffer)", what,
                                   t ? "set" : "NULL", arg ? arg : "(null)");
            if (what == 0) {
                g_string_append_printf(s, "is_code %d all ", CALL(editor_mx_is_code)(arg));
                for (guint c = 0; c < G_N_ELEMENTS(COMMANDS); c++) {
                    g_string_append_printf(s, "%d", CALL(editor_mx_is_code)(COMMANDS[c]));
                }
            } else if (what == 1) {
                CALL(editor_mx_run_code)(t, arg);
                g_string_append(s, "run_code");
            } else {
                g_string_append_printf(s, "run_ex %d", CALL(editor_mx_run_ex)(t, arg));
            }
            gtk_side_wait(win, 40);
            gchar* dump = widget_dump(win);
            g_string_append_printf(s, "\n%s\n%s", events->str, dump);
            g_free(dump);
            g_string_truncate(events, 0);
            close_all(win);
            gtk_side_wait(win, 10);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
        }
        close_all(win);
        gtk_side_wait(NULL, 10);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 20);
        /* app and tab kept: idle work of the modules may still hold them */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "editor_mx", run);
}
