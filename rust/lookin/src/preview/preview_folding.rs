//! Folding of the structured previews that record fold points
//! (preview/preview_folding.rs; PreviewDoc.folds: JSON objects and
//! arrays...). The fold state is kept per file for the session; Tab folds or
//! opens the block at the cursor (the enclosing one from a line of values),
//! Shift+Tab cycles the level: the outer members only, two levels,
//! everything open. Each change builds the preview again with the new state
//! (AppEvent::PreviewStale) and keeps the cursor on the block, at the same
//! height in the view.

#![forbid(unsafe_code)]

use crate::core::app_events::app_emit;
use crate::core::app_events::AppEvent;
use crate::core::app_types::{App, Preview};
use crate::markup::html_tags::{tag_make, TagVal::S};
use crate::preview::preview_doc::PREVIEW_FOLD_AUTO;
use crate::preview::preview_doc::{OwnedFold, PreviewDoc, PreviewFold};
use gtk4::gdk;
use gtk4::gdk::{Key, ModifierType};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

const PREVIEW_FOLD_OPEN: i32 = i32::MAX;
/// PREVIEW_FOLD_MARK_OPEN (▾), PREVIEW_FOLD_MARK_CLOSED (▸)
const MARK_OPEN: char = '\u{25BE}';
const MARK_CLOSED: char = '\u{25B8}';

/// A fold point of the preview on screen
struct Point {
    start: i32,
    end: i32,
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
    fn fold_at(&self, offset: i32) -> Option<&Point> {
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

type Folding = Rc<RefCell<PreviewFolding>>;

impl Preview {
    /// The state of app, created on first use
    fn folding_get(&self) -> Folding {
        self.ext.get_or_init()
    }

    /// The state of app, if made
    fn folding_of(&self) -> Option<Folding> {
        self.ext.get()
    }

    /// TRUE if app has the state of the folding (made by Preview::folding_shown(),
    /// until Preview::folding_free())
    pub fn folding_made(&self) -> bool {
        self.folding_of().is_some()
    }

    /// A copy of the fold state of a file for the preview worker, None if it
    /// was never changed
    pub fn folding_state(&self, path: &[u8]) -> Option<PreviewFold> {
        let f = self.folding_of()?;
        let f = f.borrow();
        f.files.get(path).map(|fold| fold.get().clone())
    }
}

impl PreviewFolding {
    /// The start of the first of the focus blocks still shown, and the height
    /// of the cursor in the view
    fn focus_target(&self) -> Option<(i32, f64)> {
        let shown = self.shown.as_deref().unwrap_or_default();
        for id in self.focus.as_deref().unwrap_or_default() {
            let Some(point) = shown.iter().find(|p| p.id == *id) else { continue };
            return Some((point.start, self.focus_align));
        }
        None
    }
}

/// Put the cursor at start, at the height align in the view
fn restore_focus(buffer: &gtk4::TextBuffer, view: &gtk4::TextView, start: i32, align: f64) {
    let iter = buffer.iter_at_offset(start);
    buffer.place_cursor(&iter);
    view.scroll_to_mark(&buffer.get_insert(), 0.0, true, 0.0, align);
}

impl Preview {
    /// Highlight the line of the cursor and the block Tab acts on from it
    fn update_marks(&self) {
        {
            let Some(cell) = self.folding_of() else { return };
            {
                let f = cell.borrow();
                if f.shown.is_none() && !f.marked {
                    return;
                }
            }
            let buffer = self.shown_buffer();
            let scope = tag_make(&buffer, "fold_scope", true, &[("paragraph-background", S("@bg_block"))]);
            let line = tag_make(&buffer, "fold_cursor_line", true, &[("paragraph-background", S("@bg_hover"))]);
            let (start, end) = buffer.bounds();
            buffer.remove_tag(&scope, &start, &end);
            buffer.remove_tag(&line, &start, &end);
            let shown = {
                let mut f = cell.borrow_mut();
                f.marked = false;
                f.shown.is_some()
            };
            if !shown {
                return;
            }
            let mut start = buffer.iter_at_mark(&buffer.get_insert());
            start.set_line_offset(0);
            let point = cell.borrow().fold_at(start.offset()).map(|p| (p.start, p.end));
            if let Some((first, last)) = point {
                let first = buffer.iter_at_offset(first);
                let last = buffer.iter_at_offset(last);
                buffer.apply_tag(&scope, &first, &last);
            }
            let mut end = start;
            end.forward_to_line_end();
            line.set_priority(buffer.tag_table().size() - 1);
            buffer.apply_tag(&line, &start, &end);
            cell.borrow_mut().marked = true;
        }
    }
}

/// The fold points of a document
fn doc_folds(doc: &PreviewDoc) -> Vec<Point> {
    doc.folds.iter().map(|p| Point { start: p.start, end: p.end, id: p.id.clone().unwrap_or_default() }).collect()
}

impl Preview {
    /// The preview now shows doc, the preview of the file at path (None:
    /// something without fold points): its blocks are what Tab acts on; after
    /// a fold change, the cursor goes back to the block it was on
    pub fn folding_shown(&'static self, doc: Option<&PreviewDoc>, path: Option<&[u8]>) {
        let cell = self.folding_get();
        {
            let mut f = cell.borrow_mut();
            f.shown = None;
            f.shown_path = None;
        }
        let points = doc.map_or_else(Vec::new, doc_folds);
        let Some(path) = path.filter(|_| !points.is_empty()) else {
            if self.buffer.is_set() {
                self.update_marks();
            }
            return;
        };
        let (buffer, view) = (self.shown_buffer(), self.shown_view());
        let target = {
            let mut f = cell.borrow_mut();
            f.shown_path = Some(path.to_vec());
            f.shown = Some(points);
            let target = if f.focus.is_some() && f.focus_path == f.shown_path { f.focus_target() } else { None };
            f.focus = None;
            f.focus_path = None;
            target
        };
        // (moving the cursor runs Preview::update_marks(): no borrow held)
        if let Some((start, align)) = target {
            restore_focus(&buffer, &view, start, align);
        }
        let same = cell.borrow().tracked.as_ref().and_then(|(b, _)| b.upgrade()).as_ref() == Some(&buffer);
        if !same {
            cell.borrow_mut().untrack();
            let handler = buffer.connect_cursor_position_notify(move |_| self.update_marks());
            cell.borrow_mut().tracked = Some((buffer.downgrade(), handler));
        }
        self.update_marks();
    }

    /// A fold change of the file at path is being built: the cursor will go
    /// back to its block
    pub fn folding_restoring(&self, path: Option<&[u8]>) -> bool {
        self.folding_of().is_some_and(|f| {
            let f = f.borrow();
            f.focus.is_some() && f.focus_path.as_deref() == path
        })
    }
}

/// Remember the blocks at the cursor and its height, for after the rebuild
fn keep_focus(buffer: &gtk4::TextBuffer, view: &gtk4::TextView, f: &mut PreviewFolding, offset: i32) {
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
fn next_level(level: i32) -> i32 {
    match level {
        1 => 2,
        2 => PREVIEW_FOLD_OPEN,
        _ => 1,
    }
}

impl Preview {
    /// The fold points of the preview on screen, if it is the file previewed
    fn shown_folding(&self) -> Option<Folding> {
        let cell = self.folding_of()?;
        let previewed = self.path();
        let shown = {
            let f = cell.borrow();
            f.shown.is_some() && f.shown_path == previewed
        };
        shown.then_some(cell)
    }
}

/// Fold or open the block starting at start (id), keeping the cursor on it
fn toggle_point(app: App, cell: &Folding, start: i32, id: &[u8]) {
    {
        let (buffer, view) = (app.preview.shown_buffer(), app.preview.shown_view());
        {
            let mut f = cell.borrow_mut();
            f.shown_fold().toggle(id);
            keep_focus(&buffer, &view, &mut f, start);
        }
        app_emit(app, AppEvent::PreviewStale);
    }
}

/// Click at (x, y) in the preview (widget coordinates): on the twisty of a
/// block (PREVIEW_FOLD_MARK_*), folds or opens it; true when handled
pub fn preview_folding_click(app: App, x: f64, y: f64) -> bool {
    let Some(f) = app.preview.shown_folding() else { return false };
    let view = app.preview.shown_view();
    let (bx, by) = view.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32);
    let Some(mut iter) = view.iter_at_location(bx, by) else { return false };
    let c = iter.char();
    if c != MARK_OPEN && c != MARK_CLOSED {
        return false;
    }
    iter.set_line_offset(0);
    let offset = iter.offset();
    let point = f.borrow().fold_at(offset).filter(|p| p.start == offset).map(|p| p.id.clone());
    let Some(id) = point else {
        return false; // a twisty in the text, not on the first line of a block
    };
    toggle_point(app, &f, offset, &id);
    true
}

/// Tab / Shift+Tab in the preview; true when handled (the preview shows fold
/// points)
pub fn preview_folding_key(app: App, keyval: Key, state: ModifierType) -> bool {
    let Some(f) = app.preview.shown_folding() else { return false };
    if state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK) {
        return false;
    }
    let tab = keyval == gdk::Key::Tab || keyval == gdk::Key::KP_Tab;
    let back = keyval == gdk::Key::ISO_Left_Tab || (tab && state.contains(gdk::ModifierType::SHIFT_MASK));
    if !back && !tab {
        return false;
    }
    let buffer = app.preview.shown_buffer();
    let mut iter = buffer.iter_at_mark(&buffer.get_insert());
    iter.set_line_offset(0); // blocks start at the start of their line
    let offset = iter.offset();
    let point = f.borrow().fold_at(offset).map(|p| (p.start, p.id.clone()));
    if !back {
        // (not in a block: the header line)
        if let Some((start, id)) = point {
            toggle_point(app, &f, start, &id);
        }
        return true;
    }
    let view = app.preview.shown_view();
    {
        let mut f = f.borrow_mut();
        let fold = f.shown_fold();
        let level = next_level(fold.get().level);
        fold.set_level(level);
        keep_focus(&buffer, &view, &mut f, offset);
    }
    app_emit(app, AppEvent::PreviewStale);
    true
}

impl Preview {
    pub fn folding_free(&self) {
        let Some(f) = self.ext.take::<RefCell<PreviewFolding>>() else { return };
        f.borrow_mut().untrack();
    }
}
