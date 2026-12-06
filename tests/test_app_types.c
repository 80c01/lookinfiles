/* Unit tests of the Rust mirror of AppData, EditorTab and VirtualLayout
 * (rust/lookin/src/core/app_types.rs): every field of the C structures of
 * app_types.h at the same offset and of the same size in Rust, the
 * structures of the same size and number of fields. A field added to the C
 * goes into these lists and into the mirror. */
#include "core/app_types.h"

#ifdef HAVE_VTE
#define IF_VTE(x) x
#else
#define IF_VTE(x)
#endif

#define EDITORTAB_FIELDS(X) \
    X(EditorTab, path) \
    X(EditorTab, name) \
    X(EditorTab, is_buffer) \
    X(EditorTab, container) \
    X(EditorTab, scroll) \
    X(EditorTab, view) \
    X(EditorTab, window) \
    X(EditorTab, buffer) \
    X(EditorTab, tab_label) \
    X(EditorTab, minimap) \
    X(EditorTab, tagbar) \
    X(EditorTab, nb) \
    X(EditorTab, app) \
    X(EditorTab, mode) \
    X(EditorTab, text_mode) \
    X(EditorTab, status_bar) \
    X(EditorTab, status_text) \
    X(EditorTab, mode_state) \
    X(EditorTab, line_ending) \
    X(EditorTab, final_break) \
    X(EditorTab, view_insert) \
    X(EditorTab, view_bound) \
    X(EditorTab, view_passive) \
    X(EditorTab, preview_paused)

#define VIRTUALLAYOUT_FIELDS(X) \
    X(VirtualLayout, files_vis) \
    X(VirtualLayout, preview_vis) \
    X(VirtualLayout, term_vis) \
    X(VirtualLayout, editor_dedicated) \
    X(VirtualLayout, editor_first) \
    X(VirtualLayout, right_orient) \
    X(VirtualLayout, main_frac) \
    X(VirtualLayout, right_frac) \
    X(VirtualLayout, editor_frac) \
    X(VirtualLayout, base_dir) \
    X(VirtualLayout, expanded_paths) \
    X(VirtualLayout, selected_path) \
    X(VirtualLayout, show_hidden) \
    X(VirtualLayout, sidebar_view) \
    X(VirtualLayout, sort_mode) \
    X(VirtualLayout, notebook_page) \
    X(VirtualLayout, editors) \
    X(VirtualLayout, editor_panel) \
    X(VirtualLayout, render_raw) \
    X(VirtualLayout, preview_tagbar) \
    X(VirtualLayout, preview_minimap) \
    X(VirtualLayout, remote_id) \
    X(VirtualLayout, tree_state) \
    X(VirtualLayout, git_state) \
    X(VirtualLayout, dir_history) \
    X(VirtualLayout, layout_history) \
    X(VirtualLayout, search_state) \
    X(VirtualLayout, help_page) \
    X(VirtualLayout, sysmon_page) \
    X(VirtualLayout, diagnostics_page) \
    X(VirtualLayout, welcome_page) \
    X(VirtualLayout, disk_usage_page) \
    X(VirtualLayout, refs_page) \
    X(VirtualLayout, build_page) \
    X(VirtualLayout, problems_page) \
    X(VirtualLayout, deep_search_page) \
    X(VirtualLayout, debug_page) \
    X(VirtualLayout, browser_pages) \
    X(VirtualLayout, launcher_pages) \
    X(VirtualLayout, canvas_pages) \
    X(VirtualLayout, video_pages) \
    X(VirtualLayout, ipynb_pages) \
    X(VirtualLayout, diff_pages) \
    X(VirtualLayout, game_pages) \
    X(VirtualLayout, games_unlocked) \
    IF_VTE(X(VirtualLayout, term))

#define APPDATA_FIELDS(X) \
    X(AppData, buffer) \
    X(AppData, base_dir) \
    X(AppData, start_dir) \
    X(AppData, tree) \
    X(AppData, tree_view) \
    X(AppData, text_view) \
    X(AppData, selection_changed_id) \
    X(AppData, search) \
    X(AppData, topbar) \
    X(AppData, left_vbox) \
    X(AppData, show_hidden) \
    X(AppData, sidebar_view) \
    X(AppData, bm) \
    X(AppData, session_save_ws) \
    X(AppData, session_open_target) \
    X(AppData, deep_search_open_target) \
    X(AppData, deep_search_request) \
    X(AppData, bookmark_add_target) \
    X(AppData, bookmark_add_name) \
    X(AppData, preview_request_path) \
    X(AppData, preview_request_line) \
    X(AppData, edit_request_path) \
    X(AppData, notes_mgr) \
    X(AppData, events) \
    X(AppData, sort_mode) \
    X(AppData, nav_prefix) \
    X(AppData, nav_recenter_step) \
    X(AppData, preview_state) \
    X(AppData, text_chunks) \
    X(AppData, preview_full) \
    X(AppData, preview_busy) \
    X(AppData, expanded_paths) \
    X(AppData, fs_watch) \
    X(AppData, editor_watch) \
    X(AppData, git_state) \
    X(AppData, dir_cancellable) \
    X(AppData, preview_cancellable) \
    X(AppData, file_dirty) \
    X(AppData, term_scroll) \
    IF_VTE(X(AppData, terminal)) \
    X(AppData, notebook) \
    X(AppData, editor_notebook) \
    X(AppData, editor_box) \
    X(AppData, editor_paned) \
    X(AppData, editor_dedicated) \
    X(AppData, editors) \
    X(AppData, last_focused_editor) \
    X(AppData, code_nav) \
    X(AppData, code_intel) \
    X(AppData, code_diag) \
    X(AppData, debug) \
    X(AppData, debug_page) \
    X(AppData, debug_session_page) \
    X(AppData, debug_parked_page) \
    X(AppData, refs_page) \
    X(AppData, search_page) \
    X(AppData, problems_page) \
    X(AppData, latex_build) \
    X(AppData, latex_saved_path) \
    X(AppData, latex_sync) \
    X(AppData, build_page) \
    X(AppData, task_run) \
    X(AppData, canvas_pages) \
    X(AppData, video_pages) \
    X(AppData, ipynb_pages) \
    X(AppData, diff_pages) \
    X(AppData, help_page) \
    X(AppData, sysmon_page) \
    X(AppData, diagnostics_page) \
    X(AppData, welcome_page) \
    X(AppData, disk_usage_page) \
    X(AppData, deep_search_page) \
    X(AppData, preview_stack) \
    X(AppData, video) \
    X(AppData, audio) \
    X(AppData, git) \
    X(AppData, help_window) \
    X(AppData, workspace_hbox) \
    X(AppData, window) \
    X(AppData, main_loop) \
    X(AppData, panels) \
    X(AppData, viewer_minimap) \
    X(AppData, viewer_box) \
    X(AppData, main_paned) \
    X(AppData, right_paned) \
    X(AppData, workspaces) \
    X(AppData, num_workspaces) \
    X(AppData, current_ws) \
    X(AppData, switching_ws) \
    X(AppData, dir_scan_pending) \
    X(AppData, workspace_view) \
    X(AppData, layout_history_state) \
    X(AppData, layouts_btn) \
    X(AppData, sidebar_header) \
    X(AppData, status_bars) \
    X(AppData, game_mode_unlocked) \
    X(AppData, game_mode_just_unlocked) \
    X(AppData, remote_store) \
    X(AppData, current_remote_id) \
    X(AppData, org_fold) \
    X(AppData, preview_folding) \
    X(AppData, preview_location) \
    X(AppData, preview_sync) \
    X(AppData, default_editor_mode) \
    X(AppData, settings) \
    X(AppData, editor_tagbar_width) \
    X(AppData, preview_tagbar_state) \
    X(AppData, file_undo)

#define CHECK(type, field) check_field(#type, #field, offsetof(type, field), sizeof(((type*)0)->field), &n_##type);

static void check_field(const gchar* type, const gchar* field, gsize offset, gsize size, guint* count) {
    gssize rust = app_types_rust_offset(type, field);
    gsize rust_size = app_types_rust_field_size(type, field);
    if (rust != (gssize)offset || rust_size != size) {
        g_test_message("%s.%s: C offset %zu size %zu, Rust %zd size %zu", type, field, offset, size, rust, rust_size);
    }
    g_assert_cmpint(rust, ==, (gssize)offset);
    g_assert_cmpuint(rust_size, ==, size);
    (*count)++;
}

static void test_layout(void) {
    guint n_EditorTab = 0, n_VirtualLayout = 0, n_AppData = 0;
    EDITORTAB_FIELDS(CHECK)
    VIRTUALLAYOUT_FIELDS(CHECK)
    APPDATA_FIELDS(CHECK)
    g_assert_cmpuint(app_types_rust_fields("EditorTab"), ==, n_EditorTab);
    g_assert_cmpuint(app_types_rust_fields("VirtualLayout"), ==, n_VirtualLayout);
    g_assert_cmpuint(app_types_rust_fields("AppData"), ==, n_AppData);
    g_assert_cmpuint(app_types_rust_size("EditorTab"), ==, sizeof(EditorTab));
    g_assert_cmpuint(app_types_rust_size("VirtualLayout"), ==, sizeof(VirtualLayout));
    g_assert_cmpuint(app_types_rust_size("AppData"), ==, sizeof(AppData));
}

/* Unknown structures and fields */
static void test_unknown(void) {
    g_assert_cmpint(app_types_rust_offset("AppData", "no_such_field"), ==, -1);
    g_assert_cmpint(app_types_rust_offset("NoSuchType", "buffer"), ==, -1);
    g_assert_cmpuint(app_types_rust_field_size("AppData", "no_such_field"), ==, 0);
    g_assert_cmpint(app_types_rust_offset(NULL, NULL), ==, -1);
    g_assert_cmpuint(app_types_rust_size("NoSuchType"), ==, 0);
    g_assert_cmpuint(app_types_rust_fields(NULL), ==, 0);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/app_types/layout", test_layout);
    g_test_add_func("/app_types/unknown", test_unknown);
    return g_test_run();
}
