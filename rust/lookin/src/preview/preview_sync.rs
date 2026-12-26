//! The preview kept on the line being edited (preview/preview_sync.rs).
//! A file shown again (saved, changed on disk, re-rendered after a fold or
//! m) keeps the line at the top of the view instead of going back to the
//! start; the preview of a file open in an editor follows the editor's
//! cursor, its line shown at the height of the cursor in the editor.
//! Rendered documents map their source lines (MdOut.sources), text
//! previews are shown line by line, other previews keep their offset.

#![forbid(unsafe_code)]

use crate::core::app_types::Tab;
use crate::core::app_types::{App, EditorTab, Preview};
use crate::markup::md_out::{md_source_line, md_source_offset, MdOut, MdSource};
use crate::preview::preview_state::{self, preview_state_page};
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const SYNC_MARK: &str = "preview-sync";
/// Frames the view is kept on the line while the new preview is laid out
const SETTLE_FRAMES: i32 = 60;
/// Height in the view of a line asked for (Preview::sync_goto_line())
const GOTO_ALIGN: f64 = 0.3;

struct PreviewSync {
    /// File in the preview
    path: RefCell<Option<Vec<u8>>>,
    /// Its page (mailbox messages)
    page: Cell<u32>,
    /// MdSource of a rendered document, or None
    sources: RefCell<Option<Vec<MdSource>>>,
    /// Text shown line by line from this buffer line, or -1
    first_line: Cell<i32>,
    /// The view goes back to a line once shown
    keep: Cell<bool>,
    /// The place below is kept for the next preview of path
    restore: Cell<bool>,
    /// Source line at the top of the view, if any
    restore_line: Cell<Option<i32>>,
    /// Else the offset at the top
    restore_offset: Cell<i32>,
    /// Pixels from the top of that line to the top of the view
    restore_delta: Cell<i32>,
    /// Scroll once the new preview is in the buffer
    idle: RefCell<Option<glib::SourceId>>,
    /// Or at the next frame, if it comes first
    shown_tick: RefCell<Option<gtk4::TickCallbackId>>,
    /// Tick callback keeping the view on the line
    settle_tick: RefCell<Option<gtk4::TickCallbackId>>,
    /// And its "layout" handler, placing it before paint; the flag tells
    /// whether the handler is still connected
    settle_clock: RefCell<Option<(gtk4::gdk::FrameClock, glib::SignalHandlerId, Rc<Cell<bool>>)>>,
    /// Height of the line in the view
    settle_align: Cell<f64>,
    /// Or pixels of it above the top of the view (-1: align)
    settle_delta: Cell<i32>,
    /// Document height at the last frame
    settle_upper: Cell<f64>,
    /// Frames left, and frames with the height unchanged
    settle_frames: Cell<i32>,
    settle_stable: Cell<i32>,
    /// Offset last scrolled to for the editor's cursor
    synced_offset: Cell<i32>,
    /// Editor buffer of path whose cursor is followed
    tracked: RefCell<Option<(glib::WeakRef<gtk4::TextBuffer>, glib::SignalHandlerId)>>,
    /// Window whose focus is watched
    window: RefCell<Option<(glib::WeakRef<gtk4::Window>, glib::SignalHandlerId)>>,
    /// The next load of this file opens on goto_line
    goto_path: RefCell<Option<Vec<u8>>>,
    /// Source line, -1: none
    goto_line: Cell<i32>,
    /// The load under way opens on goto_line
    goto_load: Cell<bool>,
    /// Scroll there once the preview is in the buffer
    goto_scroll: Cell<bool>,
}

impl PreviewSync {
    fn new() -> PreviewSync {
        PreviewSync {
            path: RefCell::new(None),
            page: Cell::new(0),
            sources: RefCell::new(None),
            first_line: Cell::new(-1),
            keep: Cell::new(false),
            restore: Cell::new(false),
            restore_line: Cell::new(None),
            restore_offset: Cell::new(0),
            restore_delta: Cell::new(0),
            idle: RefCell::new(None),
            shown_tick: RefCell::new(None),
            settle_tick: RefCell::new(None),
            settle_clock: RefCell::new(None),
            settle_align: Cell::new(0.0),
            settle_delta: Cell::new(0),
            settle_upper: Cell::new(0.0),
            settle_frames: Cell::new(0),
            settle_stable: Cell::new(0),
            synced_offset: Cell::new(-1),
            tracked: RefCell::new(None),
            window: RefCell::new(None),
            goto_path: RefCell::new(None),
            goto_line: Cell::new(-1),
            goto_load: Cell::new(false),
            goto_scroll: Cell::new(false),
        }
    }

    fn tracked_buffer(&self) -> Option<gtk4::TextBuffer> {
        self.tracked.borrow().as_ref().and_then(|(b, _)| b.upgrade())
    }

    /// Whether path is the file in the preview
    fn is_path(&self, path: Option<&[u8]>) -> bool {
        self.path.borrow().as_deref() == path
    }
}

impl Default for PreviewSync {
    fn default() -> Self {
        PreviewSync::new()
    }
}

impl Preview {
    /// The state of app, made on first use
    fn sync_get(&self) -> Rc<PreviewSync> {
        self.ext.get_or_init()
    }

    /// The state of app, if made
    fn sync_of(&self) -> Option<Rc<PreviewSync>> {
        self.ext.get()
    }

    /// true if app has the state of the sync (made on first use, until
    /// Preview::sync_free())
    pub fn sync_made(&self) -> bool {
        self.sync_of().is_some()
    }

    /// The preview's text view, None when it has none (tests)
    fn text_view_opt(&self) -> Option<gtk4::TextView> {
        (self.text_view.is_set()).then(|| self.shown_view())
    }
}

/// The iterator at offset, at line, as GTK clamps them
fn iter_at_offset(buffer: &gtk4::TextBuffer, offset: i32) -> gtk4::TextIter {
    buffer.iter_at_offset(offset)
}

fn iter_at_line(buffer: &gtk4::TextBuffer, line: i32) -> gtk4::TextIter {
    // A line past the end: the end of the buffer
    buffer.iter_at_line(line).unwrap_or_else(|| buffer.end_iter())
}

impl Preview {
    /// Offset in the preview of source line line, None if the preview has no lines
    fn line_offset(&self, s: &PreviewSync, line: i32) -> Option<i32> {
        if let Some(sources) = &*s.sources.borrow() {
            return md_source_offset(sources, line);
        }
        if s.first_line.get() < 0 || !self.buffer.is_set() {
            return None;
        }
        Some(iter_at_line(&self.shown_buffer(), s.first_line.get().wrapping_add(line)).offset())
    }

    /// Source line at offset of the preview, None if the preview has no lines
    fn offset_line(&self, s: &PreviewSync, offset: i32) -> Option<i32> {
        if let Some(sources) = &*s.sources.borrow() {
            return md_source_line(sources, offset);
        }
        if s.first_line.get() < 0 || !self.buffer.is_set() {
            return None;
        }
        Some((iter_at_offset(&self.shown_buffer(), offset).line() - s.first_line.get()).max(0))
    }
}

/// Scroll the view to the mark at once, with the heights of the lines known
/// now: at height align, or the top of its line delta pixels above the top
/// of the view when delta >= 0
fn place_view(view: &gtk4::TextView, mark: &gtk4::TextMark, align: f64, delta: i32) {
    let Some(vadj) = view.vadjustment() else { return };
    let iter = view.buffer().iter_at_mark(mark);
    let visible = view.visible_rect();
    let top = if delta >= 0 {
        let (y, _) = view.line_yrange(&iter);
        f64::from(y) + f64::from(delta)
    } else {
        // As gtk_text_view_scroll_to_mark()
        let line = view.iter_location(&iter);
        f64::from(line.y()) - align * f64::from(visible.height() - line.height())
    };
    let lower = vadj.lower();
    let max = (vadj.upper() - vadj.page_size()).max(lower);
    let current = vadj.value();
    // CLAMP: max first, then min, as the macro does
    let mut value = current + (top - f64::from(visible.y()));
    value = if value > max {
        max
    } else if value < lower {
        lower
    } else {
        value
    };
    if (value - current).abs() >= 1.0 {
        vadj.set_value(value);
    }
}

/// Scroll the view to the mark (see place_view()). Not with
/// gtk_text_view_scroll_to_mark() for a place kept: done later, once the
/// lines are laid out, it would put the text of the line at the top, not
/// its margin above.
fn scroll_to_sync_mark(view: &gtk4::TextView, mark: &gtk4::TextMark, align: f64, delta: i32) {
    if delta >= 0 {
        place_view(view, mark, align, delta);
    } else {
        view.scroll_to_mark(mark, 0.0, true, 0.0, align);
    }
}

impl Preview {
    /// Show offset of the preview at height align of the view (0: top, 1:
    /// bottom), or delta pixels of its line above the top of the view when
    /// delta >= 0
    fn scroll_to(&self, offset: i32, align: f64, delta: i32) {
        if !self.buffer.is_set() || !self.text_view.is_set() {
            return;
        }
        let buffer = self.shown_buffer();
        let iter = iter_at_offset(&buffer, offset);
        let mark = match buffer.mark(SYNC_MARK) {
            Some(mark) => {
                buffer.move_mark(&mark, &iter);
                mark
            }
            None => buffer.create_mark(Some(SYNC_MARK), &iter, true),
        };
        scroll_to_sync_mark(&self.shown_view(), &mark, align, delta);
    }

    /// The lines of a new preview get their real height over a few frames (the
    /// view estimates the lines not laid out yet): scroll to the line again at
    /// each frame until the height of the document stops changing
    fn settle_tick(&self, view: &gtk4::TextView) -> glib::ControlFlow {
        let Some(s) = self.sync_of() else { return glib::ControlFlow::Break };
        let s = &*s;
        let upper = view.vadjustment().map_or(0.0, |v| v.upper());
        s.settle_stable.set(if upper == s.settle_upper.get() { s.settle_stable.get() + 1 } else { 0 });
        s.settle_upper.set(upper);
        let mark = self.shown_buffer().mark(SYNC_MARK);
        if let Some(mark) = &mark {
            scroll_to_sync_mark(view, mark, s.settle_align.get(), s.settle_delta.get());
        }
        if mark.is_none() || s.settle_stable.get() >= 3 || {
            s.settle_frames.set(s.settle_frames.get() - 1);
            s.settle_frames.get() <= 0
        } {
            s.settle_tick.take(); // removed by returning
            s.stop_settling();
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    }
}

/// Owned by a handler's closure: clears the flag when GLib drops the
/// closure, that is once the handler is gone
struct Connected(Rc<Cell<bool>>);

impl Drop for Connected {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

impl PreviewSync {
    fn stop_settling(&self) {
        if let Some(id) = self.settle_tick.take() {
            id.remove();
        }
        if let Some((clock, handler, connected)) = self.settle_clock.take() {
            // The window destroyed, GDK disposes of its frame clock, which
            // destroys the handlers: disconnecting again would be a critical
            if connected.get() {
                clock.disconnect(handler);
            }
        }
    }
}

impl Preview {
    /// Preview::scroll_to() on a preview just put in the buffer
    fn scroll_settled(&'static self, s: &PreviewSync, offset: i32, align: f64, delta: i32) {
        if !self.buffer.is_set() || !self.text_view.is_set() {
            return;
        }
        self.scroll_to(offset, align, delta);
        s.settle_align.set(align);
        s.settle_delta.set(delta);
        s.settle_upper.set(-1.0);
        s.settle_stable.set(0);
        s.settle_frames.set(SETTLE_FRAMES);
        let view = self.shown_view();
        if s.settle_tick.borrow().is_none() {
            let id = view.add_tick_callback(move |view, _| self.settle_tick(view.downcast_ref().expect("a text view")));
            s.settle_tick.replace(Some(id));
        }
        if s.settle_clock.borrow().is_none() {
            if let Some(clock) = view.frame_clock() {
                // After the view laid out the lines on screen, before the frame
                // is painted: the scroll of the tick was made with heights still
                // estimated
                let connected = Rc::new(Cell::new(true));
                let guard = Connected(connected.clone());
                // Run after the default handlers, as g_signal_connect_after did
                let handler = clock.connect_local("layout", true, move |_| {
                    let _ = &guard; // dropped with the closure
                    {
                        let s = self.sync_of()?;
                        if let Some(mark) = self.shown_buffer().mark(SYNC_MARK) {
                            place_view(&self.shown_view(), &mark, s.settle_align.get(), s.settle_delta.get());
                        }
                    }
                    None
                });
                s.settle_clock.replace(Some((clock, handler, connected)));
            }
        }
    }
}

/// An editor tab's view and buffer, its path
struct CursorTab {
    view: gtk4::TextView,
    buffer: gtk4::TextBuffer,
    path: Option<Vec<u8>>,
    tab: Rc<EditorTab>,
}

/// The editor tab of buffer that has its cursor (a split view shares it)
fn cursor_tab(editors: &RefCell<Vec<Tab>>, buffer: Option<&gtk4::TextBuffer>) -> Option<CursorTab> {
    {
        let buffer = buffer?;
        let mut found: Option<Rc<EditorTab>> = None;
        for t in editors.borrow().clone() {
            if t.buffer.get().as_ref() == Some(buffer) && t.view.is_set() {
                if !t.view_passive.get() {
                    found = Some(t);
                    break;
                }
                if found.is_none() {
                    found = Some(t);
                }
            }
        }
        found.map(|t| CursorTab {
            view: t.view.get().expect("the tab's view"),
            buffer: buffer.clone(),
            path: t.path.get(),
            tab: t,
        })
    }
}

impl Preview {
    /// Bring the line of the editor's cursor into the preview, at the height of
    /// the cursor in the editor; false if the preview has no lines
    fn scroll_to_cursor(&'static self, s: &PreviewSync, tab: &CursorTab, settle: bool) -> bool {
        let cursor = tab.buffer.iter_at_mark(&tab.buffer.get_insert());
        let Some(offset) = self.line_offset(s, cursor.line()) else { return false };
        if offset == s.synced_offset.get() {
            return true; // same block (a paragraph is one point)
        }
        s.synced_offset.set(offset);
        let visible = tab.view.visible_rect();
        let line = tab.view.iter_location(&cursor);
        let align = if visible.height() > 0 {
            (f64::from(line.y() - visible.y()) / f64::from(visible.height())).clamp(0.0, 1.0)
        } else {
            0.3
        };
        if settle {
            self.scroll_settled(s, offset, align, -1);
        } else {
            s.stop_settling();
            self.scroll_to(offset, align, -1);
        }
        true
    }
}

fn on_editor_cursor_moved(app: App, buffer: &gtk4::TextBuffer) {
    let Some(s) = app.preview.sync_of() else { return };
    let s = &*s;
    let tab = cursor_tab(&app.editors.tabs, Some(buffer));
    // The user moves in the editor while the preview is on screen
    let Some(tab) = tab else { return };
    if s.idle.borrow().is_some()
        || !s.keep.get()
        || !s.is_path(tab.path.as_deref())
        || !s.is_path(preview_state::path(app).as_deref())
        || !tab.view.has_focus()
        || !app.preview.text_view_opt().is_some_and(|v| v.is_mapped())
    {
        return;
    }
    app.preview.scroll_to_cursor(s, &tab, false);
}

impl PreviewSync {
    fn untrack(&self) {
        if let Some((buffer, handler)) = self.tracked.take() {
            if let Some(buffer) = buffer.upgrade() {
                buffer.disconnect(handler);
            }
        }
    }
}

/// Follow the cursor of the editor of the file shown, if one is open
fn track_editor(app: App, s: &PreviewSync) {
    {
        let mut buffer: Option<gtk4::TextBuffer> = None;
        let path = s.path.borrow().clone();
        if path.is_some() {
            for t in app.editors.tabs.borrow().clone() {
                if t.buffer.is_set() && t.path.get().as_deref() == path.as_deref() {
                    buffer = t.buffer.get();
                    break;
                }
            }
        }
        if buffer == s.tracked_buffer() {
            return;
        }
        s.untrack();
        if let Some(buffer) = buffer {
            let handler = buffer.connect_notify_local(Some("cursor-position"), move |b, _| {
                on_editor_cursor_moved(app, b.downcast_ref().expect("a text buffer"))
            });
            s.tracked.replace(Some((buffer.downgrade(), handler)));
        }
    }
}

/// The new preview is in the buffer: back to the place kept when the file
/// was shown again (saved: the view does not move), else to the editor's
/// cursor when the file is being edited
fn scroll_when_shown(app: App) {
    let Some(s) = app.preview.sync_of() else { return };
    let s = &*s;
    if let Some(id) = s.idle.take() {
        id.remove();
    }
    if let Some(id) = s.shown_tick.take() {
        id.remove();
    }
    track_editor(app, s);
    if s.goto_scroll.get() {
        s.goto_scroll.set(false);
        s.restore.set(false);
        if let Some(offset) = app.preview.line_offset(s, s.goto_line.get()) {
            app.preview.scroll_settled(s, offset, GOTO_ALIGN, -1);
        }
        return;
    }
    let tab = cursor_tab(&app.editors.tabs, s.tracked_buffer().as_ref());
    let editing = tab.as_ref().is_some_and(|tab| {
        !app.preview.text_view_opt().is_some_and(|v| v.has_focus())
            && (tab.view.has_focus() || app.editors.last_focused().is_some_and(|t| Rc::ptr_eq(&t, &tab.tab)))
            && tab.view.is_mapped()
    });
    if s.restore.get() {
        let offset = s.restore_line.get().and_then(|line| app.preview.line_offset(s, line));
        app.preview.scroll_settled(s, offset.unwrap_or(s.restore_offset.get()), 0.0, s.restore_delta.get());
    } else if editing {
        if let Some(tab) = &tab {
            app.preview.scroll_to_cursor(s, tab, true);
        }
    }
    s.restore.set(false);
}

impl Preview {
    /// The next preview of path (the load that follows) opens on its source
    /// line line (0-based), a third down the view; line -1: none asked for
    pub fn sync_goto_line(&self, path: Option<&[u8]>, line: i32) {
        let s = self.sync_get();
        let s = &*s;
        let goto = path.filter(|_| line >= 0).map(<[u8]>::to_vec);
        s.goto_line.set(if goto.is_none() { -1 } else { line });
        s.goto_path.replace(goto);
    }
}

/// The preview starts building the file at path (its old content is still
/// on screen): remember where the view is when path is the file shown
pub fn preview_sync_loading(app: App, path: &[u8]) {
    let s = app.preview.sync_get();
    let s = &*s;
    s.restore.set(false);
    // The line asked for is for the next load of its file only: a reload
    // (saved, m) keeps its place
    let goto = s.goto_path.take();
    s.goto_load.set(goto.as_deref() == Some(path));
    if s.goto_load.get() {
        return;
    }
    if !s.is_path(Some(path))
        || !preview_state::is_path(app, path)
        || preview_state_page(app) != s.page.get()
        || app.preview.folding_restoring(Some(path))
        || app.preview.table_changing(Some(path))
    {
        return; // another file or page, a fold change keeping its own place, a table in a new order
    }
    let Some(view) = app.preview.text_view_opt().filter(|v| v.is_mapped()) else { return };
    let visible = view.visible_rect();
    // Over no text (an empty line): the start of the line at the top
    let top = view.iter_at_location(visible.x(), visible.y()).unwrap_or_else(|| view.line_at_y(visible.y()).0);
    s.restore_offset.set(top.offset());
    s.restore_line.set(app.preview.offset_line(s, s.restore_offset.get()));
    // The place within the line kept (a paragraph, a PDF page)
    let anchor = s.restore_line.get().and_then(|line| app.preview.line_offset(s, line));
    let iter = iter_at_offset(&app.preview.shown_buffer(), anchor.unwrap_or(s.restore_offset.get()));
    let (y, _) = view.line_yrange(&iter);
    s.restore_delta.set((visible.y() - y).max(0));
    s.restore.set(true);
}

/// The preview of path goes into the buffer: the view starts at the top,
/// then goes back to the line kept or to the editor's cursor. md: the
/// rendered document, if any; keep false: the preview opens at its own
/// place
pub fn preview_sync_showing(app: App, path: &[u8], md: Option<&MdOut>, keep: bool) {
    let s = app.preview.sync_get();
    let s = &*s;
    s.stop_settling();
    let view = app.preview.text_view_opt();
    if let Some(hadj) = view.as_ref().and_then(|v| v.hadjustment()) {
        hadj.set_value(hadj.lower());
    }
    if let Some(vadj) = view.as_ref().and_then(|v| v.vadjustment()) {
        vadj.set_value(vadj.lower());
    }
    let p = Some(path);
    s.restore.set(s.restore.get() && keep && s.is_path(p));
    s.goto_scroll.set(s.goto_load.get() && keep);
    if !s.is_path(p) {
        s.path.replace(Some(path.to_vec()));
    }
    s.page.set(preview_state_page(app));
    s.sources.replace(md.filter(|md| !md.sources.is_empty()).map(|md| md.sources.clone()));
    s.first_line.set(-1);
    s.synced_offset.set(-1);
    s.keep.set(keep);
    if s.window.borrow().is_none() && app.frame.window.is_set() {
        let window: gtk4::Window = app.frame.window.get().and_downcast().expect("the main window");
        let handler = window.connect_notify_local(Some("focus-widget"), move |_, _| {
            if let Some(s) = app.preview.sync_of() {
                track_editor(app, &s);
            }
        });
        s.window.replace(Some((window.downgrade(), handler)));
    }
    let idle_free = s.idle.borrow().is_none();
    if keep && idle_free {
        // Before the frame: the view is not drawn at the top first
        let idle = glib::idle_add_local_full(glib::Priority::HIGH_IDLE, move || {
            if let Some(s) = app.preview.sync_of() {
                s.idle.take(); // removed by returning
            }
            scroll_when_shown(app);
            glib::ControlFlow::Break
        });
        s.idle.replace(Some(idle));
        // The frame clock may paint before the idle runs: the view would
        // show the top of the new preview for a frame
        let Some(view) = view else { return };
        let tick = view.add_tick_callback(move |_, _| {
            if let Some(s) = app.preview.sync_of() {
                s.shown_tick.take(); // removed by returning
            }
            scroll_when_shown(app);
            glib::ControlFlow::Break
        });
        s.shown_tick.replace(Some(tick));
    }
}

impl Preview {
    /// The preview shows the file as text, line by line from buffer line
    /// first_line
    pub fn sync_text_lines(&self, first_line: i32) {
        self.sync_get().first_line.set(first_line);
    }

    pub fn sync_free(&self) {
        let Some(s) = self.ext.take::<PreviewSync>() else { return };
        let s = &*s;
        if let Some(id) = s.idle.take() {
            id.remove();
        }
        if let Some(id) = s.shown_tick.take() {
            id.remove();
        }
        s.stop_settling();
        if let Some((window, handler)) = s.window.take() {
            if let Some(window) = window.upgrade() {
                window.disconnect(handler);
            }
        }
        s.untrack();
    }
}
