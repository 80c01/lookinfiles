//! text_outline: text shown as written, with folds.

use crate::support::preview_doc::Doc;
use crate::support::{borrowed, cstr, Suite};
use lookin::formats::text_outline::{
    text_outline_add_block, text_outline_add_heading, text_outline_add_token, text_outline_block, text_outline_free, text_outline_level,
    text_outline_line_at, text_outline_line_start, text_outline_n_lines, text_outline_new, text_outline_print, text_outline_set_path,
    TextOutline,
};
use lookin::preview::preview_doc::{
    preview_doc_fold_find, preview_doc_path_at, preview_fold_free, preview_fold_new, PreviewFold, PreviewFoldPoint, FOLD_OPEN, STYLE_KEY,
    STYLE_OUTLINE1,
};

pub const SUITE: Suite = Suite {
    name: "text_outline",
    display: false,
    cases: &[("lines", lines), ("print", print), ("folded", folded), ("long", long)],
    ..Suite::BASE
};

// src/formats/text_outline.h, src/preview/preview_doc.h (PREVIEW_STYLE_NUMBER)
const TEXT_OUTLINE_MAX_LINES: u32 = 10000;
const TEXT_OUTLINE_KEYS: i32 = 0;
const TEXT_OUTLINE_ITEMS: i32 = 1;
const PREVIEW_STYLE_NUMBER: i32 = 13;

const TEXT: &str = "a:\n  b: 1\n  c: [\n    2 ]\nd: é\n";

/// An outline, freed with it
struct Outline(*mut TextOutline);

impl Drop for Outline {
    fn drop(&mut self) {
        // SAFETY: an outline of text_outline_new(), freed once
        unsafe { text_outline_free(self.0) };
    }
}

impl Outline {
    fn new(text: &str) -> Self {
        // SAFETY: text holds len bytes
        Outline(unsafe { text_outline_new(text.as_ptr().cast(), text.len()) })
    }
    fn set_path(&self, pos: usize, path: &str) {
        let p = cstr(path);
        // SAFETY: a live outline, a C string
        unsafe { text_outline_set_path(self.0, pos, p.as_ptr()) };
    }
    #[allow(clippy::too_many_arguments)]
    fn add_block(&self, first: u32, last: u32, id: &str, depth: i32, kind: i32, count: u32, ellipsis: bool) -> u32 {
        let i = cstr(id);
        // SAFETY: a live outline, a C string
        unsafe { text_outline_add_block(self.0, first, last, i.as_ptr(), depth, kind, count, ellipsis.into()) }
    }
    fn level(&self, fold: *const PreviewFold) -> i32 {
        // SAFETY: a live outline; fold NULL or live
        unsafe { text_outline_level(self.0, fold) }
    }
    fn print(&self, doc: &Doc, fold: *const PreviewFold, level: i32) -> bool {
        // SAFETY: a live outline and document; fold NULL or live
        unsafe { text_outline_print(self.0, doc.ptr(), fold, level) != 0 }
    }
}

/// Lines 0-3 a block "a", 2-3 a block "a.c"; paths and a heading
fn outline_new() -> Outline {
    let o = Outline::new(TEXT);
    // SAFETY: a live outline
    unsafe {
        text_outline_add_token(o.0, 0, 1, STYLE_KEY);
        text_outline_add_token(o.0, 17, 26, PREVIEW_STYLE_NUMBER); // crosses a line
        text_outline_add_heading(o.0, 0, 1, 1);
    }
    o.set_path(0, "a");
    o.set_path(5, "a.b");
    o.set_path(5, "not kept");
    o.set_path(14, "a.c");
    o.set_path(28, "d");
    let a = o.add_block(0, 0, "a", 1, TEXT_OUTLINE_KEYS, 2, false);
    // SAFETY: the block just added
    unsafe { (*text_outline_block(o.0, a)).last = 3 };
    o.add_block(2, 3, "a.c", 2, TEXT_OUTLINE_ITEMS, 1, true);
    o
}

fn fold_find<'a>(doc: &'a Doc, id: &str) -> Option<&'a PreviewFoldPoint> {
    let i = cstr(id);
    // SAFETY: a live document, a C string; the point is the document's
    unsafe { preview_doc_fold_find(doc.ptr(), i.as_ptr()).as_ref() }
}

fn path_at(doc: &Doc, offset: i32) -> Option<&str> {
    // SAFETY: a live document; the path is the document's
    unsafe { borrowed(preview_doc_path_at(doc.ptr(), offset)) }
}

fn lines() {
    let o = outline_new();
    // SAFETY: live outlines
    unsafe {
        assert_eq!(text_outline_n_lines(o.0), 5);
        assert_eq!(text_outline_line_at(o.0, 0), 0);
        assert_eq!(text_outline_line_at(o.0, 12), 2);
        assert_eq!(text_outline_line_start(o.0, 4), 25);
        let empty = Outline::new("");
        assert_eq!(text_outline_n_lines(empty.0), 1);
        let open = Outline::new("x\ny");
        assert_eq!(text_outline_n_lines(open.0), 2);
    }
}

fn print() {
    let o = outline_new();
    let doc = Doc::new();
    assert_eq!(o.level(std::ptr::null()), FOLD_OPEN);
    assert!(!o.print(&doc, std::ptr::null(), FOLD_OPEN));
    assert_eq!(doc.text(), TEXT);
    // SAFETY: a live GArray
    assert_eq!(unsafe { (*doc.get().folds.cast::<glib::ffi::GArray>()).len }, 2);
    assert_eq!(fold_find(&doc, "a").expect("fold a").end, 24);
    assert_eq!(path_at(&doc, 7), Some("a.b"));
    assert_eq!(path_at(&doc, 30), Some("d"));
    let numbers = doc.spans().iter().filter(|s| s.style == PREVIEW_STYLE_NUMBER).count();
    let headings = doc.spans().iter().filter(|s| s.style == STYLE_OUTLINE1).count();
    assert_eq!(numbers, 2); // one span per line
    assert_eq!(headings, 1);
}

fn folded() {
    let o = outline_new();
    let doc = Doc::new();
    o.print(&doc, std::ptr::null(), 2);
    assert_eq!(doc.text(), "a:\n  b: 1\n  c: […  1 item\nd: é\n");
    assert!(fold_find(&doc, "a.c").expect("fold a.c").folded != 0);
    let top = outline_new();
    let all = Doc::new();
    top.print(&all, std::ptr::null(), 1);
    assert_eq!(all.text(), "a:  2 keys\nd: é\n");
    assert!(fold_find(&all, "a.c").is_none());
}

fn long() {
    let text = "x\n".repeat((TEXT_OUTLINE_MAX_LINES + 5) as usize);
    let o = Outline::new(&text);
    o.add_block(1, 6, "b", 1, TEXT_OUTLINE_KEYS, 5, false);
    assert_eq!(o.level(std::ptr::null()), 1);
    let open = preview_fold_new(FOLD_OPEN);
    assert_eq!(o.level(open), FOLD_OPEN);
    let doc = Doc::new();
    assert!(o.print(&doc, open, FOLD_OPEN));
    assert!(doc.text().contains("stopped after"));
    // SAFETY: the fold of preview_fold_new(), freed once
    unsafe { preview_fold_free(open) };
}
