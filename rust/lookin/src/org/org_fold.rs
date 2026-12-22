//! Folding state of the Org preview (org/org_fold.rs): headings folded
//! by hand and the global state (Shift+Tab), kept in AppData across
//! previews, freed at exit.
//!
//! The state is an OrgFold in the application's Ext.

use crate::preview::preview_state::preview_state_path;
use crate::core::app_events::app_emit;
use crate::core::app_types::{App, app_static, AppData};
use crate::core::file_types::is_org_file;
use crate::glib::Gboolean;
use std::collections::HashSet;
use std::ffi::c_int;
use std::cell::RefCell;
use crate::core::app_events::APP_EVENT_PREVIEW_STALE;

/// The state, in the application's Ext
#[derive(Default)]
struct OrgFold {
    lines: HashSet<c_int>, // file lines of the headings folded by hand
    global: c_int,         // 0 = all expanded, 1 = overview, 2 = contents
}

/// f on the state of app, made on first use
fn fold_with<R>(app: App, f: impl FnOnce(&mut OrgFold) -> R) -> R {
    app.ext.with_mut(f)
}

/// # Safety
/// `app` is the AppData.
unsafe fn refresh_org_preview(app: App) -> bool {
    if is_org_file(crate::glib::cstr(preview_state_path(app)).unwrap_or_default()) {
        app_emit(app.as_raw(), APP_EVENT_PREVIEW_STALE);
        return true;
    }
    false
}

/// Fold or unfold the heading on file_line; TRUE when the preview re-renders
///
/// # Safety
/// `app` is NULL or the AppData.
pub unsafe fn orgmode_toggle_heading_fold(app: *mut AppData, file_line: c_int) -> Gboolean {
    if app.is_null() {
        return 0;
    }
    let app = app_static(app);
    fold_with(app, |f| {
        if !f.lines.remove(&file_line) {
            f.lines.insert(file_line);
        }
    });
    refresh_org_preview(app) as Gboolean
}

/// Cycle global folding state (Show All -> Overview -> Contents -> Show All)
///
/// # Safety
/// `app` is NULL or the AppData.
pub unsafe fn orgmode_cycle_global_fold(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    fold_with(app, |f| {
        f.global = (f.global + 1) % 3;
        f.lines.clear();
    });
    refresh_org_preview(app);
}

/// A copy of the lines folded by hand (None if no state yet), for a worker
/// thread, and the global state: 0 all expanded, 1 overview, 2 contents
///
/// # Safety
/// `app` is NULL or the AppData.
pub unsafe fn org_fold_state(app: *mut AppData) -> (Option<HashSet<c_int>>, c_int) {
    let f = if app.is_null() { None } else { app_static(app).ext.get::<RefCell<OrgFold>>() };
    f.map_or((None, 0), |f| {
        let f = f.borrow();
        (Some(f.lines.clone()), f.global)
    })
}

/// # Safety
/// `app` is NULL or the AppData.
pub unsafe fn org_fold_free(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    drop(app_static(app).ext.take::<RefCell<OrgFold>>());
}
