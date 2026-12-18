//! The lookups of the References tab (code/code_refs.rs,
//! docs/code-nav.md): the language server's references or
//! implementations, else every whole-word occurrence in the project
//! (code_index_references(), in a worker); code_refs.rs lists them.

use super::code_refs::{next_refs_serial, refs_serial, show_references};
use crate::code::code_intel::{code_intel_references, code_intel_server_label};
use crate::code::code_nav::{code_nav_is_code, CodeNavMessageFunc};
use crate::editor::editor::editor_find_tab;
use crate::code::code_index::{code_index_project_files, code_index_project_root, code_index_references,
                              code_reference_free, CodeReference};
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
    texts: *mut gffi::GHashTable,
    root: *mut c_char,
    refs: *mut gffi::GPtrArray,
    truncated: bool,
    message: CodeNavMessageFunc,
}

unsafe extern "C" fn lookup_free(p: *mut c_void) {
    let rl = Box::from_raw(p as *mut RefsLookup);
    gffi::g_free(rl.name.cast());
    gffi::g_free(rl.origin.cast());
    if !rl.texts.is_null() {
        gffi::g_hash_table_destroy(rl.texts);
    }
    gffi::g_free(rl.root.cast());
    if !rl.refs.is_null() {
        gffi::g_ptr_array_unref(rl.refs);
    }
}

unsafe extern "C" fn refs_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                 cancellable: *mut gio::GCancellable) {
    let rl = &mut *(data as *mut RefsLookup);
    rl.root = code_index_project_root(rl.origin);
    let (mut t1, mut t2) = (FALSE, FALSE);
    let files = code_index_project_files(rl.root, code_lang_family(rl.lang), cancellable.cast(), &mut t1);
    rl.refs = code_index_references(rl.name, rl.lang, rl.origin, rl.texts.cast(), files, cancellable.cast(), &mut t2)
        .cast();
    rl.truncated = t1 != FALSE || t2 != FALSE;
    gffi::g_ptr_array_unref(files.cast());
    gio::g_task_return_boolean(task, TRUE);
}

unsafe extern "C" fn refs_done(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let rl = &*(gio::g_task_get_task_data(res.cast()) as *const RefsLookup);
    if rl.serial != refs_serial() || gio::g_task_had_error(res.cast()) != FALSE {
        return;
    }
    show_references(rl.app, rl.tab, rl.message, rl.name, rl.refs, rl.root, tr_static("whole words in the project"),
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
        texts: gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free),
                                           Some(gffi::g_free)),
        root: null_mut(),
        refs: null_mut(),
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
        gffi::g_hash_table_insert((*rl).texts, gffi::g_canonicalize_filename((*t).path, null()).cast(),
                                  buffer_text((*t).buffer).cast());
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

unsafe extern "C" fn compare_refs(a: gffi::gconstpointer, b: gffi::gconstpointer, origin: gffi::gpointer) -> c_int {
    let x = &**(a as *const *const CodeReference);
    let y = &**(b as *const *const CodeReference);
    let origin = origin as *const c_char;
    let xo = libc::strcmp(x.path, origin) == 0;
    let yo = libc::strcmp(y.path, origin) == 0;
    if xo != yo {
        return if xo { -1 } else { 1 };
    }
    let c = libc::strcmp(x.path, y.path);
    if c != 0 {
        return c;
    }
    if x.line != y.line {
        x.line.wrapping_sub(y.line)
    } else {
        x.column.wrapping_sub(y.column)
    }
}

unsafe extern "C" fn reference_free(p: *mut c_void) {
    code_reference_free(p.cast());
}

unsafe extern "C" fn strfreev(p: *mut c_void) {
    gffi::g_strfreev(p.cast());
}

/// The rows of server locations (LspLocation*, byte columns), this file
/// first, then by path and line
unsafe fn refs_of_locations(app: *mut AppData, tab: *mut EditorTab, locations: *mut gffi::GPtrArray) -> *mut gffi::GPtrArray {
    let refs = gffi::g_ptr_array_new_with_free_func(Some(reference_free));
    let file_lines = gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free),
                                                 Some(strfreev));
    for i in 0..(*locations).len as usize {
        let loc = &*(*(*locations).pdata.add(i) as *const LspLocation);
        let r = gffi::g_malloc0(std::mem::size_of::<CodeReference>()) as *mut CodeReference;
        let r = &mut *r;
        r.path = gffi::g_canonicalize_filename(loc.path, null());
        r.line = loc.line;
        r.column = loc.column;
        r.text = read_line(app, r.path, r.line);
        if r.text.is_null() {
            let mut lines = gffi::g_hash_table_lookup(file_lines, r.path.cast()) as *mut *mut c_char;
            if lines.is_null() {
                let mut data_text: *mut c_char = null_mut();
                // over SFTP for a remote file
                vfs_file_get_contents(r.path, 64 * 1024 * 1024, &mut data_text, null_mut(), null_mut());
                lines = gffi::g_strsplit(if data_text.is_null() { c"".as_ptr() } else { data_text }, c"\n".as_ptr(), -1);
                gffi::g_free(data_text.cast());
                gffi::g_hash_table_insert(file_lines, gffi::g_strdup(r.path).cast(), lines.cast());
            }
            r.text = if r.line < gffi::g_strv_length(lines) as c_int {
                gffi::g_strdup(*lines.add(r.line as usize))
            } else {
                gffi::g_strdup(c"".as_ptr())
            };
        }
        let mut c = r.text;
        while *c != 0 {
            if *c == b'\t' as c_char || *c == b'\r' as c_char {
                *c = b' ' as c_char;
            }
            c = c.add(1);
        }
        if gffi::g_utf8_validate(r.text.cast(), -1, null_mut()) == FALSE {
            let valid = gffi::g_utf8_make_valid(r.text, -1);
            gffi::g_free(r.text.cast());
            r.text = valid;
        }
        gffi::g_ptr_array_add(refs, (r as *mut CodeReference).cast());
    }
    gffi::g_hash_table_destroy(file_lines);
    let origin = gffi::g_canonicalize_filename((*tab).path, null());
    // Same order as the index: this file first, then by path and line
    gffi::g_ptr_array_sort_with_data(refs, Some(compare_refs), origin.cast());
    gffi::g_free(origin.cast());
    refs
}

/// Show server locations as references (implementations: FALSE)
unsafe fn show_locations(app: *mut AppData, tab: *mut EditorTab, message: CodeNavMessageFunc, name: *const c_char,
                         locations: *mut gffi::GPtrArray, implementations: bool) {
    let refs = refs_of_locations(app, tab, locations);
    let origin = gffi::g_canonicalize_filename((*tab).path, null());
    let root = code_index_project_root(origin);
    let server = code_intel_server_label(app, tab);
    show_references(app, tab, message, name, refs, root,
                    if server.is_null() { tr_static("language server") } else { server }, false, implementations);
    gffi::g_free(server.cast());
    gffi::g_free(root.cast());
    gffi::g_free(origin.cast());
    gffi::g_ptr_array_unref(refs);
}

unsafe extern "C" fn on_server_refs(app: *mut AppData, tab: *mut EditorTab, locations: *mut gffi::GPtrArray,
                                    data: *mut c_void) {
    let sr = Box::from_raw(data as *mut ServerRefs);
    if sr.serial == refs_serial() {
        if locations.is_null() {
            // The server could not answer: the index searches
            start_index_lookup(app, tab, sr.name, sr.message);
        } else {
            show_locations(app, tab, sr.message, sr.name, locations, false);
        }
    }
    gffi::g_free(sr.name.cast());
}

/// List the implementations of name (LspLocation*, byte columns, from a
/// language server) in the References tab
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and a tab; `name`
/// NULL or a C string; `locations` NULL or an array of LspLocation.
pub unsafe extern "C" fn code_refs_show_implementations(app: *mut AppData, tab: *mut EditorTab,
                                                        message: CodeNavMessageFunc, name: *const c_char,
                                                        locations: *mut gffi::GPtrArray) {
    if app.is_null() || tab.is_null() || (*tab).path.is_null() || locations.is_null() || name.is_null() {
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
