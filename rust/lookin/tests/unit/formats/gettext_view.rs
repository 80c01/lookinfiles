//! gettext_view: .po and .mo catalogs.

use crate::support::preview_doc::DocRead;
use crate::support::utf8::utf8;
use crate::support::Suite;
use lookin::formats::gettext_view::{gettext_parse_mo, gettext_parse_po, gettext_view_append, header_field, Catalog};
use lookin::preview::preview_doc::OwnedDoc;

pub const SUITE: Suite =
    Suite { name: "gettext_view", display: false, cases: &[("po", po), ("mo", mo)], ..Suite::BASE };

fn field(c: &Catalog, name: &str) -> Option<String> {
    header_field(c.header.as_deref(), name.as_bytes()).map(|v| String::from_utf8(v).unwrap())
}

fn s(v: &[u8]) -> &str {
    std::str::from_utf8(v).unwrap()
}

fn po() {
    let text = std::fs::read("tests/fixtures/preview/fr.po").unwrap();
    let c = gettext_parse_po(&text).expect("a catalog");
    assert_eq!(c.messages.len(), 5);
    assert_eq!(s(&c.messages[0].id), "Open");
    assert_eq!(s(&c.messages[0].translation), "Ouvrir");
    assert_eq!(utf8(&c.messages[1].context), Some("menu"));
    assert_eq!(s(&c.messages[1].translation), "Fichier");
    assert!(c.messages[2].fuzzy);
    assert!(!c.messages[3].fuzzy);
    assert_eq!(utf8(&c.messages[3].plural), Some("%d files"));
    assert_eq!(s(&c.messages[3].translation), "%d fichier");
    assert_eq!(s(&c.messages[4].id), "A long message on two lines");
    assert_eq!(s(&c.messages[4].translation), "");
    assert_eq!(field(&c, "Language").as_deref(), Some("fr"));
    let mut doc = OwnedDoc::new();
    gettext_view_append(&mut doc.writer(), &c);
    assert!(doc.text_str().contains("Translator     Ada Lovelace <ada@example.org>"));
    assert!(doc.text_str().contains("3 translated, 1 fuzzy, 1 untranslated"));
    assert!(doc.text_str().contains("File [menu]"));
    assert!(doc.text_str().contains("Aperçu (fuzzy)"));
    assert_eq!(gettext_parse_po(b"# nothing\n").err().as_deref(), Some(&b"no messages"[..]));
}

fn mo() {
    let data = std::fs::read("tests/fixtures/preview/fr.mo").unwrap();
    let c = gettext_parse_mo(&data).expect("a catalog");
    assert_eq!(c.messages.len(), 3);
    assert_eq!(s(&c.messages[0].id), "%d file");
    assert_eq!(utf8(&c.messages[0].plural), Some("%d files"));
    assert_eq!(s(&c.messages[0].translation), "%d fichier");
    assert_eq!(utf8(&c.messages[2].context), Some("menu"));
    assert_eq!(field(&c, "Plural-Forms").as_deref(), Some("nplurals=2; plural=(n > 1);"));
    assert_eq!(gettext_parse_mo(b"nope").err().as_deref(), Some(&b"not a gettext catalog"[..]));
    // Truncated tables stop early
    let cut = gettext_parse_mo(&data[..40]).expect("a catalog");
    assert_eq!(cut.messages.len(), 0);
}
