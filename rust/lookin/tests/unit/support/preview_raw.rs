//! The preview as the suites drive it: raw widgets and C strings (NULL:
//! none) over the safe functions of its modules.

use gtk4::ffi::{GtkTextView, GtkWidget};
use gtk4::gio;
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use lookin::code::code_outline_tree::CodeOutlineEntry;
use lookin::core::app_types::App;
use lookin::glib::{cstr, cstring, Gboolean};
use crate::support::raw_slots::{app_widget, to_c};
use lookin::markup::md_out::MdOut;
use lookin::preview::preview_doc::{PreviewDoc, PreviewFold};
use lookin::preview::{dir_preview, pdf, preview_busy, preview_folding, preview_location, preview_media, preview_show,
                      preview_state, preview_sync, preview_tagbar, text_chunks, viewer_text};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, CStr, CString};
use std::ptr::{null, null_mut};
use std::rc::Rc;

/// The C string of a value, kept until the end of the thread
fn kept(value: Option<Vec<u8>>) -> *const c_char {
    thread_local! {
        static KEPT: RefCell<Vec<CString>> = const { RefCell::new(Vec::new()) };
    }
    let Some(value) = value else { return null() };
    let c = cstring(&value);
    let p = c.as_ptr();
    KEPT.with_borrow_mut(|k| k.push(c)); // (its bytes do not move)
    p
}

/// The bytes of a C string, "" for NULL
unsafe fn text<'a>(p: *const c_char) -> &'a [u8] {
    // SAFETY: the caller's
    unsafe { cstr(p) }.unwrap_or_default()
}

pub fn preview_state_path(app: App) -> *const c_char {
    kept(preview_state::path(app))
}

pub fn preview_state_name(app: App) -> *const c_char {
    kept(preview_state::name(app))
}

pub fn preview_state_encoding(app: App) -> *const c_char {
    preview_state::encoding(app).map_or(null(), CStr::as_ptr)
}

/// # Safety
/// NULL or C strings.
pub unsafe fn preview_state_set_file(app: App, path: *const c_char, name: *const c_char) {
    // SAFETY: the caller's
    unsafe { preview_state::set_file(app, cstr(path), cstr(name)) }
}

/// # Safety
/// NULL or C strings, encoding a static one.
pub unsafe fn preview_state_set_detected(app: App, kind: c_int, encoding: *const c_char, content_type: *const c_char)
                                         -> Gboolean {
    // SAFETY: the caller's
    unsafe {
        let encoding = (!encoding.is_null()).then(|| CStr::from_ptr::<'static>(encoding));
        preview_state::set_detected(app, kind, encoding, cstr(content_type)) as Gboolean
    }
}

/// # Safety
/// NULL or a C string.
pub unsafe fn monitor_file(app: App, path: *const c_char) {
    // SAFETY: the caller's
    lookin::explorer::fs_watch::watch_file(app, unsafe { cstr(path) });
}

/// # Safety
/// C strings.
pub unsafe fn load_file_content(app: App, name: *const c_char, full: *const c_char) {
    // SAFETY: the caller's
    unsafe { viewer_text::load_file_content(app, text(name), text(full)) }
}

/// # Safety
/// C strings.
pub unsafe fn dir_preview_show(app: App, name: *const c_char, full: *const c_char) {
    // SAFETY: the caller's
    unsafe { dir_preview::dir_preview_show(app, text(name), text(full)) }
}

/// # Safety
/// NULL (nothing to show) or a C string.
pub unsafe fn preview_show_path(app: App, path: *const c_char, line: c_int) {
    // SAFETY: the caller's
    if let Some(path) = unsafe { cstr(path) } {
        preview_show::preview_show_path(app, path, line);
    }
}

/// # Safety
/// NULL (nothing to show) or a C string.
pub unsafe fn latex_build_show_built(app: App, pdf: *const c_char) {
    // SAFETY: the caller's
    if let Some(pdf) = unsafe { cstr(pdf) } {
        lookin::latex::latex_build::latex_build_show_built(app, pdf);
    }
}

/// # Safety
/// NULL (nothing to show) or a C string.
pub unsafe fn deep_search_tab_show(app: App, path: *const c_char) {
    // SAFETY: the caller's
    if let Some(path) = unsafe { cstr(path) } {
        lookin::search::deep_search_tab::deep_search_tab_show(app, path);
    }
}

/// # Safety
/// NULL (nothing to show) or a C string.
pub unsafe fn disk_usage_tab_show(app: App, path: *const c_char) {
    // SAFETY: the caller's
    if let Some(path) = unsafe { cstr(path) } {
        lookin::diskuse::disk_usage_tab::disk_usage_tab_show(app, path);
    }
}

/// # Safety
/// NULL or a C string.
pub unsafe fn preview_sync_goto_line(app: App, path: *const c_char, line: c_int) {
    // SAFETY: the caller's
    preview_sync::preview_sync_goto_line(app, unsafe { cstr(path) }, line);
}

/// # Safety
/// A C string.
pub unsafe fn preview_sync_loading(app: App, path: *const c_char) {
    // SAFETY: the caller's
    preview_sync::preview_sync_loading(app, unsafe { text(path) });
}

/// # Safety
/// A C string.
pub unsafe fn preview_sync_showing(app: App, path: *const c_char, md: Option<&MdOut>, keep: Gboolean) {
    // SAFETY: the caller's
    preview_sync::preview_sync_showing(app, unsafe { text(path) }, md, keep != 0);
}

/// # Safety
/// NULL or a C string.
pub unsafe fn preview_folding_state(app: App, path: *const c_char) -> Option<PreviewFold> {
    // SAFETY: the caller's
    preview_folding::preview_folding_state(app, unsafe { cstr(path) }?)
}

/// # Safety
/// NULL or a C string.
pub unsafe fn preview_folding_shown(app: App, doc: Option<&PreviewDoc>, path: *const c_char) {
    // SAFETY: the caller's
    preview_folding::preview_folding_shown(app, doc, unsafe { cstr(path) });
}

/// # Safety
/// NULL or a C string.
pub unsafe fn preview_folding_restoring(app: App, path: *const c_char) -> Gboolean {
    // SAFETY: the caller's
    preview_folding::preview_folding_restoring(app, unsafe { cstr(path) }) as Gboolean
}

/// # Safety
/// NULL or a C string.
pub unsafe fn preview_location_shown(app: App, doc: Option<&PreviewDoc>, path: *const c_char) {
    // SAFETY: the caller's
    preview_location::preview_location_shown(app, doc, unsafe { cstr(path) });
}

pub fn preview_location_current(app: App) -> *const c_char {
    kept(preview_location::preview_location_current(app))
}

/// # Safety
/// C strings.
pub unsafe fn preview_media_show(app: App, kind: c_int, name: *const c_char, full: *const c_char) {
    // SAFETY: the caller's
    unsafe { preview_media::preview_media_show(app, kind, text(name), text(full)) }
}

/// # Safety
/// C strings.
pub unsafe fn render_pdf_preview(app: App, name: *const c_char, full: *const c_char) {
    // SAFETY: the caller's
    unsafe { pdf::render_pdf_preview(app, text(name), text(full)) }
}

/// # Safety
/// A C string.
pub unsafe fn text_chunks_start(app: App, path: *const c_char, offset: i64, size: i64, first_line: c_int,
                                line_numbers: Gboolean) {
    // SAFETY: the caller's
    text_chunks::text_chunks_start(app, unsafe { text(path) }, offset, size, first_line, line_numbers != 0);
}

/// The widget to put in the place of content (floating)
///
/// # Safety
/// A live widget.
pub unsafe fn preview_busy_wrap(content: *mut GtkWidget) -> *mut GtkWidget {
    to_c(preview_busy::preview_busy_wrap(&app_widget(content).expect("a widget")))
}

/// # Safety
/// A widget of preview_busy_wrap().
pub unsafe fn preview_busy_attach(app: App, wrap: *mut GtkWidget) {
    preview_busy::preview_busy_attach(app, &app_widget(wrap).expect("the overlay of preview_busy_wrap()"));
}

unsafe fn cancellable(c: *mut gio::ffi::GCancellable) -> Option<gio::Cancellable> {
    // SAFETY: the caller's: NULL or a GCancellable
    (!c.is_null()).then(|| unsafe { from_glib_none(c) })
}

/// # Safety
/// NULL or a C string, NULL or a GCancellable.
pub unsafe fn preview_busy_start(app: App, name: *const c_char, cancel: *mut gio::ffi::GCancellable) {
    // SAFETY: the caller's
    unsafe { preview_busy::preview_busy_start(app, cstr(name), cancellable(cancel).as_ref()) }
}

/// # Safety
/// A C string, NULL or a GCancellable.
pub unsafe fn preview_busy_show_then(app: App, name: *const c_char, cancel: *mut gio::ffi::GCancellable,
                                     then: Box<dyn FnOnce()>) {
    // SAFETY: the caller's
    unsafe { preview_busy::preview_busy_show_then(app, text(name), cancellable(cancel).as_ref(), then) }
}

/// The widget to put in the place of content (floating)
///
/// # Safety
/// Live widgets, view a text view.
pub unsafe fn preview_tagbar_wrap(app: App, content: *mut GtkWidget, view: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: the caller's
    let view: gtk4::TextView = unsafe { from_glib_none(view.cast::<GtkTextView>()) };
    to_c(preview_tagbar::preview_tagbar_wrap(app, &app_widget(content).expect("a widget"), &view))
}

/// # Safety
/// NULL or a GCancellable.
pub unsafe fn preview_tagbar_set_outline(app: App, owner: *mut gio::ffi::GCancellable,
                                         entries: Option<Rc<Vec<CodeOutlineEntry>>>) {
    // SAFETY: the caller's
    preview_tagbar::preview_tagbar_set_outline(app, unsafe { cancellable(owner) }.as_ref(), entries);
}

pub fn preview_tagbar_list(app: App) -> *mut GtkWidget {
    preview_tagbar::preview_tagbar_list(app).map_or(null_mut(), |l| l.as_ptr()) // held by the pane
}
