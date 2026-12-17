//! diff_view: unified diff summary and colours.

use crate::support::garray::items;
use crate::support::preview_doc::Doc;
use crate::support::{borrowed, Suite};
use lookin::formats::diff_view::{diff_summarize, diff_summary_free, diff_view_append, DiffFileStat, DiffSummary};
use lookin::preview::preview_doc::{STYLE_ADDED, STYLE_DIM, STYLE_FILE, STYLE_HUNK, STYLE_PLAIN, STYLE_REMOVED};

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

/// A summary (None: not a diff), freed with it
struct Summary(*mut DiffSummary);

impl Drop for Summary {
    fn drop(&mut self) {
        // SAFETY: a summary of diff_summarize(), freed once
        unsafe { diff_summary_free(self.0) };
    }
}

impl Summary {
    fn get(&self) -> &DiffSummary {
        // SAFETY: a live summary
        unsafe { &*self.0 }
    }
    fn files(&self) -> &[DiffFileStat] {
        // SAFETY: a GArray of DiffFileStat the summary keeps
        unsafe { items(self.get().files.cast()) }
    }
    fn path(&self, i: usize) -> Option<&str> {
        // SAFETY: a string the summary keeps
        unsafe { borrowed(self.files()[i].path) }
    }
}

/// diff_summarize() reads the text up to its NUL (as the C did, whatever
/// len says): the text is given NUL-terminated, as the C literals and
/// g_file_get_contents() were
fn summarize(text: &[u8]) -> Option<Summary> {
    let mut z = text.to_vec();
    z.push(0);
    // SAFETY: z holds len bytes and a NUL
    let s = unsafe { diff_summarize(z.as_ptr().cast(), text.len()) };
    (!s.is_null()).then(|| Summary(s))
}

fn summary_git_patch() {
    let text = read_fixture("fix-parser.patch");
    let s = summarize(&text).expect("a summary");
    // SAFETY: a string the summary keeps
    assert_eq!(unsafe { borrowed(s.get().subject) }, Some("[PATCH] Fix the parser on empty input"));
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
    let del = "diff --git a/gone.c b/gone.c\ndeleted file mode 100644\n--- a/gone.c\n+++ /dev/null\n@@ -1 +0,0 @@\n-int x;\n";
    let d = summarize(del.as_bytes()).expect("a summary");
    assert_eq!(d.path(0), Some("gone.c"));
    // Binary
    let bin = "diff --git a/i.png b/i.png\nindex 1..2 100644\nBinary files a/i.png and b/i.png differ\n";
    let b = summarize(bin.as_bytes());
    assert!(b.is_some());
    assert!(b.unwrap().files()[0].binary != 0);
}

fn not_a_diff() {
    let text = "just some text\n--- a list\n";
    assert!(summarize(text.as_bytes()).is_none());
    let doc = Doc::new();
    // SAFETY: a live document, text holds len bytes
    assert!(unsafe { diff_view_append(doc.ptr(), text.as_ptr().cast(), text.len()) } == 0);
    assert_eq!(doc.text().len(), 0);
}

/// Style of the line that starts with prefix
fn line_style(doc: &Doc, prefix: &str) -> i32 {
    let text = doc.text();
    let at = text.find(prefix).expect("prefix in the text");
    let offset = text[..at].chars().count() as i32;
    doc.spans().iter().find(|s| s.start == offset).map_or(STYLE_PLAIN, |s| s.style)
}

fn styles() {
    let text = read_fixture("fix-parser.patch");
    let doc = Doc::new();
    // SAFETY: a live document, text holds len bytes
    assert!(unsafe { diff_view_append(doc.ptr(), text.as_ptr().cast(), text.len()) } != 0);
    assert!(doc.text().starts_with("[PATCH] Fix the parser on empty input\n2 files changed, +4 −2\n"));
    assert_eq!(line_style(&doc, "@@ -10,7"), STYLE_HUNK);
    assert_eq!(line_style(&doc, "+    if (len == 0)"), STYLE_ADDED);
    assert_eq!(line_style(&doc, "--- this removed"), STYLE_REMOVED);
    assert_eq!(line_style(&doc, "diff --git a/src"), STYLE_FILE);
    assert_eq!(line_style(&doc, "index 1a2b3c4"), STYLE_DIM);
    assert_eq!(line_style(&doc, "         i++;"), STYLE_PLAIN);
}
