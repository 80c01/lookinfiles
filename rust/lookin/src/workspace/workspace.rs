//! Virtual workspaces (Alt+1..8): per-workspace layout snapshots and the
//! top-bar workspace minimap (workspace/workspace.rs; the minimap is in
//! workspace_minimap.rs).
//!
//! The workspaces live in AppData; the widgets are handled through gtk4-rs.

#![forbid(unsafe_code)]

use crate::canvas::canvas_view::{
    canvas_view_confirm_close, canvas_view_workspace_hidden, canvas_view_workspace_removed, canvas_view_workspace_shown,
};
use crate::chrome::diagnostics_tab::{
    diagnostics_tab_workspace_hidden, diagnostics_tab_workspace_removed, diagnostics_tab_workspace_shown,
};
use crate::chrome::help_guide::{
    help_guide_workspace_hidden, help_guide_workspace_removed, help_guide_workspace_shown,
};
use crate::chrome::launcher_tab::{
    launcher_tab_workspace_hidden, launcher_tab_workspace_removed, launcher_tab_workspace_shown,
};
use crate::chrome::welcome_tab::{
    welcome_tab_workspace_hidden, welcome_tab_workspace_removed, welcome_tab_workspace_shown,
};
use crate::code::code_problems::{
    code_problems_workspace_hidden, code_problems_workspace_removed, code_problems_workspace_shown,
};
use crate::code::code_refs::{code_refs_workspace_hidden, code_refs_workspace_removed, code_refs_workspace_shown};
use crate::core::app_events::AppEvent;
use crate::core::app_events::{app_emit, app_layout_hold, app_layout_release};
use crate::core::app_slots::Slot;
use crate::core::app_types::{App, VirtualLayout, Workspaces, MAX_VIRTUAL_LAYOUTS};
use crate::core::view_modes::SidebarView;
use crate::core::view_modes::SortMode;
use crate::debug::debug_tab::{debug_tab_workspace_hidden, debug_tab_workspace_removed, debug_tab_workspace_shown};
use crate::diskuse::disk_usage_tab::{
    disk_usage_tab_workspace_hidden, disk_usage_tab_workspace_removed, disk_usage_tab_workspace_shown,
};
use crate::editor::editor::{
    attach_tabs, detach_tabs, editor_confirm_discard_workspace, editor_current_tab, editor_free_tabs,
};
use crate::editor::editor_swap::editor_swap_place;
use crate::editor::editor_watch::editor_watch_check_all;
use crate::explorer::explorer_tree::ExplorerTreeState;
use crate::explorer::file_list_nav::{check_listing, refresh_listing_with_path};
use crate::explorer::fs_watch::sync_directory_monitors;
use crate::explorer::nav_history::nav_history_workspace_removed;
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
use crate::search::deep_search_tab::{
    deep_search_tab_workspace_hidden, deep_search_tab_workspace_removed, deep_search_tab_workspace_shown,
};
use crate::search::project_search::{
    project_search_workspace_hidden, project_search_workspace_removed, project_search_workspace_shown,
};
use crate::sysmon::sysmon_tab::{
    sysmon_tab_workspace_hidden, sysmon_tab_workspace_removed, sysmon_tab_workspace_shown,
};
use crate::tasks::task_page::{task_page_workspace_hidden, task_page_workspace_removed, task_page_workspace_shown};
use crate::widgets::panels::{explorer_default_width, workspace_width};
use crate::workspace::layout_history::{
    layout_history_flush, layout_history_reset_current, layout_history_workspace_changed,
    layout_history_workspace_removed,
};
use crate::workspace::layout_store::{
    layout_store_default_path, layout_store_load_default, term_layout_count, term_layout_parse, SavedLayout,
};
use crate::workspace::workspace_minimap::ws_minimap_update_size;
use gtk4::prelude::*;
use gtk4::{glib, Orientation, Paned, Widget};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// SPLIT_SIDE_DEFAULT_SHARE (split_ratio.rs)
pub(crate) const SPLIT_SIDE_DEFAULT_SHARE: f64 = 0.25;

/// Private to this module: the workspace minimap of the top bar and the
/// layout being applied after a switch (in the application's Ext)
pub(crate) struct WorkspaceView {
    pub(crate) minimap: glib::WeakRef<gtk4::Widget>, // top-bar minimap (create_workspace_minimap()), or none
    pub(crate) hover: Cell<Option<i32>>,             // workspace under the pointer in the minimap, if any
    tick_id: Cell<Option<gtk4::TickCallbackId>>,     // tick callback applying split positions
    apply_frames: Cell<i32>,                         // frames since the positions started to be applied
    retry_count: Cell<i32>,                          // waits for the widgets to be allocated
}

impl Default for WorkspaceView {
    fn default() -> Self {
        WorkspaceView {
            minimap: glib::WeakRef::new(),
            hover: Cell::new(None),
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

impl Workspaces {
    /// The minimap and layout state of the application, made on first use
    pub(crate) fn view_get(&self) -> Rc<WorkspaceView> {
        self.ext.get_or_init::<WorkspaceView>()
    }

    /// The minimap and layout state, None before Workspaces::view_get() (or for a NULL app)
    pub(crate) fn view_of(&self) -> Option<Rc<WorkspaceView>> {
        self.ext.get::<WorkspaceView>()
    }
}

fn set_visible<W: IsA<Widget>>(p: &Slot<W>, visible: bool) {
    if let Some(w) = p.get() {
        w.set_visible(visible);
    }
}

fn is_visible(p: &Slot<Widget>) -> bool {
    p.get().is_some_and(|w| w.get_visible())
}

/// Default view of a workspace: files view of `dir` (hidden files off, sorted
/// by name), explorer and preview shown, no terminal, no editor
fn init_workspace_slot(app: App, idx: i32, dir: Option<Vec<u8>>) {
    let w = app.workspaces.at(idx);
    w.reset();
    w.files_vis.set(true);
    w.preview_vis.set(true);
    w.term_vis.set(false);
    w.right_orient.set(gtk4::Orientation::Horizontal);
    w.main_frac.set(0.0); // the explorer's default width
    w.right_frac.set(0.70);
    w.base_dir.set(dir.or_else(|| app.explorer.base_dir.get()).as_deref());
    w.selected_path.clear();
    w.show_hidden.set(false);
    w.sidebar_view.set(SidebarView::Files);
    w.sort_mode.set(SortMode::Name);
    w.notebook_page.set(0);
    w.editors.borrow_mut().clear();
    w.editor_dedicated.set(false);
    w.editor_first.set(false);
    w.editor_frac.set(0.50);
    w.render_raw.set(false);
    w.preview_tagbar.set(app.settings.get().preview_tagbar); // the preferences
    w.preview_minimap.set(app.settings.get().minimap);
    #[cfg(have_vte)]
    crate::terminal::terminal::terminal_workspace_init(app, w);
}

pub fn workspaces_init(app: App) {
    let v = app.workspaces.view_get();
    app.workspaces.count.set(1);
    app.workspaces.current.set(0);
    v.hover.set(None);
    app.workspaces.switching.set(false);
    app_layout_release(app);
    app.explorer.scan_pending.set(false);
    drop(v.tick_id.take());
    v.apply_frames.set(0);
    v.retry_count.set(0);
    init_workspace_slot(app, 0, app.explorer.base_dir.get());
    #[cfg(have_vte)]
    crate::terminal::terminal::terminal_workspace_shown(app, &app.workspaces.layouts[0]);
}

pub fn workspace_save_current(app: App) {
    if app.workspaces.switching.get()
        || app.workspaces.current.get() < 0
        || app.workspaces.current.get() >= app.workspaces.count.get()
        || !app.explorer.panel.is_set()
        || !app.preview.panel.is_set()
        || !app.frame.terminal.is_set()
    {
        return;
    }
    let v = app.workspaces.view_get();
    let ws = app.workspaces.at(app.workspaces.current.get());
    ws.files_vis.set(is_visible(&app.explorer.panel));
    ws.preview_vis.set(is_visible(&app.preview.panel));
    ws.term_vis.set(is_visible(&app.frame.terminal));
    ws.show_hidden.set(app.explorer.show_hidden.get());
    ws.sidebar_view.set(app.explorer.view.get());
    ws.games_unlocked.set(app.games.unlocked.get());
    ws.sort_mode.set(app.explorer.sort_mode.get());
    ws.render_raw.set(preview_state_raw(app));
    ws.preview_tagbar.set(preview_tagbar_wanted(app));
    ws.preview_minimap.set(app.preview.minimap_enabled());
    ws.editor_dedicated.set(app.editors.dedicated.get());
    let nb = if app.editors.dedicated.get() && app.editors.notebook.is_set() {
        app.editors.notebook.get()
    } else {
        app.frame.notebook.get()
    };
    if let Some(cur_page) = nb.and_then(|nb| nb.current_page()) {
        ws.notebook_page.set(cur_page as i32);
    }
    ws.remote_id.set(app.explorer.remote_id.get().as_deref());

    ws.base_dir.set(app.explorer.base_dir.get().as_deref());

    let paths = app.explorer.expanded_paths.borrow().clone();
    *ws.expanded_paths.borrow_mut() = paths;

    if app.explorer.tree.is_set() && !app.explorer.scan_pending.get() {
        ws.selected_path.set(app.explorer.selected_row().map(|r| r.path_bytes()).as_deref());
    }

    if let Some(right) = app.frame.right_paned.get() {
        ws.right_orient.set(right.orientation());
    }

    if let Some(minimap) = v.minimap.upgrade() {
        minimap.queue_draw();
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
                paned.set_position((frac * len as f64 + 0.5) as i32);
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
fn paned_handle_size(paned: &Paned) -> i32 {
    let mut child = paned.first_child();
    while let Some(c) = child {
        if c.css_name() == "separator" {
            return c.measure(paned.orientation(), -1).0;
        }
        child = c.next_sibling();
    }
    0
}

/// The width the window asks for before it is shown (0: none)
fn window_default_width(app: App) -> i32 {
    app.frame.window.get().map_or(0, |w| w.default_width().max(0))
}

fn apply_ws_positions_now(app: App) -> bool {
    if app.workspaces.current.get() < 0 || app.workspaces.current.get() >= app.workspaces.count.get() {
        return true;
    }
    let ws = app.workspaces.at(app.workspaces.current.get());
    let main_paned = app.frame.main_paned.get();
    let mut ready = true;
    let (mut mw, mh) = main_paned.as_ref().map_or((0, 0), |p| (p.width(), p.height()));
    let mut total_w = workspace_width(app);
    if total_w <= 0 {
        total_w = mw;
    }
    // Nothing allocated yet (the window opens): positions for the width it
    // asks for, applied again once the real one is known. Without them GTK
    // gives the preview beside the terminal no width at all on the first frame.
    if mw <= 0 {
        mw = window_default_width(app);
        ready = false;
    }

    let share_w = if total_w > 0 { total_w } else { mw };
    let mut target_file_w = (ws.main_frac.get() * share_w as f64 + 0.5) as i32;
    if ws.main_frac.get() <= 0.0 {
        // The explorer's default width: absolute, then kept as a share like
        // a width the user chose
        let def_w = explorer_default_width(&app.explorer.panel);
        if def_w > 0 && total_w > 0 {
            target_file_w = def_w;
            ws.main_frac.set(clamp(def_w as f64 / total_w as f64, 0.05, 0.95));
        } else {
            target_file_w = if def_w > 0 { def_w } else { (SPLIT_SIDE_DEFAULT_SHARE * share_w as f64 + 0.5) as i32 };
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

    let editor_paned = app.editors.paned.get();
    let right_paned = app.frame.right_paned.get();
    if let Some(editor_paned) = editor_paned.filter(|_| ws.preview_vis.get() && ws.editor_dedicated.get()) {
        let mut ew = editor_paned.width();
        if ew <= 40 {
            if let Some(right) = right_paned
                .as_ref()
                .filter(|_| ws.term_vis.get() && ws.right_orient.get() == gtk4::Orientation::Horizontal)
            {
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
            editor_paned.set_position((start * ew as f64 + 0.5) as i32);
        } else {
            ready = false;
        }
    }

    let right_shown = ws.preview_vis.get() || ws.editor_dedicated.get() || ws.term_vis.get();
    if let Some(right_paned) = right_paned.filter(|_| right_shown) {
        right_paned.set_resize_start_child(false);
        right_paned.set_resize_end_child(true);

        let mut len = if ws.right_orient.get() == gtk4::Orientation::Vertical {
            right_paned.height()
        } else {
            right_paned.width()
        };
        if ws.right_orient.get() == gtk4::Orientation::Horizontal {
            if app.workspaces.view_get().apply_frames.get() <= 1 || len <= 40 {
                len = right_w;
            }
        } else if len <= 40 && mh > 40 {
            len = mh;
        }

        if len > 40 {
            right_paned.set_position((ws.right_frac.get() * len as f64 + 0.5) as i32);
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
    if let Some(editor_box) = app.editors.panel.get().filter(|_| ws.editor_dedicated.get()) {
        apply_paned_fractions_recursive(&editor_box);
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

/// A frame of the main paned while the positions are applied
fn workspace_apply_positions_tick(app: App) -> gtk4::glib::ControlFlow {
    let v = app.workspaces.view_get();
    v.apply_frames.set(v.apply_frames.get() + 1);

    if v.apply_frames.get() <= 3 {
        let ready = apply_ws_positions_now(app);
        let v = app.workspaces.view_get();
        if !ready && v.apply_frames.get() == 2 && v.retry_count.get() < 10 {
            v.retry_count.set(v.retry_count.get() + 1);
            v.apply_frames.set(1); // wait until widgets are allocated
        }
        return gtk4::glib::ControlFlow::Continue;
    }

    app_layout_release(app);
    drop(app.workspaces.view_get().tick_id.take()); // removed by the Break below
    pdf_preview_refit(app); // the pane sizes are final now
    if let Some(minimap) = app.workspaces.view_get().minimap.upgrade() {
        minimap.queue_draw();
    }
    gtk4::glib::ControlFlow::Break
}

pub fn workspace_apply_positions(app: App) {
    if !app.frame.main_paned.is_set() {
        return;
    }
    let v = app.workspaces.view_get();
    app_layout_hold(app);
    v.apply_frames.set(0);
    v.retry_count.set(0);
    apply_ws_positions_now(app);
    let v = app.workspaces.view_get();
    if !v.ticking() {
        if let Some(main) = app.frame.main_paned.get() {
            let id = main.add_tick_callback(move |_, _| workspace_apply_positions_tick(app));
            v.tick_id.set(Some(id));
        }
    }
}

/// The explorer rows of a workspace put aside while another one is shown
/// (in the workspace's Ext; None: none kept)
#[derive(Default)]
struct ParkedRows(RefCell<Option<ExplorerTreeState>>);

/// Put the explorer rows (and git badges) of the current workspace aside and
/// show those of workspace idx. false when idx had none: the tree is left empty.
fn swap_explorer_rows(app: App, idx: i32) -> bool {
    let to = app.workspaces.at(idx);
    let from = (app.workspaces.current.get() >= 0 && app.workspaces.current.get() < app.workspaces.count.get())
        .then(|| app.workspaces.at(app.workspaces.current.get()));
    // Rows still waiting for their listing are not worth keeping
    let keep = from.filter(|_| !app.explorer.scan_pending.get());
    app.explorer.cancel_listing_scans();

    let parked = to.ext.take::<ParkedRows>().and_then(|p| p.0.take());
    let had_rows = parked.is_some();
    let old = app.explorer.tree().map(|tree| tree.swap_state(parked));
    let old_git = git_state_take(&app.ext);
    git_state_put(&app.ext, git_state_take(&to.ext));

    if let Some(from) = keep {
        let replaced = from.ext.get_or_init::<ParkedRows>().0.replace(old);
        drop(replaced);
        git_state_put(&from.ext, old_git);
    } else {
        drop(old);
        drop(old_git);
    }
    had_rows
}

/// Show the panels of workspace ws as it records them: visibility and the
/// preview/terminal orientation (a shown terminal panel gets a terminal)
fn show_ws_panels(app: App, ws: &VirtualLayout) {
    set_visible(&app.explorer.panel, ws.files_vis.get());
    set_visible(&app.preview.panel, ws.preview_vis.get());
    set_visible(&app.editors.panel, ws.editor_dedicated.get());
    editor_swap_place(app);
    if let Some(right) = app.frame.right_paned.get() {
        right.set_orientation(ws.right_orient.get());
        right.set_visible(ws.preview_vis.get() || ws.editor_dedicated.get() || ws.term_vis.get());
    }
    set_visible(&app.frame.terminal, ws.term_vis.get());

    #[cfg(have_vte)]
    if ws.term_vis.get() && crate::terminal::terminal::workspace_box(ws).is_some() {
        if crate::terminal::terminal::visible_panes(app).is_empty() {
            crate::terminal::terminal::term_spawn_pane(app, false);
        }
    }
}

/// The modules with pages of their own in a workspace: it is being hidden
fn tabs_workspace_hidden(app: App, ws: &VirtualLayout) {
    project_search_workspace_hidden(app, ws);
    help_guide_workspace_hidden(app, ws);
    launcher_tab_workspace_hidden(&app.frame.notebook, ws);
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
    canvas_view_workspace_hidden(&app.frame.notebook, ws);
    video_tab_workspace_hidden(&app.frame.notebook, ws);
    ipynb_tab_workspace_hidden(&app.frame.notebook, ws);
    diff_tab_workspace_hidden(&app.frame.notebook, ws);
    games_workspace_hidden(&app.frame.notebook, ws);
    #[cfg(have_vte)]
    crate::terminal::terminal::terminal_workspace_hidden(&app.frame.notebook, ws);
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
    launcher_tab_workspace_shown(&app.frame.notebook, ws);
    canvas_view_workspace_shown(&app.frame.notebook, ws);
    video_tab_workspace_shown(&app.frame.notebook, ws);
    ipynb_tab_workspace_shown(&app.frame.notebook, ws);
    diff_tab_workspace_shown(&app.frame.notebook, ws);
    games_workspace_shown(&app.frame.notebook, ws);
    #[cfg(have_vte)]
    crate::terminal::terminal::terminal_workspace_shown(app, ws);
}

pub fn workspace_switch(app: App, idx: i32) {
    if idx < 0 || idx >= app.workspaces.count.get() {
        return;
    }
    let ws_changed = idx != app.workspaces.current.get();
    let mut restored_rows = false;
    if ws_changed && app.workspaces.current.get() >= 0 {
        layout_history_flush(app);
        workspace_save_current(app);
    }
    app.workspaces.switching.set(true);
    app_layout_hold(app);

    if ws_changed {
        audio_preview_stop(app);
        video_preview_stop(app);
        let panel = detach_tabs(app);
        if app.workspaces.current.get() >= 0 && app.workspaces.current.get() < app.workspaces.count.get() {
            let cur = app.workspaces.at(app.workspaces.current.get());
            cur.editor_panel.set(panel);
            tabs_workspace_hidden(app, cur);
        }
        restored_rows = swap_explorer_rows(app, idx);
    }

    app.workspaces.current.set(idx);

    let ws = app.workspaces.at(idx);
    let target = ws.selected_path.get();
    let select_target = || target.as_deref().is_some_and(|t| app.explorer.select_by_path(t));
    app.editors.dedicated.set(ws.editor_dedicated.get());

    if ws_changed {
        let panel = ws.editor_panel.take();
        let tabs = std::mem::take(&mut *ws.editors.borrow_mut());
        attach_tabs(app, tabs, panel);
        editor_watch_check_all(app);
        tabs_workspace_shown(app, ws);
    }

    show_ws_panels(app, ws);

    let need_rescan = app.explorer.scan_pending.get()
        || app.explorer.base_dir.get() != ws.base_dir.get()
        || app.explorer.show_hidden.get() != (ws.show_hidden.get())
        || app.explorer.view.get() != ws.sidebar_view.get()
        || app.explorer.sort_mode.get() != ws.sort_mode.get()
        || *app.explorer.expanded_paths.borrow() != *ws.expanded_paths.borrow();

    app.explorer.show_hidden.set(ws.show_hidden.get());
    app.explorer.view.set(ws.sidebar_view.get());
    app.games.unlocked.set(ws.games_unlocked.get());
    app.games.just_unlocked.set(false);
    app.explorer.sort_mode.set(ws.sort_mode.get());
    app.explorer.remote_id.set(ws.remote_id.get().as_deref());
    if ws.base_dir.is_set() && app.explorer.base_dir.get() != ws.base_dir.get() {
        app.explorer.base_dir.set(ws.base_dir.get().as_deref());
    }
    let paths = ws.expanded_paths.borrow().clone();
    *app.explorer.expanded_paths.borrow_mut() = paths;
    sync_directory_monitors(app);

    if preview_state_raw(app) != ws.render_raw.get() {
        preview_state_set_raw(app, ws.render_raw.get());
        app.preview.file_dirty.set(true);
    }
    preview_tagbar_set_wanted(app, ws.preview_tagbar.get());
    app.preview.minimap_set_enabled(ws.preview_minimap.get());
    if let Some(notebook) = app.frame.notebook.get() {
        if app.editors.dedicated.get() {
            // The dedicated panel's notebooks kept their own current tab
            notebook.set_current_page(Some(0));
        } else {
            let n_pages = notebook.n_pages() as i32;
            let target_page = if ws.notebook_page.get() >= 0 && ws.notebook_page.get() < n_pages {
                ws.notebook_page.get()
            } else {
                0
            };
            notebook.set_current_page(Some(target_page as u32));
        }
    }

    app_emit(app, AppEvent::ChromeChanged);

    let files_view = app.explorer.view.get() == SidebarView::Files;
    // Selecting a row below goes back to the Preview tab: the workspace's
    // editor tab is put back in front after it
    let page = match app.frame.notebook.get() {
        Some(notebook) if !app.editors.dedicated.get() => notebook.current_page().map_or(-1, |p| p as i32),
        _ => -1,
    };
    if restored_rows && files_view {
        // The rows are this workspace's own, as it was left: preview its
        // selection now, then check the directory quietly in the background
        if app.explorer.selected_row().is_some() {
            if let Some(tree) = app.explorer.tree.get() {
                tree.emit_by_name::<()>("selection-changed", &[]);
            }
        } else if !select_target() {
            app.explorer.select_first();
        }
        check_listing(app);
    } else if need_rescan || ws_changed {
        refresh_listing_with_path(app, target.as_deref());
        if app.explorer.view.get() != SidebarView::Files {
            // Bookmarks, notes and remote views are rebuilt at once, keeping the
            // row selected before the switch (or none): select this workspace's
            // row instead, which also refreshes the preview
            let found = target.as_deref().is_some_and(|t| !t.is_empty()) && select_target();
            if !found && app.explorer.selected_row().is_none() {
                app.explorer.select_first();
            }
        }
    } else if target.is_some() {
        if !select_target() {
            app.explorer.select_first();
        }
    } else {
        app.explorer.select_first();
    }
    if let Some(notebook) = app.frame.notebook.get().filter(|nb| page > 0 && page < nb.n_pages() as i32) {
        notebook.set_current_page(Some(page as u32));
    }

    app.preview.minimap_update_visibility();
    workspace_apply_positions(app);
    app.workspaces.switching.set(false);
    workspace_save_current(app);
    if ws_changed {
        layout_history_workspace_changed(app);
    }

    let text_view = app.preview.text_view.widget().filter(|_| ws.preview_vis.get());
    let focus = if ws.files_vis.get() && app.explorer.tree_view.is_set() {
        app.explorer.tree_view.get()
    } else if ws.notebook_page.get() > 0 && !app.editors.tabs.borrow().is_empty() {
        let cur_tab = editor_current_tab(app);
        match cur_tab.filter(|t| t.view.is_set()) {
            Some(t) => t.view.widget(),
            None => text_view,
        }
    } else {
        text_view
    };
    if let Some(focus) = focus {
        focus.grab_focus();
    }
}

/// Show the panels the current workspace records (visibility, orientation,
/// split sizes) without switching it: no rescan, no focus change
pub fn workspace_show_panels(app: App) {
    if app.workspaces.current.get() < 0 || app.workspaces.current.get() >= app.workspaces.count.get() {
        return;
    }
    let ws = app.workspaces.at(app.workspaces.current.get());
    app.workspaces.switching.set(true);
    show_ws_panels(app, ws);
    app_emit(app, AppEvent::ChromeChanged);
    app.preview.minimap_update_visibility();
    workspace_apply_positions(app);
    app.workspaces.switching.set(false);
    workspace_save_current(app);
}

/// Default layout of new workspaces (layouts.ini, built-in if none)
fn load_default_layout() -> SavedLayout {
    layout_store_load_default(&layout_store_default_path())
}

/// Panels of the default layout on a workspace (its folder and view are kept)
fn set_default_panels(ws: &VirtualLayout, def: &SavedLayout) {
    ws.files_vis.set(def.files_vis);
    ws.preview_vis.set(def.preview_vis);
    ws.term_vis.set(def.term_vis);
    ws.right_orient.set(if def.stacked { gtk4::Orientation::Vertical } else { gtk4::Orientation::Horizontal });
    ws.main_frac.set(def.main_frac);
    ws.right_frac.set(def.right_frac);
    ws.editor_frac.set(def.editor_frac); // no editor yet: the dedicated panel opens with them
    ws.editor_first.set(def.editor_left);
    if !ws.files_vis.get() && !ws.preview_vis.get() && !ws.term_vis.get() {
        ws.preview_vis.set(true);
    }
}

/// After the switch to the workspace (which opens one terminal): its terminal panes
fn apply_default_terminals(app: App, def: &SavedLayout) {
    #[cfg(have_vte)]
    {
        let tree = if def.term_vis { term_layout_parse(def.terminals.as_bytes()) } else { None };
        if term_layout_count(tree.as_deref()) > 1 {
            crate::terminal::term_layout::term_layout_apply(app, def.terminals.as_bytes(), None);
            workspace_apply_positions(app);
        }
    }
    #[cfg(not(have_vte))]
    {
        let _ = (app, def, term_layout_parse, term_layout_count);
    }
}

pub fn workspace_add(app: App) {
    if app.workspaces.count.get() >= MAX_VIRTUAL_LAYOUTS as i32 {
        return;
    }
    // Save the current workspace intact before creating the new one
    workspace_save_current(app);

    // A new workspace starts from the default view (start directory, files
    // view) with the panels of the default layout, never from a copy of the
    // current workspace
    let new_idx = app.workspaces.count.get();
    init_workspace_slot(app, new_idx, app.explorer.start_dir.get());
    let def = load_default_layout();
    set_default_panels(app.workspaces.at(new_idx), &def);
    app.workspaces.count.set(app.workspaces.count.get() + 1);
    ws_minimap_update_size(app);
    workspace_switch(app, new_idx); // opens one terminal if term_vis
    apply_default_terminals(app, &def);
    layout_history_reset_current(app);
}

/// Session restore: give workspace idx this folder, expanded folders,
/// selection, hidden files, sort and explorer view, and show it
#[allow(clippy::too_many_arguments)]
pub fn workspace_restore_state(
    app: App,
    idx: i32,
    dir: &[u8],
    expanded: &[&[u8]],
    selected: Option<&[u8]>,
    show_hidden: bool,
    sort_mode: SortMode,
    view: SidebarView,
) {
    if idx < 0 || idx >= app.workspaces.count.get() {
        return;
    }
    if idx == app.workspaces.current.get() {
        workspace_save_current(app); // keep its panels
    }
    let ws = app.workspaces.at(idx);
    ws.base_dir.set(Some(dir));
    *ws.expanded_paths.borrow_mut() = expanded.iter().filter(|p| p.starts_with(dir)).map(|p| p.to_vec()).collect();
    ws.selected_path.set(selected);
    ws.show_hidden.set(show_hidden);
    ws.sort_mode.set(sort_mode);
    // The games view needs its unlock, never restored
    let known = view == SidebarView::Bookmarks || view == SidebarView::Notes || view == SidebarView::Remote;
    ws.sidebar_view.set(if known { view } else { SidebarView::Files });
    workspace_switch(app, idx); // lists the folder with that state
}

/// Startup: give the current workspace the panels of the default layout
/// (layouts.ini) when it has been customized
pub fn workspace_apply_default_layout(app: App) {
    if app.workspaces.current.get() < 0 || app.workspaces.current.get() >= app.workspaces.count.get() {
        return;
    }
    let def = load_default_layout();
    if def.is_customized() {
        set_default_panels(app.workspaces.at(app.workspaces.current.get()), &def);
        workspace_switch(app, app.workspaces.current.get()); // re-applies the current workspace
        apply_default_terminals(app, &def);
    }
}

pub fn workspace_remove(app: App, idx: i32) {
    if app.workspaces.count.get() <= 1 || idx < 0 || idx >= app.workspaces.count.get() {
        return;
    }
    let rm = app.workspaces.at(idx);
    if !editor_confirm_discard_workspace(app, idx as usize) || !canvas_view_confirm_close(app) {
        return;
    }

    canvas_view_workspace_removed(app, rm); // saved before the panel goes
    video_tab_workspace_removed(app, rm);
    ipynb_tab_workspace_removed(app, rm); // saved before the panel goes
    diff_tab_workspace_removed(app, rm);
    games_workspace_removed(app, rm);
    if idx == app.workspaces.current.get() {
        drop(detach_tabs(app));
    } else {
        workspace_save_current(app);
    }

    // The teardown below emits events whose handlers save the current
    // workspace (maybe this one, half freed): no saving until the switch
    app.workspaces.switching.set(true);
    let r = rm;
    r.base_dir.clear();
    r.base_dir.clear();
    r.expanded_paths.borrow_mut().clear();
    r.selected_path.clear();
    r.selected_path.clear();
    drop(r.ext.take::<ParkedRows>());
    drop(git_state_take(&r.ext));
    r.remote_id.clear();
    r.remote_id.clear();
    nav_history_workspace_removed(Some(rm));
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

    let tabs = std::mem::take(&mut *rm.editors.borrow_mut());
    editor_free_tabs(app, tabs, false);
    rm.editor_panel.clear();

    let n = app.workspaces.count.get();
    // The layouts after idx move down one; the last one is reset
    for i in idx..n - 1 {
        app.workspaces.at(i).swap(app.workspaces.at(i + 1));
    }
    app.workspaces.at(n - 1).reset();
    app.workspaces.count.set(app.workspaces.count.get() - 1);

    let mut target = app.workspaces.current.get();
    if target >= app.workspaces.count.get() {
        target = app.workspaces.count.get() - 1;
    } else if idx < app.workspaces.current.get() {
        target = app.workspaces.current.get() - 1;
    }
    app.workspaces.current.set(-1);
    app.workspaces.switching.set(false);
    ws_minimap_update_size(app);
    workspace_switch(app, target);
}

/// Show or hide the preview's tagbar in every workspace (a preference
/// changed); otherwise each workspace keeps its own
pub fn workspace_set_preview_tagbar(app: App, shown: bool) {
    for i in 0..app.workspaces.count.get() {
        app.workspaces.at(i).preview_tagbar.set(shown);
    }
    preview_tagbar_set_wanted(app, shown);
}

pub fn workspace_set_preview_minimap(app: App, enabled: bool) {
    for i in 0..app.workspaces.count.get() {
        app.workspaces.at(i).preview_minimap.set(enabled);
    }
    app.preview.minimap_set_enabled(enabled);
}

/// Redraw the minimap (a workspace's layout changed)
pub fn workspace_minimap_redraw(app: App) {
    if let Some(minimap) = app.workspaces.view_of().and_then(|v| v.minimap.upgrade()) {
        minimap.queue_draw();
    }
}

impl Workspaces {
    /// Forget the minimap and the layout being applied (at exit)
    pub fn view_free(&self) {
        // After the main loop: no frame can run the tick callback any more
        drop(self.ext.take::<WorkspaceView>());
    }
}

/// The minimap and layout state is made (for the tests: gone after
/// Workspaces::view_free())
pub fn workspace_view_has_state(app: App) -> bool {
    app.workspaces.view_of().is_some()
}
