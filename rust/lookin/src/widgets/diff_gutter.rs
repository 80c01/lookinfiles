//! Left gutter of a text view (widgets/diff_gutter.rs): optional line
//! numbers, then change bars for the lines added, modified or deleted since
//! the last git commit, like the VS Code editor gutter. The HEAD version is
//! read by git in a worker thread; the line diff runs on the UI thread
//! (debounced while editing). Also the debugger's mark column and the fold
//! arrows of the editor.
//!
//! Rust API: `attach()`, `set_file()`, `set_line_numbers()`,
//! `line_numbers()`, `marks()`, `add_companion()`, `set_mark_funcs()`,
//! `set_fold_funcs()`, `refresh_all()`, `queue_draw_all()`. The gutter of a
//! view is Rust data of the view; the diff_gutter_* functions are thin
//! wrappers for the callers holding raw pointers.

use crate::core::line_diff;
use crate::git::git_utils::git_read_head_blob;
use crate::gtk_glue::{self, rust_data, set_rust_data};
use crate::mainloop;
use crate::theme::palette::{self, PAL_ERROR, PAL_FG, PAL_FG_SUBTLE, PAL_GUTTER_ADDED, PAL_GUTTER_DELETED,
                            PAL_GUTTER_MODIFIED, PAL_WARNING};
use gtk4::glib::translate::{from_glib_borrow, Borrowed};
use gtk4::prelude::*;
use gtk4::{cairo, glib};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::rc::{Rc, Weak};
use std::time::Duration;

type GtkTextView = gtk4::ffi::GtkTextView;
type GtkWidget = gtk4::ffi::GtkWidget;

const KEY: &str = "diff-gutter";
/// Width in pixels of the change bar column
pub const DIFF_GUTTER_WIDTH: i32 = 4;
const DEBOUNCE_MS: u64 = 250;
/// Larger texts are not compared
const MAX_BYTES: usize = 4 * 1024 * 1024;
/// Line number column: space before and after the digits, minimum digits
const NUMBERS_PAD_LEFT: i32 = 8;
const NUMBERS_PAD_RIGHT: i32 = 8;
const NUMBERS_MIN_DIGITS: i32 = 2;
/// The debugger's mark column, left of the numbers (live gutters)
const MARKS_WIDTH: i32 = 14;
/// The fold column, between the numbers and the change bar
const FOLDS_WIDTH: i32 = 14;

pub const DIFF_GUTTER_MARK_BREAKPOINT: c_uint = 1 << 0;
pub const DIFF_GUTTER_MARK_UNVERIFIED: c_uint = 1 << 1;
pub const DIFF_GUTTER_MARK_CURRENT: c_uint = 1 << 2;
pub const DIFF_GUTTER_FOLD_NONE: c_uint = 0;
pub const DIFF_GUTTER_FOLD_OPEN: c_uint = 1;
pub const DIFF_GUTTER_FOLD_CLOSED: c_uint = 2;

/// The marks or the fold state of a 0-based line of a view
pub type DiffGutterMarkFunc = Option<unsafe extern "C" fn(*mut GtkTextView, c_int, *mut c_void) -> c_uint>;
pub type DiffGutterFoldFunc = DiffGutterMarkFunc;
/// A click in the mark or fold column on a line
pub type DiffGutterClickFunc = Option<unsafe extern "C" fn(*mut GtkTextView, c_int, *mut c_void)>;

/// The marks (or fold state) of a 0-based line of a view
pub type LineFunc = Rc<dyn Fn(&gtk4::TextView, c_int) -> c_uint>;
/// A click on a 0-based line of a view
pub type ClickFunc = Rc<dyn Fn(&gtk4::TextView, c_int)>;

thread_local! {
    /// The debugger's functions, one for every gutter
    static MARK_FUNCS: RefCell<(Option<LineFunc>, Option<ClickFunc>)> = const { RefCell::new((None, None)) };
    /// Every gutter, the newest first
    static GUTTERS: RefCell<Vec<Weak<Gutter>>> = const { RefCell::new(Vec::new()) };
}

/// The numbers of the lines other than the cursor's one
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Relative {
    /// In the text
    No,
    /// From the cursor's line, which has its number in the text
    Hybrid,
    /// From the cursor's line, 0
    Yes,
}

struct Gutter {
    view: glib::WeakRef<gtk4::TextView>,
    area: gtk4::DrawingArea,
    /// Redrawn with the gutter
    companion: glib::WeakRef<gtk4::Widget>,
    buffer: gtk4::TextBuffer,
    changed_id: Cell<Option<glib::SignalHandlerId>>,
    mark_set_id: Cell<Option<glib::SignalHandlerId>>,
    vadj: RefCell<Option<(gtk4::Adjustment, glib::SignalHandlerId, glib::SignalHandlerId)>>,
    live: bool,
    /// File compared, None when none
    path: RefCell<Option<Vec<u8>>>,
    /// HEAD version, None when unknown
    base: RefCell<Option<Vec<u8>>>,
    /// One LineDiffMark set per buffer line, empty when none
    marks: RefCell<Vec<u8>>,
    /// Bumped when path changes: drops stale reads
    generation: Cell<u32>,
    debounce_id: Cell<Option<glib::SourceId>>,
    /// Set to cancel the read under way
    cancelled: RefCell<Option<Rc<Cell<bool>>>>,
    /// Buffer line numbered 1, -1 when numbers are hidden
    numbers_from: Cell<i32>,
    relative: Cell<Relative>,
    width: Cell<i32>,
    width_idle_id: Cell<Option<glib::SourceId>>,
    fold_func: RefCell<Option<LineFunc>>,
    fold_click: RefCell<Option<ClickFunc>>,
}

impl Drop for Gutter {
    fn drop(&mut self) {
        if let Some(c) = self.cancelled.take() {
            c.set(true);
        }
        if let Some(id) = self.debounce_id.take() {
            id.remove();
        }
        if let Some(id) = self.width_idle_id.take() {
            id.remove();
        }
        if let Some(id) = self.changed_id.take() {
            self.buffer.disconnect(id);
        }
        if let Some(id) = self.mark_set_id.take() {
            self.buffer.disconnect(id);
        }
        if let Some((adj, a, b)) = self.vadj.take() {
            adj.disconnect(a);
            adj.disconnect(b);
        }
    }
}

/// The gutter of a widget, None when none
fn gutter_of(widget: &impl IsA<gtk4::Widget>) -> Option<Rc<Gutter>> {
    rust_data::<_, Gutter>(widget.upcast_ref::<gtk4::Widget>(), KEY)
}

impl Gutter {
    fn marks_changed(&self) {
        self.area.queue_draw();
        if let Some(c) = self.companion.upgrade() {
            c.queue_draw();
        }
    }

    fn clear_marks(&self) {
        let had = !self.marks.borrow().is_empty();
        self.marks.borrow_mut().clear();
        if had {
            self.marks_changed();
        }
    }

    fn recompute(&self) {
        if self.path.borrow().is_none() || self.base.borrow().is_none() {
            self.clear_marks();
            return;
        }
        let (start, end) = self.buffer.bounds();
        if end.offset() as usize > MAX_BYTES {
            self.clear_marks();
            return;
        }
        let text = self.buffer.text(&start, &end, true);
        let marks = line_diff::marks(self.base.borrow().as_deref().unwrap_or_default(), text.as_bytes());
        *self.marks.borrow_mut() = marks;
        self.marks_changed();
    }

    fn marks_width(&self) -> i32 {
        if self.live && MARK_FUNCS.with(|m| m.borrow().0.is_some()) {
            MARKS_WIDTH
        } else {
            0
        }
    }

    fn folds_width(&self) -> i32 {
        if self.fold_func.borrow().is_some() {
            FOLDS_WIDTH
        } else {
            0
        }
    }

    /// Gutter width: the change bar, plus the mark, number and fold columns shown
    fn wanted_width(&self) -> i32 {
        let from = self.numbers_from.get();
        if from < 0 {
            return self.marks_width() + self.folds_width() + DIFF_GUTTER_WIDTH;
        }
        let last = self.buffer.line_count() - from;
        let mut digits = 1;
        let mut n = last.max(1);
        while n >= 10 {
            digits += 1;
            n /= 10;
        }
        digits = digits.max(NUMBERS_MIN_DIGITS);
        let digit_w = self.view.upgrade().map_or(0, |v| v.create_pango_layout(Some("0")).pixel_size().0);
        self.marks_width() + NUMBERS_PAD_LEFT + digits * digit_w + NUMBERS_PAD_RIGHT + self.folds_width()
            + DIFF_GUTTER_WIDTH
    }

    fn update_width(&self) {
        let w = self.wanted_width();
        if w != self.width.get() {
            self.width.set(w);
            self.area.set_content_width(w);
            self.area.set_size_request(w, -1);
        }
        self.area.queue_draw();
    }
}

fn on_buffer_changed(g: &Rc<Gutter>) {
    let Some(view) = g.view.upgrade() else { return };
    if g.numbers_from.get() >= 0 {
        if g.live {
            g.update_width();
        } else {
            // Preview replaced by other content: numbers no longer apply
            set_line_numbers(&view, -1);
        }
    }
    if g.path.borrow().is_none() {
        return;
    }
    if !g.live {
        // Preview replaced by other content: marks no longer apply
        set_file(&view, None);
        return;
    }
    if let Some(id) = g.debounce_id.take() {
        id.remove();
    }
    let weak = Rc::downgrade(g);
    g.debounce_id.set(Some(glib::timeout_add_local_once(Duration::from_millis(DEBOUNCE_MS), move || {
        if let Some(g) = weak.upgrade() {
            drop(g.debounce_id.take()); // the source ends here
            g.recompute();
        }
    })));
}

fn start_head_read(g: &Gutter) {
    if let Some(c) = g.cancelled.take() {
        c.set(true);
    }
    let Some(path) = g.path.borrow().clone() else { return };
    let Some(view) = g.view.upgrade() else { return };
    let cancelled = Rc::new(Cell::new(false));
    *g.cancelled.borrow_mut() = Some(cancelled.clone());
    let generation = g.generation.get();
    // The view is held until the read is back, as a GTask holds its source
    mainloop::run_in_thread(
        move || git_read_head_blob(&path).filter(|b| b.len() <= MAX_BYTES),
        move |blob: Option<Vec<u8>>| on_head_read(&view, &cancelled, generation, blob),
    );
}

fn on_head_read(held: &gtk4::TextView, cancelled: &Cell<bool>, generation: u32, blob: Option<Vec<u8>>) {
    let Some(g) = gutter_of(held) else { return };
    if cancelled.get() || generation != g.generation.get() {
        return;
    }
    // Files changed elsewhere, HEAD did not: the marks are still right (the
    // line diff runs on the UI thread, not worth repeating)
    if blob.is_some() && *g.base.borrow() == blob {
        return;
    }
    *g.base.borrow_mut() = blob;
    g.recompute();
}

/// Compare the buffer of text_view with the HEAD version of path (read in a
/// worker thread). None clears the marks. No effect if not attached.
pub fn set_file(text_view: &impl IsA<gtk4::Widget>, path: Option<&[u8]>) {
    let Some(g) = gutter_of(text_view) else { return };
    let path = path.map(<[u8]>::to_vec);
    if path != *g.path.borrow() {
        g.generation.set(g.generation.get().wrapping_add(1));
        *g.path.borrow_mut() = path;
        *g.base.borrow_mut() = None;
        g.clear_marks();
    }
    if let Some(id) = g.debounce_id.take() {
        id.remove();
    }
    start_head_read(&g);
}

/// Show line numbers from buffer line first_line (numbered 1); -1 hides them
pub fn set_line_numbers(text_view: &impl IsA<gtk4::Widget>, first_line: c_int) {
    let Some(g) = gutter_of(text_view) else { return };
    let from = if first_line < 0 { -1 } else { first_line };
    if from == g.numbers_from.get() {
        return;
    }
    g.numbers_from.set(from);
    g.update_width();
}

/// Lines numbered from the cursor's one, or as usual
pub fn set_relative(text_view: &impl IsA<gtk4::Widget>, relative: Relative) {
    if let Some(g) = gutter_of(text_view) {
        g.relative.set(relative);
        g.area.queue_draw();
    }
}

pub fn relative(text_view: &impl IsA<gtk4::Widget>) -> Relative {
    gutter_of(text_view).map_or(Relative::No, |g| g.relative.get())
}

/// The view shows line numbers
pub fn line_numbers(text_view: &impl IsA<gtk4::Widget>) -> bool {
    gutter_of(text_view).is_some_and(|g| g.numbers_from.get() >= 0)
}

/// Change marks of text_view (one per buffer line), empty when none
pub fn marks(text_view: &impl IsA<gtk4::Widget>) -> Vec<u8> {
    gutter_of(text_view).map_or_else(Vec::new, |g| g.marks.borrow().clone())
}

/// Also redraw widget when the marks change (None: no more)
pub fn add_companion(text_view: &impl IsA<gtk4::Widget>, widget: Option<&gtk4::Widget>) {
    if let Some(g) = gutter_of(text_view) {
        g.companion.set(widget);
    }
}

fn all_gutters() -> Vec<Rc<Gutter>> {
    GUTTERS.with(|l| {
        let mut l = l.borrow_mut();
        l.retain(|g| g.strong_count() > 0);
        l.iter().filter_map(Weak::upgrade).collect()
    })
}

/// Read the HEAD version again for every text view showing a file
pub fn refresh_all() {
    for g in all_gutters() {
        if g.path.borrow().is_some() {
            start_head_read(&g);
        }
    }
}

fn set_source_role(cr: &cairo::Context, role: usize) {
    let (r, g, b) = palette::rgb(role);
    cr.set_source_rgb(r, g, b);
}

fn fill_bar(cr: &cairo::Context, x: f64, y: f64, h: f64, role: usize) {
    set_source_role(cr, role);
    cr.rectangle(x, y, (DIFF_GUTTER_WIDTH - 1) as f64, h);
    let _ = cr.fill();
}

/// Red triangle pointing into the text at y (between two lines)
fn fill_deleted(cr: &cairo::Context, x: f64, y: f64) {
    set_source_role(cr, PAL_GUTTER_DELETED);
    cr.move_to(x, y - 4.0);
    cr.line_to(x + DIFF_GUTTER_WIDTH as f64, y);
    cr.line_to(x, y + 4.0);
    cr.close_path();
    let _ = cr.fill();
}

/// Line number right-aligned before the change bar (the cursor line is
/// brighter in editors)
fn draw_number(view: &gtk4::TextView, cr: &cairo::Context, layout: &gtk4::pango::Layout, number: i32, current: bool,
               y: f64, bar_x: f64) {
    layout.set_text(&number.to_string());
    let w = layout.pixel_size().0;
    set_source_role(cr, if current { PAL_FG } else { PAL_FG_SUBTLE });
    cr.move_to(bar_x - NUMBERS_PAD_RIGHT as f64 - w as f64, y + view.pixels_above_lines() as f64);
    gtk_glue::pango_cairo_show_layout(cr, layout);
}

/// The debugger's marks of a line at y (height h) in the mark column
fn draw_debug_marks(cr: &cairo::Context, marks: c_uint, y: f64, h: f64) {
    let cx = MARKS_WIDTH as f64 / 2.0;
    let cy = y + h.min(18.0) / 2.0;
    if marks & DIFF_GUTTER_MARK_BREAKPOINT != 0 {
        set_source_role(cr, PAL_ERROR);
        cr.arc(cx, cy, 4.5, 0.0, 2.0 * std::f64::consts::PI);
        if marks & DIFF_GUTTER_MARK_UNVERIFIED != 0 {
            cr.set_line_width(1.5);
            let _ = cr.stroke();
        } else {
            let _ = cr.fill();
        }
    }
    if marks & DIFF_GUTTER_MARK_CURRENT != 0 {
        set_source_role(cr, PAL_WARNING);
        cr.move_to(2.0, cy - 5.0);
        cr.line_to((MARKS_WIDTH - 2) as f64, cy);
        cr.line_to(2.0, cy + 5.0);
        cr.close_path();
        let _ = cr.fill();
    }
}

/// A fold arrow of a line at y (height h), the column starting at x: down
/// when open, right when closed
fn draw_fold(cr: &cairo::Context, state: c_uint, x: f64, y: f64, h: f64) {
    let cx = x + FOLDS_WIDTH as f64 / 2.0;
    let cy = y + h.min(18.0) / 2.0;
    let closed = state == DIFF_GUTTER_FOLD_CLOSED;
    set_source_role(cr, if closed { PAL_FG } else { PAL_FG_SUBTLE });
    if closed {
        cr.move_to(cx - 2.5, cy - 4.5);
        cr.line_to(cx + 2.5, cy);
        cr.line_to(cx - 2.5, cy + 4.5);
    } else {
        cr.move_to(cx - 4.5, cy - 2.5);
        cr.line_to(cx, cy + 2.5);
        cr.line_to(cx + 4.5, cy - 2.5);
    }
    cr.set_line_width(1.5);
    let _ = cr.stroke();
}

/// Move to the next line; false on the last one. forward_line() returns
/// false on reaching an empty last line, which must be drawn too.
fn next_line(it: &mut gtk4::TextIter) -> bool {
    let line = it.line();
    it.forward_line();
    it.line() != line
}

fn on_draw(g: &Rc<Gutter>, cr: &cairo::Context, width: i32, height: i32) {
    let Some(v) = g.view.upgrade() else { return };
    let numbers_from = g.numbers_from.get();
    let numbers = numbers_from >= 0;
    let debug = g.marks_width() > 0;
    if g.width_idle_id.take().map(|id| g.width_idle_id.set(Some(id))).is_none() && g.wanted_width() != g.width.get() {
        // Font, line count or mark column changed: resize outside of drawing
        let weak = Rc::downgrade(g);
        g.width_idle_id.set(Some(glib::idle_add_local_once(move || {
            if let Some(g) = weak.upgrade() {
                drop(g.width_idle_id.take()); // the source ends here
                g.update_width();
            }
        })));
    }
    let fold_func = g.fold_func.borrow().clone();
    let marks = g.marks.borrow().clone();
    if !numbers && !debug && fold_func.is_none() && marks.is_empty() {
        return;
    }
    let fold_x = (width - DIFF_GUTTER_WIDTH - g.folds_width()) as f64;
    let bar_x = (width - DIFF_GUTTER_WIDTH) as f64;
    let mut layout = None;
    let mut cursor_line = -1;
    if numbers {
        layout = Some(v.create_pango_layout(None));
        if g.live {
            cursor_line = g.buffer.iter_at_mark(&g.buffer.get_insert()).line();
        }
    }
    let mark_func = MARK_FUNCS.with(|m| m.borrow().0.clone());
    let vis = v.visible_rect();
    let (mut it, _) = v.line_at_y(vis.y());
    loop {
        'line: {
            let line = it.line();
            let (by, bh) = v.line_yrange(&it);
            if bh <= 0 {
                break 'line; // a folded line
            }
            let (_, wy) = v.buffer_to_window_coords(gtk4::TextWindowType::Left, 0, by);
            if wy > height {
                return;
            }
            let (wy, bhf) = (wy as f64, bh as f64);
            if let Some(layout) = &layout {
                if line >= numbers_from {
                    let number = line - numbers_from + 1;
                    let number = match g.relative.get() {
                        _ if cursor_line < 0 => number,
                        Relative::No => number,
                        Relative::Hybrid if line == cursor_line => number,
                        _ => (line - cursor_line).abs(),
                    };
                    draw_number(&v, cr, layout, number, line == cursor_line, wy, fold_x);
                }
            }
            if let Some(fold) = &fold_func {
                let state = fold(&v, line);
                if state != DIFF_GUTTER_FOLD_NONE {
                    draw_fold(cr, state, fold_x, wy, bhf);
                }
            }
            if debug {
                if let Some(f) = &mark_func {
                    draw_debug_marks(cr, f(&v, line), wy, bhf);
                }
            }
            let Some(&m) = usize::try_from(line).ok().and_then(|l| marks.get(l)) else {
                break 'line;
            };
            if m & line_diff::ADDED != 0 {
                fill_bar(cr, bar_x, wy, bhf, PAL_GUTTER_ADDED);
            } else if m & line_diff::MODIFIED != 0 {
                fill_bar(cr, bar_x, wy, bhf, PAL_GUTTER_MODIFIED);
            }
            if m & line_diff::DELETED_ABOVE != 0 {
                fill_deleted(cr, bar_x, wy);
            }
            if m & line_diff::DELETED_BELOW != 0 {
                fill_deleted(cr, bar_x, wy + bhf);
            }
        }
        if !next_line(&mut it) {
            break;
        }
    }
}

fn track_vadjustment(g: &Rc<Gutter>) {
    if let Some((adj, a, b)) = g.vadj.take() {
        adj.disconnect(a);
        adj.disconnect(b);
    }
    if let Some(adj) = g.view.upgrade().and_then(|v| v.vadjustment()) {
        let area = g.area.downgrade();
        let a = adj.connect_value_changed(move |_| {
            if let Some(area) = area.upgrade() {
                area.queue_draw();
            }
        });
        let area = g.area.downgrade();
        let b = adj.connect_changed(move |_| {
            if let Some(area) = area.upgrade() {
                area.queue_draw();
            }
        });
        *g.vadj.borrow_mut() = Some((adj, a, b));
    }
}

/// A click in the mark column: the debugger's; elsewhere in the gutter, the
/// text view's cursor goes to the line's start
fn on_gutter_pressed(g: &Rc<Gutter>, gesture: &gtk4::GestureClick, x: f64, y: f64) {
    let Some(v) = g.view.upgrade() else { return };
    let (_, by) = v.window_to_buffer_coords(gtk4::TextWindowType::Left, x as i32, y as i32);
    let (it, _) = v.line_at_y(by);
    gesture.set_state(gtk4::EventSequenceState::Claimed);
    let width = g.area.width();
    let click_func = MARK_FUNCS.with(|m| m.borrow().1.clone());
    let line = it.line();
    if let (Some(click), true) = (click_func, x < g.marks_width() as f64) {
        click(&v, line);
        return;
    }
    let fold_click = g.fold_click.borrow().clone();
    let fold = g.fold_func.borrow().clone();
    if let (Some(fold_click), Some(fold)) = (fold_click, fold) {
        if x >= (width - DIFF_GUTTER_WIDTH - g.folds_width()) as f64 && fold(&v, line) != DIFF_GUTTER_FOLD_NONE {
            fold_click(&v, line);
            return;
        }
    }
    g.buffer.place_cursor(&it);
    v.grab_focus();
}

/// Set the debugger's functions (None: no mark column); every gutter is
/// resized and redrawn
pub fn set_mark_funcs(marks: Option<LineFunc>, click: Option<ClickFunc>) {
    MARK_FUNCS.with(|m| *m.borrow_mut() = (marks, click));
    for g in all_gutters() {
        g.update_width();
    }
}

/// Fold arrows of an editor view (None fold: no column)
pub fn set_fold_funcs(text_view: &impl IsA<gtk4::Widget>, fold: Option<LineFunc>, click: Option<ClickFunc>) {
    let Some(g) = gutter_of(text_view) else { return };
    let click = if fold.is_some() { click } else { None };
    *g.fold_func.borrow_mut() = fold;
    *g.fold_click.borrow_mut() = click;
    g.update_width();
}

/// Redraw the marks of every gutter
pub fn queue_draw_all() {
    for g in all_gutters() {
        g.area.queue_draw();
    }
}

/// Add a gutter column to the left of text_view (once). live: the buffer is
/// edited and the marks follow the edits; otherwise (preview) any change of
/// the buffer clears the marks until the next set_file().
pub fn attach(tv: &gtk4::TextView, live: bool) {
    if gutter_of(tv).is_some() {
        return;
    }
    let area = gtk4::DrawingArea::new();
    let g = Rc::new(Gutter {
        view: tv.downgrade(),
        area: area.clone(),
        companion: glib::WeakRef::new(),
        buffer: tv.buffer(),
        changed_id: Cell::new(None),
        mark_set_id: Cell::new(None),
        vadj: RefCell::new(None),
        live,
        path: RefCell::new(None),
        base: RefCell::new(None),
        marks: RefCell::new(Vec::new()),
        generation: Cell::new(0),
        debounce_id: Cell::new(None),
        cancelled: RefCell::new(None),
        numbers_from: Cell::new(-1),
        relative: Cell::new(Relative::No),
        width: Cell::new(DIFF_GUTTER_WIDTH),
        width_idle_id: Cell::new(None),
        fold_func: RefCell::new(None),
        fold_click: RefCell::new(None),
    });
    let weak = Rc::downgrade(&g);
    g.changed_id.set(Some(g.buffer.connect_changed(move |_| {
        if let Some(g) = weak.upgrade() {
            on_buffer_changed(&g);
        }
    })));
    let weak = Rc::downgrade(&g);
    g.mark_set_id.set(Some(g.buffer.connect_mark_set(move |buffer, _, mark| {
        // The cursor line number is highlighted: follow the cursor
        if let Some(g) = weak.upgrade() {
            if g.live && g.numbers_from.get() >= 0 && *mark == buffer.get_insert() {
                g.area.queue_draw();
            }
        }
    })));

    area.set_content_width(DIFF_GUTTER_WIDTH);
    area.set_size_request(DIFF_GUTTER_WIDTH, -1);
    area.set_can_target(live);
    let weak = Rc::downgrade(&g);
    area.set_draw_func(move |_, cr, w, h| {
        if let Some(g) = weak.upgrade() {
            on_draw(&g, cr, w, h);
        }
    });
    if live {
        let click = gtk4::GestureClick::new();
        click.set_button(gtk4::gdk::BUTTON_PRIMARY);
        let weak = Rc::downgrade(&g);
        click.connect_pressed(move |gesture, _, x, y| {
            if let Some(g) = weak.upgrade() {
                on_gutter_pressed(&g, gesture, x, y);
            }
        });
        area.add_controller(click);
    }
    tv.set_gutter(gtk4::TextWindowType::Left, Some(&area));

    track_vadjustment(&g);
    let weak = Rc::downgrade(&g);
    tv.connect_vadjustment_notify(move |_| {
        if let Some(g) = weak.upgrade() {
            track_vadjustment(&g);
        }
    });

    GUTTERS.with(|l| l.borrow_mut().insert(0, Rc::downgrade(&g)));
    set_rust_data(tv, KEY, g);
}

// --- Wrappers for the callers holding raw pointers

/// The widget, borrowed for the call
///
/// # Safety
/// `ptr` is a live widget, not NULL.
unsafe fn widget(ptr: *mut GtkWidget) -> Borrowed<gtk4::Widget> {
    from_glib_borrow(ptr)
}

/// set_file()
///
/// # Safety
/// `text_view` is a widget, `path` NULL or a C string.
pub unsafe fn diff_gutter_set_file(text_view: *mut GtkWidget, path: *const c_char) {
    let path = (!path.is_null()).then(|| CStr::from_ptr(path).to_bytes());
    set_file(&*widget(text_view), path);
}

/// set_line_numbers()
///
/// # Safety
/// `text_view` is a widget.
pub unsafe fn diff_gutter_set_line_numbers(text_view: *mut GtkWidget, first_line: c_int) {
    set_line_numbers(&*widget(text_view), first_line);
}

/// line_numbers()
///
/// # Safety
/// `text_view` is a widget.
pub unsafe fn diff_gutter_get_line_numbers(text_view: *mut GtkWidget) -> glib::ffi::gboolean {
    line_numbers(&*widget(text_view)).into()
}

/// add_companion()
///
/// # Safety
/// `text_view` is a widget, `w` NULL or a widget.
pub unsafe fn diff_gutter_add_companion(text_view: *mut GtkWidget, w: *mut GtkWidget) {
    let companion = (!w.is_null()).then(|| widget(w));
    add_companion(&*widget(text_view), companion.as_deref());
}

/// refresh_all()
pub fn diff_gutter_refresh_all() {
    refresh_all();
}

/// A C function and its data as a line function
fn line_func(f: unsafe extern "C" fn(*mut GtkTextView, c_int, *mut c_void) -> c_uint, data: *mut c_void) -> LineFunc {
    // SAFETY: the caller's function takes the data it gave (set_*_funcs())
    Rc::new(move |v, line| unsafe { f(v.as_ptr(), line, data) })
}

/// A C function and its data as a click function
fn click_func(f: unsafe extern "C" fn(*mut GtkTextView, c_int, *mut c_void), data: *mut c_void) -> ClickFunc {
    // SAFETY: as in line_func()
    Rc::new(move |v, line| unsafe { f(v.as_ptr(), line, data) })
}

/// set_mark_funcs()
///
/// # Safety
/// The functions take the data given.
pub unsafe fn diff_gutter_set_mark_funcs(marks: DiffGutterMarkFunc, click: DiffGutterClickFunc, data: *mut c_void) {
    set_mark_funcs(marks.map(|f| line_func(f, data)), click.map(|f| click_func(f, data)));
}

/// set_fold_funcs()
///
/// # Safety
/// `text_view` is a widget; the functions take the data given.
pub unsafe fn diff_gutter_set_fold_funcs(text_view: *mut GtkWidget, fold: DiffGutterFoldFunc,
                                         click: DiffGutterClickFunc, data: *mut c_void) {
    set_fold_funcs(&*widget(text_view), fold.map(|f| line_func(f, data)), click.map(|f| click_func(f, data)));
}

/// queue_draw_all()
pub fn diff_gutter_queue_draw_all() {
    queue_draw_all();
}

/// attach()
///
/// # Safety
/// `text_view` is a GtkTextView.
pub unsafe fn diff_gutter_attach(text_view: *mut GtkWidget, live: glib::ffi::gboolean) {
    gtk_glue::adopt();
    let w = widget(text_view);
    let tv = w.downcast_ref::<gtk4::TextView>().expect("a GtkTextView");
    attach(tv, live != 0);
}
