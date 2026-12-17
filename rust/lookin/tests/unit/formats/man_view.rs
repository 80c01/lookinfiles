//! man_view: roff man pages.

use crate::support::preview_doc::Doc;
use crate::support::{owned, Suite};
use lookin::formats::man_view::{man_view_append, man_view_plain};
use lookin::preview::preview_doc::{STYLE_BOLD, STYLE_ITALIC, STYLE_SECTION};

pub const SUITE: Suite =
    Suite { name: "man_view", display: false, cases: &[("plain", plain), ("page", page), ("not_roff", not_roff)], ..Suite::BASE };

fn plain() {
    let line = c"\\fBbold\\fR \\- \\(em \\(bu \\[u00E9] \\e \\&. \\*(lqq\\*(rq \\s-1SMALL\\s0";
    // SAFETY: a C string; the result is handed over
    let s = unsafe { owned(man_view_plain(line.as_ptr())) };
    assert_eq!(s.as_deref(), Some("bold - — • é \\ . “q” SMALL"));
}

fn page() {
    let text = std::fs::read("tests/fixtures/preview/lookin.1").unwrap();
    let doc = Doc::new();
    // SAFETY: a live document, text holds len bytes
    assert!(unsafe { man_view_append(doc.ptr(), text.as_ptr().cast(), text.len()) } != 0);
    let out = doc.text();
    assert!(out.starts_with("LOOKIN(1)   User Commands\nLookin 1.4 · 2026-10-29\n\nNAME\nlookin - look in your files\n"));
    // Filled paragraphs: lines joined
    assert!(out.contains("Lookin is a file explorer that previews files in a blink. It shows “most” formats — text, images, archives.\n"));
    assert!(out.contains("\nlookin [-f] [-s WxH] [directory]\n"));
    // Tagged paragraphs: tag line, then the body
    assert!(out.contains("\n-f, --fullscreen\nStart in full screen.\n"));
    assert!(out.contains("Window size, e.g. 1920x1080.\n"));
    // No-fill block keeps its lines
    assert!(out.contains("lookin ~/projects\nlookin -s 1280x800 .\n"));
    assert!(out.contains("\n•\nFirst item.\n"));
    assert!(out.contains("ls(1), file(1)"));
    assert_eq!(doc.styled_text(STYLE_SECTION, 0).as_deref(), Some("NAME"));
    assert_eq!(doc.styled_text(STYLE_SECTION, 4).as_deref(), Some("Examples"));
    assert_eq!(doc.styled_text(STYLE_BOLD, 0).as_deref(), Some("lookin"));
    assert_eq!(doc.styled_text(STYLE_ITALIC, 0).as_deref(), Some("WxH"));
}

fn not_roff() {
    let doc = Doc::new();
    // SAFETY: a live document, 11 bytes
    assert!(unsafe { man_view_append(doc.ptr(), c"plain text\n".as_ptr(), 11) } == 0);
    assert_eq!(doc.text().len(), 0);
}
