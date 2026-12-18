//! The outline of an editor tab (code/code_outline.rs,
//! docs/code-nav.md), shared by the tagbar (editor_tagbar.rs) and the
//! symbol picker (code_symbols): the language server's document symbols,
//! else the built-in scanner on the buffer, or the headings of a Markdown
//! file. Scans run in a worker thread on a copy of the text.

use crate::code::code_intel::{code_intel_document_symbols, code_intel_server_label};
use crate::code::code_nav::code_nav_is_code;
use crate::code::code_outline_tree::{code_outline_entries_new, code_outline_entry_new, code_outline_markdown,
                                     code_outline_sort, CodeOutlineEntry};
use crate::code::code_scan::code_scan_text;
use crate::code::code_scan_tex::code_outline_tex;
use crate::code::code_symbol::{code_lang_from_name, CodeSymbol};
use crate::code::lsp_protocol::LspSymbol;
use crate::core::app_types::{AppData, EditorTab};
use crate::core::file_types::is_markdown_file;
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

/// CODE_LANG_NONE, CODE_LANG_LATEX
const LANG_NONE: c_int = 0;
const LANG_LATEX: c_int = 26;

/// A server that has not answered by then (starting, indexing, hung) is
/// not waited for: the built-in scanner answers instead
const SERVER_WAIT_MS: c_uint = 2500;

/// CodeOutlineFunc: entries sorted by line, owned by the caller of
/// code_outline_collect() only during the call; source: "clangd",
/// "built-in scanner", "Markdown headings"
pub type CodeOutlineFunc = Option<unsafe extern "C" fn(app: *mut AppData, tab: *mut EditorTab, entries: *mut gffi::GPtrArray,
                                                       source: *const c_char, data: *mut c_void)>;

struct Request {
    app: *mut AppData,
    tab: *mut EditorTab,
    cancellable: *mut gio::GCancellable,
    func: CodeOutlineFunc,
    data: *mut c_void,
    destroy: gffi::GDestroyNotify,
    refs: c_int,       // the server answer, the wait timeout, the scan
    wait_source: c_uint, // SERVER_WAIT_MS timeout, 0 once over
    scanning: bool,    // the built-in scanner was started
    answered: bool,    // func was called: later answers are dropped
    // Worker input
    text: *mut c_char,
    lang: c_int,
    markdown: bool,
}

unsafe fn request_unref(r: *mut Request) {
    (*r).refs -= 1;
    if (*r).refs > 0 {
        return;
    }
    let r = Box::from_raw(r);
    if let Some(destroy) = r.destroy {
        destroy(r.data);
    }
    if !r.cancellable.is_null() {
        gobject::g_object_unref(r.cancellable.cast());
    }
    gffi::g_free(r.text.cast());
}

unsafe extern "C" fn request_unref_notify(p: *mut c_void) {
    request_unref(p.cast());
}

unsafe fn is_markdown(tab: *mut EditorTab) -> bool {
    !tab.is_null() && is_markdown_file(crate::glib::cstr((*tab).name).unwrap_or_default())
}

/// TRUE when tab has an outline: source code of a known language, or
/// Markdown
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn code_outline_supported(tab: *mut EditorTab) -> Gboolean {
    (!tab.is_null() && !(*tab).buffer.is_null() && (is_markdown(tab) || code_nav_is_code(tab) != FALSE)) as Gboolean
}

/// Is tab open, in the current workspace or another one
unsafe fn tab_open(app: *mut AppData, tab: *mut EditorTab) -> bool {
    if !gffi::g_list_find((*app).editors, tab.cast()).is_null() {
        return true;
    }
    (0..(*app).num_workspaces).any(|i| {
        i != (*app).current_ws && !gffi::g_list_find((*app).workspaces[i as usize].editors, tab.cast()).is_null()
    })
}

/// The request can still answer: not answered yet nor cancelled, its tab
/// open
unsafe fn request_live(r: *mut Request) -> bool {
    if (*r).answered {
        return false;
    }
    if !(*r).cancellable.is_null() && gio::g_cancellable_is_cancelled((*r).cancellable) != FALSE {
        return false;
    }
    tab_open((*r).app, (*r).tab)
}

unsafe fn answer(r: *mut Request, entries: *mut gffi::GPtrArray, source: *const c_char) {
    if !request_live(r) {
        return;
    }
    (*r).answered = true;
    if let Some(func) = (*r).func {
        func((*r).app, (*r).tab, entries, source, (*r).data);
    }
}

// ---------------------------------------------------------------------------
// Built-in scanner and Markdown headings, in a worker
// ---------------------------------------------------------------------------

unsafe extern "C" fn ptr_array_unref(p: *mut c_void) {
    gffi::g_ptr_array_unref(p.cast());
}

unsafe extern "C" fn scan_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                 _cancellable: *mut gio::GCancellable) {
    let r = &*(data as *const Request);
    let len = libc::strlen(r.text);
    let entries: *mut gffi::GPtrArray = if r.markdown {
        code_outline_markdown(r.text, len).cast()
    } else if r.lang == LANG_LATEX {
        code_outline_tex(r.text, len).cast()
    } else {
        let entries: *mut gffi::GPtrArray = code_outline_entries_new().cast();
        let syms: *mut gffi::GPtrArray = code_scan_text(r.text, len, r.lang, null()).cast();
        for i in 0..(*syms).len as usize {
            let s = &*(*(*syms).pdata.add(i) as *const CodeSymbol);
            let e: *mut CodeOutlineEntry = code_outline_entry_new(s.name.as_ptr(), s.signature.as_ref().map_or(null(), |c| c.as_ptr()), null(), s.kind, s.line, s.column);
            (*e).declaration = s.declaration as Gboolean;
            gffi::g_ptr_array_add(entries, e.cast());
        }
        gffi::g_ptr_array_unref(syms);
        entries
    };
    code_outline_sort(entries.cast());
    gio::g_task_return_pointer(task, entries.cast(), Some(ptr_array_unref));
}

unsafe extern "C" fn on_scanned(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let r: *mut Request = gio::g_task_get_task_data(res.cast()).cast();
    let entries: *mut gffi::GPtrArray = gio::g_task_propagate_pointer(res.cast(), null_mut()).cast();
    if !entries.is_null() {
        answer(r, entries, if (*r).markdown { tr_static("Markdown headings") } else { tr_static("built-in scanner") });
        gffi::g_ptr_array_unref(entries);
    }
}

/// Takes one reference of r. Started from code_outline_collect(), the tab
/// may not be in the editor list yet (the tagbar reads it while the tab is
/// built): the caller vouches for it, only later starts check it.
unsafe fn start_scan(r: *mut Request, check_tab: bool) {
    if (*r).scanning || (*r).answered || (check_tab && !request_live(r)) {
        request_unref(r);
        return;
    }
    (*r).scanning = true;
    let buffer = (*(*r).tab).buffer;
    let mut s: gtk::GtkTextIter = std::mem::zeroed();
    let mut e: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_bounds(buffer, &mut s, &mut e);
    (*r).text = gtk::gtk_text_buffer_get_text(buffer, &s, &e, TRUE);
    (*r).markdown = is_markdown((*r).tab);
    (*r).lang = if (*r).markdown { LANG_NONE } else { code_lang_from_name(crate::glib::cstr((*(*r).tab).path).unwrap_or_default()) };
    let task = gio::g_task_new(null_mut(), null_mut(), Some(on_scanned), null_mut());
    gio::g_task_set_task_data(task, r.cast(), Some(request_unref_notify));
    gio::g_task_run_in_thread(task, Some(scan_thread));
    gobject::g_object_unref(task.cast());
}

// ---------------------------------------------------------------------------
// Language server
// ---------------------------------------------------------------------------

unsafe extern "C" fn on_server_symbols(_app: *mut AppData, _tab: *mut EditorTab, symbols: *mut gffi::GPtrArray,
                                       data: *mut c_void) {
    let r: *mut Request = data.cast();
    if (*r).wait_source != 0 {
        // Answered in time: the wait's reference goes (the server's stays)
        gffi::g_source_remove((*r).wait_source);
        (*r).wait_source = 0;
        (*r).refs -= 1;
    }
    if !request_live(r) {
        request_unref(r);
        return;
    }
    if symbols.is_null() || (*symbols).len == 0 {
        start_scan(r, true);
        return;
    }
    let entries: *mut gffi::GPtrArray = code_outline_entries_new().cast();
    for i in 0..(*symbols).len as usize {
        let s = &*(*(*symbols).pdata.add(i) as *const LspSymbol);
        gffi::g_ptr_array_add(entries,
                              code_outline_entry_new(s.name, s.detail, s.container, s.kind, s.line, s.column).cast());
    }
    code_outline_sort(entries.cast());
    let server = code_intel_server_label((*r).app, (*r).tab);
    answer(r, entries, if !server.is_null() { server } else { tr_static("language server") });
    gffi::g_free(server.cast());
    gffi::g_ptr_array_unref(entries);
    request_unref(r);
}

unsafe extern "C" fn on_server_wait(data: *mut c_void) -> Gboolean {
    let r: *mut Request = data.cast();
    (*r).wait_source = 0;
    start_scan(r, true); // the timeout's reference
    gffi::G_SOURCE_REMOVE
}

/// Collect the outline of tab and call func on the UI thread, unless tab
/// was closed or cancellable (may be NULL) cancelled meanwhile
///
/// # Safety
/// `app` is NULL or the application's data; `tab` NULL or an editor tab;
/// `cancellable` NULL or a GCancellable; destroy frees data.
pub unsafe extern "C" fn code_outline_collect(app: *mut AppData, tab: *mut EditorTab, cancellable: *mut gio::GCancellable,
                                              func: CodeOutlineFunc, data: *mut c_void, destroy: gffi::GDestroyNotify) {
    let r = Box::into_raw(Box::new(Request {
        app,
        tab,
        cancellable: if cancellable.is_null() { null_mut() } else { gobject::g_object_ref(cancellable.cast()).cast() },
        func,
        data,
        destroy,
        refs: 1,
        wait_source: 0,
        scanning: false,
        answered: false,
        text: null_mut(),
        lang: LANG_NONE,
        markdown: false,
    }));
    if app.is_null() || code_outline_supported(tab) == FALSE {
        request_unref(r);
        return;
    }
    if is_markdown(tab) || code_intel_document_symbols(app, tab, Some(on_server_symbols), r.cast()) == FALSE {
        start_scan(r, false);
        return;
    }
    // The server holds the first reference, the wait the second
    (*r).refs += 1;
    (*r).wait_source = gffi::g_timeout_add(SERVER_WAIT_MS, Some(on_server_wait), r.cast());
}
