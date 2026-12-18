//! The session between launches (see workspace/session.rs): at quit, each
//! workspace's folder, expanded folders, selected entry, hidden files, sort,
//! open files and where they are, panels, split sizes and terminal panes are
//! saved (session_store); a launch without arguments restores them. A
//! workspace on its own, in a file of the same format (a workspace bookmark).
//!
//! Written on the C API of GTK, as the C was.

use crate::workspace::workspace::{workspace_add, workspace_restore_state, workspace_switch};
#[cfg(have_vte)]
use crate::core::app_events::APP_EVENT_LAYOUT_REBUILT;
use crate::core::app_events::{app_emit, APP_EVENT_LAYOUT_CHANGED};
use crate::core::app_types::{AppData, VirtualLayout, MAX_VIRTUAL_LAYOUTS};
use crate::editor::editor_session::{editor_session_capture, editor_session_restore};
use crate::explorer::remote::remote_connect_machine;
use crate::explorer::remote_store::remote_find_by_id;
use crate::gettext::tr;
use crate::glib::{Gboolean, FALSE, TRUE};
#[cfg(have_vte)]
use crate::terminal::term_layout::{term_layout_apply, term_layout_capture_box};
#[cfg(have_vte)]
use crate::terminal::terminal::terminal_workspace_box;
#[cfg(have_vte)]
use crate::workspace::layout_store::{term_layout_count, term_layout_parse};
use crate::workspace::layout_store::SavedLayout;
use crate::workspace::session_store::{session_default_path, session_load, session_save, Session, SessionWorkspace};
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gl;
use gtk4::glib::translate::IntoGlibPtr;
use std::ffi::{c_char, c_int, CStr, CString};
use std::ptr::null_mut;

// SidebarView (app_types.rs)
use crate::core::app_types::SIDEBAR_VIEW_FILES;

/// The keys of a set, sorted
unsafe fn set_keys(set: *mut gl::GHashTable) -> Vec<Vec<u8>> {
    let mut keys: Vec<Vec<u8>> = Vec::new();
    if !set.is_null() {
        let mut it: gl::GHashTableIter = std::mem::zeroed();
        let mut key: gl::gpointer = null_mut();
        gl::g_hash_table_iter_init(&mut it, set);
        while gl::g_hash_table_iter_next(&mut it, &mut key, null_mut()) != FALSE {
            keys.push(CStr::from_ptr(key as *const c_char).to_bytes().to_vec());
        }
    }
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

/// The panels of a workspace, its split sizes and terminal panes
unsafe fn capture_panels(ws: *const VirtualLayout) -> SavedLayout {
    let mut l = SavedLayout::new(b"Session");
    let w = &*ws;
    l.files_vis = w.files_vis;
    l.preview_vis = w.preview_vis;
    l.term_vis = w.term_vis;
    l.editor_dedicated = w.editor_dedicated;
    l.editor_left = w.editor_first;
    l.stacked = (w.right_orient == gtk::GTK_ORIENTATION_VERTICAL) as Gboolean;
    l.main_frac = w.main_frac;
    l.right_frac = w.right_frac;
    l.editor_frac = w.editor_frac;
    #[cfg(have_vte)]
    {
        let terms = term_layout_capture_box(terminal_workspace_box(ws).cast());
        l.terminals = crate::glib::cstring(&crate::glib::take(terms).unwrap_or_default());
    }
    l
}

/// Give the current workspace (its editor tabs reopened) these panels
unsafe fn restore_panels(app: *mut AppData, l: &SavedLayout) {
    let ws = &mut (*app).workspaces[(*app).current_ws as usize];
    ws.files_vis = l.files_vis;
    ws.preview_vis = l.preview_vis;
    ws.term_vis = l.term_vis;
    ws.right_orient = if l.stacked != FALSE { gtk::GTK_ORIENTATION_VERTICAL } else { gtk::GTK_ORIENTATION_HORIZONTAL };
    ws.main_frac = l.main_frac;
    ws.right_frac = l.right_frac;
    ws.editor_frac = l.editor_frac;
    ws.editor_first = l.editor_left;
    if ws.files_vis == FALSE && ws.preview_vis == FALSE && ws.term_vis == FALSE && ws.editor_dedicated == FALSE {
        ws.preview_vis = TRUE; // never leave the window empty
    }
    workspace_switch(app, (*app).current_ws); // re-applies the current workspace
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

/// Add workspace i to s with everything the session keeps of it; false when
/// it has no folder
unsafe fn capture_workspace(app: *mut AppData, s: &mut Session, i: c_int) -> bool {
    let ws: *mut VirtualLayout = &mut (*app).workspaces[i as usize];
    if (*ws).base_dir.is_null() {
        return false;
    }
    let expanded = set_keys((*ws).expanded_paths);
    let tabs = gl::g_ptr_array_new_with_free_func(Some(gl::g_free));
    let mut preview_tabs: *mut c_char = null_mut();
    let mut editor_tabs: *mut c_char = null_mut();
    editor_session_capture(app, i, tabs.cast(), &mut preview_tabs, &mut editor_tabs);
    let tab_list: Vec<&[u8]> = crate::glib::ptr_array_items::<c_char>(tabs.cast())
        .iter()
        .map(|&t| crate::glib::cstr(t).unwrap_or_default())
        .collect();
    // The bookmarks, notes and remote views keep no file selection
    let selected = if (*ws).sidebar_view == SIDEBAR_VIEW_FILES { crate::glib::cstr((*ws).selected_path) } else { None };
    let sw = s.add_workspace(crate::glib::cstr((*ws).base_dir).unwrap_or_default(),
                             &expanded.iter().map(Vec::as_slice).collect::<Vec<_>>(), selected, (*ws).show_hidden,
                             (*ws).sort_mode, &tab_list);
    if !(*ws).remote_id.is_null() && !remote_find_by_id(app, (*ws).remote_id).is_null() {
        sw.remote_id = Some(CStr::from_ptr((*ws).remote_id).to_owned());
    }
    sw.view = (*ws).sidebar_view;
    let take = |p: *mut c_char| crate::glib::take(p).map(|v| crate::glib::cstring(&v));
    sw.preview_tabs = take(preview_tabs);
    sw.editor_tabs = take(editor_tabs);
    sw.panels = Some(capture_panels(ws));
    gl::g_ptr_array_unref(tabs);
    true
}

unsafe fn is_dir(path: *const c_char) -> bool {
    gl::g_file_test(path, gl::G_FILE_TEST_IS_DIR) != FALSE
}

/// Give the current workspace what sw describes; false when its folder is
/// gone, or a remote machine no longer mounted (nothing is changed)
unsafe fn apply_workspace(app: *mut AppData, sw: &SessionWorkspace) -> bool {
    if let Some(id) = &sw.remote_id {
        // The machine's folder is empty while it is not connected: connect first
        let rm = remote_find_by_id(app, id.as_ptr());
        if rm.is_null() || remote_connect_machine(app, rm) == FALSE {
            return false;
        }
    }
    if !is_dir(sw.dir.as_ptr()) {
        return false;
    }
    let selected = match &sw.selected {
        Some(s) if gl::g_file_test(s.as_ptr(), gl::G_FILE_TEST_EXISTS) != FALSE => s.as_ptr(),
        _ => std::ptr::null(),
    };
    let expanded = ptrs(&sw.expanded);
    workspace_restore_state(app, (*app).current_ws, sw.dir.as_ptr(), expanded.as_ptr(), selected,
                            sw.show_hidden, sw.sort_mode, sw.view);
    if let Some(id) = &sw.remote_id {
        let cur = &mut (*app).workspaces[(*app).current_ws as usize];
        gl::g_free(cur.remote_id.cast());
        cur.remote_id = gl::g_strdup(id.as_ptr());
    }
    let tabs = ptrs(&sw.tabs);
    editor_session_restore(app, tabs.as_ptr(), opt_ptr(&sw.preview_tabs), opt_ptr(&sw.editor_tabs));
    if let Some(panels) = &sw.panels {
        restore_panels(app, panels);
    }
    true
}

unsafe fn set_error(error: *mut *mut gl::GError, code: c_int, message: *const c_char) {
    gl::g_set_error_literal(error, gio::g_io_error_quark(), code, message);
}

/// Save the workspaces (Ctrl+Q, window closed)
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn session_save_now(app: *mut AppData) {
    if app.is_null() || (*app).num_workspaces <= 0 {
        return;
    }
    app_emit(app, APP_EVENT_LAYOUT_CHANGED); // snapshot the current workspace
    let mut s = Session::new();
    for i in 0..(*app).num_workspaces {
        if capture_workspace(app, &mut s, i) && i == (*app).current_ws {
            s.current = s.workspaces.len() as c_int - 1;
        }
    }
    let path = session_default_path();
    if !s.workspaces.is_empty() {
        if let Err(err) = session_save(&s, &path) {
            let msg = err.as_ref().map_or("?", |e| e.message());
            gtk4::glib::g_printerr!("[ Could not save the session to {}: {} ]\n", path.to_string_lossy(), msg);
        }
    }
}

/// Save workspace idx to path (a workspace bookmark)
///
/// # Safety
/// `app` NULL or the application's data; `path` NULL or a C string; `error`
/// NULL or a GError location.
pub unsafe extern "C" fn session_save_workspace(app: *mut AppData, idx: c_int, path: *const c_char,
                                                error: *mut *mut gl::GError) -> Gboolean {
    if app.is_null() || idx < 0 || idx >= (*app).num_workspaces || path.is_null() {
        return FALSE;
    }
    app_emit(app, APP_EVENT_LAYOUT_CHANGED); // snapshot the current workspace
    let mut s = Session::new();
    let mut ok = FALSE;
    if capture_workspace(app, &mut s, idx) {
        match session_save(&s, CStr::from_ptr(path)) {
            Ok(()) => ok = TRUE,
            Err(Some(e)) if !error.is_null() => *error = e.into_glib_ptr(),
            Err(_) => {}
        }
    } else {
        set_error(error, gio::G_IO_ERROR_NOT_FOUND, tr("This workspace has no folder").as_ptr());
    }
    ok
}

/// Open the workspace saved in path in a new workspace, which is shown;
/// FALSE (error set, nothing opened) when the file is unreadable, its folder
/// is gone or all workspaces are in use
///
/// # Safety
/// `app` NULL or the application's data; `path` NULL or a C string; `error`
/// NULL or a GError location.
pub unsafe extern "C" fn session_open_workspace(app: *mut AppData, path: *const c_char,
                                                error: *mut *mut gl::GError) -> Gboolean {
    if app.is_null() || path.is_null() {
        return FALSE;
    }
    let Some(s) = session_load(CStr::from_ptr(path)) else {
        set_error(error, gio::G_IO_ERROR_NOT_FOUND, tr("The saved workspace is missing or unreadable").as_ptr());
        return FALSE;
    };
    // session_load() never returns an empty one
    let sw: &SessionWorkspace = &s.workspaces[0];
    let mut ok = FALSE;
    if sw.remote_id.is_none() && !is_dir(sw.dir.as_ptr()) {
        let msg = gl::g_strdup_printf(tr("Folder not found: %s").as_ptr(), sw.dir.as_ptr());
        set_error(error, gio::G_IO_ERROR_NOT_FOUND, msg);
        gl::g_free(msg.cast());
    } else if (*app).num_workspaces >= MAX_VIRTUAL_LAYOUTS as c_int {
        let msg = gl::g_strdup_printf(tr("All %d workspaces are in use").as_ptr(), MAX_VIRTUAL_LAYOUTS as c_int);
        set_error(error, gio::G_IO_ERROR_FAILED, msg);
        gl::g_free(msg.cast());
    } else {
        workspace_add(app);
        ok = apply_workspace(app, sw) as Gboolean;
    }
    ok
}

/// Restore the saved workspaces; FALSE when there is nothing to restore
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn session_restore(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return FALSE;
    }
    let Some(s) = session_load(&session_default_path()) else { return FALSE };
    let mut shown: c_int = -1;
    let mut current: c_int = 0;
    for (i, sw) in s.workspaces.iter().enumerate().take(MAX_VIRTUAL_LAYOUTS) {
        if sw.remote_id.is_none() && !is_dir(sw.dir.as_ptr()) {
            continue; // folder gone
        }
        if shown >= 0 {
            workspace_add(app);
        }
        shown += 1;
        if i as c_int == s.current {
            current = (*app).current_ws;
        }
        apply_workspace(app, sw); // a remote machine that fails to mount leaves a plain workspace
    }
    if shown < 0 {
        return FALSE;
    }
    if current != (*app).current_ws {
        workspace_switch(app, current);
    } else if !(*app).tree_view.is_null() && gtk::gtk_widget_get_visible((*app).left_vbox) != FALSE {
        gtk::gtk_widget_grab_focus((*app).tree_view); // the tabs took it
    }
    TRUE
}
