//! preview_cache: bounded most-recently-used cache of previews, with file
//! stamps.

use crate::support::{borrowed, cstr, Suite};
use lookin::preview::preview_cache::{
    file_stamp_equal, file_stamp_read, preview_cache_bytes, preview_cache_count, preview_cache_free, preview_cache_insert,
    preview_cache_lookup, preview_cache_new, preview_cache_remove, FileStamp, PreviewCache,
};
use std::cell::Cell;
use std::ffi::{c_char, c_void};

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

unsafe extern "C" fn count_free(value: *mut c_void) {
    FREED.set(FREED.get() + 1);
    // SAFETY: a value of g_strdup()
    unsafe { glib::ffi::g_free(value) };
}

fn stamp_of(size: i64) -> FileStamp {
    FileStamp { size, mtime_ns: size * 10, inode: 1 }
}

fn insert(cache: *mut PreviewCache, key: &str, s: &FileStamp, value: &str, bytes: usize) {
    let (k, v) = (cstr(key), cstr(value));
    // SAFETY: a live cache; the value is a g_strdup'd string the cache owns
    unsafe { preview_cache_insert(cache, k.as_ptr(), s, glib::ffi::g_strdup(v.as_ptr()).cast(), bytes) };
}

fn lookup(cache: *mut PreviewCache, key: &str, stamp: Option<&mut FileStamp>) -> Option<&'static str> {
    let k = cstr(key);
    // SAFETY: a live cache; its values are C strings, alive while compared
    unsafe {
        let v = preview_cache_lookup(cache, k.as_ptr(), stamp.map_or(std::ptr::null_mut(), |s| s as *mut FileStamp));
        borrowed(v as *const c_char)
    }
}

fn equal(a: &FileStamp, b: &FileStamp) -> bool {
    // SAFETY: two stamps
    unsafe { file_stamp_equal(a, b) != 0 }
}

fn count(cache: *mut PreviewCache) -> u32 {
    // SAFETY: a live cache
    unsafe { preview_cache_count(cache) }
}

fn bytes(cache: *mut PreviewCache) -> usize {
    // SAFETY: a live cache
    unsafe { preview_cache_bytes(cache) }
}

fn free(cache: *mut PreviewCache) {
    // SAFETY: a cache of preview_cache_new()
    unsafe { preview_cache_free(cache) };
}

fn lookup_and_replace() {
    FREED.set(0);
    let cache = preview_cache_new(4, 1000, Some(count_free));
    let s1 = stamp_of(1);
    insert(cache, "a", &s1, "A", 10);
    let mut got = FileStamp { size: 0, mtime_ns: 0, inode: 0 };
    assert_eq!(lookup(cache, "a", Some(&mut got)), Some("A"));
    assert!(equal(&got, &s1));
    assert_eq!(lookup(cache, "b", None), None);

    let s2 = stamp_of(2);
    insert(cache, "a", &s2, "A2", 20);
    assert_eq!(FREED.get(), 1);
    assert_eq!(lookup(cache, "a", Some(&mut got)), Some("A2"));
    assert!(equal(&got, &s2));
    assert_eq!(count(cache), 1);
    assert_eq!(bytes(cache), 20);

    // SAFETY: a live cache, a C key
    unsafe { preview_cache_remove(cache, c"a".as_ptr()) };
    assert_eq!(FREED.get(), 2);
    assert_eq!(count(cache), 0);
    assert_eq!(bytes(cache), 0);
    free(cache);
}

/// Over the entry count, the least recently used goes (a lookup counts as a
/// use)
fn evicts_least_recently_used() {
    FREED.set(0);
    let cache = preview_cache_new(2, 1000, Some(count_free));
    let s = stamp_of(1);
    insert(cache, "a", &s, "A", 1);
    insert(cache, "b", &s, "B", 1);
    assert!(lookup(cache, "a", None).is_some());
    insert(cache, "c", &s, "C", 1);
    assert_eq!(FREED.get(), 1);
    assert!(lookup(cache, "b", None).is_none());
    assert!(lookup(cache, "a", None).is_some());
    assert!(lookup(cache, "c", None).is_some());
    free(cache);
    assert_eq!(FREED.get(), 3);
}

/// Over the size budget, old entries go; a value larger than the budget is
/// not kept
fn size_budget() {
    FREED.set(0);
    let cache = preview_cache_new(10, 100, Some(count_free));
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
    free(cache);
}

fn read(path: &std::path::Path, stamp: &mut FileStamp) -> bool {
    let p = cstr(path.to_str().unwrap());
    // SAFETY: a C path and a stamp to fill
    unsafe { file_stamp_read(p.as_ptr(), stamp) != 0 }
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
