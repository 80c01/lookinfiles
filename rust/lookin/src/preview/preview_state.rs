//! What the preview shows (preview/preview_state.rs): the file, its
//! detected kind, raw or rendered view, zoom and page. Read by any module;
//! written by the viewer and the few places that change what is shown
//! (explorer, editor, workspaces). Freed at exit.

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::glib::{Gboolean, FALSE, TRUE};
use std::cell::RefCell;
use std::ffi::{c_int, c_uint, CStr};
use std::rc::Rc;

use crate::core::file_types::FILE_KIND_TEXT;

/// Private to this file (in the application's Ext)
struct PreviewState {
    path: Option<Vec<u8>>,
    name: Option<Vec<u8>>,
    kind: c_int,
    content_type: Option<Vec<u8>>,
    encoding: Option<&'static CStr>,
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
            path: None,
            name: None,
            kind: FILE_KIND_TEXT,
            content_type: None,
            encoding: None,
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

/// The state of app, None when it has none yet
fn state_of(app: App) -> Option<State> {
    app.ext.get()
}

/// f on the state of app, None when it has none yet
fn with_state<R>(app: App, f: impl FnOnce(&PreviewState) -> R) -> Option<R> {
    state_of(app).map(|s| f(&s.borrow()))
}

/// TRUE if app has a preview state (made on first change, until
/// preview_state_free())
pub fn preview_state_made(app: App) -> bool {
    state_of(app).is_some()
}

fn gbool(b: bool) -> Gboolean {
    if b {
        TRUE
    } else {
        FALSE
    }
}

/// The file shown in the preview, None for a folder, a summary or nothing
pub fn path(app: App) -> Option<Vec<u8>> {
    with_state(app, |s| s.path.clone()).flatten()
}

/// Whether path is the file shown in the preview
pub fn is_path(app: App, path: &[u8]) -> bool {
    with_state(app, |s| s.path.as_deref() == Some(path)).unwrap_or(false)
}

/// Show path (named name) in the preview; None path: no file
pub fn set_file(app: App, path: Option<&[u8]>, name: Option<&[u8]>) {
    let s = state_get(app);
    let mut s = s.borrow_mut();
    s.path = path.map(<[u8]>::to_vec);
    s.name = name.filter(|_| path.is_some()).map(<[u8]>::to_vec);
    s.from_editor = false;
}

/// The name of the file shown in the preview
pub fn name(app: App) -> Option<Vec<u8>> {
    with_state(app, |s| s.name.clone()).flatten()
}

/// The shown file was put there by an editor tab, not by the explorer's
/// selection: set after set_file(), which clears it
pub fn preview_state_from_editor(app: App) -> Gboolean {
    gbool(with_state(app, |s| s.from_editor).unwrap_or(false))
}

pub fn preview_state_set_from_editor(app: App) {
    state_get(app).borrow_mut().from_editor = true;
}

/// Kind of the shown file, detected from its content (from its name until read)
pub fn preview_state_kind(app: App) -> c_int {
    with_state(app, |s| s.kind).unwrap_or(FILE_KIND_TEXT)
}

/// GIO content type of the shown text, None until read
pub fn content_type(app: App) -> Option<Vec<u8>> {
    with_state(app, |s| s.content_type.clone()).flatten()
}

/// Text encoding of the shown file, None if not text
pub fn encoding(app: App) -> Option<&'static CStr> {
    with_state(app, |s| s.encoding).flatten()
}

/// Set the three above; true when one of them changed
pub fn set_detected(app: App, kind: c_int, encoding: Option<&'static CStr>, content_type: Option<&[u8]>) -> bool {
    let s = state_get(app);
    let mut s = s.borrow_mut();
    if s.kind == kind && s.encoding == encoding && s.content_type.as_deref() == content_type {
        return false;
    }
    s.content_type = content_type.map(<[u8]>::to_vec);
    s.kind = kind;
    s.encoding = encoding;
    true
}

/// FALSE = rendered preview (default), TRUE = raw text
pub fn preview_state_raw(app: App) -> Gboolean {
    gbool(with_state(app, |s| s.raw).unwrap_or(false))
}

pub fn preview_state_set_raw(app: App, raw: Gboolean) {
    state_get(app).borrow_mut().raw = raw != 0;
}

/// Image, PDF and slide zoom, relative to the fitted size (1.0 by default)
pub fn preview_state_zoom(app: App) -> f64 {
    with_state(app, |s| s.zoom).unwrap_or(1.0)
}

pub fn preview_state_set_zoom(app: App, zoom: f64) {
    state_get(app).borrow_mut().zoom = zoom;
}

/// TRUE when the preview shows the slides of a presentation (zoomable)
pub fn preview_state_slides(app: App) -> Gboolean {
    gbool(with_state(app, |s| s.slides).unwrap_or(false))
}

pub fn preview_state_set_slides(app: App, slides: Gboolean) {
    state_get(app).borrow_mut().slides = slides != 0;
}

/// Paged previews (mailbox messages): the page shown and the number of pages
/// after the first view (0: not paged); page is clamped to pages
pub fn preview_state_page(app: App) -> c_uint {
    with_state(app, |s| s.page).unwrap_or(0)
}

pub fn preview_state_pages(app: App) -> c_uint {
    with_state(app, |s| s.pages).unwrap_or(0)
}

pub fn preview_state_set_page(app: App, page: c_uint, pages: c_uint) {
    let s = state_get(app);
    let mut s = s.borrow_mut();
    s.pages = pages;
    s.page = page.min(pages);
}

pub fn preview_state_free(app: App) {
    drop(app.ext.take::<RefCell<PreviewState>>());
}
