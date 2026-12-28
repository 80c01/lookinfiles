//! project_trust: the answers per project folder, exact, saved and read again,
//! merged with those saved by another window; a folder no group can be
//! named after kept for the session only; an unreadable file.

use crate::support::{tmp_dir, Suite};
use lookin::core::project_trust::{ProjectTrust, Trusted};

pub const SUITE: Suite =
    Suite { name: "project_trust", display: false, cases: &[("answers", answers), ("names", names)], ..Suite::BASE };

fn answers() {
    let dir = tmp_dir("project_trust_XXXXXX");
    let ini = dir.join("trust.ini");
    let mut t = ProjectTrust::load(&ini);
    assert_eq!(t.get(b"/src/a", Trusted::LanguageServer), None);
    t.set(b"/src/a", Trusted::LanguageServer, true).unwrap();
    // Exactly this folder
    assert_eq!(t.get(b"/src/a", Trusted::LanguageServer), Some(true));
    assert_eq!(t.get(b"/src/a/vendor", Trusted::LanguageServer), None);
    assert_eq!(t.get(b"/src", Trusted::LanguageServer), None);
    // Another window's answers are kept
    let mut other = ProjectTrust::load(&ini);
    other.set(b"/src/b", Trusted::LanguageServer, false).unwrap();
    t.set(b"/src/c", Trusted::LanguageServer, true).unwrap();
    let read = ProjectTrust::load(&ini);
    let got = [&b"/src/a"[..], b"/src/b", b"/src/c"].map(|r| read.get(r, Trusted::LanguageServer));
    assert_eq!(got, [Some(true), Some(false), Some(true)]);
    // Changed
    t.set(b"/src/a", Trusted::LanguageServer, false).unwrap();
    assert_eq!(ProjectTrust::load(&ini).get(b"/src/a", Trusted::LanguageServer), Some(false));
    // Each program has its own answer
    t.set(b"/src/a", Trusted::Latexmkrc, true).unwrap();
    let read = ProjectTrust::load(&ini);
    let got = [Trusted::LanguageServer, Trusted::Latexmkrc, Trusted::Python].map(|w| read.get(b"/src/a", w));
    assert_eq!(got, [Some(false), Some(true), None]);
    assert_eq!(read.folders(b"/src/", Trusted::Latexmkrc), [(b"a".to_vec(), true)]);
    // Not a yes
    std::fs::write(&ini, "[/src/a]\nlanguage_server=perhaps\n[/src/b]\n").unwrap();
    assert_eq!(ProjectTrust::load(&ini).get(b"/src/a", Trusted::LanguageServer), None);
    std::fs::write(&ini, "not a key file").unwrap();
    assert_eq!(ProjectTrust::load(&ini).get(b"/src/a", Trusted::LanguageServer), None);
    std::fs::remove_dir_all(&dir).unwrap();
}

fn names() {
    let dir = tmp_dir("project_trust_XXXXXX");
    let ini = dir.join("trust.ini");
    let mut t = ProjectTrust::load(&ini);
    let odd: [&[u8]; 3] = [b"/src/a]\n[/src/b", b"/src/\xff", b"/src/[x]"];
    for root in odd {
        t.set(root, Trusted::LanguageServer, true).unwrap();
        assert_eq!(t.get(root, Trusted::LanguageServer), Some(true));
    }
    t.set("/src/été #1 = x".as_bytes(), Trusted::LanguageServer, true).unwrap();
    let read = ProjectTrust::load(&ini);
    for root in odd {
        assert_eq!(read.get(root, Trusted::LanguageServer), None);
    }
    assert_eq!(read.get(b"/src/b", Trusted::LanguageServer), None);
    assert_eq!(read.get("/src/\u{fffd}".as_bytes(), Trusted::LanguageServer), None);
    assert_eq!(read.get("/src/été #1 = x".as_bytes(), Trusted::LanguageServer), Some(true));
    std::fs::remove_dir_all(&dir).unwrap();
}
