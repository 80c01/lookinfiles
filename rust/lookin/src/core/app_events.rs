//! The application event bus (src/core/app_events.h): lower-level modules
//! tell the window chrome that something changed without depending on it.
//! Handlers run synchronously, in subscription order, before app_emit()
//! returns.

use super::app_types::AppData;
use crate::glib::{self, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

/// APP_EVENT_COUNT (rust/lookin/tests/unit/core/app_events.rs checks it against the C enum)
pub const APP_EVENT_COUNT: usize = 23;
/// APP_EVENT_CHROME_CHANGED
pub const APP_EVENT_CHROME_CHANGED: c_int = 0;
/// APP_EVENT_STATUS_CHANGED
pub const APP_EVENT_STATUS_CHANGED: c_int = 1;
/// APP_EVENT_LAYOUT_CHANGED
pub const APP_EVENT_LAYOUT_CHANGED: c_int = 3;
/// APP_EVENT_LAYOUT_REBUILT
pub const APP_EVENT_LAYOUT_REBUILT: c_int = 4;
/// APP_EVENT_FILES_CHANGED
pub const APP_EVENT_FILES_CHANGED: c_int = 5;
/// A panel asks for the focus to go to the next / previous panel
pub const APP_EVENT_FOCUS_NEXT_PANEL: c_int = 8;
pub const APP_EVENT_FOCUS_PREV_PANEL: c_int = 9;
/// A panel asks to close the focused editor tab
pub const APP_EVENT_CLOSE_TAB: c_int = 10;
/// APP_EVENT_QUIT
pub const APP_EVENT_QUIT: c_int = 20;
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
#[no_mangle]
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
#[no_mangle]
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
#[no_mangle]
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
#[no_mangle]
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

/// The current app_notice() message, NULL if none; undo and serial may be
/// NULL
///
/// # Safety
/// `app` is NULL or the application, `undo` and `serial` NULL or writable.
#[no_mangle]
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
#[no_mangle]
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
#[no_mangle]
pub unsafe extern "C" fn app_layout_hold(app: *mut AppData) {
    if !app.is_null() {
        (*events_get(app)).layout_held = true;
    }
}

/// The saved positions are applied: pane moves count again
///
/// # Safety
/// `app` is NULL or the application.
#[no_mangle]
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
#[no_mangle]
pub unsafe extern "C" fn app_layout_held(app: *mut AppData) -> Gboolean {
    let ev = events_of(app);
    (!ev.is_null() && (*ev).layout_held) as Gboolean
}

/// APP_EVENT_COUNT of the Rust, for rust/lookin/tests/unit/core/app_events.rs
#[no_mangle]
pub extern "C" fn app_events_rust_count() -> c_int {
    APP_EVENT_COUNT as c_int
}

// The C declares the handler argument as a plain function pointer
const _: () = assert!(std::mem::size_of::<Option<AppEventHandler>>() == std::mem::size_of::<*mut c_void>());
