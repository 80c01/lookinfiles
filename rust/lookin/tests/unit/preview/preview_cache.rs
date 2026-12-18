//! preview_cache: bounded most-recently-used cache of previews, with file
//! stamps.

use crate::support::Suite;
use lookin::preview::preview_cache::{stamp_of as file_stamp_of, FileStamp, PreviewCache};
use std::cell::Cell;

pub const SUITE: Suite = Suite {
    name: "preview_cache",
    display: false,
    cases: &[
        ("lookup_and_replace", lookup_and_replace),
        ("evicts_least_recently_used", evicts_least_recently_used),
        ("size_budget", size_budget),
        ("file_stamp", file_stamp),
    ],
    ..Suite::BASE
};

thread_local! {
    static FREED: Cell<i32> = const { Cell::new(0) };
}

/// A value counting its drops
struct Value(String);

impl Drop for Value {
    fn drop(&mut self) {
        FREED.set(FREED.get() + 1);
    }
}

type Cache = PreviewCache<Value>;

fn stamp_of(size: i64) -> FileStamp {
    FileStamp { size, mtime_ns: size * 10, inode: 1 }
}

fn insert(cache: &mut Cache, key: &str, s: &FileStamp, value: &str, bytes: usize) {
    cache.insert(key.as_bytes(), *s, Value(value.to_owned()), bytes);
}

fn lookup(cache: &mut Cache, key: &str, stamp: Option<&mut FileStamp>) -> Option<String> {
    let (v, st) = cache.lookup(key.as_bytes())?;
    if let Some(stamp) = stamp {
        *stamp = st;
    }
    Some(v.0.clone())
}

fn equal(a: &FileStamp, b: &FileStamp) -> bool {
    a == b
}

fn count(cache: &Cache) -> usize {
    cache.count()
}

fn bytes(cache: &Cache) -> usize {
    cache.bytes()
}

fn free(cache: Cache) {
    drop(cache);
}

fn lookup_and_replace() {
    FREED.set(0);
    let mut owned = Cache::new(4, 1000);
    let cache = &mut owned;
    let s1 = stamp_of(1);
    insert(cache, "a", &s1, "A", 10);
    let mut got = FileStamp { size: 0, mtime_ns: 0, inode: 0 };
    assert_eq!(lookup(cache, "a", Some(&mut got)), Some("A".into()));
    assert!(equal(&got, &s1));
    assert_eq!(lookup(cache, "b", None), None);

    let s2 = stamp_of(2);
    insert(cache, "a", &s2, "A2", 20);
    assert_eq!(FREED.get(), 1);
    assert_eq!(lookup(cache, "a", Some(&mut got)), Some("A2".into()));
    assert!(equal(&got, &s2));
    assert_eq!(count(cache), 1);
    assert_eq!(bytes(cache), 20);

    cache.remove(b"a");
    assert_eq!(FREED.get(), 2);
    assert_eq!(count(cache), 0);
    assert_eq!(bytes(cache), 0);
    free(owned);
}

/// Over the entry count, the least recently used goes (a lookup counts as a
/// use)
fn evicts_least_recently_used() {
    FREED.set(0);
    let mut owned = Cache::new(2, 1000);
    let cache = &mut owned;
    let s = stamp_of(1);
    insert(cache, "a", &s, "A", 1);
    insert(cache, "b", &s, "B", 1);
    assert!(lookup(cache, "a", None).is_some());
    insert(cache, "c", &s, "C", 1);
    assert_eq!(FREED.get(), 1);
    assert!(lookup(cache, "b", None).is_none());
    assert!(lookup(cache, "a", None).is_some());
    assert!(lookup(cache, "c", None).is_some());
    free(owned);
    assert_eq!(FREED.get(), 3);
}

/// Over the size budget, old entries go; a value larger than the budget is
/// not kept
fn size_budget() {
    FREED.set(0);
    let mut owned = Cache::new(10, 100);
    let cache = &mut owned;
    let s = stamp_of(1);
    insert(cache, "a", &s, "A", 60);
    insert(cache, "b", &s, "B", 30);
    insert(cache, "c", &s, "C", 30);
    assert!(lookup(cache, "a", None).is_none());
    assert_eq!(bytes(cache), 60);
    insert(cache, "big", &s, "X", 101);
    assert!(lookup(cache, "big", None).is_none());
    assert_eq!(count(cache), 2);
    assert_eq!(FREED.get(), 2);
    free(owned);
}

fn read(path: &std::path::Path, stamp: &mut FileStamp) -> bool {
    match file_stamp_of(path.to_str().unwrap().as_bytes()) {
        Some(s) => {
            *stamp = s;
            true
        }
        None => false,
    }
}

/// A rewrite changes the stamp; a missing file has none
fn file_stamp() {
    let dir = crate::support::tmp_dir("preview-cache-XXXXXX");
    let path = dir.join("f.txt");
    std::fs::write(&path, "one").unwrap();
    let (mut a, mut b) = (stamp_of(0), stamp_of(0));
    assert!(read(&path, &mut a));
    assert_eq!(a.size, 3);
    assert!(read(&path, &mut b));
    assert!(equal(&a, &b));
    std::fs::write(&path, "three").unwrap();
    assert!(read(&path, &mut b));
    assert!(!equal(&a, &b));
    std::fs::remove_file(&path).unwrap();
    assert!(!read(&path, &mut b));
    std::fs::remove_dir(&dir).unwrap();
}
