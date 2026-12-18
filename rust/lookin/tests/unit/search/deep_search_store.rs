//! deep_search_store: saved Deep Search criteria.

use crate::support::{cstr, Suite};
use lookin::search::deep_search_store::*;
use std::ffi::{c_int, CString};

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

// DeepKind (search/deep_query.rs)
const DEEP_KIND_ANY: c_int = 0;
use lookin::search::deep_query::{DEEP_KIND_FILES, DEEP_KIND_FOLDERS};
// FileFamily (core/file_types.rs)
const FILE_FAMILY_IMAGES: c_int = 1;
const FILE_FAMILY_VIDEOS: c_int = 2;

fn new_search() -> SavedDeepSearch {
    SavedDeepSearch::default()
}

fn dup(s: &str) -> Option<CString> {
    Some(cstr(s))
}

fn st(p: &Option<CString>) -> Option<&str> {
    p.as_deref().map(|p| p.to_str().unwrap())
}

fn save(s: &SavedDeepSearch, path: &str) -> bool {
    let r = deep_search_store_save(s, path.as_bytes());
    assert!(!matches!(r, Err(Some(_))));
    r.is_ok()
}

fn load(path: &str) -> Option<SavedDeepSearch> {
    deep_search_store_load(path.as_bytes())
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
    s.hidden = true;
    s.one_filesystem = false;

    assert!(save(&s, path));

    let loaded = load(path).expect("saved search");
    assert!(!loaded.use_current_folder);
    assert_eq!(st(&loaded.folder), Some("/home/u/projects"));
    assert_eq!(st(&loaded.name), Some("*.c"));
    assert_eq!(st(&loaded.extensions), Some("c, h"));
    assert_eq!(loaded.family, -1);
    assert_eq!(st(&loaded.content), Some("  TODO: fix  "));
    assert!(loaded.content_opts.match_case != 0);
    assert!(loaded.content_opts.whole_word != 0);
    assert!(loaded.content_opts.regex != 0);
    assert!(loaded.content_opts.fuzzy == 0);
    assert_eq!(loaded.kind, DEEP_KIND_FILES);
    assert_eq!(st(&loaded.min_size), Some("10k"));
    assert_eq!(st(&loaded.max_size), Some("5M"));
    assert_eq!(st(&loaded.after), Some("7d"));
    assert_eq!(st(&loaded.before), Some("today"));
    assert_eq!(st(&loaded.exclude), Some("build/, .git"));
    assert_eq!(st(&loaded.depth), Some("4"));
    assert!(loaded.hidden);
    assert!(!loaded.one_filesystem);

    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

fn current_folder_and_category() {
    let dir = crate::support::tmp_dir("dsearch_XXXXXX");
    let path = dir.join("cat.ini");
    let path = path.to_str().unwrap();

    let mut s = new_search();
    s.folder = dup("/ignored/when/current");
    s.use_current_folder = true;
    s.extensions = dup("jpg");
    s.family = FILE_FAMILY_IMAGES;
    s.content = dup("edvim");
    s.content_opts.fuzzy = 1;
    s.kind = DEEP_KIND_FOLDERS;

    assert!(deep_search_store_save(&s, path.as_bytes()).is_ok());

    let loaded = load(path).expect("saved search");
    assert!(loaded.use_current_folder);
    assert_eq!(st(&loaded.folder), None);
    assert_eq!(loaded.family, FILE_FAMILY_IMAGES);
    assert_eq!(st(&loaded.extensions), None);
    assert!(loaded.content_opts.fuzzy != 0);
    assert!(loaded.content_opts.regex == 0);
    assert_eq!(loaded.kind, DEEP_KIND_FOLDERS);
    assert!(!loaded.hidden);
    assert!(loaded.one_filesystem);

    // Empty criteria still save and reload cleanly
    let s = new_search();
    assert!(deep_search_store_save(&s, path.as_bytes()).is_ok());
    let loaded = load(path).expect("saved search");
    assert!(!loaded.use_current_folder);
    assert_eq!(st(&loaded.folder), None);
    assert_eq!(loaded.family, -1);
    assert_eq!(loaded.kind, DEEP_KIND_ANY);
    assert!(loaded.one_filesystem);

    // Mutual exclusions and bad files handled safely
    std::fs::write(path, "[DeepSearch]\ncategory=videos\nextensions=mp4\nregex=true\nfuzzy=true\n").unwrap();
    let loaded = load(path).expect("saved search");
    assert_eq!(loaded.family, FILE_FAMILY_VIDEOS);
    assert_eq!(st(&loaded.extensions), None);
    assert!(loaded.content_opts.regex != 0);
    assert!(loaded.content_opts.fuzzy == 0);

    std::fs::write(path, "[Other]\nfoo=bar\n").unwrap();
    assert!(load(path).is_none());

    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

fn target_make(id: Option<&str>) -> Option<String> {
    deep_search_target_make(id?.as_bytes()).map(|t| String::from_utf8(t).unwrap())
}

fn target_id(target: Option<&str>) -> Option<String> {
    deep_search_target_id(target?.as_bytes()).map(|t| String::from_utf8(t.to_vec()).unwrap())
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

    let id = deep_search_store_new_id();
    let made = target_make(Some(&id));
    assert!(made.is_some());
    assert_eq!(target_id(made.as_deref()).as_deref(), Some(id.as_str()));
    let path = String::from_utf8(deep_search_store_path(id.as_bytes()).expect("a path")).unwrap();
    assert!(path.ends_with(".ini"));
    assert!(path.contains("searches"));
    assert_eq!(deep_search_store_path(b"../bad"), None);
}

fn name_of(s: &SavedDeepSearch) -> Option<String> {
    Some(String::from_utf8(saved_deep_search_default_name(Some(s))).unwrap())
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
    assert_eq!(saved_deep_search_default_name(None), b"Deep Search");
}
