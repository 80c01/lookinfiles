//! Folding of the structured previews that record fold points
//! (preview/preview_folding.rs; PreviewDoc.folds: JSON objects and
//! arrays...). The fold state is kept per file for the session; Tab folds or
//! opens the block at the cursor (the enclosing one from a line of values),
//! Shift+Tab cycles the level: the outer members only, two levels,
//! everything open. Each change builds the preview again with the new state
//! (APP_EVENT_PREVIEW_STALE) and keeps the cursor on the block, at the same
//! height in the view.

use crate::core::app_events::app_emit;
use crate::core::app_events::APP_EVENT_PREVIEW_STALE;
use crate::core::app_types::AppData;
use crate::glib::cstr;
use crate::markup::html_tags::{tag_make, TagVal::S};
use crate::preview::preview_doc::PREVIEW_FOLD_AUTO;
use crate::preview::preview_doc::{OwnedFold, PreviewDoc, PreviewFold, PreviewFoldPoint};
use crate::preview::preview_state::preview_state_path;
use gtk4::gdk;
use gtk4::glib::translate::{from_glib_none, IntoGlib};
use gtk4::prelude::*;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint};
use std::ptr::null_mut;

type Gboolean = gtk4::glib::ffi::gboolean;

const PREVIEW_FOLD_OPEN: c_int = c_int::MAX;
/// PREVIEW_FOLD_MARK_OPEN (▾), PREVIEW_FOLD_MARK_CLOSED (▸)
const MARK_OPEN: char = '\u{25BE}';
const MARK_CLOSED: char = '\u{25B8}';

/// A fold point of the preview on screen
struct Point {
    start: c_int,
    end: c_int,
    id: Vec<u8>,
}

#[derive(Default)]
struct PreviewFolding {
    /// The fold states changed by hand, by path
    files: HashMap<Vec<u8>, OwnedFold>,
    /// File whose blocks are in shown
    shown_path: Option<Vec<u8>>,
    /// Fold points of the preview on screen
    shown: Option<Vec<Point>>,
    /// File of the fold change being built
    focus_path: Option<Vec<u8>>,
    /// Ids of the blocks at the cursor, innermost first
    focus: Option<Vec<Vec<u8>>>,
    /// Height of the cursor line in the view, 0 (top) to 1
    focus_align: f64,
    /// Buffer whose cursor is followed, and its handler
    tracked: Option<(gtk4::glib::WeakRef<gtk4::TextBuffer>, gtk4::glib::SignalHandlerId)>,
    /// The cursor line and its block are highlighted
    marked: bool,
}

impl PreviewFolding {
    /// The innermost block holding offset (preview_doc_fold_at())
    fn fold_at(&self, offset: c_int) -> Option<&Point> {
        let mut best: Option<&Point> = None;
        for p in self.shown.as_deref().unwrap_or_default() {
            if offset >= p.start && offset <= p.end && best.is_none_or(|b| p.start > b.start) {
                best = Some(p);
            }
        }
        best
    }

    /// The fold state of the file shown, created on the first change
    fn shown_fold(&mut self) -> &mut OwnedFold {
        let path = self.shown_path.clone().unwrap_or_default();
        self.files.entry(path).or_insert_with(|| OwnedFold::new(PREVIEW_FOLD_AUTO))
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

/// # Safety
/// `app` the application's data.
unsafe fn folding_get<'a>(app: *mut AppData) -> &'a mut PreviewFolding {
    if (*app).preview_folding.is_null() {
        (*app).preview_folding = Box::into_raw(Box::<PreviewFolding>::default()).cast();
    }
    &mut *(*app).preview_folding.cast::<PreviewFolding>()
}

/// # Safety
/// `app` NULL or the application's data.
unsafe fn folding_of<'a>(app: *mut AppData) -> Option<&'a mut PreviewFolding> {
    if app.is_null() {
        return None;
    }
    (*app).preview_folding.cast::<PreviewFolding>().as_mut()
}

/// The buffer and view of the preview
///
/// # Safety
/// `app` the application's data.
unsafe fn buffer_of(app: *mut AppData) -> gtk4::TextBuffer {
    from_glib_none((*app).buffer.cast::<gtk4::ffi::GtkTextBuffer>())
}

/// # Safety
/// `app` the application's data.
unsafe fn view_of(app: *mut AppData) -> gtk4::TextView {
    from_glib_none((*app).text_view.cast::<gtk4::ffi::GtkTextView>())
}

/// A copy of the fold state of a file for the preview worker (free with
/// preview_fold_free()), NULL if it was never changed
///
/// # Safety
/// `app` NULL or the application's data; path NULL or a string.
pub unsafe extern "C" fn preview_folding_state(app: *mut AppData, path: *const c_char) -> *mut PreviewFold {
    let (Some(f), Some(path)) = (folding_of(app), cstr(path)) else { return null_mut() };
    f.files.get(path).map_or(null_mut(), OwnedFold::copy_raw)
}

/// Put the cursor on the first of the focus blocks still shown
fn restore_focus(buffer: &gtk4::TextBuffer, view: &gtk4::TextView, f: &PreviewFolding) {
    let shown = f.shown.as_deref().unwrap_or_default();
    for id in f.focus.as_deref().unwrap_or_default() {
        let Some(point) = shown.iter().find(|p| p.id == *id) else { continue };
        let iter = buffer.iter_at_offset(point.start);
        buffer.place_cursor(&iter);
        view.scroll_to_mark(&buffer.get_insert(), 0.0, true, 0.0, f.focus_align);
        return;
    }
}

/// Highlight the line of the cursor and the block Tab acts on from it
///
/// # Safety
/// `app` NULL or the application's data.
unsafe fn update_marks(app: *mut AppData) {
    let Some(f) = folding_of(app) else { return };
    if f.shown.is_none() && !f.marked {
        return;
    }
    let buffer = buffer_of(app);
    let scope = tag_make(&buffer, c"fold_scope", true, &[(c"paragraph-background", S(c"@bg_block"))]);
    let line = tag_make(&buffer, c"fold_cursor_line", true, &[(c"paragraph-background", S(c"@bg_hover"))]);
    let (start, end) = buffer.bounds();
    buffer.remove_tag(&scope, &start, &end);
    buffer.remove_tag(&line, &start, &end);
    f.marked = false;
    if f.shown.is_none() {
        return;
    }
    let mut start = buffer.iter_at_mark(&buffer.get_insert());
    start.set_line_offset(0);
    if let Some(point) = f.fold_at(start.offset()) {
        let first = buffer.iter_at_offset(point.start);
        let last = buffer.iter_at_offset(point.end);
        buffer.apply_tag(&scope, &first, &last);
    }
    let mut end = start;
    end.forward_to_line_end();
    line.set_priority(buffer.tag_table().size() - 1);
    buffer.apply_tag(&line, &start, &end);
    f.marked = true;
}

/// The fold points of a document
///
/// # Safety
/// `doc` a PreviewDoc.
unsafe fn doc_folds(doc: *const PreviewDoc) -> Vec<Point> {
    crate::glib::array_items::<PreviewFoldPoint>((*doc).folds.cast())
        .iter()
        .map(|p| Point { start: p.start, end: p.end, id: cstr(p.id).unwrap_or_default().to_vec() })
        .collect()
}

/// The preview now shows doc, the preview of the file at path (NULL:
/// something without fold points): its blocks are what Tab acts on; after
/// a fold change, the cursor goes back to the block it was on
///
/// # Safety
/// `app` the application's data; doc NULL or a document; path NULL or a
/// string.
pub unsafe extern "C" fn preview_folding_shown(app: *mut AppData, doc: *const PreviewDoc, path: *const c_char) {
    let f = folding_get(app);
    f.shown = None;
    f.shown_path = None;
    let points = if doc.is_null() { Vec::new() } else { doc_folds(doc) };
    let Some(path) = cstr(path).filter(|_| !points.is_empty()) else {
        if !(*app).buffer.is_null() {
            update_marks(app);
        }
        return;
    };
    f.shown_path = Some(path.to_vec());
    f.shown = Some(points);
    let (buffer, view) = (buffer_of(app), view_of(app));
    if f.focus.is_some() && f.focus_path == f.shown_path {
        restore_focus(&buffer, &view, f);
    }
    f.focus = None;
    f.focus_path = None;
    if f.tracked.as_ref().and_then(|(b, _)| b.upgrade()).as_ref() != Some(&buffer) {
        f.untrack();
        // (the application outlives its buffers)
        let handler = buffer.connect_cursor_position_notify(move |_| {
            // SAFETY: the application's data, alive while its buffer is
            unsafe { update_marks(app) }
        });
        f.tracked = Some((buffer.downgrade(), handler));
    }
    update_marks(app);
}

/// A fold change of the file at path is being built: the cursor will go
/// back to its block
///
/// # Safety
/// `app` NULL or the application's data; path NULL or a string.
pub unsafe extern "C" fn preview_folding_restoring(app: *mut AppData, path: *const c_char) -> Gboolean {
    folding_of(app).is_some_and(|f| f.focus.is_some() && f.focus_path.as_deref() == cstr(path)) as Gboolean
}

/// Remember the blocks at the cursor and its height, for after the rebuild
fn keep_focus(buffer: &gtk4::TextBuffer, view: &gtk4::TextView, f: &mut PreviewFolding, offset: c_int) {
    let mut focus = Vec::new();
    let shown = f.shown.as_deref().unwrap_or_default();
    let mut point = f.fold_at(offset);
    while let Some(p) = point {
        focus.push(p.id.clone());
        // The next enclosing block starts before this one
        let mut outer: Option<&Point> = None;
        for q in shown {
            if q.start < p.start && q.end >= p.end && outer.is_none_or(|o| q.start > o.start) {
                outer = Some(q);
            }
        }
        point = outer;
    }
    f.focus = Some(focus);
    f.focus_path = f.shown_path.clone();

    let iter = buffer.iter_at_offset(offset);
    let visible = view.visible_rect();
    let line = view.iter_location(&iter);
    f.focus_align = if visible.height() > 0 {
        ((line.y() - visible.y()) as f64 / visible.height() as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
}

/// Shift+Tab: outer members only, two levels, everything open
fn next_level(level: c_int) -> c_int {
    match level {
        1 => 2,
        2 => PREVIEW_FOLD_OPEN,
        _ => 1,
    }
}

/// The fold points of the preview on screen, if it is the file previewed
///
/// # Safety
/// `app` NULL or the application's data.
unsafe fn shown_folding<'a>(app: *mut AppData) -> Option<&'a mut PreviewFolding> {
    let f = folding_of(app)?;
    (f.shown.is_some() && f.shown_path.as_deref() == cstr(preview_state_path(app))).then_some(f)
}

/// Fold or open the block starting at start (id), keeping the cursor on it
///
/// # Safety
/// `app` the application's data, its state f.
unsafe fn toggle_point(app: *mut AppData, f: &mut PreviewFolding, start: c_int, id: &[u8]) {
    f.shown_fold().toggle(id);
    keep_focus(&buffer_of(app), &view_of(app), f, start);
    app_emit(app, APP_EVENT_PREVIEW_STALE);
}

/// Click at (x, y) in the preview (widget coordinates): on the twisty of a
/// block (PREVIEW_FOLD_MARK_*), folds or opens it; TRUE when handled
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn preview_folding_click(app: *mut AppData, x: f64, y: f64) -> Gboolean {
    let Some(f) = shown_folding(app) else { return 0 };
    let view = view_of(app);
    let (bx, by) = view.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as c_int, y as c_int);
    let Some(mut iter) = view.iter_at_location(bx, by) else { return 0 };
    let c = iter.char();
    if c != MARK_OPEN && c != MARK_CLOSED {
        return 0;
    }
    iter.set_line_offset(0);
    let offset = iter.offset();
    let Some(point) = f.fold_at(offset).filter(|p| p.start == offset) else {
        return 0; // a twisty in the text, not on the first line of a block
    };
    let id = point.id.clone();
    toggle_point(app, f, offset, &id);
    1
}

/// Tab / Shift+Tab in the preview; TRUE when handled (the preview shows fold
/// points)
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn preview_folding_key(app: *mut AppData, keyval: c_uint, state: gdk::ffi::GdkModifierType)
                                             -> Gboolean {
    let Some(f) = shown_folding(app) else { return 0 };
    let state = gdk::ModifierType::from_bits_truncate(state);
    if state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK) {
        return 0;
    }
    let tab = keyval == gdk::Key::Tab.into_glib() || keyval == gdk::Key::KP_Tab.into_glib();
    let back = keyval == gdk::Key::ISO_Left_Tab.into_glib() || (tab && state.contains(gdk::ModifierType::SHIFT_MASK));
    if !back && !tab {
        return 0;
    }
    let buffer = buffer_of(app);
    let mut iter = buffer.iter_at_mark(&buffer.get_insert());
    iter.set_line_offset(0); // blocks start at the start of their line
    let offset = iter.offset();
    let point = f.fold_at(offset).map(|p| (p.start, p.id.clone()));
    if !back {
        // (not in a block: the header line)
        if let Some((start, id)) = point {
            toggle_point(app, f, start, &id);
        }
        return 1;
    }
    let fold = f.shown_fold();
    let level = next_level(fold.get().level);
    fold.set_level(level);
    keep_focus(&buffer, &view_of(app), f, offset);
    app_emit(app, APP_EVENT_PREVIEW_STALE);
    1
}

/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn preview_folding_free(app: *mut AppData) {
    if folding_of(app).is_none() {
        return;
    }
    let mut f = Box::from_raw((*app).preview_folding.cast::<PreviewFolding>());
    (*app).preview_folding = null_mut();
    f.untrack();
}
