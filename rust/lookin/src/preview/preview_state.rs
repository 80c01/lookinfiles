//! What the preview shows (preview/preview_state.rs): the file, its
//! detected kind, raw or rendered view, zoom and page. Read by any module;
//! written by the viewer and the few places that change what is shown
//! (explorer, editor, workspaces). Freed at exit.

use crate::core::app_types::{App, app_static, AppData};
use crate::glib::{self, Gboolean, FALSE, TRUE};
use std::ffi::{c_char, c_int, c_uint};
use std::cell::RefCell;
use std::ptr::null_mut;
use std::rc::Rc;

use crate::core::file_types::FILE_KIND_TEXT;

/// Private to this file (in the application's Ext)
struct PreviewState {
    path: *mut c_char,
    name: *mut c_char,
    kind: c_int,
    content_type: *mut c_char,
    encoding: *const c_char, // static string
    raw: bool,
    zoom: f64,
    slides: bool,
    page: c_uint,
    pages: c_uint,
    from_editor: bool,
}

impl Default for PreviewState {
    fn default() -> Self {
        PreviewState {
            path: null_mut(),
            name: null_mut(),
            kind: FILE_KIND_TEXT,
            content_type: null_mut(),
            encoding: std::ptr::null(),
            raw: false,
            zoom: 1.0,
            slides: false,
            page: 0,
            pages: 0,
            from_editor: false,
        }
    }
}

type State = Rc<RefCell<PreviewState>>;

/// The state of app, made on first use
fn state_get(app: App) -> State {
    app.ext.get_or_init()
}

/// The state of app, None when app is NULL or has none yet
fn state_of(app: *const AppData) -> Option<State> {
    if app.is_null() {
        return None;
    }
    app_static(app.cast_mut()).ext.get()
}

/// f on the state of app, None when app is NULL or has none yet
fn with_state<R>(app: *const AppData, f: impl FnOnce(&PreviewState) -> R) -> Option<R> {
    state_of(app).map(|s| f(&s.borrow()))
}

/// TRUE if app has a preview state (made on first change, until
/// preview_state_free())
pub fn preview_state_made(app: *const AppData) -> bool {
    state_of(app).is_some()
}

fn gbool(b: bool) -> Gboolean {
    if b { TRUE } else { FALSE }
}

/// The file shown in the preview, NULL for a folder, a summary or nothing
pub unsafe extern "C" fn preview_state_path(app: *const AppData) -> *const c_char {
    with_state(app, |s| s.path.cast_const()).unwrap_or(std::ptr::null())
}

pub unsafe extern "C" fn preview_state_name(app: *const AppData) -> *const c_char {
    with_state(app, |s| s.name.cast_const()).unwrap_or(std::ptr::null())
}

/// Show path (named name) in the preview; NULL path: no file
pub unsafe extern "C" fn preview_state_set_file(app: *mut AppData, path: *const c_char, name: *const c_char) {
    let app = app_static(app);
    let s = state_get(app);
    let mut s = s.borrow_mut();
    // Copied first: path or name may be the current value
    let new_path = glib::g_strdup(path);
    let new_name = if !path.is_null() { glib::g_strdup(name) } else { null_mut() };
    glib::g_free(s.path.cast());
    glib::g_free(s.name.cast());
    s.path = new_path;
    s.name = new_name;
    s.from_editor = false;
}

/// The shown file was put there by an editor tab, not by the explorer's
/// selection: set after preview_state_set_file(), which clears it
pub unsafe extern "C" fn preview_state_from_editor(app: *const AppData) -> Gboolean {
    gbool(with_state(app, |s| s.from_editor).unwrap_or(false))
}

pub unsafe extern "C" fn preview_state_set_from_editor(app: *mut AppData) {
    let app = app_static(app);
    state_get(app).borrow_mut().from_editor = true;
}

/// Kind of the shown file, detected from its content (from its name until read)
pub unsafe extern "C" fn preview_state_kind(app: *const AppData) -> c_int {
    with_state(app, |s| s.kind).unwrap_or(FILE_KIND_TEXT)
}

/// GIO content type of the shown text, NULL until read
pub unsafe extern "C" fn preview_state_content_type(app: *const AppData) -> *const c_char {
    with_state(app, |s| s.content_type.cast_const()).unwrap_or(std::ptr::null())
}

/// Text encoding of the shown file (static string), NULL if not text
pub unsafe extern "C" fn preview_state_encoding(app: *const AppData) -> *const c_char {
    with_state(app, |s| s.encoding).unwrap_or(std::ptr::null())
}

/// Set the three above; TRUE when one of them changed
pub unsafe extern "C" fn preview_state_set_detected(app: *mut AppData, kind: c_int, encoding: *const c_char,
                                                    content_type: *const c_char) -> Gboolean {
    let app = app_static(app);
    let s = state_get(app);
    let mut s = s.borrow_mut();
    if s.kind == kind && s.encoding == encoding && gtk4::glib::ffi::g_strcmp0(s.content_type, content_type) == 0 {
        return FALSE;
    }
    let ty = glib::g_strdup(content_type);
    glib::g_free(s.content_type.cast());
    s.content_type = ty;
    s.kind = kind;
    s.encoding = encoding;
    TRUE
}

/// FALSE = rendered preview (default), TRUE = raw text
pub unsafe extern "C" fn preview_state_raw(app: *const AppData) -> Gboolean {
    gbool(with_state(app, |s| s.raw).unwrap_or(false))
}

pub unsafe extern "C" fn preview_state_set_raw(app: *mut AppData, raw: Gboolean) {
    let app = app_static(app);
    state_get(app).borrow_mut().raw = raw != 0;
}

/// Image, PDF and slide zoom, relative to the fitted size (1.0 by default)
pub unsafe extern "C" fn preview_state_zoom(app: *const AppData) -> f64 {
    with_state(app, |s| s.zoom).unwrap_or(1.0)
}

pub unsafe extern "C" fn preview_state_set_zoom(app: *mut AppData, zoom: f64) {
    let app = app_static(app);
    state_get(app).borrow_mut().zoom = zoom;
}

/// TRUE when the preview shows the slides of a presentation (zoomable)
pub unsafe extern "C" fn preview_state_slides(app: *const AppData) -> Gboolean {
    gbool(with_state(app, |s| s.slides).unwrap_or(false))
}

pub unsafe extern "C" fn preview_state_set_slides(app: *mut AppData, slides: Gboolean) {
    let app = app_static(app);
    state_get(app).borrow_mut().slides = slides != 0;
}

/// Paged previews (mailbox messages): the page shown and the number of pages
/// after the first view (0: not paged); page is clamped to pages
pub unsafe extern "C" fn preview_state_page(app: *const AppData) -> c_uint {
    with_state(app, |s| s.page).unwrap_or(0)
}

pub unsafe extern "C" fn preview_state_pages(app: *const AppData) -> c_uint {
    with_state(app, |s| s.pages).unwrap_or(0)
}

pub unsafe extern "C" fn preview_state_set_page(app: *mut AppData, page: c_uint, pages: c_uint) {
    let app = app_static(app);
    let s = state_get(app);
    let mut s = s.borrow_mut();
    s.pages = pages;
    s.page = page.min(pages);
}

pub unsafe extern "C" fn preview_state_free(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let Some(s) = app_static(app).ext.take::<RefCell<PreviewState>>() else { return };
    let s = s.borrow();
    glib::g_free(s.path.cast());
    glib::g_free(s.name.cast());
    glib::g_free(s.content_type.cast());
}
