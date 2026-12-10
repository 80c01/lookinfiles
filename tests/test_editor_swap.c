/* Unit tests of editor_swap (rust/lookin/src/editor/editor_swap.rs): the
 * side of the current workspace (none out of range), the paned's children
 * put in that order, a toggle flipping the side, holding the layout and
 * emitting its events, the direction towards the preview. Needs a
 * display: skipped without one. */
#include "editor/editor_swap.h"
#include "core/app_events.h"
#include "display_test.h"

static GString* events;

static void on_chrome(AppData* app) {
    (void)app;
    g_string_append(events, "chrome ");
}
static void on_layout(AppData* app) {
    (void)app;
    g_string_append(events, "layout ");
}
static void on_rebuilt(AppData* app) {
    (void)app;
    g_string_append(events, "rebuilt ");
}

typedef struct {
    AppData* app;
    GtkWidget* paned;
    GtkWidget* viewer;
    GtkWidget* editor;
} Fixture;

static void fixture_init(Fixture* f) {
    f->app = g_new0(AppData, 1);
    f->app->num_workspaces = 2;
    f->app->current_ws = 0;
    f->paned = gtk_paned_new(GTK_ORIENTATION_HORIZONTAL);
    g_object_ref_sink(f->paned);
    f->viewer = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    f->editor = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_paned_set_start_child(GTK_PANED(f->paned), f->viewer);
    gtk_paned_set_end_child(GTK_PANED(f->paned), f->editor);
    f->app->editor_paned = f->paned;
    f->app->viewer_box = f->viewer;
    f->app->editor_box = f->editor;
}

static void fixture_clear(Fixture* f) {
    g_object_unref(f->paned);
    app_events_free(f->app);
    g_free(f->app);
}

static void test_active(void) {
    if (no_display()) return;
    Fixture f;
    fixture_init(&f);
    g_assert_false(editor_swap_active(NULL));
    g_assert_false(editor_swap_active(f.app));
    f.app->workspaces[1].editor_first = TRUE;
    g_assert_false(editor_swap_active(f.app));
    f.app->current_ws = 1;
    g_assert_true(editor_swap_active(f.app));
    g_assert_cmpint(editor_swap_preview_side(f.app), ==, EDITOR_MOVE_RIGHT);
    f.app->workspaces[2].editor_first = TRUE; /* past the last one */
    f.app->current_ws = 2; /* out of range */
    g_assert_false(editor_swap_active(f.app));
    g_assert_cmpint(editor_swap_preview_side(f.app), ==, EDITOR_MOVE_LEFT);
    f.app->current_ws = -1;
    g_assert_false(editor_swap_active(f.app));
    g_assert_cmpint(editor_swap_preview_side(NULL), ==, EDITOR_MOVE_LEFT);
    fixture_clear(&f);
}

static void test_place(void) {
    if (no_display()) return;
    Fixture f;
    fixture_init(&f);
    f.app->workspaces[0].editor_first = TRUE;
    editor_swap_place(f.app);
    g_assert_true(gtk_paned_get_start_child(GTK_PANED(f.paned)) == f.editor);
    g_assert_true(gtk_paned_get_end_child(GTK_PANED(f.paned)) == f.viewer);
    /* Already in order: kept */
    editor_swap_place(f.app);
    g_assert_true(gtk_paned_get_start_child(GTK_PANED(f.paned)) == f.editor);
    f.app->workspaces[0].editor_first = FALSE;
    editor_swap_place(f.app);
    g_assert_true(gtk_paned_get_start_child(GTK_PANED(f.paned)) == f.viewer);
    g_assert_true(gtk_paned_get_end_child(GTK_PANED(f.paned)) == f.editor);
    /* Without the editor box: nothing moves */
    f.app->workspaces[0].editor_first = TRUE;
    f.app->editor_box = NULL;
    editor_swap_place(f.app);
    g_assert_true(gtk_paned_get_start_child(GTK_PANED(f.paned)) == f.viewer);
    editor_swap_place(NULL);
    fixture_clear(&f);
}

static void test_toggle(void) {
    if (no_display()) return;
    Fixture f;
    fixture_init(&f);
    events = g_string_new(NULL);
    app_events_subscribe(f.app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app_events_subscribe(f.app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    app_events_subscribe(f.app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
    editor_swap_toggle(f.app);
    g_assert_true(f.app->workspaces[0].editor_first);
    g_assert_false(f.app->workspaces[1].editor_first);
    g_assert_true(gtk_paned_get_start_child(GTK_PANED(f.paned)) == f.editor);
    g_assert_cmpstr(events->str, ==, "layout chrome rebuilt ");
    g_assert_true(app_layout_held(f.app));
    app_layout_release(f.app);
    g_string_truncate(events, 0);
    editor_swap_toggle(f.app);
    g_assert_false(f.app->workspaces[0].editor_first);
    g_assert_true(gtk_paned_get_start_child(GTK_PANED(f.paned)) == f.viewer);
    g_assert_cmpstr(events->str, ==, "layout chrome rebuilt ");
    /* No current workspace: nothing */
    g_string_truncate(events, 0);
    app_layout_release(f.app);
    f.app->current_ws = 5;
    editor_swap_toggle(f.app);
    g_assert_cmpstr(events->str, ==, "");
    g_assert_false(app_layout_held(f.app));
    editor_swap_toggle(NULL);
    g_string_free(events, TRUE);
    fixture_clear(&f);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/editor_swap/active", test_active);
    g_test_add_func("/editor_swap/place", test_place);
    g_test_add_func("/editor_swap/toggle", test_toggle);
    return g_test_run();
}
