//! lsp_trust: the answers per project folder, exact, saved and read again,
//! merged with those saved by another window; a folder no group can be
//! named after kept for the session only; an unreadable file.

use crate::support::{tmp_dir, Suite};
use lookin::code::lsp_trust::LspTrust;

pub const SUITE: Suite =
    Suite { name: "lsp_trust", display: false, cases: &[("answers", answers), ("names", names)], ..Suite::BASE };

fn answers() {
    let dir = tmp_dir("lsp_trust_XXXXXX");
    let ini = dir.join("trust.ini");
    let mut t = LspTrust::load(&ini);
    assert_eq!(t.get(b"/src/a"), None);
    t.set(b"/src/a", true).unwrap();
    // Exactly this folder
    assert_eq!(t.get(b"/src/a"), Some(true));
    assert_eq!(t.get(b"/src/a/vendor"), None);
    assert_eq!(t.get(b"/src"), None);
    // Another window's answers are kept
    let mut other = LspTrust::load(&ini);
    other.set(b"/src/b", false).unwrap();
    t.set(b"/src/c", true).unwrap();
    let read = LspTrust::load(&ini);
    let got = [&b"/src/a"[..], b"/src/b", b"/src/c"].map(|r| read.get(r));
    assert_eq!(got, [Some(true), Some(false), Some(true)]);
    // Changed
    t.set(b"/src/a", false).unwrap();
    assert_eq!(LspTrust::load(&ini).get(b"/src/a"), Some(false));
    // Not a yes
    std::fs::write(&ini, "[/src/a]\nlanguage_server=perhaps\n[/src/b]\n").unwrap();
    assert_eq!(LspTrust::load(&ini).get(b"/src/a"), None);
    std::fs::write(&ini, "not a key file").unwrap();
    assert_eq!(LspTrust::load(&ini).get(b"/src/a"), None);
    std::fs::remove_dir_all(&dir).unwrap();
}

fn names() {
    let dir = tmp_dir("lsp_trust_XXXXXX");
    let ini = dir.join("trust.ini");
    let mut t = LspTrust::load(&ini);
    let odd: [&[u8]; 3] = [b"/src/a]\n[/src/b", b"/src/\xff", b"/src/[x]"];
    for root in odd {
        t.set(root, true).unwrap();
        assert_eq!(t.get(root), Some(true));
    }
    t.set("/src/été #1 = x".as_bytes(), true).unwrap();
    let read = LspTrust::load(&ini);
    for root in odd {
        assert_eq!(read.get(root), None);
    }
    assert_eq!(read.get(b"/src/b"), None);
    assert_eq!(read.get("/src/\u{fffd}".as_bytes()), None);
    assert_eq!(read.get("/src/été #1 = x".as_bytes()), Some(true));
    std::fs::remove_dir_all(&dir).unwrap();
}
