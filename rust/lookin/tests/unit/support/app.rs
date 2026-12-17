//! For the suites of feature modules that need an AppData: a zeroed one
//! (as the C tests' g_new0), GLib strings put in its fields, the notice
//! shown, the main loop spun for a while.

use super::{borrowed, cstr, iterate};
use lookin::core::app_events::{app_notice, app_notice_get};
use lookin::core::app_types::AppData;
use std::ffi::c_char;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

/// A zeroed AppData (`g_new0(AppData, 1)`), never freed
pub fn app_new() -> *mut AppData {
    // SAFETY: g_malloc0 of the size of AppData; every field is valid zeroed
    unsafe { glib::ffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData }
}

/// A g_malloc'd copy of s (`g_strdup`), for a field of a struct of C
pub fn gstr(s: &str) -> *mut c_char {
    let c = cstr(s);
    // SAFETY: a C string
    unsafe { glib::ffi::g_strdup(c.as_ptr()) }
}

/// Replace a string field (NULL or g_malloc'd) by a copy of value
pub fn set_str(field: &mut *mut c_char, value: Option<&str>) {
    // SAFETY: the field holds NULL or a g_malloc'd string
    unsafe { glib::ffi::g_free((*field).cast()) };
    *field = value.map_or(null_mut(), gstr);
}

/// The notice shown (`app_notice_get(app, NULL, NULL)`)
pub fn notice(app: *mut AppData) -> Option<String> {
    // SAFETY: a live AppData; the notice is kept by app_events
    unsafe { borrowed(app_notice_get(app, null_mut(), null_mut())).map(str::to_string) }
}

/// No notice (`app_notice(app, NULL, FALSE)`)
pub fn notice_clear(app: *mut AppData) {
    // SAFETY: a live AppData
    unsafe { app_notice(app, null(), 0) };
}

/// Spin the main loop for ms milliseconds
pub fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}
