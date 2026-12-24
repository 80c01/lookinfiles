//! Path of the value at the cursor of a data preview (preview/preview_location.rs):
//! PreviewDoc.paths ("$.servers[2].host" in JSON), followed as the cursor
//! moves: the preview bar shows it (APP_EVENT_PREVIEW_LOCATION when it
//! changes), y and Copy Path in the right-click menu copy it.

#![forbid(unsafe_code)]

use crate::core::app_events::APP_EVENT_PREVIEW_LOCATION;
use crate::core::app_events::{app_emit, notice};
use crate::core::app_types::App;
use crate::gettext::tr;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::preview::preview_doc::PreviewDoc;
use crate::preview::preview_state;
use gtk4::gdk;
use gtk4::glib::translate::IntoGlib;
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint, CString};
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

/// The state of app, if it has one
fn location_of(app: App) -> Option<Location> {
    app.ext.get()
}

/// TRUE if app has the state of the paths (made by
/// preview_location_shown(), until preview_location_free())
pub fn preview_location_made(app: App) -> bool {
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
    app_emit(app, APP_EVENT_PREVIEW_LOCATION);
}

fn update_current(app: App) {
    let Some(l) = location_of(app) else { return };
    if l.borrow().shown.is_none() {
        return;
    }
    let Some(buffer) = app.buffer.get() else { return };
    let offset = buffer.iter_at_mark(&buffer.get_insert()).offset();
    let path = l.borrow().path_at(offset).cloned();
    set_current(app, &l, path);
}

/// The path points of a document
fn doc_paths(doc: &PreviewDoc) -> Vec<(c_int, CString)> {
    doc.paths.iter().map(|p| (p.start, crate::glib::cstring(&p.path))).collect()
}

/// The preview now shows doc, the preview of the file at path (None:
/// something without paths)
pub fn preview_location_shown(app: App, doc: Option<&PreviewDoc>, path: Option<&[u8]>) {
    let l = location_get(app);
    {
        let mut l = l.borrow_mut();
        l.shown = None;
        l.shown_path = None;
    }
    let points = doc.map_or_else(Vec::new, doc_paths);
    let Some(path) = path.filter(|_| !points.is_empty()) else {
        set_current(app, &l, None);
        return;
    };
    {
        let mut l = l.borrow_mut();
        l.shown_path = Some(path.to_vec());
        l.shown = Some(points);
    }
    let Some(buffer) = app.buffer.get() else { return };
    let same = l.borrow().tracked.as_ref().and_then(|(b, _)| b.upgrade()).as_ref() == Some(&buffer);
    if !same {
        l.borrow_mut().untrack();
        let handler = buffer.connect_cursor_position_notify(move |_| {
            update_current(app)
        });
        l.borrow_mut().tracked = Some((buffer.downgrade(), handler));
    }
    update_current(app);
}

/// Path at the cursor of the file previewed now
pub fn preview_location_current(app: App) -> Option<Vec<u8>> {
    let l = location_of(app)?;
    let previewed = preview_state::path(app);
    let l = l.borrow();
    if l.shown.is_none() || l.shown_path != previewed {
        return None;
    }
    l.current.as_ref().map(|c| c.to_bytes().to_vec())
}

/// Copy the path at the cursor to the clipboard (with a notice); FALSE if
/// there is none
pub fn preview_location_copy(app: App) -> Gboolean {
    let Some(path) = preview_location_current(app) else { return FALSE };
    let Some(view) = app.text_view.get() else { return FALSE };
    view.clipboard().set_text(&String::from_utf8_lossy(&path));
    // TRANSLATORS: %s is the path of a JSON value ("$.servers[2].host")
    notice(app, Some(&crate::glib::printf_s(&tr("Copied %s"), &path)), false);
    TRUE
}

/// y in the preview; TRUE when handled (a path was copied)
pub fn preview_location_key(app: App, keyval: c_uint, state: c_uint) -> Gboolean {
    {
        let mods = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK;
        if keyval != gdk::Key::y.into_glib() || (state & mods.bits()) != 0 {
            return FALSE;
        }
        preview_location_copy(app)
    }
}

pub fn preview_location_free(app: App) {
    let Some(l) = app.ext.take::<RefCell<PreviewLocation>>() else { return };
    l.borrow_mut().untrack();
}
