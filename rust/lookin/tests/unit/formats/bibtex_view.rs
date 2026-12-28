//! bibtex_view: bibliographies.

use crate::support::Suite;
use lookin::formats::bibtex_view::{bibtex_parse, bibtex_plain, bibtex_view_append};
use lookin::preview::preview_doc::{OwnedDoc, TableView};

pub const SUITE: Suite = Suite {
    name: "bibtex_view",
    display: false,
    cases: &[("parse", parse), ("plain", plain), ("table", table), ("damaged", damaged)],
    ..Suite::BASE
};

const SAMPLE: &str = r#"Written by me@example.org
@string{acm = "ACM Press"}
@comment{ @article{no, title={x}} }
@Article{knuth84,
  author = {Knuth, Donald E.},
  title  = "Literate {P}rogramming, a {\"o}verview",
  journal = acm # { Journal},
  year = 1984, month = may
}
@book(lamport94, title={{\LaTeX}: A System}, author={Leslie Lamport and Andr\'e Dupont and X Y}, year={1994})
@misc{empty}
"#;

fn parse() {
    let e = bibtex_parse(SAMPLE);
    assert_eq!(e.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(), ["knuth84", "lamport94", "empty"]);
    assert_eq!(e[0].kind, "article");
    let field = |n: usize, name: &str| e[n].fields.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
    assert_eq!(field(0, "journal"), Some("ACM Press Journal"));
    assert_eq!(field(0, "year"), Some("1984"));
    assert_eq!(field(0, "month"), Some("5"));
    assert_eq!(field(1, "title"), Some("{\\LaTeX}: A System"));
    assert!(e[2].fields.is_empty());
}

fn plain() {
    for (tex, text) in [
        ("{\\\"o}verview", "överview"),
        ("Andr\\'e", "André"),
        ("Fran{\\c{c}}ois", "François"),
        ("na\\\"{\\i}ve", "naïve"),
        ("Stra{\\ss}e", "Straße"),
        ("A \\& B~C", "A & B C"),
        ("pages 1--10", "pages 1–10"),
        ("two\n   lines", "two lines"),
        ("\\emph{x} y", "x y"),
        ("\\", ""),
    ] {
        assert_eq!(bibtex_plain(tex), text, "{tex}");
    }
}

fn shown(view: Option<&TableView>) -> String {
    let mut doc = OwnedDoc::new();
    bibtex_view_append(&mut doc.writer(), SAMPLE.as_bytes(), view, None).unwrap();
    String::from_utf8(doc.text().to_vec()).unwrap()
}

fn table() {
    let text = shown(None);
    for part in ["3 references", "Knuth", "Literate Programming, a överview", "Lamport et al.", "1994"] {
        assert!(text.contains(part), "{part} in {text}");
    }
    assert!(text.find("knuth84") < text.find("lamport94"));
    let filtered = shown(Some(&TableView { filter: "LAMPORT".into(), ..Default::default() }));
    assert!(filtered.contains("lamport94") && !filtered.contains("knuth84"), "{filtered}");
    let mut view = TableView::default();
    view.cycle(0, 3);
    view.cycle(0, 3);
    let sorted = shown(Some(&view));
    assert!(sorted.find("lamport94") < sorted.find("knuth84"), "{sorted}");
}

fn damaged() {
    for text in
        ["", "@", "@a", "@a{", "@a{k,", "@a{k, b", "@a{k, b=", "@a{k, b={", "@a{k, =,,}", "@a{k, b=#}", "é@é{é, é=é"]
    {
        let _ = bibtex_parse(text);
    }
    // An entry left open does not take the next one
    let open = bibtex_parse("@a{k, x={1}\n@b{l, y={2}}");
    assert_eq!(open.len(), 2);
    for (at, _) in SAMPLE.char_indices() {
        let _ = bibtex_parse(&SAMPLE[at..]);
        let _ = bibtex_view_append(&mut OwnedDoc::new().writer(), &SAMPLE.as_bytes()[..at], None, None);
    }
    assert!(bibtex_view_append(&mut OwnedDoc::new().writer(), b"no entry", None, None).is_err());
}
