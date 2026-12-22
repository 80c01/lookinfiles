//! code_diag, with the tabs found by editor_find_tab(): diagnostics stored
//! for a file are known, listed, counted, found at a position (Markdown,
//! escaped) and on a line (one plain line, the most severe), stepped
//! through (wrapping); underlines cover their range, a word for an empty
//! range, the line of an error; a task's messages join them (character
//! columns made bytes, the same line and severity as the server's
//! dropped), sorted in the snapshot; forget and a new task drop them;
//! every change is announced.

use lookin::core::app_types::App;
use crate::support::app::app_new;
use crate::support::display::no_display;
use crate::support::text::{iter, set_text};
use crate::support::widget_tree::unref;
use crate::support::{cstr, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkTextBuffer;
use lookin::code::code_diag::*;
use lookin::code::lsp_protocol::LspDiagnostic;
use lookin::core::app_events::*;
use lookin::core::app_types::{app_static, AppData, EditorTab};
use std::cell::RefCell;
use std::ffi::{c_int, c_uint};
use std::ptr::null_mut;
use lookin::core::app_events::APP_EVENT_DIAGNOSTICS_CHANGED;

pub const SUITE: Suite = Suite { name: "code_diag", display: true, cases: &[("store", store)], ..Suite::BASE };

// AppEvent (core/app_events.rs)
// LspSeverity (code/lsp_protocol.rs)
use lookin::code::lsp_protocol::{LSP_SEVERITY_ERROR, LSP_SEVERITY_WARNING};
const LSP_SEVERITY_HINT: c_int = 4;

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
}

fn log() -> String {
    LOG.with_borrow(String::clone)
}

fn log_clear() {
    LOG.with_borrow_mut(String::clear);
}

fn on_status(_app: App) {
    LOG.with_borrow_mut(|l| l.push_str("status;"));
}

fn on_diags(_app: App) {
    LOG.with_borrow_mut(|l| l.push_str("diags;"));
}

fn opt(s: Option<&str>) -> Option<std::ffi::CString> {
    s.map(cstr)
}

fn diag(line: i32, col: i32, end_line: i32, end_col: i32, sev: c_int, message: &str, source: Option<&str>) -> LspDiagnostic {
    LspDiagnostic { line, column: col, end_line, end_column: end_col, severity: sev, message: cstr(message), source: opt(source) }
}

/// The ranges of a tag, as character offsets "s-e s-e"
fn ranges(buf: *mut GtkTextBuffer, name: &str) -> String {
    let n = cstr(name);
    let mut s = String::new();
    // SAFETY: a live buffer
    unsafe {
        let tag = g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table(buf), n.as_ptr());
        if tag.is_null() {
            return s;
        }
        let mut it = iter();
        g::gtk_text_buffer_get_start_iter(buf, &mut it);
        let mut inside = g::gtk_text_iter_has_tag(&it, tag) != 0;
        if inside {
            s.push('0');
        }
        while g::gtk_text_iter_forward_to_tag_toggle(&mut it, tag) != 0 {
            let sep = if inside { "-" } else if !s.is_empty() { " " } else { "" };
            s.push_str(&format!("{sep}{}", g::gtk_text_iter_get_offset(&it)));
            inside = !inside;
        }
    }
    s
}

/// "int x = y\nfoo bar\n\nend"
const TEXT: &str = "int x = y\nfoo bar\n\nend";

fn known(app: *mut AppData, path: &str) -> bool {
    code_diag_known(app_static(app), path.as_bytes())
}

fn at(app: *mut AppData, tab: *mut EditorTab, line: i32, index: i32) -> Option<String> {
    code_diag_at(app_static(app), &crate::support::editor::tab_rc(tab), line, index).map(|s| String::from_utf8(s).unwrap())
}

fn on_line(app: *mut AppData, tab: *mut EditorTab, line: i32, sev: &mut c_int) -> Option<String> {
    let (text, severity) = code_diag_line(app_static(app), &crate::support::editor::tab_rc(tab), line).unzip();
    *sev = severity.unwrap_or(LSP_SEVERITY_ERROR);
    text.map(|s| String::from_utf8(s).unwrap())
}

fn step(app: *mut AppData, tab: *mut EditorTab, line: i32, index: i32, forward: bool, l: &mut i32, c: &mut i32) -> bool {
    match code_diag_step(app_static(app), &crate::support::editor::tab_rc(tab), line, index, forward) {
        Some((sl, sc, _)) => {
            (*l, *c) = (sl, sc);
            true
        }
        None => false,
    }
}

fn count(app: *mut AppData, tab: *mut EditorTab, errors: &mut c_uint, warnings: &mut c_uint) {
    (*errors, *warnings) = code_diag_count(app_static(app), &crate::support::editor::tab_rc(tab));
}

fn entry(path: &str, d: LspDiagnostic) -> CodeDiagEntry {
    CodeDiagEntry { path: cstr(path), diag: d }
}

fn ld(line: i32, column: i32, severity: c_int, message: &str, source: Option<&str>) -> LspDiagnostic {
    LspDiagnostic { line, column, end_line: 0, end_column: 0, severity, message: cstr(message), source: opt(source) }
}

fn store() {
    if no_display() {
        return;
    }
    let app = app_new();
    log_clear();
    // SAFETY: a zeroed AppData and its tab, freed at the end
    unsafe {
        app_events_subscribe(app_static(app), APP_EVENT_STATUS_CHANGED, Some(on_status));
        app_events_subscribe(app_static(app), APP_EVENT_DIAGNOSTICS_CHANGED, Some(on_diags));
        let tab = crate::support::editor::tab_new(std::ptr::null_mut(), Some("/p/a.c"));
        (*tab).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        let buf = (*tab).buffer.ptr();
        set_text(buf, TEXT);
        crate::support::editor::list_set(&(*app).editors, &[tab]);

        assert!(!known(app, "/p/a.c"));
        assert!(code_diag_file(app_static(app), b"/p/a.c").is_empty());
        let d = vec![
            diag(1, 4, 1, 7, LSP_SEVERITY_WARNING, "unused *bar*", Some("clang")),
            diag(0, 9, 0, 9, LSP_SEVERITY_ERROR, "expected ';'\nafter y", None), // line end
            diag(1, 0, 1, 0, LSP_SEVERITY_HINT, "hint", None),                    // a word
        ];
        code_diag_store(app_static(app), b"/p/a.c", None, d);
        assert_eq!(log(), "status;diags;");
        assert!(known(app, "/p/a.c"));
        assert!(!known(app, "/p/b.c"));

        // Underlines: the range, the word before a line end, the word at an empty range; the error's line
        assert_eq!(ranges(buf, "lsp-warning"), "14-17");
        assert_eq!(ranges(buf, "lsp-error"), "4-9"); // "y" starts a word: back to the one before (as the C)
        assert_eq!(ranges(buf, "lsp-hint"), "10-13");
        assert_eq!(ranges(buf, "lsp-error-line"), "0-10");

        let (mut errors, mut warnings): (c_uint, c_uint) = (9, 9);
        count(app, tab, &mut errors, &mut warnings);
        assert_eq!(errors, 1);
        assert_eq!(warnings, 1);

        assert_eq!(at(app, tab, 1, 5).as_deref(), Some("**warning** (clang): unused \\*bar\\*"));
        // the hint, one past an empty range
        assert_eq!(at(app, tab, 1, 0).as_deref(), Some("**hint**: hint"));
        assert_eq!(at(app, tab, 2, 0), None);

        let mut sev: c_int = 0;
        // the warning before the hint
        assert_eq!(on_line(app, tab, 1, &mut sev).as_deref(), Some("unused *bar* [clang]"));
        assert_eq!(sev, LSP_SEVERITY_WARNING);
        assert_eq!(on_line(app, tab, 0, &mut sev).as_deref(), Some("expected ';' after y"));
        assert_eq!(sev, LSP_SEVERITY_ERROR);
        assert_eq!(on_line(app, tab, 3, &mut sev), None);

        // Steps: forward from the start, then wrapping; backward
        let (mut l, mut c) = (-1, -1);
        let (gl, gc, got) = code_diag_step(app_static(app), &crate::support::editor::tab_rc(tab), 0, 0, true).unwrap();
        assert_eq!(gl, 0);
        assert_eq!(gc, 9);
        assert_eq!(got.message.to_str(), Ok("expected ';'\nafter y"));
        assert!(step(app, tab, 1, 0, true, &mut l, &mut c));
        assert_eq!(c, 4);
        assert!(step(app, tab, 1, 4, true, &mut l, &mut c)); // wraps
        assert_eq!(l, 0);
        assert!(step(app, tab, 1, 4, false, &mut l, &mut c));
        assert_eq!(l, 1);
        assert_eq!(c, 0);
        assert!(step(app, tab, 0, 0, false, &mut l, &mut c)); // wraps
        assert_eq!(c, 4);

        // A task: character columns made bytes; the same line and severity as the server's dropped
        set_text(buf, "é x = y\nfoo bar\n\nend");
        let entries = [
            entry("/p/./a.c", ld(0, 2, LSP_SEVERITY_WARNING, "task", None)),
            entry("/p/a.c", ld(1, 1, LSP_SEVERITY_WARNING, "same", None)),
            entry("/q/z.c", ld(4, 7, LSP_SEVERITY_ERROR, "closed", Some("gcc"))),
        ];
        log_clear();
        code_diag_set_task(app_static(app), &entries);
        assert_eq!(log(), "status;diags;");
        assert!(known(app, "/q/z.c"));
        let all = code_diag_all(app_static(app));
        let s: String = all
            .iter()
            .map(|x| {
                format!("{} {}:{} {};", x.path.to_str().unwrap(), x.diag.line, x.diag.column, x.diag.message.to_str().unwrap())
            })
            .collect();
        assert_eq!(
            s,
            concat!(
                "/p/a.c 0:3 task;/p/a.c 0:9 expected ';'\nafter y;/p/a.c 1:0 hint;/p/a.c 1:4 unused *bar*;",
                "/q/z.c 4:7 closed;"
            )
        );
        count(app, tab, &mut errors, &mut warnings);
        assert_eq!(warnings, 2);

        // Forget the server's; an empty task drops the task's
        log_clear();
        code_diag_forget(app_static(app), b"/p/a.c");
        code_diag_forget(app_static(app), b"/p/a.c"); // nothing left: not announced
        assert_eq!(log(), "status;diags;");
        assert!(known(app, "/p/a.c"));
        code_diag_set_task(app_static(app), &[]);
        assert!(!known(app, "/p/a.c"));
        assert_eq!(ranges(buf, "lsp-warning"), "");
        assert_eq!(code_diag_all(app_static(app)).len(), 0);
        log_clear();
        code_diag_set_task(app_static(app), &[]); // nothing before, nothing now: quiet
        assert_eq!(log(), "");

        code_diag_shutdown(app_static(app));
        assert!(!code_diag_exists(app_static(app)));
        (*app).editors.borrow_mut().clear();
        unref(buf);
        (*tab).path.clear();
        crate::support::editor::tab_free(tab);
    }
}
