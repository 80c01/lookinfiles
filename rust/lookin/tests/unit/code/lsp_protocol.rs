//! lsp_protocol: framing, requests, results and position conversions of
//! the Language Server Protocol.

use crate::support::utf8::AsUtf8;
use crate::support::Suite;
use lookin::code::code_symbol::SymbolKind;
use lookin::code::lsp_protocol::Severity;
use lookin::code::lsp_protocol::*;

pub const SUITE: Suite = Suite {
    name: "lsp_protocol",
    cases: &[
        ("framing", framing),
        ("requests", requests),
        ("messages", messages),
        ("capabilities", capabilities),
        ("locations", locations),
        ("hover", hover),
        ("signature", signature),
        ("symbols", symbols),
        ("positions", positions),
        ("diagnostics", diagnostics),
        ("completions", completions),
        ("rename", rename),
        ("map_paths", map_paths),
    ],
    ..Suite::BASE
};

// LspSeverity (code/lsp_protocol.rs)

fn try_parse(json: &str) -> Option<LspMessage> {
    lsp_message_parse(json.as_bytes())
}

fn parse(json: &str) -> LspMessage {
    try_parse(json).expect("a message")
}

/// URIs become local file names: native separators ("\\p\\a.c" on Windows)
#[track_caller]
fn assert_path<T: AsUtf8 + ?Sized>(got: &T, want: &str) {
    assert_eq!(got.as_utf8().unwrap(), want.replace('/', std::path::MAIN_SEPARATOR_STR).as_str());
}

fn st(v: Vec<u8>) -> String {
    String::from_utf8(v).unwrap()
}

fn text(s: &Option<String>) -> Option<&str> {
    s.as_deref()
}

fn framing() {
    let msg = lsp_frame_bytes(b"{\"a\":1}");
    assert_eq!(msg, b"Content-Length: 7\r\n\r\n{\"a\":1}");
    let mut r = LspReader::new();
    // Two messages, fed in pieces
    let mut two = msg.clone();
    two.extend_from_slice(b"Content-Type: x\r\ncontent-length: 2\r\n\r\n[]");
    let n = two.len();
    r.feed(&two[..10]);
    assert!(r.next_message().is_none());
    r.feed(&two[10..n - 1]);
    let (b, body_len) = r.next_message().unwrap();
    assert_eq!(b, b"{\"a\":1}");
    assert_eq!(body_len, 7);
    assert!(r.next_message().is_none());
    r.feed(&two[n - 1..]);
    assert_eq!(r.next_message().unwrap().0, b"[]");
    // UTF-8 bodies: the length counts bytes
    let utf = lsp_frame_bytes("\"é\"".as_bytes());
    assert!(utf.starts_with(b"Content-Length: 4\r\n"));
    r.feed(&utf);
    assert_eq!(r.next_message().unwrap().0, "\"é\"".as_bytes());
}

fn requests() {
    let p = lsp_params_position(b"/tmp/a b.c", 3, 7, -1);
    assert_eq!(
        st(p.clone()),
        "{\"textDocument\":{\"uri\":\"file:///tmp/a%20b.c\"},\"position\":{\"line\":3,\"character\":7}}"
    );
    let r = st(lsp_request(5, "textDocument/definition", Some(&p)));
    assert!(r.starts_with("{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"textDocument/definition\",\"params\":{"));
    let p = st(lsp_params_position(b"/a.c", 0, 0, 1));
    assert!(p.contains("\"context\":{\"includeDeclaration\":true}"));
    let p = st(lsp_params_did_change(b"/a.c", 2, b"line \"1\"\n\ttab"));
    assert_eq!(
        p,
        "{\"textDocument\":{\"uri\":\"file:///a.c\",\"version\":2},\"contentChanges\":[{\"text\":\"line \\\"1\\\"\\n\\ttab\"}]}"
    );
    let p = st(lsp_params_did_open(b"/a.py", "python", 1, b"x"));
    assert!(p.contains("\"languageId\":\"python\",\"version\":1,\"text\":\"x\""));
    let p = st(lsp_params_initialize(42, b"/w/proj"));
    let m = try_parse(&p); // valid JSON (not a message: no id / method)
    assert!(m.is_some());
    assert!(p.contains("\"rootUri\":\"file:///w/proj\""));
    assert!(p.contains("\"configuration\":true"));
    assert_eq!(st(lsp_reply(Some(b"\"abc\""), None)), "{\"jsonrpc\":\"2.0\",\"id\":\"abc\",\"result\":null}");
    let id = |p: &str| lsp_language_id(p.as_bytes());
    assert_eq!(id("x.tsx"), "typescriptreact");
    assert_eq!(id("x.hpp"), "cpp");
    assert_eq!(id("Makefile"), "makefile");
    assert_eq!(id("thesis/main.tex"), "latex");
    assert_eq!(id("refs.bib"), "bibtex");
    let path = lsp_uri_to_path(b"file:///tmp/a%20b.c").map(st);
    assert_eq!(path.as_deref(), Some("/tmp/a b.c".replace('/', std::path::MAIN_SEPARATOR_STR).as_str()));
    assert!(lsp_uri_to_path(b"untitled:1").is_none());
}

fn messages() {
    let m = parse("{\"jsonrpc\":\"2.0\",\"id\":7,\"result\":null}");
    assert!(m.method.is_none());
    assert_eq!(m.id, 7);
    assert!(m.result().is_some());
    let m = parse("{\"jsonrpc\":\"2.0\",\"id\":\"s1\",\"method\":\"window/workDoneProgress/create\",\"params\":{}}");
    assert_eq!(m.method.as_deref(), Some(&b"window/workDoneProgress/create"[..]));
    assert_eq!(m.id_json.as_deref(), Some(&b"\"s1\""[..]));
    assert_eq!(m.id, -1);
    let m = parse("{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":\"x\"}}");
    assert!(m.id_json.is_none());
    assert!(m.params().is_some());
    let m = parse("{\"jsonrpc\":\"2.0\",\"id\":3,\"error\":{\"code\":-32601,\"message\":\"no\"}}");
    assert!(m.error().is_some());
    assert!(try_parse("[1,2]").is_none());
    assert!(try_parse("garbage").is_none());
}

fn capabilities() {
    let m = parse(concat!(
        "{\"id\":1,\"result\":{\"capabilities\":{\"positionEncoding\":\"utf-8\",",
        "\"definitionProvider\":true,\"declarationProvider\":false,\"hoverProvider\":{},",
        "\"referencesProvider\":true,\"documentSymbolProvider\":true,",
        "\"documentFormattingProvider\":true,\"documentRangeFormattingProvider\":false,",
        "\"codeActionProvider\":{\"resolveProvider\":true},\"executeCommandProvider\":{\"commands\":[]},",
        "\"signatureHelpProvider\":{\"triggerCharacters\":[\"(\",\",\"],\"retriggerCharacters\":[\",\",\")\"]}},",
        "\"serverInfo\":{\"name\":\"clangd\",\"version\":\"19\"}}}"
    ));
    let c = lsp_parse_capabilities(m.result());
    assert!(c.utf8_positions);
    assert!(c.definition);
    assert!(!c.declaration);
    assert!(c.hover);
    assert!(c.references);
    assert!(c.signature_help);
    assert!(!c.workspace_symbol);
    assert!(c.formatting);
    assert!(!c.range_formatting);
    assert!(c.code_action);
    assert!(c.code_action_resolve);
    assert!(c.execute_command);
    assert_eq!(c.signature_triggers, "(,)");
    assert_eq!(text(&c.server_name), Some("clangd"));
    assert!(c.provides(b"hoverProvider"));
    assert!(c.provides(b"codeActionProvider"));
    assert!(!c.provides(b"declarationProvider"));
    assert!(!c.provides(b"foldingRangeProvider"));
    // No capabilities: none provided
    assert!(!lsp_parse_capabilities(None).provides(b"hoverProvider"));
}

fn locations() {
    let m = parse(concat!(
        "{\"id\":1,\"result\":{\"uri\":\"file:///p/a.c\",\"range\":{\"start\":{\"line\":4,\"character\":2},",
        "\"end\":{\"line\":4,\"character\":6}}}}"
    ));
    let l = lsp_parse_locations(m.result());
    assert_eq!(l.len(), 1);
    assert_path(&l[0].path, "/p/a.c");
    assert_eq!(l[0].line, 4);
    assert_eq!(l[0].column, 2);
    // LocationLink[]: the selection range
    let m = parse(concat!(
        "{\"id\":1,\"result\":[{\"targetUri\":\"file:///p/b.h\",\"targetRange\":{\"start\":{\"line\":1,\"character\":0},",
        "\"end\":{\"line\":9,\"character\":1}},\"targetSelectionRange\":{\"start\":{\"line\":2,\"character\":5},",
        "\"end\":{\"line\":2,\"character\":9}}},{\"targetUri\":\"untitled:x\",\"targetRange\":{}}]}"
    ));
    let l = lsp_parse_locations(m.result());
    assert_eq!(l.len(), 1);
    assert_path(&l[0].path, "/p/b.h");
    assert_eq!(l[0].line, 2);
    assert_eq!(l[0].column, 5);
    let m = parse("{\"id\":1,\"result\":null}");
    assert_eq!(lsp_parse_locations(m.result()).len(), 0);
}

fn hover() {
    let h = |json: &str| lsp_parse_hover(parse(json).result());
    assert_eq!(
        h("{\"id\":1,\"result\":{\"contents\":{\"kind\":\"markdown\",\"value\":\"### function `add`\\n\\nAdds.\"}}}")
            .as_deref(),
        Some("### function `add`\n\nAdds.")
    );
    assert_eq!(
        h("{\"id\":1,\"result\":{\"contents\":[{\"language\":\"python\",\"value\":\"def f(x)\"},\"Doc text\"]}}")
            .as_deref(),
        Some("```python\ndef f(x)\n```\n\nDoc text")
    );
    assert!(h("{\"id\":1,\"result\":{\"contents\":\"\"}}").is_none());
    assert!(h("{\"id\":1,\"result\":null}").is_none());
}

fn signature() {
    let m = parse(concat!(
        "{\"id\":1,\"result\":{\"signatures\":[{\"label\":\"int add(int a, int b)\",",
        "\"documentation\":{\"kind\":\"markdown\",\"value\":\"Sum.\"},",
        "\"parameters\":[{\"label\":[8,13]},{\"label\":[15,20]}]}],",
        "\"activeSignature\":0,\"activeParameter\":1}}"
    ));
    let sg = lsp_parse_signature_help(m.result()).unwrap();
    assert_eq!(sg.label, "int add(int a, int b)");
    assert_eq!(text(&sg.documentation), Some("Sum."));
    assert_eq!(sg.param_start, 15);
    assert_eq!(sg.param_end, 20);
    assert_eq!(sg.count, 1);
    // String labels, per-signature active parameter, UTF-16 offsets
    let m = parse(concat!(
        "{\"id\":1,\"result\":{\"signatures\":[{\"label\":\"f(é, x)\",\"activeParameter\":1,",
        "\"parameters\":[{\"label\":\"é\"},{\"label\":\"x\"}]},{\"label\":\"g()\"}],\"activeSignature\":0}}"
    ));
    let sg = lsp_parse_signature_help(m.result()).unwrap();
    assert_eq!(sg.param_start, 6);
    assert_eq!(sg.param_end, 7);
    assert_eq!(sg.count, 2);
    let m = parse("{\"id\":1,\"result\":{\"signatures\":[]}}");
    assert!(lsp_parse_signature_help(m.result()).is_none());
}

fn symbols() {
    let m = parse(concat!(
        "{\"id\":1,\"result\":[{\"name\":\"Shop\",\"kind\":5,\"range\":{\"start\":{\"line\":0,\"character\":0}},",
        "\"selectionRange\":{\"start\":{\"line\":0,\"character\":6}},\"children\":[",
        "{\"name\":\"add\",\"detail\":\"(int)\",\"kind\":6,\"range\":{\"start\":{\"line\":2,\"character\":4}},",
        "\"selectionRange\":{\"start\":{\"line\":2,\"character\":8}}}]},",
        "{\"name\":\"main\",\"kind\":12,\"range\":{\"start\":{\"line\":9,\"character\":0}}}]}"
    ));
    let syms = lsp_parse_symbols(m.result());
    assert_eq!(syms.len(), 3);
    let sy = &syms[1];
    assert_eq!(sy.name, "add");
    assert_eq!(text(&sy.container), Some("Shop"));
    assert_eq!(text(&sy.detail), Some("(int)"));
    assert_eq!(sy.kind, SymbolKind::Method);
    assert_eq!(sy.line, 2);
    assert_eq!(sy.column, 8);
    assert_eq!(syms[2].kind, SymbolKind::Function);
    let m = parse(concat!(
        "{\"id\":1,\"result\":[{\"name\":\"x\",\"kind\":13,\"containerName\":\"m\",\"location\":{\"uri\":\"file:///p/a.py\",",
        "\"range\":{\"start\":{\"line\":3,\"character\":1}}}}]}"
    ));
    let syms = lsp_parse_symbols(m.result());
    let sy = &syms[0];
    assert_path(sy.path.as_deref().unwrap(), "/p/a.py");
    assert_eq!(text(&sy.container), Some("m"));
    assert_eq!(sy.kind, SymbolKind::Variable);
}

fn diagnostics() {
    let m = parse(concat!(
        "{\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":\"file:///p/a.c\",",
        "\"diagnostics\":[{\"range\":{\"start\":{\"line\":2,\"character\":4},\"end\":{\"line\":2,",
        "\"character\":9}},\"severity\":2,\"message\":\"unused variable\",\"source\":\"clang\"},",
        "{\"range\":{\"start\":{\"line\":5,\"character\":0}},\"message\":\"x\"},{\"message\":\"no range\"}]}}"
    ));
    let (path, d) = lsp_parse_diagnostics(m.params()).unwrap();
    assert_path(&path, "/p/a.c");
    assert_eq!(d.len(), 2);
    assert_eq!(d[0].severity, Severity::Warning);
    assert_eq!(d[0].end_column, 9);
    assert_eq!(text(&d[0].source), Some("clang"));
    assert_eq!(d[1].severity, Severity::Error);
    assert_eq!(d[1].end_line, 5);
}

fn positions() {
    // "aé𝄞b": a(1 byte, 1 unit) é(2 bytes, 1 unit) 𝄞(4 bytes, 2 units) b
    let line = "a\u{e9}\u{1d11e}b\n".as_bytes();
    assert_eq!(lsp_column_to_byte(line, 2, false), 3);
    assert_eq!(lsp_column_to_byte(line, 4, false), 7);
    assert_eq!(lsp_column_to_byte(line, 99, false), 8);
    assert_eq!(lsp_column_to_byte(line, 3, true), 3);
    assert_eq!(lsp_column_to_byte(line, 99, true), 8);
    assert_eq!(lsp_byte_to_column(line, 7, false), 4);
    assert_eq!(lsp_byte_to_column(line, 3, false), 2);
    assert_eq!(lsp_byte_to_column(line, 7, true), 7);
    assert_eq!(lsp_column_to_byte(b"", 3, false), 0);
    // Invalid bytes and NULs count one unit each
    assert_eq!(lsp_byte_to_column(b"\xff\0a", 3, false), 3);
    assert_eq!(lsp_column_to_byte(b"\xffa\xe9", 2, false), 2);
}

fn completions() {
    let p = st(lsp_params_completion(b"/p/a.c", 3, 5, Some(b".")));
    assert!(p.contains("\"triggerKind\":2"));
    assert!(p.contains("\"triggerCharacter\":\".\""));

    let m = parse(concat!(
        "{\"id\":1,\"result\":{\"isIncomplete\":true,\"items\":[",
        "{\"label\":\"alpha\",\"kind\":3,\"detail\":\"int alpha(void)\",",
        "\"documentation\":{\"kind\":\"markdown\",\"value\":\"docs\"},",
        "\"textEdit\":{\"range\":{\"start\":{\"line\":3,\"character\":2},",
        "\"end\":{\"line\":3,\"character\":5}},\"newText\":\"alpha()\"}}]}}"
    ));
    let cl = lsp_parse_completions(m.result());
    assert!(cl.incomplete);
    assert_eq!(cl.items.len(), 1);
    let it = &cl.items[0];
    assert_eq!(it.label, "alpha");
    assert_eq!(it.kind, SymbolKind::Function);
    assert_eq!(text(&it.detail), Some("int alpha(void)"));
    assert_eq!(text(&it.documentation), Some("docs"));
    assert!(it.has_edit);
    assert_eq!(it.edit_start_col, 2);
    assert_eq!(it.edit_end_col, 5);
    assert_eq!(text(&it.edit_text), Some("alpha()"));

    // Plain array form
    let m = parse("{\"id\":1,\"result\":[{\"label\":\"beta\",\"kind\":5}]}");
    let cl = lsp_parse_completions(m.result());
    assert!(!cl.incomplete);
    assert_eq!(cl.items.len(), 1);
    assert_eq!(cl.items[0].kind, SymbolKind::Field);
}

fn rename() {
    let p = st(lsp_params_rename(b"/p/a.c", 1, 4, b"new_fn"));
    assert!(p.contains("\"newName\":\"new_fn\""));

    let m = parse(concat!(
        "{\"id\":1,\"result\":{\"range\":{\"start\":{\"line\":1,\"character\":4},",
        "\"end\":{\"line\":1,\"character\":7}},\"placeholder\":\"foo\"}}"
    ));
    let pr = lsp_parse_prepare_rename(m.result());
    assert!(pr.ok);
    assert_eq!(pr.start_line, 1);
    assert_eq!(pr.start_col, 4);
    assert_eq!(pr.end_col, 7);
    assert_eq!(text(&pr.placeholder), Some("foo"));

    // WorkspaceEdit with changes map
    let m = parse(concat!(
        "{\"id\":2,\"result\":{\"changes\":{\"file:///p/a.c\":[",
        "{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,\"character\":3}},",
        "\"newText\":\"bar\"}]}}}"
    ));
    let ws = lsp_parse_workspace_edit(m.result()).unwrap();
    assert_eq!(ws.files.len(), 1);
    let fe = &ws.files[0];
    assert_path(&fe.path, "/p/a.c");
    assert_eq!(fe.edits.len(), 1);
    assert_eq!(fe.edits[0].new_text, "bar");

    // WorkspaceEdit with documentChanges
    let m = parse(concat!(
        "{\"id\":3,\"result\":{\"documentChanges\":[{\"textDocument\":{\"uri\":\"file:///p/b.c\",\"version\":1},",
        "\"edits\":[{\"range\":{\"start\":{\"line\":2,\"character\":1},\"end\":{\"line\":2,\"character\":4}},",
        "\"newText\":\"baz\"}]}]}}"
    ));
    let ws = lsp_parse_workspace_edit(m.result()).unwrap();
    assert_eq!(ws.files.len(), 1);
    let fe = &ws.files[0];
    assert_path(&fe.path, "/p/b.c");
    assert_eq!(fe.edits[0].new_text, "baz");

    // Inside a folder: every file, whatever its URI hides
    let inside = |uris: &[&str]| {
        let edits = uris.iter().map(|u| {
            format!(
                "\"{u}\":[{{\"range\":{{\"start\":{{\"line\":0,\"character\":0}},\
                 \"end\":{{\"line\":0,\"character\":0}}}},\"newText\":\"x\"}}]"
            )
        });
        let edits = edits.collect::<Vec<_>>().join(",");
        let m = parse(&format!("{{\"id\":4,\"result\":{{\"changes\":{{{edits}}}}}}}"));
        let ws = lsp_parse_workspace_edit(m.result()).unwrap();
        assert_eq!(ws.files.len(), uris.len());
        ws.inside(b"/run/m")
    };
    assert!(inside(&["file:///run/m/a.c", "file:///run/m/d/../b.c"]));
    assert!(!inside(&["file:///home/me/.bashrc"]));
    assert!(!inside(&["file:///run/m/a.c", "file:///home/me/.bashrc"]));
    assert!(!inside(&["file:///run/m/../x.c"]));
    assert!(!inside(&["file:///run/m/%2e%2e/x.c"]));
    assert!(!inside(&["file:///run/mx/a.c"]));
}

fn map_paths() {
    let msg = concat!(
        "{\"rootPath\":\"/run/m\",\"uri\":\"file:///run/m/a%20b.c\",\"other\":\"/run/mx/c\",",
        "\"u2\":\"file:///run/m\"}"
    );
    let out = lsp_map_paths(msg.as_bytes(), Some(b"/run/m"), Some(b"/home/me"));
    assert_eq!(
        st(out.clone()),
        concat!(
            "{\"rootPath\":\"/home/me\",\"uri\":\"file:///home/me/a%20b.c\",\"other\":\"/run/mx/c\",",
            "\"u2\":\"file:///home/me\"}"
        )
    );
    let back = lsp_map_paths(&out, Some(b"/home/me"), Some(b"/run/m"));
    assert_eq!(st(back), msg);
    // A folder whose URI is percent-encoded
    let out = lsp_map_paths(b"\"file:///home/me/x\"", Some(b"/home/me"), Some(b"/srv/my dir"));
    assert_eq!(st(out), "\"file:///srv/my%20dir/x\"");

    let init = st(lsp_params_initialize(0, b"/home/me"));
    assert!(init.contains("\"processId\":null,"));
    let init = st(lsp_params_initialize(42, b"/home/me"));
    assert!(init.contains("\"processId\":42,"));
}
