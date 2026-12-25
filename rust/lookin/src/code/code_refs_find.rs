//! The lookups of the References tab (code/code_refs.rs,
//! docs/code-nav.md): the language server's references or
//! implementations, else every whole-word occurrence in the project
//! (code_index_references(), in a worker); code_refs.rs lists them.

#![forbid(unsafe_code)]

use super::code_refs::{next_refs_serial, refs_serial, show_references};
use crate::code::code_index::{
    code_index_project_files, code_index_project_root, code_index_references, CodeReference, CodeTexts,
};
use crate::code::code_intel::{code_intel_references, code_intel_server_label};
use crate::code::code_nav::{code_nav_is_code, CodeNavMessageFunc};
use crate::code::code_symbol::CodeLang;
use crate::code::code_symbol::{code_lang_family, code_lang_from_name, code_word_at};
use crate::code::lsp_protocol::LspLocation;
use crate::core::app_types::App;
use crate::core::app_types::Tab;
use crate::core::vfs::vfs_file_contents;
use crate::editor::editor::editor_tab_of_path;
use crate::editor::editor_defs::{app_tabs, tab_buffer, tab_path};
use crate::gettext::tr;
use crate::glib::{canonicalize_filename, cstring, make_valid, printf, utf8_valid, Arg};
use gtk4::prelude::*;
use gtk4::TextBuffer;
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::rc::Rc;

fn buffer_text(b: &TextBuffer) -> Vec<u8> {
    let (s, e) = b.bounds();
    b.text(&s, &e, true).as_bytes().to_vec()
}

/// Say text through message to tab
fn say(message: CodeNavMessageFunc, tab: &Tab, text: &str) {
    if let Some(m) = message {
        m(tab, text);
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
fn find_in_project(name: &[u8], origin: &[u8], lang: CodeLang, texts: &CodeTexts) -> Found {
    let root = code_index_project_root(origin);
    let (files, t1) = code_index_project_files(root.as_deref(), code_lang_family(lang), None);
    let (refs, t2) = code_index_references(name, lang, Some(origin), Some(texts), &files, None);
    Found { root: root.map(|r| cstring(&r)), refs, truncated: t1 || t2 }
}

/// Look name up in the project files in a worker (the unsaved buffers as
/// edited); the answer is dropped when another lookup started meanwhile
fn start_index_lookup(app: App, tab: &Tab, name: &str, message: CodeNavMessageFunc) {
    let serial = next_refs_serial();
    let tab_file = tab_path(tab).unwrap_or_default();
    let origin = canonicalize_filename(&tab_file, None);
    let lang = code_lang_from_name(&tab_file);
    let mut texts = CodeTexts::new();
    for t in app_tabs(app) {
        let (Some(path), Some(buffer)) = (tab_path(&t), tab_buffer(&t)) else { continue };
        if !Rc::ptr_eq(&t, tab) && !buffer.is_modified() {
            continue;
        }
        texts.insert(canonicalize_filename(&path, None), buffer_text(&buffer));
    }
    let name = name.to_owned();
    let tab = Rc::downgrade(tab);
    let worker_name = name.clone();
    gtk4::glib::MainContext::default().spawn_local(async move {
        let found =
            gtk4::gio::spawn_blocking(move || find_in_project(worker_name.as_bytes(), &origin, lang, &texts)).await;
        let Ok(found) = found else { return };
        if serial != refs_serial() {
            return;
        }
        // show_references() checks the tab is still open
        show_references(
            app,
            tab.upgrade().as_ref(),
            message,
            &name,
            &found.refs,
            found.root.as_deref(),
            &tr("whole words in the project"),
            found.truncated,
            false,
        );
    });
}

/// Line of path, from its open tab (None: no tab, or past its end)
fn read_line(app: App, path: &CStr, line: i32) -> Option<Vec<u8>> {
    let buffer = editor_tab_of_path(app, path.to_bytes()).and_then(|t| tab_buffer(&t))?;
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
    let data = vfs_file_contents(path.to_bytes(), 64 * 1024 * 1024).unwrap_or_default();
    crate::glib::until_nul(&data).split(|&c| c == b'\n').map(<[u8]>::to_vec).collect()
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
fn show_locations(
    app: App,
    tab: &Tab,
    message: CodeNavMessageFunc,
    name: &str,
    locations: &[LspLocation],
    implementations: bool,
) {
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
        refs.push(CodeReference {
            path,
            line: loc.line,
            column: loc.column,
            length: 0,
            text: crate::glib::lossy(&text),
        });
    }
    let origin = canonicalize_filename(&tab_path(tab).unwrap_or_default(), None);
    // Same order as the index: this file first, then by path and line
    refs.sort_by(|a, b| compare_refs(a, b, &origin));
    let root = code_index_project_root(&origin).map(|r| cstring(&r));
    let source = code_intel_server_label(app, tab).map_or_else(|| tr("language server"), |s| s.to_string());
    show_references(app, Some(tab), message, name, &refs, root.as_deref(), &source, false, implementations);
}

/// List the implementations of name (byte columns, from a language
/// server) in the References tab
pub fn code_refs_show_implementations(
    app: App,
    tab: &Tab,
    message: CodeNavMessageFunc,
    name: &str,
    locations: &[LspLocation],
) {
    if crate::editor::editor_defs::tab_path(tab).is_none() {
        return;
    }
    next_refs_serial(); // a references lookup still running is dropped
    show_locations(app, tab, message, name, locations, true);
}

/// References of the identifier at the cursor of tab. false (and a
/// message) when the tab is not code or the cursor is not on an
/// identifier.
pub fn code_refs_find(app: App, tab: &Tab, message: CodeNavMessageFunc) -> bool {
    let Some(buffer) = tab_buffer(tab) else { return false };
    if !code_nav_is_code(tab) {
        say(message, tab, &tr("No code navigation for this file type"));
        return false;
    }
    let it = buffer.iter_at_mark(&buffer.get_insert());
    let mut s = it;
    s.set_line_offset(0);
    let mut e = s;
    if !e.ends_line() {
        e.forward_to_line_end();
    }
    let line = s.slice(&e);
    let lang = code_lang_from_name(&tab_path(tab).unwrap_or_default());
    let Some((ws, we)) = code_word_at(line.as_bytes(), it.line_index(), lang) else {
        say(message, tab, &tr("No identifier under the cursor"));
        return false;
    };
    let name = crate::glib::lossy(&line.as_bytes()[ws as usize..we as usize]);
    say(
        message,
        tab,
        &crate::glib::lossy(&printf(&tr("Searching the references of %s..."), &[Arg::S(name.as_bytes())])),
    );
    let serial = next_refs_serial();
    let server_name = name.clone();
    let answer = Box::new(move |app: App, tab: &Tab, locations: Option<&[LspLocation]>| {
        if serial != refs_serial() {
            return;
        }
        // code_intel answers for an open tab of the application
        match locations {
            // The server could not answer: the index searches
            None => start_index_lookup(app, tab, &server_name, message),
            Some(locations) => show_locations(app, tab, message, &server_name, locations, false),
        }
    });
    if !code_intel_references(app, tab, it.line(), ws, answer) {
        start_index_lookup(app, tab, &name, message);
    }
    true
}
