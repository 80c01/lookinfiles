//! text_search: search the files of a project.

use crate::support::Suite;
use lookin::search::deep_query::TextSearchOptions;
use lookin::search::remote_search::TextSearchStats;
use lookin::search::text_search::{
    text_search_check, text_search_describe, text_search_files, TextFileMatch, TextMatch, TextMatcher,
};
use std::ffi::c_int;
use std::path::Path;

pub const SUITE: Suite = Suite {
    name: "text_search",
    display: false,
    cases: &[
        ("search", search_case),
        ("options", options),
        ("max_results", max_results),
        ("fuzzy", fuzzy),
        ("file", file),
    ],
    ..Suite::BASE
};

use lookin::search::text_search::{TEXT_SEARCH_MAX_FILE_BYTES, TEXT_SEARCH_MAX_RESULTS};
// TextSearchStop (search/text_search.rs)
const TEXT_SEARCH_DONE: c_int = 0;
use lookin::search::text_search::{TEXT_SEARCH_MAX_BYTES_HIT, TEXT_SEARCH_MAX_RESULTS_HIT};

const fn opts(match_case: bool, whole_word: bool, regex: bool, fuzzy: bool) -> TextSearchOptions {
    TextSearchOptions {
        match_case: match_case as c_int,
        whole_word: whole_word as c_int,
        regex: regex as c_int,
        fuzzy: fuzzy as c_int,
    }
}

const ANY: TextSearchOptions = opts(false, false, false, false);

fn write_file(root: &str, rel: &str, text: &[u8]) -> String {
    let path = Path::new(root).join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    path.to_str().unwrap().to_owned()
}

/// A list of paths
struct Files(std::cell::RefCell<Vec<String>>);

impl Files {
    fn new() -> Self {
        Files(std::cell::RefCell::new(Vec::new()))
    }
    fn add(&self, path: String) {
        self.0.borrow_mut().push(path);
    }
    fn clear(&self) {
        self.0.borrow_mut().clear();
    }
}

fn s(p: &[u8]) -> &str {
    std::str::from_utf8(p).unwrap()
}

/// text_search_files(); the references are given to f
fn with_refs<R>(
    query: &str,
    o: &TextSearchOptions,
    files: &Files,
    stats: Option<&mut TextSearchStats>,
    f: impl FnOnce(&[&TextMatch]) -> R,
) -> R {
    let paths = files.0.borrow();
    let paths: Vec<&[u8]> = paths.iter().map(|p| p.as_bytes()).collect();
    let mut unused = TextSearchStats::default();
    let refs = text_search_files(query.as_bytes(), o, &paths, None, stats.unwrap_or(&mut unused));
    let list: Vec<&TextMatch> = refs.iter().collect();
    f(&list)
}

/// Results as "rel:line:column" joined by spaces
fn list_of(root: &str, refs: &[&TextMatch]) -> String {
    refs.iter()
        .map(|r| format!("{}:{}:{}", &s(&r.path)[root.len() + 1..], r.line + 1, r.column))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Results of query in files as "rel:line:column+length"
fn search(root: &str, files: &Files, query: &str, o: &TextSearchOptions) -> String {
    with_refs(query, o, files, None, |refs| {
        refs.iter()
            .map(|r| format!("{}:{}:{}+{}", &s(&r.path)[root.len() + 1..], r.line + 1, r.column, r.length))
            .collect::<Vec<_>>()
            .join(" ")
    })
}

fn tmp_root(template: &str) -> String {
    crate::support::tmp_dir(template).to_str().unwrap().to_owned()
}

fn search_case() {
    let root = tmp_root("text_search_XXXXXX");
    let files = Files::new();
    files.add(write_file(&root, "b.txt", b"one Total\n\ttotal two\n"));
    files.add(write_file(&root, "a/x.c", b"int total; /* TOTAL */\n"));
    files.add(write_file(&root, "bin.dat", b"total\0\x01\x02"));
    let search = |files: &Files, q: &str, o: &TextSearchOptions| search(&root, files, q, o);

    // Any case by default, even with a capital; files in path order, binary skipped
    let mut stats =
        TextSearchStats { stop: TEXT_SEARCH_MAX_BYTES_HIT, searched: 99, skipped_large: 99, too_complex: 99 };
    with_refs("total", &ANY, &files, Some(&mut stats), |refs| {
        assert_eq!(list_of(&root, refs), "a/x.c:1:4 a/x.c:1:14 b.txt:1:4 b.txt:2:1");
        // The line as shown: the tab became a space, the column still points at the match
        let last = refs[3];
        assert_eq!(s(&last.text), " total two");
        assert!(s(&last.text).as_bytes()[last.column as usize..].starts_with(b"total"));
        assert_eq!(last.length, 5);
    });
    assert_eq!(stats.stop, TEXT_SEARCH_DONE);
    assert_eq!(stats.searched, 2); // not the binary file
    assert_eq!(stats.skipped_large, 0);
    assert_eq!(stats.too_complex, 0);
    assert_eq!(search(&files, "Total", &ANY), "a/x.c:1:4+5 a/x.c:1:14+5 b.txt:1:4+5 b.txt:2:1+5");

    // Match case
    let cased = opts(true, false, false, false);
    assert_eq!(search(&files, "Total", &cased), "b.txt:1:4+5");

    // No overlapping matches
    files.clear();
    files.add(write_file(&root, "aaa.txt", b"aaaa\n"));
    assert_eq!(search(&files, "aa", &ANY), "aaa.txt:1:0+2 aaa.txt:1:2+2");
    assert_eq!(search(&files, "", &ANY), "");

    // A file over TEXT_SEARCH_MAX_FILE_BYTES is skipped and counted
    let big = vec![b'a'; (TEXT_SEARCH_MAX_FILE_BYTES as usize) + 1];
    files.add(write_file(&root, "big.txt", &big));
    let n = with_refs("aa", &ANY, &files, Some(&mut stats), |refs| refs.len());
    assert_eq!(n, 2);
    assert_eq!(stats.searched, 1);
    assert_eq!(stats.skipped_large, 1);

    drop(files);
    let _ = std::fs::remove_dir_all(&root);
}

fn max_results() {
    let root = tmp_root("text_search_XXXXXX");
    let files = Files::new();
    let many = "x\n".repeat((TEXT_SEARCH_MAX_RESULTS + 10) as usize);
    files.add(write_file(&root, "a.txt", many.as_bytes()));
    files.add(write_file(&root, "b.txt", b"x\n"));
    let mut stats = TextSearchStats { stop: -1, searched: 0, skipped_large: 0, too_complex: 0 };
    let n = with_refs("x", &ANY, &files, Some(&mut stats), |refs| refs.len());
    assert_eq!(n, TEXT_SEARCH_MAX_RESULTS as usize);
    assert_eq!(stats.stop, TEXT_SEARCH_MAX_RESULTS_HIT);
    drop(files);
    let _ = std::fs::remove_dir_all(&root);
}

fn check(query: &str, o: &TextSearchOptions) -> Option<String> {
    text_search_check(query.as_bytes(), o).map(|w| String::from_utf8(w).unwrap())
}

fn describe(o: &TextSearchOptions) -> String {
    String::from_utf8(text_search_describe(Some(o))).unwrap()
}

fn options() {
    let root = tmp_root("text_search_XXXXXX");
    let files = Files::new();
    files.add(write_file(&root, "w.txt", "foo foobar barfoo foo_x Foo\nÉTÉ été\r\n".as_bytes()));
    let search = |q: &str, o: &TextSearchOptions| search(&root, &files, q, o);

    // Whole word, with and without the case
    let word = opts(false, true, false, false);
    assert_eq!(search("foo", &word), "w.txt:1:0+3 w.txt:1:24+3");
    let word_cased = opts(true, true, false, false);
    assert_eq!(search("foo", &word_cased), "w.txt:1:0+3");

    // Any case beyond ASCII
    assert_eq!(search("été", &ANY), "w.txt:2:0+5 w.txt:2:6+5");

    // Regular expression: the matched length, ^ and $ by line (CRLF too)
    let re = opts(false, false, true, false);
    assert_eq!(search("bar\\w*", &re), "w.txt:1:7+3 w.txt:1:11+6");
    assert_eq!(search("^été|été$", &re), "w.txt:2:0+5 w.txt:2:6+5");
    assert_eq!(search("x*", &re), "w.txt:1:22+1"); // empty matches dropped
                                                   // A regex special character is literal without the option
    assert_eq!(search("o_.", &ANY), "");
    assert_eq!(search("o_.", &re), "w.txt:1:20+3");

    // Invalid regular expression: a reason, no results
    assert!(check("foo(", &re).is_some());
    assert_eq!(check("foo(", &ANY), None);
    assert_eq!(search("foo(", &re), "");
    assert_eq!(search("foo(", &ANY), "");

    assert_eq!(describe(&word_cased), "case sensitive, whole word");
    assert_eq!(describe(&ANY), "any case");

    drop(files);
    let _ = std::fs::remove_dir_all(&root);
}

fn fuzzy() {
    let root = tmp_root("text_search_XXXXXX");
    let files = Files::new();
    files.add(write_file(&root, "f.c", b"parse(path, size)\nno match\n#include \"editor_vim.h\"\n"));
    let search = |q: &str, o: &TextSearchOptions| search(&root, &files, q, o);

    // The shortest span of each line, spaces in the query ignored
    let fuzzy = opts(false, false, false, true);
    assert_eq!(search("ps", &fuzzy), "f.c:1:0+4");
    assert_eq!(search("ed vim", &fuzzy), "f.c:3:10+10");
    assert_eq!(search("EDVIM", &fuzzy), "f.c:3:10+10");
    // Letters on one line only
    assert_eq!(search("zm", &fuzzy), "");
    // Match case
    let fuzzy_cased = opts(true, false, false, true);
    assert_eq!(search("EDVIM", &fuzzy_cased), "");
    // Whole word and regex are ignored
    let all = opts(false, true, true, true);
    assert_eq!(search("ps", &all), "f.c:1:0+4");
    assert_eq!(search("   ", &fuzzy), "");
    assert_eq!(describe(&all), "any case, letters in order");

    drop(files);
    let _ = std::fs::remove_dir_all(&root);
}

fn matcher(query: &str, o: &TextSearchOptions) -> Option<TextMatcher> {
    TextMatcher::new(query.as_bytes(), o)
}

fn search_file(tm: &mut TextMatcher, path: &str, max_count: u32, fm: &mut TextFileMatch) -> bool {
    *fm = tm.search_file(path.as_bytes(), max_count, None);
    fm.count > 0
}

fn clear(fm: &mut TextFileMatch) {
    *fm = TextFileMatch::default();
}

/// One file read by blocks: counted, the first match kept, lines right
/// across the blocks, binary files left
fn file() {
    let root = tmp_root("text-search-file-XXXXXX");
    // 3 MB of lines, the matches near the end, over several blocks
    let mut big = "lorem ipsum dolor sit amet consectetur adipiscing\n".repeat(60000);
    big.push_str("first Needle here\nnothing\nneedle again, NEEDLE twice\n");
    let path = write_file(&root, "big.txt", big.as_bytes());
    let mut tm = matcher("needle", &ANY).expect("a matcher");
    let tm = &mut tm;
    let mut fm = TextFileMatch { count: 9, ..TextFileMatch::default() };
    assert!(search_file(tm, &path, 100, &mut fm));
    assert_eq!(fm.count, 3);
    assert!(!fm.capped);
    assert_eq!(fm.line, 60000);
    assert_eq!(fm.column, 6);
    assert_eq!(fm.length, 6);
    assert_eq!(s(&fm.text), "first Needle here");
    assert_eq!(fm.bytes_read, big.len() as u64);
    clear(&mut fm);
    // Counted up to max_count
    assert!(search_file(tm, &path, 2, &mut fm));
    assert_eq!(fm.count, 2);
    assert!(fm.capped);
    clear(&mut fm);
    // The matcher is reused: the next file starts again at line 0
    let small = write_file(&root, "small.txt", b"a\nb needle");
    assert!(search_file(tm, &small, 100, &mut fm));
    assert_eq!(fm.line, 1);
    assert_eq!(fm.count, 1);
    clear(&mut fm);
    // No match, binary, missing
    let none = write_file(&root, "none.txt", b"nothing to see");
    assert!(!search_file(tm, &none, 100, &mut fm));
    assert_eq!(fm.count, 0);
    assert!(fm.text.is_empty());
    let bin = write_file(&root, "bin.dat", b"needle\0needle");
    assert!(!search_file(tm, &bin, 100, &mut fm));
    assert!(fm.binary);
    let missing = Path::new(&root).join("missing").to_str().unwrap().to_owned();
    assert!(!search_file(tm, &missing, 100, &mut fm));
    assert!(fm.unreadable);
    // A regular expression, across the blocks too
    let re = opts(false, false, true, false);
    let mut tm = matcher("^needle again", &re).expect("a matcher");
    assert!(search_file(&mut tm, &path, 100, &mut fm));
    assert_eq!(fm.line, 60002);
    clear(&mut fm);
    // Nothing to search
    assert!(matcher("", &ANY).is_none());
    assert!(matcher("(", &re).is_none());
    let _ = std::fs::remove_dir_all(&root);
}
