/* Unit tests of org_fold (rust/lookin/src/org/org_fold.rs): headings folded
 * and unfolded by hand, the global state cycling (0 -> 1 -> 2 -> 0, which
 * clears the lines folded by hand), the preview re-rendered only when it
 * shows an Org file, the state and its copy (a new table), freeing, and a
 * NULL app. */
#include "org/org_fold.h"
#include "core/app_events.h"
#include "preview/preview_state.h"

static gint stale;

static void on_stale(AppData* app) {
    (void)app;
    stale++;
}

static AppData* new_app(const gchar* path) {
    AppData* app = g_new0(AppData, 1);
    app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
    if (path != NULL) preview_state_set_file(app, path, "x");
    stale = 0;
    return app;
}

static gboolean folded(AppData* app, gint line) {
    GHashTable* t = org_fold_state(app, NULL);
    return t != NULL && g_hash_table_contains(t, GINT_TO_POINTER(line));
}

static void test_toggle(void) {
    AppData* app = new_app("/tmp/notes.org");
    gint global = -1;
    g_assert_null(org_fold_state(app, &global));
    g_assert_cmpint(global, ==, 0);
    g_assert_true(orgmode_toggle_heading_fold(app, 3));
    g_assert_cmpint(stale, ==, 1);
    g_assert_true(folded(app, 3));
    g_assert_true(orgmode_toggle_heading_fold(app, 7));
    g_assert_true(orgmode_toggle_heading_fold(app, 3));
    g_assert_false(folded(app, 3));
    g_assert_true(folded(app, 7));
    g_assert_cmpint(stale, ==, 3);
    g_assert_cmpuint(g_hash_table_size(org_fold_state(app, NULL)), ==, 1);
    org_fold_free(app);
    g_assert_null(org_fold_state(app, NULL));
    g_free(app);
}

static void test_not_org(void) {
    AppData* app = new_app("/tmp/readme.md");
    g_assert_false(orgmode_toggle_heading_fold(app, 2));
    g_assert_true(folded(app, 2));
    g_assert_cmpint(stale, ==, 0);
    orgmode_cycle_global_fold(app);
    g_assert_cmpint(stale, ==, 0);
    org_fold_free(app);
    g_free(app);
    app = new_app(NULL);
    g_assert_false(orgmode_toggle_heading_fold(app, 2));
    g_assert_cmpint(stale, ==, 0);
    org_fold_free(app);
    g_free(app);
    app = new_app("/tmp/NOTES.ORG");
    g_assert_true(orgmode_toggle_heading_fold(app, 2));
    g_assert_cmpint(stale, ==, 1);
    org_fold_free(app);
    g_free(app);
}

static void test_cycle(void) {
    AppData* app = new_app("/tmp/notes.org");
    gint global = -1;
    orgmode_toggle_heading_fold(app, 5);
    orgmode_cycle_global_fold(app);
    g_assert_cmpint(stale, ==, 2);
    g_assert_false(folded(app, 5));
    org_fold_state(app, &global);
    g_assert_cmpint(global, ==, 1);
    orgmode_cycle_global_fold(app);
    org_fold_state(app, &global);
    g_assert_cmpint(global, ==, 2);
    orgmode_cycle_global_fold(app);
    org_fold_state(app, &global);
    g_assert_cmpint(global, ==, 0);
    org_fold_free(app);
    g_free(app);
}

static void test_copy(void) {
    AppData* app = new_app("/tmp/notes.org");
    gint global = -1;
    g_assert_null(org_fold_state_copy(app, &global));
    g_assert_cmpint(global, ==, 0);
    orgmode_cycle_global_fold(app);
    GHashTable* empty = org_fold_state_copy(app, &global);
    g_assert_nonnull(empty);
    g_assert_cmpuint(g_hash_table_size(empty), ==, 0);
    g_hash_table_unref(empty);
    g_assert_cmpint(global, ==, 1);
    orgmode_toggle_heading_fold(app, 4);
    orgmode_toggle_heading_fold(app, -9);
    GHashTable* copy = org_fold_state_copy(app, &global);
    g_assert_nonnull(copy);
    g_assert_true(copy != org_fold_state(app, NULL));
    g_assert_cmpuint(g_hash_table_size(copy), ==, 2);
    g_assert_true(g_hash_table_contains(copy, GINT_TO_POINTER(4)));
    g_assert_true(g_hash_table_contains(copy, GINT_TO_POINTER(-9)));
    orgmode_toggle_heading_fold(app, 4);
    g_assert_true(g_hash_table_contains(copy, GINT_TO_POINTER(4)));
    g_hash_table_unref(copy);
    org_fold_free(app);
    g_assert_null(org_fold_state_copy(app, &global));
    g_assert_cmpint(global, ==, 0);
    org_fold_free(app);
    g_free(app);
}

static void test_null_app(void) {
    gint global = -1;
    g_assert_false(orgmode_toggle_heading_fold(NULL, 1));
    orgmode_cycle_global_fold(NULL);
    g_assert_null(org_fold_state(NULL, &global));
    g_assert_cmpint(global, ==, 0);
    global = -1;
    g_assert_null(org_fold_state_copy(NULL, &global));
    g_assert_cmpint(global, ==, 0);
    org_fold_free(NULL);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/org_fold/toggle", test_toggle);
    g_test_add_func("/org_fold/not_org", test_not_org);
    g_test_add_func("/org_fold/cycle", test_cycle);
    g_test_add_func("/org_fold/copy", test_copy);
    g_test_add_func("/org_fold/null_app", test_null_app);
    return g_test_run();
}
