//! Path of the value at the cursor of a data preview (preview/preview_location.rs):
//! PreviewDoc.paths ("$.servers[2].host" in JSON), followed as the cursor
//! moves: the preview bar shows it (APP_EVENT_PREVIEW_LOCATION when it
//! changes), y and Copy Path in the right-click menu copy it.

use crate::core::app_events::APP_EVENT_PREVIEW_LOCATION;
use crate::core::app_events::{app_emit, app_notice};
use crate::core::app_types::{App, app_static, AppData};
use crate::gettext::tr;
use crate::glib::{cstr, Gboolean, FALSE, TRUE};
use crate::preview::preview_doc::PreviewDoc;
use crate::preview::preview_state::preview_state_path;
use gtk4::gdk;
use gtk4::glib::translate::{from_glib_none, IntoGlib};
use gtk4::prelude::*;
use std::ffi::{c_char, c_int, c_uint, CString};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Default)]
struct PreviewLocation {
    /// File whose paths are in shown
    shown_path: Option<Vec<u8>>,
    /// Path points of the preview on screen: where each starts, its path
    /// (sorted by start, as the document has them)
    shown: Option<Vec<(c_int, CString)>>,
    /// Path at the cursor
    current: Option<CString>,
    /// Buffer whose cursor is followed, and its handler
    tracked: Option<(gtk4::glib::WeakRef<gtk4::TextBuffer>, gtk4::glib::SignalHandlerId)>,
}

impl PreviewLocation {
    /// The path of the last point starting at offset or before
    fn path_at(&self, offset: c_int) -> Option<&CString> {
        let points = self.shown.as_ref()?;
        let after = points.partition_point(|(start, _)| *start <= offset);
        after.checked_sub(1).map(|i| &points[i].1)
    }

    /// Stop following the cursor of the buffer
    fn untrack(&mut self) {
        if let Some((buffer, handler)) = self.tracked.take() {
            if let Some(buffer) = buffer.upgrade() {
                buffer.disconnect(handler);
            }
        }
    }
}

type Location = Rc<RefCell<PreviewLocation>>;

/// The state of app, made on first use
fn location_get(app: App) -> Location {
    app.ext.get_or_init()
}

/// The state of app, if it has one (app NULL: none)
fn location_of(app: App) -> Option<Location> {
    app.ext.get()
}

/// TRUE if app has the state of the paths (made by
/// preview_location_shown(), until preview_location_free())
pub fn preview_location_made(app: *mut AppData) -> bool {
    let app = app_static(app);
    location_of(app).is_some()
}

/// Set the path at the cursor; the preview bar follows
///
/// # Safety
/// `app` the application's data, its state l.
fn set_current(app: App, l: &Location, path: Option<CString>) {
    {
        let mut l = l.borrow_mut();
        if path == l.current {
            return;
        }
        l.current = path;
    }
    app_emit(app.as_raw(), APP_EVENT_PREVIEW_LOCATION);
}

/// # Safety
/// `app` the application's data.
unsafe fn update_current(app: App) {
    let Some(l) = location_of(app) else { return };
    if l.borrow().shown.is_none() {
        return;
    }
    let buffer: gtk4::TextBuffer = from_glib_none(app.buffer.ptr().cast::<gtk4::ffi::GtkTextBuffer>());
    let offset = buffer.iter_at_mark(&buffer.get_insert()).offset();
    let path = l.borrow().path_at(offset).cloned();
    set_current(app, &l, path);
}

/// The path points of a document
fn doc_paths(doc: &PreviewDoc) -> Vec<(c_int, CString)> {
    doc.paths.iter().map(|p| (p.start, crate::glib::cstring(&p.path))).collect()
}

/// The preview now shows doc, the preview of the file at path (NULL:
/// something without paths)
///
/// # Safety
/// `app` the application's data; path NULL or a C string.
pub unsafe fn preview_location_shown(app: *mut AppData, doc: Option<&PreviewDoc>, path: *const c_char) {
    let app = app_static(app);
    let l = location_get(app);
    {
        let mut l = l.borrow_mut();
        l.shown = None;
        l.shown_path = None;
    }
    let points = doc.map_or_else(Vec::new, doc_paths);
    let Some(path) = cstr(path).filter(|_| !points.is_empty()) else {
        set_current(app, &l, None);
        return;
    };
    {
        let mut l = l.borrow_mut();
        l.shown_path = Some(path.to_vec());
        l.shown = Some(points);
    }
    let buffer: gtk4::TextBuffer = from_glib_none(app.buffer.ptr().cast::<gtk4::ffi::GtkTextBuffer>());
    let same = l.borrow().tracked.as_ref().and_then(|(b, _)| b.upgrade()).as_ref() == Some(&buffer);
    if !same {
        l.borrow_mut().untrack();
        // (the application outlives its buffers)
        let app = app;
        let handler = buffer.connect_cursor_position_notify(move |_| {
            // SAFETY: the application's data, alive while its buffer is
            unsafe { update_current(app) }
        });
        l.borrow_mut().tracked = Some((buffer.downgrade(), handler));
    }
    update_current(app);
}

/// Path at the cursor of the file previewed now, or NULL
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn preview_location_current(app: *mut AppData) -> *const c_char {
    if app.is_null() {
        return std::ptr::null();
    }
    let app = app_static(app);
    let Some(l) = location_of(app) else { return std::ptr::null() };
    let previewed = cstr(preview_state_path(app)).map(<[u8]>::to_vec);
    let l = l.borrow();
    if l.shown.is_none() || l.shown_path != previewed {
        return std::ptr::null();
    }
    // (kept by the state until the path at the cursor changes)
    l.current.as_ref().map_or(std::ptr::null(), |c| c.as_ptr())
}

/// Copy the path at the cursor to the clipboard (with a notice); FALSE if
/// there is none
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn preview_location_copy(app: *mut AppData) -> Gboolean {
    let app = app_static(app);
    let Some(path) = cstr(preview_location_current(app.as_raw())).map(<[u8]>::to_vec) else { return FALSE };
    let view: gtk4::Widget = from_glib_none(app.text_view.ptr().cast::<gtk4::ffi::GtkWidget>());
    view.clipboard().set_text(&String::from_utf8_lossy(&path));
    // TRANSLATORS: %s is the path of a JSON value ("$.servers[2].host")
    let notice = crate::glib::cstring(&crate::glib::printf_s(&tr("Copied %s"), &path));
    app_notice(app.as_raw(), notice.as_ptr(), FALSE);
    TRUE
}

/// y in the preview; TRUE when handled (a path was copied)
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn preview_location_key(app: *mut AppData, keyval: c_uint, state: c_uint) -> Gboolean {
    let mods = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK;
    if keyval != gdk::Key::y.into_glib() || (state & mods.bits()) != 0 {
        return FALSE;
    }
    preview_location_copy(app)
}

/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn preview_location_free(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let Some(l) = app_static(app).ext.take::<RefCell<PreviewLocation>>() else { return };
    l.borrow_mut().untrack();
}
