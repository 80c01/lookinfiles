//! deep_search_store: saved Deep Search criteria.

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::search::deep_search_store::*;
use std::ffi::{c_char, c_int};
use std::mem::MaybeUninit;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "deep_search_store",
    display: false,
    cases: &[
        ("round_trip_full", round_trip_full),
        ("current_folder_and_category", current_folder_and_category),
        ("target_ids", target_ids),
        ("default_name", default_name),
    ],
    ..Suite::BASE
};

// DeepKind (src/search/deep_query.h)
const DEEP_KIND_ANY: c_int = 0;
use lookin::search::deep_query::{DEEP_KIND_FILES, DEEP_KIND_FOLDERS};
// FileFamily (src/core/file_types.h)
const FILE_FAMILY_IMAGES: c_int = 1;
const FILE_FAMILY_VIDEOS: c_int = 2;

fn new_search() -> SavedDeepSearch {
    let mut s = MaybeUninit::<SavedDeepSearch>::uninit();
    // SAFETY: saved_deep_search_init() fills every field
    unsafe {
        saved_deep_search_init(s.as_mut_ptr());
        s.assume_init()
    }
}

fn dup(s: &str) -> *mut c_char {
    let c = cstr(s);
    // SAFETY: a C string, copied with g_malloc (freed by the search)
    unsafe { glib::ffi::g_strdup(c.as_ptr()) }
}

fn st(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string of a search alive while compared
    unsafe { borrowed(p) }
}

fn save(s: &SavedDeepSearch, path: &str) -> bool {
    let p = cstr(path);
    let mut err: *mut glib::ffi::GError = null_mut();
    // SAFETY: an initialized search, a C path, an error location
    let ok = unsafe { deep_search_store_save(s, p.as_ptr(), (&mut err as *mut *mut glib::ffi::GError).cast()) } != 0;
    assert!(err.is_null());
    ok
}

/// The loaded search (None: NULL); free with free_search()
fn load(path: &str) -> Option<&'static mut SavedDeepSearch> {
    let p = cstr(path);
    // SAFETY: a C path; the result is NULL or a new search
    unsafe { deep_search_store_load(p.as_ptr()).as_mut() }
}

fn free_search(s: &mut SavedDeepSearch) {
    // SAFETY: a search of deep_search_store_load()
    unsafe { saved_deep_search_free(s) };
}

fn clear(s: &mut SavedDeepSearch) {
    // SAFETY: an initialized search
    unsafe { saved_deep_search_clear(s) };
}

fn round_trip_full() {
    let dir = crate::support::tmp_dir("dsearch_XXXXXX");
    let path = dir.join("search.ini");
    let path = path.to_str().unwrap();

    assert!(load(path).is_none());

    let mut s = new_search();
    s.folder = dup("/home/u/projects");
    s.name = dup("*.c");
    s.extensions = dup("c, h");
    s.content = dup("  TODO: fix  ");
    s.content_opts.match_case = 1;
    s.content_opts.whole_word = 1;
    s.content_opts.regex = 1;
    s.kind = DEEP_KIND_FILES;
    s.min_size = dup("10k");
    s.max_size = dup("5M");
    s.after = dup("7d");
    s.before = dup("today");
    s.exclude = dup("build/, .git");
    s.depth = dup("4");
    s.hidden = 1;
    s.one_filesystem = 0;

    assert!(save(&s, path));
    clear(&mut s);

    let loaded = load(path).expect("saved search");
    assert!(loaded.use_current_folder == 0);
    assert_eq!(st(loaded.folder), Some("/home/u/projects"));
    assert_eq!(st(loaded.name), Some("*.c"));
    assert_eq!(st(loaded.extensions), Some("c, h"));
    assert_eq!(loaded.family, -1);
    assert_eq!(st(loaded.content), Some("  TODO: fix  "));
    assert!(loaded.content_opts.match_case != 0);
    assert!(loaded.content_opts.whole_word != 0);
    assert!(loaded.content_opts.regex != 0);
    assert!(loaded.content_opts.fuzzy == 0);
    assert_eq!(loaded.kind, DEEP_KIND_FILES);
    assert_eq!(st(loaded.min_size), Some("10k"));
    assert_eq!(st(loaded.max_size), Some("5M"));
    assert_eq!(st(loaded.after), Some("7d"));
    assert_eq!(st(loaded.before), Some("today"));
    assert_eq!(st(loaded.exclude), Some("build/, .git"));
    assert_eq!(st(loaded.depth), Some("4"));
    assert!(loaded.hidden != 0);
    assert!(loaded.one_filesystem == 0);
    free_search(loaded);

    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

fn current_folder_and_category() {
    let dir = crate::support::tmp_dir("dsearch_XXXXXX");
    let path = dir.join("cat.ini");
    let path = path.to_str().unwrap();

    let mut s = new_search();
    s.folder = dup("/ignored/when/current");
    s.use_current_folder = 1;
    s.extensions = dup("jpg");
    s.family = FILE_FAMILY_IMAGES;
    s.content = dup("edvim");
    s.content_opts.fuzzy = 1;
    s.kind = DEEP_KIND_FOLDERS;

    let p = cstr(path);
    // SAFETY: an initialized search, a C path, no error location
    assert!(unsafe { deep_search_store_save(&s, p.as_ptr(), null_mut()) } != 0);
    clear(&mut s);

    let loaded = load(path).expect("saved search");
    assert!(loaded.use_current_folder != 0);
    assert_eq!(st(loaded.folder), None);
    assert_eq!(loaded.family, FILE_FAMILY_IMAGES);
    assert_eq!(st(loaded.extensions), None);
    assert!(loaded.content_opts.fuzzy != 0);
    assert!(loaded.content_opts.regex == 0);
    assert_eq!(loaded.kind, DEEP_KIND_FOLDERS);
    assert!(loaded.hidden == 0);
    assert!(loaded.one_filesystem != 0);
    free_search(loaded);

    // Empty criteria still save and reload cleanly
    let s = new_search();
    // SAFETY: as above
    assert!(unsafe { deep_search_store_save(&s, p.as_ptr(), null_mut()) } != 0);
    let loaded = load(path).expect("saved search");
    assert!(loaded.use_current_folder == 0);
    assert_eq!(st(loaded.folder), None);
    assert_eq!(loaded.family, -1);
    assert_eq!(loaded.kind, DEEP_KIND_ANY);
    assert!(loaded.one_filesystem != 0);
    free_search(loaded);

    // Mutual exclusions and bad files handled safely
    std::fs::write(path, "[DeepSearch]\ncategory=videos\nextensions=mp4\nregex=true\nfuzzy=true\n").unwrap();
    let loaded = load(path).expect("saved search");
    assert_eq!(loaded.family, FILE_FAMILY_VIDEOS);
    assert_eq!(st(loaded.extensions), None);
    assert!(loaded.content_opts.regex != 0);
    assert!(loaded.content_opts.fuzzy == 0);
    free_search(loaded);

    std::fs::write(path, "[Other]\nfoo=bar\n").unwrap();
    assert!(load(path).is_none());

    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

fn target_make(id: Option<&str>) -> Option<String> {
    let c = id.map(cstr);
    // SAFETY: NULL or a C string; the result is NULL or g_malloc'd
    unsafe { owned(deep_search_target_make(c.as_ref().map_or(null(), |c| c.as_ptr()))) }
}

fn target_id(target: Option<&str>) -> Option<String> {
    let c = target.map(cstr);
    // SAFETY: NULL or a C string; the result points into it
    unsafe { borrowed(deep_search_target_id(c.as_ref().map_or(null(), |c| c.as_ptr()))) }.map(str::to_string)
}

fn target_ids() {
    let t = target_make(Some("0123abcd"));
    assert_eq!(t.as_deref(), Some("lookinfiles-search://0123abcd"));
    assert_eq!(target_id(t.as_deref()).as_deref(), Some("0123abcd"));

    assert_eq!(target_make(Some("../etc")), None);
    assert_eq!(target_make(Some("ABCD")), None);
    assert_eq!(target_make(Some("")), None);
    assert_eq!(target_make(None), None);
    assert_eq!(target_id(None), None);
    assert_eq!(target_id(Some("lookinfiles-session://0123abcd")), None);
    assert_eq!(target_id(Some("lookinfiles-search://")), None);
    assert_eq!(target_id(Some("lookinfiles-search://../../x")), None);
    assert_eq!(target_id(Some("lookinfiles-search://ab/cd")), None);

    // SAFETY: a g_malloc'd id
    let id = unsafe { owned(deep_search_store_new_id()) }.unwrap();
    let made = target_make(Some(&id));
    assert!(made.is_some());
    assert_eq!(target_id(made.as_deref()).as_deref(), Some(id.as_str()));
    let c = cstr(&id);
    // SAFETY: a C string; the result is NULL or g_malloc'd
    let path = unsafe { owned(deep_search_store_path(c.as_ptr())) }.expect("a path");
    assert!(path.ends_with(".ini"));
    assert!(path.contains("searches"));
    // SAFETY: as above
    assert_eq!(unsafe { owned(deep_search_store_path(c"../bad".as_ptr())) }, None);
}

fn name_of(s: &SavedDeepSearch) -> Option<String> {
    // SAFETY: an initialized search; the name is g_malloc'd
    unsafe { owned(saved_deep_search_default_name(s)) }
}

fn default_name() {
    let mut s = new_search();
    assert_eq!(name_of(&s).as_deref(), Some("Deep Search"));

    s.folder = dup("/home/u/Documents");
    assert_eq!(name_of(&s).as_deref(), Some("Documents"));

    s.family = FILE_FAMILY_IMAGES;
    assert_eq!(name_of(&s).as_deref(), Some("Images"));

    s.extensions = dup("pdf, docx");
    assert_eq!(name_of(&s).as_deref(), Some("pdf, docx"));

    s.content = dup("FIXME");
    assert_eq!(name_of(&s).as_deref(), Some("FIXME"));

    s.name = dup("report*");
    assert_eq!(name_of(&s).as_deref(), Some("report*"));

    clear(&mut s);
}
