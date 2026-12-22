//! Virtual workspaces (Alt+1..8): per-workspace layout snapshots and the
//! top-bar workspace minimap (workspace/workspace.rs; the minimap is in
//! workspace_minimap.rs).
//!
//! The workspaces live in AppData (a raw pointer until step 6); the widgets
//! are handled through gtk4-rs.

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
use crate::core::app_types::{VirtualLayout, MAX_VIRTUAL_LAYOUTS, App};
use crate::debug::debug_tab::{debug_tab_workspace_hidden, debug_tab_workspace_removed, debug_tab_workspace_shown};
use crate::diskuse::disk_usage_tab::{disk_usage_tab_workspace_hidden, disk_usage_tab_workspace_removed,
                                     disk_usage_tab_workspace_shown};
use crate::editor::editor::{editor_attach_tabs, editor_confirm_discard_workspace, editor_current_tab, editor_detach_tabs,
                            editor_free_tabs};
use crate::editor::editor_swap::editor_swap_place;
use crate::editor::editor_watch::editor_watch_check_all;
use crate::explorer::explorer_tree::{explorer_tree_get_selected, ExplorerTreeState};
use crate::explorer::file_list_nav::{cancel_listing_scans, check_listing, refresh_listing_with_path};
use crate::explorer::fs_watch::sync_directory_monitors;
use crate::explorer::nav_history::nav_history_workspace_removed;
use crate::explorer::tree_nav::{select_by_path, select_first_row, tree_nav_selected, tree_nav_tree};
use crate::games::games::{games_workspace_hidden, games_workspace_removed, games_workspace_shown};
use crate::git::git_state::{git_state_put, git_state_take};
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
use crate::widgets::panels::{explorer_default_width, workspace_width};
use crate::workspace::layout_store::{layout_store_default_path, layout_store_load_default, term_layout_count,
                                     term_layout_parse, SavedLayout};
use crate::workspace::workspace_minimap::ws_minimap_update_size;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::translate::from_glib_full;
use gtk4::prelude::*;
use gtk4::{glib, Notebook, Orientation, Paned};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int};
use std::ptr::null_mut;
use std::rc::Rc;

type Widget = gtk::GtkWidget;
const FALSE: gffi::gboolean = 0;

use crate::core::app_types::{SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_NOTES,
                             SIDEBAR_VIEW_REMOTE, SORT_COUNT, SORT_NAME};
/// SPLIT_SIDE_DEFAULT_SHARE (split_ratio.rs)
pub(crate) const SPLIT_SIDE_DEFAULT_SHARE: f64 = 0.25;

/// Private to this module: the workspace minimap of the top bar and the
/// layout being applied after a switch (in the application's Ext)
pub(crate) struct WorkspaceView {
    pub(crate) minimap: glib::WeakRef<gtk4::Widget>, // top-bar minimap (create_workspace_minimap()), or none
    pub(crate) hover: Cell<c_int>,   // workspace under the pointer in the minimap, -1: none
    tick_id: Cell<Option<gtk4::TickCallbackId>>, // tick callback applying split positions
    apply_frames: Cell<c_int>,       // frames since the positions started to be applied
    retry_count: Cell<c_int>,        // waits for the widgets to be allocated
}

impl Default for WorkspaceView {
    fn default() -> Self {
        WorkspaceView {
            minimap: glib::WeakRef::new(),
            hover: Cell::new(-1),
            tick_id: Cell::new(None),
            apply_frames: Cell::new(0),
            retry_count: Cell::new(0),
        }
    }
}

impl WorkspaceView {
    /// A tick callback applies the split positions
    fn ticking(&self) -> bool {
        let id = self.tick_id.take();
        let ticking = id.is_some();
        self.tick_id.set(id);
        ticking
    }
}

/// The minimap and layout state of the application, made on first use
pub(crate) fn view_get(app: App) -> Rc<WorkspaceView> {
    app.ext.get_or_init::<WorkspaceView>()
}

/// The minimap and layout state, None before view_get() (or for a NULL app)
pub(crate) fn view_of(app: App) -> Option<Rc<WorkspaceView>> {
    app.ext.get::<WorkspaceView>()
}

/// The widget of a raw pointer of AppData, None for NULL; a plain reference
/// (a floating widget stays floating)
fn widget_of(p: *mut Widget) -> Option<gtk4::Widget> {
    // SAFETY: NULL or a live widget of the application's data
    (!p.is_null()).then(|| unsafe { from_glib_full(gobject::g_object_ref(p.cast()) as *mut Widget) })
}

fn paned_of(p: *mut Widget) -> Option<Paned> {
    widget_of(p).and_then(|w| w.downcast().ok())
}

fn notebook_of(p: *mut Widget) -> Option<Notebook> {
    widget_of(p).and_then(|w| w.downcast().ok())
}

fn set_visible(p: *mut Widget, visible: gffi::gboolean) {
    if let Some(w) = widget_of(p) {
        w.set_visible(visible != FALSE);
    }
}

fn is_visible(p: *mut Widget) -> gffi::gboolean {
    widget_of(p).is_some_and(|w| w.get_visible()) as gffi::gboolean
}

fn orientation(o: gtk::GtkOrientation) -> Orientation {
    if o == gtk::GTK_ORIENTATION_VERTICAL { Orientation::Vertical } else { Orientation::Horizontal }
}

unsafe fn ws_at(app: App, idx: c_int) -> *mut VirtualLayout {
    (&raw mut (*app.as_raw()).workspaces).cast::<VirtualLayout>().add(idx as usize)
}

/// Default view of a workspace: files view of `dir` (hidden files off, sorted
/// by name), explorer and preview shown, no terminal, no editor
fn init_workspace_slot(app: App, idx: c_int, dir: Option<Vec<u8>>) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let ws = ws_at(app, idx);
        *ws = VirtualLayout::default();
        let w = &mut *ws;
        w.files_vis.set(true);
        w.preview_vis.set(true);
        w.term_vis.set(false);
        w.right_orient.set(gtk::GTK_ORIENTATION_HORIZONTAL);
        w.main_frac.set(0.0); // the explorer's default width
        w.right_frac.set(0.70);
        w.base_dir.set(dir.or_else(|| app.base_dir.get()).as_deref());
        w.expanded_paths = Default::default();
        w.selected_path.clear();
        w.show_hidden.set(false);
        w.sidebar_view.set(SIDEBAR_VIEW_FILES);
        w.sort_mode.set(SORT_NAME);
        w.notebook_page.set(0);
        w.editors.borrow_mut().clear();
        w.editor_dedicated.set(false);
        w.editor_first.set(false);
        w.editor_frac.set(0.50);
        w.render_raw.set(false);
        w.preview_tagbar.set(app.settings.get().preview_tagbar != 0); // the preferences
        w.preview_minimap.set(app.settings.get().minimap != 0);
        #[cfg(have_vte)]
        crate::terminal::terminal::terminal_workspace_init(app, &*ws);
    }
}

pub fn workspaces_init(app: App) {
    let v = view_get(app);
    app.num_workspaces.set(1);
    app.current_ws.set(0);
    v.hover.set(-1);
    app.switching_ws.set(false);
    app_layout_release(app);
    app.dir_scan_pending.set(false);
    drop(v.tick_id.take());
    v.apply_frames.set(0);
    v.retry_count.set(0);
    init_workspace_slot(app, 0, app.base_dir.get());
    #[cfg(have_vte)]
    crate::terminal::terminal::terminal_workspace_shown(app, &app.workspaces[0]);
}

pub fn workspace_save_current(app: App) {
    // SAFETY: the widgets of the application's fields, used on the GTK thread
    unsafe {
        let a = app;
        if a.switching_ws.get() || a.current_ws.get() < 0 || a.current_ws.get() >= a.num_workspaces.get() || a.left_vbox.ptr().is_null()
           || a.viewer_box.ptr().is_null() || a.term_scroll.ptr().is_null() {
            return;
        }
        let v = view_get(app);
        let ws = &mut *ws_at(app, app.current_ws.get());
        ws.files_vis.set(is_visible(app.left_vbox.ptr()) != 0);
        ws.preview_vis.set(is_visible(app.viewer_box.ptr()) != 0);
        ws.term_vis.set(is_visible(app.term_scroll.ptr()) != 0);
        ws.show_hidden.set(app.show_hidden.get());
        ws.sidebar_view.set(app.sidebar_view.get());
        ws.games_unlocked.set(app.game_mode_unlocked.get());
        ws.sort_mode.set(app.sort_mode.get());
        ws.render_raw.set(preview_state_raw(app) != 0);
        ws.preview_tagbar.set(preview_tagbar_wanted(app) != 0);
        ws.preview_minimap.set(minimap_viewer_enabled(app) != 0);
        ws.editor_dedicated.set(app.editor_dedicated.get());
        let nb = if app.editor_dedicated.get() && !app.editor_notebook.ptr().is_null() {
            notebook_of(app.editor_notebook.ptr())
        } else {
            notebook_of(app.notebook.ptr())
        };
        if let Some(cur_page) = nb.and_then(|nb| nb.current_page()) {
            ws.notebook_page.set(cur_page as c_int);
        }
        ws.remote_id.set(app.current_remote_id.get().as_deref());

        ws.base_dir.set(app.base_dir.get().as_deref());

        let paths = app.expanded_paths.borrow().clone();
        *ws.expanded_paths.borrow_mut() = paths;

        if !app.tree.ptr().is_null() && !app.dir_scan_pending.get() {
            let row = explorer_tree_get_selected(app.tree.ptr().cast());
            ws.selected_path.set(if row.is_null() { None } else { crate::glib::cstr((*row).path) });
        }

        if let Some(right) = paned_of(app.right_paned.ptr()) {
            ws.right_orient.set(if right.orientation() == Orientation::Vertical {
                gtk::GTK_ORIENTATION_VERTICAL
            } else {
                gtk::GTK_ORIENTATION_HORIZONTAL
            });
        }

        if let Some(minimap) = v.minimap.upgrade() {
            minimap.queue_draw();
        }
    }
}

/// The splits of the terminal panes and of the editor panel keep their share
fn apply_paned_fractions_recursive(widget: &gtk4::Widget) {
    if !widget.get_visible() {
        return;
    }
    if let Some(paned) = widget.downcast_ref::<Paned>() {
        if let Some(frac) = crate::gtk_glue::paned_frac_data(paned) {
            let len = if paned.orientation() == Orientation::Vertical { paned.height() } else { paned.width() };
            if len > 40 {
                paned.set_position((frac * len as f64 + 0.5) as c_int);
            }
        }
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        apply_paned_fractions_recursive(&c);
        child = c.next_sibling();
    }
}

/// Width of a paned's separator along its orientation (set by the theme CSS);
/// measured, so it is right even before the paned is allocated
fn paned_handle_size(paned: &Paned) -> c_int {
    let mut child = paned.first_child();
    while let Some(c) = child {
        if c.css_name() == "separator" {
            return c.measure(paned.orientation(), -1).0;
        }
        child = c.next_sibling();
    }
    0
}

fn apply_ws_positions_now(app: App) -> bool {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        if app.current_ws.get() < 0 || app.current_ws.get() >= app.num_workspaces.get() {
            return true;
        }
        let ws = &mut *ws_at(app, app.current_ws.get());
        let main_paned = paned_of(app.main_paned.ptr());
        let mut ready = true;
        let (mw, mh) = main_paned.as_ref().map_or((0, 0), |p| (p.width(), p.height()));
        let mut total_w = workspace_width(app);
        if total_w <= 0 {
            total_w = mw;
        }

        let mut target_file_w = (ws.main_frac.get() * total_w as f64 + 0.5) as c_int;
        if ws.main_frac.get() <= 0.0 {
            // The explorer's default width: absolute, then kept as a share like
            // a width the user chose
            let def_w = explorer_default_width(app);
            if def_w > 0 && total_w > 0 {
                target_file_w = def_w;
                ws.main_frac.set(clamp(def_w as f64 / total_w as f64, 0.05, 0.95));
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
        if let Some(main) = main_paned.as_ref().filter(|_| ws.files_vis.get() && mw > 60) {
            right_w = mw - target_file_w - paned_handle_size(main);
        }

        if let Some(main) = main_paned.as_ref().filter(|_| ws.files_vis.get()) {
            if ws.preview_vis.get() || ws.editor_dedicated.get() || ws.term_vis.get() {
                if mw > 60 {
                    main.set_position(target_file_w);
                } else {
                    ready = false;
                }
            }
        }

        let editor_paned = paned_of(app.editor_paned.ptr());
        let right_paned = paned_of(app.right_paned.ptr());
        if let Some(editor_paned) = editor_paned.filter(|_| ws.preview_vis.get() && ws.editor_dedicated.get()) {
            let mut ew = editor_paned.width();
            if ew <= 40 {
                if let Some(right) = right_paned.as_ref().filter(|_| ws.term_vis.get() && ws.right_orient.get() == gtk::GTK_ORIENTATION_HORIZONTAL) {
                    let r_pos = right.position();
                    if r_pos > 40 {
                        ew = r_pos;
                    }
                } else if mw > 40 {
                    ew = right_w;
                }
            }
            if ew > 40 {
                // editor_frac is the preview's share, on either side
                let start = if ws.editor_first.get() { 1.0 - ws.editor_frac.get() } else { ws.editor_frac.get() };
                editor_paned.set_position((start * ew as f64 + 0.5) as c_int);
            } else {
                ready = false;
            }
        }

        let right_shown = ws.preview_vis.get() || ws.editor_dedicated.get() || ws.term_vis.get();
        if let Some(right_paned) = right_paned.filter(|_| right_shown) {
            right_paned.set_resize_start_child(false);
            right_paned.set_resize_end_child(true);

            let mut len = if ws.right_orient.get() == gtk::GTK_ORIENTATION_VERTICAL { right_paned.height() } else { right_paned.width() };
            if ws.right_orient.get() == gtk::GTK_ORIENTATION_HORIZONTAL {
                if view_get(app).apply_frames.get() <= 1 || len <= 40 {
                    len = right_w;
                }
            } else if len <= 40 && mh > 40 {
                len = mh;
            }

            if len > 40 {
                right_paned.set_position((ws.right_frac.get() * len as f64 + 0.5) as c_int);
            } else {
                ready = false;
            }
        }

        #[cfg(have_vte)]
        {
            if let Some(term_box) = crate::terminal::terminal::workspace_box(ws).filter(|_| ws.term_vis.get()) {
                apply_paned_fractions_recursive(term_box.upcast_ref());
            }
        }
        if let Some(editor_box) = widget_of(app.editor_box.ptr()).filter(|_| ws.editor_dedicated.get()) {
            apply_paned_fractions_recursive(&editor_box);
        }
        ready
    }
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

/// A frame of the main paned while the positions are applied
fn workspace_apply_positions_tick(app: App) -> gtk4::glib::ControlFlow {
    {
        let v = view_get(app);
        v.apply_frames.set(v.apply_frames.get() + 1);

        if v.apply_frames.get() <= 3 {
            let ready = apply_ws_positions_now(app);
            let v = view_get(app);
            if !ready && v.apply_frames.get() == 2 && v.retry_count.get() < 10 {
                v.retry_count.set(v.retry_count.get() + 1);
                v.apply_frames.set(1); // wait until widgets are allocated
            }
            return gtk4::glib::ControlFlow::Continue;
        }

        app_layout_release(app);
        drop(view_get(app).tick_id.take()); // removed by the Break below
        pdf_preview_refit(app); // the pane sizes are final now
        if let Some(minimap) = view_get(app).minimap.upgrade() {
            minimap.queue_draw();
        }
        gtk4::glib::ControlFlow::Break
    }
}

pub fn workspace_apply_positions(app: App) {
    {
        if app.main_paned.ptr().is_null() {
            return;
        }
        let v = view_get(app);
        app_layout_hold(app);
        v.apply_frames.set(0);
        v.retry_count.set(0);
        apply_ws_positions_now(app);
        let v = view_get(app);
        if !v.ticking() {
            if let Some(main) = widget_of(app.main_paned.ptr()) {
                // SAFETY: the application, alive while the main paned runs frames
                let id = main.add_tick_callback(move |_, _| workspace_apply_positions_tick(app));
                v.tick_id.set(Some(id));
            }
        }
    }
}

/// The explorer rows of a workspace put aside while another one is shown
/// (in the workspace's Ext; None: none kept)
#[derive(Default)]
struct ParkedRows(RefCell<Option<ExplorerTreeState>>);

/// Put the explorer rows (and git badges) of the current workspace aside and
/// show those of workspace idx. FALSE when idx had none: the tree is left empty.
fn swap_explorer_rows(app: App, idx: c_int) -> bool {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let to = ws_at(app, idx);
        let from = if app.current_ws.get() >= 0 && app.current_ws.get() < app.num_workspaces.get() {
            ws_at(app, app.current_ws.get())
        } else {
            null_mut()
        };
        // Rows still waiting for their listing are not worth keeping
        let keep = !from.is_null() && !app.dir_scan_pending.get();
        cancel_listing_scans(app);

        let parked = (*to).ext.take::<ParkedRows>().and_then(|p| p.0.take());
        let had_rows = parked.is_some();
        let old = tree_nav_tree(app).map(|tree| tree.swap_state(parked));
        let old_git = git_state_take(&app.ext);
        git_state_put(&app.ext, git_state_take(&(*to).ext));

        if keep {
            let replaced = (*from).ext.get_or_init::<ParkedRows>().0.replace(old);
            drop(replaced);
            git_state_put(&(*from).ext, old_git);
        } else {
            drop(old);
            drop(old_git);
        }
        had_rows
    }
}

/// Show the panels of workspace ws as it records them: visibility and the
/// preview/terminal orientation (a shown terminal panel gets a terminal)
fn show_ws_panels(app: App, ws: &VirtualLayout) {
    let ws = ws;
    set_visible(app.left_vbox.ptr(), i32::from(ws.files_vis.get()));
    set_visible(app.viewer_box.ptr(), i32::from(ws.preview_vis.get()));
    set_visible(app.editor_box.ptr(), i32::from(ws.editor_dedicated.get()));
    editor_swap_place(app);
    if let Some(right) = paned_of(app.right_paned.ptr()) {
        right.set_orientation(orientation(ws.right_orient.get()));
        right.set_visible(ws.preview_vis.get() || ws.editor_dedicated.get() || ws.term_vis.get());
    }
    set_visible(app.term_scroll.ptr(), i32::from(ws.term_vis.get()));

    #[cfg(have_vte)]
    if ws.term_vis.get() && crate::terminal::terminal::workspace_box(ws).is_some() {
        if crate::terminal::terminal::visible_panes(app).is_empty() {
            crate::terminal::terminal::term_spawn_pane(app, FALSE);
        }
    }
}

/// The modules with pages of their own in a workspace: it is being hidden
fn tabs_workspace_hidden(app: App, ws: &VirtualLayout) {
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
fn tabs_workspace_shown(app: App, ws: &VirtualLayout) {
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

pub fn workspace_switch(app: App, idx: c_int) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        if idx < 0 || idx >= app.num_workspaces.get() {
            return;
        }
        let ws_changed = idx != app.current_ws.get();
        let mut restored_rows = false;
        if ws_changed && app.current_ws.get() >= 0 {
            layout_history_flush(app);
            workspace_save_current(app);
        }
        app.switching_ws.set(true);
        app_layout_hold(app);

        if ws_changed {
            audio_preview_stop(app);
            video_preview_stop(app);
            let panel = editor_detach_tabs(app);
            if app.current_ws.get() >= 0 && app.current_ws.get() < app.num_workspaces.get() {
                let cur = ws_at(app, app.current_ws.get());
                (*cur).editor_panel.set_ptr_full(panel);
                tabs_workspace_hidden(app, &*cur);
            } else if !panel.is_null() {
                gobject::g_object_unref(panel.cast());
            }
            restored_rows = swap_explorer_rows(app, idx);
        }

        app.current_ws.set(idx);

        let ws = ws_at(app, idx);
        let target_c = (*ws).selected_path.cstring();
        let target_path = target_c.as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr);
        app.editor_dedicated.set((*ws).editor_dedicated.get());

        if ws_changed {
            let panel = (*ws).editor_panel.take_ptr();
            let tabs = std::mem::take(&mut *(*ws).editors.borrow_mut());
            editor_attach_tabs(app, tabs, panel);
            editor_watch_check_all(app);
            tabs_workspace_shown(app, &*ws);
        }

        show_ws_panels(app, &*ws);

        let need_rescan = app.dir_scan_pending.get()
                          || app.base_dir.get() != (*ws).base_dir.get()
                          || app.show_hidden.get() != ((*ws).show_hidden.get())
                          || app.sidebar_view.get() != (*ws).sidebar_view.get()
                          || app.sort_mode.get() != (*ws).sort_mode.get()
                          || *app.expanded_paths.borrow() != *(*ws).expanded_paths.borrow();

        app.show_hidden.set((*ws).show_hidden.get());
        app.sidebar_view.set((*ws).sidebar_view.get());
        app.game_mode_unlocked.set((*ws).games_unlocked.get());
        app.game_mode_just_unlocked.set(false);
        app.sort_mode.set((*ws).sort_mode.get());
        app.current_remote_id.set((*ws).remote_id.get().as_deref());
        if (*ws).base_dir.is_set() && app.base_dir.get() != (*ws).base_dir.get() {
            app.base_dir.set((*ws).base_dir.get().as_deref());
        }
        let paths = (*ws).expanded_paths.borrow().clone();
        *app.expanded_paths.borrow_mut() = paths;
        sync_directory_monitors(app);

        if preview_state_raw(app) != i32::from((*ws).render_raw.get()) {
            preview_state_set_raw(app, i32::from((*ws).render_raw.get()));
            app.file_dirty.set(true);
        }
        preview_tagbar_set_wanted(app, i32::from((*ws).preview_tagbar.get()));
        minimap_viewer_set_enabled(app, i32::from((*ws).preview_minimap.get()));
        if let Some(notebook) = notebook_of(app.notebook.ptr()) {
            if app.editor_dedicated.get() {
                // The dedicated panel's notebooks kept their own current tab
                notebook.set_current_page(Some(0));
            } else {
                let n_pages = notebook.n_pages() as c_int;
                let target_page = if (*ws).notebook_page.get() >= 0 && (*ws).notebook_page.get() < n_pages { (*ws).notebook_page.get() } else { 0 };
                notebook.set_current_page(Some(target_page as u32));
            }
        }

        app_emit(app, APP_EVENT_CHROME_CHANGED);

        let files_view = app.sidebar_view.get() == SIDEBAR_VIEW_FILES;
        // Selecting a row below goes back to the Preview tab: the workspace's
        // editor tab is put back in front after it
        let page = match notebook_of(app.notebook.ptr()) {
            Some(notebook) if !app.editor_dedicated.get() => notebook.current_page().map_or(-1, |p| p as c_int),
            _ => -1,
        };
        if restored_rows && files_view {
            // The rows are this workspace's own, as it was left: preview its
            // selection now, then check the directory quietly in the background
            if !tree_nav_selected(app).is_null() {
                gobject::g_signal_emit_by_name(app.tree.ptr().cast(), c"selection-changed".as_ptr());
            } else if target_path.is_null() || select_by_path(app, target_path) == FALSE {
                select_first_row(app);
            }
            check_listing(app);
        } else if need_rescan || ws_changed {
            refresh_listing_with_path(app, target_path);
            if app.sidebar_view.get() != SIDEBAR_VIEW_FILES {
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
        if let Some(notebook) = notebook_of(app.notebook.ptr()).filter(|nb| page > 0 && page < nb.n_pages() as c_int) {
            notebook.set_current_page(Some(page as u32));
        }

        minimap_update_visibility(app);
        workspace_apply_positions(app);
        app.switching_ws.set(false);
        workspace_save_current(app);
        if ws_changed {
            layout_history_workspace_changed(app);
        }

        let text_view = widget_of(app.text_view.ptr()).filter(|_| (*ws).preview_vis.get());
        let focus = if (*ws).files_vis.get() && !app.tree_view.ptr().is_null() {
            widget_of(app.tree_view.ptr())
        } else if (*ws).notebook_page.get() > 0 && !app.editors.borrow().is_empty() {
            let cur_tab = editor_current_tab(app);
            if !cur_tab.is_null() && !(*cur_tab).view.ptr().is_null() { widget_of((*cur_tab).view.ptr()) } else { text_view }
        } else {
            text_view
        };
        if let Some(focus) = focus {
            focus.grab_focus();
        }
    }
}

/// Show the panels the current workspace records (visibility, orientation,
/// split sizes) without switching it: no rescan, no focus change
pub fn workspace_show_panels(app: App) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        if app.current_ws.get() < 0 || app.current_ws.get() >= app.num_workspaces.get() {
            return;
        }
        let ws = ws_at(app, app.current_ws.get());
        app.switching_ws.set(true);
        show_ws_panels(app, &*ws);
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        minimap_update_visibility(app);
        workspace_apply_positions(app);
        app.switching_ws.set(false);
        workspace_save_current(app);
    }
}

/// Default layout of new workspaces (layouts.ini, built-in if none)
fn load_default_layout() -> SavedLayout {
    layout_store_load_default(&layout_store_default_path())
}

/// Panels of the default layout on a workspace (its folder and view are kept)
fn set_default_panels(ws: &VirtualLayout, def: &SavedLayout) {
    ws.files_vis.set(def.files_vis != 0);
    ws.preview_vis.set(def.preview_vis != 0);
    ws.term_vis.set(def.term_vis != 0);
    ws.right_orient.set(if def.stacked != FALSE { gtk::GTK_ORIENTATION_VERTICAL } else { gtk::GTK_ORIENTATION_HORIZONTAL });
    ws.main_frac.set(def.main_frac);
    ws.right_frac.set(def.right_frac);
    ws.editor_frac.set(def.editor_frac); // no editor yet: the dedicated panel opens with them
    ws.editor_first.set(def.editor_left != 0);
    if !ws.files_vis.get() && !ws.preview_vis.get() && !ws.term_vis.get() {
        ws.preview_vis.set(true);
    }
}

/// After the switch to the workspace (which opens one terminal): its terminal panes
fn apply_default_terminals(app: App, def: &SavedLayout) {
    #[cfg(have_vte)]
    {
        let tree = if def.term_vis != FALSE { term_layout_parse(def.terminals.to_bytes()) } else { None };
        if term_layout_count(tree.as_deref()) > 1 {
            // SAFETY: the application's widgets, on the GTK thread; a C string
            unsafe {
                crate::terminal::term_layout::term_layout_apply(app, def.terminals.as_ptr());
                workspace_apply_positions(app);
            }
        }
    }
    #[cfg(not(have_vte))]
    {
        let _ = (app, def, term_layout_parse, term_layout_count);
    }
}

pub fn workspace_add(app: App) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        if app.num_workspaces.get() >= MAX_VIRTUAL_LAYOUTS as c_int {
            return;
        }
        // Save the current workspace intact before creating the new one
        workspace_save_current(app);

        // A new workspace starts from the default view (start directory, files
        // view) with the panels of the default layout, never from a copy of the
        // current workspace
        let new_idx = app.num_workspaces.get();
        init_workspace_slot(app, new_idx, app.start_dir.get());
        let def = load_default_layout();
        set_default_panels(&*ws_at(app, new_idx), &def);
        app.num_workspaces.set(app.num_workspaces.get() + 1);
        ws_minimap_update_size(app);
        workspace_switch(app, new_idx); // opens one terminal if term_vis
        apply_default_terminals(app, &def);
        layout_history_reset_current(app);
    }
}

/// Session restore: give workspace idx this folder, expanded folders,
/// selection, hidden files, sort and explorer view, and show it
///
/// # Safety
/// `app` NULL or the application; `expanded` NULL or a NULL-terminated array.
pub unsafe fn workspace_restore_state(app: App, idx: c_int, dir: *const c_char,
                                                 expanded: *const *const c_char, selected: *const c_char,
                                                 show_hidden: gffi::gboolean, sort_mode: c_int, view: c_int) {
    if idx < 0 || idx >= app.num_workspaces.get() || dir.is_null() {
        return;
    }
    if idx == app.current_ws.get() {
        workspace_save_current(app); // keep its panels
    }
    let ws = &mut *ws_at(app, idx);
    ws.base_dir.set(crate::glib::cstr(dir));
    ws.expanded_paths.borrow_mut().clear();
    let mut p = expanded;
    while !p.is_null() && !(*p).is_null() {
        if gffi::g_str_has_prefix(*p, dir) != FALSE {
            ws.expanded_paths.borrow_mut().insert(crate::glib::cstr(*p).unwrap_or_default().to_vec());
        }
        p = p.add(1);
    }
    ws.selected_path.set(crate::glib::cstr(selected));
    ws.show_hidden.set(show_hidden != 0);
    ws.sort_mode.set(if (0..SORT_COUNT).contains(&sort_mode) { sort_mode } else { SORT_NAME });
    // The games view needs its unlock, never restored
    let known = view == SIDEBAR_VIEW_BOOKMARKS || view == SIDEBAR_VIEW_NOTES || view == SIDEBAR_VIEW_REMOTE;
    ws.sidebar_view.set(if known { view } else { SIDEBAR_VIEW_FILES });
    workspace_switch(app, idx); // lists the folder with that state
}

/// Startup: give the current workspace the panels of the default layout
/// (layouts.ini) when it has been customized
pub fn workspace_apply_default_layout(app: App) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        if app.current_ws.get() < 0 || app.current_ws.get() >= app.num_workspaces.get() {
            return;
        }
        let def = load_default_layout();
        if def.is_customized() {
            set_default_panels(&*ws_at(app, app.current_ws.get()), &def);
            workspace_switch(app, app.current_ws.get()); // re-applies the current workspace
            apply_default_terminals(app, &def);
        }
    }
}

pub fn workspace_remove(app: App, idx: c_int) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        if app.num_workspaces.get() <= 1 || idx < 0 || idx >= app.num_workspaces.get() {
            return;
        }
        let rm = ws_at(app, idx);
        if !(*rm).editors.borrow().is_empty() && editor_confirm_discard_workspace(app, &(*rm).editors) == FALSE {
            return;
        }

        canvas_view_workspace_removed(app, &*rm); // saved before the panel goes
        video_tab_workspace_removed(app, &*rm);
        ipynb_tab_workspace_removed(app, &*rm); // saved before the panel goes
        diff_tab_workspace_removed(app, &*rm);
        games_workspace_removed(app, &*rm);
        if idx == app.current_ws.get() {
            let panel = editor_detach_tabs(app);
            if !panel.is_null() {
                gobject::g_object_unref(panel.cast());
            }
        } else {
            workspace_save_current(app);
        }

        // The teardown below emits events whose handlers save the current
        // workspace (maybe this one, half freed): no saving until the switch
        app.switching_ws.set(true);
        let r = &mut *rm;
        r.base_dir.clear();
        r.base_dir.clear();
        r.expanded_paths.borrow_mut().clear();
        r.selected_path.clear();
        r.selected_path.clear();
        drop(r.ext.take::<ParkedRows>());
        drop(git_state_take(&r.ext));
        r.remote_id.clear();
        r.remote_id.clear();
        nav_history_workspace_removed(rm.as_ref());
        layout_history_workspace_removed(&*rm);
        project_search_workspace_removed(app, &*rm);
        help_guide_workspace_removed(app, &*rm);
        sysmon_tab_workspace_removed(app, &*rm);
        diagnostics_tab_workspace_removed(app, &*rm);
        welcome_tab_workspace_removed(app, &*rm);
        disk_usage_tab_workspace_removed(app, &*rm);
        deep_search_tab_workspace_removed(app, &*rm);
        code_problems_workspace_removed(app, &*rm);
        code_refs_workspace_removed(app, &*rm);
        task_page_workspace_removed(app, &*rm);
        debug_tab_workspace_removed(app, &*rm);
        browser_workspace_removed(app, &*rm);
        launcher_tab_workspace_removed(app, &*rm);
        #[cfg(have_vte)]
        crate::terminal::terminal::terminal_workspace_removed(app, &*rm);

        let tabs = std::mem::take(&mut *(*rm).editors.borrow_mut());
        editor_free_tabs(app, tabs, FALSE);
        (*rm).editor_panel.clear();

        let n = app.num_workspaces.get();
        // The layouts after idx move down one; the last one is reset
        // An explicit reference: newer rustc denies the implicit autoref of a
        // raw pointer's place (dangerous_implicit_autorefs)
        let layouts = &mut (*app.as_raw()).workspaces;
        layouts[idx as usize..n as usize].rotate_left(1);
        layouts[n as usize - 1] = VirtualLayout::default();
        app.num_workspaces.set(app.num_workspaces.get() - 1);

        let mut target = app.current_ws.get();
        if target >= app.num_workspaces.get() {
            target = app.num_workspaces.get() - 1;
        } else if idx < app.current_ws.get() {
            target = app.current_ws.get() - 1;
        }
        app.current_ws.set(-1);
        app.switching_ws.set(false);
        ws_minimap_update_size(app);
        workspace_switch(app, target);
    }
}

/// Show or hide the preview's tagbar in every workspace (a preference
/// changed); otherwise each workspace keeps its own
pub fn workspace_set_preview_tagbar(app: App, shown: gffi::gboolean) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        for i in 0..app.num_workspaces.get() {
            (*ws_at(app, i)).preview_tagbar.set(shown != 0);
        }
        preview_tagbar_set_wanted(app, shown);
    }
}

pub fn workspace_set_preview_minimap(app: App, enabled: gffi::gboolean) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        for i in 0..app.num_workspaces.get() {
            (*ws_at(app, i)).preview_minimap.set(enabled != 0);
        }
        minimap_viewer_set_enabled(app, enabled);
    }
}

/// Redraw the minimap (a workspace's layout changed)
pub fn workspace_minimap_redraw(app: App) {
    if let Some(minimap) = view_of(app).and_then(|v| v.minimap.upgrade()) {
        minimap.queue_draw();
    }
}

/// Forget the minimap and the layout being applied (at exit)
pub fn workspace_view_free(app: App) {
    // After the main loop: no frame can run the tick callback any more
    drop(app.ext.take::<WorkspaceView>());
}

/// The minimap and layout state is made (for the tests: gone after
/// workspace_view_free())
pub fn workspace_view_has_state(app: App) -> bool {
    view_of(app).is_some()
}
