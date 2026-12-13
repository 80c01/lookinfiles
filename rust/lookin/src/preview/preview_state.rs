//! What the preview shows (src/preview/preview_state.h): the file, its
//! detected kind, raw or rendered view, zoom and page. Read by any module;
//! written by the viewer and the few places that change what is shown
//! (explorer, editor, workspaces). Freed at exit.

use crate::core::app_types::AppData;
use crate::glib::{self, Gboolean, FALSE, TRUE};
use std::ffi::{c_char, c_int, c_uint};
use std::ptr::null_mut;

/// FILE_KIND_TEXT (app_types.h)
const FILE_KIND_TEXT: c_int = 0;

/// Private to this file (app->preview_state)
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

unsafe fn state_get(app: *mut AppData) -> *mut PreviewState {
    if (*app).preview_state.is_null() {
        let s = Box::new(PreviewState {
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
        });
        (*app).preview_state = Box::into_raw(s).cast();
    }
    (*app).preview_state.cast()
}

/// The state of app, None when app is NULL or has none yet
unsafe fn state_of<'a>(app: *const AppData) -> Option<&'a PreviewState> {
    if app.is_null() {
        return None;
    }
    let s: *const PreviewState = (*app).preview_state.cast();
    s.as_ref()
}

fn gbool(b: bool) -> Gboolean {
    if b { TRUE } else { FALSE }
}

/// The file shown in the preview, NULL for a folder, a summary or nothing
#[no_mangle]
pub unsafe extern "C" fn preview_state_path(app: *const AppData) -> *const c_char {
    state_of(app).map_or(std::ptr::null(), |s| s.path)
}

#[no_mangle]
pub unsafe extern "C" fn preview_state_name(app: *const AppData) -> *const c_char {
    state_of(app).map_or(std::ptr::null(), |s| s.name)
}

/// Show path (named name) in the preview; NULL path: no file
#[no_mangle]
pub unsafe extern "C" fn preview_state_set_file(app: *mut AppData, path: *const c_char, name: *const c_char) {
    let s = &mut *state_get(app);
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
#[no_mangle]
pub unsafe extern "C" fn preview_state_from_editor(app: *const AppData) -> Gboolean {
    gbool(state_of(app).is_some_and(|s| s.from_editor))
}

#[no_mangle]
pub unsafe extern "C" fn preview_state_set_from_editor(app: *mut AppData) {
    (*state_get(app)).from_editor = true;
}

/// Kind of the shown file, detected from its content (from its name until read)
#[no_mangle]
pub unsafe extern "C" fn preview_state_kind(app: *const AppData) -> c_int {
    state_of(app).map_or(FILE_KIND_TEXT, |s| s.kind)
}

/// GIO content type of the shown text, NULL until read
#[no_mangle]
pub unsafe extern "C" fn preview_state_content_type(app: *const AppData) -> *const c_char {
    state_of(app).map_or(std::ptr::null(), |s| s.content_type)
}

/// Text encoding of the shown file (static string), NULL if not text
#[no_mangle]
pub unsafe extern "C" fn preview_state_encoding(app: *const AppData) -> *const c_char {
    state_of(app).map_or(std::ptr::null(), |s| s.encoding)
}

/// Set the three above; TRUE when one of them changed
#[no_mangle]
pub unsafe extern "C" fn preview_state_set_detected(app: *mut AppData, kind: c_int, encoding: *const c_char,
                                                    content_type: *const c_char) -> Gboolean {
    let s = &mut *state_get(app);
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
#[no_mangle]
pub unsafe extern "C" fn preview_state_raw(app: *const AppData) -> Gboolean {
    gbool(state_of(app).is_some_and(|s| s.raw))
}

#[no_mangle]
pub unsafe extern "C" fn preview_state_set_raw(app: *mut AppData, raw: Gboolean) {
    (*state_get(app)).raw = raw != 0;
}

/// Image, PDF and slide zoom, relative to the fitted size (1.0 by default)
#[no_mangle]
pub unsafe extern "C" fn preview_state_zoom(app: *const AppData) -> f64 {
    state_of(app).map_or(1.0, |s| s.zoom)
}

#[no_mangle]
pub unsafe extern "C" fn preview_state_set_zoom(app: *mut AppData, zoom: f64) {
    (*state_get(app)).zoom = zoom;
}

/// TRUE when the preview shows the slides of a presentation (zoomable)
#[no_mangle]
pub unsafe extern "C" fn preview_state_slides(app: *const AppData) -> Gboolean {
    gbool(state_of(app).is_some_and(|s| s.slides))
}

#[no_mangle]
pub unsafe extern "C" fn preview_state_set_slides(app: *mut AppData, slides: Gboolean) {
    (*state_get(app)).slides = slides != 0;
}

/// Paged previews (mailbox messages): the page shown and the number of pages
/// after the first view (0: not paged); page is clamped to pages
#[no_mangle]
pub unsafe extern "C" fn preview_state_page(app: *const AppData) -> c_uint {
    state_of(app).map_or(0, |s| s.page)
}

#[no_mangle]
pub unsafe extern "C" fn preview_state_pages(app: *const AppData) -> c_uint {
    state_of(app).map_or(0, |s| s.pages)
}

#[no_mangle]
pub unsafe extern "C" fn preview_state_set_page(app: *mut AppData, page: c_uint, pages: c_uint) {
    let s = &mut *state_get(app);
    s.pages = pages;
    s.page = page.min(pages);
}

#[no_mangle]
pub unsafe extern "C" fn preview_state_free(app: *mut AppData) {
    if app.is_null() || (*app).preview_state.is_null() {
        return;
    }
    let s = Box::from_raw((*app).preview_state.cast::<PreviewState>());
    glib::g_free(s.path.cast());
    glib::g_free(s.name.cast());
    glib::g_free(s.content_type.cast());
    (*app).preview_state = null_mut();
}
