//! The session between launches (see workspace/session.rs): at quit, each
//! workspace's folder, expanded folders, selected entry, hidden files, sort,
//! open files and where they are, panels, split sizes and terminal panes are
//! saved (session_store); a launch without arguments restores them. A
//! workspace on its own, in a file of the same format (a workspace bookmark).

#![forbid(unsafe_code)]

use crate::core::app_events::app_emit;
use crate::core::app_events::AppEvent;
use crate::core::app_types::{App, VirtualLayout, MAX_VIRTUAL_LAYOUTS};
use crate::core::view_modes::SidebarView;
use crate::editor::editor_session::{editor_session_capture, editor_session_restore};
use crate::explorer::remote::remote_connect_machine;
use crate::explorer::remote_store::find_machine;
use crate::gettext::tr;
use crate::glib::{self as g, path_from_bytes};
#[cfg(have_vte)]
use crate::terminal::term_layout::{term_layout_apply, term_layout_capture_box};
#[cfg(have_vte)]
use crate::terminal::terminal::workspace_box;
use crate::workspace::layout_store::SavedLayout;
#[cfg(have_vte)]
use crate::workspace::layout_store::{term_layout_count, term_layout_parse};
use crate::workspace::session_store::{session_default_path, session_load, session_save, Session, SessionWorkspace};
use crate::workspace::workspace::{workspace_add, workspace_restore_state, workspace_switch};
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::collections::HashSet;

/// The keys of a set of strings (NULL: none), sorted
fn set_keys(set: &RefCell<HashSet<Vec<u8>>>) -> Vec<Vec<u8>> {
    let mut keys: Vec<Vec<u8>> = set.borrow().iter().cloned().collect();
    keys.sort();
    keys
}

/// The application's number of workspaces and current one
fn counts(app: App) -> (i32, i32) {
    (app.num_workspaces.get(), app.current_ws.get())
}

/// app_emit() of event
fn emit(app: App, event: AppEvent) {
    app_emit(app, event);
}

/// workspace_add(), or workspace_switch() to idx when Some
fn add_or_switch(app: App, idx: Option<i32>) {
    match idx {
        Some(idx) => workspace_switch(app, idx),
        None => workspace_add(app),
    }
}

/// The panels of a workspace, its split sizes and terminal panes (terms:
/// the terminal layout of the workspace)
fn capture_panels(w: &VirtualLayout, #[allow(unused_variables)] terms: Option<Vec<u8>>) -> SavedLayout {
    let mut l = SavedLayout::new(b"Session");
    l.files_vis = w.files_vis.get();
    l.preview_vis = w.preview_vis.get();
    l.term_vis = w.term_vis.get();
    l.editor_dedicated = w.editor_dedicated.get();
    l.editor_left = w.editor_first.get();
    l.stacked = w.right_orient.get() == gtk4::ffi::GTK_ORIENTATION_VERTICAL;
    l.main_frac = w.main_frac.get();
    l.right_frac = w.right_frac.get();
    l.editor_frac = w.editor_frac.get();
    #[cfg(have_vte)]
    {
        l.terminals = g::lossy(&terms.unwrap_or_default());
    }
    l
}

/// Give the current workspace (its editor tabs reopened) these panels
fn restore_panels(app: App, l: &SavedLayout) {
    let (_, current) = counts(app);
    {
        let ws = &app.workspaces[current as usize];
        ws.files_vis.set(l.files_vis);
        ws.preview_vis.set(l.preview_vis);
        ws.term_vis.set(l.term_vis);
        ws.right_orient.set(if l.stacked {
            gtk4::ffi::GTK_ORIENTATION_VERTICAL
        } else {
            gtk4::ffi::GTK_ORIENTATION_HORIZONTAL
        });
        ws.main_frac.set(l.main_frac);
        ws.right_frac.set(l.right_frac);
        ws.editor_frac.set(l.editor_frac);
        ws.editor_first.set(l.editor_left);
        if !ws.files_vis.get() && !ws.preview_vis.get() && !ws.term_vis.get() && !ws.editor_dedicated.get() {
            ws.preview_vis.set(true); // never leave the window empty
        }
    }
    workspace_switch(app, current); // re-applies the current workspace
    #[cfg(have_vte)]
    {
        // New shells in the saved panes (the switch opened one)
        let tree = if l.term_vis { term_layout_parse(l.terminals.as_bytes()) } else { None };
        if term_layout_count(tree.as_deref()) > 1 {
            term_layout_apply(app, l.terminals.as_bytes(), None);
            app_emit(app, AppEvent::LayoutRebuilt);
        }
    }
}

/// Add workspace i to s with everything the session keeps of it; false when
/// it has no folder
fn capture_workspace(app: App, s: &mut Session, i: i32) -> bool {
    let ws: &VirtualLayout = &app.workspaces[i as usize];
    let Some(base_dir) = ws.base_dir.get() else { return false };
    let mut tab_list = Vec::new();
    let (preview_tabs, editor_tabs) = editor_session_capture(app, i, &mut tab_list);
    let remote_id = ws.remote_id.get().filter(|id| find_machine(app, id).is_some());
    #[cfg(have_vte)]
    let terms = Some(term_layout_capture_box(workspace_box(ws).as_ref()));
    #[cfg(not(have_vte))]
    let terms = None;
    let selected_path = ws.selected_path.get();
    let expanded = set_keys(&ws.expanded_paths);
    // The bookmarks, notes and remote views keep no file selection
    let selected = if ws.sidebar_view.get() == SidebarView::Files { selected_path } else { None };
    let tab_list: Vec<&[u8]> = tab_list.iter().map(Vec::as_slice).collect();
    let sw = s.add_workspace(
        &base_dir,
        &expanded.iter().map(Vec::as_slice).collect::<Vec<_>>(),
        selected.as_deref(),
        ws.show_hidden.get(),
        ws.sort_mode.get(),
        &tab_list,
    );
    sw.remote_id = remote_id;
    sw.view = ws.sidebar_view.get();
    sw.preview_tabs = preview_tabs;
    sw.editor_tabs = editor_tabs;
    sw.panels = Some(capture_panels(ws, terms));
    true
}

fn is_dir(path: &[u8]) -> bool {
    path_from_bytes(path).is_dir()
}

/// Give the current workspace what sw describes; false when its folder is
/// gone, or a remote machine no longer mounted (nothing is changed)
fn apply_workspace(app: App, sw: &SessionWorkspace) -> bool {
    let selected = sw.selected.as_deref().filter(|s| path_from_bytes(s).exists());
    let expanded: Vec<&[u8]> = sw.expanded.iter().map(Vec::as_slice).collect();
    if let Some(id) = &sw.remote_id {
        // The machine's folder is empty while it is not connected: connect first
        if !remote_connect_machine(app, id) {
            return false;
        }
    }
    if !is_dir(&sw.dir) {
        return false;
    }
    let current = app.current_ws.get();
    workspace_restore_state(app, current, &sw.dir, &expanded, selected, sw.show_hidden, sw.sort_mode, sw.view);
    if let Some(id) = &sw.remote_id {
        app.workspaces[app.current_ws.get() as usize].remote_id.set(Some(id));
    }
    let tabs: Vec<&[u8]> = sw.tabs.iter().map(Vec::as_slice).collect();
    editor_session_restore(app, &tabs, sw.preview_tabs.as_deref(), sw.editor_tabs.as_deref());
    if let Some(panels) = &sw.panels {
        restore_panels(app, panels);
    }
    true
}

/// Save the workspaces (Ctrl+Q, window closed)
pub fn session_save_now(app: App) {
    if counts(app).0 <= 0 {
        return;
    }
    emit(app, AppEvent::LayoutChanged); // snapshot the current workspace
    let mut s = Session::new();
    let (num, current) = counts(app);
    for i in 0..num {
        if capture_workspace(app, &mut s, i) && i == current {
            s.current = s.workspaces.len() as i32 - 1;
        }
    }
    let path = session_default_path();
    if !s.workspaces.is_empty() {
        if let Err(err) = session_save(&s, &path) {
            glib::g_printerr!(
                "[ Could not save the session to {}: {} ]\n",
                String::from_utf8_lossy(&path),
                err.message()
            );
        }
    }
}

/// Why a workspace could not be saved, or a saved one opened
#[derive(Debug)]
pub enum WorkspaceError {
    /// No workspace has this index, or the bookmark names no saved one
    Unknown,
    /// The workspace shows no folder: nothing to save
    NoFolder,
    /// The saved workspace is missing or unreadable
    Unreadable,
    /// The folder of the saved workspace is gone
    FolderNotFound(Vec<u8>),
    /// Every workspace is in use
    AllInUse,
    /// The remote machine could not be connected
    NotConnected,
    /// The file could not be written
    Write(glib::Error),
}

impl std::fmt::Display for WorkspaceError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let text = match self {
            Self::Unknown | Self::NotConnected => tr("unknown error"),
            Self::NoFolder => tr("This workspace has no folder"),
            Self::Unreadable => tr("The saved workspace is missing or unreadable"),
            Self::FolderNotFound(dir) => g::lossy(&g::printf_strs(&tr("Folder not found: %s"), &[dir])),
            Self::AllInUse => {
                g::lossy(&g::printf(&tr("All %d workspaces are in use"), &[g::Arg::D(MAX_VIRTUAL_LAYOUTS as i32)]))
            }
            Self::Write(e) => e.message().to_owned(),
        };
        f.write_str(&text)
    }
}

impl std::error::Error for WorkspaceError {}

/// Save workspace idx to path (a workspace bookmark)
pub fn session_save_workspace(app: App, idx: i32, path: &[u8]) -> Result<(), WorkspaceError> {
    if idx < 0 || idx >= counts(app).0 {
        return Err(WorkspaceError::Unknown);
    }
    emit(app, AppEvent::LayoutChanged); // snapshot the current workspace
    let mut s = Session::new();
    if !capture_workspace(app, &mut s, idx) {
        return Err(WorkspaceError::NoFolder);
    }
    session_save(&s, path).map_err(WorkspaceError::Write)
}

/// Open the workspace saved in path in a new workspace, which is shown; Err
/// (nothing opened) when the file is unreadable, its folder is gone or all
/// workspaces are in use. A workspace is added, not restored, when its remote
/// machine could not be connected.
pub fn session_open_workspace(app: App, path: &[u8]) -> Result<(), WorkspaceError> {
    let Some(s) = session_load(path) else {
        return Err(WorkspaceError::Unreadable);
    };
    // session_load() never returns an empty one
    let sw: &SessionWorkspace = &s.workspaces[0];
    if sw.remote_id.is_none() && !is_dir(&sw.dir) {
        return Err(WorkspaceError::FolderNotFound(sw.dir.clone()));
    }
    if counts(app).0 >= MAX_VIRTUAL_LAYOUTS as i32 {
        return Err(WorkspaceError::AllInUse);
    }
    add_or_switch(app, None);
    if apply_workspace(app, sw) {
        Ok(())
    } else {
        Err(WorkspaceError::NotConnected)
    }
}

/// Restore the saved workspaces; false when there is nothing to restore
pub fn session_restore(app: App) -> bool {
    let Some(s) = session_load(&session_default_path()) else { return false };
    let mut shown: i32 = -1;
    let mut current: i32 = 0;
    for (i, sw) in s.workspaces.iter().enumerate().take(MAX_VIRTUAL_LAYOUTS) {
        if sw.remote_id.is_none() && !is_dir(&sw.dir) {
            continue; // folder gone
        }
        if shown >= 0 {
            add_or_switch(app, None);
        }
        shown += 1;
        if i as i32 == s.current {
            current = counts(app).1;
        }
        apply_workspace(app, sw); // a remote machine that fails to mount leaves a plain workspace
    }
    if shown < 0 {
        return false;
    }
    if current != counts(app).1 {
        add_or_switch(app, Some(current));
    } else if let (Some(tree_view), Some(left_vbox)) = (app.tree_view.get(), app.left_vbox.get()) {
        if left_vbox.get_visible() {
            tree_view.grab_focus(); // the tabs took it
        }
    }
    true
}
