//! fuzzy_match: quick open path matching.

use crate::support::{cstr, Suite};
use lookin::search::fuzzy_match::{fuzzy_match_positions, fuzzy_match_score};

pub const SUITE: Suite = Suite {
    name: "fuzzy_match",
    display: false,
    cases: &[("matches", matches), ("ranking", ranking), ("positions", positions)],
    ..Suite::BASE
};

fn score(query: Option<&str>, path: &str) -> i32 {
    let (q, p) = (query.map(cstr), cstr(path));
    // SAFETY: NULL or C strings
    unsafe { fuzzy_match_score(q.as_ref().map_or(std::ptr::null(), |q| q.as_ptr()), p.as_ptr()) }
}

fn s(query: &str, path: &str) -> i32 {
    score(Some(query), path)
}

/// The positions up to the G_MAXSIZE end mark (included), None for NULL
fn positions_of(query: &str, path: &str) -> Option<Vec<usize>> {
    let (q, p) = (cstr(query), cstr(path));
    // SAFETY: C strings; the result is NULL or a g_malloc'd array ended by
    // G_MAXSIZE
    unsafe {
        let pos = fuzzy_match_positions(q.as_ptr(), p.as_ptr());
        if pos.is_null() {
            return None;
        }
        let mut out = Vec::new();
        let mut i = 0;
        loop {
            let v = *pos.add(i);
            out.push(v);
            if v == usize::MAX {
                break;
            }
            i += 1;
        }
        glib::ffi::g_free(pos.cast());
        Some(out)
    }
}

fn matches() {
    assert!(s("flc", "src/file_list.c") >= 0);
    assert!(s("FL", "src/file_list.c") < 0); // capitals: exact case
    assert!(s("fl", "src/FileList.c") >= 0);
    assert!(s("xyz", "src/file_list.c") < 0);
    assert!(s("cl", "lc") < 0); // order matters
    assert!(s("file list", "src/file_list.c") >= 0); // spaces ignored
    assert!(s("", "a/b.c") >= 0);
    assert!(score(None, "a") < 0);
}

fn ranking() {
    // The file name beats the directories
    assert!(s("main", "src/main.c") > s("main", "main_tools/x/readme.txt"));
    // Consecutive characters beat scattered ones
    assert!(s("view", "src/viewer.c") > s("view", "src/vim_engine_ex.c"));
    // Word starts: fl -> file_list beats a scattered f..l
    assert!(s("fl", "src/file_list.c") > s("fl", "src/fooball.c"));
    // Shorter paths win ties
    assert!(s("a", "a.c") > s("a", "a/longer/path/a.c"));
    // Empty query: shorter first
    assert!(s("", "a.c") > s("", "abc/def.c"));
}

fn positions() {
    let pos = positions_of("fl", "src/file_list.c").expect("positions");
    assert_eq!(pos[0], 4); // f of file
    assert_eq!(pos[1], 9); // l of list
    assert_eq!(pos[2], usize::MAX);

    let pos = positions_of("main", "src/main.c").expect("positions");
    for (i, p) in pos.iter().take(4).enumerate() {
        assert_eq!(*p, 4 + i);
    }

    assert!(positions_of("zz", "src/main.c").is_none());
    assert!(positions_of("", "src/main.c").is_none());
}
