//! A Deep Search asked by another tab (search/deep_search_request.rs)

use crate::core::app_types::App;
use crate::search::deep_search_tab::deep_search_tab_run_saved;
use crate::glib::{cstr, cstring};
use crate::search::deep_search_store::SavedDeepSearch;
use std::ffi::c_char;

use crate::search::deep_query::DEEP_KIND_FILES;

/// DeepSearchRequest of app_types.rs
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
pub fn deep_search_request_run(app: App) {
    // SAFETY: a request of C strings, alive while the event runs
    unsafe {
        let r = app.deep_search_request as *const DeepSearchRequest;
        if r.is_null() || (*r).folder.is_null() {
            return;
        }
        let r = &*r;
        let dup = |p: *const c_char| cstr(p).map(cstring);
        let s = SavedDeepSearch {
            folder: dup(r.folder),
            extensions: dup(r.extensions),
            min_size: dup(r.min_size),
            max_size: dup(r.max_size),
            after: dup(r.after),
            before: dup(r.before),
            exclude: dup(r.exclude),
            kind: DEEP_KIND_FILES,
            hidden: true, // as the Disk Usage tab counts them
            ..SavedDeepSearch::default()
        };
        deep_search_tab_run_saved(app.as_raw(), &s);
    }
}
