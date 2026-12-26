//! json_view: tolerant JSON pretty-printing.

use crate::support::preview_doc::{fold_id, Doc, Fold};
use crate::support::Suite;
use lookin::core::parse_error::ParseError;
use lookin::formats::json_view::{
    json_view_append, json_view_append_folded, json_view_build_tree, JsonValue, JsonViewInfo, ARRAY, OBJECT,
};
use lookin::preview::preview_doc::PreviewStyle;
use lookin::preview::preview_doc::{PreviewFold, PreviewFoldPoint, FOLD_OPEN};

pub const SUITE: Suite = Suite {
    name: "json_view",
    display: false,
    cases: &[
        ("pretty", pretty_case),
        ("styles", styles),
        ("tolerant", tolerant),
        ("lines", lines),
        ("errors", errors),
        ("deep_and_long", deep_and_long),
        ("values", values),
        ("fold_points", fold_points),
        ("paths", paths),
        ("folded", folded),
        ("auto_level", auto_level),
        ("cut", cut),
        ("tree", tree),
        ("value_to_json", value_to_json),
    ],
    ..Suite::BASE
};

// formats/json_view.rs, preview/preview_doc.rs
const JSON_VIEW_MAX_LINES: usize = 10000;

/// The result of a view: true when it worked, the info and the error kept
fn done(
    result: Result<JsonViewInfo, ParseError>,
    info: Option<&mut JsonViewInfo>,
    error: Option<&mut Option<String>>,
) -> bool {
    match result {
        Ok(i) => {
            if let Some(info) = info {
                *info = i;
            }
            true
        }
        Err(m) => {
            if let Some(e) = error {
                *e = Some(m.message().to_string());
            }
            false
        }
    }
}

fn append(doc: &mut Doc, json: &[u8], info: Option<&mut JsonViewInfo>, error: Option<&mut Option<String>>) -> bool {
    done(json_view_append(&mut doc.writer(), json), info, error)
}

fn append_folded(
    doc: &mut Doc,
    json: &[u8],
    cut: bool,
    fold: Option<&PreviewFold>,
    info: Option<&mut JsonViewInfo>,
    error: Option<&mut Option<String>>,
) -> bool {
    done(json_view_append_folded(&mut doc.writer(), json, cut, fold), info, error)
}

fn build_tree(doc: &mut Doc, json: &[u8], fold: Option<&PreviewFold>, error: Option<&mut Option<String>>) -> bool {
    done(
        json_view_build_tree(&mut doc.writer(), json, false, fold, None).map(|()| JsonViewInfo::default()),
        None,
        error,
    )
}

fn pretty(json: &str, info: Option<&mut JsonViewInfo>) -> String {
    let mut doc = Doc::new();
    let mut error = None;
    let ok = append(&mut doc, json.as_bytes(), info, Some(&mut error));
    assert_eq!(error, None);
    assert!(ok);
    doc.text().to_string()
}

fn pretty_case() {
    let mut info = JsonViewInfo::default();
    let out = pretty("{\"a\":1,\"b\":[1,2,3],\"c\":{\"d\":null,\"e\":\"x\\\"y\"},\"f\":[],\"g\":{}}", Some(&mut info));
    assert_eq!(
        out,
        "{\n\
         \x20 \"a\": 1,\n\
         \x20 \"b\": [1, 2, 3],\n\
         \x20 \"c\": {\n\
         \x20   \"d\": null,\n\
         \x20   \"e\": \"x\\\"y\"\n\
         \x20 },\n\
         \x20 \"f\": [],\n\
         \x20 \"g\": {}\n\
         }\n"
    );
    assert_eq!(info.root, b'{');
    assert_eq!(info.n_root_items, 5);
    assert!(!info.lines);
}

fn styles() {
    let mut doc = Doc::new();
    assert!(append(&mut doc, &b"{\"k\": true}"[..11], None, None));
    let mut key = false;
    let mut keyword = false;
    for s in doc.spans() {
        key |= s.style == PreviewStyle::Key && s.end - s.start == 3;
        keyword |= s.style == PreviewStyle::Keyword && s.end - s.start == 4;
    }
    assert!(key);
    assert!(keyword);
}

fn tolerant() {
    // Comments, trailing commas, unquoted keys, single quotes (JSONC / JSON5)
    let out = pretty("// settings\n{\n  /* c */ name: 'x', \"n\": -1.5e3, \"list\": [1,],\n}", None);
    assert_eq!(out, "{\n  name: 'x',\n  \"n\": -1.5e3,\n  \"list\": [1]\n}\n");
}

fn lines() {
    let mut info = JsonViewInfo::default();
    let out = pretty("{\"a\":1}\n{\"a\":2}\n\n[3]\n", Some(&mut info));
    assert!(info.lines);
    assert_eq!(info.n_values, 3);
    assert_eq!(out, "{\n  \"a\": 1\n}\n\n{\n  \"a\": 2\n}\n\n[3]\n");
}

fn errors() {
    const BAD: &[&str] = &["{\"a\" 1}", "[1, 2", "{\"a\": tru}", "", "{} x", "[\"open]"];
    for bad in BAD {
        let mut doc = Doc::new();
        let mut error = None;
        assert!(!append(&mut doc, bad.as_bytes(), None, Some(&mut error)), "{bad}");
        assert!(error.is_some());
        assert_eq!(doc.text().len(), 0);
    }
    let mut doc = Doc::new();
    let mut error = None;
    append(&mut doc, &b"{\n  \"a\": 1\n  \"b\": 2\n}"[..21], None, Some(&mut error));
    assert_eq!(error.as_deref(), Some("line 3, column 3: expected , or }"));
}

fn deep_and_long() {
    let deep = "[".repeat(1000);
    let mut doc = Doc::new();
    assert!(!append(&mut doc, deep.as_bytes(), None, None));

    let mut big = String::from("[");
    for i in 0..JSON_VIEW_MAX_LINES * 2 {
        big.push_str(&format!("{}{{\"i\": {}}}", if i > 0 { "," } else { "" }, i));
    }
    big.push(']');
    let mut out = Doc::new();
    assert!(append(&mut out, big.as_bytes(), None, None));
    assert!(out.text().contains("stopped after"));
}

fn parse(text: &[u8]) -> Result<Box<JsonValue>, String> {
    JsonValue::parse(text).map_err(|m| m.message().to_string())
}

fn string(v: Option<Vec<u8>>) -> Option<String> {
    v.map(|v| String::from_utf8(v).unwrap())
}

fn values() {
    let text = "{\"cells\": [{\"source\": [\"a\\n\", \"b \\u00e9\\ud83d\\ude00\"]}], n: 2.5, 'q': true}";
    let root = parse(text.as_bytes()).unwrap();
    assert_eq!(root.kind(), OBJECT);
    assert_eq!(root.len(), 3);
    let cells = root.get(b"cells").unwrap();
    assert_eq!(cells.kind(), ARRAY);
    let cell = cells.item(0).unwrap();
    assert_eq!(string(cell.get(b"source").unwrap().text()).as_deref(), Some("a\nb é😀"));
    assert_eq!(root.get(b"n").unwrap().number(), 2.5);
    assert_eq!(string(root.get(b"q").unwrap().string()).as_deref(), Some("true"));
    assert_eq!(string(cells.item(0).and_then(JsonValue::key_text)), None);
    assert_eq!(string(root.item(2).and_then(JsonValue::key_text)).as_deref(), Some("q"));
    assert!(root.get(b"missing").is_none());
    assert!(cells.item(5).is_none());
    assert_eq!(parse(b"{\"n\": 3, \"m\": -1, \"s\": \"4\"}").unwrap().whole_member(b"n"), 3);
    assert_eq!(parse(b"{\"n\": 3, \"m\": -1, \"s\": \"4\"}").unwrap().whole_member(b"m"), -1);
    assert_eq!(parse(b"{\"n\": 3, \"m\": -1, \"s\": \"4\"}").unwrap().whole_member(b"s"), -1);
    assert!(parse(&b"[1,"[..3]).is_err());
    assert_eq!(parse(b"[1] x").err().as_deref(), Some("line 1, column 5: unexpected text after the value"));
}

/// Text of a fold point
fn fold_text(doc: &Doc, point: &PreviewFoldPoint) -> String {
    doc.text().chars().skip(point.start as usize).take((point.end - point.start) as usize).collect()
}

fn offset_of(doc: &Doc, text: &str) -> i32 {
    let at = doc.text().find(text).expect("text in the document");
    doc.text()[..at].chars().count() as i32
}

fn fold_points() {
    let json = "{\"a\": {\"b\": [{\"c\": 1}, 2]}, \"odd key\": {\"x\": 1}, \"s\": [1, 2]}";
    let mut doc = Doc::new();
    assert!(append_folded(&mut doc, json.as_bytes(), false, None, None, None));
    // Blocks only: not the one-line array "s"
    let ids = ["$.a.b[0]", "$.a.b", "$.a", "$[\"odd key\"]", "$"];
    assert_eq!(doc.folds().len(), ids.len());
    for (point, id) in doc.folds().iter().zip(ids) {
        assert_eq!(fold_id(point), Some(id));
        assert!(!point.folded);
    }
    let b = fold_text(&doc, doc.fold_find("$.a.b").unwrap());
    assert_eq!(b, "    \"b\": [\n      {\n        \"c\": 1\n      },\n      2\n    ]");
    // A line of values belongs to its block
    let two = offset_of(&doc, "      2");
    let at = doc.fold_at(two).unwrap();
    assert_eq!(fold_id(at), Some("$.a.b"));
    // The members of the outer object go to the tagbar, without quotes
    let mut outline = 0;
    let chars: Vec<char> = doc.text().chars().collect();
    for span in doc.spans() {
        if span.style == PreviewStyle::Outline1 {
            outline += 1;
            assert_eq!(chars[span.start as usize - 1], '"');
        }
    }
    assert_eq!(outline, 3);
}

fn n_chars(doc: &Doc) -> i32 {
    doc.text().chars().count() as i32
}

fn paths() {
    let json = "{\"a\": {\"b\": [{\"c\": 1}, \"é\"]}, \"odd key\": true, s: [1, 2]}";
    let mut doc = Doc::new();
    assert!(append_folded(&mut doc, json.as_bytes(), false, None, None, None));
    assert_eq!(doc.path_of("{\n"), Some("$"));
    assert_eq!(doc.path_of("\"a\""), Some("$.a"));
    assert_eq!(doc.path_of("\"b\""), Some("$.a.b"));
    assert_eq!(doc.path_of("      {"), Some("$.a.b[0]"));
    assert_eq!(doc.path_of("\"c\""), Some("$.a.b[0].c"));
    assert_eq!(doc.path_of("      }"), Some("$.a.b[0]"));
    assert_eq!(doc.path_of("\"é\""), Some("$.a.b[1]"));
    assert_eq!(doc.path_of("    ]"), Some("$.a.b"));
    assert_eq!(doc.path_of("\"odd key\""), Some("$[\"odd key\"]"));
    assert_eq!(doc.path_of("s: [1, 2]"), Some("$.s"));
    assert_eq!(doc.path_of("\n}\n"), Some("$.s")); // the newline, then the closing line
    assert_eq!(doc.path_at(n_chars(&doc) - 2), Some("$"));
}

fn folded() {
    let json = "{\"a\": {\"b\": {\"c\": 1}}, \"l\": [{\"x\": 1}, {\"y\": 2}]}";
    let mut fold = Fold::new(1);
    let mut doc = Doc::new();
    assert!(append_folded(&mut doc, json.as_bytes(), false, Some(fold.get()), None, None));
    assert_eq!(doc.text(), "{\n  \"a\": {…}  1 key,\n  \"l\": […]  2 items\n}\n");
    assert!(doc.fold_find("$.a").unwrap().folded);
    assert!(doc.fold_find("$.a.b").is_none());

    // Opened by hand against the level, then a block in it folded
    fold.toggle("$.l");
    let mut open = Doc::new();
    assert!(append_folded(&mut open, json.as_bytes(), false, Some(fold.get()), None, None));
    assert_eq!(open.text(), "{\n  \"a\": {…}  1 key,\n  \"l\": [\n    {…}  1 key,\n    {…}  1 key\n  ]\n}\n");
    assert!(!open.fold_find("$.l").unwrap().folded);
    assert!(open.fold_find("$.l[1]").unwrap().folded);

    // JSON Lines: one block per record
    let mut none = Fold::new(FOLD_OPEN);
    none.toggle("$[1]");
    let mut lines = Doc::new();
    assert!(append_folded(&mut lines, &b"{\"a\":1}\n{\"a\":2}\n"[..16], false, Some(none.get()), None, None));
    assert_eq!(lines.text(), "{\n  \"a\": 1\n}\n\n{…}  1 key\n");
}

fn auto_level() {
    // Too long open: folded below the deepest level that fits, with a note
    let mut big = String::from("{\"items\": [");
    for i in 0..JSON_VIEW_MAX_LINES / 4 {
        // 3 levels: 15,000 lines, 2: 2,500
        big.push_str(&format!("{}{{\"i\": {}, \"j\": {{\"k\": 1}}}}", if i > 0 { "," } else { "" }, i));
    }
    big.push_str("]}");
    let mut info = JsonViewInfo::default();
    let mut doc = Doc::new();
    assert!(append_folded(&mut doc, big.as_bytes(), false, None, Some(&mut info), None));
    assert_eq!(info.level, 2);
    assert!(doc.text().starts_with("Long document"));
    assert!(!doc.text().contains("stopped after"));
    assert!(doc.fold_find("$.items[5]").unwrap().folded);

    let mut small = Doc::new();
    assert!(append_folded(&mut small, &b"[{\"a\": 1}]"[..10], false, None, Some(&mut info), None));
    assert_eq!(info.level, FOLD_OPEN);
}

/// The first bytes of a large file, cut anywhere
fn pretty_cut(json: &str, info: Option<&mut JsonViewInfo>) -> String {
    let mut doc = Doc::new();
    let mut error = None;
    let ok = append_folded(&mut doc, json.as_bytes(), true, None, info, Some(&mut error));
    assert_eq!(error, None);
    assert!(ok);
    doc.text().to_string()
}

fn cut() {
    let mut info = JsonViewInfo::default();
    // In a string, a number, a word, a key, after a comma, an empty block
    let in_string = pretty_cut("{\"a\": [1, 2, 3], \"b\": {\"c\": \"long te", Some(&mut info));
    assert_eq!(in_string, "{\n  \"a\": [1, 2, 3],\n  \"b\": {…\n…\n");
    assert!(info.cut);
    assert_eq!(pretty_cut("[1, 2, 34", None), "[\n  1,\n  2\n…\n");
    assert_eq!(pretty_cut("[true, fal", None), "[\n  true\n…\n");
    assert_eq!(pretty_cut("{\"a\": 1, \"bc", None), "{\n  \"a\": 1\n…\n");
    assert_eq!(pretty_cut("{\"a\": 1, b:", None), "{\n  \"a\": 1\n…\n");
    assert_eq!(pretty_cut("{\"a\": [", None), "{\n  \"a\": […\n…\n");
    // Complete text: nothing cut; a real error is still one
    let whole = pretty_cut("{\"a\": \"x\"}", Some(&mut info));
    assert_eq!(whole, "{\n  \"a\": \"x\"\n}\n");
    assert!(!info.cut);
    let mut bad = Doc::new();
    assert!(!append_folded(&mut bad, &b"{\"a\" 1, \"b\": ["[..14], true, None, None, None));
    assert_eq!(bad.text().len(), 0);
    // JSON Lines: the last record cut, or left out when nothing of it shows
    let records = pretty_cut("{\"a\": 1}\n{\"a\": 2, \"b", Some(&mut info));
    assert_eq!(records, "{\n  \"a\": 1\n}\n\n{\n  \"a\": 2\n…\n");
    assert!(info.lines);
    let scalar = pretty_cut("{\"a\": 1}\n\"tex", Some(&mut info));
    assert_eq!(scalar, "{\n  \"a\": 1\n}\n");
}

fn tree() {
    let text = "{\"a\": {\"b\": [1, true]}, \"odd key\": \"x\"}";
    let mut doc = Doc::new();
    assert!(build_tree(&mut doc, text.as_bytes(), None, None));
    assert_eq!(
        doc.text(),
        "Object · 2 keys\n\n\
         ▾ a        1 key\n\
         \x20 ▾ b      2 items\n\
         \x20     0    1\n\
         \x20     1    true\n\
         \x20 odd key  \"x\"\n"
    );
    assert!(doc.fold_find("$.a.b").is_some());
    assert_eq!(doc.path_at(n_chars(&doc) - 2), Some("$[\"odd key\"]"));

    // The same fold state as the text view
    let mut fold = Fold::new(FOLD_OPEN);
    fold.toggle("$.a.b");
    let mut folded = Doc::new();
    build_tree(&mut folded, text.as_bytes(), Some(fold.get()), None);
    assert!(folded.text().contains("  ▸ b      2 items\n  odd key"));

    let lines = "{\"n\": 1}\n{\"n\": 2}\n";
    let mut records = Doc::new();
    assert!(build_tree(&mut records, lines.as_bytes(), None, None));
    assert!(records.text().contains("▾ 1    1 key\n    n  2\n"));
    assert!(records.fold_find("$[1]").is_some());

    let mut scalar = Doc::new();
    assert!(build_tree(&mut scalar, b"42", None, None));
    assert_eq!(scalar.text(), "42\n");

    let mut error = None;
    let mut bad = Doc::new();
    assert!(!build_tree(&mut bad, b"{", None, Some(&mut error)));
    assert!(error.is_some());
}

fn to_json(v: &JsonValue) -> String {
    String::from_utf8(v.to_json()).unwrap()
}

fn value_to_json() {
    let text = "{ \"a\": [1, 2.5e3, true, null], 'b': 'it\\'s', c: {\"d\": \"x\\ny\"}, \"e\": NaN }";
    let root = parse(text.as_bytes()).unwrap();
    assert_eq!(to_json(&root), "{\"a\":[1,2.5e3,true,null],\"b\":\"it's\",\"c\":{\"d\":\"x\\ny\"},\"e\":null}");
    assert_eq!(to_json(root.get(b"c").unwrap()), "{\"d\":\"x\\ny\"}");
}
