/* Unit tests of editor_dunnet (rust/lookin/src/games/editor_dunnet.rs), on
 * the real editor: the *dungeon* buffer tab opened (Emacs mode, the game's
 * opening and its prompt, no line numbers, word wrap), opened again (the
 * same tab, the game kept); a command typed and run with Return (the reply
 * and a new prompt, the history), the prompt protected from Backspace and
 * Delete, Home and C-a stopping after the prompt, Up / M-p and Down / M-n
 * walking the history, typing in the transcript jumping to the prompt, a
 * finished game restarted by opening again. Needs a display: skipped
 * without one. */
#include "games/editor_dunnet.h"
#include "editor/editor.h"
#include "display_test.h"

#include <string.h>

typedef struct {
    AppData* app;
    GtkWidget* win;
} World;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void world_init(World* w) {
    w->app = g_new0(AppData, 1);
    w->app->notebook = gtk_notebook_new();
    gtk_widget_set_size_request(w->app->notebook, 600, 400);
    gtk_notebook_append_page(GTK_NOTEBOOK(w->app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
    w->win = display_test_window(w->app->notebook);
    w->app->window = GTK_WINDOW(w->win);
}

static void world_free(World* w) {
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(50);
    /* app and its tabs kept: the editor's closures may still hold them */
}

static gchar* all_text(EditorTab* tab) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(tab->buffer, &a, &b);
    return gtk_text_buffer_get_text(tab->buffer, &a, &b, TRUE);
}

static gint cursor(EditorTab* tab) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(tab->buffer, &it, gtk_text_buffer_get_insert(tab->buffer));
    return gtk_text_iter_get_offset(&it);
}

static gint prompt_at(EditorTab* tab) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(tab->buffer, &it, gtk_text_buffer_get_mark(tab->buffer, "dunnet_prompt"));
    return gtk_text_iter_get_offset(&it);
}

static gchar* input(EditorTab* tab) {
    GtkTextIter a, b;
    gtk_text_buffer_get_iter_at_mark(tab->buffer, &a, gtk_text_buffer_get_mark(tab->buffer, "dunnet_prompt"));
    gtk_text_buffer_get_end_iter(tab->buffer, &b);
    return gtk_text_buffer_get_text(tab->buffer, &a, &b, TRUE);
}

static void run_command(EditorTab* tab, const gchar* cmd) {
    gtk_text_buffer_insert_at_cursor(tab->buffer, cmd, -1);
    g_assert_true(editor_dunnet_handle_key(tab, GDK_KEY_Return, 0));
}

static void place(EditorTab* tab, gint offset) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(tab->buffer, &it, offset);
    gtk_text_buffer_place_cursor(tab->buffer, &it);
}

static void test_open(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    g_assert_null(editor_dunnet_open(NULL));
    g_assert_false(editor_dunnet_is_dungeon(NULL));
    EditorTab* tab = editor_dunnet_open(w.app);
    g_assert_nonnull(tab);
    g_assert_true(editor_dunnet_is_dungeon(tab));
    g_assert_cmpstr(tab->name, ==, "*dungeon*");
    g_assert_cmpint(tab->mode, ==, EDITOR_MODE_EMACS);
    g_assert_cmpint(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(tab->view)), ==, GTK_WRAP_WORD_CHAR);
    gchar* text = all_text(tab);
    g_assert_true(g_str_has_prefix(text, "Dead end\n"));
    g_assert_true(g_str_has_suffix(text, "\n>"));
    g_assert_cmpint(prompt_at(tab), ==, (gint)g_utf8_strlen(text, -1));
    g_assert_cmpint(cursor(tab), ==, prompt_at(tab));
    g_assert_false(gtk_text_buffer_get_modified(tab->buffer));
    /* Again: the same tab, the game going on */
    run_command(tab, "get shovel");
    gchar* before = all_text(tab);
    g_assert_true(editor_dunnet_open(w.app) == tab);
    gchar* after = all_text(tab);
    g_assert_cmpstr(before, ==, after);
    g_free(before);
    g_free(after);
    g_free(text);
    /* Another buffer is not the dungeon */
    EditorTab other = {0};
    other.buffer = gtk_text_buffer_new(NULL);
    g_assert_false(editor_dunnet_is_dungeon(&other));
    g_assert_false(editor_dunnet_handle_key(&other, GDK_KEY_Return, 0));
    g_object_unref(other.buffer);
    world_free(&w);
}

static void test_command(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    EditorTab* tab = editor_dunnet_open(w.app);
    gint prompt = prompt_at(tab);
    run_command(tab, "get shovel");
    gchar* text = all_text(tab);
    g_assert_nonnull(strstr(text, ">get shovel\nTaken.\n>"));
    g_assert_true(g_str_has_suffix(text, "Taken.\n>"));
    g_assert_cmpint(prompt_at(tab), ==, (gint)g_utf8_strlen(text, -1));
    g_assert_cmpint(prompt_at(tab), >, prompt);
    g_assert_cmpint(cursor(tab), ==, prompt_at(tab));
    g_assert_false(gtk_text_buffer_get_modified(tab->buffer));
    g_free(text);
    /* Backspace and Delete stop at the prompt; after it, the editor's */
    g_assert_true(editor_dunnet_handle_key(tab, GDK_KEY_BackSpace, 0));
    gtk_text_buffer_insert_at_cursor(tab->buffer, "ab", -1);
    g_assert_false(editor_dunnet_handle_key(tab, GDK_KEY_BackSpace, 0));
    place(tab, prompt_at(tab) - 1);
    g_assert_true(editor_dunnet_handle_key(tab, GDK_KEY_Delete, 0));
    g_assert_true(editor_dunnet_handle_key(tab, GDK_KEY_d, GDK_CONTROL_MASK));
    g_assert_true(editor_dunnet_handle_key(tab, GDK_KEY_k, GDK_CONTROL_MASK));
    g_assert_true(editor_dunnet_handle_key(tab, GDK_KEY_d, GDK_ALT_MASK));
    place(tab, prompt_at(tab));
    g_assert_false(editor_dunnet_handle_key(tab, GDK_KEY_Delete, 0));
    /* A selection reaching into the transcript */
    GtkTextIter a, b;
    gtk_text_buffer_get_iter_at_offset(tab->buffer, &a, prompt_at(tab) - 3);
    gtk_text_buffer_get_end_iter(tab->buffer, &b);
    gtk_text_buffer_select_range(tab->buffer, &a, &b);
    g_assert_true(editor_dunnet_handle_key(tab, GDK_KEY_BackSpace, 0));
    g_assert_true(editor_dunnet_handle_key(tab, GDK_KEY_w, GDK_CONTROL_MASK));
    /* Home and C-a: after the prompt on its line, the editor's elsewhere */
    place(tab, gtk_text_buffer_get_char_count(tab->buffer));
    g_assert_true(editor_dunnet_handle_key(tab, GDK_KEY_Home, 0));
    g_assert_cmpint(cursor(tab), ==, prompt_at(tab));
    place(tab, gtk_text_buffer_get_char_count(tab->buffer));
    g_assert_true(editor_dunnet_handle_key(tab, GDK_KEY_A, GDK_CONTROL_MASK));
    g_assert_cmpint(cursor(tab), ==, prompt_at(tab));
    place(tab, 2);
    g_assert_false(editor_dunnet_handle_key(tab, GDK_KEY_Home, 0));
    g_assert_cmpint(cursor(tab), ==, 2);
    /* Typing in the transcript jumps to the end */
    g_assert_false(editor_dunnet_handle_key(tab, GDK_KEY_x, 0));
    g_assert_cmpint(cursor(tab), ==, gtk_text_buffer_get_char_count(tab->buffer));
    place(tab, 2);
    g_assert_false(editor_dunnet_handle_key(tab, GDK_KEY_y, GDK_CONTROL_MASK));
    g_assert_cmpint(cursor(tab), ==, gtk_text_buffer_get_char_count(tab->buffer));
    place(tab, 2);
    g_assert_false(editor_dunnet_handle_key(tab, GDK_KEY_Left, 0));
    g_assert_cmpint(cursor(tab), ==, 2);
    world_free(&w);
}

static void test_history(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    EditorTab* tab = editor_dunnet_open(w.app);
    run_command(tab, "look");
    run_command(tab, "look");
    run_command(tab, "get shovel");
    run_command(tab, "");
    gchar* in;
    g_assert_true(editor_dunnet_handle_key(tab, GDK_KEY_Up, 0));
    g_assert_cmpstr((in = input(tab)), ==, "get shovel");
    g_free(in);
    g_assert_true(editor_dunnet_handle_key(tab, GDK_KEY_p, GDK_ALT_MASK));
    g_assert_cmpstr((in = input(tab)), ==, "look"); /* the same command twice in a row: once */
    g_free(in);
    g_assert_true(editor_dunnet_handle_key(tab, GDK_KEY_Up, 0));
    g_assert_cmpstr((in = input(tab)), ==, "look");
    g_free(in);
    g_assert_true(editor_dunnet_handle_key(tab, GDK_KEY_n, GDK_ALT_MASK));
    g_assert_cmpstr((in = input(tab)), ==, "get shovel");
    g_free(in);
    g_assert_true(editor_dunnet_handle_key(tab, GDK_KEY_Down, 0));
    g_assert_cmpstr((in = input(tab)), ==, "");
    g_free(in);
    gtk_text_buffer_insert_at_cursor(tab->buffer, "typed", -1);
    g_assert_true(editor_dunnet_handle_key(tab, GDK_KEY_Down, 0));
    g_assert_cmpstr((in = input(tab)), ==, "typed"); /* past the end: unchanged */
    g_free(in);
    world_free(&w);
}

static void test_restart(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    EditorTab* tab = editor_dunnet_open(w.app);
    run_command(tab, "get shovel");
    run_command(tab, "quit");
    gchar* text = all_text(tab);
    g_assert_nonnull(strstr(text, ">quit\n"));
    g_free(text);
    /* Over: opening again starts a new game */
    g_assert_true(editor_dunnet_open(w.app) == tab);
    text = all_text(tab);
    g_assert_null(strstr(text, "quit"));
    g_assert_true(g_str_has_prefix(text, "Dead end\n"));
    g_assert_cmpint(prompt_at(tab), ==, (gint)g_utf8_strlen(text, -1));
    g_free(text);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/editor_dunnet/open", test_open);
    g_test_add_func("/editor_dunnet/command", test_command);
    g_test_add_func("/editor_dunnet/history", test_history);
    g_test_add_func("/editor_dunnet/restart", test_restart);
    return g_test_run();
}
