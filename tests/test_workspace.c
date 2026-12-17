/* Unit tests of workspace (rust/lookin/src/workspace/workspace.rs) on an
 * application without its window (an explorer tree, panels not shown): the first
 * workspace's defaults, the minimap's size with the '+' (none once all 8
 * are in use), adding (the default layout of layouts.ini, the start
 * folder), switching (out of range ignored; each workspace keeps its
 * folder, hidden files and sort), restoring a workspace's state (expanded
 * folders outside its folder dropped, a sort and a view out of range),
 * removing (the current one moves; never the last one), the preview's
 * tagbar and minimap set in every workspace. Needs a display: skipped
 * without one. */
#include "workspace/workspace.h"
#include "core/app_events.h"
#include "explorer/explorer_tree.h"
#include "workspace/layout_store.h"
#include "display_test.h"
#include <glib/gstdio.h>

static gchar* root;

static AppData* new_app(void) {
    AppData* app = g_new0(AppData, 1);
    app->base_dir = g_strdup(root);
    app->start_dir = g_strdup(root);
    ExplorerTree* tree = explorer_tree_new();
    app->tree = tree;
    app->tree_view = explorer_tree_get_widget(tree);
    g_object_ref_sink(app->tree_view);
    app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    /* The panels workspace_save_current() reads */
    app->left_vbox = g_object_ref_sink(gtk_box_new(GTK_ORIENTATION_VERTICAL, 0));
    app->viewer_box = g_object_ref_sink(gtk_box_new(GTK_ORIENTATION_VERTICAL, 0));
    app->term_scroll = g_object_ref_sink(gtk_box_new(GTK_ORIENTATION_VERTICAL, 0));
    gtk_widget_set_visible(app->term_scroll, FALSE);
    workspaces_init(app);
    return app;
}

static void free_app(AppData* app, GtkWidget* minimap) {
    while (app->num_workspaces > 1) workspace_remove(app, app->num_workspaces - 1);
    if (minimap != NULL) g_object_unref(minimap);
    workspace_view_free(app);
    g_assert_null(app->workspace_view);
    g_clear_pointer(&app->workspaces[0].base_dir, g_free);
    g_clear_pointer(&app->workspaces[0].expanded_paths, g_hash_table_destroy);
    g_clear_pointer(&app->workspaces[0].selected_path, g_free);
    g_clear_pointer(&app->expanded_paths, g_hash_table_destroy);
    g_object_unref(app->tree_view);
    g_object_unref(app->left_vbox);
    g_object_unref(app->viewer_box);
    g_object_unref(app->term_scroll);
    g_object_unref(app->tree);
    g_free(app->base_dir);
    g_free(app->start_dir);
    g_free(app->current_remote_id);
    app_events_free(app);
    g_free(app);
}

static GtkWidget* minimap_of(AppData* app) {
    GtkWidget* m = create_workspace_minimap(app);
    g_object_ref_sink(m);
    return m;
}

static gint width_of(GtkWidget* m) {
    return gtk_drawing_area_get_content_width(GTK_DRAWING_AREA(m));
}

static void test_init(void) {
    if (no_display()) return;
    AppData* app = new_app();
    g_assert_cmpint(app->num_workspaces, ==, 1);
    g_assert_cmpint(app->current_ws, ==, 0);
    VirtualLayout* ws = &app->workspaces[0];
    g_assert_true(ws->files_vis);
    g_assert_true(ws->preview_vis);
    g_assert_false(ws->term_vis);
    g_assert_cmpfloat(ws->right_frac, ==, 0.70);
    g_assert_cmpfloat(ws->editor_frac, ==, 0.50);
    g_assert_cmpfloat(ws->main_frac, ==, 0.0);
    g_assert_cmpstr(ws->base_dir, ==, root);
    g_assert_nonnull(ws->expanded_paths);
    GtkWidget* m = minimap_of(app);
    /* 2 + 32 + 5 + 22 (the '+') + 2 */
    g_assert_cmpint(width_of(m), ==, 63);
    g_assert_cmpint(gtk_drawing_area_get_content_height(GTK_DRAWING_AREA(m)), ==, 24);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(m), !=, NULL);
    free_app(app, m);
}

static void test_add_switch_remove(void) {
    if (no_display()) return;
    gchar* other = g_build_filename(root, "other", NULL);
    g_mkdir_with_parents(other, 0700);
    AppData* app = new_app();
    GtkWidget* m = minimap_of(app);
    app->show_hidden = TRUE;
    app->sort_mode = 2;
    workspace_add(app);
    g_assert_cmpint(app->num_workspaces, ==, 2);
    g_assert_cmpint(app->current_ws, ==, 1);
    g_assert_cmpint(width_of(m), ==, 100);
    /* A new workspace starts from the default view */
    g_assert_false(app->show_hidden);
    g_assert_cmpint(app->sort_mode, ==, 0);
    g_assert_cmpstr(app->workspaces[1].base_dir, ==, root);
    /* The first one kept its state */
    g_assert_true(app->workspaces[0].show_hidden);
    g_assert_cmpint(app->workspaces[0].sort_mode, ==, 2);

    workspace_switch(app, 5);
    workspace_switch(app, -1);
    g_assert_cmpint(app->current_ws, ==, 1);
    workspace_switch(app, 0);
    g_assert_cmpint(app->current_ws, ==, 0);
    g_assert_true(app->show_hidden);
    g_assert_cmpint(app->sort_mode, ==, 2);

    /* Restore into workspace 1: shown with that state */
    gchar* inside = g_build_filename(other, "a", NULL);
    g_mkdir_with_parents(inside, 0700);
    gchar* outside = g_build_filename(root, "outside", NULL); /* outside its folder: dropped */
    g_mkdir_with_parents(outside, 0700);
    const gchar* expanded[] = {inside, outside, NULL};
    workspace_restore_state(app, 1, other, expanded, NULL, TRUE, 9, 4);
    g_assert_cmpint(app->current_ws, ==, 1);
    g_assert_cmpstr(app->base_dir, ==, other);
    g_assert_cmpint(app->workspaces[1].sort_mode, ==, 0);   /* out of range: by name */
    g_assert_cmpint(app->workspaces[1].sidebar_view, ==, 0); /* the games: the files */
    g_assert_cmpuint(g_hash_table_size(app->workspaces[1].expanded_paths), ==, 1);
    g_assert_true(g_hash_table_contains(app->expanded_paths, inside));
    workspace_restore_state(app, 1, other, NULL, NULL, FALSE, 3, 2);
    g_assert_cmpint(app->workspaces[1].sort_mode, ==, 3);
    g_assert_cmpint(app->workspaces[1].sidebar_view, ==, 2); /* the notes */
    workspace_restore_state(app, 1, NULL, NULL, NULL, FALSE, 1, 0); /* no folder: nothing */
    g_assert_cmpint(app->workspaces[1].sort_mode, ==, 3);

    /* Up to 8: no '+' then */
    while (app->num_workspaces < 8) workspace_add(app);
    workspace_add(app);
    g_assert_cmpint(app->num_workspaces, ==, 8);
    g_assert_cmpint(width_of(m), ==, 2 * 2 + 8 * 32 + 7 * 5);

    /* Removing one before the current: the current one follows */
    workspace_switch(app, 5);
    workspace_remove(app, 2);
    g_assert_cmpint(app->num_workspaces, ==, 7);
    g_assert_cmpint(app->current_ws, ==, 4);
    /* The current last one: the one before */
    workspace_switch(app, 6);
    workspace_remove(app, 6);
    g_assert_cmpint(app->current_ws, ==, 5);
    g_assert_null(app->workspaces[6].base_dir);
    workspace_remove(app, 9);
    g_assert_cmpint(app->num_workspaces, ==, 6);
    while (app->num_workspaces > 1) workspace_remove(app, 0);
    workspace_remove(app, 0); /* never the last one */
    g_assert_cmpint(app->num_workspaces, ==, 1);
    g_assert_cmpint(app->current_ws, ==, 0);
    g_free(inside);
    g_free(outside);
    g_free(other);
    free_app(app, m);
}

static void test_default_layout_and_preview(void) {
    if (no_display()) return;
    /* A default layout without the explorer, terminal below */
    gchar* path = layout_store_default_path();
    gchar* dir = g_path_get_dirname(path);
    g_mkdir_with_parents(dir, 0700);
    SavedLayout* l = layout_store_builtin_default();
    l->files_vis = FALSE;
    l->stacked = TRUE;
    l->right_frac = 0.4;
    GPtrArray* none = g_ptr_array_new();
    g_assert_true(layout_store_save(path, none, l, NULL));
    g_ptr_array_unref(none);
    saved_layout_free(l);
    AppData* app = new_app();
    workspace_apply_default_layout(app);
    g_assert_false(app->workspaces[0].files_vis);
    g_assert_cmpint(app->workspaces[0].right_orient, ==, GTK_ORIENTATION_VERTICAL);
    g_assert_cmpfloat_with_epsilon(app->workspaces[0].right_frac, 0.4, 1e-9);
    workspace_add(app);
    g_assert_false(app->workspaces[1].files_vis);
    g_assert_cmpint(app->workspaces[1].right_orient, ==, GTK_ORIENTATION_VERTICAL);

    workspace_set_preview_tagbar(app, TRUE);
    workspace_set_preview_minimap(app, FALSE);
    for (gint i = 0; i < 2; i++) {
        g_assert_true(app->workspaces[i].preview_tagbar);
        g_assert_false(app->workspaces[i].preview_minimap);
    }
    workspace_set_preview_tagbar(app, FALSE);
    g_assert_false(app->workspaces[0].preview_tagbar);
    g_assert_false(app->workspaces[1].preview_tagbar);
    workspace_minimap_redraw(app);
    workspace_minimap_redraw(NULL);
    g_unlink(path);
    g_free(dir);
    g_free(path);
    free_app(app, NULL);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    root = g_dir_make_tmp("test_workspace-XXXXXX", NULL);
    gchar* cfg = g_build_filename(root, "config", NULL);
    gchar* data = g_build_filename(root, "data", NULL);
    g_setenv("XDG_CONFIG_HOME", cfg, TRUE);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    g_free(cfg);
    g_free(data);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/workspace/init", test_init);
    g_test_add_func("/workspace/add_switch_remove", test_add_switch_remove);
    g_test_add_func("/workspace/default_layout_and_preview", test_default_layout_and_preview);
    gint rc = g_test_run();
    gchar* argv_rm[] = {"rm", "-rf", root, NULL};
    g_spawn_sync(NULL, argv_rm, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(root);
    return rc;
}
