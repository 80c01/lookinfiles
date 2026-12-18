//! user_guide_search: searching the user guide by section, matches without
//! case or accents, the excerpts and the results page. Headless.

use crate::support::{borrowed, cstr, owned, Suite};
use glib::ffi::{g_array_unref, g_ptr_array_new_with_free_func, g_ptr_array_set_size, g_ptr_array_unref, GArray, GPtrArray};
use lookin::chrome::user_guide::user_guide_read;
use lookin::chrome::user_guide_search::*;
use std::ffi::{c_char, c_int};
use std::ptr::null;

pub const SUITE: Suite = Suite {
    name: "user_guide_search",
    display: false,
    cases: &[
        ("plain", plain),
        ("escape", escape),
        ("ranges", ranges),
        ("matches_all", matches_all),
        ("sections", sections),
        ("long_excerpt", long_excerpt),
        ("guide", guide),
    ],
    ..Suite::BASE
};

/// USER_GUIDE_SEARCH_MAX_HITS (user_guide_search.rs)
const MAX_HITS: u32 = 100;

/// UserGuideHit's fields (user_guide_search.rs)
#[repr(C)]
struct Hit {
    page: *mut c_char,
    anchor: *mut c_char,
    page_title: *mut c_char,
    heading: *mut c_char,
    excerpt: *mut c_char,
    score: c_int,
}

fn plain() {
    let cases = [
        ("## The *editor*: tabs", "The editor: tabs"),
        ("- Press `Ctrl+F` to **search**", "Press Ctrl+F to search"),
        ("1. See [the explorer](explorer.md#keys).", "See the explorer."),
        ("| `F1` | Open the *guide* |", "F1 · Open the guide"),
        ("|---|:--:|", ""),
        ("Reads only PREVIEW_BYTES, _not_ more", "Reads only PREVIEW_BYTES, not more"),
        ("> Note: a \\* star", "Note: a * star"),
        ("Line with a break\\", "Line with a break"),
        ("Go to <https://example.org> now", "Go to https://example.org now"),
        ("![logo](logo.png) text", "logo text"),
    ];
    for (input, out) in cases {
        let i = cstr(input);
        // SAFETY: a C string; the result is handed over
        let got = unsafe { owned(user_guide_plain(i.as_ptr())) };
        assert_eq!(got.as_deref(), Some(out), "{input:?}");
    }
}

fn escape() {
    // SAFETY: a C string; the result is handed over
    let got = unsafe { owned(user_guide_md_escape(c"a*b_[c](d) $x$ `e`".as_ptr())) };
    assert_eq!(got.as_deref(), Some("a\\*b\\_\\[c](d) \\$x\\$ \\`e\\`"));
}

/// The length of the array (pairs of gint) and its gints, then the array
/// unreferenced
fn ranges_of(text: &str, query: &str) -> (u32, Vec<i32>) {
    let (t, q) = (cstr(text), cstr(query));
    // SAFETY: C strings; the array (of gint) is read then unreferenced
    unsafe {
        let r = user_guide_match_ranges(t.as_ptr(), q.as_ptr()).cast::<GArray>();
        let v = std::slice::from_raw_parts((*r).data as *const i32, (*r).len as usize * 2).to_vec();
        let len = (*r).len;
        g_array_unref(r);
        (len, v)
    }
}

fn ranges() {
    // Case, accents, typographic apostrophe; offsets in characters
    let (n, r) = ranges_of("L’Éditeur et l'éditeur", "l'editeur");
    assert_eq!(n, 2);
    assert_eq!(r[0], 0);
    assert_eq!(r[1], 9);
    assert_eq!(r[2], 13);
    assert_eq!(r[3], 22);
    // Overlapping words merge
    let (n, r) = ranges_of("settings", "set settings");
    assert_eq!(n, 1);
    assert_eq!(r[1], 8);
    let (n, _) = ranges_of("anything", "   ");
    assert_eq!(n, 0);
}

fn all(text: Option<&str>, query: Option<&str>) -> bool {
    let (t, q) = (text.map(cstr), query.map(cstr));
    // SAFETY: NULL or C strings
    unsafe { user_guide_matches_all(t.as_ref().map_or(null(), |s| s.as_ptr()), q.as_ref().map_or(null(), |s| s.as_ptr())) != 0 }
}

fn matches_all() {
    assert!(all(Some("Bookmark selected entry · Ctrl+D"), Some("ctrl+d BOOKMARK")));
    assert!(all(Some("Créer un signet"), Some("creer")));
    assert!(!all(Some("Bookmark selected entry"), Some("bookmark folder")));
    assert!(all(Some("anything"), Some("  ")));
    assert!(all(None, None));
}

const DOC: &str = "# The Editor\n\
\n\
Intro about tabs.\n\
\n\
## Vim mode\n\
\n\
Press `i` to insert, *Escape* to leave.\n\
```\n\
## not a heading: vim\n\
```\n\
## Saving files\n\
\n\
Ctrl+S saves the file; vim users type :w to save.\n";

fn hit(hits: *mut GPtrArray, i: u32) -> &'static Hit {
    // SAFETY: an index below the length of an array of UserGuideHit
    unsafe { &*(*(*hits).pdata.add(i as usize) as *const Hit) }
}

fn len(hits: *mut GPtrArray) -> u32 {
    // SAFETY: a live array
    unsafe { (*hits).len }
}

fn hit_at(hits: *mut GPtrArray, heading: &str) -> Option<&'static Hit> {
    // SAFETY: the headings are NULL or C strings
    (0..len(hits)).map(|i| hit(hits, i)).find(|h| unsafe { borrowed(h.heading) } == Some(heading))
}

fn text(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a C string living in its hit
    unsafe { borrowed(p) }
}

fn search_text(page: &str, doc: &str, query: &str, hits: *mut GPtrArray) {
    let (p, d, q) = (cstr(page), cstr(doc), cstr(query));
    // SAFETY: C strings, an array freeing hits
    unsafe { user_guide_search_text(p.as_ptr(), d.as_ptr(), q.as_ptr(), hits.cast()) };
}

fn new_hits() -> *mut GPtrArray {
    // SAFETY: user_guide_hit_free frees a hit
    unsafe { g_ptr_array_new_with_free_func(Some(user_guide_hit_free)) }
}

fn clear(hits: *mut GPtrArray) {
    // SAFETY: a live array
    unsafe { g_ptr_array_set_size(hits, 0) };
}

fn sections() {
    let hits = new_hits();
    search_text("user-guide/editor.md", DOC, "vim", hits);
    assert_eq!(len(hits), 2);
    let vim = hit_at(hits, "Vim mode");
    assert!(vim.is_some());
    let vim = vim.unwrap();
    assert_eq!(text(vim.anchor), Some("vim-mode"));
    assert_eq!(text(vim.page_title), Some("The Editor"));
    assert_eq!(text(vim.page), Some("user-guide/editor.md"));
    let save = hit_at(hits, "Saving files");
    assert!(save.is_some());
    let save = save.unwrap();
    assert_eq!(text(save.excerpt), Some("Ctrl+S saves the file; **vim** users type :w to save."));
    // The heading counts more than the text
    assert!(vim.score > save.score);
    clear(hits);

    // Every word, in any order; the page title for the top section
    search_text("user-guide/editor.md", DOC, "SAVE ctrl+s", hits);
    assert_eq!(len(hits), 1);
    clear(hits);
    search_text("user-guide/editor.md", DOC, "editor tabs", hits);
    assert_eq!(len(hits), 1);
    assert!(hit(hits, 0).heading.is_null());
    assert!(hit(hits, 0).anchor.is_null());
    clear(hits);
    search_text("user-guide/editor.md", DOC, "vim nowhere", hits);
    assert_eq!(len(hits), 0);
    // SAFETY: the array of the case
    unsafe { g_ptr_array_unref(hits) };
}

fn long_excerpt() {
    let mut doc = String::from("# T\n\n");
    for _ in 0..60 {
        doc.push_str("word ");
    }
    doc.push_str("needle");
    for _ in 0..60 {
        doc.push_str(" word");
    }
    doc.push('\n');
    let hits = new_hits();
    search_text("p.md", &doc, "needle", hits);
    assert_eq!(len(hits), 1);
    let ex = text(hit(hits, 0).excerpt).unwrap();
    assert!(ex.starts_with("…"));
    assert!(ex.ends_with("…"));
    assert!(ex.contains("**needle**"));
    assert!(ex.chars().count() <= 200 + 2 + 4);
    // SAFETY: the array of the case
    unsafe { g_ptr_array_unref(hits) };
}

fn search(query: &str) -> *mut GPtrArray {
    let q = cstr(query);
    // SAFETY: a C string; the array is handed over
    unsafe { user_guide_search(q.as_ptr()).cast() }
}

fn search_page(query: &str) -> String {
    let q = cstr(query);
    // SAFETY: a C string; the page is handed over
    unsafe { owned(user_guide_search_page(q.as_ptr())) }.unwrap()
}

/// The built-in guide: results open real pages and anchors
fn guide() {
    let hits = search("bookmark");
    assert!(len(hits) > 0);
    assert!(len(hits) <= MAX_HITS);
    for i in 0..len(hits) {
        let h = hit(hits, i);
        if i > 0 {
            assert!(hit(hits, i - 1).score >= h.score);
        }
        // SAFETY: the page name, a C string; the text is handed over
        let text = unsafe { owned(user_guide_read(h.page)) };
        assert!(text.is_some());
    }
    // SAFETY (both): the arrays of the case
    unsafe { g_ptr_array_unref(hits) };
    let hits = search("zzqqxx-not-in-the-guide");
    assert_eq!(len(hits), 0);
    unsafe { g_ptr_array_unref(hits) };

    let page = search_page("bookmark");
    assert!(page.starts_with("# "));
    assert!(page.contains("](user-guide/bookmarks.md"));
    let page = search_page("a*b");
    assert!(page.contains("a\\*b"));
}
