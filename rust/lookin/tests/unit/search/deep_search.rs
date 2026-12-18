//! deep_search: a deep search below a folder.

use crate::support::{borrowed, cstr, Suite};
use lookin::glib::ptr_array_items;
use lookin::search::deep_query::{deep_query_clear, deep_query_init, DeepQuery};
use lookin::search::deep_search::*;
use std::ffi::{c_char, c_int, c_void};
use std::mem::MaybeUninit;
use std::path::Path;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "deep_search",
    display: false,
    cases: &[
        ("all", all),
        ("criteria", criteria),
        ("content", content),
        ("links_and_errors", links_and_errors),
        ("cancel", cancel),
    ],
    ..Suite::BASE
};

// DeepSearchState (src/search/deep_search.h)
const DEEP_SEARCH_DONE: c_int = 1;
const DEEP_SEARCH_STOPPED: c_int = 2;
const DEEP_SEARCH_NO_FOLDER: c_int = 4;
/// DEEP_KIND_FOLDERS (src/search/deep_query.h)
const DEEP_KIND_FOLDERS: c_int = 2;

fn write_file(root: &str, rel: &str, text: &[u8]) {
    let path = Path::new(root).join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
}

fn set_mtime(root: &str, rel: &str, when: i64) {
    let p = cstr(Path::new(root).join(rel).to_str().unwrap());
    // SAFETY: a GFile and a GFileInfo, unreferenced at the end
    unsafe {
        let f = gio::ffi::g_file_new_for_path(p.as_ptr());
        let info = gio::ffi::g_file_info_new();
        gio::ffi::g_file_info_set_attribute_uint64(info, c"time::modified".as_ptr(), when as u64);
        assert!(gio::ffi::g_file_set_attributes_from_info(f, info, gio::ffi::G_FILE_QUERY_INFO_NOFOLLOW_SYMLINKS, null_mut(), null_mut()) != 0);
        glib::gobject_ffi::g_object_unref(info.cast());
        glib::gobject_ffi::g_object_unref(f.cast());
    }
}

//  root/
//    a.c          "int needle;"
//    b.txt        "nothing"
//    .hidden.c    "needle"
//    src/
//      main.c     "needle\nneedle"
//      deep/x.c   "no"
//    node_modules/m.c "needle"
//    big.bin      NUL bytes then needle
fn make_tree() -> String {
    let root = crate::support::tmp_dir("deep-search-XXXXXX").to_str().unwrap().to_owned();
    write_file(&root, "a.c", b"int needle;\n");
    write_file(&root, "b.txt", b"nothing\n");
    write_file(&root, ".hidden.c", b"needle\n");
    write_file(&root, "src/main.c", b"needle\nneedle\n");
    write_file(&root, "src/deep/x.c", b"no\n");
    write_file(&root, "node_modules/m.c", b"needle\n");
    write_file(&root, "big.bin", b"\0\0needle");
    root
}

/// The tree removed, links not followed
fn remove_tree(path: &str) {
    let _ = std::fs::remove_dir_all(path);
}

fn new_query() -> DeepQuery {
    let mut q = MaybeUninit::<DeepQuery>::uninit();
    // SAFETY: deep_query_init() fills every field
    unsafe {
        deep_query_init(q.as_mut_ptr());
        q.assume_init()
    }
}

fn clear(q: &mut DeepQuery) {
    // SAFETY: an initialized query
    unsafe { deep_query_clear(q) };
}

fn dup(s: &str) -> *mut c_char {
    let c = cstr(s);
    // SAFETY: a g_malloc'd copy, freed by deep_query_clear()
    unsafe { glib::ffi::g_strdup(c.as_ptr()) }
}

fn new_search(root: &str, q: &DeepQuery) -> *mut DeepSearch {
    let r = cstr(root);
    // SAFETY: a C string and a query
    unsafe { deep_search_new(r.as_ptr(), q) }
}

fn zero_progress() -> DeepSearchProgress {
    // SAFETY: plain data, all zero valid
    unsafe { std::mem::zeroed() }
}

fn hits_of(hits: *mut lookin::glib::GPtrArray) -> Vec<&'static DeepHit> {
    // SAFETY: a GPtrArray of DeepHit, read while it lives
    unsafe { ptr_array_items::<DeepHit>(hits).iter().map(|&h| &*h).collect() }
}

fn s(p: *const c_char) -> &'static str {
    // SAFETY: a C string alive while compared
    unsafe { borrowed(p) }.unwrap()
}

/// The entries found, relative and in order, joined by spaces ("src/" for a folder)
fn run(root: &str, q: &DeepQuery, progress: Option<&mut DeepSearchProgress>) -> String {
    let sr = new_search(root, q);
    assert!(!sr.is_null());
    // SAFETY: a live search; the hits are unreferenced after use
    unsafe {
        deep_search_run(sr, null_mut());
        let hits = deep_search_take(sr, progress.map_or(null_mut(), |p| p as *mut _));
        let mut out = Vec::new();
        if !hits.is_null() {
            for h in hits_of(hits) {
                out.push(format!("{}{}", &s(h.path)[root.len() + 1..], if h.is_dir != 0 { "/" } else { "" }));
            }
            glib::ffi::g_ptr_array_unref(hits.cast());
        }
        assert!(deep_search_take(sr, null_mut()).is_null()); // taken
        deep_search_free(sr);
        out.join(" ")
    }
}

fn progress_clear(p: &mut DeepSearchProgress) {
    // SAFETY: a filled progress
    unsafe { deep_search_progress_clear(p) };
}

fn all() {
    let root = make_tree();
    let mut q = new_query();
    let mut p = zero_progress();
    let got = run(&root, &q, Some(&mut p));
    // Each folder's entries in name order, then what is below them
    assert_eq!(got, "a.c b.txt big.bin node_modules/ src/ node_modules/m.c src/deep/ src/main.c src/deep/x.c");
    assert_eq!(p.state, DEEP_SEARCH_DONE);
    assert_eq!(p.found, 9);
    assert_eq!(p.dirs, 4);
    assert!(p.current.is_null());
    progress_clear(&mut p);
    // Hidden names too
    q.hidden = 1;
    let got = run(&root, &q, None);
    assert!(got.starts_with(".hidden.c a.c"));
    clear(&mut q);
    remove_tree(&root);
}

fn criteria() {
    let root = make_tree();
    let mut q = new_query();
    q.extensions = dup("c");
    q.exclude = dup("node_modules");
    assert_eq!(run(&root, &q, None), "a.c src/main.c src/deep/x.c");
    // Depth 1: the entries of the folder only; 2: one level below
    q.max_depth = 1;
    assert_eq!(run(&root, &q, None), "a.c");
    q.max_depth = 2;
    assert_eq!(run(&root, &q, None), "a.c src/main.c");
    q.max_depth = 0;
    // Folders only
    clear(&mut q);
    q.kind = DEEP_KIND_FOLDERS;
    assert_eq!(run(&root, &q, None), "node_modules/ src/ src/deep/");
    clear(&mut q);
    // Dates
    set_mtime(&root, "b.txt", 1000000000);
    q.before = 1000000001;
    assert_eq!(run(&root, &q, None), "b.txt");
    clear(&mut q);
    remove_tree(&root);
}

fn content() {
    let root = make_tree();
    let mut q = new_query();
    q.content = dup("NEEDLE");
    let mut p = zero_progress();
    let sr = new_search(&root, &q);
    // SAFETY: a live search
    let hits = unsafe {
        deep_search_run(sr, null_mut());
        deep_search_take(sr, &mut p)
    };
    assert!(!hits.is_null());
    let list = hits_of(hits);
    assert_eq!(list.len(), 3); // a.c, node_modules/m.c, src/main.c: not the binary file
    let a = list[0];
    assert!(s(a.path).ends_with("/a.c"));
    assert_eq!(a.matches, 1);
    assert_eq!(a.line, 0);
    assert_eq!(a.column, 4);
    assert_eq!(s(a.text), "int needle;");
    let m = list[2];
    assert!(s(m.path).ends_with("/src/main.c"));
    assert_eq!(m.matches, 2);
    assert_eq!(p.binary, 1);
    assert_eq!(p.searched, 5); // the other files
    assert_eq!(p.found, 3);
    assert!(p.bytes > 0);
    progress_clear(&mut p);
    // SAFETY: the hits taken and the search made above
    unsafe {
        glib::ffi::g_ptr_array_unref(hits.cast());
        deep_search_free(sr);
    }
    // Match the case
    q.content_opts.match_case = 1;
    assert_eq!(run(&root, &q, None), "");
    clear(&mut q);
    remove_tree(&root);
}

fn links_and_errors() {
    let root = make_tree();
    let mut q = new_query();
    q.name = dup("loop");
    #[cfg(unix)]
    {
        // A link to a folder above: an entry, never entered
        let link = Path::new(&root).join("src").join("loop");
        assert!(std::os::unix::fs::symlink(&root, &link).is_ok());
        assert_eq!(run(&root, &q, None), "src/loop");
        let _ = std::fs::remove_file(&link);
    }
    clear(&mut q);
    // A folder that is not there
    let missing = Path::new(&root).join("missing").to_str().unwrap().to_owned();
    let sr = new_search(&missing, &q);
    let mut p = zero_progress();
    // SAFETY: a live search, freed at the end
    unsafe {
        deep_search_run(sr, null_mut());
        assert!(deep_search_take(sr, &mut p).is_null());
    }
    assert_eq!(p.state, DEEP_SEARCH_NO_FOLDER);
    progress_clear(&mut p);
    // SAFETY: as above
    unsafe { deep_search_free(sr) };
    // A query that cannot run
    q.content = dup("(");
    q.content_opts.regex = 1;
    assert!(new_search(&root, &q).is_null());
    clear(&mut q);
    remove_tree(&root);
}

fn cancel() {
    let root = make_tree();
    let mut q = new_query();
    // SAFETY: a new cancellable, unreferenced at the end
    let cancel = unsafe { gio::ffi::g_cancellable_new() };
    // SAFETY: as above
    unsafe { gio::ffi::g_cancellable_cancel(cancel) };
    let sr = new_search(&root, &q);
    let mut p = zero_progress();
    // SAFETY: a live search and cancellable
    let hits = unsafe {
        deep_search_run(sr, cancel.cast::<c_void>());
        deep_search_take(sr, &mut p)
    };
    assert!(hits.is_null());
    assert_eq!(p.state, DEEP_SEARCH_STOPPED);
    progress_clear(&mut p);
    // SAFETY: the search and cancellable made above
    unsafe {
        deep_search_free(sr);
        glib::gobject_ffi::g_object_unref(cancel.cast());
    }
    clear(&mut q);
    remove_tree(&root);
}
