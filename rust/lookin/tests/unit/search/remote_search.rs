//! remote_search: the commands, and the reading of their output.

use crate::support::Suite;
use lookin::search::deep_query::TextSearchOptions;
use lookin::search::remote_search::{
    remote_search_grep_command, remote_search_list_command, remote_search_parse_lines, remote_search_parse_list,
    TextSearchStats,
};
use lookin::search::text_search::TextMatch;

pub const SUITE: Suite = Suite {
    name: "remote_search",
    display: false,
    cases: &[("list", list), ("lines", lines), ("commands", commands)],
    ..Suite::BASE
};

const NO_OPTS: TextSearchOptions =
    TextSearchOptions { match_case: false, whole_word: false, regex: false, fuzzy: false };

fn keep_no_txt(rel: &[u8]) -> bool {
    !rel.ends_with(b".txt")
}

fn s(p: &[u8]) -> Option<&str> {
    std::str::from_utf8(p).ok()
}

fn list() {
    const DATA: &[u8] = b"./a.c\0src/b.h\0\0notes.txt\0cut";
    let (f, truncated) = remote_search_parse_list(b"/m/root", DATA, None, 100);
    assert!(!truncated);
    assert_eq!(f.len(), 3); // the last name, without its NUL, is cut short
    assert_eq!(s(&f[0]), Some("/m/root/a.c"));
    assert_eq!(s(&f[1]), Some("/m/root/src/b.h"));
    assert_eq!(s(&f[2]), Some("/m/root/notes.txt"));

    let (f, truncated) = remote_search_parse_list(b"/m/root", DATA, Some(&mut keep_no_txt), 1);
    assert_eq!(f.len(), 1);
    assert!(truncated);
}

/// grep -nH --null: path NUL line ':' text
const LINES: &[u8] =
    b"./src/a.c\x003:int Foo = foo();\nsrc/a.c\x0010:food\nnotes.txt\x001:foo\nb.c\x002:x foo\nb.c\x007:cut sho";

fn parse_lines(
    query: &str,
    opts: &TextSearchOptions,
    keep: bool,
    stats: Option<&mut TextSearchStats>,
) -> Vec<TextMatch> {
    let mut unused = TextSearchStats::default();
    let mut k = keep_no_txt;
    remote_search_parse_lines(
        b"/r",
        LINES,
        query.as_bytes(),
        opts,
        if keep { Some(&mut k) } else { None },
        stats.unwrap_or(&mut unused),
    )
}

fn lines() {
    let mut opts = NO_OPTS;
    let mut stats = TextSearchStats::default();
    let refs = parse_lines("foo", &opts, true, Some(&mut stats));
    {
        assert_eq!(refs.len(), 4);
        let r = &refs[0];
        assert_eq!(s(&r.path), Some("/r/b.c"));
        assert_eq!(r.line, 1);
        assert_eq!(r.column, 2);
        let r = &refs[1];
        assert_eq!(s(&r.path), Some("/r/src/a.c"));
        assert_eq!(r.line, 2);
        assert_eq!(r.column, 4); // any case: "Foo"
        assert_eq!(r.length, 3);
        assert_eq!(s(&r.text), Some("int Foo = foo();"));
        let r = &refs[2];
        assert_eq!(r.column, 10);
        let r = &refs[3];
        assert_eq!(r.line, 9);
    }
    assert_eq!(stats.searched, 2);

    // Whole words and case: the lines grep gave are checked again
    opts.whole_word = true;
    opts.match_case = true;
    assert_eq!(parse_lines("foo", &opts, false, None).len(), 3); // not "Foo", not "food"

    // Fuzzy: the letters in order
    let fuzzy = TextSearchOptions { fuzzy: true, ..NO_OPTS };
    assert_eq!(parse_lines("fd", &fuzzy, false, None).len(), 1);
}

fn grep_command(query: &str, opts: &TextSearchOptions) -> String {
    String::from_utf8(remote_search_grep_command(query.as_bytes(), opts, false)).unwrap()
}

fn commands() {
    let list = remote_search_list_command(false);
    assert!(list.contains("git -c core.fsmonitor=false ls-files -z -co --exclude-standard"));
    assert!(list.contains("-name node_modules"));
    let list = remote_search_list_command(true);
    assert!(!list.contains("--exclude-standard"));
    assert!(!list.contains("node_modules"));

    let mut opts = NO_OPTS;
    let cmd = grep_command("it's", &opts);
    assert!(cmd.contains("grep -nHI --null -F -i -e 'it'\\''s' --"));
    opts.match_case = true;
    opts.regex = true;
    let cmd = grep_command("a+b", &opts);
    assert!(cmd.contains("grep -qP"));
    assert!(cmd.contains("--null $R -e 'a+b'"));
    let fuzzy = TextSearchOptions { fuzzy: true, ..NO_OPTS };
    let cmd = grep_command("a. b", &fuzzy);
    assert!(cmd.contains("-E -i -e 'a.*'\\\\'..*b'"));
}
