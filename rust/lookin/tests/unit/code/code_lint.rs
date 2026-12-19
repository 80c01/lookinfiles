//! code_lint: the built-in diagnostics of JSON, TOML, YAML and XML.

use crate::support::{borrowed, cstr, Suite};
use lookin::code::code_lint::{code_lint_check, code_lint_source_name};
use lookin::code::lsp_protocol::LspDiagnostic;
use std::ptr::null;

pub const SUITE: Suite = Suite {
    name: "code_lint",
    display: false,
    cases: &[("source_names", source_names), ("json", json), ("toml", toml), ("yaml", yaml), ("xml", xml)],
    ..Suite::BASE
};

// LspSeverity (code/lsp_protocol.rs)
use lookin::code::lsp_protocol::LSP_SEVERITY_ERROR;

fn source_name(path: Option<&str>) -> Option<&'static str> {
    let p = path.map(cstr);
    // SAFETY: NULL or a C string; the names are static
    unsafe { borrowed(code_lint_source_name(p.as_ref().map_or(null(), |p| p.as_ptr()))) }
}

/// The diagnostics of text
fn check(path: &str, text: &str) -> Vec<LspDiagnostic> {
    let p = cstr(path);
    // SAFETY: a C string, text holding text.len() bytes
    unsafe { code_lint_check(p.as_ptr(), text.as_ptr().cast(), text.len()) }
}

fn diags(d: &[LspDiagnostic]) -> Vec<&LspDiagnostic> {
    d.iter().collect()
}

fn source(d: &LspDiagnostic) -> Option<&str> {
    d.source.as_ref().map(|s| s.to_str().unwrap())
}

fn source_names() {
    assert_eq!(source_name(Some("/a/foo.json")), Some("json"));
    assert_eq!(source_name(Some("/a/foo.toml")), Some("toml"));
    assert_eq!(source_name(Some("/a/foo.yaml")), Some("yaml"));
    assert_eq!(source_name(Some("/a/foo.yml")), Some("yaml"));
    assert_eq!(source_name(Some("/a/foo.xml")), Some("xml"));
    assert_eq!(source_name(Some("/a/foo.c")), None);
    assert_eq!(source_name(Some("/a/foo.txt")), None);
    assert_eq!(source_name(None), None);
}

fn json() {
    let d = check("test.json", "{\n  \"a\": 1,\n  \"b\": [true, false]\n}\n");
    assert_eq!(diags(&d).len(), 0);

    let d = check("test.json", "{\n  \"a\": 1,\n  \"b\": [1, 2\n}\n");
    let v = diags(&d);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].severity, LSP_SEVERITY_ERROR);
    assert_eq!(source(v[0]), Some("json"));
    assert_eq!(v[0].line, 3);
    assert!(!v[0].message.is_empty());

    // Blank file: no noisy error
    let d = check("empty.json", "   \n");
    assert_eq!(diags(&d).len(), 0);
}

fn toml() {
    let d = check("cfg.toml", "[server]\nport = 8080\n");
    assert_eq!(diags(&d).len(), 0);

    let d = check("cfg.toml", "[server]\nport = \n");
    let v = diags(&d);
    assert_eq!(v.len(), 1);
    assert_eq!(source(v[0]), Some("toml"));
    assert_eq!(v[0].line, 1);
}

fn yaml() {
    let d = check("cfg.yaml", "name: test\nitems:\n  - one\n  - two\n");
    assert_eq!(diags(&d).len(), 0);

    let d = check("cfg.yml", "a: [1, 2\n");
    let v = diags(&d);
    assert_eq!(v.len(), 1);
    assert_eq!(source(v[0]), Some("yaml"));
}

fn xml() {
    let d = check("doc.xml", "<root><item id=\"1\">ok</item></root>\n");
    assert_eq!(diags(&d).len(), 0);

    let d = check("doc.xml", "<root>\n  <item>broken</other>\n</root>\n");
    let v = diags(&d);
    assert_eq!(v.len(), 1);
    assert_eq!(source(v[0]), Some("xml"));
    assert_eq!(v[0].line, 1);
}
