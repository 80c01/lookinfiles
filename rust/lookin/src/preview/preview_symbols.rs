//! Symbols of a source code preview (preview/preview_symbols.rs): the
//! text shown is scanned in a thread (code_scan) and its symbols listed by
//! the tag bar (preview_tagbar_set_outline()) while that preview is still
//! the one shown.
//!
//! Written on the C API of GLib, as the C was.

use crate::code::code_outline_tree::{code_outline_entries_new, code_outline_entry_new, code_outline_sort,
                                     CodeOutlineEntry};
use crate::code::code_scan::{code_scan_supported, code_scan_text};
use crate::code::code_symbol::{code_lang_detect, CodeSymbol};
use crate::core::app_types::AppData;
use crate::preview::preview_tagbar::preview_tagbar_set_outline;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

struct ScanData {
    app: *mut AppData,
    /// The preview's cancellable
    owner: *mut gio::GCancellable,
    text: *mut c_char,
    lang: c_int,
    first_line: c_int,
}

unsafe extern "C" fn scan_data_free(data: *mut c_void) {
    let sd = Box::from_raw(data as *mut ScanData);
    if !sd.owner.is_null() {
        gobject::g_object_unref(sd.owner.cast());
    }
    glib::g_free(sd.text.cast());
}

unsafe extern "C" fn entries_unref(p: *mut c_void) {
    glib::g_ptr_array_unref(p.cast());
}

unsafe extern "C" fn scan_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                 cancellable: *mut gio::GCancellable) {
    let sd = &*(data as *const ScanData);
    if gio::g_task_return_error_if_cancelled(task) != 0 {
        return;
    }
    let syms = code_scan_text(sd.text, libc::strlen(sd.text), sd.lang, std::ptr::null());
    let entries = code_outline_entries_new();
    let mut i = 0;
    while i < (*syms).len && gio::g_cancellable_is_cancelled(cancellable) == 0 {
        let s = *(*syms).pdata.add(i as usize) as *const CodeSymbol;
        let e = code_outline_entry_new((*s).name.as_ptr(), (*s).signature.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()), std::ptr::null(), (*s).kind,
                                       (*s).line + sd.first_line, (*s).column) as *mut CodeOutlineEntry;
        (*e).declaration = (*s).declaration as crate::glib::Gboolean;
        glib::g_ptr_array_add(entries.cast(), e.cast());
        i += 1;
    }
    glib::g_ptr_array_unref(syms.cast());
    code_outline_sort(entries);
    gio::g_task_return_pointer(task, entries.cast(), Some(entries_unref));
}

unsafe extern "C" fn on_scanned(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let task: *mut gio::GTask = res.cast();
    let sd = gio::g_task_get_task_data(task) as *const ScanData;
    let entries = gio::g_task_propagate_pointer(task, null_mut()) as *mut glib::GPtrArray;
    if entries.is_null() {
        return;
    }
    if (*sd).owner == (*(*sd).app).preview_cancellable.cast() && gio::g_cancellable_is_cancelled((*sd).owner) == 0 {
        preview_tagbar_set_outline((*sd).app, (*sd).owner, entries);
    }
    glib::g_ptr_array_unref(entries);
}

/// Scan text (the preview of name, its first line first_line) for symbols,
/// listed by the tag bar while the preview's cancellable is the same
///
/// # Safety
/// `app` NULL or the application's data; name and text NULL or strings.
pub unsafe extern "C" fn preview_symbols_start(app: *mut AppData, name: *const c_char, text: *const c_char,
                                               first_line: c_int) {
    if app.is_null() || (*app).preview_cancellable.is_null() || text.is_null() {
        return;
    }
    let lang = code_lang_detect(crate::glib::cstr(name).unwrap_or_default(), crate::glib::cstr(text));
    if code_scan_supported(lang) == 0 {
        return;
    }
    let owner: *mut gio::GCancellable = (*app).preview_cancellable.cast();
    let sd = Box::into_raw(Box::new(ScanData {
        app,
        owner: gobject::g_object_ref(owner.cast()).cast(),
        text: glib::g_strdup(text),
        lang,
        first_line,
    }));
    let task = gio::g_task_new(null_mut(), owner, Some(on_scanned), null_mut());
    gio::g_task_set_task_data(task, sd.cast(), Some(scan_data_free));
    gio::g_task_run_in_thread(task, Some(scan_thread));
    gobject::g_object_unref(task.cast());
}
