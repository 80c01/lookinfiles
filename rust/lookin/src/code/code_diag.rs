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

use crate::code::lsp_protocol::LspDiagnostic;
use crate::core::app_events::{app_emit, APP_EVENT_DIAGNOSTICS_CHANGED, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::{AppData, EditorTab};
use crate::editor::editor::editor_find_tab;
use crate::glib::{canonicalize_filename, cstr, cstring, strdup};
use crate::theme::text_tags::{text_tag_create, TagVal};
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use gtk4::{TextBuffer, TextIter};
use std::collections::{BTreeSet, HashMap};
use std::ffi::{c_char, c_int, c_uint, CString};
use std::ptr::null_mut;

type Gboolean = gtk4::glib::ffi::gboolean;

const FALSE: Gboolean = 0;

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

/// The tables of app, made on first use
unsafe fn diag_of<'a>(app: *mut AppData) -> &'a mut CodeDiag {
    if (*app).code_diag.is_null() {
        (*app).code_diag = Box::into_raw(Box::<CodeDiag>::default()).cast();
    }
    &mut *(*app).code_diag.cast::<CodeDiag>()
}

/// The tables of app, None before any diagnostic
unsafe fn tables<'a>(app: *mut AppData) -> Option<&'a CodeDiag> {
    if app.is_null() {
        return None;
    }
    (*app).code_diag.cast::<CodeDiag>().as_ref()
}

/// Free everything (application exit)
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn code_diag_shutdown(app: *mut AppData) {
    if app.is_null() || (*app).code_diag.is_null() {
        return;
    }
    drop(Box::from_raw((*app).code_diag.cast::<CodeDiag>()));
    (*app).code_diag = null_mut();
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
fn file_of<'a>(cd: &'a CodeDiag, path: &[u8]) -> Vec<&'a LspDiagnostic> {
    let own: &[LspDiagnostic] = cd.diagnostics.get(path).map_or(&[], Vec::as_slice);
    let task: &[LspDiagnostic] = cd.task_diagnostics.get(path).map_or(&[], Vec::as_slice);
    let mut out: Vec<&LspDiagnostic> = own.iter().collect();
    for t in task {
        let same = own.iter().any(|d| d.line == t.line && d.severity == t.severity);
        if !same {
            out.push(t);
        }
    }
    out
}

/// The diagnostics of path (canonical): the server's (or the built-in
/// checker's) and the last task's, except a task's on a line where the
/// server reports one of the same severity (the compiler and its server
/// say the same thing twice). Borrowed from the tables, empty when there
/// is none.
///
/// # Safety
/// `app` is NULL or the application's data; `path` NULL or a C string;
/// the diagnostics are not used after the tables change.
pub unsafe fn code_diag_file<'a>(app: *mut AppData, path: *const c_char) -> Vec<&'a LspDiagnostic> {
    match (tables(app), cstr(path)) {
        (Some(cd), Some(path)) => file_of(cd, path),
        _ => Vec::new(),
    }
}

/// Underline the diagnostics of path in buf again
///
/// # Safety
/// `app` is NULL or the application's data; `buf` NULL or a GtkTextBuffer;
/// `path` NULL or a C string.
pub unsafe extern "C" fn code_diag_apply_buffer(app: *mut AppData, buf: *mut gtk4::ffi::GtkTextBuffer, path: *const c_char) {
    if app.is_null() || buf.is_null() || path.is_null() {
        return;
    }
    let buffer: TextBuffer = from_glib_none(buf);
    apply_buffer(&buffer, &code_diag_file(app, path));
    let mut l = (*app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && (*t).buffer == buf && !(*t).minimap.is_null() {
            gtk4::ffi::gtk_widget_queue_draw((*t).minimap);
        }
        l = (*l).next;
    }
}

/// Underline diags in buf (the previous ones removed)
fn apply_buffer(buf: &TextBuffer, diags: &[&LspDiagnostic]) {
    ensure_diag_tags(buf);
    let (s, e) = buf.bounds();
    buf.remove_tag_by_name(DIAG_ERROR_LINE_TAG, &s, &e);
    for tag in &DIAG_TAGS[1..=4] {
        buf.remove_tag_by_name(tag, &s, &e);
    }
    let lines = buf.line_count();
    for &d in diags {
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
unsafe fn apply_diagnostics(app: *mut AppData, path: *const c_char) {
    let tab = editor_find_tab(app, path);
    if tab.is_null() || (*tab).buffer.is_null() {
        return;
    }
    code_diag_apply_buffer(app, (*tab).buffer, path);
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
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe fn code_diag_all(app: *mut AppData) -> Vec<CodeDiagEntry> {
    let Some(cd) = tables(app) else { return Vec::new() };
    let paths: BTreeSet<&Vec<u8>> = cd.diagnostics.keys().chain(cd.task_diagnostics.keys()).collect();
    let mut out = Vec::new();
    for path in paths {
        for d in file_of(cd, path) {
            out.push(CodeDiagEntry { path: cstring(path), diag: d.clone() });
        }
    }
    out.sort_by(|a, b| order(cmp_diag_entry(a, b)));
    out
}

/// The diagnostics of the file of tab
unsafe fn tab_diags<'a>(app: *mut AppData, tab: *mut EditorTab) -> Vec<&'a LspDiagnostic> {
    match tables(app) {
        Some(cd) if !tab.is_null() && !(*tab).path.is_null() => {
            file_of(cd, &canonicalize_filename(cstr((*tab).path).unwrap_or_default(), None))
        }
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
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and a tab.
pub unsafe fn code_diag_step(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int, forward: bool)
                             -> Option<(c_int, c_int, LspDiagnostic)> {
    let mut list = tab_diags(app, tab);
    if list.is_empty() {
        return None;
    }
    list.sort_by(|a, b| order(cmp_diag_pos(a, b)));
    let chosen: &LspDiagnostic = if forward {
        list.iter().find(|d| d.line > line || (d.line == line && d.column > index)).copied().unwrap_or(list[0])
    } else {
        list.iter()
            .rev()
            .find(|d| d.line < line || (d.line == line && d.column < index))
            .copied()
            .unwrap_or(list[list.len() - 1])
    };
    Some((chosen.line, chosen.column, chosen.clone()))
}

/// NAMES of the C ("(null)": the NULL of severity 0 printed by g_string_append_printf())
const SEVERITY_NAMES: [&str; 5] = ["(null)", "error", "warning", "info", "hint"];

/// Diagnostics at the position (line, byte index) of tab as Markdown, or
/// NULL when there is none
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and a tab.
pub unsafe extern "C" fn code_diag_at(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int) -> *mut c_char {
    let diags = tab_diags(app, tab);
    let mut out: Option<Vec<u8>> = None;
    for &d in &diags {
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
    match out {
        Some(o) => strdup(&o),
        None => null_mut(),
    }
}

/// Most severe diagnostic covering 0-based line of tab as a single plain
/// line (for the editor status bar / echo area), or NULL when the line has
/// none. Caller frees.
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and a tab;
/// `out_severity` NULL or writable.
pub unsafe extern "C" fn code_diag_line(app: *mut AppData, tab: *mut EditorTab, line: c_int, out_severity: *mut c_int)
                                        -> *mut c_char {
    if !out_severity.is_null() {
        *out_severity = SEVERITY_ERROR;
    }
    if line < 0 {
        return null_mut();
    }
    let diags = tab_diags(app, tab);
    let mut best: Option<&LspDiagnostic> = None;
    for &d in &diags {
        if line < d.line || line > d.end_line {
            continue;
        }
        if best.is_none_or(|b| d.severity < b.severity || (d.severity == b.severity && d.column < b.column)) {
            best = Some(d);
        }
    }
    let Some(best) = best else { return null_mut() };
    if !out_severity.is_null() {
        *out_severity = best.severity;
    }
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
    strdup(&s)
}

/// The errors and warnings of tab's file
///
/// # Safety
/// `app` is the application's data; `tab` NULL or a tab; the counts
/// writable.
pub unsafe extern "C" fn code_diag_count(app: *mut AppData, tab: *mut EditorTab, errors: *mut c_uint,
                                         warnings: *mut c_uint) {
    *errors = 0;
    *warnings = 0;
    for d in tab_diags(app, tab) {
        if d.severity == SEVERITY_ERROR {
            *errors += 1;
        } else if d.severity == SEVERITY_WARNING {
            *warnings += 1;
        }
    }
}

/// The byte index of the 0-based character column in line of path, from
/// its open tab (a closed file is not read: the column is taken as bytes)
unsafe fn task_column_to_byte(app: *mut AppData, path: *const c_char, line: c_int, column: c_int) -> c_int {
    let t = editor_find_tab(app, path);
    if t.is_null() || (*t).buffer.is_null() || column <= 0 {
        return column.max(0);
    }
    let buf: TextBuffer = from_glib_none((*t).buffer);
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
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe fn code_diag_set_task(app: *mut AppData, entries: &[CodeDiagEntry]) {
    if app.is_null() {
        return;
    }
    if diag_of(app).task_diagnostics.is_empty() && entries.is_empty() {
        return;
    }
    // The files to underline again: those of the last task and of this one
    let old = std::mem::take(&mut diag_of(app).task_diagnostics);
    let mut touched: BTreeSet<Vec<u8>> = old.into_keys().collect();
    for e in entries {
        let canon = canonicalize_filename(e.path.to_bytes(), None);
        let column = task_column_to_byte(app, cstring(&canon).as_ptr(), e.diag.line, e.diag.column);
        diag_of(app).task_diagnostics.entry(canon.clone()).or_default().push(LspDiagnostic {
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
        apply_diagnostics(app, cstring(path).as_ptr());
    }
    app_emit(app, APP_EVENT_STATUS_CHANGED);
    app_emit(app, APP_EVENT_DIAGNOSTICS_CHANGED);
}

/// The diagnostics of path (canonical) published by its server or checker,
/// replacing the previous ones, underlined in buffer (NULL: the open tab of
/// path)
///
/// # Safety
/// `app` is NULL or the application's data; `path` NULL or a C string;
/// `buffer` NULL or a GtkTextBuffer.
pub unsafe fn code_diag_store(app: *mut AppData, path: *const c_char, buffer: *mut gtk4::ffi::GtkTextBuffer,
                              diags: Vec<LspDiagnostic>) {
    let Some(p) = cstr(path).filter(|_| !app.is_null()) else { return };
    diag_of(app).diagnostics.insert(p.to_vec(), diags);
    if !buffer.is_null() {
        code_diag_apply_buffer(app, buffer, path);
    } else {
        apply_diagnostics(app, path);
    }
    app_emit(app, APP_EVENT_STATUS_CHANGED);
    app_emit(app, APP_EVENT_DIAGNOSTICS_CHANGED);
}

/// Drop the server's diagnostics of path (closed)
///
/// # Safety
/// `app` is NULL or the application's data; `path` NULL or a C string.
pub unsafe extern "C" fn code_diag_forget(app: *mut AppData, path: *const c_char) {
    let (Some(_), Some(p)) = (tables(app), cstr(path)) else { return };
    if diag_of(app).diagnostics.remove(p).is_some() {
        app_emit(app, APP_EVENT_STATUS_CHANGED);
        app_emit(app, APP_EVENT_DIAGNOSTICS_CHANGED);
    }
}

/// Whether path has any diagnostic (server or task)
///
/// # Safety
/// `app` is NULL or the application's data; `path` NULL or a C string.
pub unsafe extern "C" fn code_diag_known(app: *mut AppData, path: *const c_char) -> Gboolean {
    let (Some(cd), Some(p)) = (tables(app), cstr(path)) else { return FALSE };
    (cd.diagnostics.contains_key(p) || cd.task_diagnostics.contains_key(p)) as Gboolean
}
