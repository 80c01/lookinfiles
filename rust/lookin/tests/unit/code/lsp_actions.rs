//! lsp_actions: the parameters of formatting, code action and command
//! requests, the text edits, code actions (sorted: preferred, quick fixes,
//! the rest, disabled last) and applyEdit parsed.

use crate::support::Suite;
use lookin::code::lsp_actions::*;
use lookin::code::lsp_protocol::LspDiagnostic;
use lookin::formats::json_view::JsonValue;
use std::ffi::CString;

pub const SUITE: Suite = Suite {
    name: "lsp_actions",
    display: false,
    cases: &[
        ("params", params),
        ("text_edits", text_edits),
        ("code_actions", code_actions),
        ("apply_edit", apply_edit),
    ],
    ..Suite::BASE
};

// LspSeverity (code/lsp_protocol.rs)
use lookin::code::lsp_protocol::LSP_SEVERITY_WARNING;

/// The value of a JSON text
fn parse(json: &str) -> Box<JsonValue> {
    JsonValue::parse(json.as_bytes()).expect("JSON")
}

fn st(v: Vec<u8>) -> String {
    String::from_utf8(v).unwrap()
}

fn text(s: &Option<CString>) -> Option<&str> {
    s.as_ref().map(|s| s.to_str().unwrap())
}

fn params() {
    let p = st(lsp_params_formatting(b"/w/a.c", 4, true));
    assert_eq!(
        p,
        concat!(
            "{\"textDocument\":{\"uri\":\"file:///w/a.c\"},\"options\":{\"tabSize\":4,",
            "\"insertSpaces\":true,\"trimTrailingWhitespace\":true,\"insertFinalNewline\":true}}"
        )
    );
    let p = st(lsp_params_range_formatting(b"/w/a.c", 1, 0, 3, 2, 8, false));
    assert!(p.contains("\"range\":{\"start\":{\"line\":1,\"character\":0},\"end\":{\"line\":3,\"character\":2}}"));
    assert!(p.contains("\"tabSize\":8,\"insertSpaces\":false"));

    let d = LspDiagnostic {
        line: 2,
        column: 4,
        end_line: 2,
        end_column: 9,
        severity: LSP_SEVERITY_WARNING,
        message: c"unused \"x\"".to_owned(),
        source: Some(c"clang".to_owned()),
    };
    let p = st(lsp_params_code_action(b"/w/a.c", 2, 4, 2, 4, &[d]));
    assert_eq!(
        p,
        concat!(
            "{\"textDocument\":{\"uri\":\"file:///w/a.c\"},\"range\":{\"start\":{\"line\":2,",
            "\"character\":4},\"end\":{\"line\":2,\"character\":4}},\"context\":{\"diagnostics\":[{",
            "\"range\":{\"start\":{\"line\":2,\"character\":4},\"end\":{\"line\":2,\"character\":9}},",
            "\"severity\":2,\"message\":\"unused \\\"x\\\"\",\"source\":\"clang\"}]}}"
        )
    );
    let p = st(lsp_params_code_action(b"/w/a.c", 0, 0, 0, 0, &[]));
    assert!(p.contains("\"context\":{\"diagnostics\":[]}"));

    let p = st(lsp_params_execute_command(b"clangd.applyFix", Some(b"[{\"a\":1}]")));
    assert_eq!(p, "{\"command\":\"clangd.applyFix\",\"arguments\":[{\"a\":1}]}");
    let p = st(lsp_params_execute_command(b"x", None));
    assert_eq!(p, "{\"command\":\"x\"}");
}

fn text_edits() {
    let v = parse(concat!(
        "[{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,\"character\":3}},",
        "\"newText\":\"int\"},{\"range\":{}},{\"range\":{\"start\":{\"line\":4,\"character\":1},",
        "\"end\":{\"line\":5,\"character\":0}},\"newText\":\"\"}]"
    ));
    let edits = lsp_parse_text_edits(Some(&v)).unwrap();
    assert_eq!(edits.len(), 2);
    let e = &edits[1];
    assert_eq!(e.start_line, 4);
    assert_eq!(e.start_col, 1);
    assert_eq!(e.end_line, 5);
    assert_eq!(e.new_text.to_str(), Ok(""));
    let v = parse("null");
    assert!(lsp_parse_text_edits(Some(&v)).is_none());
}

fn code_actions() {
    let v = parse(concat!(
        "[{\"title\":\"Run tests\",\"command\":\"run\",\"arguments\":[1,\"a\"]},",
        "{\"title\":\"Extract\",\"kind\":\"refactor.extract\",\"data\":{\"id\":7}},",
        "{\"title\":\"Not here\",\"kind\":\"refactor\",\"disabled\":{\"reason\":\"no selection\"}},",
        "{\"title\":\"Add ;\",\"kind\":\"quickfix\",\"edit\":{\"changes\":{\"file:///w/a.c\":[{\"range\":",
        "{\"start\":{\"line\":1,\"character\":5},\"end\":{\"line\":1,\"character\":5}},\"newText\":\";\"}]}}},",
        "{\"title\":\"Include <stdio.h>\",\"kind\":\"quickfix\",\"isPreferred\":true,",
        "\"command\":{\"title\":\"x\",\"command\":\"clangd.applyFix\",\"arguments\":[{\"f\":2}]}},",
        "{\"kind\":\"quickfix\"}]"
    ));
    let items = lsp_parse_code_actions(Some(&v)).unwrap();
    assert_eq!(items.len(), 5);
    let order = ["Include <stdio.h>", "Add ;", "Run tests", "Extract", "Not here"];
    for (a, want) in items.iter().zip(order) {
        assert_eq!(a.title.to_str(), Ok(want));
    }
    let inc = &items[0];
    assert!(inc.preferred);
    assert!(inc.edit.is_none());
    assert_eq!(text(&inc.command), Some("clangd.applyFix"));
    assert_eq!(text(&inc.arguments), Some("[{\"f\":2}]"));
    let semi = &items[1];
    let files = &semi.edit.as_ref().unwrap().files;
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path.to_str(), Ok("/w/a.c"));
    assert!(semi.command.is_none());
    let run = &items[2];
    assert_eq!(text(&run.command), Some("run"));
    assert_eq!(text(&run.arguments), Some("[1,\"a\"]"));
    assert!(run.kind.is_none());
    let ext = &items[3];
    assert_eq!(ext.json.to_str(), Ok("{\"title\":\"Extract\",\"kind\":\"refactor.extract\",\"data\":{\"id\":7}}"));
    let off = &items[4];
    assert_eq!(text(&off.disabled), Some("no selection"));

    let v = parse("[]");
    assert!(lsp_parse_code_actions(Some(&v)).is_none());
}

fn apply_edit() {
    let v = parse(concat!(
        "{\"label\":\"fix\",\"edit\":{\"documentChanges\":[{\"textDocument\":{\"uri\":",
        "\"file:///w/b.c\",\"version\":3},\"edits\":[{\"range\":{\"start\":{\"line\":0,",
        "\"character\":0},\"end\":{\"line\":0,\"character\":0}},\"newText\":\"#include <x.h>\\n\"}]}]}}"
    ));
    let edit = lsp_parse_apply_edit(Some(&v)).unwrap();
    let fe = &edit.files[0];
    assert_eq!(fe.path.to_str(), Ok("/w/b.c"));
    assert_eq!(fe.edits[0].new_text.to_str(), Ok("#include <x.h>\n"));
    assert!(lsp_parse_apply_edit(None).is_none());
}
