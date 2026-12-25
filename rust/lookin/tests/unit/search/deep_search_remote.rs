//! deep_search_remote: the find command, its records, the matches of
//! grep's lines.

use crate::support::Suite;
use lookin::search::deep_query::{DeepQuery, TextSearchOptions};
use lookin::search::deep_search_remote::{
    deep_remote_find_command, deep_remote_parse_entry, deep_remote_parse_matches,
};

pub const SUITE: Suite = Suite {
    name: "deep_search_remote",
    display: false,
    cases: &[("command", command), ("entry", entry), ("matches", matches)],
    ..Suite::BASE
};

fn find_command(q: &DeepQuery) -> String {
    String::from_utf8(deep_remote_find_command(q)).expect("command")
}
fn command() {
    let mut q = DeepQuery::default();
    let cmd = find_command(&q);
    assert!(cmd.starts_with("printf 'r 0 0 .\\0'; find \"$PWD\" -mindepth 1 \\("));
    assert!(cmd.contains("-o -name '.*'"));
    assert!(!cmd.contains("-maxdepth"));
    q.hidden = true;
    q.max_depth = 2;
    q.one_filesystem = true;
    let cmd = find_command(&q);
    assert!(cmd.contains("-mindepth 1 -maxdepth 2 -xdev"));
    assert!(!cmd.contains("-name '.*'"));
}

fn parse_entry(record: &str) -> bool {
    deep_remote_parse_entry(record.as_bytes()).is_some()
}

fn entry() {
    let e = deep_remote_parse_entry(b"f 14 1795343863.2188237180 src/a b.c").expect("an entry");
    assert_eq!(e.type_, b'f');
    assert_eq!(e.size, 14);
    assert_eq!(e.mtime, 1795343863);
    assert_eq!(e.rel, b"src/a b.c"); // spaces in names kept
    assert_eq!(deep_remote_parse_entry(b"r 0 0 .").map(|e| e.type_), Some(b'r'));
    assert!(!parse_entry(""));
    assert!(!parse_entry("f x"));
    assert!(!parse_entry("f 1 2"));
}

const OUT: &[u8] = b"src/a.c\x002:foo and Foo\nsrc/a.c\x009:food\nb.txt\x001:nothing here\nc.txt\x004:x foo";

fn matches() {
    let opts = TextSearchOptions { match_case: false, whole_word: true, regex: false, fuzzy: false };
    let m = deep_remote_parse_matches(OUT, b"foo", &opts, 9999);
    assert_eq!(m.len(), 1); // b.txt: no match; c.txt: cut short
    let a = &m[&b"src/a.c"[..]];
    assert_eq!(a.count, 2); // foo, Foo; not food
    assert!(!a.more);
    assert_eq!(a.line, 1);
    assert_eq!(a.column, 0);
    assert_eq!(a.text, b"foo and Foo");

    let m = deep_remote_parse_matches(OUT, b"foo", &opts, 1);
    let a = &m[&b"src/a.c"[..]];
    assert_eq!(a.count, 1);
    assert!(a.more);
}
