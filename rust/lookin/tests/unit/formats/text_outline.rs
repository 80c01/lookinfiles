//! text_outline: text shown as written, with folds.

use crate::support::preview_doc::DocRead;
use crate::support::utf8::utf8;
use crate::support::Suite;
use lookin::formats::text_outline::OutlineRows;
use lookin::formats::text_outline::TextOutline;
use lookin::preview::preview_doc::PreviewStyle;
use lookin::preview::preview_doc::{OwnedDoc, OwnedFold, PreviewFold, PreviewFoldPoint, FOLD_OPEN};

pub const SUITE: Suite = Suite {
    name: "text_outline",
    display: false,
    cases: &[("lines", lines), ("print", print), ("folded", folded), ("long", long)],
    ..Suite::BASE
};

// formats/text_outline.rs, preview/preview_doc.rs (PreviewStyle::Number)
const TEXT_OUTLINE_MAX_LINES: u32 = lookin::formats::text_outline::MAX_LINES as u32;

const TEXT: &str = "a:\n  b: 1\n  c: [\n    2 ]\nd: é\n";

/// An outline
struct Outline(TextOutline);

impl Outline {
    fn new(text: &str) -> Self {
        Outline(TextOutline::new(text.as_bytes()))
    }
    fn set_path(&mut self, pos: usize, path: &str) {
        self.0.set_path(pos, path.as_bytes());
    }
    #[allow(clippy::too_many_arguments)]
    fn add_block(
        &mut self,
        first: u32,
        last: u32,
        id: &str,
        depth: i32,
        kind: OutlineRows,
        count: u32,
        ellipsis: bool,
    ) -> u32 {
        self.0.add_block(first, last, Some(id.as_bytes()), depth, kind, count, ellipsis)
    }
    fn level(&self, fold: Option<&PreviewFold>) -> i32 {
        self.0.level(fold)
    }
    fn print(&mut self, doc: &mut OwnedDoc, fold: Option<&PreviewFold>, level: i32) -> bool {
        self.0.print(&mut doc.writer(), fold, level)
    }
}

/// Lines 0-3 a block "a", 2-3 a block "a.c"; paths and a heading
fn outline_new() -> Outline {
    let mut o = Outline::new(TEXT);
    o.0.add_token(0, 1, PreviewStyle::Key);
    o.0.add_token(17, 26, PreviewStyle::Number); // crosses a line
    o.0.add_heading(0, 1, 1);
    o.set_path(0, "a");
    o.set_path(5, "a.b");
    o.set_path(5, "not kept");
    o.set_path(14, "a.c");
    o.set_path(28, "d");
    let a = o.add_block(0, 0, "a", 1, OutlineRows::Keys, 2, false);
    o.0.block(a).last = 3;
    o.add_block(2, 3, "a.c", 2, OutlineRows::Items, 1, true);
    o
}

fn fold_find<'a>(doc: &'a OwnedDoc, id: &str) -> Option<&'a PreviewFoldPoint> {
    doc.fold_find(id.as_bytes())
}

fn path_at(doc: &OwnedDoc, offset: i32) -> Option<&str> {
    doc.path_at(offset).and_then(|p| utf8(p))
}

fn lines() {
    let o = outline_new();
    assert_eq!(o.0.n_lines(), 5);
    assert_eq!(o.0.line_at(0), 0);
    assert_eq!(o.0.line_at(12), 2);
    assert_eq!(o.0.line_start(4), 25);
    let empty = Outline::new("");
    assert_eq!(empty.0.n_lines(), 1);
    let open = Outline::new("x\ny");
    assert_eq!(open.0.n_lines(), 2);
}

fn print() {
    let mut o = outline_new();
    let mut doc = OwnedDoc::new();
    assert_eq!(o.level(None), FOLD_OPEN);
    assert!(!o.print(&mut doc, None, FOLD_OPEN));
    assert_eq!(doc.text_str(), TEXT);
    assert_eq!(doc.folds().len(), 2);
    assert_eq!(fold_find(&doc, "a").expect("fold a").end, 24);
    assert_eq!(path_at(&doc, 7), Some("a.b"));
    assert_eq!(path_at(&doc, 30), Some("d"));
    let numbers = doc.spans().iter().filter(|s| s.style == PreviewStyle::Number).count();
    let headings = doc.spans().iter().filter(|s| s.style == PreviewStyle::Outline1).count();
    assert_eq!(numbers, 2); // one span per line
    assert_eq!(headings, 1);
}

fn folded() {
    let mut o = outline_new();
    let mut doc = OwnedDoc::new();
    o.print(&mut doc, None, 2);
    assert_eq!(doc.text_str(), "a:\n  b: 1\n  c: […  1 item\nd: é\n");
    assert!(fold_find(&doc, "a.c").expect("fold a.c").folded);
    let mut top = outline_new();
    let mut all = OwnedDoc::new();
    top.print(&mut all, None, 1);
    assert_eq!(all.text_str(), "a:  2 keys\nd: é\n");
    assert!(fold_find(&all, "a.c").is_none());
}

fn long() {
    let text = "x\n".repeat((TEXT_OUTLINE_MAX_LINES + 5) as usize);
    let mut o = Outline::new(&text);
    o.add_block(1, 6, "b", 1, OutlineRows::Keys, 5, false);
    assert_eq!(o.level(None), 1);
    let open = OwnedFold::new(FOLD_OPEN);
    assert_eq!(o.level(Some(open.get())), FOLD_OPEN);
    let mut doc = OwnedDoc::new();
    assert!(o.print(&mut doc, Some(open.get()), FOLD_OPEN));
    assert!(doc.text_str().contains("stopped after"));
}
