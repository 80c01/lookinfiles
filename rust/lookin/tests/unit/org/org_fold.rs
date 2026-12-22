//! org_fold (rust/lookin/src/org/org_fold.rs): headings folded and unfolded
//! by hand, the global state cycling (0 -> 1 -> 2 -> 0, which clears the
//! lines folded by hand), the preview re-rendered only when it shows an Org
//! file, the state (a copy, left as it was by later changes), freeing, and
//! a NULL app.

use lookin::core::app_types::app_static;
use lookin::core::app_types::App;
use crate::support::{cstr, Suite};
use lookin::core::app_events::app_events_subscribe;

use lookin::core::app_types::AppData;
use lookin::org::org_fold::{org_fold_free, org_fold_state, orgmode_cycle_global_fold, orgmode_toggle_heading_fold};
use lookin::preview::preview_state::preview_state_set_file;
use std::cell::Cell;
use std::ffi::c_int;
use std::collections::HashSet;
use std::ptr::null_mut;
use lookin::core::app_events::APP_EVENT_PREVIEW_STALE;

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

fn on_stale(_app: App) {
    STALE.set(STALE.get() + 1);
}

fn new_app(path: Option<&str>) -> *mut AppData {
    // SAFETY: a new AppData (never freed)
    unsafe {
        let app = crate::support::app::app_new();
        app_events_subscribe(app_static(app), APP_EVENT_PREVIEW_STALE, Some(on_stale));
        if let Some(path) = path {
            let (p, x) = (cstr(path), cstr("x"));
            preview_state_set_file(app, p.as_ptr(), x.as_ptr());
        }
        STALE.set(0);
        app
    }
}

type Lines = Option<HashSet<c_int>>;

/// The lines folded by hand (None: no state) and the global state
fn state(app: *mut AppData) -> (Lines, c_int) {
    // SAFETY: NULL or an AppData of new_app()
    unsafe { org_fold_state(app) }
}

fn lines(app: *mut AppData) -> Lines {
    state(app).0
}

fn global(app: *mut AppData) -> c_int {
    state(app).1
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
    lines(app).is_some_and(|t| t.contains(&line))
}

fn toggle() {
    let app = new_app(Some("/tmp/notes.org"));
    assert!(lines(app).is_none());
    assert_eq!(global(app), 0);
    assert!(toggle_fold(app, 3));
    assert_eq!(stale(), 1);
    assert!(folded(app, 3));
    assert!(toggle_fold(app, 7));
    assert!(toggle_fold(app, 3));
    assert!(!folded(app, 3));
    assert!(folded(app, 7));
    assert_eq!(stale(), 3);
    assert_eq!(lines(app).unwrap().len(), 1);
    fold_free(app);
    assert!(lines(app).is_none());
}

fn not_org() {
    let mut app = new_app(Some("/tmp/readme.md"));
    assert!(!toggle_fold(app, 2));
    assert!(folded(app, 2));
    assert_eq!(stale(), 0);
    cycle_global(app);
    assert_eq!(stale(), 0);
    fold_free(app);
    app = new_app(None);
    assert!(!toggle_fold(app, 2));
    assert_eq!(stale(), 0);
    fold_free(app);
    app = new_app(Some("/tmp/NOTES.ORG"));
    assert!(toggle_fold(app, 2));
    assert_eq!(stale(), 1);
    fold_free(app);
}

fn cycle() {
    let app = new_app(Some("/tmp/notes.org"));
    toggle_fold(app, 5);
    cycle_global(app);
    assert_eq!(stale(), 2);
    assert!(!folded(app, 5));
    assert_eq!(global(app), 1);
    cycle_global(app);
    assert_eq!(global(app), 2);
    cycle_global(app);
    assert_eq!(global(app), 0);
    fold_free(app);
}

fn copy() {
    let app = new_app(Some("/tmp/notes.org"));
    let (none, global) = state(app);
    assert!(none.is_none());
    assert_eq!(global, 0);
    cycle_global(app);
    let (empty, global) = state(app);
    assert_eq!(empty.expect("a state").len(), 0);
    assert_eq!(global, 1);
    toggle_fold(app, 4);
    toggle_fold(app, -9);
    let copy = lines(app).expect("a state");
    assert_eq!(copy.len(), 2);
    assert!(copy.contains(&4));
    assert!(copy.contains(&-9));
    toggle_fold(app, 4);
    assert!(copy.contains(&4));
    assert!(!folded(app, 4));
    fold_free(app);
    let (none, global) = state(app);
    assert!(none.is_none());
    assert_eq!(global, 0);
    fold_free(app);
}

fn null_app() {
    assert!(!toggle_fold(null_mut(), 1));
    cycle_global(null_mut());
    let (none, global) = state(null_mut());
    assert!(none.is_none());
    assert_eq!(global, 0);
    fold_free(null_mut());
}
