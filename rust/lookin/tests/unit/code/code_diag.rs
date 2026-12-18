//! code_diag, with the tabs found by editor_find_tab(): diagnostics stored
//! for a file are known, listed, counted, found at a position (Markdown,
//! escaped) and on a line (one plain line, the most severe), stepped
//! through (wrapping); underlines cover their range, a word for an empty
//! range, the line of an error; a task's messages join them (character
//! columns made bytes, the same line and severity as the server's
//! dropped), sorted in the snapshot; forget and a new task drop them;
//! every change is announced.

use crate::support::app::{app_new, gstr};
use crate::support::display::no_display;
use crate::support::text::{iter, set_text};
use crate::support::widget_tree::unref;
use crate::support::{borrowed, cstr, owned, Suite};
use glib::ffi as gf;
use gtk4::ffi as g;
use gtk4::ffi::GtkTextBuffer;
use lookin::code::code_diag::*;
use lookin::code::lsp_protocol::{lsp_diagnostic_free, LspDiagnostic};
use lookin::core::app_events::*;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::glib::ptr_array_items;
use std::cell::RefCell;
use std::ffi::{c_int, c_uint};
use std::ptr::null_mut;
use lookin::core::app_events::APP_EVENT_DIAGNOSTICS_CHANGED;

pub const SUITE: Suite = Suite { name: "code_diag", display: true, cases: &[("store", store)], ..Suite::BASE };

// AppEvent (src/core/app_events.h)
// LspSeverity (src/code/lsp_protocol.h)
const LSP_SEVERITY_ERROR: c_int = 1;
const LSP_SEVERITY_WARNING: c_int = 2;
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

unsafe extern "C" fn on_status(_app: *mut AppData) {
    LOG.with_borrow_mut(|l| l.push_str("status;"));
}

unsafe extern "C" fn on_diags(_app: *mut AppData) {
    LOG.with_borrow_mut(|l| l.push_str("diags;"));
}

fn opt(s: Option<&str>) -> *mut std::ffi::c_char {
    s.map_or(null_mut(), gstr)
}

fn diag(line: i32, col: i32, end_line: i32, end_col: i32, sev: c_int, message: &str, source: Option<&str>) -> *mut LspDiagnostic {
    // SAFETY: a zeroed LspDiagnostic filled with g_malloc'd strings
    unsafe {
        let d = gf::g_malloc0(std::mem::size_of::<LspDiagnostic>()) as *mut LspDiagnostic;
        (*d).line = line;
        (*d).column = col;
        (*d).end_line = end_line;
        (*d).end_column = end_col;
        (*d).severity = sev;
        (*d).message = gstr(message);
        (*d).source = opt(source);
        d
    }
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
    let p = cstr(path);
    // SAFETY: the app, a C string
    unsafe { code_diag_known(app, p.as_ptr()) != 0 }
}

fn at(app: *mut AppData, tab: *mut EditorTab, line: i32, index: i32) -> Option<String> {
    // SAFETY: the app and its tab; the result handed over
    unsafe { owned(code_diag_at(app, tab, line, index)) }
}

fn on_line(app: *mut AppData, tab: *mut EditorTab, line: i32, sev: &mut c_int) -> Option<String> {
    // SAFETY: the app and its tab; the result handed over
    unsafe { owned(code_diag_line(app, tab, line, sev)) }
}

fn step(app: *mut AppData, tab: *mut EditorTab, line: i32, index: i32, forward: bool, l: &mut i32, c: &mut i32) -> bool {
    // SAFETY: the app and its tab, writable outputs
    unsafe { code_diag_step(app, tab, line, index, forward.into(), l, c, null_mut()) != 0 }
}

fn count(app: *mut AppData, tab: *mut EditorTab, errors: &mut c_uint, warnings: &mut c_uint) {
    // SAFETY: the app and its tab, writable outputs
    unsafe { code_diag_count(app, tab, errors, warnings) };
}

fn entry(path: &str, d: LspDiagnostic) -> *mut CodeDiagEntry {
    // SAFETY: a zeroed CodeDiagEntry
    unsafe {
        let e = gf::g_malloc0(std::mem::size_of::<CodeDiagEntry>()) as *mut CodeDiagEntry;
        (*e).path = gstr(path);
        (*e).diag = d;
        e
    }
}

fn ld(line: i32, column: i32, severity: c_int, message: &str, source: Option<&str>) -> LspDiagnostic {
    LspDiagnostic { line, column, end_line: 0, end_column: 0, severity, message: gstr(message), source: opt(source) }
}

fn store() {
    if no_display() {
        return;
    }
    let app = app_new();
    log_clear();
    // SAFETY: a zeroed AppData and its tab, freed at the end
    unsafe {
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, Some(on_status));
        app_events_subscribe(app, APP_EVENT_DIAGNOSTICS_CHANGED, Some(on_diags));
        let tab = gf::g_malloc0(std::mem::size_of::<EditorTab>()) as *mut EditorTab;
        (*tab).path = gstr("/p/a.c");
        (*tab).buffer = g::gtk_text_buffer_new(null_mut());
        let buf = (*tab).buffer;
        set_text(buf, TEXT);
        (*app).editors = gf::g_list_append(null_mut(), tab.cast());

        assert!(!known(app, "/p/a.c"));
        assert!(code_diag_file(app, c"/p/a.c".as_ptr()).is_null());
        type Free = unsafe extern "C" fn(*mut LspDiagnostic);
        let free = std::mem::transmute::<Free, unsafe extern "C" fn(gf::gpointer)>(lsp_diagnostic_free as Free);
        let d = gf::g_ptr_array_new_with_free_func(Some(free));
        gf::g_ptr_array_add(d, diag(1, 4, 1, 7, LSP_SEVERITY_WARNING, "unused *bar*", Some("clang")).cast());
        gf::g_ptr_array_add(d, diag(0, 9, 0, 9, LSP_SEVERITY_ERROR, "expected ';'\nafter y", None).cast()); // line end
        gf::g_ptr_array_add(d, diag(1, 0, 1, 0, LSP_SEVERITY_HINT, "hint", None).cast()); // a word
        code_diag_store(app, c"/p/a.c".as_ptr(), null_mut(), d.cast());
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
        let mut got: *mut LspDiagnostic = null_mut();
        assert_ne!(code_diag_step(app, tab, 0, 0, 1, &mut l, &mut c, &mut got), 0);
        assert_eq!(l, 0);
        assert_eq!(c, 9);
        assert_eq!(borrowed((*got).message), Some("expected ';'\nafter y"));
        lsp_diagnostic_free(got);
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
        type EFree = unsafe extern "C" fn(*mut CodeDiagEntry);
        let efree = std::mem::transmute::<EFree, unsafe extern "C" fn(gf::gpointer)>(code_diag_entry_free as EFree);
        let entries = gf::g_ptr_array_new_with_free_func(Some(efree));
        gf::g_ptr_array_add(entries, entry("/p/./a.c", ld(0, 2, LSP_SEVERITY_WARNING, "task", None)).cast());
        gf::g_ptr_array_add(entries, entry("/p/a.c", ld(1, 1, LSP_SEVERITY_WARNING, "same", None)).cast());
        gf::g_ptr_array_add(entries, entry("/q/z.c", ld(4, 7, LSP_SEVERITY_ERROR, "closed", Some("gcc"))).cast());
        log_clear();
        code_diag_set_task(app, entries.cast());
        gf::g_ptr_array_unref(entries);
        assert_eq!(log(), "status;diags;");
        assert!(known(app, "/q/z.c"));
        let all = code_diag_all(app);
        let s: String = ptr_array_items::<CodeDiagEntry>(all.cast_const().cast())
            .iter()
            .map(|&x| {
                let x = &*x;
                format!("{} {}:{} {};", borrowed(x.path).unwrap(), x.diag.line, x.diag.column, borrowed(x.diag.message).unwrap())
            })
            .collect();
        assert_eq!(
            s,
            concat!(
                "/p/a.c 0:3 task;/p/a.c 0:9 expected ';'\nafter y;/p/a.c 1:0 hint;/p/a.c 1:4 unused *bar*;",
                "/q/z.c 4:7 closed;"
            )
        );
        gf::g_ptr_array_unref(all.cast());
        count(app, tab, &mut errors, &mut warnings);
        assert_eq!(warnings, 2);

        // Forget the server's; an empty task drops the task's
        log_clear();
        code_diag_forget(app, c"/p/a.c".as_ptr());
        code_diag_forget(app, c"/p/a.c".as_ptr()); // nothing left: not announced
        assert_eq!(log(), "status;diags;");
        assert!(known(app, "/p/a.c"));
        code_diag_set_task(app, std::ptr::null());
        assert!(!known(app, "/p/a.c"));
        assert_eq!(ranges(buf, "lsp-warning"), "");
        let all = code_diag_all(app);
        assert_eq!((*all).len, 0);
        gf::g_ptr_array_unref(all.cast());
        log_clear();
        code_diag_set_task(app, std::ptr::null()); // nothing before, nothing now: quiet
        assert_eq!(log(), "");

        code_diag_shutdown(app);
        assert!((*app).code_diag.is_null());
        gf::g_list_free((*app).editors);
        unref(buf);
        gf::g_free((*tab).path.cast());
        gf::g_free(tab.cast());
    }
}
