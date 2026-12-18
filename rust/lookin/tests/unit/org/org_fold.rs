//! org_fold (rust/lookin/src/org/org_fold.rs): headings folded and unfolded
//! by hand, the global state cycling (0 -> 1 -> 2 -> 0, which clears the
//! lines folded by hand), the preview re-rendered only when it shows an Org
//! file, the state and its copy (a new table), freeing, and a NULL app.

use crate::support::{cstr, Suite};
use glib::ffi::{g_free, g_hash_table_contains, g_hash_table_size, g_hash_table_unref, g_malloc0, GHashTable};
use lookin::core::app_events::app_events_subscribe;

/// AppEventType (src/core/app_events.h)
const APP_EVENT_PREVIEW_STALE: std::ffi::c_int = 6;
use lookin::core::app_types::AppData;
use lookin::org::org_fold::{org_fold_free, org_fold_state, org_fold_state_copy, orgmode_cycle_global_fold, orgmode_toggle_heading_fold};
use lookin::preview::preview_state::preview_state_set_file;
use std::cell::Cell;
use std::ffi::c_int;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "org_fold",
    display: false,
    cases: &[("toggle", toggle), ("not_org", not_org), ("cycle", cycle), ("copy", copy), ("null_app", null_app)],
    ..Suite::BASE
};

thread_local! {
    static STALE: Cell<c_int> = const { Cell::new(0) };
}

fn stale() -> c_int {
    STALE.get()
}

unsafe extern "C" fn on_stale(_app: *mut AppData) {
    STALE.set(STALE.get() + 1);
}

fn new_app(path: Option<&str>) -> *mut AppData {
    // SAFETY: a zeroed AppData as g_new0() gives, freed by free_app()
    unsafe {
        let app = g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, Some(on_stale));
        if let Some(path) = path {
            let (p, x) = (cstr(path), cstr("x"));
            preview_state_set_file(app, p.as_ptr(), x.as_ptr());
        }
        STALE.set(0);
        app
    }
}

/// g_free(app) of the C
fn free_app(app: *mut AppData) {
    // SAFETY: an AppData of new_app(), freed once
    unsafe { g_free(app.cast()) };
}

fn contains(t: *mut GHashTable, line: c_int) -> bool {
    // SAFETY: a live table; GINT_TO_POINTER(line) as the key
    unsafe { g_hash_table_contains(t.cast(), line as isize as *const _) != 0 }
}

fn size(t: *mut GHashTable) -> u32 {
    // SAFETY: a live table
    unsafe { g_hash_table_size(t.cast()) }
}

fn state(app: *mut AppData, global: Option<&mut c_int>) -> *mut GHashTable {
    // SAFETY: NULL or an AppData of new_app(); global NULL or ours
    unsafe { org_fold_state(app, global.map_or(null_mut(), |g| g as *mut c_int)).cast() }
}

fn state_copy(app: *mut AppData, global: &mut c_int) -> *mut GHashTable {
    // SAFETY: NULL or an AppData of new_app(); global ours
    unsafe { org_fold_state_copy(app, global).cast() }
}

fn toggle_fold(app: *mut AppData, line: c_int) -> bool {
    // SAFETY: NULL or an AppData of new_app()
    unsafe { orgmode_toggle_heading_fold(app, line) != 0 }
}

fn cycle_global(app: *mut AppData) {
    // SAFETY: NULL or an AppData of new_app()
    unsafe { orgmode_cycle_global_fold(app) };
}

fn fold_free(app: *mut AppData) {
    // SAFETY: NULL or an AppData of new_app()
    unsafe { org_fold_free(app) };
}

fn folded(app: *mut AppData, line: c_int) -> bool {
    let t = state(app, None);
    !t.is_null() && contains(t, line)
}

fn toggle() {
    let app = new_app(Some("/tmp/notes.org"));
    let mut global = -1;
    assert!(state(app, Some(&mut global)).is_null());
    assert_eq!(global, 0);
    assert!(toggle_fold(app, 3));
    assert_eq!(stale(), 1);
    assert!(folded(app, 3));
    assert!(toggle_fold(app, 7));
    assert!(toggle_fold(app, 3));
    assert!(!folded(app, 3));
    assert!(folded(app, 7));
    assert_eq!(stale(), 3);
    assert_eq!(size(state(app, None)), 1);
    fold_free(app);
    assert!(state(app, None).is_null());
    free_app(app);
}

fn not_org() {
    let mut app = new_app(Some("/tmp/readme.md"));
    assert!(!toggle_fold(app, 2));
    assert!(folded(app, 2));
    assert_eq!(stale(), 0);
    cycle_global(app);
    assert_eq!(stale(), 0);
    fold_free(app);
    free_app(app);
    app = new_app(None);
    assert!(!toggle_fold(app, 2));
    assert_eq!(stale(), 0);
    fold_free(app);
    free_app(app);
    app = new_app(Some("/tmp/NOTES.ORG"));
    assert!(toggle_fold(app, 2));
    assert_eq!(stale(), 1);
    fold_free(app);
    free_app(app);
}

fn cycle() {
    let app = new_app(Some("/tmp/notes.org"));
    let mut global = -1;
    toggle_fold(app, 5);
    cycle_global(app);
    assert_eq!(stale(), 2);
    assert!(!folded(app, 5));
    state(app, Some(&mut global));
    assert_eq!(global, 1);
    cycle_global(app);
    state(app, Some(&mut global));
    assert_eq!(global, 2);
    cycle_global(app);
    state(app, Some(&mut global));
    assert_eq!(global, 0);
    fold_free(app);
    free_app(app);
}

fn copy() {
    let app = new_app(Some("/tmp/notes.org"));
    let mut global = -1;
    assert!(state_copy(app, &mut global).is_null());
    assert_eq!(global, 0);
    cycle_global(app);
    let empty = state_copy(app, &mut global);
    assert!(!empty.is_null());
    assert_eq!(size(empty), 0);
    // SAFETY: the copy is ours
    unsafe { g_hash_table_unref(empty) };
    assert_eq!(global, 1);
    toggle_fold(app, 4);
    toggle_fold(app, -9);
    let copy = state_copy(app, &mut global);
    assert!(!copy.is_null());
    assert!(copy != state(app, None));
    assert_eq!(size(copy), 2);
    assert!(contains(copy, 4));
    assert!(contains(copy, -9));
    toggle_fold(app, 4);
    assert!(contains(copy, 4));
    // SAFETY: the copy is ours
    unsafe { g_hash_table_unref(copy) };
    fold_free(app);
    assert!(state_copy(app, &mut global).is_null());
    assert_eq!(global, 0);
    fold_free(app);
    free_app(app);
}

fn null_app() {
    let mut global = -1;
    assert!(!toggle_fold(null_mut(), 1));
    cycle_global(null_mut());
    assert!(state(null_mut(), Some(&mut global)).is_null());
    assert_eq!(global, 0);
    global = -1;
    assert!(state_copy(null_mut(), &mut global).is_null());
    assert_eq!(global, 0);
    fold_free(null_mut());
}
