//! diff_view: unified diff summary and colours.

use crate::support::preview_doc::DocRead;
use crate::support::utf8::utf8;
use crate::support::Suite;
use lookin::formats::diff_view::{diff_summarize, diff_view_append, DiffFileStat, DiffSummary};
use lookin::preview::preview_doc::OwnedDoc;
use lookin::preview::preview_doc::PreviewStyle;

pub const SUITE: Suite = Suite {
    name: "diff_view",
    display: false,
    cases: &[
        ("summary_git_patch", summary_git_patch),
        ("summary_plain_diff", summary_plain_diff),
        ("not_a_diff", not_a_diff),
        ("styles", styles),
    ],
    ..Suite::BASE
};

fn read_fixture(name: &str) -> Vec<u8> {
    std::fs::read(std::path::Path::new("tests/fixtures/preview").join(name)).unwrap()
}

/// A summary
struct Summary(DiffSummary);

impl Summary {
    fn get(&self) -> &DiffSummary {
        &self.0
    }
    fn files(&self) -> &[DiffFileStat] {
        &self.0.files
    }
    fn path(&self, i: usize) -> Option<&str> {
        utf8(&self.files()[i].path)
    }
}

fn summarize(text: &[u8]) -> Option<Summary> {
    diff_summarize(text).map(Summary)
}

fn summary_git_patch() {
    let text = read_fixture("fix-parser.patch");
    let s = summarize(&text).expect("a summary");
    assert_eq!(utf8(&s.get().subject), Some("[PATCH] Fix the parser on empty input"));
    assert_eq!(s.files().len(), 2);
    let f = &s.files()[0];
    assert_eq!(s.path(0), Some("src/parser.c"));
    // The removed "--- ..." line inside the hunk is counted, not a header
    assert_eq!(f.added, 4);
    assert_eq!(f.removed, 2);
    assert_eq!(s.path(1), Some("tests/empty"));
    assert_eq!(s.get().added, 4);
    assert_eq!(s.get().removed, 2);
}

fn summary_plain_diff() {
    let text = "--- old/a.txt\t2026-01-01\n+++ new/a.txt\t2026-01-02\n@@ -1 +1,2 @@\n-x\n+y\n+z\n";
    let s = summarize(text.as_bytes()).expect("a summary");
    assert_eq!(s.files().len(), 1);
    assert_eq!(s.path(0), Some("new/a.txt"));
    assert_eq!(s.get().added, 2);
    assert_eq!(s.get().removed, 1);
    // Deleted file: the old path is kept
    let del =
        "diff --git a/gone.c b/gone.c\ndeleted file mode 100644\n--- a/gone.c\n+++ /dev/null\n@@ -1 +0,0 @@\n-int x;\n";
    let d = summarize(del.as_bytes()).expect("a summary");
    assert_eq!(d.path(0), Some("gone.c"));
    // Binary
    let bin = "diff --git a/i.png b/i.png\nindex 1..2 100644\nBinary files a/i.png and b/i.png differ\n";
    let b = summarize(bin.as_bytes());
    assert!(b.is_some());
    assert!(b.unwrap().files()[0].binary);
}

fn not_a_diff() {
    let text = "just some text\n--- a list\n";
    assert!(summarize(text.as_bytes()).is_none());
    let mut doc = OwnedDoc::new();
    assert!(!diff_view_append(&mut doc.writer(), text.as_bytes()));
    assert_eq!(doc.text().len(), 0);
}

/// Style of the line that starts with prefix
fn line_style(doc: &OwnedDoc, prefix: &str) -> PreviewStyle {
    let text = doc.text_str();
    let at = text.find(prefix).expect("prefix in the text");
    let offset = text[..at].chars().count() as i32;
    doc.spans().iter().find(|s| s.start == offset).map_or(PreviewStyle::Plain, |s| s.style)
}

fn styles() {
    let text = read_fixture("fix-parser.patch");
    let mut doc = OwnedDoc::new();
    assert!(diff_view_append(&mut doc.writer(), &text));
    assert!(doc.text_str().starts_with("[PATCH] Fix the parser on empty input\n2 files changed, +4 −2\n"));
    assert_eq!(line_style(&doc, "@@ -10,7"), PreviewStyle::Hunk);
    assert_eq!(line_style(&doc, "+    if (len == 0)"), PreviewStyle::Added);
    assert_eq!(line_style(&doc, "--- this removed"), PreviewStyle::Removed);
    assert_eq!(line_style(&doc, "diff --git a/src"), PreviewStyle::File);
    assert_eq!(line_style(&doc, "index 1a2b3c4"), PreviewStyle::Dim);
    assert_eq!(line_style(&doc, "         i++;"), PreviewStyle::Plain);
}
