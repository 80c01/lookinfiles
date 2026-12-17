//! remote_search: the commands, and the reading of their output.

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::search::deep_query::TextSearchOptions;
use lookin::search::remote_search::{
    remote_search_grep_command, remote_search_list_command, remote_search_parse_lines, remote_search_parse_list, TextSearchStats,
};
use std::ffi::{c_char, c_int, c_void, CStr};

pub const SUITE: Suite = Suite {
    name: "remote_search",
    display: false,
    cases: &[("list", list), ("lines", lines), ("commands", commands)],
    ..Suite::BASE
};

/// CodeReference (src/code/code_index.h)
#[repr(C)]
struct CodeReference {
    path: *mut c_char,
    line: c_int,
    column: c_int,
    length: c_int,
    text: *mut c_char,
}

const NO_OPTS: TextSearchOptions = TextSearchOptions { match_case: 0, whole_word: 0, regex: 0, fuzzy: 0 };

unsafe extern "C" fn keep_no_txt(rel: *const c_char, _data: *mut c_void) -> i32 {
    // SAFETY: the relative path of a file
    let rel = unsafe { CStr::from_ptr(rel) }.to_bytes();
    (!rel.ends_with(b".txt")) as i32
}

type Keep = Option<unsafe extern "C" fn(*const c_char, *mut c_void) -> i32>;

/// The items of a GPtrArray (freed after f)
fn with_array<T>(a: *mut glib::ffi::GPtrArray, f: impl FnOnce(&[*mut c_void]) -> T) -> T {
    // SAFETY: a live array, unreferenced once read
    unsafe {
        let items = if (*a).len == 0 { &[][..] } else { std::slice::from_raw_parts((*a).pdata, (*a).len as usize) };
        let r = f(items);
        glib::ffi::g_ptr_array_unref(a);
        r
    }
}

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string of an array alive while compared
    unsafe { borrowed(p) }
}

fn list() {
    const DATA: &[u8] = b"./a.c\0src/b.h\0\0notes.txt\0cut";
    let mut truncated = 1;
    // SAFETY: DATA holds its length; truncated is an out pointer
    let files = unsafe {
        remote_search_parse_list(c"/m/root".as_ptr(), DATA.as_ptr().cast(), DATA.len(), None, std::ptr::null_mut(), 100, &mut truncated)
    } as *mut glib::ffi::GPtrArray;
    assert!(truncated == 0);
    with_array(files, |f| {
        assert_eq!(f.len(), 3); // the last name, without its NUL, is cut short
        assert_eq!(s(f[0].cast()), Some("/m/root/a.c"));
        assert_eq!(s(f[1].cast()), Some("/m/root/src/b.h"));
        assert_eq!(s(f[2].cast()), Some("/m/root/notes.txt"));
    });

    // SAFETY: as above
    let files = unsafe {
        remote_search_parse_list(
            c"/m/root".as_ptr(),
            DATA.as_ptr().cast(),
            DATA.len(),
            Some(keep_no_txt),
            std::ptr::null_mut(),
            1,
            &mut truncated,
        )
    } as *mut glib::ffi::GPtrArray;
    with_array(files, |f| assert_eq!(f.len(), 1));
    assert!(truncated != 0);
}

/// grep -nH --null: path NUL line ':' text
const LINES: &[u8] = b"./src/a.c\x003:int Foo = foo();\nsrc/a.c\x0010:food\nnotes.txt\x001:foo\nb.c\x002:x foo\nb.c\x007:cut sho";

fn parse_lines(query: &str, opts: &TextSearchOptions, keep: Keep, stats: *mut TextSearchStats) -> *mut glib::ffi::GPtrArray {
    let q = cstr(query);
    // SAFETY: LINES holds its length; a C query; stats NULL or an out pointer
    unsafe {
        remote_search_parse_lines(c"/r".as_ptr(), LINES.as_ptr().cast(), LINES.len(), q.as_ptr(), opts, keep, std::ptr::null_mut(), stats)
            as *mut glib::ffi::GPtrArray
    }
}

fn reference(p: *mut c_void) -> &'static CodeReference {
    // SAFETY: an item of an array of CodeReference, alive while compared
    unsafe { &*(p as *const CodeReference) }
}

fn lines() {
    let mut opts = NO_OPTS;
    let mut stats = TextSearchStats { stop: 0, searched: 0, skipped_large: 0, too_complex: 0 };
    let refs = parse_lines("foo", &opts, Some(keep_no_txt), &mut stats);
    with_array(refs, |refs| {
        assert_eq!(refs.len(), 4);
        let r = reference(refs[0]);
        assert_eq!(s(r.path), Some("/r/b.c"));
        assert_eq!(r.line, 1);
        assert_eq!(r.column, 2);
        let r = reference(refs[1]);
        assert_eq!(s(r.path), Some("/r/src/a.c"));
        assert_eq!(r.line, 2);
        assert_eq!(r.column, 4); // any case: "Foo"
        assert_eq!(r.length, 3);
        assert_eq!(s(r.text), Some("int Foo = foo();"));
        let r = reference(refs[2]);
        assert_eq!(r.column, 10);
        let r = reference(refs[3]);
        assert_eq!(r.line, 9);
    });
    assert_eq!(stats.searched, 2);

    // Whole words and case: the lines grep gave are checked again
    opts.whole_word = 1;
    opts.match_case = 1;
    let refs = parse_lines("foo", &opts, None, std::ptr::null_mut());
    with_array(refs, |refs| assert_eq!(refs.len(), 3)); // not "Foo", not "food"

    // Fuzzy: the letters in order
    let fuzzy = TextSearchOptions { fuzzy: 1, ..NO_OPTS };
    let refs = parse_lines("fd", &fuzzy, None, std::ptr::null_mut());
    with_array(refs, |refs| assert_eq!(refs.len(), 1));
}

fn grep_command(query: &str, opts: &TextSearchOptions) -> String {
    let q = cstr(query);
    // SAFETY: a C query and options; the command is g_malloc'd
    unsafe { owned(remote_search_grep_command(q.as_ptr(), opts, 0)) }.unwrap()
}

fn commands() {
    // SAFETY: g_malloc'd strings
    let list = unsafe { owned(remote_search_list_command(0)) }.unwrap();
    assert!(list.contains("git ls-files -z -co --exclude-standard"));
    assert!(list.contains("-name node_modules"));
    // SAFETY: as above
    let list = unsafe { owned(remote_search_list_command(1)) }.unwrap();
    assert!(!list.contains("--exclude-standard"));
    assert!(!list.contains("node_modules"));

    let mut opts = NO_OPTS;
    let cmd = grep_command("it's", &opts);
    assert!(cmd.contains("grep -nHI --null -F -i -e 'it'\\''s' --"));
    opts.match_case = 1;
    opts.regex = 1;
    let cmd = grep_command("a+b", &opts);
    assert!(cmd.contains("grep -qP"));
    assert!(cmd.contains("--null $R -e 'a+b'"));
    let fuzzy = TextSearchOptions { fuzzy: 1, ..NO_OPTS };
    let cmd = grep_command("a. b", &fuzzy);
    assert!(cmd.contains("-E -i -e 'a.*\\..*b'"));
}
