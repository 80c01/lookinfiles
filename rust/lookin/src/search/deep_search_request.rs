//! A Deep Search asked by another tab (src/search/deep_search_request.h)

use crate::search::deep_search_tab::deep_search_tab_run_saved;
use crate::core::app_types::AppData;
use crate::search::deep_search_store::{saved_deep_search_clear, saved_deep_search_init, SavedDeepSearch};
use gtk4::glib::ffi as glib;
use std::ffi::{c_char, c_int};
use std::mem::MaybeUninit;

const DEEP_KIND_FILES: c_int = 1; // DeepKind of deep_query.h

/// DeepSearchRequest of app_types.h
#[repr(C)]
pub struct DeepSearchRequest {
    pub folder: *const c_char,
    pub extensions: *const c_char,
    pub min_size: *const c_char,
    pub max_size: *const c_char,
    pub after: *const c_char,
    pub before: *const c_char,
    pub exclude: *const c_char,
}

/// APP_EVENT_RUN_DEEP_SEARCH: fill the Deep Search tab with the request
/// (files only, hidden entries included) and start the search
#[no_mangle]
pub unsafe extern "C" fn deep_search_request_run(app: *mut AppData) {
    let r = if app.is_null() { std::ptr::null() } else { (*app).deep_search_request as *const DeepSearchRequest };
    if r.is_null() || (*r).folder.is_null() {
        return;
    }
    let r = &*r;
    let mut s = MaybeUninit::<SavedDeepSearch>::zeroed();
    saved_deep_search_init(s.as_mut_ptr());
    let s = s.assume_init_mut();
    s.folder = glib::g_strdup(r.folder);
    s.extensions = glib::g_strdup(r.extensions);
    s.min_size = glib::g_strdup(r.min_size);
    s.max_size = glib::g_strdup(r.max_size);
    s.after = glib::g_strdup(r.after);
    s.before = glib::g_strdup(r.before);
    s.exclude = glib::g_strdup(r.exclude);
    s.kind = DEEP_KIND_FILES;
    s.hidden = 1; // as the Disk Usage tab counts them
    deep_search_tab_run_saved(app, s);
    saved_deep_search_clear(s);
}
