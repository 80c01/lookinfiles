/* Unit tests of games (rust/lookin/src/games/games.rs): the rows of the
 * Games view and their preview summaries, the secret sequence of the help
 * panel (both endings, keys that reset it or not, a pause too long), what
 * unlocking does (view, rows, selection, panels, notice, focus), game tabs
 * launched (once each), closed (shown, by page, by a middle click), the
 * card games folder opened by activation, the selection kept by a refresh,
 * the game tabs kept with their workspace. Needs a display: skipped
 * without one. */
#include "games/games.h"
#include "core/app_events.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "display_test.h"

#include <string.h>

#define SIDEBAR_GAMES 4

typedef struct {
    AppData* app;
    GtkWidget* win;
} World;

static gint chrome;
static void on_chrome(AppData* app) {
    (void)app;
    chrome++;
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void world_init(World* w) {
    AppData* app = g_new0(AppData, 1);
    w->app = app;
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app->tree = explorer_tree_new();
    app->tree_view = explorer_tree_get_widget(app->tree);
    app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* scrolled = gtk_scrolled_window_new();
    gtk_widget_set_size_request(scrolled, 200, 300);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scrolled), app->tree_view);
    gtk_box_append(GTK_BOX(app->left_vbox), scrolled);
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("guide"), gtk_label_new("Guide"));
    gtk_widget_set_hexpand(app->notebook, TRUE);
    app->help_window = gtk_label_new("help");
    app->num_workspaces = 2;
    app->current_ws = 0;
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(box), app->left_vbox);
    gtk_box_append(GTK_BOX(box), app->notebook);
    gtk_box_append(GTK_BOX(box), app->help_window);
    gtk_widget_set_size_request(box, 800, 500);
    w->win = display_test_window(box);
}

static void world_free(World* w) {
    AppData* app = w->app;
    for (gint i = 0; i < app->num_workspaces; i++) g_clear_pointer(&app->workspaces[i].game_pages, g_ptr_array_unref);
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(30);
    g_object_unref(app->tree);
    app_events_free(app);
    g_free(app);
}

static const gchar* page_id(World* w, gint i) {
    GtkWidget* page = gtk_notebook_get_nth_page(GTK_NOTEBOOK(w->app->notebook), i);
    return g_object_get_data(G_OBJECT(page), "game-id");
}

static const gchar* tab_title(World* w, gint i) {
    GtkNotebook* nb = GTK_NOTEBOOK(w->app->notebook);
    GtkWidget* header = gtk_notebook_get_tab_label(nb, gtk_notebook_get_nth_page(nb, i));
    return gtk_label_get_text(GTK_LABEL(gtk_widget_get_last_child(header)));
}

static gboolean keys(AppData* app, const guint* list, gsize n) {
    gboolean done = FALSE;
    for (gsize i = 0; i < n; i++) done = games_check_help_key(app, list[i], 0);
    return done;
}

static void test_rows(void) {
    ExplorerRow* root = explorer_row_new_root();
    games_append_rows(NULL, NULL);
    games_append_rows(root, NULL);
    g_assert_cmpuint(explorer_row_n_children(root), ==, 7);
    static const gchar* PATHS[] = {"game:pacman", "game:tetris", "game:space_commander", "game:street_fighter",
                                   "game:chess", "game_folder:cards", "game:zork"};
    for (guint i = 0; i < 7; i++) g_assert_cmpstr(explorer_row_child(root, i)->path, ==, PATHS[i]);
    ExplorerRow* pacman = explorer_row_child(root, 0);
    g_assert_cmpstr(pacman->type, ==, "game");
    g_assert_cmpstr(pacman->name, ==, "pacman");
    g_assert_cmpstr(pacman->label, ==, "Pac-Man");
    g_assert_cmpstr(pacman->glyph, ==, "applications-games");
    g_assert_true(g_str_has_prefix(pacman->badge, "<span foreground=\""));
    g_assert_true(g_str_has_suffix(pacman->badge, "\">Arcade</span>"));
    g_assert_true(g_str_has_suffix(explorer_row_child(root, 3)->badge, ">Fighting</span>"));
    g_assert_cmpstr(explorer_row_child(root, 6)->label, ==, "Zork: The Great Underground Empire");
    ExplorerRow* folder = explorer_row_child(root, 5);
    g_assert_cmpstr(folder->type, ==, "game_folder");
    g_assert_cmpstr(folder->label, ==, "Card Games");
    g_assert_cmpstr(folder->glyph, ==, "folder");
    g_assert_true(g_str_has_suffix(folder->badge, ">3 games</span>"));
    g_assert_nonnull(folder->children);
    g_assert_cmpuint(explorer_row_n_children(folder), ==, 3);
    g_assert_cmpstr(explorer_row_child(folder, 0)->label, ==, "Blackjack (21)");
    g_assert_cmpstr(explorer_row_child(folder, 1)->path, ==, "game:cards_solitaire");
    g_assert_cmpstr(explorer_row_child(folder, 2)->label, ==, "Memory Match");
    g_assert_true(g_str_has_suffix(explorer_row_child(folder, 2)->badge, ">Cards</span>"));
    g_object_unref(root);
}

static void test_summary(void) {
    g_assert_null(games_get_preview_summary(NULL));
    ExplorerRow* root = explorer_row_new_root();
    ExplorerRow* r = explorer_row_append(root, "game", "x", "Pac", "game:pacman");
    gchar* text = games_get_preview_summary(r);
    g_assert_true(g_str_has_prefix(text, "============================================================\n"
                                         "                        PAC-MAN\n"));
    g_assert_true(g_str_has_suffix(text, "▶ Press ENTER or Double-Click to PLAY NOW!\n"));
    g_free(text);
    /* By prefix: game:cards_memory2 is the Memory Match's */
    ExplorerRow* m = explorer_row_append(root, "game", "x", "M", "game:cards_memory2");
    text = games_get_preview_summary(m);
    g_assert_nonnull(strstr(text, "MEMORY MATCH"));
    g_free(text);
    ExplorerRow* f = explorer_row_append(root, "game_folder", "x", "F", "game_folder:cards");
    text = games_get_preview_summary(f);
    g_assert_nonnull(strstr(text, "CARD GAMES COLLECTION"));
    g_free(text);
    /* Another path, or none: the name */
    ExplorerRow* o = explorer_row_append(root, "game", "Mystery", "M", "game:other");
    text = games_get_preview_summary(o);
    g_assert_cmpstr(text, ==, "Game: Mystery\nPress Enter to play!\n");
    g_free(text);
    g_free(o->path);
    o->path = NULL;
    text = games_get_preview_summary(o);
    g_assert_cmpstr(text, ==, "Game: Mystery\nPress Enter to play!\n");
    g_free(text);
    g_object_unref(root);
}

static const guint SEQ_AB[] = {GDK_KEY_Up,   GDK_KEY_k, GDK_KEY_Down, GDK_KEY_J, GDK_KEY_Left, GDK_KEY_Right,
                               GDK_KEY_h,    GDK_KEY_L, GDK_KEY_a,    GDK_KEY_B, GDK_KEY_Return};
static const guint SEQ_BA[] = {GDK_KEY_KP_Up, GDK_KEY_Up, GDK_KEY_KP_Down, GDK_KEY_j, GDK_KEY_KP_Left, GDK_KEY_KP_Right,
                               GDK_KEY_H,     GDK_KEY_l,  GDK_KEY_b,       GDK_KEY_A, GDK_KEY_space};

static void test_sequence(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    AppData* app = w.app;
    games_init(app);
    g_assert_false(games_check_help_key(NULL, GDK_KEY_Up, 0));
    /* Ten keys: nothing yet */
    g_assert_false(keys(app, SEQ_AB, 10));
    /* A modifier alone keeps the sequence; the last key ends it */
    g_assert_false(games_check_help_key(app, GDK_KEY_Shift_L, 0));
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 1);
    gtk_widget_set_visible(app->left_vbox, FALSE);
    chrome = 0;
    g_assert_true(games_check_help_key(app, GDK_KEY_KP_Enter, 0));
    g_assert_true(app->game_mode_unlocked);
    g_assert_true(app->game_mode_just_unlocked);
    g_assert_true(app->workspaces[0].games_unlocked);
    g_assert_false(app->workspaces[1].games_unlocked);
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_GAMES);
    g_assert_false(gtk_widget_get_visible(app->help_window));
    g_assert_true(gtk_widget_get_visible(app->left_vbox));
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)), ==, 0);
    g_assert_cmpint(chrome, ==, 2); /* the view changed, the rows refreshed */
    ExplorerRow* sel = explorer_tree_get_selected(app->tree);
    g_assert_nonnull(sel);
    g_assert_cmpstr(sel->path, ==, "game:pacman");
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "★ Game Mode Unlocked! Select a game to play ★");
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(w.win));
    g_assert_true(focus == app->tree_view || gtk_widget_is_ancestor(focus, app->tree_view));
    /* Matched: the history starts again (the last key does not count twice) */
    g_assert_false(games_check_help_key(app, GDK_KEY_Return, 0));
    /* B A ending, keys of the keypad and vim */
    games_init(app);
    g_assert_false(app->game_mode_unlocked);
    g_assert_true(keys(app, SEQ_BA, 11));
    g_assert_true(app->game_mode_unlocked);
    /* Ctrl, Alt, Super or another key reset the sequence */
    static const GdkModifierType RESETS[] = {GDK_CONTROL_MASK, GDK_ALT_MASK, GDK_SUPER_MASK};
    for (guint i = 0; i < G_N_ELEMENTS(RESETS); i++) {
        keys(app, SEQ_AB, 10);
        g_assert_false(games_check_help_key(app, GDK_KEY_a, RESETS[i]));
        g_assert_false(keys(app, SEQ_AB + 9, 2));
    }
    keys(app, SEQ_AB, 10);
    g_assert_false(games_check_help_key(app, GDK_KEY_x, 0));
    g_assert_false(games_check_help_key(app, GDK_KEY_Return, 0));
    /* Shift does not: B typed with Shift */
    keys(app, SEQ_AB, 9);
    g_assert_false(games_check_help_key(app, GDK_KEY_B, GDK_SHIFT_MASK));
    g_assert_true(games_check_help_key(app, GDK_KEY_Return, GDK_SHIFT_MASK));
    /* Leading keys before it do not matter */
    keys(app, SEQ_AB, 5);
    g_assert_true(keys(app, SEQ_AB, 11));
    /* A pause longer than a second: started again */
    keys(app, SEQ_AB, 6);
    g_usleep(1100 * 1000);
    g_assert_false(keys(app, SEQ_AB + 6, 5));
    g_assert_true(keys(app, SEQ_AB, 11));
    world_free(&w);
}

static void test_launch(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    games_launch(app, NULL);
    games_launch(app, "game:unknown");
    games_launch(app, "game_folder:cards");
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 2);
    games_launch(app, "game:chess");
    games_launch(app, "game:cards_solitaire");
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 4);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 3);
    g_assert_cmpstr(page_id(&w, 2), ==, "game:chess");
    g_assert_cmpstr(tab_title(&w, 2), ==, "Chess");
    g_assert_cmpstr(tab_title(&w, 3), ==, "Solitaire");
    GtkWidget* chess = gtk_notebook_get_nth_page(nb, 2);
    g_assert_nonnull(g_object_get_data(G_OBJECT(chess), "is-game-tab"));
    g_assert_true(g_object_get_data(G_OBJECT(chess), "app-data") == app);
    spin(30);
    GtkWidget* sol_area = g_object_get_data(G_OBJECT(gtk_notebook_get_nth_page(nb, 3)), "game-focus-widget");
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(w.win)) == sol_area);
    /* Again: its tab shown, focused, no new tab */
    games_launch(app, "game:chess");
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 4);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 2);
    spin(30);
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(w.win)) == g_object_get_data(G_OBJECT(chess), "game-focus-widget"));
    /* Closing the tab shown: only a game's */
    g_assert_true(games_tab_close_shown(app));
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    g_assert_cmpstr(page_id(&w, 2), ==, "game:cards_solitaire");
    gtk_notebook_set_current_page(nb, 0);
    g_assert_false(games_tab_close_shown(app));
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    /* By page; another widget: nothing */
    GtkWidget* other = gtk_label_new("other");
    g_object_ref_sink(other);
    games_close_tab(app, other);
    games_close_tab(app, NULL);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    g_object_unref(other);
    games_close_tab(app, gtk_notebook_get_nth_page(nb, 2));
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 2);
    /* A middle click on the tab's header */
    games_launch(app, "game:zork");
    g_assert_cmpstr(tab_title(&w, 2), ==, "Zork");
    GtkWidget* header = gtk_notebook_get_tab_label(nb, gtk_notebook_get_nth_page(nb, 2));
    GListModel* list = gtk_widget_observe_controllers(header);
    g_assert_cmpuint(g_list_model_get_n_items(list), ==, 1);
    GtkGesture* click = g_list_model_get_item(list, 0);
    g_assert_cmpuint(gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(click)), ==, GDK_BUTTON_MIDDLE);
    g_signal_emit_by_name(click, "released", 1, 5.0, 5.0);
    g_object_unref(click);
    g_object_unref(list);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 2);
    world_free(&w);
}

static void test_view(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    AppData* app = w.app;
    /* Not in the Games view: nothing */
    games_refresh(app);
    g_assert_cmpuint(explorer_row_n_children(explorer_tree_get_root(app->tree)), ==, 0);
    app->sidebar_view = SIDEBAR_GAMES;
    chrome = 0;
    games_refresh(app);
    g_assert_cmpint(chrome, ==, 1);
    ExplorerRow* root = explorer_tree_get_root(app->tree);
    g_assert_cmpuint(explorer_row_n_children(root), ==, 7);
    g_assert_cmpstr(explorer_tree_get_selected(app->tree)->path, ==, "game:pacman");
    /* The folder opened and closed by activation */
    ExplorerRow* folder = explorer_row_child(root, 5);
    g_assert_true(explorer_tree_select(app->tree, folder));
    games_activate_selected(app);
    g_assert_true(explorer_tree_is_expanded(app->tree, folder));
    games_activate_selected(app);
    g_assert_false(explorer_tree_is_expanded(app->tree, folder));
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook)), ==, 2);
    /* A game in the folder: selected, kept by a refresh, launched */
    games_activate_selected(app);
    g_assert_true(explorer_tree_select(app->tree, explorer_row_child(folder, 2)));
    games_refresh(app);
    ExplorerRow* sel = explorer_tree_get_selected(app->tree);
    g_assert_cmpstr(sel->path, ==, "game:cards_memory");
    games_activate_selected(app);
    g_assert_cmpstr(page_id(&w, 2), ==, "game:cards_memory");
    g_assert_cmpstr(tab_title(&w, 2), ==, "Memory Match");
    world_free(&w);
}

static void test_workspaces(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    games_launch(app, "game:chess");
    games_launch(app, "game:zork");
    GtkWidget* header = gtk_notebook_get_tab_label(nb, gtk_notebook_get_nth_page(nb, 2));
    /* Hidden: the game tabs kept with the workspace, in order */
    games_workspace_hidden(app, &app->workspaces[0]);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 2);
    GPtrArray* kept = app->workspaces[0].game_pages;
    g_assert_nonnull(kept);
    g_assert_cmpuint(kept->len, ==, 2);
    g_assert_cmpstr(g_object_get_data(g_ptr_array_index(kept, 0), "game-id"), ==, "game:chess");
    g_assert_cmpstr(g_object_get_data(g_ptr_array_index(kept, 1), "game-id"), ==, "game:zork");
    /* Shown: back, with their headers */
    games_workspace_shown(app, &app->workspaces[0]);
    g_assert_null(app->workspaces[0].game_pages);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 4);
    g_assert_cmpstr(page_id(&w, 2), ==, "game:chess");
    g_assert_cmpstr(page_id(&w, 3), ==, "game:zork");
    g_assert_true(gtk_notebook_get_tab_label(nb, gtk_notebook_get_nth_page(nb, 2)) == header);
    games_workspace_shown(app, &app->workspaces[1]);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 4);
    /* Another workspace removed: the tabs shown stay */
    games_workspace_removed(app, &app->workspaces[1]);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 4);
    /* The current one removed: its game tabs go */
    games_workspace_removed(app, &app->workspaces[0]);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 2);
    g_assert_null(app->workspaces[0].game_pages);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/games/rows", test_rows);
    g_test_add_func("/games/summary", test_summary);
    g_test_add_func("/games/sequence", test_sequence);
    g_test_add_func("/games/launch", test_launch);
    g_test_add_func("/games/view", test_view);
    g_test_add_func("/games/workspaces", test_workspaces);
    return g_test_run();
}
