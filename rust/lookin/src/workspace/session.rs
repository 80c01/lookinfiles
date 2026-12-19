//! The session between launches (see workspace/session.rs): at quit, each
//! workspace's folder, expanded folders, selected entry, hidden files, sort,
//! open files and where they are, panels, split sizes and terminal panes are
//! saved (session_store); a launch without arguments restores them. A
//! workspace on its own, in a file of the same format (a workspace bookmark).
//!
//! AppData stays a raw pointer until step 6: the functions taking `app`
//! want NULL or the application.

use crate::workspace::workspace::{workspace_add, workspace_restore_state, workspace_switch};
#[cfg(have_vte)]
use crate::core::app_events::APP_EVENT_LAYOUT_REBUILT;
use crate::core::app_events::{app_emit, APP_EVENT_LAYOUT_CHANGED};
use crate::core::app_types::{AppData, VirtualLayout, MAX_VIRTUAL_LAYOUTS};
use crate::editor::editor_session::{editor_session_capture, editor_session_restore};
use crate::explorer::remote::remote_connect_machine;
use crate::explorer::remote_store::remote_find_by_id;
use crate::gettext::tr;
use crate::glib::{self as g, path_from_bytes, FALSE, TRUE};
#[cfg(have_vte)]
use crate::terminal::term_layout::{term_layout_apply, term_layout_capture_box};
#[cfg(have_vte)]
use crate::terminal::terminal::terminal_workspace_box;
#[cfg(have_vte)]
use crate::workspace::layout_store::{term_layout_count, term_layout_parse};
use crate::workspace::layout_store::SavedLayout;
use crate::workspace::session_store::{session_default_path, session_load, session_save, Session, SessionWorkspace};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::ffi::{c_char, c_int, CStr, CString};

// SidebarView (app_types.rs)
use crate::core::app_types::SIDEBAR_VIEW_FILES;

/// The text of a translated message
fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// The keys of a set of strings (NULL: none), sorted
fn set_keys(set: *mut glib::ffi::GHashTable) -> Vec<Vec<u8>> {
    if set.is_null() {
        return Vec::new();
    }
    // SAFETY: a table of a workspace whose keys are C strings
    let mut keys: Vec<Vec<u8>> = unsafe {
        g::hash_table_pairs(set.cast())
            .into_iter()
            .map(|(k, _)| g::cstr(k as *const c_char).unwrap_or_default().to_vec())
            .collect()
    };
    keys.sort();
    keys
}

/// A NULL-terminated vector of the strings (alive while they are)
fn ptrs(items: &[CString]) -> Vec<*const c_char> {
    items.iter().map(|i| i.as_ptr()).chain([std::ptr::null()]).collect()
}

fn opt_ptr(s: &Option<CString>) -> *const c_char {
    s.as_ref().map_or(std::ptr::null(), |c| c.as_ptr())
}

/// The application's number of workspaces and current one
fn counts(app: *mut AppData) -> (c_int, c_int) {
    // SAFETY: the application (step 6)
    unsafe { ((*app).num_workspaces, (*app).current_ws) }
}

/// app_emit() of event
fn emit(app: *mut AppData, event: c_int) {
    // SAFETY: the application (step 6)
    unsafe { app_emit(app, event) };
}

/// workspace_add(), or workspace_switch() to idx when Some
fn add_or_switch(app: *mut AppData, idx: Option<c_int>) {
    // SAFETY: the application (step 6), idx one of its workspaces
    unsafe {
        match idx {
            Some(idx) => workspace_switch(app, idx),
            None => workspace_add(app),
        }
    }
}

/// The panels of a workspace, its split sizes and terminal panes (terms:
/// the terminal layout of the workspace)
fn capture_panels(w: &VirtualLayout, #[allow(unused_variables)] terms: Option<Vec<u8>>) -> SavedLayout {
    let mut l = SavedLayout::new(b"Session");
    l.files_vis = w.files_vis;
    l.preview_vis = w.preview_vis;
    l.term_vis = w.term_vis;
    l.editor_dedicated = w.editor_dedicated;
    l.editor_left = w.editor_first;
    l.stacked = (w.right_orient == gtk4::ffi::GTK_ORIENTATION_VERTICAL) as g::Gboolean;
    l.main_frac = w.main_frac;
    l.right_frac = w.right_frac;
    l.editor_frac = w.editor_frac;
    #[cfg(have_vte)]
    {
        l.terminals = g::cstring(&terms.unwrap_or_default());
    }
    l
}

/// Give the current workspace (its editor tabs reopened) these panels
fn restore_panels(app: *mut AppData, l: &SavedLayout) {
    let (_, current) = counts(app);
    // SAFETY: the application (step 6), its current workspace; a C string
    unsafe {
        let ws = &mut (*app).workspaces[current as usize];
        ws.files_vis = l.files_vis;
        ws.preview_vis = l.preview_vis;
        ws.term_vis = l.term_vis;
        ws.right_orient =
            if l.stacked != FALSE { gtk4::ffi::GTK_ORIENTATION_VERTICAL } else { gtk4::ffi::GTK_ORIENTATION_HORIZONTAL };
        ws.main_frac = l.main_frac;
        ws.right_frac = l.right_frac;
        ws.editor_frac = l.editor_frac;
        ws.editor_first = l.editor_left;
        if ws.files_vis == FALSE && ws.preview_vis == FALSE && ws.term_vis == FALSE && ws.editor_dedicated == FALSE {
            ws.preview_vis = TRUE; // never leave the window empty
        }
        workspace_switch(app, current); // re-applies the current workspace
        #[cfg(have_vte)]
        {
            // New shells in the saved panes (the switch opened one)
            let tree = if l.term_vis != FALSE { term_layout_parse(l.terminals.to_bytes()) } else { None };
            if term_layout_count(tree.as_deref()) > 1 {
                term_layout_apply(app, l.terminals.as_ptr());
                app_emit(app, APP_EVENT_LAYOUT_REBUILT);
            }
        }
    }
}

/// Add workspace i to s with everything the session keeps of it; false when
/// it has no folder
fn capture_workspace(app: *mut AppData, s: &mut Session, i: c_int) -> bool {
    // SAFETY: the application (step 6), workspace i of it, its strings NULL
    // or C strings; an array of strings and two string locations filled by
    // editor_session_capture(), taken here
    let (ws, base_dir, selected_path, remote_id, tab_list, preview_tabs, editor_tabs, terms) = unsafe {
        let ws: &VirtualLayout = &(*app).workspaces[i as usize];
        let Some(base_dir) = g::cstr(ws.base_dir) else { return false };
        let tabs = glib::ffi::g_ptr_array_new_with_free_func(Some(glib::ffi::g_free));
        let mut preview_tabs: *mut c_char = std::ptr::null_mut();
        let mut editor_tabs: *mut c_char = std::ptr::null_mut();
        editor_session_capture(app, i, tabs.cast(), &mut preview_tabs, &mut editor_tabs);
        let list: Vec<Vec<u8>> =
            g::ptr_array_items::<c_char>(tabs.cast()).iter().map(|&t| g::cstr(t).unwrap_or_default().to_vec()).collect();
        glib::ffi::g_ptr_array_unref(tabs);
        let remote_id = g::cstr(ws.remote_id).filter(|_| !remote_find_by_id(app, ws.remote_id).is_null());
        #[cfg(have_vte)]
        let terms = g::take(term_layout_capture_box(terminal_workspace_box(ws).cast()));
        #[cfg(not(have_vte))]
        let terms = None;
        (ws, base_dir, g::cstr(ws.selected_path), remote_id, list, g::take(preview_tabs), g::take(editor_tabs), terms)
    };
    let expanded = set_keys(ws.expanded_paths);
    // The bookmarks, notes and remote views keep no file selection
    let selected = if ws.sidebar_view == SIDEBAR_VIEW_FILES { selected_path } else { None };
    let tab_list: Vec<&[u8]> = tab_list.iter().map(Vec::as_slice).collect();
    let sw = s.add_workspace(base_dir, &expanded.iter().map(Vec::as_slice).collect::<Vec<_>>(), selected, ws.show_hidden,
                             ws.sort_mode, &tab_list);
    sw.remote_id = remote_id.map(g::cstring);
    sw.view = ws.sidebar_view;
    sw.preview_tabs = preview_tabs.map(|v| g::cstring(&v));
    sw.editor_tabs = editor_tabs.map(|v| g::cstring(&v));
    sw.panels = Some(capture_panels(ws, terms));
    true
}

fn is_dir(path: &CStr) -> bool {
    path_from_bytes(path.to_bytes()).is_dir()
}

/// Give the current workspace what sw describes; false when its folder is
/// gone, or a remote machine no longer mounted (nothing is changed)
fn apply_workspace(app: *mut AppData, sw: &SessionWorkspace) -> bool {
    let selected = match &sw.selected {
        Some(s) if path_from_bytes(s.to_bytes()).exists() => s.as_ptr(),
        _ => std::ptr::null(),
    };
    let expanded = ptrs(&sw.expanded);
    let tabs = ptrs(&sw.tabs);
    // SAFETY: the application (step 6); C strings and NULL-terminated
    // vectors of them; the machine NULL or its own
    unsafe {
        if let Some(id) = &sw.remote_id {
            // The machine's folder is empty while it is not connected: connect first
            let rm = remote_find_by_id(app, id.as_ptr());
            if rm.is_null() || remote_connect_machine(app, rm) == FALSE {
                return false;
            }
        }
        if !is_dir(&sw.dir) {
            return false;
        }
        let current = (*app).current_ws;
        workspace_restore_state(app, current, sw.dir.as_ptr(), expanded.as_ptr(), selected, sw.show_hidden,
                                sw.sort_mode, sw.view);
        if let Some(id) = &sw.remote_id {
            let cur = &mut (*app).workspaces[(*app).current_ws as usize];
            glib::ffi::g_free(cur.remote_id.cast());
            cur.remote_id = g::strdup(id.to_bytes());
        }
        editor_session_restore(app, tabs.as_ptr(), opt_ptr(&sw.preview_tabs), opt_ptr(&sw.editor_tabs));
    }
    if let Some(panels) = &sw.panels {
        restore_panels(app, panels);
    }
    true
}

/// Save the workspaces (Ctrl+Q, window closed); `app` NULL or the
/// application's data
pub fn session_save_now(app: *mut AppData) {
    if app.is_null() || counts(app).0 <= 0 {
        return;
    }
    emit(app, APP_EVENT_LAYOUT_CHANGED); // snapshot the current workspace
    let mut s = Session::new();
    let (num, current) = counts(app);
    for i in 0..num {
        if capture_workspace(app, &mut s, i) && i == current {
            s.current = s.workspaces.len() as c_int - 1;
        }
    }
    let path = session_default_path();
    if !s.workspaces.is_empty() {
        if let Err(err) = session_save(&s, &path) {
            let msg = err.as_ref().map_or("?", |e| e.message());
            glib::g_printerr!("[ Could not save the session to {}: {} ]\n", path.to_string_lossy(), msg);
        }
    }
}

/// Save workspace idx to path (a workspace bookmark); Err(None) for an
/// index out of range or no application (`app` NULL or the application's
/// data)
pub fn session_save_workspace(app: *mut AppData, idx: c_int, path: &CStr) -> Result<(), Option<glib::Error>> {
    if app.is_null() || idx < 0 || idx >= counts(app).0 {
        return Err(None);
    }
    emit(app, APP_EVENT_LAYOUT_CHANGED); // snapshot the current workspace
    let mut s = Session::new();
    if !capture_workspace(app, &mut s, idx) {
        return Err(Some(glib::Error::new(gio::IOErrorEnum::NotFound, &tr_text("This workspace has no folder"))));
    }
    session_save(&s, path)
}

/// Open the workspace saved in path in a new workspace, which is shown;
/// Err (nothing opened) when the file is unreadable, its folder is gone or
/// all workspaces are in use; Err(None) without the application or when a
/// remote machine could not be connected (`app` NULL or the application's
/// data)
pub fn session_open_workspace(app: *mut AppData, path: &CStr) -> Result<(), Option<glib::Error>> {
    if app.is_null() {
        return Err(None);
    }
    let Some(s) = session_load(path) else {
        let msg = tr_text("The saved workspace is missing or unreadable");
        return Err(Some(glib::Error::new(gio::IOErrorEnum::NotFound, &msg)));
    };
    // session_load() never returns an empty one
    let sw: &SessionWorkspace = &s.workspaces[0];
    if sw.remote_id.is_none() && !is_dir(&sw.dir) {
        let msg = g::printf_strs(&tr("Folder not found: %s"), &[sw.dir.to_bytes()]);
        return Err(Some(glib::Error::new(gio::IOErrorEnum::NotFound, &String::from_utf8_lossy(&msg))));
    }
    if counts(app).0 >= MAX_VIRTUAL_LAYOUTS as c_int {
        let msg = g::printf(&tr("All %d workspaces are in use"), &[g::Arg::D(MAX_VIRTUAL_LAYOUTS as c_int)]);
        return Err(Some(glib::Error::new(gio::IOErrorEnum::Failed, &String::from_utf8_lossy(&msg))));
    }
    add_or_switch(app, None);
    if apply_workspace(app, sw) { Ok(()) } else { Err(None) }
}

/// Restore the saved workspaces; false when there is nothing to restore
/// (`app` NULL or the application's data)
pub fn session_restore(app: *mut AppData) -> bool {
    if app.is_null() {
        return false;
    }
    let Some(s) = session_load(&session_default_path()) else { return false };
    let mut shown: c_int = -1;
    let mut current: c_int = 0;
    for (i, sw) in s.workspaces.iter().enumerate().take(MAX_VIRTUAL_LAYOUTS) {
        if sw.remote_id.is_none() && !is_dir(&sw.dir) {
            continue; // folder gone
        }
        if shown >= 0 {
            add_or_switch(app, None);
        }
        shown += 1;
        if i as c_int == s.current {
            current = counts(app).1;
        }
        apply_workspace(app, sw); // a remote machine that fails to mount leaves a plain workspace
    }
    if shown < 0 {
        return false;
    }
    if current != counts(app).1 {
        add_or_switch(app, Some(current));
    } else {
        // SAFETY: the application (step 6); its widgets NULL or live
        let (tree_view, left_vbox): (Option<gtk4::Widget>, Option<gtk4::Widget>) = unsafe {
            (glib::translate::from_glib_none((*app).tree_view), glib::translate::from_glib_none((*app).left_vbox))
        };
        if let (Some(tree_view), Some(left_vbox)) = (tree_view, left_vbox) {
            if left_vbox.is_visible() {
                tree_view.grab_focus(); // the tabs took it
            }
        }
    }
    true
}
