//! lsp_protocol: framing, requests, results and position conversions of
//! the Language Server Protocol.

use crate::support::code_types::{CODE_SYM_FIELD, CODE_SYM_FUNCTION, CODE_SYM_METHOD, CODE_SYM_VARIABLE};
use crate::support::{borrowed, owned, Suite};
use lookin::code::lsp_protocol::*;
use lookin::glib::{ptr_array_items, GPtrArray};
use std::ptr::{null, null_mut};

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
use lookin::code::lsp_protocol::{LSP_SEVERITY_ERROR, LSP_SEVERITY_WARNING};

fn try_parse(json: &str) -> Option<LspMessage> {
    lsp_message_parse(json.as_bytes())
}

fn parse(json: &str) -> LspMessage {
    try_parse(json).expect("a message")
}

fn free(m: LspMessage) {
    drop(m);
}

/// The result of a message, as the parsers take it
fn res(m: &LspMessage) -> *const lookin::formats::json_view::JsonValue {
    m.result().map_or(null(), |v| v as *const _)
}

/// The params of a message, as the parsers take it
fn prm(m: &LspMessage) -> *const lookin::formats::json_view::JsonValue {
    m.params().map_or(null(), |v| v as *const _)
}

fn st(v: Vec<u8>) -> String {
    String::from_utf8(v).unwrap()
}

/// URIs become local file names: native separators ("\\p\\a.c" on Windows)
#[track_caller]
fn assert_path(got: *const std::ffi::c_char, want: &str) {
    // SAFETY: a C string
    assert_eq!(unsafe { borrowed(got) }, Some(want.replace('/', std::path::MAIN_SEPARATOR_STR).as_str()));
}

fn items<'a, T>(a: *mut GPtrArray) -> &'a [*mut T] {
    // SAFETY: an array of T, alive while the caller uses it
    unsafe { ptr_array_items::<T>(a) }
}

fn unref(a: *mut GPtrArray) {
    // SAFETY: an array owned by the caller
    unsafe { glib::ffi::g_ptr_array_unref(a.cast()) };
}

fn s(p: *mut std::ffi::c_char) -> Option<String> {
    // SAFETY: a g_malloc'd string or NULL, taken
    unsafe { owned(p) }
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
    // SAFETY: the message and capabilities, freed once; C strings
    unsafe {
        let c = lsp_parse_capabilities(res(&m));
        assert_ne!((*c).utf8_positions, 0);
        assert_ne!((*c).definition, 0);
        assert_eq!((*c).declaration, 0);
        assert_ne!((*c).hover, 0);
        assert_ne!((*c).references, 0);
        assert_ne!((*c).signature_help, 0);
        assert_eq!((*c).workspace_symbol, 0);
        assert_ne!((*c).formatting, 0);
        assert_eq!((*c).range_formatting, 0);
        assert_ne!((*c).code_action, 0);
        assert_ne!((*c).code_action_resolve, 0);
        assert_ne!((*c).execute_command, 0);
        assert_eq!(borrowed((*c).signature_triggers), Some("(,)"));
        assert_eq!(borrowed((*c).server_name), Some("clangd"));
        assert_ne!(lsp_capabilities_provides(c, c"hoverProvider".as_ptr()), 0);
        assert_ne!(lsp_capabilities_provides(c, c"codeActionProvider".as_ptr()), 0);
        assert_eq!(lsp_capabilities_provides(c, c"declarationProvider".as_ptr()), 0);
        assert_eq!(lsp_capabilities_provides(c, c"foldingRangeProvider".as_ptr()), 0);
        assert_eq!(lsp_capabilities_provides(null(), c"hoverProvider".as_ptr()), 0);
        lsp_capabilities_free(c);
    }
    free(m);
}

fn locations() {
    // SAFETY: the messages and arrays, freed once
    unsafe {
        let m = parse(concat!(
            "{\"id\":1,\"result\":{\"uri\":\"file:///p/a.c\",\"range\":{\"start\":{\"line\":4,\"character\":2},",
            "\"end\":{\"line\":4,\"character\":6}}}}"
        ));
        let l = lsp_parse_locations(res(&m));
        assert_eq!(items::<LspLocation>(l).len(), 1);
        let loc = items::<LspLocation>(l)[0];
        assert_path((*loc).path, "/p/a.c");
        assert_eq!((*loc).line, 4);
        assert_eq!((*loc).column, 2);
        unref(l);
        free(m);
        // LocationLink[]: the selection range
        let m = parse(concat!(
            "{\"id\":1,\"result\":[{\"targetUri\":\"file:///p/b.h\",\"targetRange\":{\"start\":{\"line\":1,\"character\":0},",
            "\"end\":{\"line\":9,\"character\":1}},\"targetSelectionRange\":{\"start\":{\"line\":2,\"character\":5},",
            "\"end\":{\"line\":2,\"character\":9}}},{\"targetUri\":\"untitled:x\",\"targetRange\":{}}]}"
        ));
        let l = lsp_parse_locations(res(&m));
        assert_eq!(items::<LspLocation>(l).len(), 1);
        let loc = items::<LspLocation>(l)[0];
        assert_path((*loc).path, "/p/b.h");
        assert_eq!((*loc).line, 2);
        assert_eq!((*loc).column, 5);
        unref(l);
        free(m);
        let m = parse("{\"id\":1,\"result\":null}");
        let l = lsp_parse_locations(res(&m));
        assert_eq!(items::<LspLocation>(l).len(), 0);
        unref(l);
        free(m);
    }
}

fn hover() {
    // SAFETY: the messages, freed once
    unsafe {
        let m = parse("{\"id\":1,\"result\":{\"contents\":{\"kind\":\"markdown\",\"value\":\"### function `add`\\n\\nAdds.\"}}}");
        assert_eq!(s(lsp_parse_hover(res(&m))).as_deref(), Some("### function `add`\n\nAdds."));
        free(m);
        let m = parse("{\"id\":1,\"result\":{\"contents\":[{\"language\":\"python\",\"value\":\"def f(x)\"},\"Doc text\"]}}");
        assert_eq!(s(lsp_parse_hover(res(&m))).as_deref(), Some("```python\ndef f(x)\n```\n\nDoc text"));
        free(m);
        let m = parse("{\"id\":1,\"result\":{\"contents\":\"\"}}");
        assert!(lsp_parse_hover(res(&m)).is_null());
        free(m);
        let m = parse("{\"id\":1,\"result\":null}");
        assert!(lsp_parse_hover(res(&m)).is_null());
        free(m);
    }
}

fn signature() {
    // SAFETY: the messages and signatures, freed once
    unsafe {
        let m = parse(concat!(
            "{\"id\":1,\"result\":{\"signatures\":[{\"label\":\"int add(int a, int b)\",",
            "\"documentation\":{\"kind\":\"markdown\",\"value\":\"Sum.\"},",
            "\"parameters\":[{\"label\":[8,13]},{\"label\":[15,20]}]}],",
            "\"activeSignature\":0,\"activeParameter\":1}}"
        ));
        let sg = lsp_parse_signature_help(res(&m));
        assert_eq!(borrowed((*sg).label), Some("int add(int a, int b)"));
        assert_eq!(borrowed((*sg).documentation), Some("Sum."));
        assert_eq!((*sg).param_start, 15);
        assert_eq!((*sg).param_end, 20);
        assert_eq!((*sg).count, 1);
        lsp_signature_free(sg);
        free(m);
        // String labels, per-signature active parameter, UTF-16 offsets
        let m = parse(concat!(
            "{\"id\":1,\"result\":{\"signatures\":[{\"label\":\"f(é, x)\",\"activeParameter\":1,",
            "\"parameters\":[{\"label\":\"é\"},{\"label\":\"x\"}]},{\"label\":\"g()\"}],\"activeSignature\":0}}"
        ));
        let sg = lsp_parse_signature_help(res(&m));
        assert_eq!((*sg).param_start, 6);
        assert_eq!((*sg).param_end, 7);
        assert_eq!((*sg).count, 2);
        lsp_signature_free(sg);
        free(m);
        let m = parse("{\"id\":1,\"result\":{\"signatures\":[]}}");
        assert!(lsp_parse_signature_help(res(&m)).is_null());
        free(m);
    }
}

fn symbols() {
    // SAFETY: the messages and arrays, freed once
    unsafe {
        let m = parse(concat!(
            "{\"id\":1,\"result\":[{\"name\":\"Shop\",\"kind\":5,\"range\":{\"start\":{\"line\":0,\"character\":0}},",
            "\"selectionRange\":{\"start\":{\"line\":0,\"character\":6}},\"children\":[",
            "{\"name\":\"add\",\"detail\":\"(int)\",\"kind\":6,\"range\":{\"start\":{\"line\":2,\"character\":4}},",
            "\"selectionRange\":{\"start\":{\"line\":2,\"character\":8}}}]},",
            "{\"name\":\"main\",\"kind\":12,\"range\":{\"start\":{\"line\":9,\"character\":0}}}]}"
        ));
        let syms = lsp_parse_symbols(res(&m));
        assert_eq!(items::<LspSymbol>(syms).len(), 3);
        let sy = items::<LspSymbol>(syms)[1];
        assert_eq!(borrowed((*sy).name), Some("add"));
        assert_eq!(borrowed((*sy).container), Some("Shop"));
        assert_eq!(borrowed((*sy).detail), Some("(int)"));
        assert_eq!((*sy).kind, CODE_SYM_METHOD);
        assert_eq!((*sy).line, 2);
        assert_eq!((*sy).column, 8);
        assert_eq!((*items::<LspSymbol>(syms)[2]).kind, CODE_SYM_FUNCTION);
        unref(syms);
        free(m);
        let m = parse(concat!(
            "{\"id\":1,\"result\":[{\"name\":\"x\",\"kind\":13,\"containerName\":\"m\",\"location\":{\"uri\":\"file:///p/a.py\",",
            "\"range\":{\"start\":{\"line\":3,\"character\":1}}}}]}"
        ));
        let syms = lsp_parse_symbols(res(&m));
        let sy = items::<LspSymbol>(syms)[0];
        assert_path((*sy).path, "/p/a.py");
        assert_eq!(borrowed((*sy).container), Some("m"));
        assert_eq!((*sy).kind, CODE_SYM_VARIABLE);
        unref(syms);
        free(m);
    }
}

fn diagnostics() {
    let m = parse(concat!(
        "{\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":\"file:///p/a.c\",",
        "\"diagnostics\":[{\"range\":{\"start\":{\"line\":2,\"character\":4},\"end\":{\"line\":2,",
        "\"character\":9}},\"severity\":2,\"message\":\"unused variable\",\"source\":\"clang\"},",
        "{\"range\":{\"start\":{\"line\":5,\"character\":0}},\"message\":\"x\"},{\"message\":\"no range\"}]}}"
    ));
    // SAFETY: the message and array, freed once
    unsafe {
        let mut path = null_mut();
        let d = lsp_parse_diagnostics(prm(&m), &mut path);
        assert_path(path, "/p/a.c");
        assert_eq!(items::<LspDiagnostic>(d).len(), 2);
        let first = items::<LspDiagnostic>(d)[0];
        assert_eq!((*first).severity, LSP_SEVERITY_WARNING);
        assert_eq!((*first).end_column, 9);
        assert_eq!(borrowed((*first).source), Some("clang"));
        let second = items::<LspDiagnostic>(d)[1];
        assert_eq!((*second).severity, LSP_SEVERITY_ERROR);
        assert_eq!((*second).end_line, 5);
        unref(d);
        glib::ffi::g_free(path.cast());
    }
    free(m);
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
    // SAFETY: C strings; the messages and lists, freed once
    unsafe {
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
        let cl = lsp_parse_completions(res(&m));
        assert_ne!((*cl).incomplete, 0);
        assert_eq!(items::<LspCompletionItem>((*cl).items).len(), 1);
        let it = items::<LspCompletionItem>((*cl).items)[0];
        assert_eq!(borrowed((*it).label), Some("alpha"));
        assert_eq!((*it).kind, CODE_SYM_FUNCTION);
        assert_eq!(borrowed((*it).detail), Some("int alpha(void)"));
        assert_eq!(borrowed((*it).documentation), Some("docs"));
        assert_ne!((*it).has_edit, 0);
        assert_eq!((*it).edit_start_col, 2);
        assert_eq!((*it).edit_end_col, 5);
        assert_eq!(borrowed((*it).edit_text), Some("alpha()"));
        lsp_completion_list_free(cl);
        free(m);

        // Plain array form
        let m = parse("{\"id\":1,\"result\":[{\"label\":\"beta\",\"kind\":5}]}");
        let cl = lsp_parse_completions(res(&m));
        assert_eq!((*cl).incomplete, 0);
        assert_eq!(items::<LspCompletionItem>((*cl).items).len(), 1);
        assert_eq!((*items::<LspCompletionItem>((*cl).items)[0]).kind, CODE_SYM_FIELD);
        lsp_completion_list_free(cl);
        free(m);
    }
}

fn rename() {
    // SAFETY: C strings; the messages and edits, freed once
    unsafe {
        let p = st(lsp_params_rename(b"/p/a.c", 1, 4, b"new_fn"));
        assert!(p.contains("\"newName\":\"new_fn\""));

        let m = parse(concat!(
            "{\"id\":1,\"result\":{\"range\":{\"start\":{\"line\":1,\"character\":4},",
            "\"end\":{\"line\":1,\"character\":7}},\"placeholder\":\"foo\"}}"
        ));
        let (mut sl, mut sc, mut el, mut ec) = (0, 0, 0, 0);
        let mut ph = null_mut();
        assert_ne!(lsp_parse_prepare_rename(res(&m), &mut sl, &mut sc, &mut el, &mut ec, &mut ph), 0);
        assert_eq!(sl, 1);
        assert_eq!(sc, 4);
        assert_eq!(ec, 7);
        let _ = el;
        assert_eq!(s(ph).as_deref(), Some("foo"));
        free(m);

        // WorkspaceEdit with changes map
        let m = parse(concat!(
            "{\"id\":2,\"result\":{\"changes\":{\"file:///p/a.c\":[",
            "{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,\"character\":3}},",
            "\"newText\":\"bar\"}]}}}"
        ));
        let ws = lsp_parse_workspace_edit(res(&m));
        assert!(!ws.is_null());
        assert_eq!(items::<LspFileEdits>((*ws).files).len(), 1);
        let fe = items::<LspFileEdits>((*ws).files)[0];
        assert_path((*fe).path, "/p/a.c");
        assert_eq!(items::<LspTextEdit>((*fe).edits).len(), 1);
        assert_eq!(borrowed((*items::<LspTextEdit>((*fe).edits)[0]).new_text), Some("bar"));
        lsp_workspace_edit_free(ws);
        free(m);

        // WorkspaceEdit with documentChanges
        let m = parse(concat!(
            "{\"id\":3,\"result\":{\"documentChanges\":[{\"textDocument\":{\"uri\":\"file:///p/b.c\",\"version\":1},",
            "\"edits\":[{\"range\":{\"start\":{\"line\":2,\"character\":1},\"end\":{\"line\":2,\"character\":4}},",
            "\"newText\":\"baz\"}]}]}}"
        ));
        let ws = lsp_parse_workspace_edit(res(&m));
        assert!(!ws.is_null());
        assert_eq!(items::<LspFileEdits>((*ws).files).len(), 1);
        let fe = items::<LspFileEdits>((*ws).files)[0];
        assert_path((*fe).path, "/p/b.c");
        assert_eq!(borrowed((*items::<LspTextEdit>((*fe).edits)[0]).new_text), Some("baz"));
        lsp_workspace_edit_free(ws);
        free(m);
    }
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
