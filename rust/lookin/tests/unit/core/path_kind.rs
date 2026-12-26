//! path_kind: path kinds read in a worker thread and kept.

use crate::support::{wait_until, Suite};
use lookin::core::path_kind::PathKind;
use lookin::core::path_kind::{path_kind_check, path_kind_clear, path_kind_lookup};
use std::cell::Cell;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "path_kind",
    display: false,
    cases: &[("kinds", kinds), ("one_check_per_path", one_check_per_path)],
    ..Suite::BASE
};

/// The calls of the checks and the kinds of the last one
struct Result {
    calls: Cell<i32>,
    old_kind: Cell<PathKind>,
    new_kind: Cell<PathKind>,
}

impl Default for Result {
    fn default() -> Self {
        Result { calls: Cell::new(0), old_kind: Cell::new(PathKind::Unknown), new_kind: Cell::new(PathKind::Unknown) }
    }
}

fn check(path: &str, r: &Rc<Result>) -> bool {
    let r = r.clone();
    path_kind_check(path.as_bytes(), move |_path, old_kind, new_kind| {
        r.calls.set(r.calls.get() + 1);
        r.old_kind.set(old_kind);
        r.new_kind.set(new_kind);
    })
}

fn wait(r: &Result, calls: i32) {
    wait_until(|| r.calls.get() >= calls);
}

fn lookup(path: &str) -> PathKind {
    path_kind_lookup(path.as_bytes())
}

fn kinds() {
    path_kind_clear();
    let dir = crate::support::tmp_dir("path_kind_XXXXXX");
    let file = dir.join("a.txt");
    std::fs::write(&file, "x").unwrap();
    let missing = dir.join("none");
    let (dir_c, file_c, missing_c) = (dir.to_str().unwrap(), file.to_str().unwrap(), missing.to_str().unwrap());

    assert_eq!(lookup(dir_c), PathKind::Unknown);
    let r = Rc::new(Result::default());
    assert!(check(dir_c, &r));
    wait(&r, 1);
    assert_eq!(r.old_kind.get(), PathKind::Unknown);
    assert_eq!(r.new_kind.get(), PathKind::Dir);
    assert_eq!(lookup(dir_c), PathKind::Dir);

    assert!(check(file_c, &r));
    wait(&r, 2);
    assert_eq!(lookup(file_c), PathKind::File);

    assert!(check(missing_c, &r));
    wait(&r, 3);
    assert_eq!(lookup(missing_c), PathKind::Missing);

    // A kind that changes is reported with the previous one
    std::fs::remove_file(&file).unwrap();
    assert!(check(file_c, &r));
    wait(&r, 4);
    assert_eq!(r.old_kind.get(), PathKind::File);
    assert_eq!(r.new_kind.get(), PathKind::Missing);

    std::fs::remove_dir(&dir).unwrap();
}

fn one_check_per_path() {
    path_kind_clear();
    let r = Rc::new(Result::default());
    assert!(check("/", &r));
    assert!(!check("/", &r)); // still running
    wait(&r, 1);
    assert_eq!(lookup("/"), PathKind::Dir);
    assert!(check("/", &r)); // ended: may run again
    wait(&r, 2);
    assert_eq!(r.calls.get(), 2);
    assert!(!check("", &r));
}
