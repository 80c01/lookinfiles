//! The lookups of the References tab (code/code_refs.rs,
//! docs/code-nav.md): the language server's references or
//! implementations, else every whole-word occurrence in the project
//! (code_index_references(), in a worker); code_refs.rs lists them.

use super::code_refs::{next_refs_serial, refs_serial, show_references};
use crate::code::code_intel::{code_intel_references, code_intel_server_label};
use crate::code::code_nav::{code_nav_is_code, CodeNavMessageFunc};
use crate::editor::editor::editor_find_tab;
use crate::code::code_index::{code_index_project_files, code_index_project_root, code_index_references, CodeReference,
                              CodeTexts};
use crate::code::code_symbol::{code_lang_family, code_lang_from_name, code_word_at};
use crate::code::lsp_protocol::LspLocation;
use crate::core::app_types::{AppData, EditorTab};
use crate::core::vfs::vfs_file_get_contents;
use crate::gettext::tr_static;
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::{null, null_mut};

type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

// ---------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------

struct RefsLookup {
    app: *mut AppData,
    tab: *mut EditorTab,
    serial: c_uint,
    name: *mut c_char,
    origin: *mut c_char,
    lang: c_int,
    texts: CodeTexts,
    root: Option<std::ffi::CString>,
    refs: Vec<CodeReference>,
    truncated: bool,
    message: CodeNavMessageFunc,
}

unsafe extern "C" fn lookup_free(p: *mut c_void) {
    let rl = Box::from_raw(p as *mut RefsLookup);
    gffi::g_free(rl.name.cast());
    gffi::g_free(rl.origin.cast());
}

unsafe extern "C" fn refs_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                 cancellable: *mut gio::GCancellable) {
    let rl = &mut *(data as *mut RefsLookup);
    let cancel: Option<gtk4::gio::Cancellable> = gtk4::glib::translate::from_glib_none(cancellable);
    let origin = crate::glib::cstr(rl.origin);
    let root = code_index_project_root(origin.unwrap_or_default());
    let (files, t1) = code_index_project_files(root.as_deref(), code_lang_family(rl.lang), cancel.as_ref());
    let (refs, t2) = code_index_references(crate::glib::cstr(rl.name).unwrap_or_default(), rl.lang, origin, Some(&rl.texts),
                                           &files, cancel.as_ref());
    rl.root = root.map(|r| crate::glib::cstring(&r));
    rl.refs = refs;
    rl.truncated = t1 || t2;
    gio::g_task_return_boolean(task, TRUE);
}

unsafe extern "C" fn refs_done(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let rl = &*(gio::g_task_get_task_data(res.cast()) as *const RefsLookup);
    if rl.serial != refs_serial() || gio::g_task_had_error(res.cast()) != FALSE {
        return;
    }
    show_references(rl.app, rl.tab, rl.message, rl.name, &rl.refs, rl.root.as_ref().map_or(null(), |r| r.as_ptr()), tr_static("whole words in the project"),
                    rl.truncated, false);
}

unsafe fn buffer_text(b: *mut gtk::GtkTextBuffer) -> *mut c_char {
    let mut s: gtk::GtkTextIter = std::mem::zeroed();
    let mut e: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_bounds(b, &mut s, &mut e);
    gtk::gtk_text_buffer_get_text(b, &s, &e, TRUE)
}

unsafe fn start_index_lookup(app: *mut AppData, tab: *mut EditorTab, name: *const c_char, message: CodeNavMessageFunc) {
    let rl = Box::into_raw(Box::new(RefsLookup {
        app,
        tab,
        serial: next_refs_serial(),
        name: gffi::g_strdup(name),
        origin: gffi::g_canonicalize_filename((*tab).path, null()),
        lang: code_lang_from_name(crate::glib::cstr((*tab).path).unwrap_or_default()),
        texts: CodeTexts::new(),
        root: None,
        refs: Vec::new(),
        truncated: false,
        message,
    }));
    let mut l = (*app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        l = (*l).next;
        if (*t).path.is_null() || (*t).buffer.is_null()
           || (t != tab && gtk::gtk_text_buffer_get_modified((*t).buffer) == FALSE)
        {
            continue;
        }
        let text = crate::glib::take(buffer_text((*t).buffer)).unwrap_or_default();
        (*rl).texts.insert(crate::glib::canonicalize_filename(crate::glib::cstr((*t).path).unwrap_or_default(), None), text);
    }
    let task = gio::g_task_new(null_mut(), null_mut(), Some(refs_done), null_mut());
    gio::g_task_set_task_data(task, rl.cast(), Some(lookup_free));
    gio::g_task_run_in_thread(task, Some(refs_thread));
    gobject::g_object_unref(task.cast());
}

struct ServerRefs {
    serial: c_uint,
    name: *mut c_char,
    message: CodeNavMessageFunc,
}

/// Line of path (open tab first)
unsafe fn read_line(app: *mut AppData, path: *const c_char, line: c_int) -> *mut c_char {
    let t = editor_find_tab(app, path);
    if !t.is_null() && !(*t).buffer.is_null() && line < gtk::gtk_text_buffer_get_line_count((*t).buffer) {
        let mut s: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_line((*t).buffer, &mut s, line);
        let mut e = s;
        if gtk::gtk_text_iter_ends_line(&e) == FALSE {
            gtk::gtk_text_iter_forward_to_line_end(&mut e);
        }
        return gtk::gtk_text_iter_get_slice(&s, &e);
    }
    null_mut()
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

/// The rows of server locations (LspLocation*, byte columns), this file
/// first, then by path and line
unsafe fn refs_of_locations(app: *mut AppData, tab: *mut EditorTab, locations: &[LspLocation]) -> Vec<CodeReference> {
    let mut refs = Vec::new();
    let mut file_lines: std::collections::HashMap<Vec<u8>, Vec<Vec<u8>>> = std::collections::HashMap::new();
    for loc in locations {
        let path = crate::glib::canonicalize_filename(loc.path.as_bytes(), None);
        let cpath = crate::glib::cstring(&path);
        let mut text = crate::glib::take(read_line(app, cpath.as_ptr(), loc.line)).unwrap_or_else(|| {
            let lines = file_lines.entry(path.clone()).or_insert_with(|| {
                let mut data_text: *mut c_char = null_mut();
                // over SFTP for a remote file
                vfs_file_get_contents(cpath.as_ptr(), 64 * 1024 * 1024, &mut data_text, null_mut(), null_mut());
                let data = crate::glib::take(data_text).unwrap_or_default();
                data.split(|&c| c == b'\n').map(<[u8]>::to_vec).collect()
            });
            usize::try_from(loc.line).ok().and_then(|l| lines.get(l)).cloned().unwrap_or_default()
        });
        for c in text.iter_mut() {
            if *c == b'\t' || *c == b'\r' {
                *c = b' ';
            }
        }
        if !crate::glib::utf8_valid(&text) {
            text = crate::glib::make_valid(&text);
        }
        refs.push(CodeReference { path: cpath, line: loc.line, column: loc.column, length: 0,
                                  text: crate::glib::cstring(&text) });
    }
    let origin = crate::glib::canonicalize_filename(crate::glib::cstr((*tab).path).unwrap_or_default(), None);
    // Same order as the index: this file first, then by path and line
    refs.sort_by(|a, b| compare_refs(a, b, &origin));
    refs
}

/// Show server locations as references (implementations: FALSE)
unsafe fn show_locations(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc, name: *const c_char,
                         locations: &[LspLocation], implementations: bool) {
    let refs = refs_of_locations(app, tab, locations);
    let origin = crate::glib::canonicalize_filename(crate::glib::cstr((*tab).path).unwrap_or_default(), None);
    let root = code_index_project_root(&origin).map(|r| crate::glib::cstring(&r));
    let server = code_intel_server_label(app, tab);
    show_references(app, tab, message, name, &refs, root.as_ref().map_or(null(), |r| r.as_ptr()),
                    if server.is_null() { tr_static("language server") } else { server }, false, implementations);
    gffi::g_free(server.cast());
}

unsafe fn on_server_refs(app: *mut AppData, tab: *mut EditorTab, locations: Option<&[LspLocation]>, data: *mut c_void) {
    let sr = Box::from_raw(data as *mut ServerRefs);
    if sr.serial == refs_serial() {
        match locations {
            // The server could not answer: the index searches
            None => start_index_lookup(app, tab, sr.name, sr.message),
            Some(locations) => show_locations(app, tab, sr.message, sr.name, locations, false),
        }
    }
    gffi::g_free(sr.name.cast());
}

/// List the implementations of name (LspLocation*, byte columns, from a
/// language server) in the References tab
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
    show_locations(app, tab, message, name, locations, true);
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
        if let Some(m) = message {
            m(tab, tr_static("No code navigation for this file type"));
        }
        return FALSE;
    }
    let buffer = (*tab).buffer;
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut it, gtk::gtk_text_buffer_get_insert(buffer));
    let mut s = it;
    gtk::gtk_text_iter_set_line_offset(&mut s, 0);
    let mut e = s;
    if gtk::gtk_text_iter_ends_line(&e) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut e);
    }
    let line = gtk::gtk_text_iter_get_slice(&s, &e);
    let lang = code_lang_from_name(crate::glib::cstr((*tab).path).unwrap_or_default());
    let found = code_word_at(crate::glib::cstr(line).unwrap_or_default(), gtk::gtk_text_iter_get_line_index(&it), lang);
    let Some((ws, we)) = found else {
        gffi::g_free(line.cast());
        if let Some(m) = message {
            m(tab, tr_static("No identifier under the cursor"));
        }
        return FALSE;
    };
    let name = gffi::g_strndup(line.add(ws as usize), (we - ws) as usize);
    gffi::g_free(line.cast());
    if let Some(m) = message {
        let msg = gffi::g_strdup_printf(tr_static("Searching the references of %s..."), name);
        m(tab, msg);
        gffi::g_free(msg.cast());
    }
    let sr = Box::into_raw(Box::new(ServerRefs { serial: next_refs_serial(), name: gffi::g_strdup(name), message }));
    if code_intel_references(app, tab, gtk::gtk_text_iter_get_line(&it), ws, Some(on_server_refs), sr.cast()) == FALSE {
        let sr = Box::from_raw(sr);
        gffi::g_free(sr.name.cast());
        start_index_lookup(app, tab, name, message);
    }
    gffi::g_free(name.cast());
    TRUE
}
