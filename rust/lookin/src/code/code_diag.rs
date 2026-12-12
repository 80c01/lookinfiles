//! The diagnostics of the files (src/code/code_diag.h, docs/code-nav.md):
//! those a language server (code_intel) or the built-in checker
//! (code_lint) publishes for an open file, and those of the last build or
//! test task, with byte columns. Underlined in the open tabs (text tags
//! with palette roles), counted, listed (Problems tab) and stepped through.
//! Each change emits APP_EVENT_STATUS_CHANGED and
//! APP_EVENT_DIAGNOSTICS_CHANGED.
//!
//! The tables are GHashTables and the sorts g_ptr_array_sort(), as in the
//! C: the order of the entries (equal ones too) stays the same.

use crate::editor::editor::editor_find_tab;
use crate::code::lsp_protocol::{lsp_diagnostic_free, LspDiagnostic};
use crate::core::app_events::{app_emit, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::{AppData, EditorTab};
use crate::theme::text_tags::text_tag_make;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

/// APP_EVENT_DIAGNOSTICS_CHANGED
const APP_EVENT_DIAGNOSTICS_CHANGED: c_int = 2;
/// LSP_SEVERITY_ERROR, LSP_SEVERITY_WARNING
const SEVERITY_ERROR: c_int = 1;
const SEVERITY_WARNING: c_int = 2;

/// CodeDiagEntry: one diagnostic entry in a snapshot of all known
/// diagnostics
#[repr(C)]
pub struct CodeDiagEntry {
    pub path: *mut c_char,
    pub diag: LspDiagnostic,
}

struct CodeDiag {
    diagnostics: *mut gffi::GHashTable,      // canonical path -> GPtrArray of LspDiagnostic (byte columns)
    task_diagnostics: *mut gffi::GHashTable, // the same, of the last build or test task (code_diag_set_task())
}

unsafe extern "C" fn ptr_array_unref(p: *mut c_void) {
    gffi::g_ptr_array_unref(p.cast());
}

unsafe fn diag_of(app: *mut AppData) -> *mut CodeDiag {
    if (*app).code_diag.is_null() {
        let cd = Box::new(CodeDiag {
            diagnostics: gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free),
                                                     Some(ptr_array_unref)),
            task_diagnostics: gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal),
                                                          Some(gffi::g_free), Some(ptr_array_unref)),
        });
        (*app).code_diag = Box::into_raw(cd).cast();
    }
    (*app).code_diag.cast()
}

/// Free everything (application exit)
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn code_diag_shutdown(app: *mut AppData) {
    if app.is_null() || (*app).code_diag.is_null() {
        return;
    }
    let cd = Box::from_raw((*app).code_diag as *mut CodeDiag);
    gffi::g_hash_table_destroy(cd.diagnostics);
    gffi::g_hash_table_destroy(cd.task_diagnostics);
    (*app).code_diag = null_mut();
}

const DIAG_TAGS: [&CStr; 5] = [c"", c"lsp-error", c"lsp-warning", c"lsp-info", c"lsp-hint"];
const DIAG_ERROR_LINE_TAG: &CStr = c"lsp-error-line";

/// A value of text_tag_create()
enum TagValue {
    Str(&'static CStr),
    Int(c_int),
}

/// text_tag_create() of the properties
unsafe fn tag_create(buf: *mut gtk::GtkTextBuffer, name: &CStr, props: &[(&CStr, TagValue)]) -> *mut gtk::GtkTextTag {
    let mut values: Vec<gobject::GValue> = Vec::with_capacity(props.len());
    let names: Vec<*const c_char> = props.iter().map(|(n, _)| n.as_ptr()).collect();
    for (_, v) in props {
        let mut gv: gobject::GValue = std::mem::zeroed();
        match v {
            TagValue::Str(s) => {
                gobject::g_value_init(&mut gv, gobject::G_TYPE_STRING);
                gobject::g_value_set_static_string(&mut gv, s.as_ptr());
            }
            TagValue::Int(i) => {
                // PangoUnderline: an enum property, set from its type
                gobject::g_value_init(&mut gv, gtk4::pango::ffi::pango_underline_get_type());
                gobject::g_value_set_enum(&mut gv, *i);
            }
        }
        values.push(gv);
    }
    let tag = text_tag_make(buf, name.as_ptr(), FALSE, props.len() as u32, names.as_ptr(), values.as_ptr(), null(), null());
    for v in values.iter_mut() {
        gobject::g_value_unset(v);
    }
    tag
}

unsafe fn ensure_diag_tags(buf: *mut gtk::GtkTextBuffer) {
    let table = gtk::gtk_text_buffer_get_tag_table(buf);
    let mut line_tag = gtk::gtk_text_tag_table_lookup(table, DIAG_ERROR_LINE_TAG.as_ptr());
    if line_tag.is_null() {
        line_tag = tag_create(buf, DIAG_ERROR_LINE_TAG, &[(c"paragraph-background", TagValue::Str(c"@diff_removed_bg"))]);
    }
    if gtk::gtk_text_tag_table_lookup(table, c"lsp-error".as_ptr()).is_null() {
        use gtk4::pango::ffi::{PANGO_UNDERLINE_DOUBLE, PANGO_UNDERLINE_SINGLE};
        tag_create(buf, c"lsp-error",
                   &[(c"underline", TagValue::Int(PANGO_UNDERLINE_DOUBLE)), (c"underline-rgba", TagValue::Str(c"@error"))]);
        tag_create(buf, c"lsp-warning",
                   &[(c"underline", TagValue::Int(PANGO_UNDERLINE_DOUBLE)),
                     (c"underline-rgba", TagValue::Str(c"@warning")),
                     (c"background", TagValue::Str(c"@bg_code_inline"))]);
        tag_create(buf, c"lsp-info",
                   &[(c"underline", TagValue::Int(PANGO_UNDERLINE_SINGLE)), (c"underline-rgba", TagValue::Str(c"@link"))]);
        tag_create(buf, c"lsp-hint",
                   &[(c"underline", TagValue::Int(PANGO_UNDERLINE_SINGLE)), (c"underline-rgba", TagValue::Str(c"@link"))]);
    }
    // Keep diagnostic tags above GtkSourceBuffer syntax tags
    let top = gtk::gtk_text_tag_table_get_size(table) - 1;
    if top > 0 {
        gtk::gtk_text_tag_set_priority(line_tag, top);
        for i in (1..=4).rev() {
            let t = gtk::gtk_text_tag_table_lookup(table, DIAG_TAGS[i].as_ptr());
            if !t.is_null() {
                gtk::gtk_text_tag_set_priority(t, top);
            }
        }
    }
}

unsafe fn iter_at(buf: *mut gtk::GtkTextBuffer, it: &mut gtk::GtkTextIter, line: c_int, index: c_int) {
    let lines = gtk::gtk_text_buffer_get_line_count(buf);
    gtk::gtk_text_buffer_get_iter_at_line(buf, it, line.clamp(0, lines - 1));
    let mut eol = *it;
    if gtk::gtk_text_iter_ends_line(&eol) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut eol);
    }
    gtk::gtk_text_iter_set_line_index(it, index.clamp(0, gtk::gtk_text_iter_get_line_index(&eol)));
}

unsafe fn items<'a>(a: *mut gffi::GPtrArray) -> &'a [*mut LspDiagnostic] {
    if a.is_null() || (*a).len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts((*a).pdata as *const *mut LspDiagnostic, (*a).len as usize)
    }
}

/// The diagnostics of path (canonical): the server's (or the built-in
/// checker's) and the last task's, except a task's on a line where the
/// server reports one of the same severity (the compiler and its server
/// say the same thing twice). A new array of borrowed diagnostics, NULL
/// when there is none.
///
/// # Safety
/// `app` is NULL or the application's data; `path` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn code_diag_file(app: *mut AppData, path: *const c_char) -> *mut gffi::GPtrArray {
    if app.is_null() || (*app).code_diag.is_null() || path.is_null() {
        return null_mut();
    }
    let cd = &*diag_of(app);
    let own = items(gffi::g_hash_table_lookup(cd.diagnostics, path.cast()).cast());
    let task = items(gffi::g_hash_table_lookup(cd.task_diagnostics, path.cast()).cast());
    if own.is_empty() && task.is_empty() {
        return null_mut();
    }
    let out = gffi::g_ptr_array_new();
    for &d in own {
        gffi::g_ptr_array_add(out, d.cast());
    }
    for &t in task {
        let same = own.iter().any(|&d| (*d).line == (*t).line && (*d).severity == (*t).severity);
        if !same {
            gffi::g_ptr_array_add(out, t.cast());
        }
    }
    out
}

/// Underline the diagnostics of path in buf again
///
/// # Safety
/// `app` is NULL or the application's data; `buf` NULL or a GtkTextBuffer;
/// `path` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn code_diag_apply_buffer(app: *mut AppData, buf: *mut gtk::GtkTextBuffer, path: *const c_char) {
    if app.is_null() || buf.is_null() || path.is_null() {
        return;
    }
    ensure_diag_tags(buf);
    let mut s: gtk::GtkTextIter = std::mem::zeroed();
    let mut e: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_bounds(buf, &mut s, &mut e);
    gtk::gtk_text_buffer_remove_tag_by_name(buf, DIAG_ERROR_LINE_TAG.as_ptr(), &s, &e);
    for tag in &DIAG_TAGS[1..=4] {
        gtk::gtk_text_buffer_remove_tag_by_name(buf, tag.as_ptr(), &s, &e);
    }
    let lines = gtk::gtk_text_buffer_get_line_count(buf);
    let diags = code_diag_file(app, path);
    for &d in items(diags) {
        let d = &*d;
        if d.severity == SEVERITY_ERROR && lines > 0 {
            let mut ls: gtk::GtkTextIter = std::mem::zeroed();
            gtk::gtk_text_buffer_get_iter_at_line(buf, &mut ls, d.line.clamp(0, lines - 1));
            let mut le = ls;
            if gtk::gtk_text_iter_ends_line(&le) == FALSE {
                gtk::gtk_text_iter_forward_to_line_end(&mut le);
            }
            if gtk::gtk_text_iter_is_end(&le) == FALSE {
                gtk::gtk_text_iter_forward_char(&mut le);
            }
            gtk::gtk_text_buffer_apply_tag_by_name(buf, DIAG_ERROR_LINE_TAG.as_ptr(), &ls, &le);
        }
        let mut a: gtk::GtkTextIter = std::mem::zeroed();
        let mut b: gtk::GtkTextIter = std::mem::zeroed();
        iter_at(buf, &mut a, d.line, d.column);
        iter_at(buf, &mut b, d.end_line, d.end_column);
        if gtk::gtk_text_iter_equal(&a, &b) != FALSE {
            // Empty range: if at end-of-line (e.g. missing ';'), cover the
            // preceding visible word/char instead of an invisible newline
            if gtk::gtk_text_iter_ends_line(&a) != FALSE {
                if gtk::gtk_text_iter_get_line_offset(&a) > 0 {
                    gtk::gtk_text_iter_backward_char(&mut a);
                    if gtk::gtk_text_iter_inside_word(&a) != FALSE {
                        gtk::gtk_text_iter_backward_word_start(&mut a);
                    }
                }
            } else if gtk::gtk_text_iter_inside_word(&b) != FALSE || gtk::gtk_text_iter_starts_word(&b) != FALSE {
                gtk::gtk_text_iter_forward_word_end(&mut b);
            } else {
                gtk::gtk_text_iter_forward_char(&mut b);
            }
        }
        if gtk::gtk_text_iter_equal(&a, &b) == FALSE {
            // Severity 0: the NULL name of the C (GTK's warning); past 4: none
            match d.severity {
                0 => gtk::gtk_text_buffer_apply_tag_by_name(buf, null(), &a, &b),
                1..=4 => gtk::gtk_text_buffer_apply_tag_by_name(buf, DIAG_TAGS[d.severity as usize].as_ptr(), &a, &b),
                _ => {}
            }
        }
    }
    if !diags.is_null() {
        gffi::g_ptr_array_unref(diags);
    }
    let mut l = (*app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && (*t).buffer == buf && !(*t).minimap.is_null() {
            gtk::gtk_widget_queue_draw((*t).minimap);
        }
        l = (*l).next;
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

/// # Safety
/// `entry` is NULL or an entry, not used afterwards.
#[no_mangle]
pub unsafe extern "C" fn code_diag_entry_free(entry: *mut CodeDiagEntry) {
    if entry.is_null() {
        return;
    }
    gffi::g_free((*entry).path.cast());
    gffi::g_free((*entry).diag.message.cast());
    gffi::g_free((*entry).diag.source.cast());
    gffi::g_free(entry.cast());
}

unsafe extern "C" fn entry_free(p: *mut c_void) {
    code_diag_entry_free(p.cast());
}

unsafe extern "C" fn cmp_diag_entry(a: gffi::gconstpointer, b: gffi::gconstpointer) -> c_int {
    let da = &**(a as *const *const CodeDiagEntry);
    let db = &**(b as *const *const CodeDiagEntry);
    let p = gffi::g_strcmp0(da.path, db.path);
    if p != 0 {
        return p;
    }
    if da.diag.line != db.diag.line {
        return da.diag.line.wrapping_sub(db.diag.line);
    }
    if da.diag.column != db.diag.column {
        return da.diag.column.wrapping_sub(db.diag.column);
    }
    da.diag.severity.wrapping_sub(db.diag.severity)
}

/// Snapshot of all diagnostics across all files, sorted by path/line/col
/// (GPtrArray* of CodeDiagEntry*, caller unrefs)
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn code_diag_all(app: *mut AppData) -> *mut gffi::GPtrArray {
    let out = gffi::g_ptr_array_new_with_free_func(Some(entry_free));
    if app.is_null() || (*app).code_diag.is_null() {
        return out;
    }
    let paths = gffi::g_hash_table_new(Some(gffi::g_str_hash), Some(gffi::g_str_equal));
    let cd = &*diag_of(app);
    for table in [cd.diagnostics, cd.task_diagnostics] {
        let mut pit: gffi::GHashTableIter = std::mem::zeroed();
        let mut path_key: gffi::gpointer = null_mut();
        gffi::g_hash_table_iter_init(&mut pit, table);
        while gffi::g_hash_table_iter_next(&mut pit, &mut path_key, null_mut()) != FALSE {
            gffi::g_hash_table_add(paths, path_key);
        }
    }
    let mut it: gffi::GHashTableIter = std::mem::zeroed();
    let mut key: gffi::gpointer = null_mut();
    gffi::g_hash_table_iter_init(&mut it, paths);
    while gffi::g_hash_table_iter_next(&mut it, &mut key, null_mut()) != FALSE {
        let path = key as *const c_char;
        let list = code_diag_file(app, path);
        for &d in items(list) {
            let d = &*d;
            let e = gffi::g_malloc0(std::mem::size_of::<CodeDiagEntry>()) as *mut CodeDiagEntry;
            (*e).path = gffi::g_strdup(path);
            (*e).diag = LspDiagnostic { line: d.line, column: d.column, end_line: d.end_line, end_column: d.end_column,
                                        severity: d.severity, message: gffi::g_strdup(d.message),
                                        source: gffi::g_strdup(d.source) };
            gffi::g_ptr_array_add(out, e.cast());
        }
        if !list.is_null() {
            gffi::g_ptr_array_unref(list);
        }
    }
    gffi::g_hash_table_unref(paths);
    gffi::g_ptr_array_sort(out, Some(cmp_diag_entry));
    out
}

unsafe extern "C" fn cmp_diag_pos(a: gffi::gconstpointer, b: gffi::gconstpointer) -> c_int {
    let da = &**(a as *const *const LspDiagnostic);
    let db = &**(b as *const *const LspDiagnostic);
    if da.line != db.line {
        return da.line.wrapping_sub(db.line);
    }
    if da.column != db.column {
        return da.column.wrapping_sub(db.column);
    }
    da.severity.wrapping_sub(db.severity)
}

/// Next (forward) or previous diagnostic in tab, wrapping around. FALSE
/// when tab has no diagnostics. *out_diag (optional) is a copy; caller
/// frees with lsp_diagnostic_free().
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and a tab; the
/// outputs NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn code_diag_step(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int,
                                        forward: Gboolean, out_line: *mut c_int, out_index: *mut c_int,
                                        out_diag: *mut *mut LspDiagnostic) -> Gboolean {
    if !out_diag.is_null() {
        *out_diag = null_mut();
    }
    if app.is_null() || (*app).code_diag.is_null() || tab.is_null() || (*tab).path.is_null() {
        return FALSE;
    }
    let path = gffi::g_canonicalize_filename((*tab).path, null());
    let sorted = code_diag_file(app, path);
    gffi::g_free(path.cast());
    if sorted.is_null() {
        return FALSE;
    }
    gffi::g_ptr_array_sort(sorted, Some(cmp_diag_pos));
    let list = items(sorted);
    let chosen: *const LspDiagnostic = if forward != FALSE {
        list.iter()
            .find(|&&d| (*d).line > line || ((*d).line == line && (*d).column > index))
            .copied()
            .unwrap_or(list[0])
    } else {
        list.iter()
            .rev()
            .find(|&&d| (*d).line < line || ((*d).line == line && (*d).column < index))
            .copied()
            .unwrap_or(list[list.len() - 1])
    };
    gffi::g_ptr_array_free(sorted, TRUE);
    let chosen = &*chosen;
    if !out_line.is_null() {
        *out_line = chosen.line;
    }
    if !out_index.is_null() {
        *out_index = chosen.column;
    }
    if !out_diag.is_null() {
        let copy = gffi::g_malloc0(std::mem::size_of::<LspDiagnostic>()) as *mut LspDiagnostic;
        *copy = LspDiagnostic { line: chosen.line, column: chosen.column, end_line: chosen.end_line,
                                end_column: chosen.end_column, severity: chosen.severity,
                                message: gffi::g_strdup(chosen.message), source: gffi::g_strdup(chosen.source) };
        *out_diag = copy;
    }
    TRUE
}

/// NAMES of the C ("(null)": the NULL of severity 0 printed by g_string_append_printf())
const SEVERITY_NAMES: [&str; 5] = ["(null)", "error", "warning", "info", "hint"];

/// Diagnostics at the position (line, byte index) of tab as Markdown, or
/// NULL when there is none
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and a tab.
#[no_mangle]
pub unsafe extern "C" fn code_diag_at(app: *mut AppData, tab: *mut EditorTab, line: c_int, index: c_int) -> *mut c_char {
    if app.is_null() || (*app).code_diag.is_null() || tab.is_null() || (*tab).path.is_null() {
        return null_mut();
    }
    let path = gffi::g_canonicalize_filename((*tab).path, null());
    let diags = code_diag_file(app, path);
    gffi::g_free(path.cast());
    let mut out: Option<Vec<u8>> = None;
    for &d in items(diags) {
        let d = &*d;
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
        if !d.source.is_null() {
            o.extend_from_slice(b" (");
            o.extend_from_slice(CStr::from_ptr(d.source).to_bytes());
            o.push(b')');
        }
        o.extend_from_slice(b": ");
        // Plain text in Markdown: escape the special characters
        for &c in CStr::from_ptr(d.message).to_bytes() {
            if b"\\`*_[]<>#|".contains(&c) {
                o.push(b'\\');
            }
            o.push(c);
        }
    }
    if !diags.is_null() {
        gffi::g_ptr_array_unref(diags);
    }
    match out {
        Some(o) => crate::glib::strdup(&o),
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
#[no_mangle]
pub unsafe extern "C" fn code_diag_line(app: *mut AppData, tab: *mut EditorTab, line: c_int, out_severity: *mut c_int)
                                        -> *mut c_char {
    if !out_severity.is_null() {
        *out_severity = SEVERITY_ERROR;
    }
    if app.is_null() || (*app).code_diag.is_null() || tab.is_null() || (*tab).path.is_null() || line < 0 {
        return null_mut();
    }
    let path = gffi::g_canonicalize_filename((*tab).path, null());
    let diags = code_diag_file(app, path);
    gffi::g_free(path.cast());
    if diags.is_null() {
        return null_mut();
    }
    let mut best: *const LspDiagnostic = null();
    for &d in items(diags) {
        if line < (*d).line || line > (*d).end_line {
            continue;
        }
        if best.is_null() || (*d).severity < (*best).severity
           || ((*d).severity == (*best).severity && (*d).column < (*best).column)
        {
            best = d;
        }
    }
    gffi::g_ptr_array_unref(diags); // best stays: the tables own it
    if best.is_null() || (*best).message.is_null() {
        return null_mut();
    }
    let best = &*best;
    if !out_severity.is_null() {
        *out_severity = best.severity;
    }
    let mut s: Vec<u8> = Vec::new();
    let mut prev_sp = false;
    for &c in CStr::from_ptr(best.message).to_bytes() {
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
    if !best.source.is_null() && *best.source != 0 {
        s.extend_from_slice(b" [");
        s.extend_from_slice(CStr::from_ptr(best.source).to_bytes());
        s.push(b']');
    }
    crate::glib::strdup(&s)
}

/// The errors and warnings of tab's file
///
/// # Safety
/// `app` is the application's data; `tab` NULL or a tab; the counts
/// writable.
#[no_mangle]
pub unsafe extern "C" fn code_diag_count(app: *mut AppData, tab: *mut EditorTab, errors: *mut c_uint,
                                         warnings: *mut c_uint) {
    *errors = 0;
    *warnings = 0;
    if (*app).code_diag.is_null() || tab.is_null() || (*tab).path.is_null() {
        return;
    }
    let path = gffi::g_canonicalize_filename((*tab).path, null());
    let diags = code_diag_file(app, path);
    gffi::g_free(path.cast());
    for &d in items(diags) {
        if (*d).severity == SEVERITY_ERROR {
            *errors += 1;
        } else if (*d).severity == SEVERITY_WARNING {
            *warnings += 1;
        }
    }
    if !diags.is_null() {
        gffi::g_ptr_array_unref(diags);
    }
}

/// The byte index of the 0-based character column in line of path, from
/// its open tab (a closed file is not read: the column is taken as bytes)
unsafe fn task_column_to_byte(app: *mut AppData, path: *const c_char, line: c_int, column: c_int) -> c_int {
    let t = editor_find_tab(app, path);
    if t.is_null() || (*t).buffer.is_null() || column <= 0 {
        return column.max(0);
    }
    if line < 0 || line >= gtk::gtk_text_buffer_get_line_count((*t).buffer) {
        return column;
    }
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_line((*t).buffer, &mut it, line);
    let chars = gtk::gtk_text_iter_get_chars_in_line(&it);
    gtk::gtk_text_iter_set_line_offset(&mut it, column.min((chars - 1).max(0)));
    gtk::gtk_text_iter_get_line_index(&it)
}

unsafe extern "C" fn diagnostic_free(p: *mut c_void) {
    lsp_diagnostic_free(p.cast());
}

/// The messages of the last build or test task (CodeDiagEntry*), replacing
/// the previous task's (NULL or empty: none)
///
/// # Safety
/// `app` is NULL or the application's data; `entries` NULL or an array of
/// CodeDiagEntry.
#[no_mangle]
pub unsafe extern "C" fn code_diag_set_task(app: *mut AppData, entries: *const gffi::GPtrArray) {
    if app.is_null() {
        return;
    }
    let ci = &*diag_of(app);
    let n = if entries.is_null() { 0 } else { (*entries).len };
    if gffi::g_hash_table_size(ci.task_diagnostics) == 0 && n == 0 {
        return;
    }
    // The files to underline again: those of the last task and of this one
    let touched = gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free), None);
    let mut it: gffi::GHashTableIter = std::mem::zeroed();
    let mut key: gffi::gpointer = null_mut();
    gffi::g_hash_table_iter_init(&mut it, ci.task_diagnostics);
    while gffi::g_hash_table_iter_next(&mut it, &mut key, null_mut()) != FALSE {
        gffi::g_hash_table_add(touched, gffi::g_strdup(key as *const c_char).cast());
    }
    gffi::g_hash_table_remove_all(ci.task_diagnostics);
    for i in 0..n as usize {
        let e = &*(*(*entries).pdata.add(i) as *const CodeDiagEntry);
        if e.path.is_null() {
            continue;
        }
        let canon = gffi::g_canonicalize_filename(e.path, null());
        let mut list = gffi::g_hash_table_lookup(ci.task_diagnostics, canon.cast()) as *mut gffi::GPtrArray;
        if list.is_null() {
            list = gffi::g_ptr_array_new_with_free_func(Some(diagnostic_free));
            gffi::g_hash_table_insert(ci.task_diagnostics, gffi::g_strdup(canon).cast(), list.cast());
        }
        let column = task_column_to_byte(app, canon, e.diag.line, e.diag.column);
        let d = gffi::g_malloc0(std::mem::size_of::<LspDiagnostic>()) as *mut LspDiagnostic;
        *d = LspDiagnostic { line: e.diag.line, column, end_line: e.diag.line, end_column: column,
                             severity: e.diag.severity, message: gffi::g_strdup(e.diag.message),
                             source: gffi::g_strdup(e.diag.source) };
        gffi::g_ptr_array_add(list, d.cast());
        gffi::g_hash_table_add(touched, canon.cast());
    }
    gffi::g_hash_table_iter_init(&mut it, touched);
    while gffi::g_hash_table_iter_next(&mut it, &mut key, null_mut()) != FALSE {
        apply_diagnostics(app, key as *const c_char);
    }
    gffi::g_hash_table_unref(touched);
    app_emit(app, APP_EVENT_STATUS_CHANGED);
    app_emit(app, APP_EVENT_DIAGNOSTICS_CHANGED);
}

/// The diagnostics of path (canonical) published by its server or checker,
/// replacing the previous ones (diags: GPtrArray of LspDiagnostic, taken),
/// underlined in buffer (NULL: the open tab of path)
///
/// # Safety
/// `app` is NULL or the application's data; `path` NULL or a C string;
/// `buffer` NULL or a GtkTextBuffer; `diags` an array of LspDiagnostic.
#[no_mangle]
pub unsafe extern "C" fn code_diag_store(app: *mut AppData, path: *const c_char, buffer: *mut gtk::GtkTextBuffer,
                                         diags: *mut gffi::GPtrArray) {
    if app.is_null() || path.is_null() {
        return;
    }
    gffi::g_hash_table_replace((*diag_of(app)).diagnostics, gffi::g_strdup(path).cast(), diags.cast());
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
#[no_mangle]
pub unsafe extern "C" fn code_diag_forget(app: *mut AppData, path: *const c_char) {
    if app.is_null() || (*app).code_diag.is_null() || path.is_null() {
        return;
    }
    if gffi::g_hash_table_remove((*diag_of(app)).diagnostics, path.cast()) != FALSE {
        app_emit(app, APP_EVENT_STATUS_CHANGED);
        app_emit(app, APP_EVENT_DIAGNOSTICS_CHANGED);
    }
}

/// Whether path has any diagnostic (server or task)
///
/// # Safety
/// `app` is NULL or the application's data; `path` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn code_diag_known(app: *mut AppData, path: *const c_char) -> Gboolean {
    if app.is_null() || (*app).code_diag.is_null() || path.is_null() {
        return FALSE;
    }
    let cd = &*diag_of(app);
    (gffi::g_hash_table_contains(cd.diagnostics, path.cast()) != FALSE
     || gffi::g_hash_table_contains(cd.task_diagnostics, path.cast()) != FALSE) as Gboolean
}
