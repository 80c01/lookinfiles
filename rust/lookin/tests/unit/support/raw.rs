//! The program's functions for the suites that hold raw pointers: thin
//! unsafe wrappers of the safe API.

use gtk4::ffi::{GtkTextBuffer, GtkTextView, GtkWidget};
use gtk4::glib::translate::{from_glib_borrow, Borrowed};
use gtk4::prelude::*;
use lookin::core::app_events::{notice, notice_get};
use lookin::core::app_types::App;
use lookin::core::path_copy;
use lookin::glib::{cstr, Gboolean};
use lookin::gtk_glue::adopt;
use crate::support::raw_slots::{borrow_c, to_c};
use lookin::jupyter::ipynb_tab::ipynb_tab_find_path;
use lookin::jupyter::ipynb_tab_private::{tab_of_widget, IpynbTab};
use lookin::theme::text_style;
use lookin::widgets::diff_gutter::{self, ClickFunc, LineFunc};
use lookin::widgets::{color_column, filler_lines, minimap};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::{null, null_mut};
use std::rc::Rc;

type MarkFunc = Option<unsafe extern "C" fn(*mut GtkTextView, c_int, *mut c_void) -> c_uint>;
type GutterClickFunc = Option<unsafe extern "C" fn(*mut GtkTextView, c_int, *mut c_void)>;

/// A widget, borrowed (None for NULL)
unsafe fn widget(w: *mut GtkWidget) -> Option<Borrowed<gtk4::Widget>> {
    (!w.is_null()).then(|| borrow_c(w))
}

unsafe fn text_view(w: *mut GtkWidget) -> gtk4::TextView {
    borrow_c(w).clone().downcast().expect("a GtkTextView")
}

unsafe fn buffer(b: *mut GtkTextBuffer) -> Option<Borrowed<gtk4::TextBuffer>> {
    (!b.is_null()).then(|| from_glib_borrow(b))
}

// --- Notices, paths ---

pub unsafe fn app_notice(app: App, text: *const c_char, undo: Gboolean) {
    notice(app, cstr(text), undo != 0)
}

thread_local! {
    /// The messages app_notice_get() gave, kept: the suites hold their
    /// pointers (the same one while the message is the same)
    static NOTICES: RefCell<Vec<(c_uint, CString)>> = const { RefCell::new(Vec::new()) };
}

/// The notice shown (NULL: none); undo and serial may be NULL
pub unsafe fn app_notice_get(app: App, undo: *mut Gboolean, serial: *mut c_uint) -> *const c_char {
    let (text, u, s) = notice_get(app);
    if !undo.is_null() {
        *undo = u as Gboolean;
    }
    if !serial.is_null() {
        *serial = s;
    }
    let Some(text) = text else { return null() };
    NOTICES.with_borrow_mut(|l| {
        if let Some((_, kept)) = l.iter().find(|(n, t)| *n == s && t.as_bytes() == text) {
            return kept.as_ptr();
        }
        l.push((s, CString::new(text).expect("a message without NUL")));
        l[l.len() - 1].1.as_ptr()
    })
}

pub unsafe fn path_copy_has_relative(path: *const c_char) -> Gboolean {
    path_copy::has_relative(cstr(path).unwrap_or_default()) as Gboolean
}

pub unsafe fn path_copy(app: App, path: *const c_char, kind: c_int) {
    path_copy::copy_path(app, cstr(path).unwrap_or_default(), kind)
}

// --- Text style ---

pub unsafe fn is_code_file(name: *const c_char) -> c_int {
    cstr(name).is_some_and(text_style::code_file) as c_int
}

pub unsafe fn apply_viewer_language(app: App, name: *const c_char, content_type: *const c_char) -> c_int {
    let ctype = cstr(content_type).map(String::from_utf8_lossy);
    text_style::viewer_language(app.buffer.get().as_ref(), cstr(name), ctype.as_deref()) as c_int
}

pub unsafe fn apply_buffer_language(b: *mut GtkTextBuffer, name: *const c_char, org: c_int) {
    if let Some(b) = buffer(b) {
        text_style::buffer_language(&b, cstr(name), org != 0);
    }
}

#[cfg(have_gsv)]
pub unsafe fn apply_vscode_scheme(b: *mut GtkTextBuffer, view: *mut GtkWidget) {
    if let (Some(b), Some(v)) = (buffer(b), widget(view)) {
        text_style::vscode_scheme(&b, &*v);
    }
}

// --- The column line, the filler lines, the minimap ---

pub unsafe fn color_column_wrap(scroll: *mut GtkWidget, view: *mut GtkWidget) -> *mut GtkWidget {
    adopt();
    to_c(color_column::wrap(&*borrow_c(scroll), &text_view(view)))
}

pub unsafe fn color_column_set(view: *mut GtkWidget, column: i32) {
    if let Some(v) = widget(view) {
        color_column::set(&*v, column);
    }
}

pub unsafe fn color_column_get(view: *mut GtkWidget) -> i32 {
    widget(view).map_or(0, |v| color_column::get(&*v))
}

pub unsafe fn filler_lines_wrap(child: *mut GtkWidget, view: *mut GtkWidget) -> *mut GtkWidget {
    adopt();
    to_c(filler_lines::wrap(&*borrow_c(child), &text_view(view)))
}

pub unsafe fn filler_lines_set(view: *mut GtkWidget, shown: i32) {
    if let Some(v) = widget(view) {
        filler_lines::set(&*v, shown != 0);
    }
}

pub unsafe fn minimap_new_for_view(view: *mut GtkWidget, who: *const c_char) -> *mut GtkWidget {
    adopt();
    to_c(minimap::new_for_view(&text_view(view), &CStr::from_ptr(who).to_string_lossy()))
}

pub unsafe fn minimap_view_update_visibility(map: *mut GtkWidget) {
    if let Some(m) = widget(map) {
        minimap::update_visibility(&*m);
    }
}

pub unsafe fn minimap_view_set_enabled(map: *mut GtkWidget, enabled: Gboolean) {
    if let Some(m) = widget(map) {
        minimap::set_view_enabled(&*m, enabled != 0);
    }
}

pub unsafe fn minimap_view_enabled(map: *mut GtkWidget) -> Gboolean {
    widget(map).is_some_and(|m| minimap::view_enabled(&*m)) as Gboolean
}

// --- The gutter ---

pub unsafe fn diff_gutter_attach(view: *mut GtkWidget, live: Gboolean) {
    adopt();
    diff_gutter::attach(&text_view(view), live != 0);
}

pub unsafe fn diff_gutter_set_file(view: *mut GtkWidget, path: *const c_char) {
    diff_gutter::set_file(&*borrow_c(view), cstr(path));
}

pub unsafe fn diff_gutter_set_line_numbers(view: *mut GtkWidget, first_line: c_int) {
    diff_gutter::set_line_numbers(&*borrow_c(view), first_line);
}

pub unsafe fn diff_gutter_get_line_numbers(view: *mut GtkWidget) -> Gboolean {
    diff_gutter::line_numbers(&*borrow_c(view)) as Gboolean
}

pub unsafe fn diff_gutter_add_companion(view: *mut GtkWidget, w: *mut GtkWidget) {
    diff_gutter::add_companion(&*borrow_c(view), widget(w).as_deref());
}

fn line_func(f: unsafe extern "C" fn(*mut GtkTextView, c_int, *mut c_void) -> c_uint, data: *mut c_void) -> LineFunc {
    // SAFETY: the suite's function takes the data it gave
    Rc::new(move |v, line| unsafe { f(v.as_ptr(), line, data) })
}

fn click_func(f: unsafe extern "C" fn(*mut GtkTextView, c_int, *mut c_void), data: *mut c_void) -> ClickFunc {
    // SAFETY: as in line_func()
    Rc::new(move |v, line| unsafe { f(v.as_ptr(), line, data) })
}

pub unsafe fn diff_gutter_set_mark_funcs(marks: MarkFunc, click: GutterClickFunc, data: *mut c_void) {
    diff_gutter::set_mark_funcs(marks.map(|f| line_func(f, data)), click.map(|f| click_func(f, data)));
}

pub unsafe fn diff_gutter_set_fold_funcs(view: *mut GtkWidget, fold: MarkFunc, click: GutterClickFunc, data: *mut c_void) {
    diff_gutter::set_fold_funcs(&*borrow_c(view), fold.map(|f| line_func(f, data)), click.map(|f| click_func(f, data)));
}

// --- Notebook tabs (owned by their page) ---

pub unsafe fn ipynb_tab_of(root: *mut GtkWidget) -> *mut IpynbTab {
    widget(root).and_then(|w| tab_of_widget(&w)).map_or(null_mut(), |t| Rc::as_ptr(&t).cast_mut())
}

pub unsafe fn ipynb_tab_find(app: App, path: *const c_char) -> *mut IpynbTab {
    cstr(path).and_then(|p| ipynb_tab_find_path(app, p)).map_or(null_mut(), |t| Rc::as_ptr(&t).cast_mut())
}

/// A text of a notebook tab set from a C string (NULL: none)
pub trait SetC {
    unsafe fn set_c(&self, s: *const c_char);
}

impl SetC for lookin::jupyter::ipynb_tab_private::Str {
    unsafe fn set_c(&self, s: *const c_char) {
        self.put_bytes(cstr(s));
    }
}
