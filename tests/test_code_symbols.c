/* Unit tests of code_symbols (rust/lookin/src/code/code_symbols.rs), with
 * the built-in scanner (code_intel_document_symbols wrapped: no language
 * server) and the real editor_open_at (the cursor put in the tab): the picker of a
 * C file lists its symbols with kind and line, the one at or before the
 * cursor selected, the note counting them; the filter keeps the names
 * holding the text (any case), the kind drop-down counts and filters;
 * Down / Page Up move the selection, Enter jumps and closes, Escape
 * closes; a Markdown file lists its headings without the drop-down; a
 * text file gets a message. Needs a display: skipped without one. */
#include "code/code_symbols.h"
#include "code/code_intel.h"
#include "code/code_nav.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <string.h>

static GString* messages;

gboolean __wrap_code_intel_document_symbols(AppData* app, EditorTab* tab, CodeIntelSymbolsFunc func, gpointer data);
gboolean __wrap_code_intel_document_symbols(AppData* app, EditorTab* tab, CodeIntelSymbolsFunc func, gpointer data) {
    (void)app;
    (void)tab;
    (void)func;
    (void)data;
    return FALSE;
}

/* The real code_nav_jump() opens the destination with editor_open_at():
 * recorded with the name of the (only) tab, which stays the current one */
/* Where editor_open_at put the cursor ("line:index") when it took the tab
 * (the last focused one), else ""; the tab not focused any more */
static gchar* jumped(AppData* app, EditorTab* tab) {
    if (app->last_focused_editor != tab) return g_strdup("");
    app->last_focused_editor = NULL;
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(tab->buffer, &it, gtk_text_buffer_get_insert(tab->buffer));
    return g_strdup_printf("%d:%d", gtk_text_iter_get_line(&it), gtk_text_iter_get_line_index(&it));
}

#define ASSERT_JUMP(w, expected)                                                                                       \
    do {                                                                                                               \
        gchar* j_ = jumped((w)->app, (w)->tab);                                                                        \
        g_assert_cmpstr(j_, ==, expected);                                                                             \
        g_free(j_);                                                                                                    \
    } while (0)

static void on_message(EditorTab* tab, const gchar* message) {
    g_string_append_printf(messages, "%s: %s;", tab->name, message);
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (root == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    if (GTK_IS_DROP_DOWN(root)) return NULL; /* not the rows of its popover */
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_type(c, type);
        if (found != NULL) return found;
    }
    return NULL;
}

typedef struct {
    AppData* app;
    EditorTab* tab;
    GtkWidget* win;
} World;

static World world_new(const gchar* path, const gchar* text, gint cursor_line) {
    World w;
    w.app = g_new0(AppData, 1);
    w.tab = g_new0(EditorTab, 1);
    w.tab->path = g_strdup(path);
    w.tab->name = g_path_get_basename(path);
    w.tab->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(w.tab->buffer, text, -1);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(w.tab->buffer, &it, cursor_line);
    gtk_text_buffer_place_cursor(w.tab->buffer, &it);
    w.app->editors = g_list_append(NULL, w.tab);
    w.win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w.win), 800, 600);
    gtk_window_set_child(GTK_WINDOW(w.win), app_dialog_window_overlay_new(gtk_label_new("editor")));
    w.app->window = GTK_WINDOW(w.win);
    gtk_window_present(GTK_WINDOW(w.win));
    g_string_truncate(messages, 0);
    return w;
}

static void world_free(World* w) {
    app_dialog_dismiss_top(GTK_WINDOW(w->win));
    spin(20);
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(20);
    g_list_free(w->app->editors);
    g_object_unref(w->tab->buffer);
    g_free(w->tab->path);
    g_free(w->tab->name);
    g_free(w->tab);
    g_free(w->app);
}

static GtkWidget* dialog_of(World* w) {
    return find_type(gtk_window_get_child(GTK_WINDOW(w->win)), APP_TYPE_DIALOG);
}

/* Until the scanner's answer opened the dialog */
static GtkWidget* wait_dialog(World* w) {
    for (gint i = 0; i < 300 && dialog_of(w) == NULL; i++) spin(10);
    return dialog_of(w);
}

static GtkSingleSelection* selection_of(GtkWidget* d) {
    return GTK_SINGLE_SELECTION(gtk_list_view_get_model(GTK_LIST_VIEW(find_type(d, GTK_TYPE_LIST_VIEW))));
}

static gboolean key(GtkWidget* entry, guint keyval, GdkModifierType mods) {
    GListModel* list = gtk_widget_observe_controllers(entry);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) && gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE) {
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
            g_object_unref(c);
            break;
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return handled;
}

/* The text of the label of the selected row */
static gchar* selected_text(GtkWidget* d) {
    GtkWidget* list = find_type(d, GTK_TYPE_LIST_VIEW);
    guint sel = gtk_single_selection_get_selected(selection_of(d));
    guint i = 0;
    for (GtkWidget* c = gtk_widget_get_first_child(list); c != NULL; c = gtk_widget_get_next_sibling(c), i++) {
        if (i == sel) return g_strdup(gtk_label_get_text(GTK_LABEL(find_type(c, GTK_TYPE_LABEL))));
    }
    return NULL;
}

static const gchar* C_TEXT = "#define MAX_LEN 10\n"
                             "struct node { int value; };\n"
                             "static int count;\n"
                             "int node_count(void) {\n"
                             "    return count;\n"
                             "}\n"
                             "void node_free(struct node* n) {\n"
                             "}\n"
                             "int main(void) {\n"
                             "    return 0;\n"
                             "}\n";

static void test_c_file(void) {
    if (no_display()) return;
    World w = world_new("/nowhere/proj/list.c", C_TEXT, 6);
    code_symbols_show(w.app, w.tab, on_message);
    GtkWidget* d = wait_dialog(&w);
    g_assert_nonnull(d);
    spin(50);
    gchar* dump = NULL;
    GtkSingleSelection* sel = selection_of(d);
    guint n = g_list_model_get_n_items(G_LIST_MODEL(sel));
    g_assert_cmpuint(n, >=, 5);
    /* node_free, on the cursor's line 6, is the last at or before it */
    dump = selected_text(d);
    g_assert_nonnull(dump);
    g_assert_true(g_str_has_prefix(dump, "node_free  function"));
    g_assert_true(g_str_has_suffix(dump, " · 7"));
    g_free(dump);
    /* The note and the title */
    gboolean saw_note = FALSE, saw_title = FALSE;
    GtkWidget* stack[64];
    gint top = 0;
    stack[top++] = d;
    while (top > 0) {
        GtkWidget* x = stack[--top];
        if (GTK_IS_LABEL(x)) {
            gchar* expect = g_strdup_printf("%u symbols (built-in scanner)", n);
            if (strcmp(gtk_label_get_text(GTK_LABEL(x)), expect) == 0) saw_note = TRUE;
            if (strcmp(gtk_label_get_text(GTK_LABEL(x)), "Symbols of list.c") == 0) saw_title = TRUE;
            g_free(expect);
        }
        for (GtkWidget* c = gtk_widget_get_first_child(x); c != NULL && top < 64; c = gtk_widget_get_next_sibling(c)) {
            stack[top++] = c;
        }
    }
    g_assert_true(saw_note);
    g_assert_true(saw_title);

    /* Filtered by name, any case */
    GtkWidget* entry = find_type(d, GTK_TYPE_SEARCH_ENTRY);
    gtk_editable_set_text(GTK_EDITABLE(entry), "NODE_");
    for (gint i = 0; i < 100 && g_list_model_get_n_items(G_LIST_MODEL(sel)) != 2; i++) spin(10);
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 2);
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 0);
    /* The drop-down counts what matches: two functions */
    GtkWidget* drop = find_type(d, GTK_TYPE_DROP_DOWN);
    GListModel* rows = gtk_drop_down_get_model(GTK_DROP_DOWN(drop));
    g_assert_cmpstr(gtk_string_list_get_string(GTK_STRING_LIST(rows), 0), ==, "All kinds (2)");
    g_assert_cmpstr(gtk_string_list_get_string(GTK_STRING_LIST(rows), 1), ==, "Functions (2)");
    /* Macros only: none of them */
    gtk_drop_down_set_selected(GTK_DROP_DOWN(drop), 3);
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 0);
    g_assert_true(key(entry, GDK_KEY_Down, 0));
    gtk_drop_down_set_selected(GTK_DROP_DOWN(drop), 0);
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 2);
    /* Keys move the selection */
    g_assert_true(key(entry, GDK_KEY_Down, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 1);
    g_assert_true(key(entry, GDK_KEY_Page_Up, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 0);
    g_assert_true(key(entry, GDK_KEY_Page_Down, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 1);
    g_assert_false(key(entry, GDK_KEY_a, 0));
    /* Alt+K: functions (the next kind with matches) */
    g_assert_true(key(entry, GDK_KEY_k, GDK_ALT_MASK));
    g_assert_cmpuint(gtk_drop_down_get_selected(GTK_DROP_DOWN(drop)), ==, 1);
    gtk_drop_down_set_selected(GTK_DROP_DOWN(drop), 0);
    /* Enter jumps to the one selected, and closes */
    g_signal_emit_by_name(entry, "activate");
    spin(20);
    g_assert_null(dialog_of(&w));
    gchar* at = jumped(w.app, w.tab);
    g_assert_cmpstr(at, !=, "");
    g_free(at);
    g_assert_cmpstr(messages->str, ==, "");

    /* Escape closes without a jump; the kind is remembered */
    code_symbols_show(w.app, w.tab, on_message);
    d = wait_dialog(&w);
    g_assert_nonnull(d);
    entry = find_type(d, GTK_TYPE_SEARCH_ENTRY);
    g_assert_true(key(entry, GDK_KEY_Escape, 0));
    spin(20);
    g_assert_null(dialog_of(&w));
    ASSERT_JUMP(&w, "");
    world_free(&w);
}

static void test_markdown(void) {
    if (no_display()) return;
    World w = world_new("/nowhere/notes.md", "# Intro\n\ntext\n\n## Usage\n\nmore\n", 0);
    code_symbols_show(w.app, w.tab, on_message);
    GtkWidget* d = wait_dialog(&w);
    g_assert_nonnull(d);
    spin(50);
    g_assert_null(find_type(d, GTK_TYPE_DROP_DOWN));
    GtkSingleSelection* sel = selection_of(d);
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 2);
    gchar* text = selected_text(d);
    g_assert_cmpstr(text, ==, "Intro  heading · 1");
    g_free(text);
    /* A double click (activate) on the second heading */
    g_signal_emit_by_name(find_type(d, GTK_TYPE_LIST_VIEW), "activate", 1);
    spin(20);
    g_assert_null(dialog_of(&w));
    ASSERT_JUMP(&w, "4:3");
    /* The jump was remembered: once the cursor moved (the destination),
     * Back returns to the cursor it started from */
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(w.tab->buffer, &it, 4);
    gtk_text_buffer_place_cursor(w.tab->buffer, &it);
    g_string_truncate(messages, 0);
    g_assert_true(code_nav_back(w.app, w.tab, on_message));
    ASSERT_JUMP(&w, "0:0");
    g_assert_cmpstr(messages->str, ==, "notes.md: Back to notes.md:1;");
    world_free(&w);
}

static void test_not_code(void) {
    if (no_display()) return;
    World w = world_new("/nowhere/notes.txt", "plain\n", 0);
    code_symbols_show(w.app, w.tab, on_message);
    spin(30);
    g_assert_null(dialog_of(&w));
    g_assert_cmpstr(messages->str, ==, "notes.txt: No code navigation for this file type;");
    code_symbols_show(NULL, w.tab, on_message);
    code_symbols_show(w.app, NULL, on_message);
    world_free(&w);
    /* A C file without any symbol */
    w = world_new("/nowhere/empty.c", "/* nothing */\n", 0);
    code_symbols_show(w.app, w.tab, on_message);
    for (gint i = 0; i < 300 && messages->len == 0; i++) spin(10);
    g_assert_cmpstr(messages->str, ==, "empty.c: No symbols found in this file;");
    g_assert_null(dialog_of(&w));
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    messages = g_string_new(NULL);
    g_test_add_func("/code_symbols/c_file", test_c_file);
    g_test_add_func("/code_symbols/markdown", test_markdown);
    g_test_add_func("/code_symbols/not_code", test_not_code);
    return g_test_run();
}
