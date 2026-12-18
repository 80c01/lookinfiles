//! json_view: tolerant JSON pretty-printing.

use crate::support::preview_doc::{fold_id, Doc, Fold};
use crate::support::{borrowed, cstr, owned, Suite};
use glib::ffi::{g_error_free, GError};
use lookin::formats::json_view::{
    json_value_dup_string, json_value_dup_text, json_value_free, json_value_get, json_value_get_item, json_value_get_length,
    json_value_get_number, json_value_get_type, json_value_parse, json_value_to_json, json_view_append, json_view_append_folded,
    json_view_build_tree, JsonValue,
};
use lookin::preview::preview_doc::{preview_doc_fold_at, preview_doc_path_at, PreviewFold, PreviewFoldPoint, FOLD_OPEN, STYLE_KEY, STYLE_OUTLINE1};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::{null, null_mut};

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

// src/formats/json_view.h, src/preview/preview_doc.h
const JSON_VIEW_MAX_LINES: usize = 10000;
const JSON_VALUE_OBJECT: c_int = 0;
const JSON_VALUE_ARRAY: c_int = 1;
const PREVIEW_STYLE_KEYWORD: c_int = 14;

/// JsonViewInfo of src/formats/json_view.h
#[repr(C)]
#[derive(Default)]
struct JsonViewInfo {
    lines: c_int,
    n_values: c_uint,
    root: c_char,
    n_root_items: c_uint,
    level: c_int,
    cut: c_int,
}

fn info_ptr(info: Option<&mut JsonViewInfo>) -> *mut lookin::formats::json_view::JsonViewInfo {
    info.map_or(null_mut(), |i| (i as *mut JsonViewInfo).cast())
}

/// An error location, or NULL
fn err_ptr(error: Option<&mut *mut GError>) -> *mut *mut c_void {
    error.map_or(null_mut(), |e| (e as *mut *mut GError).cast())
}

/// The message of an error, freed
fn take_error(error: *mut GError) -> Option<String> {
    if error.is_null() {
        return None;
    }
    // SAFETY: an error handed over, read then freed
    unsafe {
        let m = borrowed((*error).message).unwrap_or("").to_string();
        g_error_free(error);
        Some(m)
    }
}

fn append(doc: &Doc, json: &[u8], info: Option<&mut JsonViewInfo>, error: Option<&mut *mut GError>) -> bool {
    // SAFETY: a live document; len bytes; info of the header's layout
    unsafe { json_view_append(doc.ptr(), json.as_ptr().cast(), json.len(), info_ptr(info), err_ptr(error)) != 0 }
}

fn append_folded(
    doc: &Doc,
    json: &[u8],
    cut: bool,
    fold: *const PreviewFold,
    info: Option<&mut JsonViewInfo>,
    error: Option<&mut *mut GError>,
) -> bool {
    // SAFETY: a live document; len bytes; fold NULL or live; info of the
    // header's layout
    unsafe {
        json_view_append_folded(doc.ptr(), json.as_ptr().cast(), json.len(), cut.into(), fold, info_ptr(info), err_ptr(error)) != 0
    }
}

fn build_tree(doc: &Doc, json: &[u8], fold: *const PreviewFold, error: Option<&mut *mut GError>) -> bool {
    // SAFETY: a live document; len bytes; fold NULL or live
    unsafe { json_view_build_tree(doc.ptr(), json.as_ptr().cast(), json.len(), 0, fold, null(), err_ptr(error)) != 0 }
}

fn pretty(json: &str, info: Option<&mut JsonViewInfo>) -> String {
    let doc = Doc::new();
    let mut error = null_mut();
    let ok = append(&doc, json.as_bytes(), info, Some(&mut error));
    assert_eq!(take_error(error), None);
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
    assert_eq!(info.root, b'{' as c_char);
    assert_eq!(info.n_root_items, 5);
    assert!(info.lines == 0);
}

fn styles() {
    let doc = Doc::new();
    assert!(append(&doc, &b"{\"k\": true}"[..11], None, None));
    let mut key = false;
    let mut keyword = false;
    for s in doc.spans() {
        key |= s.style == STYLE_KEY && s.end - s.start == 3;
        keyword |= s.style == PREVIEW_STYLE_KEYWORD && s.end - s.start == 4;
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
    assert!(info.lines != 0);
    assert_eq!(info.n_values, 3);
    assert_eq!(out, "{\n  \"a\": 1\n}\n\n{\n  \"a\": 2\n}\n\n[3]\n");
}

fn errors() {
    const BAD: &[&str] = &["{\"a\" 1}", "[1, 2", "{\"a\": tru}", "", "{} x", "[\"open]"];
    for bad in BAD {
        let doc = Doc::new();
        let mut error = null_mut();
        assert!(!append(&doc, bad.as_bytes(), None, Some(&mut error)), "{bad}");
        assert!(take_error(error).is_some());
        assert_eq!(doc.text().len(), 0);
    }
    let doc = Doc::new();
    let mut error = null_mut();
    append(&doc, &b"{\n  \"a\": 1\n  \"b\": 2\n}"[..21], None, Some(&mut error));
    assert_eq!(take_error(error).as_deref(), Some("line 3, column 3: expected , or }"));
}

fn deep_and_long() {
    let deep = "[".repeat(1000);
    let doc = Doc::new();
    assert!(!append(&doc, deep.as_bytes(), None, None));

    let mut big = String::from("[");
    for i in 0..JSON_VIEW_MAX_LINES * 2 {
        big.push_str(&format!("{}{{\"i\": {}}}", if i > 0 { "," } else { "" }, i));
    }
    big.push(']');
    let out = Doc::new();
    assert!(append(&out, big.as_bytes(), None, None));
    assert!(out.text().contains("stopped after"));
}

/// A parsed value, freed with it
struct Value(*mut JsonValue);

impl Drop for Value {
    fn drop(&mut self) {
        // SAFETY: a value of json_value_parse(), freed once
        unsafe { json_value_free(self.0) };
    }
}

fn parse(text: &[u8], error: Option<&mut *mut GError>) -> Value {
    // SAFETY: len bytes
    Value(unsafe { json_value_parse(text.as_ptr().cast(), text.len(), err_ptr(error)) })
}

fn get(v: *const JsonValue, key: &str) -> *const JsonValue {
    let k = cstr(key);
    // SAFETY: NULL or a value of a live tree; a C string
    unsafe { json_value_get(v, k.as_ptr()) }
}

fn values() {
    let text = "{\"cells\": [{\"source\": [\"a\\n\", \"b \\u00e9\\ud83d\\ude00\"]}], n: 2.5, 'q': true}";
    let mut error = null_mut();
    let root = parse(text.as_bytes(), Some(&mut error));
    assert_eq!(take_error(error), None);
    // SAFETY: values of the live tree; strings handed over
    unsafe {
        assert_eq!(json_value_get_type(root.0), JSON_VALUE_OBJECT);
        assert_eq!(json_value_get_length(root.0), 3);
        let cells = get(root.0, "cells");
        assert_eq!(json_value_get_type(cells), JSON_VALUE_ARRAY);
        let cell = json_value_get_item(cells, 0);
        assert_eq!(owned(json_value_dup_text(get(cell, "source"))).as_deref(), Some("a\nb é😀"));
        assert_eq!(json_value_get_number(get(root.0, "n")), 2.5);
        assert_eq!(owned(json_value_dup_string(get(root.0, "q"))).as_deref(), Some("true"));
        assert!(get(root.0, "missing").is_null());
        assert!(json_value_get_item(cells, 5).is_null());
    }
    assert!(parse(&b"[1,"[..3], None).0.is_null());
}

/// Text of a fold point
fn fold_text(doc: &Doc, point: &PreviewFoldPoint) -> String {
    doc.text().chars().skip(point.start as usize).take((point.end - point.start) as usize).collect()
}

fn offset_of(doc: &Doc, text: &str) -> c_int {
    let at = doc.text().find(text).expect("text in the document");
    doc.text()[..at].chars().count() as c_int
}

fn fold_points() {
    let json = "{\"a\": {\"b\": [{\"c\": 1}, 2]}, \"odd key\": {\"x\": 1}, \"s\": [1, 2]}";
    let doc = Doc::new();
    assert!(append_folded(&doc, json.as_bytes(), false, null(), None, None));
    // Blocks only: not the one-line array "s"
    let ids = ["$.a.b[0]", "$.a.b", "$.a", "$[\"odd key\"]", "$"];
    assert_eq!(doc.folds().len(), ids.len());
    for (point, id) in doc.folds().iter().zip(ids) {
        assert_eq!(fold_id(point), Some(id));
        assert!(point.folded == 0);
    }
    let b = fold_text(&doc, doc.fold_find("$.a.b").unwrap());
    assert_eq!(b, "    \"b\": [\n      {\n        \"c\": 1\n      },\n      2\n    ]");
    // A line of values belongs to its block
    let two = offset_of(&doc, "      2");
    // SAFETY: a live document; the point it keeps
    let at = unsafe { preview_doc_fold_at(doc.ptr(), two).as_ref() }.unwrap();
    assert_eq!(fold_id(at), Some("$.a.b"));
    // The members of the outer object go to the tagbar, without quotes
    let mut outline = 0;
    let chars: Vec<char> = doc.text().chars().collect();
    for span in doc.spans() {
        if span.style == STYLE_OUTLINE1 {
            outline += 1;
            assert_eq!(chars[span.start as usize - 1], '"');
        }
    }
    assert_eq!(outline, 3);
}

fn path_at(doc: &Doc, offset: c_int) -> Option<&str> {
    // SAFETY: a live document; the path it keeps
    unsafe { borrowed(preview_doc_path_at(doc.ptr(), offset)) }
}

fn n_chars(doc: &Doc) -> c_int {
    doc.text().chars().count() as c_int
}

fn paths() {
    let json = "{\"a\": {\"b\": [{\"c\": 1}, \"é\"]}, \"odd key\": true, s: [1, 2]}";
    let doc = Doc::new();
    assert!(append_folded(&doc, json.as_bytes(), false, null(), None, None));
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
    assert_eq!(path_at(&doc, n_chars(&doc) - 2), Some("$"));
}

fn folded() {
    let json = "{\"a\": {\"b\": {\"c\": 1}}, \"l\": [{\"x\": 1}, {\"y\": 2}]}";
    let fold = Fold::new(1);
    let doc = Doc::new();
    assert!(append_folded(&doc, json.as_bytes(), false, fold.ptr(), None, None));
    assert_eq!(doc.text(), "{\n  \"a\": {…}  1 key,\n  \"l\": […]  2 items\n}\n");
    assert!(doc.fold_find("$.a").unwrap().folded != 0);
    assert!(doc.fold_find("$.a.b").is_none());

    // Opened by hand against the level, then a block in it folded
    fold.toggle("$.l");
    let open = Doc::new();
    assert!(append_folded(&open, json.as_bytes(), false, fold.ptr(), None, None));
    assert_eq!(open.text(), "{\n  \"a\": {…}  1 key,\n  \"l\": [\n    {…}  1 key,\n    {…}  1 key\n  ]\n}\n");
    assert!(open.fold_find("$.l").unwrap().folded == 0);
    assert!(open.fold_find("$.l[1]").unwrap().folded != 0);

    // JSON Lines: one block per record
    let none = Fold::new(FOLD_OPEN);
    none.toggle("$[1]");
    let lines = Doc::new();
    assert!(append_folded(&lines, &b"{\"a\":1}\n{\"a\":2}\n"[..16], false, none.ptr(), None, None));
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
    let doc = Doc::new();
    assert!(append_folded(&doc, big.as_bytes(), false, null(), Some(&mut info), None));
    assert_eq!(info.level, 2);
    assert!(doc.text().starts_with("Long document"));
    assert!(!doc.text().contains("stopped after"));
    assert!(doc.fold_find("$.items[5]").unwrap().folded != 0);

    let small = Doc::new();
    assert!(append_folded(&small, &b"[{\"a\": 1}]"[..10], false, null(), Some(&mut info), None));
    assert_eq!(info.level, FOLD_OPEN);
}

/// The first bytes of a large file, cut anywhere
fn pretty_cut(json: &str, info: Option<&mut JsonViewInfo>) -> String {
    let doc = Doc::new();
    let mut error = null_mut();
    let ok = append_folded(&doc, json.as_bytes(), true, null(), info, Some(&mut error));
    assert_eq!(take_error(error), None);
    assert!(ok);
    doc.text().to_string()
}

fn cut() {
    let mut info = JsonViewInfo::default();
    // In a string, a number, a word, a key, after a comma, an empty block
    let in_string = pretty_cut("{\"a\": [1, 2, 3], \"b\": {\"c\": \"long te", Some(&mut info));
    assert_eq!(in_string, "{\n  \"a\": [1, 2, 3],\n  \"b\": {…\n…\n");
    assert!(info.cut != 0);
    assert_eq!(pretty_cut("[1, 2, 34", None), "[\n  1,\n  2\n…\n");
    assert_eq!(pretty_cut("[true, fal", None), "[\n  true\n…\n");
    assert_eq!(pretty_cut("{\"a\": 1, \"bc", None), "{\n  \"a\": 1\n…\n");
    assert_eq!(pretty_cut("{\"a\": 1, b:", None), "{\n  \"a\": 1\n…\n");
    assert_eq!(pretty_cut("{\"a\": [", None), "{\n  \"a\": […\n…\n");
    // Complete text: nothing cut; a real error is still one
    let whole = pretty_cut("{\"a\": \"x\"}", Some(&mut info));
    assert_eq!(whole, "{\n  \"a\": \"x\"\n}\n");
    assert!(info.cut == 0);
    let bad = Doc::new();
    assert!(!append_folded(&bad, &b"{\"a\" 1, \"b\": ["[..14], true, null(), None, None));
    assert_eq!(bad.text().len(), 0);
    // JSON Lines: the last record cut, or left out when nothing of it shows
    let records = pretty_cut("{\"a\": 1}\n{\"a\": 2, \"b", Some(&mut info));
    assert_eq!(records, "{\n  \"a\": 1\n}\n\n{\n  \"a\": 2\n…\n");
    assert!(info.lines != 0);
    let scalar = pretty_cut("{\"a\": 1}\n\"tex", Some(&mut info));
    assert_eq!(scalar, "{\n  \"a\": 1\n}\n");
}

fn tree() {
    let text = "{\"a\": {\"b\": [1, true]}, \"odd key\": \"x\"}";
    let doc = Doc::new();
    assert!(build_tree(&doc, text.as_bytes(), null(), None));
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
    assert_eq!(path_at(&doc, n_chars(&doc) - 2), Some("$[\"odd key\"]"));

    // The same fold state as the text view
    let fold = Fold::new(FOLD_OPEN);
    fold.toggle("$.a.b");
    let folded = Doc::new();
    build_tree(&folded, text.as_bytes(), fold.ptr(), None);
    assert!(folded.text().contains("  ▸ b      2 items\n  odd key"));

    let lines = "{\"n\": 1}\n{\"n\": 2}\n";
    let records = Doc::new();
    assert!(build_tree(&records, lines.as_bytes(), null(), None));
    assert!(records.text().contains("▾ 1    1 key\n    n  2\n"));
    assert!(records.fold_find("$[1]").is_some());

    let scalar = Doc::new();
    assert!(build_tree(&scalar, b"42", null(), None));
    assert_eq!(scalar.text(), "42\n");

    let mut error = null_mut();
    let bad = Doc::new();
    assert!(!build_tree(&bad, b"{", null(), Some(&mut error)));
    assert!(take_error(error).is_some());
}

fn to_json(v: *const JsonValue) -> Option<String> {
    // SAFETY: NULL or a value of a live tree; the text handed over
    unsafe { owned(json_value_to_json(v)) }
}

fn value_to_json() {
    let text = "{ \"a\": [1, 2.5e3, true, null], 'b': 'it\\'s', c: {\"d\": \"x\\ny\"}, \"e\": NaN }";
    let root = parse(text.as_bytes(), None);
    assert!(!root.0.is_null());
    assert_eq!(to_json(root.0).as_deref(), Some("{\"a\":[1,2.5e3,true,null],\"b\":\"it's\",\"c\":{\"d\":\"x\\ny\"},\"e\":null}"));
    assert_eq!(to_json(get(root.0, "c")).as_deref(), Some("{\"d\":\"x\\ny\"}"));
    assert_eq!(to_json(null()).as_deref(), Some("null"));
}
