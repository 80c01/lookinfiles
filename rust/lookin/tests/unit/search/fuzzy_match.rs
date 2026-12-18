//! fuzzy_match: quick open path matching.

use crate::support::Suite;
use lookin::search::fuzzy_match::{fuzzy_match_positions, fuzzy_match_score};

pub const SUITE: Suite = Suite {
    name: "fuzzy_match",
    display: false,
    cases: &[("matches", matches), ("ranking", ranking), ("positions", positions)],
    ..Suite::BASE
};

fn score(query: Option<&str>, path: &str) -> i32 {
    query.map_or(-1, |q| fuzzy_match_score(q.as_bytes(), path.as_bytes()))
}

fn s(query: &str, path: &str) -> i32 {
    score(Some(query), path)
}

/// The positions and the G_MAXSIZE end mark the C API had, None for no match
fn positions_of(query: &str, path: &str) -> Option<Vec<usize>> {
    let mut out = fuzzy_match_positions(query.as_bytes(), path.as_bytes())?;
    out.push(usize::MAX);
    Some(out)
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
