//! deep_search_remote: the find command, its records, the matches of
//! grep's lines.

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::search::deep_query::{deep_query_clear, deep_query_init, DeepQuery, TextSearchOptions};
use lookin::search::deep_search_remote::{
    deep_remote_find_command, deep_remote_parse_entry, deep_remote_parse_matches, DeepRemoteEntry, DeepRemoteMatch,
};
use std::mem::MaybeUninit;

pub const SUITE: Suite = Suite {
    name: "deep_search_remote",
    display: false,
    cases: &[("command", command), ("entry", entry), ("matches", matches)],
    ..Suite::BASE
};

fn find_command(q: &DeepQuery) -> String {
    // SAFETY: an initialized query; the command is g_malloc'd
    unsafe { owned(deep_remote_find_command(q)) }.expect("command")
}

fn command() {
    let mut q = MaybeUninit::<DeepQuery>::uninit();
    // SAFETY: deep_query_init() fills every field
    let mut q = unsafe {
        deep_query_init(q.as_mut_ptr());
        q.assume_init()
    };
    let cmd = find_command(&q);
    assert!(cmd.starts_with("printf 'r 0 0 .\\0'; find \"$PWD\" -mindepth 1 \\("));
    assert!(cmd.contains("-o -name '.*'"));
    assert!(!cmd.contains("-maxdepth"));
    q.hidden = 1;
    q.max_depth = 2;
    q.one_filesystem = 1;
    let cmd = find_command(&q);
    assert!(cmd.contains("-mindepth 1 -maxdepth 2 -xdev"));
    assert!(!cmd.contains("-name '.*'"));
    // SAFETY: the query initialized above
    unsafe { deep_query_clear(&mut q) };
}

fn parse_entry(record: &str, e: &mut DeepRemoteEntry) -> bool {
    let r = cstr(record);
    // SAFETY: a C string and an entry to fill; e.rel points into r, read
    // before r is dropped by the callers below only through rel_of()
    unsafe { deep_remote_parse_entry(r.as_ptr(), e) != 0 }
}

fn entry() {
    let mut e = DeepRemoteEntry { type_: 0, size: 0, mtime: 0, rel: std::ptr::null() };
    let record = cstr("f 14 1795343863.2188237180 src/a b.c");
    // SAFETY: a C string kept alive while e.rel is read
    assert!(unsafe { deep_remote_parse_entry(record.as_ptr(), &mut e) } != 0);
    assert_eq!(e.type_ as u8, b'f');
    assert_eq!(e.size, 14);
    assert_eq!(e.mtime, 1795343863);
    // SAFETY: rel points into record
    assert_eq!(unsafe { borrowed(e.rel) }, Some("src/a b.c")); // spaces in names kept
    assert!(parse_entry("r 0 0 .", &mut e));
    assert_eq!(e.type_ as u8, b'r');
    assert!(!parse_entry("", &mut e));
    assert!(!parse_entry("f x", &mut e));
    assert!(!parse_entry("f 1 2", &mut e));
}

const OUT: &[u8] = b"src/a.c\x002:foo and Foo\nsrc/a.c\x009:food\nb.txt\x001:nothing here\nc.txt\x004:x foo";

fn lookup(m: *mut glib::ffi::GHashTable, key: &str) -> &DeepRemoteMatch {
    let k = cstr(key);
    // SAFETY: a table of DeepRemoteMatch by path, alive while used
    let a = unsafe { glib::ffi::g_hash_table_lookup(m, k.as_ptr().cast()) } as *const DeepRemoteMatch;
    // SAFETY: NULL or a match of the table
    unsafe { a.as_ref() }.expect("match")
}

fn matches() {
    let opts = TextSearchOptions { match_case: 0, whole_word: 1, regex: 0, fuzzy: 0 };
    // SAFETY: OUT holds its length; a C query; the table is destroyed below
    let m = unsafe { deep_remote_parse_matches(OUT.as_ptr().cast(), OUT.len(), c"foo".as_ptr(), &opts, 9999) }
        as *mut glib::ffi::GHashTable;
    // SAFETY: a live table
    assert_eq!(unsafe { glib::ffi::g_hash_table_size(m) }, 1); // b.txt: no match; c.txt: cut short
    let a = lookup(m, "src/a.c");
    assert_eq!(a.count, 2); // foo, Foo; not food
    assert!(a.more == 0);
    assert_eq!(a.line, 1);
    assert_eq!(a.column, 0);
    // SAFETY: the match's text
    assert_eq!(unsafe { borrowed(a.text) }, Some("foo and Foo"));
    // SAFETY: the table made above
    unsafe { glib::ffi::g_hash_table_destroy(m) };

    // SAFETY: as above
    let m = unsafe { deep_remote_parse_matches(OUT.as_ptr().cast(), OUT.len(), c"foo".as_ptr(), &opts, 1) }
        as *mut glib::ffi::GHashTable;
    let a = lookup(m, "src/a.c");
    assert_eq!(a.count, 1);
    assert!(a.more != 0);
    // SAFETY: the table made above
    unsafe { glib::ffi::g_hash_table_destroy(m) };
}
