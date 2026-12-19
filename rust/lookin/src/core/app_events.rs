//! The application event bus: lower-level modules
//! tell the window chrome that something changed without depending on it.
//! Handlers run synchronously, in subscription order, before app_emit()
//! returns.

use super::app_types::AppData;
use crate::glib::{self, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

/// The number of events
pub const APP_EVENT_COUNT: usize = 23;

// The events (AppEvent), numbered from 0
/// State shown in the top bar changed: directory, sort, hidden files,
/// panel visibility, sidebar view, remote connection, editor docking
pub const APP_EVENT_CHROME_CHANGED: c_int = 0;
/// Selection, file info or editor mode shown in the status bar changed
pub const APP_EVENT_STATUS_CHANGED: c_int = 1;
/// Language server diagnostics changed for a file: refresh Problems panel
pub const APP_EVENT_DIAGNOSTICS_CHANGED: c_int = 2;
/// Panel visibility or split fractions changed: snapshot the current workspace
pub const APP_EVENT_LAYOUT_CHANGED: c_int = 3;
/// Panes were shown, hidden or rebuilt: re-apply the saved split positions
pub const APP_EVENT_LAYOUT_REBUILT: c_int = 4;
/// Files were created, renamed or saved on disk: refresh the explorer listing
pub const APP_EVENT_FILES_CHANGED: c_int = 5;
/// The file shown in the preview changed (saved, Org state toggled): re-render it
pub const APP_EVENT_PREVIEW_STALE: c_int = 6;
/// The repository state changed (.git updated): refresh the Git badges in the tree
pub const APP_EVENT_GIT_STATUS_CHANGED: c_int = 7;
/// A panel asked for the keyboard focus to go to the next / previous panel
/// (Emacs C-x o, Vim Ctrl+W w / W, Notepad F6 / Shift+F6)
pub const APP_EVENT_FOCUS_NEXT_PANEL: c_int = 8;
pub const APP_EVENT_FOCUS_PREV_PANEL: c_int = 9;
/// A panel asked to close the focused editor tab, else the current one if
/// it is on screen (Vim Ctrl+W c from the explorer, viewer or a list page)
pub const APP_EVENT_CLOSE_TAB: c_int = 10;
/// The bookmarks view or the workspace map asked to save workspace
/// app->session_save_ws as a bookmark / the bookmarks view to open the
/// saved workspace in app->session_open_target (taken by the handler)
pub const APP_EVENT_SAVE_WORKSPACE_BOOKMARK: c_int = 11;
pub const APP_EVENT_OPEN_WORKSPACE_BOOKMARK: c_int = 12;
/// Deep Search asked to save its criteria as a bookmark / the bookmarks
/// view asked to run the saved search in app->deep_search_open_target
/// (taken by the handler)
pub const APP_EVENT_SAVE_SEARCH_BOOKMARK: c_int = 13;
pub const APP_EVENT_OPEN_SEARCH_BOOKMARK: c_int = 14;
/// The Disk Usage tab asked to list the files of a group in the Deep
/// Search tab: app->deep_search_request (borrowed while it runs)
pub const APP_EVENT_RUN_DEEP_SEARCH: c_int = 15;
/// A browser tab asked to bookmark app->bookmark_add_target, named
/// app->bookmark_add_name (both taken by the handler)
pub const APP_EVENT_ADD_BOOKMARK: c_int = 16;
/// The path of the value at the preview cursor changed (JSON): show it
pub const APP_EVENT_PREVIEW_LOCATION: c_int = 17;
/// A Deep Search result asked to be previewed: app->preview_request_path
/// (taken by the handler) at app->preview_request_line, the Preview tab
/// in front of its notebook
pub const APP_EVENT_PREVIEW_PATH: c_int = 18;
/// A file asked to be opened in an editor tab by a module that does not
/// depend on the editor (the Repository view of the Git tab):
/// app->edit_request_path (taken by the handler)
pub const APP_EVENT_EDIT_PATH: c_int = 19;
/// Ctrl+Q pressed where the window does not see it (a popover): quit,
/// after confirming unsaved changes
pub const APP_EVENT_QUIT: c_int = 20;
/// A .tex file was saved while compiling on save is on:
/// app->latex_saved_path (taken by the handler)
pub const APP_EVENT_LATEX_SAVED: c_int = 21;
/// A lookinfiles:welcome link of the user guide was followed: open the
/// Welcome tab (which itself opens the guide)
pub const APP_EVENT_SHOW_WELCOME: c_int = 22;

const MAX_HANDLERS: usize = 4; // APP_EVENT_MAX_HANDLERS

/// AppEventHandler
pub type AppEventHandler = unsafe extern "C" fn(app: *mut AppData);

/// The subscriptions and the app_notice() message (app->events)
struct AppEvents {
    handlers: [[Option<AppEventHandler>; MAX_HANDLERS]; APP_EVENT_COUNT],
    count: [usize; APP_EVENT_COUNT],
    notice: *mut c_char, // app_notice() message, NULL if none
    notice_undo: bool,   // the message offers Undo
    notice_serial: c_uint, // bumped by each app_notice() (restarts its timeout)
    layout_held: bool,   // app_layout_begin() until app_layout_release()
}

unsafe fn events_get(app: *mut AppData) -> *mut AppEvents {
    if (*app).events.is_null() {
        let ev = Box::new(AppEvents {
            handlers: [[None; MAX_HANDLERS]; APP_EVENT_COUNT],
            count: [0; APP_EVENT_COUNT],
            notice: null_mut(),
            notice_undo: false,
            notice_serial: 0,
            layout_held: false,
        });
        (*app).events = Box::into_raw(ev).cast();
    }
    (*app).events.cast()
}

/// The events of app, NULL when app is NULL or has none yet
unsafe fn events_of(app: *mut AppData) -> *mut AppEvents {
    if app.is_null() {
        null_mut()
    } else {
        (*app).events.cast()
    }
}

fn valid(event: c_int) -> bool {
    event >= 0 && (event as usize) < APP_EVENT_COUNT
}

/// Free the subscriptions and the message (main.c, at exit)
///
/// # Safety
/// `app` is NULL or the application.
pub unsafe extern "C" fn app_events_free(app: *mut AppData) {
    let ev = events_of(app);
    if ev.is_null() {
        return;
    }
    glib::g_free((*ev).notice.cast());
    drop(Box::from_raw(ev));
    (*app).events = null_mut();
}

/// Register handler for event (main.c only)
///
/// # Safety
/// `app` is NULL or the application.
pub unsafe extern "C" fn app_events_subscribe(app: *mut AppData, event: c_int, handler: Option<AppEventHandler>) {
    let Some(handler) = handler.filter(|_| !app.is_null()) else {
        glib::return_if_fail_warning(c"app_events_subscribe", c"app != NULL && handler != NULL");
        return;
    };
    if !valid(event) {
        glib::return_if_fail_warning(c"app_events_subscribe", c"event >= 0 && event < APP_EVENT_COUNT");
        return;
    }
    let ev = events_get(app);
    let e = event as usize;
    if (*ev).count[e] >= MAX_HANDLERS {
        glib::return_if_fail_warning(c"app_events_subscribe", c"ev->count[event] < APP_EVENT_MAX_HANDLERS");
        return;
    }
    (*ev).handlers[e][(*ev).count[e]] = Some(handler);
    (*ev).count[e] += 1;
}

/// Run the handlers of event; nothing when app is NULL or nothing is
/// subscribed
///
/// # Safety
/// `app` is NULL or the application.
pub unsafe extern "C" fn app_emit(app: *mut AppData, event: c_int) {
    let ev = events_of(app);
    if ev.is_null() || !valid(event) {
        return;
    }
    let e = event as usize;
    // The handlers may subscribe or post notices: read through the pointer
    // at each step, as the C does
    let mut i = 0;
    while i < (*ev).count[e] {
        if let Some(h) = (*ev).handlers[e][i] {
            h(app);
        }
        i += 1;
    }
}

/// Show a short message in the status bar for a few seconds (NULL clears
/// it); with undo, an Undo button follows it
///
/// # Safety
/// `app` is NULL or the application, `text` NULL or a C string.
pub unsafe extern "C" fn app_notice(app: *mut AppData, text: *const c_char, undo: Gboolean) {
    if app.is_null() {
        return;
    }
    let ev = events_get(app);
    glib::g_free((*ev).notice.cast());
    (*ev).notice = glib::g_strdup(text);
    (*ev).notice_undo = !text.is_null() && undo != 0;
    (*ev).notice_serial = (*ev).notice_serial.wrapping_add(1);
    app_emit(app, APP_EVENT_STATUS_CHANGED);
}

/// app_notice() of Rust text (None clears it); app NULL or the
/// application (AppData stays raw until step 6)
pub fn notice(app: *mut AppData, text: Option<&[u8]>, undo: bool) {
    let text = text.map(crate::glib::cstring);
    // SAFETY: app is NULL or the application; text NULL or a C string
    unsafe { app_notice(app, text.as_ref().map_or(std::ptr::null(), |t| t.as_ptr()), undo as Gboolean) }
}

/// app_emit() for Rust callers (AppData stays raw until step 6)
pub fn emit(app: *mut AppData, event: c_int) {
    // SAFETY: app is NULL or the application
    unsafe { app_emit(app, event) }
}

/// app_layout_begin() for Rust callers
pub fn layout_begin(app: *mut AppData) {
    // SAFETY: app is NULL or the application
    unsafe { app_layout_begin(app) }
}

/// The current app_notice() message, NULL if none; undo and serial may be
/// NULL
///
/// # Safety
/// `app` is NULL or the application, `undo` and `serial` NULL or writable.
pub unsafe extern "C" fn app_notice_get(app: *mut AppData, undo: *mut Gboolean, serial: *mut c_uint) -> *const c_char {
    let ev = events_of(app);
    if !undo.is_null() {
        *undo = (!ev.is_null() && (*ev).notice_undo) as Gboolean;
    }
    if !serial.is_null() {
        *serial = if ev.is_null() { 0 } else { (*ev).notice_serial };
    }
    if ev.is_null() {
        std::ptr::null()
    } else {
        (*ev).notice
    }
}

/// Showing or hiding a panel: snapshot the layout (APP_EVENT_LAYOUT_CHANGED)
/// and hold it
///
/// # Safety
/// `app` is NULL or the application.
pub unsafe extern "C" fn app_layout_begin(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    app_layout_hold(app);
}

/// The same hold without the snapshot
///
/// # Safety
/// `app` is NULL or the application.
pub unsafe extern "C" fn app_layout_hold(app: *mut AppData) {
    if !app.is_null() {
        (*events_get(app)).layout_held = true;
    }
}

/// The saved positions are applied: pane moves count again
///
/// # Safety
/// `app` is NULL or the application.
pub unsafe extern "C" fn app_layout_release(app: *mut AppData) {
    let ev = events_of(app);
    if !ev.is_null() {
        (*ev).layout_held = false;
    }
}

/// TRUE while held: pane moves come from the layout, not from the user
///
/// # Safety
/// `app` is NULL or the application.
pub unsafe extern "C" fn app_layout_held(app: *mut AppData) -> Gboolean {
    let ev = events_of(app);
    (!ev.is_null() && (*ev).layout_held) as Gboolean
}

// The C declares the handler argument as a plain function pointer
const _: () = assert!(std::mem::size_of::<Option<AppEventHandler>>() == std::mem::size_of::<*mut c_void>());
