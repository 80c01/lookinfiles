//! The outline of an editor tab (code/code_outline.rs,
//! docs/code-nav.md), shared by the tagbar (editor_tagbar.rs) and the
//! symbol picker (code_symbols): the language server's document symbols,
//! else the built-in scanner on the buffer, or the headings of a Markdown
//! file. Scans run in a worker thread on a copy of the text.

use crate::code::code_intel::{code_intel_document_symbols, code_intel_server_label};
use crate::code::code_nav::code_nav_is_code;
use crate::code::code_outline_tree::{code_outline_markdown, code_outline_sort, CodeOutlineEntry};
use crate::code::code_scan::code_scan_text;
use crate::code::code_scan_tex::code_outline_tex;
use crate::code::code_symbol::code_lang_from_name;
use crate::code::lsp_protocol::LspSymbol;
use crate::core::app_types::{AppData, EditorTab};
use crate::core::file_types::is_markdown_file;
use crate::gettext::tr_static;
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;
use std::rc::Rc;

type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

/// CODE_LANG_NONE, CODE_LANG_LATEX
const LANG_NONE: c_int = 0;
const LANG_LATEX: c_int = 26;

/// A server that has not answered by then (starting, indexing, hung) is
/// not waited for: the built-in scanner answers instead
const SERVER_WAIT_MS: c_uint = 2500;

/// CodeOutlineFunc: entries sorted by line; source: "clangd", "built-in
/// scanner", "Markdown headings". Called once at most, dropped with the
/// request (when no answer can come any more).
pub type CodeOutlineFunc = Box<dyn Fn(&Rc<Vec<CodeOutlineEntry>>, &CStr)>;

struct Request {
    app: *mut AppData,
    tab: *mut EditorTab,
    cancellable: *mut gio::GCancellable,
    func: Option<CodeOutlineFunc>,
    refs: c_int,       // the server answer, the wait timeout, the scan
    wait_source: c_uint, // SERVER_WAIT_MS timeout, 0 once over
    scanning: bool,    // the built-in scanner was started
    answered: bool,    // func was called: later answers are dropped
}

unsafe fn request_unref(r: *mut Request) {
    (*r).refs -= 1;
    if (*r).refs > 0 {
        return;
    }
    let r = Box::from_raw(r);
    if !r.cancellable.is_null() {
        gobject::g_object_unref(r.cancellable.cast());
    }
    drop(r); // func, unanswered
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

unsafe fn answer(r: *mut Request, entries: Vec<CodeOutlineEntry>, source: &CStr) {
    if !request_live(r) {
        return;
    }
    (*r).answered = true;
    if let Some(func) = (*r).func.as_ref() {
        func(&Rc::new(entries), source);
    }
}

// ---------------------------------------------------------------------------
// Built-in scanner and Markdown headings, in a worker
// ---------------------------------------------------------------------------

/// The outline of text: its Markdown headings, or its symbols of lang
fn scan(text: &[u8], markdown: bool, lang: c_int) -> Vec<CodeOutlineEntry> {
    let mut entries = if markdown {
        code_outline_markdown(text)
    } else if lang == LANG_LATEX {
        code_outline_tex(text)
    } else {
        code_scan_text(text, lang, None)
            .into_iter()
            .map(|s| {
                let name = s.name.to_string_lossy();
                let detail = s.signature.as_ref().map(|c| c.to_string_lossy());
                let mut e = CodeOutlineEntry::new(&name, detail.as_deref(), None, s.kind, s.line, s.column);
                e.declaration = s.declaration;
                e
            })
            .collect()
    };
    code_outline_sort(&mut entries);
    entries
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
    let raw = gtk::gtk_text_buffer_get_text(buffer, &s, &e, TRUE);
    let text = crate::glib::cstr(raw).unwrap_or_default().to_vec();
    gffi::g_free(raw.cast());
    let markdown = is_markdown((*r).tab);
    let lang = if markdown { LANG_NONE } else { code_lang_from_name(crate::glib::cstr((*(*r).tab).path).unwrap_or_default()) };
    // The request (its reference) travels as an address: the worker only
    // scans the copy of the text
    let addr = r as usize;
    gtk4::glib::MainContext::default().spawn_local(async move {
        let entries = gtk4::gio::spawn_blocking(move || scan(&text, markdown, lang)).await;
        let r = addr as *mut Request;
        if let Ok(entries) = entries {
            answer(r, entries, if markdown { CStr::from_ptr(tr_static("Markdown headings")) } else { CStr::from_ptr(tr_static("built-in scanner")) });
        }
        request_unref(r);
    });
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
    let text = |p: *const c_char| crate::glib::cstr(p).map(String::from_utf8_lossy);
    let mut entries: Vec<CodeOutlineEntry> = crate::glib::ptr_array_items::<LspSymbol>(symbols.cast())
        .iter()
        .map(|&s| {
            let s = &*s;
            CodeOutlineEntry::new(&text(s.name).unwrap_or_default(), text(s.detail).as_deref(), text(s.container).as_deref(),
                                  s.kind, s.line, s.column)
        })
        .collect();
    code_outline_sort(&mut entries);
    let server = code_intel_server_label((*r).app, (*r).tab);
    answer(r, entries, CStr::from_ptr(if !server.is_null() { server } else { tr_static("language server") }));
    gffi::g_free(server.cast());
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
/// `cancellable` NULL or a GCancellable.
pub unsafe fn code_outline_collect(app: *mut AppData, tab: *mut EditorTab, cancellable: *mut gio::GCancellable,
                                   func: CodeOutlineFunc) {
    let r = Box::into_raw(Box::new(Request {
        app,
        tab,
        cancellable: if cancellable.is_null() { null_mut() } else { gobject::g_object_ref(cancellable.cast()).cast() },
        func: Some(func),
        refs: 1,
        wait_source: 0,
        scanning: false,
        answered: false,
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
