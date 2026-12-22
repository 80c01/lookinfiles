//! The diagnostics of the files (code/code_diag.rs, docs/code-nav.md):
//! those a language server (code_intel) or the built-in checker
//! (code_lint) publishes for an open file, and those of the last build or
//! test task, with byte columns. Underlined in the open tabs (text tags
//! with palette roles), counted, listed (Problems tab) and stepped through.
//! Each change emits APP_EVENT_STATUS_CHANGED and
//! APP_EVENT_DIAGNOSTICS_CHANGED.
//!
//! The order of the entries (equal ones too) stays the one of the C
//! (stable sorts).

#![forbid(unsafe_code)]

use crate::code::lsp_protocol::LspDiagnostic;
use crate::core::app_events::{emit, APP_EVENT_DIAGNOSTICS_CHANGED, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::{app_static, App, AppData, EditorTab};
use crate::editor::editor::editor_tab_of_path;
use crate::editor::editor_defs::{app_tabs, tab_buffer, tab_minimap, tab_path, tab_ref};
use crate::glib::{canonicalize_filename, cstring};
use crate::theme::text_tags::{text_tag_create, TagVal};
use gtk4::prelude::*;
use gtk4::{TextBuffer, TextIter};
use std::cell::RefCell;
use std::rc::Rc;
use std::collections::{BTreeSet, HashMap};
use std::ffi::{c_int, c_uint, CString};

/// LSP_SEVERITY_ERROR, LSP_SEVERITY_WARNING
const SEVERITY_ERROR: c_int = 1;
const SEVERITY_WARNING: c_int = 2;

/// CodeDiagEntry: one diagnostic entry in a snapshot of all known
/// diagnostics
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeDiagEntry {
    pub path: CString,
    pub diag: LspDiagnostic,
}

/// Canonical path -> its diagnostics (byte columns)
type Table = HashMap<Vec<u8>, Vec<LspDiagnostic>>;

#[derive(Default)]
struct CodeDiag {
    diagnostics: Table,      // published by a server or the built-in checker
    task_diagnostics: Table, // of the last build or test task (code_diag_set_task())
}

/// The tables of app (made on first use when create), None for a NULL app
/// or before any diagnostic. Never borrowed across a call out of the module.
fn tables(app: *mut AppData, create: bool) -> Option<Rc<RefCell<CodeDiag>>> {
    if app.is_null() {
        return None;
    }
    let app = app_static(app);
    if create {
        Some(app.ext.get_or_init())
    } else {
        app.ext.get()
    }
}

/// Free everything (application exit)
pub fn code_diag_shutdown(app: *mut AppData) {
    if !app.is_null() {
        drop(app_static(app).ext.take::<RefCell<CodeDiag>>());
    }
}

/// The tables of app exist (from the first diagnostic until
/// code_diag_shutdown())
pub fn code_diag_exists(app: App) -> bool {
    app.ext.has::<RefCell<CodeDiag>>()
}

const DIAG_TAGS: [&str; 5] = ["", "lsp-error", "lsp-warning", "lsp-info", "lsp-hint"];
const DIAG_ERROR_LINE_TAG: &str = "lsp-error-line";

fn ensure_diag_tags(buf: &TextBuffer) {
    let table = buf.tag_table();
    let line_tag = table.lookup(DIAG_ERROR_LINE_TAG).unwrap_or_else(|| {
        text_tag_create(buf, Some(c"lsp-error-line"), false, &[(c"paragraph-background", TagVal::S(c"@diff_removed_bg"))])
    });
    if table.lookup("lsp-error").is_none() {
        // An int: PangoUnderline, an enum property set from its type
        use gtk4::pango::ffi::{PANGO_UNDERLINE_DOUBLE, PANGO_UNDERLINE_SINGLE};
        text_tag_create(buf, Some(c"lsp-error"), false,
                        &[(c"underline", TagVal::I(PANGO_UNDERLINE_DOUBLE)), (c"underline-rgba", TagVal::S(c"@error"))]);
        text_tag_create(buf, Some(c"lsp-warning"), false,
                        &[(c"underline", TagVal::I(PANGO_UNDERLINE_DOUBLE)),
                          (c"underline-rgba", TagVal::S(c"@warning")),
                          (c"background", TagVal::S(c"@bg_code_inline"))]);
        text_tag_create(buf, Some(c"lsp-info"), false,
                        &[(c"underline", TagVal::I(PANGO_UNDERLINE_SINGLE)), (c"underline-rgba", TagVal::S(c"@link"))]);
        text_tag_create(buf, Some(c"lsp-hint"), false,
                        &[(c"underline", TagVal::I(PANGO_UNDERLINE_SINGLE)), (c"underline-rgba", TagVal::S(c"@link"))]);
    }
    // Keep diagnostic tags above GtkSourceBuffer syntax tags
    let top = table.size() - 1;
    if top > 0 {
        line_tag.set_priority(top);
        for name in DIAG_TAGS[1..=4].iter().rev() {
            if let Some(t) = table.lookup(name) {
                t.set_priority(top);
            }
        }
    }
}

fn iter_at(buf: &TextBuffer, line: c_int, index: c_int) -> TextIter {
    let lines = buf.line_count();
    let mut it = buf.iter_at_line(line.clamp(0, lines - 1)).unwrap_or_else(|| buf.end_iter());
    let mut eol = it;
    if !eol.ends_line() {
        eol.forward_to_line_end();
    }
    it.set_line_index(index.clamp(0, eol.line_index()));
    it
}

/// The diagnostics of path (canonical) in the tables
fn file_of(cd: &CodeDiag, path: &[u8]) -> Vec<LspDiagnostic> {
    let own: &[LspDiagnostic] = cd.diagnostics.get(path).map_or(&[], Vec::as_slice);
    let task: &[LspDiagnostic] = cd.task_diagnostics.get(path).map_or(&[], Vec::as_slice);
    let mut out: Vec<LspDiagnostic> = own.to_vec();
    for t in task {
        let same = own.iter().any(|d| d.line == t.line && d.severity == t.severity);
        if !same {
            out.push(t.clone());
        }
    }
    out
}

/// The diagnostics of path (canonical): the server's (or the built-in
/// checker's) and the last task's, except a task's on a line where the
/// server reports one of the same severity (the compiler and its server
/// say the same thing twice). Empty when there is none.
pub fn code_diag_file(app: *mut AppData, path: &[u8]) -> Vec<LspDiagnostic> {
    tables(app, false).map_or_else(Vec::new, |cd| file_of(&cd.borrow(), path))
}

/// Underline the diagnostics of path in buf again
pub fn code_diag_apply_buffer(app: *mut AppData, buf: &TextBuffer, path: &[u8]) {
    if app.is_null() {
        return;
    }
    apply_buffer(buf, &code_diag_file(app, path));
    for t in app_tabs(app_static(app)) {
        if tab_ref(t).is_some_and(|t| t.buffer.ptr() == buf.as_ptr()) {
            if let Some(minimap) = tab_minimap(t) {
                minimap.queue_draw();
            }
        }
    }
}

/// Underline diags in buf (the previous ones removed)
fn apply_buffer(buf: &TextBuffer, diags: &[LspDiagnostic]) {
    ensure_diag_tags(buf);
    let (s, e) = buf.bounds();
    buf.remove_tag_by_name(DIAG_ERROR_LINE_TAG, &s, &e);
    for tag in &DIAG_TAGS[1..=4] {
        buf.remove_tag_by_name(tag, &s, &e);
    }
    let lines = buf.line_count();
    for d in diags {
        if d.severity == SEVERITY_ERROR && lines > 0 {
            let ls = buf.iter_at_line(d.line.clamp(0, lines - 1)).unwrap_or_else(|| buf.end_iter());
            let mut le = ls;
            if !le.ends_line() {
                le.forward_to_line_end();
            }
            if !le.is_end() {
                le.forward_char();
            }
            buf.apply_tag_by_name(DIAG_ERROR_LINE_TAG, &ls, &le);
        }
        let mut a = iter_at(buf, d.line, d.column);
        let mut b = iter_at(buf, d.end_line, d.end_column);
        if a == b {
            // Empty range: if at end-of-line (e.g. missing ';'), cover the
            // preceding visible word/char instead of an invisible newline
            if a.ends_line() {
                if a.line_offset() > 0 {
                    a.backward_char();
                    if a.inside_word() {
                        a.backward_word_start();
                    }
                }
            } else if b.inside_word() || b.starts_word() {
                b.forward_word_end();
            } else {
                b.forward_char();
            }
        }
        // Severity 0 (the NULL tag name of the C: nothing applied) or past
        // 4: none
        if a != b && (1..=4).contains(&d.severity) {
            buf.apply_tag_by_name(DIAG_TAGS[d.severity as usize], &a, &b);
        }
    }
}

/// Highlight and underline the diagnostics of path in its open tab
fn apply_diagnostics(app: App, path: &[u8]) {
    if let Some(buffer) = tab_buffer(editor_tab_of_path(app.as_raw(), path)) {
        code_diag_apply_buffer(app.as_raw(), &buffer, path);
    }
}

/// The order of g_ptr_array_sort() with the C's comparison (a stable sort)
fn order(c: c_int) -> std::cmp::Ordering {
    c.cmp(&0)
}

fn cmp_diag_entry(da: &CodeDiagEntry, db: &CodeDiagEntry) -> c_int {
    match da.path.as_bytes().cmp(db.path.as_bytes()) {
        std::cmp::Ordering::Less => return -1,
        std::cmp::Ordering::Greater => return 1,
        std::cmp::Ordering::Equal => {}
    }
    cmp_diag_pos(&da.diag, &db.diag)
}

/// Snapshot of all diagnostics across all files, sorted by path/line/col
pub fn code_diag_all(app: *mut AppData) -> Vec<CodeDiagEntry> {
    let Some(cd) = tables(app, false) else { return Vec::new() };
    let cd = cd.borrow();
    let paths: BTreeSet<&Vec<u8>> = cd.diagnostics.keys().chain(cd.task_diagnostics.keys()).collect();
    let mut out = Vec::new();
    for path in paths {
        for d in file_of(&cd, path) {
            out.push(CodeDiagEntry { path: cstring(path), diag: d });
        }
    }
    out.sort_by(|a, b| order(cmp_diag_entry(a, b)));
    out
}

/// The diagnostics of the file of tab
fn tab_diags(app: App, tab: *mut EditorTab) -> Vec<LspDiagnostic> {
    match (tables(app.as_raw(), false), tab_path(tab)) {
        (Some(cd), Some(path)) => file_of(&cd.borrow(), &canonicalize_filename(&path, None)),
        _ => Vec::new(),
    }
}

fn cmp_diag_pos(da: &LspDiagnostic, db: &LspDiagnostic) -> c_int {
    if da.line != db.line {
        return da.line.wrapping_sub(db.line);
    }
    if da.column != db.column {
        return da.column.wrapping_sub(db.column);
    }
    da.severity.wrapping_sub(db.severity)
}

/// Next (forward) or previous diagnostic in tab, wrapping around: its line,
/// byte index and a copy; None when tab has no diagnostics
pub fn code_diag_step(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int, forward: bool)
                      -> Option<(c_int, c_int, LspDiagnostic)> {
    if app.is_null() {
        return None;
    }
    let mut list = tab_diags(app_static(app), tab);
    if list.is_empty() {
        return None;
    }
    list.sort_by(|a, b| order(cmp_diag_pos(a, b)));
    let chosen: &LspDiagnostic = if forward {
        list.iter().find(|d| d.line > line || (d.line == line && d.column > index)).unwrap_or(&list[0])
    } else {
        list.iter()
            .rev()
            .find(|d| d.line < line || (d.line == line && d.column < index))
            .unwrap_or(&list[list.len() - 1])
    };
    Some((chosen.line, chosen.column, chosen.clone()))
}

/// NAMES of the C ("(null)": the NULL of severity 0 printed by g_string_append_printf())
const SEVERITY_NAMES: [&str; 5] = ["(null)", "error", "warning", "info", "hint"];

/// Diagnostics at the position (line, byte index) of tab as Markdown, or
/// None when there is none
pub fn code_diag_at(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int) -> Option<Vec<u8>> {
    if app.is_null() {
        return None;
    }
    let diags = tab_diags(app_static(app), tab);
    let mut out: Option<Vec<u8>> = None;
    for d in &diags {
        let after_start = line > d.line || (line == d.line && index >= d.column);
        let before_end = line < d.end_line || (line == d.end_line && index <= d.end_column.max(d.column.wrapping_add(1)));
        if !after_start || !before_end {
            continue;
        }
        let o = match out.as_mut() {
            None => out.insert(Vec::new()),
            Some(o) => {
                o.extend_from_slice(b"\n\n");
                o
            }
        };
        o.extend_from_slice(b"**");
        o.extend_from_slice(SEVERITY_NAMES.get(d.severity as usize).unwrap_or(&"(null)").as_bytes());
        o.extend_from_slice(b"**");
        if let Some(source) = &d.source {
            o.extend_from_slice(b" (");
            o.extend_from_slice(source.as_bytes());
            o.push(b')');
        }
        o.extend_from_slice(b": ");
        // Plain text in Markdown: escape the special characters
        for &c in d.message.as_bytes() {
            if b"\\`*_[]<>#|".contains(&c) {
                o.push(b'\\');
            }
            o.push(c);
        }
    }
    out
}

/// Most severe diagnostic covering 0-based line of tab as a single plain
/// line (for the editor status bar / echo area) and its severity, or None
/// when the line has none
pub fn code_diag_line(app: *mut AppData, tab: *mut EditorTab, line: c_int) -> Option<(Vec<u8>, c_int)> {
    if app.is_null() {
        return None;
    }
    if line < 0 {
        return None;
    }
    let diags = tab_diags(app_static(app), tab);
    let mut best: Option<&LspDiagnostic> = None;
    for d in &diags {
        if line < d.line || line > d.end_line {
            continue;
        }
        if best.is_none_or(|b| d.severity < b.severity || (d.severity == b.severity && d.column < b.column)) {
            best = Some(d);
        }
    }
    let best = best?;
    let mut s: Vec<u8> = Vec::new();
    let mut prev_sp = false;
    for &c in best.message.as_bytes() {
        if c == b'\n' || c == b'\r' || c == b'\t' {
            if !prev_sp && !s.is_empty() {
                s.push(b' ');
            }
            prev_sp = true;
        } else {
            s.push(c);
            prev_sp = c == b' ';
        }
    }
    if let Some(source) = best.source.as_ref().filter(|s| !s.is_empty()) {
        s.extend_from_slice(b" [");
        s.extend_from_slice(source.as_bytes());
        s.push(b']');
    }
    Some((s, best.severity))
}

/// The errors and warnings of tab's file
pub fn code_diag_count(app: *mut AppData, tab: *mut EditorTab) -> (c_uint, c_uint) {
    if app.is_null() {
        return (0, 0);
    }
    let (mut errors, mut warnings) = (0, 0);
    for d in tab_diags(app_static(app), tab) {
        if d.severity == SEVERITY_ERROR {
            errors += 1;
        } else if d.severity == SEVERITY_WARNING {
            warnings += 1;
        }
    }
    (errors, warnings)
}

/// The byte index of the 0-based character column in line of path, from
/// its open tab (a closed file is not read: the column is taken as bytes)
fn task_column_to_byte(app: App, path: &[u8], line: c_int, column: c_int) -> c_int {
    let buf = tab_buffer(editor_tab_of_path(app.as_raw(), path));
    let Some(buf) = buf.filter(|_| column > 0) else { return column.max(0) };
    if line < 0 || line >= buf.line_count() {
        return column;
    }
    let Some(mut it) = buf.iter_at_line(line) else { return column };
    let chars = it.chars_in_line();
    it.set_line_offset(column.min((chars - 1).max(0)));
    it.line_index()
}

/// The messages of the last build or test task, replacing the previous
/// task's (empty: none)
pub fn code_diag_set_task(app: *mut AppData, entries: &[CodeDiagEntry]) {
    if app.is_null() {
        return;
    }
    let Some(cd) = tables(app, true) else { return };
    if cd.borrow().task_diagnostics.is_empty() && entries.is_empty() {
        return;
    }
    // The files to underline again: those of the last task and of this one
    let old = std::mem::take(&mut cd.borrow_mut().task_diagnostics);
    let mut touched: BTreeSet<Vec<u8>> = old.into_keys().collect();
    for e in entries {
        let canon = canonicalize_filename(e.path.to_bytes(), None);
        let column = task_column_to_byte(app_static(app), &canon, e.diag.line, e.diag.column);
        cd.borrow_mut().task_diagnostics.entry(canon.clone()).or_default().push(LspDiagnostic {
            line: e.diag.line,
            column,
            end_line: e.diag.line,
            end_column: column,
            severity: e.diag.severity,
            message: e.diag.message.clone(),
            source: e.diag.source.clone(),
        });
        touched.insert(canon);
    }
    for path in &touched {
        apply_diagnostics(app_static(app), path);
    }
    emit(app_static(app), APP_EVENT_STATUS_CHANGED);
    emit(app_static(app), APP_EVENT_DIAGNOSTICS_CHANGED);
}

/// The diagnostics of path (canonical) published by its server or checker,
/// replacing the previous ones, underlined in buffer (None: the open tab of
/// path)
pub fn code_diag_store(app: *mut AppData, path: &[u8], buffer: Option<&TextBuffer>, diags: Vec<LspDiagnostic>) {
    if app.is_null() {
        return;
    }
    let Some(cd) = tables(app, true) else { return };
    cd.borrow_mut().diagnostics.insert(path.to_vec(), diags);
    match buffer {
        Some(buffer) => code_diag_apply_buffer(app, buffer, path),
        None => apply_diagnostics(app_static(app), path),
    }
    emit(app_static(app), APP_EVENT_STATUS_CHANGED);
    emit(app_static(app), APP_EVENT_DIAGNOSTICS_CHANGED);
}

/// Drop the server's diagnostics of path (closed)
pub fn code_diag_forget(app: *mut AppData, path: &[u8]) {
    let Some(cd) = tables(app, false) else { return };
    let removed = cd.borrow_mut().diagnostics.remove(path).is_some();
    if removed {
        emit(app_static(app), APP_EVENT_STATUS_CHANGED);
        emit(app_static(app), APP_EVENT_DIAGNOSTICS_CHANGED);
    }
}

/// Whether path has any diagnostic (server or task)
pub fn code_diag_known(app: *mut AppData, path: &[u8]) -> bool {
    tables(app, false).is_some_and(|cd| {
        let cd = cd.borrow();
        cd.diagnostics.contains_key(path) || cd.task_diagnostics.contains_key(path)
    })
}
