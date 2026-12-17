//! Virtual workspaces (Alt+1..8): per-workspace layout snapshots and the
//! top-bar workspace minimap (src/workspace/workspace.h; the minimap is in
//! workspace_minimap.rs).
//!
//! Written on the C API of GTK, as the C was.

use crate::canvas::canvas_view::{canvas_view_workspace_hidden, canvas_view_workspace_removed, canvas_view_workspace_shown};
use crate::chrome::help_guide::{help_guide_workspace_hidden, help_guide_workspace_removed, help_guide_workspace_shown};
use crate::workspace::layout_history::{layout_history_flush, layout_history_reset_current, layout_history_workspace_changed,
                                  layout_history_workspace_removed};
use crate::chrome::diagnostics_tab::{diagnostics_tab_workspace_hidden, diagnostics_tab_workspace_removed,
                                     diagnostics_tab_workspace_shown};
use crate::chrome::launcher_tab::{launcher_tab_workspace_hidden, launcher_tab_workspace_removed, launcher_tab_workspace_shown};
use crate::chrome::welcome_tab::{welcome_tab_workspace_hidden, welcome_tab_workspace_removed, welcome_tab_workspace_shown};
use crate::code::code_problems::{code_problems_workspace_hidden, code_problems_workspace_removed, code_problems_workspace_shown};
use crate::code::code_refs::{code_refs_workspace_hidden, code_refs_workspace_removed, code_refs_workspace_shown};
use crate::core::app_events::{app_emit, app_layout_hold, app_layout_release, APP_EVENT_CHROME_CHANGED};
use crate::core::app_types::{AppData, VirtualLayout, MAX_VIRTUAL_LAYOUTS};
use crate::debug::debug_tab::{debug_tab_workspace_hidden, debug_tab_workspace_removed, debug_tab_workspace_shown};
use crate::diskuse::disk_usage_tab::{disk_usage_tab_workspace_hidden, disk_usage_tab_workspace_removed,
                                     disk_usage_tab_workspace_shown};
use crate::editor::editor::{editor_attach_tabs, editor_confirm_discard_workspace, editor_current_tab, editor_detach_tabs,
                            editor_free_tabs};
use crate::editor::editor_swap::editor_swap_place;
use crate::editor::editor_watch::editor_watch_check_all;
use crate::explorer::explorer_tree::{explorer_tree_get_selected, explorer_tree_state_free, explorer_tree_swap_state};
use crate::explorer::file_list_nav::{cancel_listing_scans, check_listing, refresh_listing_with_path};
use crate::explorer::fs_watch::sync_directory_monitors;
use crate::explorer::nav_history::nav_history_workspace_removed;
use crate::explorer::tree_nav::{select_by_path, select_first_row, tree_nav_selected};
use crate::games::games::{games_workspace_hidden, games_workspace_removed, games_workspace_shown};
use crate::git::git_state::git_state_free;
use crate::jupyter::ipynb_tab::{ipynb_tab_workspace_hidden, ipynb_tab_workspace_removed, ipynb_tab_workspace_shown};
use crate::media::audio::audio_preview_stop;
use crate::media::video::video_preview_stop;
use crate::media::video_tab::{video_tab_workspace_hidden, video_tab_workspace_removed, video_tab_workspace_shown};
use crate::preview::browser::{browser_workspace_hidden, browser_workspace_removed, browser_workspace_shown};
use crate::preview::diff_tab::{diff_tab_workspace_hidden, diff_tab_workspace_removed, diff_tab_workspace_shown};
use crate::preview::pdf::pdf_preview_refit;
use crate::preview::preview_state::{preview_state_raw, preview_state_set_raw};
use crate::preview::preview_tagbar::{preview_tagbar_set_wanted, preview_tagbar_wanted};
use crate::search::deep_search_tab::{deep_search_tab_workspace_hidden, deep_search_tab_workspace_removed,
                                     deep_search_tab_workspace_shown};
use crate::search::project_search::{project_search_workspace_hidden, project_search_workspace_removed,
                                    project_search_workspace_shown};
use crate::sysmon::sysmon_tab::{sysmon_tab_workspace_hidden, sysmon_tab_workspace_removed, sysmon_tab_workspace_shown};
use crate::tasks::task_page::{task_page_workspace_hidden, task_page_workspace_removed, task_page_workspace_shown};
use crate::widgets::minimap::{minimap_update_visibility, minimap_viewer_enabled, minimap_viewer_set_enabled};
use crate::widgets::panels::{get_workspace_total_width, panels_explorer_default_width};
use crate::workspace::layout_store::{layout_store_default_path, layout_store_is_customized, layout_store_load_default,
                                     saved_layout_free, term_layout_count, term_layout_free, term_layout_parse, SavedLayout};
use crate::workspace::workspace_minimap::ws_minimap_update_size;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
const TRUE: gffi::gboolean = 1;
const FALSE: gffi::gboolean = 0;

/// SIDEBAR_VIEW_* (app_types.h)
const SIDEBAR_VIEW_FILES: c_int = 0;
const SIDEBAR_VIEW_BOOKMARKS: c_int = 1;
const SIDEBAR_VIEW_NOTES: c_int = 2;
const SIDEBAR_VIEW_REMOTE: c_int = 3;
/// SORT_NAME, SORT_COUNT (app_types.h)
const SORT_NAME: c_int = 0;
const SORT_COUNT: c_int = 4;
/// SPLIT_SIDE_DEFAULT_SHARE (split_ratio.h)
pub(crate) const SPLIT_SIDE_DEFAULT_SHARE: f64 = 0.25;

/// Private to this module: the workspace minimap of the top bar and the
/// layout being applied after a switch (the C's struct WorkspaceView, same
/// layout)
#[repr(C)]
pub(crate) struct WorkspaceView {
    pub(crate) minimap: *mut Widget, // top-bar minimap (create_workspace_minimap()), or NULL
    pub(crate) hover: c_int,         // workspace under the pointer in the minimap, -1: none
    tick_id: c_uint,                 // tick callback applying split positions, 0: none
    apply_frames: c_int,             // frames since the positions started to be applied
    retry_count: c_int,              // waits for the widgets to be allocated
}

pub(crate) unsafe fn view_get(app: *mut AppData) -> *mut WorkspaceView {
    if (*app).workspace_view.is_null() {
        let v = gffi::g_malloc0(std::mem::size_of::<WorkspaceView>()) as *mut WorkspaceView;
        (*v).hover = -1;
        (*app).workspace_view = v.cast();
    }
    (*app).workspace_view.cast()
}

unsafe fn ws_at(app: *mut AppData, idx: c_int) -> *mut VirtualLayout {
    (&raw mut (*app).workspaces).cast::<VirtualLayout>().add(idx as usize)
}

unsafe fn new_path_set() -> *mut gffi::GHashTable {
    gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free), None)
}

unsafe fn clone_ws_paths(src: *mut gffi::GHashTable) -> *mut gffi::GHashTable {
    let copy = new_path_set();
    if !src.is_null() {
        let mut iter: gffi::GHashTableIter = std::mem::zeroed();
        let mut key: gffi::gpointer = null_mut();
        gffi::g_hash_table_iter_init(&mut iter, src);
        while gffi::g_hash_table_iter_next(&mut iter, &mut key, null_mut()) != FALSE {
            gffi::g_hash_table_add(copy, gffi::g_strdup(key as *const c_char).cast());
        }
    }
    copy
}

unsafe fn ws_paths_equal(a: *mut gffi::GHashTable, b: *mut gffi::GHashTable) -> bool {
    if a == b {
        return true;
    }
    if a.is_null() || b.is_null() {
        return false;
    }
    if gffi::g_hash_table_size(a) != gffi::g_hash_table_size(b) {
        return false;
    }
    let mut iter: gffi::GHashTableIter = std::mem::zeroed();
    let mut key: gffi::gpointer = null_mut();
    gffi::g_hash_table_iter_init(&mut iter, a);
    while gffi::g_hash_table_iter_next(&mut iter, &mut key, null_mut()) != FALSE {
        if gffi::g_hash_table_contains(b, key) == FALSE {
            return false;
        }
    }
    true
}

/// Default view of a workspace: files view of `dir` (hidden files off, sorted
/// by name), explorer and preview shown, no terminal, no editor
unsafe fn init_workspace_slot(app: *mut AppData, idx: c_int, dir: *const c_char) {
    let ws = ws_at(app, idx);
    std::ptr::write_bytes(ws, 0, 1);
    let w = &mut *ws;
    w.files_vis = TRUE;
    w.preview_vis = TRUE;
    w.term_vis = FALSE;
    w.right_orient = gtk::GTK_ORIENTATION_HORIZONTAL;
    w.main_frac = 0.0; // the explorer's default width
    w.right_frac = 0.70;
    w.base_dir = gffi::g_strdup(if dir.is_null() { (*app).base_dir } else { dir });
    w.expanded_paths = new_path_set();
    w.selected_path = null_mut();
    w.show_hidden = FALSE;
    w.sidebar_view = SIDEBAR_VIEW_FILES;
    w.sort_mode = SORT_NAME;
    w.notebook_page = 0;
    w.editors = null_mut();
    w.editor_dedicated = FALSE;
    w.editor_first = FALSE;
    w.editor_frac = 0.50;
    w.render_raw = FALSE;
    w.preview_tagbar = (*app).settings.preview_tagbar; // the preferences
    w.preview_minimap = (*app).settings.minimap;
    #[cfg(have_vte)]
    crate::terminal::terminal::terminal_workspace_init(app, ws);
}

/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn workspaces_init(app: *mut AppData) {
    let v = view_get(app);
    (*app).num_workspaces = 1;
    (*app).current_ws = 0;
    (*v).hover = -1;
    (*app).switching_ws = FALSE;
    app_layout_release(app);
    (*app).dir_scan_pending = FALSE;
    (*v).tick_id = 0;
    (*v).apply_frames = 0;
    (*v).retry_count = 0;
    init_workspace_slot(app, 0, (*app).base_dir);
    #[cfg(have_vte)]
    crate::terminal::terminal::terminal_workspace_shown(app, ws_at(app, 0));
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn workspace_save_current(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let a = &mut *app;
    if a.switching_ws != FALSE || a.current_ws < 0 || a.current_ws >= a.num_workspaces || a.left_vbox.is_null()
       || a.viewer_box.is_null() || a.term_scroll.is_null() {
        return;
    }
    let v = view_get(app);
    let ws = &mut *ws_at(app, (*app).current_ws);
    ws.files_vis = gtk::gtk_widget_get_visible((*app).left_vbox);
    ws.preview_vis = gtk::gtk_widget_get_visible((*app).viewer_box);
    ws.term_vis = gtk::gtk_widget_get_visible((*app).term_scroll);
    ws.show_hidden = (*app).show_hidden;
    ws.sidebar_view = (*app).sidebar_view;
    ws.games_unlocked = (*app).game_mode_unlocked;
    ws.sort_mode = (*app).sort_mode;
    ws.render_raw = preview_state_raw(app);
    ws.preview_tagbar = preview_tagbar_wanted(app);
    ws.preview_minimap = minimap_viewer_enabled(app);
    ws.editor_dedicated = (*app).editor_dedicated;
    if (*app).editor_dedicated != FALSE && !(*app).editor_notebook.is_null() {
        let cur_page = gtk::gtk_notebook_get_current_page((*app).editor_notebook.cast());
        if cur_page >= 0 {
            ws.notebook_page = cur_page;
        }
    } else if !(*app).notebook.is_null() {
        let cur_page = gtk::gtk_notebook_get_current_page((*app).notebook.cast());
        if cur_page >= 0 {
            ws.notebook_page = cur_page;
        }
    }
    ws.editors = (*app).editors;

    gffi::g_free(ws.remote_id.cast());
    ws.remote_id = gffi::g_strdup((*app).current_remote_id);

    gffi::g_free(ws.base_dir.cast());
    ws.base_dir = gffi::g_strdup((*app).base_dir);

    if !ws.expanded_paths.is_null() {
        gffi::g_hash_table_destroy(ws.expanded_paths);
    }
    ws.expanded_paths = clone_ws_paths((*app).expanded_paths);

    if !(*app).tree.is_null() && (*app).dir_scan_pending == FALSE {
        let row = explorer_tree_get_selected((*app).tree);
        gffi::g_free(ws.selected_path.cast());
        ws.selected_path = if row.is_null() { null_mut() } else { gffi::g_strdup((*row).path) };
    }

    if !(*app).right_paned.is_null() {
        ws.right_orient = gtk::gtk_orientable_get_orientation((*app).right_paned.cast());
    }

    if !(*v).minimap.is_null() {
        gtk::gtk_widget_queue_draw((*v).minimap);
    }
}

/// The splits of the terminal panes and of the editor panel keep their share
unsafe fn apply_paned_fractions_recursive(widget: *mut Widget) {
    if widget.is_null() || gtk::gtk_widget_get_visible(widget) == FALSE {
        return;
    }
    if gobject::g_type_check_instance_is_a(widget.cast(), gtk::gtk_paned_get_type()) != FALSE {
        let frac = gobject::g_object_get_data(widget.cast(), c"term-paned-frac".as_ptr()) as *const f64;
        if !frac.is_null() {
            let o = gtk::gtk_orientable_get_orientation(widget.cast());
            let len = if o == gtk::GTK_ORIENTATION_VERTICAL {
                gtk::gtk_widget_get_height(widget)
            } else {
                gtk::gtk_widget_get_width(widget)
            };
            if len > 40 {
                gtk::gtk_paned_set_position(widget.cast(), ((*frac) * len as f64 + 0.5) as c_int);
            }
        }
    }
    let mut child = gtk::gtk_widget_get_first_child(widget);
    while !child.is_null() {
        apply_paned_fractions_recursive(child);
        child = gtk::gtk_widget_get_next_sibling(child);
    }
}

/// Width of a paned's separator along its orientation (set by the theme CSS);
/// measured, so it is right even before the paned is allocated
unsafe fn paned_handle_size(paned: *mut Widget) -> c_int {
    let o = gtk::gtk_orientable_get_orientation(paned.cast());
    let mut child = gtk::gtk_widget_get_first_child(paned);
    while !child.is_null() {
        let name = gtk::gtk_widget_get_css_name(child);
        if !name.is_null() && gffi::g_strcmp0(name, c"separator".as_ptr()) == 0 {
            let mut min: c_int = 0;
            gtk::gtk_widget_measure(child, o, -1, &mut min, null_mut(), null_mut(), null_mut());
            return min;
        }
        child = gtk::gtk_widget_get_next_sibling(child);
    }
    0
}

unsafe fn apply_ws_positions_now(app: *mut AppData) -> bool {
    if app.is_null() || (*app).current_ws < 0 || (*app).current_ws >= (*app).num_workspaces {
        return true;
    }
    let ws = &mut *ws_at(app, (*app).current_ws);
    let main_paned = (*app).main_paned;
    let mut ready = true;
    let mw = if main_paned.is_null() { 0 } else { gtk::gtk_widget_get_width(main_paned) };
    let mh = if main_paned.is_null() { 0 } else { gtk::gtk_widget_get_height(main_paned) };
    let mut total_w = get_workspace_total_width(app);
    if total_w <= 0 {
        total_w = mw;
    }

    let mut target_file_w = (ws.main_frac * total_w as f64 + 0.5) as c_int;
    if ws.main_frac <= 0.0 {
        // The explorer's default width: absolute, then kept as a share like
        // a width the user chose
        let def_w = panels_explorer_default_width(app);
        if def_w > 0 && total_w > 0 {
            target_file_w = def_w;
            ws.main_frac = clamp(def_w as f64 / total_w as f64, 0.05, 0.95);
        } else {
            target_file_w = (SPLIT_SIDE_DEFAULT_SHARE * total_w as f64 + 0.5) as c_int;
        }
    }
    if target_file_w > mw - 40 && mw > 80 {
        target_file_w = mw - 40;
    }
    // Width the right side gets next to the explorer: computed rather than
    // read, since its allocation is the previous workspace's until the next
    // layout (a wrong guess makes the split jump on the second frame)
    let mut right_w = mw;
    if ws.files_vis != FALSE && mw > 60 && !main_paned.is_null() {
        right_w = mw - target_file_w - paned_handle_size(main_paned);
    }

    if !main_paned.is_null() && ws.files_vis != FALSE
       && (ws.preview_vis != FALSE || ws.editor_dedicated != FALSE || ws.term_vis != FALSE) {
        if mw > 60 {
            gtk::gtk_paned_set_position(main_paned.cast(), target_file_w);
        } else {
            ready = false;
        }
    }

    let editor_paned = (*app).editor_paned;
    let right_paned = (*app).right_paned;
    if !editor_paned.is_null() && ws.preview_vis != FALSE && ws.editor_dedicated != FALSE {
        let mut ew = gtk::gtk_widget_get_width(editor_paned);
        if ew <= 40 {
            if !right_paned.is_null() && ws.term_vis != FALSE && ws.right_orient == gtk::GTK_ORIENTATION_HORIZONTAL {
                let r_pos = gtk::gtk_paned_get_position(right_paned.cast());
                if r_pos > 40 {
                    ew = r_pos;
                }
            } else if mw > 40 {
                ew = right_w;
            }
        }
        if ew > 40 {
            // editor_frac is the preview's share, on either side
            let start = if ws.editor_first != FALSE { 1.0 - ws.editor_frac } else { ws.editor_frac };
            gtk::gtk_paned_set_position(editor_paned.cast(), (start * ew as f64 + 0.5) as c_int);
        } else {
            ready = false;
        }
    }

    if !right_paned.is_null() && (ws.preview_vis != FALSE || ws.editor_dedicated != FALSE || ws.term_vis != FALSE) {
        gtk::gtk_paned_set_resize_start_child(right_paned.cast(), FALSE);
        gtk::gtk_paned_set_resize_end_child(right_paned.cast(), TRUE);

        let mut len = if ws.right_orient == gtk::GTK_ORIENTATION_VERTICAL {
            gtk::gtk_widget_get_height(right_paned)
        } else {
            gtk::gtk_widget_get_width(right_paned)
        };
        if ws.right_orient == gtk::GTK_ORIENTATION_HORIZONTAL {
            if (*view_get(app)).apply_frames <= 1 || len <= 40 {
                len = right_w;
            }
        } else if len <= 40 && mh > 40 {
            len = mh;
        }

        if len > 40 {
            gtk::gtk_paned_set_position(right_paned.cast(), (ws.right_frac * len as f64 + 0.5) as c_int);
        } else {
            ready = false;
        }
    }

    #[cfg(have_vte)]
    {
        let term_box = crate::terminal::terminal::terminal_workspace_box(ws);
        if ws.term_vis != FALSE && !term_box.is_null() {
            apply_paned_fractions_recursive(term_box);
        }
    }
    if ws.editor_dedicated != FALSE && !(*app).editor_box.is_null() {
        apply_paned_fractions_recursive((*app).editor_box);
    }
    ready
}

/// CLAMP() of C
pub(crate) fn clamp(x: f64, low: f64, high: f64) -> f64 {
    if x > high {
        high
    } else if x < low {
        low
    } else {
        x
    }
}

unsafe extern "C" fn workspace_apply_positions_tick(_widget: *mut Widget, _clock: *mut gtk4::gdk::ffi::GdkFrameClock,
                                                    data: gffi::gpointer) -> gffi::gboolean {
    let app = data as *mut AppData;
    let v = view_get(app);
    (*v).apply_frames += 1;

    if (*v).apply_frames <= 3 {
        let ready = apply_ws_positions_now(app);
        if !ready && (*v).apply_frames == 2 && (*v).retry_count < 10 {
            (*v).retry_count += 1;
            (*v).apply_frames = 1; // wait until widgets are allocated
        }
        return gffi::G_SOURCE_CONTINUE;
    }

    app_layout_release(app);
    (*v).tick_id = 0;
    pdf_preview_refit(app); // the pane sizes are final now
    if !(*v).minimap.is_null() {
        gtk::gtk_widget_queue_draw((*v).minimap);
    }
    gffi::G_SOURCE_REMOVE
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn workspace_apply_positions(app: *mut AppData) {
    if app.is_null() || (*app).main_paned.is_null() {
        return;
    }
    let v = view_get(app);
    app_layout_hold(app);
    (*v).apply_frames = 0;
    (*v).retry_count = 0;
    apply_ws_positions_now(app);
    if (*v).tick_id == 0 {
        (*v).tick_id = gtk::gtk_widget_add_tick_callback((*app).main_paned, Some(workspace_apply_positions_tick), app.cast(),
                                                         None);
    }
}

/// Put the explorer rows (and git badges) of the current workspace aside and
/// show those of workspace idx. FALSE when idx had none: the tree is left empty.
unsafe fn swap_explorer_rows(app: *mut AppData, idx: c_int) -> bool {
    let to = ws_at(app, idx);
    let from = if (*app).current_ws >= 0 && (*app).current_ws < (*app).num_workspaces {
        ws_at(app, (*app).current_ws)
    } else {
        null_mut()
    };
    // Rows still waiting for their listing are not worth keeping
    let keep = !from.is_null() && (*app).dir_scan_pending == FALSE;
    cancel_listing_scans(app);

    let had_rows = !(*to).tree_state.is_null();
    let old = explorer_tree_swap_state((*app).tree, (*to).tree_state.cast());
    (*to).tree_state = null_mut();
    let old_git = (*app).git_state;
    (*app).git_state = (*to).git_state;
    (*to).git_state = null_mut();

    if keep {
        (*from).tree_state = old.cast();
        (*from).git_state = old_git;
    } else {
        explorer_tree_state_free(old);
        git_state_free(old_git.cast());
    }
    had_rows
}

/// Show the panels of workspace ws as it records them: visibility and the
/// preview/terminal orientation (a shown terminal panel gets a terminal)
unsafe fn show_ws_panels(app: *mut AppData, ws: *const VirtualLayout) {
    let ws = &*ws;
    if !(*app).left_vbox.is_null() {
        gtk::gtk_widget_set_visible((*app).left_vbox, ws.files_vis);
    }
    if !(*app).viewer_box.is_null() {
        gtk::gtk_widget_set_visible((*app).viewer_box, ws.preview_vis);
    }
    if !(*app).editor_box.is_null() {
        gtk::gtk_widget_set_visible((*app).editor_box, ws.editor_dedicated);
    }
    editor_swap_place(app);
    if !(*app).right_paned.is_null() {
        gtk::gtk_orientable_set_orientation((*app).right_paned.cast(), ws.right_orient);
        gtk::gtk_widget_set_visible((*app).right_paned,
                                    (ws.preview_vis != FALSE || ws.editor_dedicated != FALSE || ws.term_vis != FALSE) as _);
    }
    if !(*app).term_scroll.is_null() {
        gtk::gtk_widget_set_visible((*app).term_scroll, ws.term_vis);
    }

    #[cfg(have_vte)]
    if ws.term_vis != FALSE && !crate::terminal::terminal::terminal_workspace_box(ws).is_null() {
        let panes = crate::terminal::terminal::term_visible_panes(app);
        if (*panes).len == 0 {
            crate::terminal::terminal::term_spawn_pane(app, FALSE);
        }
        gffi::g_ptr_array_unref(panes);
    }
}

/// The modules with pages of their own in a workspace: it is being hidden
unsafe fn tabs_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    project_search_workspace_hidden(app, ws);
    help_guide_workspace_hidden(app, ws);
    launcher_tab_workspace_hidden(app, ws);
    sysmon_tab_workspace_hidden(app, ws);
    diagnostics_tab_workspace_hidden(app, ws);
    welcome_tab_workspace_hidden(app, ws);
    disk_usage_tab_workspace_hidden(app, ws);
    deep_search_tab_workspace_hidden(app, ws);
    code_problems_workspace_hidden(app, ws);
    code_refs_workspace_hidden(app, ws);
    task_page_workspace_hidden(app, ws);
    debug_tab_workspace_hidden(app, ws);
    browser_workspace_hidden(app, ws);
    canvas_view_workspace_hidden(app, ws);
    video_tab_workspace_hidden(app, ws);
    ipynb_tab_workspace_hidden(app, ws);
    diff_tab_workspace_hidden(app, ws);
    games_workspace_hidden(app, ws);
    #[cfg(have_vte)]
    crate::terminal::terminal::terminal_workspace_hidden(app, ws);
}

/// ... and shown again
unsafe fn tabs_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    project_search_workspace_shown(app, ws);
    help_guide_workspace_shown(app, ws);
    sysmon_tab_workspace_shown(app, ws);
    diagnostics_tab_workspace_shown(app, ws);
    welcome_tab_workspace_shown(app, ws);
    disk_usage_tab_workspace_shown(app, ws);
    deep_search_tab_workspace_shown(app, ws);
    code_problems_workspace_shown(app, ws);
    code_refs_workspace_shown(app, ws);
    task_page_workspace_shown(app, ws);
    debug_tab_workspace_shown(app, ws);
    browser_workspace_shown(app, ws);
    launcher_tab_workspace_shown(app, ws);
    canvas_view_workspace_shown(app, ws);
    video_tab_workspace_shown(app, ws);
    ipynb_tab_workspace_shown(app, ws);
    diff_tab_workspace_shown(app, ws);
    games_workspace_shown(app, ws);
    #[cfg(have_vte)]
    crate::terminal::terminal::terminal_workspace_shown(app, ws);
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn workspace_switch(app: *mut AppData, idx: c_int) {
    if app.is_null() || idx < 0 || idx >= (*app).num_workspaces {
        return;
    }
    let ws_changed = idx != (*app).current_ws;
    let mut restored_rows = false;
    if ws_changed && (*app).current_ws >= 0 {
        layout_history_flush(app);
        workspace_save_current(app);
    }
    (*app).switching_ws = TRUE;
    app_layout_hold(app);

    if ws_changed {
        audio_preview_stop(app);
        video_preview_stop(app);
        let panel = editor_detach_tabs(app);
        if (*app).current_ws >= 0 && (*app).current_ws < (*app).num_workspaces {
            let cur = ws_at(app, (*app).current_ws);
            (*cur).editor_panel = panel;
            tabs_workspace_hidden(app, cur);
        } else if !panel.is_null() {
            gobject::g_object_unref(panel.cast());
        }
        restored_rows = swap_explorer_rows(app, idx);
    }

    (*app).current_ws = idx;

    let ws = ws_at(app, idx);
    let target_path = gffi::g_strdup((*ws).selected_path);
    (*app).editor_dedicated = (*ws).editor_dedicated;

    if ws_changed {
        let panel = (*ws).editor_panel;
        (*ws).editor_panel = null_mut();
        editor_attach_tabs(app, (*ws).editors.cast(), panel);
        editor_watch_check_all(app);
        tabs_workspace_shown(app, ws);
    }

    show_ws_panels(app, ws);

    let need_rescan = (*app).dir_scan_pending != FALSE
                      || gffi::g_strcmp0((*app).base_dir, (*ws).base_dir) != 0
                      || (*app).show_hidden != (*ws).show_hidden
                      || (*app).sidebar_view != (*ws).sidebar_view
                      || (*app).sort_mode != (*ws).sort_mode
                      || !ws_paths_equal((*app).expanded_paths, (*ws).expanded_paths);

    (*app).show_hidden = (*ws).show_hidden;
    (*app).sidebar_view = (*ws).sidebar_view;
    (*app).game_mode_unlocked = (*ws).games_unlocked;
    (*app).game_mode_just_unlocked = FALSE;
    (*app).sort_mode = (*ws).sort_mode;
    gffi::g_free((*app).current_remote_id.cast());
    (*app).current_remote_id = gffi::g_strdup((*ws).remote_id);
    if !(*ws).base_dir.is_null() && gffi::g_strcmp0((*app).base_dir, (*ws).base_dir) != 0 {
        gffi::g_free((*app).base_dir.cast());
        (*app).base_dir = gffi::g_strdup((*ws).base_dir);
    }
    if !(*app).expanded_paths.is_null() {
        gffi::g_hash_table_destroy((*app).expanded_paths);
    }
    (*app).expanded_paths = clone_ws_paths((*ws).expanded_paths);
    sync_directory_monitors(app);

    if preview_state_raw(app) != (*ws).render_raw {
        preview_state_set_raw(app, (*ws).render_raw);
        (*app).file_dirty = TRUE;
    }
    preview_tagbar_set_wanted(app, (*ws).preview_tagbar);
    minimap_viewer_set_enabled(app, (*ws).preview_minimap);
    let notebook = (*app).notebook;
    if (*app).editor_dedicated != FALSE {
        // The dedicated panel's notebooks kept their own current tab
        if !notebook.is_null() {
            gtk::gtk_notebook_set_current_page(notebook.cast(), 0);
        }
    } else if !notebook.is_null() {
        let n_pages = gtk::gtk_notebook_get_n_pages(notebook.cast());
        let target_page = if (*ws).notebook_page >= 0 && (*ws).notebook_page < n_pages { (*ws).notebook_page } else { 0 };
        gtk::gtk_notebook_set_current_page(notebook.cast(), target_page);
    }

    app_emit(app, APP_EVENT_CHROME_CHANGED);

    let files_view = (*app).sidebar_view == SIDEBAR_VIEW_FILES;
    // Selecting a row below goes back to the Preview tab: the workspace's
    // editor tab is put back in front after it
    let notebook = (*app).notebook;
    let page = if !notebook.is_null() && (*app).editor_dedicated == FALSE {
        gtk::gtk_notebook_get_current_page(notebook.cast())
    } else {
        -1
    };
    if restored_rows && files_view {
        // The rows are this workspace's own, as it was left: preview its
        // selection now, then check the directory quietly in the background
        if !tree_nav_selected(app).is_null() {
            gobject::g_signal_emit_by_name((*app).tree.cast(), c"selection-changed".as_ptr());
        } else if target_path.is_null() || select_by_path(app, target_path) == FALSE {
            select_first_row(app);
        }
        check_listing(app);
    } else if need_rescan || ws_changed {
        refresh_listing_with_path(app, target_path);
        if (*app).sidebar_view != SIDEBAR_VIEW_FILES {
            // Bookmarks, notes and remote views are rebuilt at once, keeping the
            // row selected before the switch (or none): select this workspace's
            // row instead, which also refreshes the preview
            let found = !target_path.is_null() && *target_path != 0 && select_by_path(app, target_path) != FALSE;
            if !found && tree_nav_selected(app).is_null() {
                select_first_row(app);
            }
        }
    } else if !target_path.is_null() {
        if select_by_path(app, target_path) == FALSE {
            select_first_row(app);
        }
    } else {
        select_first_row(app);
    }
    if page > 0 && page < gtk::gtk_notebook_get_n_pages((*app).notebook.cast()) {
        gtk::gtk_notebook_set_current_page((*app).notebook.cast(), page);
    }

    minimap_update_visibility(app);
    workspace_apply_positions(app);
    (*app).switching_ws = FALSE;
    workspace_save_current(app);
    if ws_changed {
        layout_history_workspace_changed(app);
    }
    gffi::g_free(target_path.cast());

    if (*ws).files_vis != FALSE && !(*app).tree_view.is_null() {
        gtk::gtk_widget_grab_focus((*app).tree_view);
    } else if (*ws).notebook_page > 0 && !(*app).editors.is_null() {
        let cur_tab = editor_current_tab(app);
        if !cur_tab.is_null() && !(*cur_tab).view.is_null() {
            gtk::gtk_widget_grab_focus((*cur_tab).view);
        } else if (*ws).preview_vis != FALSE && !(*app).text_view.is_null() {
            gtk::gtk_widget_grab_focus((*app).text_view);
        }
    } else if (*ws).preview_vis != FALSE && !(*app).text_view.is_null() {
        gtk::gtk_widget_grab_focus((*app).text_view);
    }
}

/// Show the panels the current workspace records (visibility, orientation,
/// split sizes) without switching it: no rescan, no focus change
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn workspace_show_panels(app: *mut AppData) {
    if app.is_null() || (*app).current_ws < 0 || (*app).current_ws >= (*app).num_workspaces {
        return;
    }
    let ws = ws_at(app, (*app).current_ws);
    (*app).switching_ws = TRUE;
    show_ws_panels(app, ws);
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    minimap_update_visibility(app);
    workspace_apply_positions(app);
    (*app).switching_ws = FALSE;
    workspace_save_current(app);
}

/// Default layout of new workspaces (layouts.ini, built-in if none). Caller frees.
unsafe fn load_default_layout() -> *mut SavedLayout {
    let path = layout_store_default_path();
    let def = layout_store_load_default(path);
    gffi::g_free(path.cast());
    def
}

/// Panels of the default layout on a workspace (its folder and view are kept)
unsafe fn set_default_panels(ws: *mut VirtualLayout, def: *const SavedLayout) {
    let ws = &mut *ws;
    let def = &*def;
    ws.files_vis = def.files_vis;
    ws.preview_vis = def.preview_vis;
    ws.term_vis = def.term_vis;
    ws.right_orient = if def.stacked != FALSE { gtk::GTK_ORIENTATION_VERTICAL } else { gtk::GTK_ORIENTATION_HORIZONTAL };
    ws.main_frac = def.main_frac;
    ws.right_frac = def.right_frac;
    ws.editor_frac = def.editor_frac; // no editor yet: the dedicated panel opens with them
    ws.editor_first = def.editor_left;
    if ws.files_vis == FALSE && ws.preview_vis == FALSE && ws.term_vis == FALSE {
        ws.preview_vis = TRUE;
    }
}

/// After the switch to the workspace (which opens one terminal): its terminal panes
unsafe fn apply_default_terminals(app: *mut AppData, def: *const SavedLayout) {
    #[cfg(have_vte)]
    {
        let tree = if (*def).term_vis != FALSE { term_layout_parse((*def).terminals) } else { null_mut() };
        if term_layout_count(tree) > 1 {
            crate::terminal::term_layout::term_layout_apply(app, (*def).terminals);
            workspace_apply_positions(app);
        }
        term_layout_free(tree);
    }
    #[cfg(not(have_vte))]
    {
        let _ = (app, def, term_layout_parse, term_layout_count, term_layout_free);
    }
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn workspace_add(app: *mut AppData) {
    if app.is_null() || (*app).num_workspaces >= MAX_VIRTUAL_LAYOUTS as c_int {
        return;
    }
    // Save the current workspace intact before creating the new one
    workspace_save_current(app);

    // A new workspace starts from the default view (start directory, files
    // view) with the panels of the default layout, never from a copy of the
    // current workspace
    let new_idx = (*app).num_workspaces;
    init_workspace_slot(app, new_idx, (*app).start_dir);
    let def = load_default_layout();
    set_default_panels(ws_at(app, new_idx), def);
    (*app).num_workspaces += 1;
    ws_minimap_update_size(app);
    workspace_switch(app, new_idx); // opens one terminal if term_vis
    apply_default_terminals(app, def);
    layout_history_reset_current(app);
    saved_layout_free(def.cast());
}

/// Session restore: give workspace idx this folder, expanded folders,
/// selection, hidden files, sort and explorer view, and show it
///
/// # Safety
/// `app` NULL or the application; `expanded` NULL or a NULL-terminated array.
#[no_mangle]
pub unsafe extern "C" fn workspace_restore_state(app: *mut AppData, idx: c_int, dir: *const c_char,
                                                 expanded: *const *const c_char, selected: *const c_char,
                                                 show_hidden: gffi::gboolean, sort_mode: c_int, view: c_int) {
    if app.is_null() || idx < 0 || idx >= (*app).num_workspaces || dir.is_null() {
        return;
    }
    if idx == (*app).current_ws {
        workspace_save_current(app); // keep its panels
    }
    let ws = &mut *ws_at(app, idx);
    gffi::g_free(ws.base_dir.cast());
    ws.base_dir = gffi::g_strdup(dir);
    gffi::g_hash_table_remove_all(ws.expanded_paths);
    let mut p = expanded;
    while !p.is_null() && !(*p).is_null() {
        if gffi::g_str_has_prefix(*p, dir) != FALSE {
            gffi::g_hash_table_add(ws.expanded_paths, gffi::g_strdup(*p).cast());
        }
        p = p.add(1);
    }
    gffi::g_free(ws.selected_path.cast());
    ws.selected_path = gffi::g_strdup(selected);
    ws.show_hidden = show_hidden;
    ws.sort_mode = if (0..SORT_COUNT).contains(&sort_mode) { sort_mode } else { SORT_NAME };
    // The games view needs its unlock, never restored
    let known = view == SIDEBAR_VIEW_BOOKMARKS || view == SIDEBAR_VIEW_NOTES || view == SIDEBAR_VIEW_REMOTE;
    ws.sidebar_view = if known { view } else { SIDEBAR_VIEW_FILES };
    workspace_switch(app, idx); // lists the folder with that state
}

/// Startup: give the current workspace the panels of the default layout
/// (layouts.ini) when it has been customized
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn workspace_apply_default_layout(app: *mut AppData) {
    if app.is_null() || (*app).current_ws < 0 || (*app).current_ws >= (*app).num_workspaces {
        return;
    }
    let def = load_default_layout();
    if layout_store_is_customized(def) != FALSE {
        set_default_panels(ws_at(app, (*app).current_ws), def);
        workspace_switch(app, (*app).current_ws); // re-applies the current workspace
        apply_default_terminals(app, def);
    }
    saved_layout_free(def.cast());
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn workspace_remove(app: *mut AppData, idx: c_int) {
    if app.is_null() || (*app).num_workspaces <= 1 || idx < 0 || idx >= (*app).num_workspaces {
        return;
    }
    let rm = ws_at(app, idx);
    if !(*rm).editors.is_null() && editor_confirm_discard_workspace(app, (*rm).editors.cast()) == FALSE {
        return;
    }

    canvas_view_workspace_removed(app, rm); // saved before the panel goes
    video_tab_workspace_removed(app, rm);
    ipynb_tab_workspace_removed(app, rm); // saved before the panel goes
    diff_tab_workspace_removed(app, rm);
    games_workspace_removed(app, rm);
    if idx == (*app).current_ws {
        let panel = editor_detach_tabs(app);
        if !panel.is_null() {
            gobject::g_object_unref(panel.cast());
        }
    } else {
        workspace_save_current(app);
    }

    // The teardown below emits events whose handlers save the current
    // workspace (maybe this one, half freed): no saving until the switch
    (*app).switching_ws = TRUE;
    let r = &mut *rm;
    gffi::g_free(r.base_dir.cast());
    r.base_dir = null_mut();
    if !r.expanded_paths.is_null() {
        gffi::g_hash_table_destroy(r.expanded_paths);
        r.expanded_paths = null_mut();
    }
    gffi::g_free(r.selected_path.cast());
    r.selected_path = null_mut();
    if !r.tree_state.is_null() {
        explorer_tree_state_free(r.tree_state.cast());
        r.tree_state = null_mut();
    }
    if !r.git_state.is_null() {
        git_state_free(r.git_state.cast());
        r.git_state = null_mut();
    }
    gffi::g_free(r.remote_id.cast());
    r.remote_id = null_mut();
    nav_history_workspace_removed(rm);
    layout_history_workspace_removed(rm);
    project_search_workspace_removed(app, rm);
    help_guide_workspace_removed(app, rm);
    sysmon_tab_workspace_removed(app, rm);
    diagnostics_tab_workspace_removed(app, rm);
    welcome_tab_workspace_removed(app, rm);
    disk_usage_tab_workspace_removed(app, rm);
    deep_search_tab_workspace_removed(app, rm);
    code_problems_workspace_removed(app, rm);
    code_refs_workspace_removed(app, rm);
    task_page_workspace_removed(app, rm);
    debug_tab_workspace_removed(app, rm);
    browser_workspace_removed(app, rm);
    launcher_tab_workspace_removed(app, rm);
    #[cfg(have_vte)]
    crate::terminal::terminal::terminal_workspace_removed(app, rm);

    editor_free_tabs(app, (*rm).editors.cast(), FALSE);
    (*rm).editors = null_mut();
    if !(*rm).editor_panel.is_null() {
        gobject::g_object_unref((*rm).editor_panel.cast());
        (*rm).editor_panel = null_mut();
    }

    let n = (*app).num_workspaces;
    for i in idx..n - 1 {
        std::ptr::copy_nonoverlapping(ws_at(app, i + 1), ws_at(app, i), 1);
    }
    std::ptr::write_bytes(ws_at(app, n - 1), 0, 1);
    (*app).num_workspaces -= 1;

    let mut target = (*app).current_ws;
    if target >= (*app).num_workspaces {
        target = (*app).num_workspaces - 1;
    } else if idx < (*app).current_ws {
        target = (*app).current_ws - 1;
    }
    (*app).current_ws = -1;
    (*app).switching_ws = FALSE;
    ws_minimap_update_size(app);
    workspace_switch(app, target);
}

/// Show or hide the preview's tagbar in every workspace (a preference
/// changed); otherwise each workspace keeps its own
///
/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn workspace_set_preview_tagbar(app: *mut AppData, shown: gffi::gboolean) {
    for i in 0..(*app).num_workspaces {
        (*ws_at(app, i)).preview_tagbar = shown;
    }
    preview_tagbar_set_wanted(app, shown);
}

/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn workspace_set_preview_minimap(app: *mut AppData, enabled: gffi::gboolean) {
    for i in 0..(*app).num_workspaces {
        (*ws_at(app, i)).preview_minimap = enabled;
    }
    minimap_viewer_set_enabled(app, enabled);
}

/// Redraw the minimap (a workspace's layout changed)
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn workspace_minimap_redraw(app: *mut AppData) {
    let v: *mut WorkspaceView = if app.is_null() { null_mut() } else { (*app).workspace_view.cast() };
    if !v.is_null() && !(*v).minimap.is_null() {
        gtk::gtk_widget_queue_draw((*v).minimap);
    }
}

/// Forget the minimap and the layout being applied (at exit)
///
/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn workspace_view_free(app: *mut AppData) {
    // After the main loop: no frame can run the tick callback any more
    gffi::g_free((*app).workspace_view);
    (*app).workspace_view = null_mut();
}
