//! user_guide_search: searching the user guide by section, matches without
//! case or accents, the excerpts and the results page. Headless.

use crate::support::{cstr, owned, Suite};
use lookin::chrome::user_guide::user_guide_read;
use lookin::chrome::user_guide_search::*;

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

type Hit = UserGuideHit;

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
        let got = user_guide_plain(input.as_bytes());
        assert_eq!(got, out.as_bytes(), "{input:?}");
    }
}

fn escape() {
    let got = user_guide_md_escape(b"a*b_[c](d) $x$ `e`");
    assert_eq!(got, b"a\\*b\\_\\[c](d) \\$x\\$ \\`e\\`");
}

/// The number of ranges and their offsets, flat
fn ranges_of(text: &str, query: &str) -> (u32, Vec<i32>) {
    let r = user_guide_match_ranges(text.as_bytes(), query.as_bytes());
    (r.len() as u32, r.iter().flat_map(|&(s, e)| [s, e]).collect())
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
    user_guide_matches_all(text.unwrap_or_default().as_bytes(), query.unwrap_or_default().as_bytes())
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

type Hits = Vec<Hit>;

fn hit(hits: &Hits, i: u32) -> &Hit {
    &hits[i as usize]
}

fn len(hits: &Hits) -> u32 {
    hits.len() as u32
}

fn hit_at<'a>(hits: &'a Hits, heading: &str) -> Option<&'a Hit> {
    hits.iter().find(|h| h.heading.as_deref() == Some(heading.as_bytes()))
}

fn text(p: &Option<Vec<u8>>) -> Option<&str> {
    p.as_deref().map(|s| std::str::from_utf8(s).unwrap())
}

fn search_text(page: &str, doc: &str, query: &str, hits: &mut Hits) {
    user_guide_search_text(page.as_bytes(), doc.as_bytes(), query.as_bytes(), hits);
}

fn new_hits() -> Hits {
    Vec::new()
}

fn clear(hits: &mut Hits) {
    hits.clear();
}

fn sections() {
    let mut hits = new_hits();
    search_text("user-guide/editor.md", DOC, "vim", &mut hits);
    assert_eq!(len(&hits), 2);
    let vim = hit_at(&hits, "Vim mode");
    assert!(vim.is_some());
    let vim = vim.unwrap();
    assert_eq!(text(&vim.anchor), Some("vim-mode"));
    assert_eq!(vim.page_title, b"The Editor");
    assert_eq!(vim.page, b"user-guide/editor.md");
    let save = hit_at(&hits, "Saving files");
    assert!(save.is_some());
    let save = save.unwrap();
    assert_eq!(text(&save.excerpt), Some("Ctrl+S saves the file; **vim** users type :w to save."));
    // The heading counts more than the text
    assert!(vim.score > save.score);
    clear(&mut hits);

    // Every word, in any order; the page title for the top section
    search_text("user-guide/editor.md", DOC, "SAVE ctrl+s", &mut hits);
    assert_eq!(len(&hits), 1);
    clear(&mut hits);
    search_text("user-guide/editor.md", DOC, "editor tabs", &mut hits);
    assert_eq!(len(&hits), 1);
    assert!(hit(&hits, 0).heading.is_none());
    assert!(hit(&hits, 0).anchor.is_none());
    clear(&mut hits);
    search_text("user-guide/editor.md", DOC, "vim nowhere", &mut hits);
    assert_eq!(len(&hits), 0);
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
    let mut hits = new_hits();
    search_text("p.md", &doc, "needle", &mut hits);
    assert_eq!(len(&hits), 1);
    let ex = text(&hit(&hits, 0).excerpt).unwrap();
    assert!(ex.starts_with("…"));
    assert!(ex.ends_with("…"));
    assert!(ex.contains("**needle**"));
    assert!(ex.chars().count() <= 200 + 2 + 4);
}

fn search(query: &str) -> Hits {
    user_guide_search(query.as_bytes())
}

fn search_page(query: &str) -> String {
    String::from_utf8(user_guide_search_page(query.as_bytes())).unwrap()
}

/// The built-in guide: results open real pages and anchors
fn guide() {
    let hits = search("bookmark");
    assert!(len(&hits) > 0);
    assert!(len(&hits) <= MAX_HITS);
    for i in 0..len(&hits) {
        let h = hit(&hits, i);
        if i > 0 {
            assert!(hit(&hits, i - 1).score >= h.score);
        }
        let page = cstr(std::str::from_utf8(&h.page).unwrap());
        // SAFETY: the page name, a C string; the text is handed over
        let text = unsafe { owned(user_guide_read(page.as_ptr())) };
        assert!(text.is_some());
    }
    let hits = search("zzqqxx-not-in-the-guide");
    assert_eq!(len(&hits), 0);

    let page = search_page("bookmark");
    assert!(page.starts_with("# "));
    assert!(page.contains("](user-guide/bookmarks.md"));
    let page = search_page("a*b");
    assert!(page.contains("a\\*b"));
}
