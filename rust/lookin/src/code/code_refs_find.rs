//! The lookups of the References tab (code/code_refs.rs,
//! docs/code-nav.md): the language server's references or
//! implementations, else every whole-word occurrence in the project
//! (code_index_references(), in a worker); code_refs.rs lists them.

use super::code_refs::{next_refs_serial, refs_serial, show_references};
use crate::code::code_index::{code_index_project_files, code_index_project_root, code_index_references, CodeReference,
                              CodeTexts};
use crate::code::code_intel::{code_intel_references, code_intel_server_label};
use crate::code::code_nav::{code_nav_is_code, CodeNavMessageFunc};
use crate::code::code_symbol::{code_lang_family, code_lang_from_name, code_word_at};
use crate::code::lsp_protocol::LspLocation;
use crate::core::app_types::{AppData, EditorTab};
use crate::core::vfs::vfs_file_get_contents;
use crate::editor::editor::editor_find_tab;
use crate::gettext::{tr, tr_static};
use crate::glib::{canonicalize_filename, cstr, cstring, make_valid, printf, take, utf8_valid, Arg};
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use gtk4::TextBuffer;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, CStr, CString};
use std::ptr::{null, null_mut};

type Gboolean = gtk4::glib::ffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

/// The buffer of a tab
///
/// # Safety
/// `tab` is a tab with a buffer.
unsafe fn tab_buffer(tab: *mut EditorTab) -> TextBuffer {
    from_glib_none((*tab).buffer)
}

fn buffer_text(b: &TextBuffer) -> Vec<u8> {
    let (s, e) = b.bounds();
    b.text(&s, &e, true).as_bytes().to_vec()
}

/// Say text through message to tab
///
/// # Safety
/// As message: `tab` a tab.
unsafe fn say(message: CodeNavMessageFunc, tab: *mut EditorTab, text: &CStr) {
    if let Some(m) = message {
        m(tab, text.as_ptr());
    }
}

// ---------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------

/// What the worker of a lookup finds
struct Found {
    root: Option<CString>,
    refs: Vec<CodeReference>,
    truncated: bool,
}

/// Every whole-word occurrence of name in the project of the origin file
fn find_in_project(name: &[u8], origin: &[u8], lang: c_int, texts: &CodeTexts) -> Found {
    let root = code_index_project_root(origin);
    let (files, t1) = code_index_project_files(root.as_deref(), code_lang_family(lang), None);
    let (refs, t2) = code_index_references(name, lang, Some(origin), Some(texts), &files, None);
    Found { root: root.map(|r| cstring(&r)), refs, truncated: t1 || t2 }
}

/// Look name up in the project files in a worker (the unsaved buffers as
/// edited); the answer is dropped when another lookup started meanwhile
///
/// # Safety
/// `app` is the application's data; `tab` an open tab of it, with a path.
unsafe fn start_index_lookup(app: *mut AppData, tab: *mut EditorTab, name: &CStr, message: CodeNavMessageFunc) {
    let serial = next_refs_serial();
    let origin = canonicalize_filename(cstr((*tab).path).unwrap_or_default(), None);
    let lang = code_lang_from_name(cstr((*tab).path).unwrap_or_default());
    let mut texts = CodeTexts::new();
    let mut l = (*app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        l = (*l).next;
        if (*t).path.is_null() || (*t).buffer.is_null() {
            continue;
        }
        let buffer = tab_buffer(t);
        if t != tab && !buffer.is_modified() {
            continue;
        }
        texts.insert(canonicalize_filename(cstr((*t).path).unwrap_or_default(), None), buffer_text(&buffer));
    }
    let name = name.to_owned();
    let worker_name = name.clone();
    gtk4::glib::MainContext::default().spawn_local(async move {
        let found = gtk4::gio::spawn_blocking(move || find_in_project(worker_name.to_bytes(), &origin, lang, &texts)).await;
        let Ok(found) = found else { return };
        if serial != refs_serial() {
            return;
        }
        // SAFETY: the application outlives its main loop; show_references()
        // checks the tab is still open
        unsafe {
            show_references(app, tab, message, name.as_ptr(), &found.refs, found.root.as_ref().map_or(null(), |r| r.as_ptr()),
                            tr_static("whole words in the project"), found.truncated, false);
        }
    });
}

/// Line of path, from its open tab (None: no tab, or past its end)
///
/// # Safety
/// `app` is the application's data.
unsafe fn read_line(app: *mut AppData, path: &CStr, line: c_int) -> Option<Vec<u8>> {
    let t = editor_find_tab(app, path.as_ptr());
    if t.is_null() || (*t).buffer.is_null() {
        return None;
    }
    let buffer = tab_buffer(t);
    if line >= buffer.line_count() {
        return None;
    }
    let s = buffer.iter_at_line(line)?;
    let mut e = s;
    if !e.ends_line() {
        e.forward_to_line_end();
    }
    Some(s.slice(&e).as_bytes().to_vec())
}

/// The lines of path (over SFTP for a remote file; none when unreadable)
fn file_lines(path: &CStr) -> Vec<Vec<u8>> {
    let mut data_text: *mut c_char = null_mut();
    // SAFETY: a C string; the contents taken back below
    let data = unsafe {
        vfs_file_get_contents(path.as_ptr(), 64 * 1024 * 1024, &mut data_text, null_mut(), null_mut());
        take(data_text).unwrap_or_default()
    };
    data.split(|&c| c == b'\n').map(<[u8]>::to_vec).collect()
}

fn compare_refs(x: &CodeReference, y: &CodeReference, origin: &[u8]) -> std::cmp::Ordering {
    let (xp, yp) = (x.path.as_bytes(), y.path.as_bytes());
    let xo = xp == origin;
    let yo = yp == origin;
    if xo != yo {
        return if xo { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater };
    }
    xp.cmp(yp).then(x.line.wrapping_sub(y.line).cmp(&0)).then(x.column.wrapping_sub(y.column).cmp(&0))
}

/// Show server locations as references (implementations: false), this
/// file first, then by path and line
///
/// # Safety
/// `app` is the application's data; `tab` an open tab with a path.
unsafe fn show_locations(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc, name: &CStr,
                         locations: &[LspLocation], implementations: bool) {
    let mut refs = Vec::new();
    let mut files: HashMap<Vec<u8>, Vec<Vec<u8>>> = HashMap::new();
    for loc in locations {
        let path = cstring(&canonicalize_filename(loc.path.as_bytes(), None));
        let mut text = read_line(app, &path, loc.line).unwrap_or_else(|| {
            let lines = files.entry(path.as_bytes().to_vec()).or_insert_with(|| file_lines(&path));
            usize::try_from(loc.line).ok().and_then(|l| lines.get(l)).cloned().unwrap_or_default()
        });
        for c in text.iter_mut() {
            if *c == b'\t' || *c == b'\r' {
                *c = b' ';
            }
        }
        if !utf8_valid(&text) {
            text = make_valid(&text);
        }
        refs.push(CodeReference { path, line: loc.line, column: loc.column, length: 0, text: cstring(&text) });
    }
    let origin = canonicalize_filename(cstr((*tab).path).unwrap_or_default(), None);
    // Same order as the index: this file first, then by path and line
    refs.sort_by(|a, b| compare_refs(a, b, &origin));
    let root = code_index_project_root(&origin).map(|r| cstring(&r));
    let server = take(code_intel_server_label(app, tab)).map(|s| cstring(&s));
    let source = server.as_ref().map_or(tr_static("language server"), |s| s.as_ptr());
    show_references(app, tab, message, name.as_ptr(), &refs, root.as_ref().map_or(null(), |r| r.as_ptr()), source, false,
                    implementations);
}

/// List the implementations of name (byte columns, from a language
/// server) in the References tab
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and a tab; `name`
/// NULL or a C string.
pub unsafe fn code_refs_show_implementations(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc,
                                             name: *const c_char, locations: &[LspLocation]) {
    if app.is_null() || tab.is_null() || (*tab).path.is_null() || name.is_null() {
        return;
    }
    next_refs_serial(); // a references lookup still running is dropped
    show_locations(app, tab, message, CStr::from_ptr(name), locations, true);
}

/// References of the identifier at the cursor of tab. FALSE (and a
/// message) when the tab is not code or the cursor is not on an
/// identifier.
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and a tab.
pub unsafe extern "C" fn code_refs_find(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc) -> Gboolean {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() {
        return FALSE;
    }
    if code_nav_is_code(tab) == FALSE {
        say(message, tab, &tr("No code navigation for this file type"));
        return FALSE;
    }
    let buffer = tab_buffer(tab);
    let it = buffer.iter_at_mark(&buffer.get_insert());
    let mut s = it;
    s.set_line_offset(0);
    let mut e = s;
    if !e.ends_line() {
        e.forward_to_line_end();
    }
    let line = s.slice(&e);
    let lang = code_lang_from_name(cstr((*tab).path).unwrap_or_default());
    let Some((ws, we)) = code_word_at(line.as_bytes(), it.line_index(), lang) else {
        say(message, tab, &tr("No identifier under the cursor"));
        return FALSE;
    };
    let name = cstring(&line.as_bytes()[ws as usize..we as usize]);
    say(message, tab, &cstring(&printf(&tr("Searching the references of %s..."), &[Arg::S(name.as_bytes())])));
    let serial = next_refs_serial();
    let server_name = name.clone();
    let answer = Box::new(move |app: *mut AppData, tab: *mut EditorTab, locations: Option<&[LspLocation]>| {
        if serial != refs_serial() {
            return;
        }
        // SAFETY: code_intel answers for an open tab of the application
        unsafe {
            match locations {
                // The server could not answer: the index searches
                None => start_index_lookup(app, tab, &server_name, message),
                Some(locations) => show_locations(app, tab, message, &server_name, locations, false),
            }
        }
    });
    if code_intel_references(app, tab, it.line(), ws, answer) == FALSE {
        start_index_lookup(app, tab, &name, message);
    }
    TRUE
}
