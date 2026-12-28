//! har_view: the requests of a recording of a browser.

use crate::support::Suite;
use lookin::formats::har_view::{har_parse, har_view_append};
use lookin::preview::preview_doc::{OwnedDoc, TableSort, TableView};

pub const SUITE: Suite = Suite {
    name: "har_view",
    display: false,
    cases: &[("parse", parse), ("table", table), ("damaged", damaged)],
    ..Suite::BASE
};

fn fixture() -> Vec<u8> {
    std::fs::read("tests/fixtures/preview/site.har").unwrap()
}

fn show(view: Option<&TableView>) -> String {
    let mut doc = OwnedDoc::new();
    har_view_append(&mut doc.writer(), &fixture(), view).unwrap();
    doc.into_inner().text
}

fn parse() {
    let e = har_parse(&fixture()).unwrap();
    assert_eq!(e.len(), 3);
    assert_eq!((e[0].method.as_str(), e[0].url.as_str()), ("GET", "https://example.com/"));
    assert_eq!((e[0].status, e[0].mime.as_str(), e[0].size, e[0].time), (200, "text/html", Some(1256), Some(84.2)));
    assert_eq!((e[2].status, e[2].size), (0, None)); // no answer, -1 bytes
}

fn table() {
    let text = show(None);
    let first_line = text.lines().next().unwrap().replace('\u{a0}', " ");
    assert_eq!(first_line, "Network recording · 3 requests · 6.3 kB · 2 failed");
    let first = |t: &str| t.lines().find(|l| l.contains("https://")).unwrap().to_owned();
    assert!(first(&text).contains("GET") && first(&text).contains("1256"));
    let mut view = TableView::default();
    view.set_sort(0, Some(TableSort { column: 3, descending: true }));
    assert!(first(&show(Some(&view))).contains("5000"));
    let view = TableView { filter: "logo".into(), ..Default::default() };
    assert_eq!(show(Some(&view)).matches("https://").count(), 1);
}

fn damaged() {
    for bad in ["", "{}", "[1]", r#"{"log":{}}"#, r#"{"log":{"entries":[]}}"#, r#"{"log":{"entries":3}}"#] {
        assert!(har_parse(bad.as_bytes()).is_err(), "{bad}");
    }
    // Sizes that no file has
    let huge = r#"{"response":{"content":{"size":1e30}}}"#;
    let huge = format!(r#"{{"log":{{"entries":[{huge},{huge}]}}}}"#);
    assert!(har_view_append(&mut OwnedDoc::new().writer(), huge.as_bytes(), None).is_ok());
    let e = har_parse(br#"{"log":{"entries":[{}, 1, {"request":"x","response":[],"time":"a"}]}}"#).unwrap();
    assert!(e.iter().all(|e| e.status == 0 && e.url.is_empty()));
}
