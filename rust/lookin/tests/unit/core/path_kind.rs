//! path_kind: path kinds read in a worker thread and kept.

use crate::support::{cstr, wait_until, Suite};
use lookin::core::path_kind::{path_kind_check, path_kind_clear, path_kind_lookup};
use std::ffi::{c_char, c_int, c_void};

pub const SUITE: Suite = Suite {
    name: "path_kind",
    display: false,
    cases: &[("kinds", kinds), ("one_check_per_path", one_check_per_path)],
    ..Suite::BASE
};

// PathKind (src/core/path_kind.h)
const UNKNOWN: c_int = 0;
const DIR: c_int = 1;
const FILE: c_int = 2;
const MISSING: c_int = 3;

#[derive(Default)]
struct Result {
    calls: i32,
    old_kind: c_int,
    new_kind: c_int,
}

unsafe extern "C" fn on_done(_path: *const c_char, old_kind: c_int, new_kind: c_int, data: *mut c_void) {
    // SAFETY: data is the Result of the case, alive while it waits
    let r = unsafe { &mut *(data as *mut Result) };
    r.calls += 1;
    r.old_kind = old_kind;
    r.new_kind = new_kind;
}

fn check(path: *const c_char, r: &mut Result) -> bool {
    // SAFETY: path is NULL or a C string; r outlives the check (the case
    // waits for it)
    unsafe { path_kind_check(path, Some(on_done), (r as *mut Result).cast()) != 0 }
}

fn wait(r: &Result, calls: i32) {
    let r = r as *const Result;
    // SAFETY: r lives on the case's stack; on_done writes it from the main
    // loop, on this thread
    wait_until(|| unsafe { std::ptr::read_volatile(&(*r).calls) } >= calls);
}

fn lookup(path: *const c_char) -> c_int {
    // SAFETY: a C string
    unsafe { path_kind_lookup(path) }
}

fn kinds() {
    path_kind_clear();
    let dir = crate::support::tmp_dir("path_kind_XXXXXX");
    let file = dir.join("a.txt");
    std::fs::write(&file, "x").unwrap();
    let missing = dir.join("none");
    let (dir_c, file_c, missing_c) =
        (cstr(dir.to_str().unwrap()), cstr(file.to_str().unwrap()), cstr(missing.to_str().unwrap()));

    assert_eq!(lookup(dir_c.as_ptr()), UNKNOWN);
    let mut r = Result::default();
    assert!(check(dir_c.as_ptr(), &mut r));
    wait(&r, 1);
    assert_eq!(r.old_kind, UNKNOWN);
    assert_eq!(r.new_kind, DIR);
    assert_eq!(lookup(dir_c.as_ptr()), DIR);

    assert!(check(file_c.as_ptr(), &mut r));
    wait(&r, 2);
    assert_eq!(lookup(file_c.as_ptr()), FILE);

    assert!(check(missing_c.as_ptr(), &mut r));
    wait(&r, 3);
    assert_eq!(lookup(missing_c.as_ptr()), MISSING);

    // A kind that changes is reported with the previous one
    std::fs::remove_file(&file).unwrap();
    assert!(check(file_c.as_ptr(), &mut r));
    wait(&r, 4);
    assert_eq!(r.old_kind, FILE);
    assert_eq!(r.new_kind, MISSING);

    std::fs::remove_dir(&dir).unwrap();
}

fn one_check_per_path() {
    path_kind_clear();
    let mut r = Result::default();
    assert!(check(c"/".as_ptr(), &mut r));
    assert!(!check(c"/".as_ptr(), &mut r)); // still running
    wait(&r, 1);
    assert_eq!(lookup(c"/".as_ptr()), DIR);
    assert!(check(c"/".as_ptr(), &mut r)); // ended: may run again
    wait(&r, 2);
    assert_eq!(r.calls, 2);
    assert!(!check(c"".as_ptr(), &mut r));
    assert!(!check(std::ptr::null(), &mut r));
}
