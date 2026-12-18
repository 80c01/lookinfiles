//! deep_search: a deep search below a folder.

use crate::support::{cstr, Suite};
use lookin::search::deep_query::DeepQuery;
use lookin::search::deep_search::*;
use std::ffi::{c_int, CString};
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

// DeepSearchState (search/deep_search.rs)
const DEEP_SEARCH_DONE: c_int = 1;
use lookin::search::deep_search::{DEEP_SEARCH_NO_FOLDER, DEEP_SEARCH_STOPPED};
use lookin::search::deep_query::DEEP_KIND_FOLDERS;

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
    DeepQuery::default()
}

fn clear(q: &mut DeepQuery) {
    *q = DeepQuery::default();
}

fn dup(s: &str) -> Option<Vec<u8>> {
    Some(s.as_bytes().to_vec())
}

fn new_search(root: &str, q: &DeepQuery) -> Option<DeepSearch> {
    DeepSearch::new(root.as_bytes(), q)
}

fn s(p: &CString) -> &str {
    p.to_str().unwrap()
}

/// The entries found, relative and in order, joined by spaces ("src/" for a folder)
fn run(root: &str, q: &DeepQuery, progress: Option<&mut DeepSearchProgress>) -> String {
    let sr = new_search(root, q).expect("a search");
    sr.run(None);
    let (hits, p) = sr.take();
    if let Some(progress) = progress {
        *progress = p;
    }
    let out: Vec<String> = hits
        .iter()
        .map(|h| format!("{}{}", &s(&h.path)[root.len() + 1..], if h.is_dir { "/" } else { "" }))
        .collect();
    assert!(sr.take().0.is_empty()); // taken
    out.join(" ")
}

fn all() {
    let root = make_tree();
    let mut q = new_query();
    let mut p = DeepSearchProgress::default();
    let got = run(&root, &q, Some(&mut p));
    // Each folder's entries in name order, then what is below them
    assert_eq!(got, "a.c b.txt big.bin node_modules/ src/ node_modules/m.c src/deep/ src/main.c src/deep/x.c");
    assert_eq!(p.state, DEEP_SEARCH_DONE);
    assert_eq!(p.found, 9);
    assert_eq!(p.dirs, 4);
    assert!(p.current.is_none());
    // Hidden names too
    q.hidden = true;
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
    let sr = new_search(&root, &q).expect("a search");
    sr.run(None);
    let (list, p) = sr.take();
    assert_eq!(list.len(), 3); // a.c, node_modules/m.c, src/main.c: not the binary file
    let a = &list[0];
    assert!(s(&a.path).ends_with("/a.c"));
    assert_eq!(a.matches, 1);
    assert_eq!(a.line, 0);
    assert_eq!(a.column, 4);
    assert_eq!(a.text.as_ref().map(|t| s(t)), Some("int needle;"));
    let m = &list[2];
    assert!(s(&m.path).ends_with("/src/main.c"));
    assert_eq!(m.matches, 2);
    assert_eq!(p.binary, 1);
    assert_eq!(p.searched, 5); // the other files
    assert_eq!(p.found, 3);
    assert!(p.bytes > 0);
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
    let sr = new_search(&missing, &q).expect("a search");
    sr.run(None);
    let (hits, p) = sr.take();
    assert!(hits.is_empty());
    assert_eq!(p.state, DEEP_SEARCH_NO_FOLDER);
    // A query that cannot run
    q.content = dup("(");
    q.content_opts.regex = 1;
    assert!(new_search(&root, &q).is_none());
    clear(&mut q);
    remove_tree(&root);
}

fn cancel() {
    let root = make_tree();
    let mut q = new_query();
    let cancel = gio::Cancellable::new();
    gio::prelude::CancellableExt::cancel(&cancel);
    let sr = new_search(&root, &q).expect("a search");
    sr.run(Some(&cancel));
    let (hits, p) = sr.take();
    assert!(hits.is_empty());
    assert_eq!(p.state, DEEP_SEARCH_STOPPED);
    clear(&mut q);
    remove_tree(&root);
}
