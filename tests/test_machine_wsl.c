/* Unit tests of machine_wsl (rust/lookin/src/explorer/machine_wsl.rs) off
 * Windows, where no distribution is listed: no WSL row appended, the WSL
 * row's expanded state remembered and restored below expanded local
 * machines only, the selection queries, Enter on the WSL row expanding or
 * collapsing it, the keys doing nothing on a distribution never listed.
 * terminal_open_command() is replaced (-Wl,--wrap): its calls recorded.
 * Needs a display: skipped without one. */
#include "explorer/machine_wsl.h"
#include "core/app_events.h"
#include "explorer/explorer_tree.h"
#include "explorer/local_machine.h"
#include "display_test.h"

static GString* calls;

void __wrap_terminal_open_command(AppData* app, const gchar* const* argv, const gchar* cwd);
void __wrap_terminal_open_command(AppData* app, const gchar* const* argv, const gchar* cwd) {
    (void)app;
    (void)argv;
    (void)cwd;
    g_string_append(calls, "[terminal]");
}

static void on_event(AppData* app) {
    (void)app;
    g_string_append(calls, "[event]");
}

typedef struct {
    AppData* app;
    ExplorerTree* tree;
    GtkWidget* win;
    ExplorerRow* local;
    ExplorerRow* other;
    ExplorerRow* wsl;
    ExplorerRow* wsl2;
    ExplorerRow* distro;
    ExplorerRow* wsl3; /* below a remote machine: not the module's */
} Fixture;

static void fixture_new(Fixture* f) {
    calls = g_string_new(NULL);
    f->app = g_new0(AppData, 1);
    app_events_subscribe(f->app, APP_EVENT_CHROME_CHANGED, on_event);
    app_events_subscribe(f->app, APP_EVENT_FILES_CHANGED, on_event);
    f->tree = explorer_tree_new();
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), explorer_tree_get_widget(f->tree));
    f->win = display_test_window(scroll);
    f->app->tree = f->tree;
    f->app->sidebar_view = SIDEBAR_VIEW_REMOTE;
    ExplorerRow* root = explorer_tree_get_root(f->tree);
    f->local = explorer_row_append_container(root, LOCAL_MACHINE_ROW, "host", "host", "");
    f->wsl = explorer_row_append_container(f->local, MACHINE_WSL_ROW, "WSL", "WSL", "");
    f->distro = explorer_row_append(f->wsl, WSL_DISTRO_ROW, "Ubuntu", "Ubuntu", "Ubuntu");
    /* A local machine collapsed: its WSL row is not expanded */
    f->other = explorer_row_append_container(root, LOCAL_MACHINE_ROW, "host2", "host2", "");
    f->wsl2 = explorer_row_append_container(f->other, MACHINE_WSL_ROW, "WSL", "WSL", "");
    explorer_row_append(f->wsl2, WSL_DISTRO_ROW, "Debian", "Debian", "Debian");
    ExplorerRow* remote = explorer_row_append_container(root, "remote", "r", "r", "rem_1");
    f->wsl3 = explorer_row_append_container(remote, MACHINE_WSL_ROW, "WSL", "WSL", "");
    explorer_row_append(f->wsl3, WSL_DISTRO_ROW, "Alpine", "Alpine", "Alpine");
    explorer_tree_set_expanded(f->tree, f->local, TRUE);
    explorer_tree_set_expanded(f->tree, remote, TRUE);
}

static void fixture_free(Fixture* f) {
    gtk_window_destroy(GTK_WINDOW(f->win));
    g_object_unref(f->tree);
    app_events_free(f->app);
    g_free(f->app);
    g_string_free(calls, TRUE);
    while (g_main_context_iteration(NULL, FALSE)) {
    }
}

static void test_no_listing(void) {
    if (no_display()) return;
    Fixture f;
    fixture_new(&f);
    /* Never listed off Windows: no row, no event */
    ExplorerRow* row = explorer_row_append_container(explorer_tree_get_root(f.tree), LOCAL_MACHINE_ROW, "h", "h", "");
    machine_wsl_append(row, f.app);
    machine_wsl_append(NULL, f.app);
    machine_wsl_forget();
    machine_wsl_append(row, f.app);
    g_assert_cmpuint(explorer_row_n_children(row), ==, 0);
    g_assert_null(machine_wsl_find("Ubuntu"));
    g_assert_null(machine_wsl_find(NULL));
    g_assert_cmpstr(calls->str, ==, "");
    fixture_free(&f);
}

static void test_expanded(void) {
    if (no_display()) return;
    Fixture f;
    fixture_new(&f);
    ExplorerRow* root = explorer_tree_get_root(f.tree);
    machine_wsl_set_expanded(TRUE);
    machine_wsl_restore_expanded(f.app, root);
    g_assert_true(explorer_tree_is_expanded(f.tree, f.wsl));
    g_assert_false(explorer_tree_is_expanded(f.tree, f.wsl2));
    g_assert_false(explorer_tree_is_expanded(f.tree, f.wsl3)); /* a remote machine's */
    /* Collapsed: remembered, not expanded again */
    g_assert_true(machine_wsl_row_toggled(f.wsl, FALSE));
    explorer_tree_set_expanded(f.tree, f.wsl, FALSE);
    machine_wsl_restore_expanded(f.app, root);
    g_assert_false(explorer_tree_is_expanded(f.tree, f.wsl));
    g_assert_true(machine_wsl_row_toggled(f.wsl, TRUE));
    machine_wsl_restore_expanded(f.app, root);
    g_assert_true(explorer_tree_is_expanded(f.tree, f.wsl));
    /* Other rows are not the module's */
    g_assert_false(machine_wsl_row_toggled(f.distro, FALSE));
    g_assert_false(machine_wsl_row_toggled(f.local, FALSE));
    g_assert_false(machine_wsl_row_toggled(NULL, FALSE));
    machine_wsl_set_expanded(FALSE);
    explorer_tree_set_expanded(f.tree, f.wsl, FALSE);
    machine_wsl_restore_expanded(f.app, root);
    g_assert_false(explorer_tree_is_expanded(f.tree, f.wsl));
    machine_wsl_set_expanded(TRUE);
    machine_wsl_restore_expanded(NULL, root);
    machine_wsl_restore_expanded(f.app, NULL);
    g_assert_false(explorer_tree_is_expanded(f.tree, f.wsl));
    fixture_free(&f);
}

static void test_selection(void) {
    if (no_display()) return;
    Fixture f;
    fixture_new(&f);
    explorer_tree_set_expanded(f.tree, f.wsl, TRUE);
    explorer_tree_select(f.tree, f.wsl);
    g_assert_true(machine_wsl_owns_selected(f.app));
    g_assert_null(machine_wsl_selected(f.app));
    /* Enter on the WSL row: collapsed, then expanded */
    machine_wsl_activate_selected(f.app);
    g_assert_false(explorer_tree_is_expanded(f.tree, f.wsl));
    machine_wsl_activate_selected(f.app);
    g_assert_true(explorer_tree_is_expanded(f.tree, f.wsl));
    /* A distribution never listed: nothing */
    explorer_tree_select(f.tree, f.distro);
    g_assert_true(machine_wsl_owns_selected(f.app));
    g_assert_null(machine_wsl_selected(f.app));
    machine_wsl_activate_selected(f.app);
    machine_wsl_terminal_selected(f.app);
    machine_wsl_stop_selected(f.app);
    g_assert_cmpstr(calls->str, ==, "");
    g_assert_null(app_notice_get(f.app, NULL, NULL));
    explorer_tree_select(f.tree, f.local);
    g_assert_false(machine_wsl_owns_selected(f.app));
    g_assert_false(machine_wsl_owns_selected(NULL));
    g_assert_null(machine_wsl_selected(NULL));
    machine_wsl_activate_selected(NULL);
    machine_wsl_terminal_selected(NULL);
    machine_wsl_stop_selected(NULL);
    fixture_free(&f);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/machine_wsl/no_listing", test_no_listing);
    g_test_add_func("/machine_wsl/expanded", test_expanded);
    g_test_add_func("/machine_wsl/selection", test_selection);
    return g_test_run();
}
