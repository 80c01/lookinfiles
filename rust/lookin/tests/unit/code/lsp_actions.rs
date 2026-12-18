//! lsp_actions: the parameters of formatting, code action and command
//! requests, the text edits, code actions (sorted: preferred, quick fixes,
//! the rest, disabled last) and applyEdit parsed.

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::code::lsp_actions::*;
use lookin::code::lsp_protocol::{lsp_workspace_edit_free, LspDiagnostic, LspFileEdits, LspTextEdit, LspWorkspaceEdit};
use lookin::formats::json_view::{json_value_free, json_value_parse, JsonValue};
use lookin::glib::{ptr_array_items, GPtrArray};
use std::ffi::{c_char, c_int};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "lsp_actions",
    display: false,
    cases: &[("params", params), ("text_edits", text_edits), ("code_actions", code_actions), ("apply_edit", apply_edit)],
    ..Suite::BASE
};

// LspSeverity (src/code/lsp_protocol.h)
use lookin::code::lsp_protocol::LSP_SEVERITY_WARNING;

/// LspCodeAction (src/code/lsp_actions.h)
#[repr(C)]
struct CodeAction {
    title: *mut c_char,
    kind: *mut c_char,
    preferred: c_int,
    disabled: *mut c_char,
    edit: *mut LspWorkspaceEdit,
    command: *mut c_char,
    arguments: *mut c_char,
    json: *mut c_char,
}

/// The value of a JSON text (the text is kept with the tree: freed together)
fn parse(json: &str) -> (*mut JsonValue, std::ffi::CString) {
    let keep = cstr(json);
    // SAFETY: keep holds json.len() bytes and outlives the tree
    let v = unsafe { json_value_parse(keep.as_ptr(), json.len(), null_mut()) };
    assert!(!v.is_null());
    (v, keep)
}

fn free(v: *mut JsonValue) {
    // SAFETY: a value of parse()
    unsafe { json_value_free(v) };
}

fn unref(a: *mut GPtrArray) {
    // SAFETY: an array the case owns
    unsafe { glib::ffi::g_ptr_array_unref(a.cast()) };
}

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string alive while the case reads it
    unsafe { borrowed(p) }
}

fn params() {
    // SAFETY: C strings; the results handed over
    unsafe {
        let p = owned(lsp_params_formatting(c"/w/a.c".as_ptr(), 4, 1)).unwrap();
        assert_eq!(
            p,
            concat!(
                "{\"textDocument\":{\"uri\":\"file:///w/a.c\"},\"options\":{\"tabSize\":4,",
                "\"insertSpaces\":true,\"trimTrailingWhitespace\":true,\"insertFinalNewline\":true}}"
            )
        );
        let p = owned(lsp_params_range_formatting(c"/w/a.c".as_ptr(), 1, 0, 3, 2, 8, 0)).unwrap();
        assert!(p.contains("\"range\":{\"start\":{\"line\":1,\"character\":0},\"end\":{\"line\":3,\"character\":2}}"));
        assert!(p.contains("\"tabSize\":8,\"insertSpaces\":false"));

        let diags = glib::ffi::g_ptr_array_new();
        let mut d = LspDiagnostic {
            line: 2,
            column: 4,
            end_line: 2,
            end_column: 9,
            severity: LSP_SEVERITY_WARNING,
            message: c"unused \"x\"".as_ptr().cast_mut(),
            source: c"clang".as_ptr().cast_mut(),
        };
        glib::ffi::g_ptr_array_add(diags, (&mut d as *mut LspDiagnostic).cast());
        let p = owned(lsp_params_code_action(c"/w/a.c".as_ptr(), 2, 4, 2, 4, diags.cast())).unwrap();
        assert_eq!(
            p,
            concat!(
                "{\"textDocument\":{\"uri\":\"file:///w/a.c\"},\"range\":{\"start\":{\"line\":2,",
                "\"character\":4},\"end\":{\"line\":2,\"character\":4}},\"context\":{\"diagnostics\":[{",
                "\"range\":{\"start\":{\"line\":2,\"character\":4},\"end\":{\"line\":2,\"character\":9}},",
                "\"severity\":2,\"message\":\"unused \\\"x\\\"\",\"source\":\"clang\"}]}}"
            )
        );
        glib::ffi::g_ptr_array_unref(diags);
        let p = owned(lsp_params_code_action(c"/w/a.c".as_ptr(), 0, 0, 0, 0, null())).unwrap();
        assert!(p.contains("\"context\":{\"diagnostics\":[]}"));

        let p = owned(lsp_params_execute_command(c"clangd.applyFix".as_ptr(), c"[{\"a\":1}]".as_ptr()));
        assert_eq!(p.as_deref(), Some("{\"command\":\"clangd.applyFix\",\"arguments\":[{\"a\":1}]}"));
        let p = owned(lsp_params_execute_command(c"x".as_ptr(), null()));
        assert_eq!(p.as_deref(), Some("{\"command\":\"x\"}"));
    }
}

fn text_edits() {
    let (v, _keep) = parse(concat!(
        "[{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,\"character\":3}},",
        "\"newText\":\"int\"},{\"range\":{}},{\"range\":{\"start\":{\"line\":4,\"character\":1},",
        "\"end\":{\"line\":5,\"character\":0}},\"newText\":\"\"}]"
    ));
    // SAFETY: a parsed value; the array holds LspTextEdit
    unsafe {
        let edits = lsp_parse_text_edits(v);
        let items = ptr_array_items::<LspTextEdit>(edits);
        assert_eq!(items.len(), 2);
        let e = &*items[1];
        assert_eq!(e.start_line, 4);
        assert_eq!(e.start_col, 1);
        assert_eq!(e.end_line, 5);
        assert_eq!(s(e.new_text), Some(""));
        unref(edits);
    }
    free(v);
    let (v, _keep) = parse("null");
    // SAFETY: a parsed value
    assert!(unsafe { lsp_parse_text_edits(v) }.is_null());
    free(v);
}

fn code_actions() {
    let (v, _keep) = parse(concat!(
        "[{\"title\":\"Run tests\",\"command\":\"run\",\"arguments\":[1,\"a\"]},",
        "{\"title\":\"Extract\",\"kind\":\"refactor.extract\",\"data\":{\"id\":7}},",
        "{\"title\":\"Not here\",\"kind\":\"refactor\",\"disabled\":{\"reason\":\"no selection\"}},",
        "{\"title\":\"Add ;\",\"kind\":\"quickfix\",\"edit\":{\"changes\":{\"file:///w/a.c\":[{\"range\":",
        "{\"start\":{\"line\":1,\"character\":5},\"end\":{\"line\":1,\"character\":5}},\"newText\":\";\"}]}}},",
        "{\"title\":\"Include <stdio.h>\",\"kind\":\"quickfix\",\"isPreferred\":true,",
        "\"command\":{\"title\":\"x\",\"command\":\"clangd.applyFix\",\"arguments\":[{\"f\":2}]}},",
        "{\"kind\":\"quickfix\"}]"
    ));
    // SAFETY: a parsed value; the array holds LspCodeAction
    unsafe {
        let list = lsp_parse_code_actions(v);
        let items: Vec<&CodeAction> = ptr_array_items::<CodeAction>(list).iter().map(|&p| &*p).collect();
        assert_eq!(items.len(), 5);
        let order = ["Include <stdio.h>", "Add ;", "Run tests", "Extract", "Not here"];
        for (a, want) in items.iter().zip(order) {
            assert_eq!(s(a.title), Some(want));
        }
        let inc = items[0];
        assert_ne!(inc.preferred, 0);
        assert!(inc.edit.is_null());
        assert_eq!(s(inc.command), Some("clangd.applyFix"));
        assert_eq!(s(inc.arguments), Some("[{\"f\":2}]"));
        let semi = items[1];
        assert!(!semi.edit.is_null());
        let files = ptr_array_items::<LspFileEdits>((*semi.edit).files);
        assert_eq!(files.len(), 1);
        assert_eq!(s((*files[0]).path), Some("/w/a.c"));
        assert!(semi.command.is_null());
        let run = items[2];
        assert_eq!(s(run.command), Some("run"));
        assert_eq!(s(run.arguments), Some("[1,\"a\"]"));
        assert!(run.kind.is_null());
        let ext = items[3];
        assert_eq!(s(ext.json), Some("{\"title\":\"Extract\",\"kind\":\"refactor.extract\",\"data\":{\"id\":7}}"));
        let off = items[4];
        assert_eq!(s(off.disabled), Some("no selection"));
        unref(list);
    }
    free(v);

    let (v, _keep) = parse("[]");
    // SAFETY: a parsed value
    assert!(unsafe { lsp_parse_code_actions(v) }.is_null());
    free(v);
}

fn apply_edit() {
    let (v, _keep) = parse(concat!(
        "{\"label\":\"fix\",\"edit\":{\"documentChanges\":[{\"textDocument\":{\"uri\":",
        "\"file:///w/b.c\",\"version\":3},\"edits\":[{\"range\":{\"start\":{\"line\":0,",
        "\"character\":0},\"end\":{\"line\":0,\"character\":0}},\"newText\":\"#include <x.h>\\n\"}]}]}}"
    ));
    // SAFETY: a parsed value; the edit handed over
    unsafe {
        let edit = lsp_parse_apply_edit(v) as *mut LspWorkspaceEdit;
        assert!(!edit.is_null());
        let fe = &*ptr_array_items::<LspFileEdits>((*edit).files)[0];
        assert_eq!(s(fe.path), Some("/w/b.c"));
        let te = &*ptr_array_items::<LspTextEdit>(fe.edits)[0];
        assert_eq!(s(te.new_text), Some("#include <x.h>\n"));
        lsp_workspace_edit_free(edit);
    }
    free(v);
    // SAFETY: NULL
    assert!(unsafe { lsp_parse_apply_edit(null()) }.is_null());
}
