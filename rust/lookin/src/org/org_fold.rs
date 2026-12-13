//! Folding state of the Org preview (src/org/org_fold.h): headings folded
//! by hand and the global state (Shift+Tab), kept in AppData across
//! previews, freed at exit.
//!
//! The state is the C's struct OrgFold, allocated with g_new0() and kept
//! behind app->org_fold.

use crate::preview::preview_state::preview_state_path;
use crate::core::app_events::app_emit;
use crate::core::app_types::AppData;
use crate::core::file_types::is_org_file;
use crate::glib::Gboolean;
use gtk4::glib::ffi as glib;
use std::ffi::{c_int, c_void};
use std::ptr::null_mut;

/// APP_EVENT_PREVIEW_STALE (app_events.h)
const APP_EVENT_PREVIEW_STALE: c_int = 6;

/// struct OrgFold (private to this module)
#[repr(C)]
struct OrgFold {
    lines: *mut glib::GHashTable, // headings folded by hand: GINT_TO_POINTER(file_line)
    global: c_int,                // 0 = all expanded, 1 = overview, 2 = contents
}

unsafe fn fold_get(app: *mut AppData) -> *mut OrgFold {
    if (*app).org_fold.is_null() {
        let f = glib::g_malloc0(std::mem::size_of::<OrgFold>()) as *mut OrgFold;
        (*f).lines = glib::g_hash_table_new(Some(glib::g_direct_hash), Some(glib::g_direct_equal));
        (*app).org_fold = f.cast();
    }
    (*app).org_fold.cast()
}

unsafe fn refresh_org_preview(app: *mut AppData) -> bool {
    let path = preview_state_path(app);
    if !path.is_null() && is_org_file(path) != 0 {
        app_emit(app, APP_EVENT_PREVIEW_STALE);
        return true;
    }
    false
}

fn key(file_line: c_int) -> *mut c_void {
    file_line as isize as *mut c_void // GINT_TO_POINTER
}

/// Fold or unfold the heading on file_line; TRUE when the preview re-renders
///
/// # Safety
/// `app` is NULL or the AppData.
#[no_mangle]
pub unsafe extern "C" fn orgmode_toggle_heading_fold(app: *mut AppData, file_line: c_int) -> Gboolean {
    if app.is_null() {
        return 0;
    }
    let lines = (*fold_get(app)).lines;
    if glib::g_hash_table_remove(lines, key(file_line)) == 0 {
        glib::g_hash_table_add(lines, key(file_line));
    }
    refresh_org_preview(app) as Gboolean
}

/// Cycle global folding state (Show All -> Overview -> Contents -> Show All)
///
/// # Safety
/// `app` is NULL or the AppData.
#[no_mangle]
pub unsafe extern "C" fn orgmode_cycle_global_fold(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let f = fold_get(app);
    (*f).global = ((*f).global + 1) % 3;
    glib::g_hash_table_remove_all((*f).lines);
    refresh_org_preview(app);
}

/// Lines folded by hand (set of GINT_TO_POINTER(file_line)), NULL if none;
/// *global gets 0 all expanded, 1 overview, 2 contents
///
/// # Safety
/// `app` is NULL or the AppData; `global` NULL or an int to fill.
#[no_mangle]
pub unsafe extern "C" fn org_fold_state(app: *mut AppData, global: *mut c_int) -> *mut glib::GHashTable {
    let f: *mut OrgFold = if app.is_null() { null_mut() } else { (*app).org_fold.cast() };
    if !global.is_null() {
        *global = if f.is_null() { 0 } else { (*f).global };
    }
    if f.is_null() {
        null_mut()
    } else {
        (*f).lines
    }
}

/// # Safety
/// `app` is NULL or the AppData.
#[no_mangle]
pub unsafe extern "C" fn org_fold_free(app: *mut AppData) {
    if app.is_null() || (*app).org_fold.is_null() {
        return;
    }
    let f: *mut OrgFold = (*app).org_fold.cast();
    glib::g_hash_table_destroy((*f).lines);
    glib::g_free(f.cast());
    (*app).org_fold = null_mut();
}

/// A copy of the lines folded by hand (free with g_hash_table_unref()),
/// NULL if none, for a worker thread; global as org_fold_state()
///
/// # Safety
/// `app` is NULL or the AppData; `global` NULL or an int to fill.
#[no_mangle]
pub unsafe extern "C" fn org_fold_state_copy(app: *mut AppData, global: *mut c_int) -> *mut glib::GHashTable {
    let folded = org_fold_state(app, global);
    if folded.is_null() {
        return null_mut();
    }
    let copy = glib::g_hash_table_new(Some(glib::g_direct_hash), Some(glib::g_direct_equal));
    let mut it = std::mem::zeroed::<glib::GHashTableIter>();
    let mut k: glib::gpointer = null_mut();
    glib::g_hash_table_iter_init(&mut it, folded);
    while glib::g_hash_table_iter_next(&mut it, &mut k, null_mut()) != 0 {
        glib::g_hash_table_add(copy, k);
    }
    copy
}
