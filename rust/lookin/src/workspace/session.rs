//! The session between launches (see src/workspace/session.h): at quit, each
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
use crate::workspace::layout_store::{term_layout_count, term_layout_free, term_layout_parse};
use crate::workspace::layout_store::{saved_layout_new, SavedLayout};
use crate::workspace::session_store::{session_add_workspace, session_default_path, session_free, session_load,
                                      session_new, session_save, Session, SessionWorkspace};
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gl;
use std::ffi::{c_char, c_int, CStr};
use std::ptr::null_mut;

// SidebarView (app_types.h)
const SIDEBAR_VIEW_FILES: c_int = 0;

/// The keys of a set, sorted, as a NULL-terminated vector (g_strfreev)
unsafe fn set_to_strv(set: *mut gl::GHashTable) -> *mut *mut c_char {
    let mut keys: Vec<*const c_char> = Vec::new();
    if !set.is_null() {
        let mut it: gl::GHashTableIter = std::mem::zeroed();
        let mut key: gl::gpointer = null_mut();
        gl::g_hash_table_iter_init(&mut it, set);
        while gl::g_hash_table_iter_next(&mut it, &mut key, null_mut()) != FALSE {
            keys.push(key as *const c_char);
        }
    }
    keys.sort_by(|a, b| CStr::from_ptr(*a).cmp(CStr::from_ptr(*b)));
    let out = gl::g_malloc0_n(keys.len() + 1, std::mem::size_of::<*mut c_char>()) as *mut *mut c_char;
    for (i, k) in keys.iter().enumerate() {
        *out.add(i) = gl::g_strdup(*k);
    }
    out
}

/// The panels of a workspace, its split sizes and terminal panes
unsafe fn capture_panels(ws: *const VirtualLayout) -> *mut SavedLayout {
    let l = saved_layout_new(c"Session".as_ptr());
    let w = &*ws;
    (*l).files_vis = w.files_vis;
    (*l).preview_vis = w.preview_vis;
    (*l).term_vis = w.term_vis;
    (*l).editor_dedicated = w.editor_dedicated;
    (*l).editor_left = w.editor_first;
    (*l).stacked = (w.right_orient == gtk::GTK_ORIENTATION_VERTICAL) as Gboolean;
    (*l).main_frac = w.main_frac;
    (*l).right_frac = w.right_frac;
    (*l).editor_frac = w.editor_frac;
    #[cfg(have_vte)]
    {
        gl::g_free((*l).terminals.cast());
        (*l).terminals = term_layout_capture_box(terminal_workspace_box(ws).cast());
    }
    l
}

/// Give the current workspace (its editor tabs reopened) these panels
unsafe fn restore_panels(app: *mut AppData, l: *const SavedLayout) {
    let ws = &mut (*app).workspaces[(*app).current_ws as usize];
    let l = &*l;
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
        let tree = if l.term_vis != FALSE { term_layout_parse(l.terminals) } else { null_mut() };
        if term_layout_count(tree) > 1 {
            term_layout_apply(app, l.terminals);
            app_emit(app, APP_EVENT_LAYOUT_REBUILT);
        }
        term_layout_free(tree);
    }
}

/// Add workspace i to s with everything the session keeps of it; NULL when
/// it has no folder
unsafe fn capture_workspace(app: *mut AppData, s: *mut Session, i: c_int) -> *mut SessionWorkspace {
    let ws: *mut VirtualLayout = &mut (*app).workspaces[i as usize];
    if (*ws).base_dir.is_null() {
        return null_mut();
    }
    let expanded = set_to_strv((*ws).expanded_paths);
    let tabs = gl::g_ptr_array_new_with_free_func(Some(gl::g_free));
    let mut preview_tabs: *mut c_char = null_mut();
    let mut editor_tabs: *mut c_char = null_mut();
    editor_session_capture(app, i, tabs.cast(), &mut preview_tabs, &mut editor_tabs);
    gl::g_ptr_array_add(tabs, null_mut());
    // The bookmarks, notes and remote views keep no file selection
    let selected = if (*ws).sidebar_view == SIDEBAR_VIEW_FILES { (*ws).selected_path } else { null_mut() };
    let sw = session_add_workspace(s, (*ws).base_dir, expanded as *const *const c_char, selected, (*ws).show_hidden,
                                   (*ws).sort_mode, (*tabs).pdata as *const *const c_char);
    if !(*ws).remote_id.is_null() && !remote_find_by_id(app, (*ws).remote_id).is_null() {
        (*sw).remote_id = gl::g_strdup((*ws).remote_id);
    }
    (*sw).view = (*ws).sidebar_view;
    (*sw).preview_tabs = preview_tabs;
    (*sw).editor_tabs = editor_tabs;
    (*sw).panels = capture_panels(ws);
    gl::g_strfreev(expanded);
    gl::g_ptr_array_unref(tabs);
    sw
}

unsafe fn is_dir(path: *const c_char) -> bool {
    gl::g_file_test(path, gl::G_FILE_TEST_IS_DIR) != FALSE
}

/// Give the current workspace what sw describes; false when its folder is
/// gone, or a remote machine no longer mounted (nothing is changed)
unsafe fn apply_workspace(app: *mut AppData, sw: *const SessionWorkspace) -> bool {
    let sw = &*sw;
    if !sw.remote_id.is_null() {
        // The machine's folder is empty while it is not connected: connect first
        let rm = remote_find_by_id(app, sw.remote_id);
        if rm.is_null() || remote_connect_machine(app, rm) == FALSE {
            return false;
        }
    }
    if !is_dir(sw.dir) {
        return false;
    }
    let selected = if !sw.selected.is_null() && gl::g_file_test(sw.selected, gl::G_FILE_TEST_EXISTS) != FALSE {
        sw.selected
    } else {
        null_mut()
    };
    workspace_restore_state(app, (*app).current_ws, sw.dir, sw.expanded as *const *const c_char, selected,
                            sw.show_hidden, sw.sort_mode, sw.view);
    if !sw.remote_id.is_null() {
        let cur = &mut (*app).workspaces[(*app).current_ws as usize];
        gl::g_free(cur.remote_id.cast());
        cur.remote_id = gl::g_strdup(sw.remote_id);
    }
    editor_session_restore(app, sw.tabs as *const *const c_char, sw.preview_tabs, sw.editor_tabs);
    if !sw.panels.is_null() {
        restore_panels(app, sw.panels);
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
#[no_mangle]
pub unsafe extern "C" fn session_save_now(app: *mut AppData) {
    if app.is_null() || (*app).num_workspaces <= 0 {
        return;
    }
    app_emit(app, APP_EVENT_LAYOUT_CHANGED); // snapshot the current workspace
    let s = session_new();
    for i in 0..(*app).num_workspaces {
        if !capture_workspace(app, s, i).is_null() && i == (*app).current_ws {
            (*s).current = (*(*s).workspaces).len as c_int - 1;
        }
    }
    let path = session_default_path();
    let mut err: *mut gl::GError = null_mut();
    if (*(*s).workspaces).len > 0 && session_save(s, path, (&mut err as *mut *mut gl::GError).cast()) == FALSE {
        let msg = if !err.is_null() { (*err).message as *const c_char } else { c"?".as_ptr() };
        gl::g_printerr(c"[ Could not save the session to %s: %s ]\n".as_ptr(), path, msg);
    }
    if !err.is_null() {
        gl::g_error_free(err);
    }
    gl::g_free(path.cast());
    session_free(s);
}

/// Save workspace idx to path (a workspace bookmark)
///
/// # Safety
/// `app` NULL or the application's data; `path` NULL or a C string; `error`
/// NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn session_save_workspace(app: *mut AppData, idx: c_int, path: *const c_char,
                                                error: *mut *mut gl::GError) -> Gboolean {
    if app.is_null() || idx < 0 || idx >= (*app).num_workspaces || path.is_null() {
        return FALSE;
    }
    app_emit(app, APP_EVENT_LAYOUT_CHANGED); // snapshot the current workspace
    let s = session_new();
    let mut ok = FALSE;
    if !capture_workspace(app, s, idx).is_null() {
        ok = session_save(s, path, error.cast());
    } else {
        set_error(error, gio::G_IO_ERROR_NOT_FOUND, tr("This workspace has no folder").as_ptr());
    }
    session_free(s);
    ok
}

/// Open the workspace saved in path in a new workspace, which is shown;
/// FALSE (error set, nothing opened) when the file is unreadable, its folder
/// is gone or all workspaces are in use
///
/// # Safety
/// `app` NULL or the application's data; `path` NULL or a C string; `error`
/// NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn session_open_workspace(app: *mut AppData, path: *const c_char,
                                                error: *mut *mut gl::GError) -> Gboolean {
    if app.is_null() || path.is_null() {
        return FALSE;
    }
    let s = session_load(path);
    if s.is_null() {
        set_error(error, gio::G_IO_ERROR_NOT_FOUND, tr("The saved workspace is missing or unreadable").as_ptr());
        return FALSE;
    }
    // session_load() never returns an empty one
    let sw = *(*(*s).workspaces).pdata as *const SessionWorkspace;
    let mut ok = FALSE;
    if (*sw).remote_id.is_null() && !is_dir((*sw).dir) {
        let msg = gl::g_strdup_printf(tr("Folder not found: %s").as_ptr(), (*sw).dir);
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
    session_free(s);
    ok
}

/// Restore the saved workspaces; FALSE when there is nothing to restore
///
/// # Safety
/// `app` NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn session_restore(app: *mut AppData) -> Gboolean {
    if app.is_null() {
        return FALSE;
    }
    let path = session_default_path();
    let s = session_load(path);
    gl::g_free(path.cast());
    if s.is_null() {
        return FALSE;
    }
    let mut shown: c_int = -1;
    let mut current: c_int = 0;
    let n = (*(*s).workspaces).len;
    let mut i = 0;
    while i < n && (i as c_int) < MAX_VIRTUAL_LAYOUTS as c_int {
        let sw = *(*(*s).workspaces).pdata.add(i as usize) as *const SessionWorkspace;
        i += 1;
        if (*sw).remote_id.is_null() && !is_dir((*sw).dir) {
            continue; // folder gone
        }
        if shown >= 0 {
            workspace_add(app);
        }
        shown += 1;
        if (i - 1) as c_int == (*s).current {
            current = (*app).current_ws;
        }
        apply_workspace(app, sw); // a remote machine that fails to mount leaves a plain workspace
    }
    session_free(s);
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
