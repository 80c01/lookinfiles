//! Left gutter of a text view (widgets/diff_gutter.rs): optional line
//! numbers, then change bars for the lines added, modified or deleted since
//! the last git commit, like the VS Code editor gutter. The HEAD version is
//! read by git in a worker thread; the line diff runs on the UI thread
//! (debounced while editing). Also the debugger's mark column and the fold
//! arrows of the editor.
//!
//! The gutter of a view is a box kept on the view (KEY), reached through a
//! raw pointer as in C: its signal handlers call the public functions again
//! (a preview's change clears the numbers and the file).

use crate::core::line_diff;
use crate::git::git_utils::git_read_head_blob;
use crate::gtk_glue;
use crate::mainloop;
use crate::theme::palette::{self, PAL_ERROR, PAL_FG, PAL_FG_SUBTLE, PAL_GUTTER_ADDED, PAL_GUTTER_DELETED,
                            PAL_GUTTER_MODIFIED, PAL_WARNING};
use gtk4::glib::translate::{from_glib_borrow, Borrowed, ToGlibPtr};
use gtk4::prelude::*;
use gtk4::{cairo, glib};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;
use std::rc::Rc;
use std::time::Duration;

type GtkTextView = gtk4::ffi::GtkTextView;
type GtkWidget = gtk4::ffi::GtkWidget;

const KEY: &CStr = c"diff-gutter";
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

thread_local! {
    /// The debugger's functions, one for every gutter
    static MARK_FUNCS: Cell<(DiffGutterMarkFunc, DiffGutterClickFunc, *mut c_void)> =
        const { Cell::new((None, None, null_mut())) };
    /// Every gutter, the newest first
    static GUTTERS: RefCell<Vec<*mut DiffGutter>> = const { RefCell::new(Vec::new()) };
}

extern "C" {
    fn g_free(p: *mut c_void);
    fn g_object_add_weak_pointer(object: *mut c_void, location: *mut *mut c_void);
    fn g_object_remove_weak_pointer(object: *mut c_void, location: *mut *mut c_void);
}

struct DiffGutter {
    view: *mut GtkTextView,
    area: gtk4::DrawingArea,
    /// Weak pointer, redrawn with the gutter
    companion: *mut GtkWidget,
    buffer: gtk4::TextBuffer,
    changed_id: Option<glib::SignalHandlerId>,
    mark_set_id: Option<glib::SignalHandlerId>,
    vadj: Option<(gtk4::Adjustment, glib::SignalHandlerId, glib::SignalHandlerId)>,
    live: bool,
    /// File compared, None when none
    path: Option<CString>,
    /// HEAD version (g_malloc), NULL when unknown
    base: *mut c_char,
    base_len: usize,
    /// One LineDiffMark set per buffer line (g_malloc), NULL when none
    marks: *mut u8,
    n_marks: u32,
    /// Bumped when path changes: drops stale reads
    generation: u32,
    debounce_id: Option<glib::SourceId>,
    /// Set to cancel the read under way
    cancelled: Option<Rc<Cell<bool>>>,
    /// Buffer line numbered 1, -1 when numbers are hidden
    numbers_from: i32,
    width: i32,
    width_idle_id: Option<glib::SourceId>,
    fold_func: DiffGutterFoldFunc,
    fold_click: DiffGutterClickFunc,
    fold_data: *mut c_void,
}

type G = *mut DiffGutter;

/// # Safety
/// `g` is a live gutter.
unsafe fn view<'a>(g: G) -> Borrowed<gtk4::TextView> {
    from_glib_borrow((*g).view)
}

/// The gutter of a widget, NULL when none
///
/// # Safety
/// `widget` is a live object.
unsafe fn gutter_of(widget: *mut GtkWidget) -> G {
    gtk_glue::get_data_ptr(&*gtk_glue::borrow_c(widget), KEY) as G
}

unsafe fn marks_changed(g: G) {
    (*g).area.queue_draw();
    if !(*g).companion.is_null() {
        gtk4::ffi::gtk_widget_queue_draw((*g).companion);
    }
}

unsafe fn clear_marks(g: G) {
    let had = !(*g).marks.is_null();
    g_free((*g).marks.cast());
    (*g).marks = null_mut();
    (*g).n_marks = 0;
    if had {
        marks_changed(g);
    }
}

unsafe fn recompute(g: G) {
    if (*g).path.is_none() || (*g).base.is_null() {
        clear_marks(g);
        return;
    }
    let (start, end) = (*g).buffer.bounds();
    if end.offset() as usize > MAX_BYTES {
        clear_marks(g);
        return;
    }
    let text = (*g).buffer.text(&start, &end, true);
    g_free((*g).marks.cast());
    let base: &[u8] = if (*g).base.is_null() { &[] } else { std::slice::from_raw_parts((*g).base.cast(), (*g).base_len) };
    let marks = line_diff::marks(base, text.as_bytes());
    (*g).marks = null_mut();
    if !marks.is_empty() {
        (*g).marks = glib::ffi::g_malloc(marks.len()).cast();
        std::ptr::copy_nonoverlapping(marks.as_ptr(), (*g).marks, marks.len());
    }
    (*g).n_marks = marks.len() as u32;
    marks_changed(g);
}

unsafe fn marks_width(g: G) -> i32 {
    if (*g).live && MARK_FUNCS.with(|m| m.get().0.is_some()) {
        MARKS_WIDTH
    } else {
        0
    }
}

unsafe fn folds_width(g: G) -> i32 {
    if (*g).fold_func.is_some() {
        FOLDS_WIDTH
    } else {
        0
    }
}

/// Gutter width: the change bar, plus the mark, number and fold columns shown
unsafe fn wanted_width(g: G) -> i32 {
    if (*g).numbers_from < 0 {
        return marks_width(g) + folds_width(g) + DIFF_GUTTER_WIDTH;
    }
    let last = (*g).buffer.line_count() - (*g).numbers_from;
    let mut digits = 1;
    let mut n = last.max(1);
    while n >= 10 {
        digits += 1;
        n /= 10;
    }
    digits = digits.max(NUMBERS_MIN_DIGITS);
    let digit_w = view(g).create_pango_layout(Some("0")).pixel_size().0;
    marks_width(g) + NUMBERS_PAD_LEFT + digits * digit_w + NUMBERS_PAD_RIGHT + folds_width(g) + DIFF_GUTTER_WIDTH
}

unsafe fn update_width(g: G) {
    let w = wanted_width(g);
    if w != (*g).width {
        (*g).width = w;
        (*g).area.set_content_width(w);
        (*g).area.set_size_request(w, -1);
    }
    (*g).area.queue_draw();
}

unsafe fn on_buffer_changed(g: G) {
    if (*g).numbers_from >= 0 {
        if (*g).live {
            update_width(g);
        } else {
            // Preview replaced by other content: numbers no longer apply
            diff_gutter_set_line_numbers((*g).view.cast(), -1);
        }
    }
    if (*g).path.is_none() {
        return;
    }
    if !(*g).live {
        // Preview replaced by other content: marks no longer apply
        diff_gutter_set_file((*g).view.cast(), std::ptr::null());
        return;
    }
    if let Some(id) = (*g).debounce_id.take() {
        id.remove();
    }
    (*g).debounce_id = Some(glib::timeout_add_local(Duration::from_millis(DEBOUNCE_MS), move || {
        // SAFETY: the source is removed when the gutter goes
        unsafe {
            (*g).debounce_id = None;
            recompute(g);
        }
        glib::ControlFlow::Break
    }));
}

/// A blob of git_read_head_blob(), carried back from the worker
struct Blob(*mut c_char, usize);
// SAFETY: g_malloc'd memory, owned by whoever holds the value
unsafe impl Send for Blob {}

unsafe fn start_head_read(g: G) {
    if let Some(c) = (*g).cancelled.take() {
        c.set(true);
    }
    let Some(path) = (*g).path.clone() else { return };
    let cancelled = Rc::new(Cell::new(false));
    (*g).cancelled = Some(cancelled.clone());
    let generation = (*g).generation;
    // The view is held until the read is back, as a GTask holds its source
    let held: gtk4::TextView = view(g).clone();
    mainloop::run_in_thread(
        move || {
            let mut len = 0usize;
            // SAFETY: a C string, a writable length
            let mut blob = unsafe { git_read_head_blob(path.as_ptr(), &mut len) };
            if !blob.is_null() && len > MAX_BYTES {
                // SAFETY: g_malloc'd by git_read_head_blob()
                unsafe { g_free(blob.cast()) };
                blob = null_mut();
            }
            Blob(blob, len)
        },
        move |blob: Blob| {
            // SAFETY: the gutter is looked up again on the live view
            unsafe { on_head_read(&held, &cancelled, generation, blob) };
        },
    );
}

unsafe fn on_head_read(held: &gtk4::TextView, cancelled: &Cell<bool>, generation: u32, blob: Blob) {
    let Blob(data, len) = blob;
    let g = gutter_of(held.upcast_ref::<gtk4::Widget>().to_glib_none().0);
    if cancelled.get() || g.is_null() || generation != (*g).generation {
        g_free(data.cast());
        return;
    }
    // Files changed elsewhere, HEAD did not: the marks are still right (the
    // line diff runs on the UI thread, not worth repeating)
    if !(*g).base.is_null()
        && !data.is_null()
        && (*g).base_len == len
        && std::slice::from_raw_parts((*g).base as *const u8, len) == std::slice::from_raw_parts(data as *const u8, len)
    {
        g_free(data.cast());
        return;
    }
    g_free((*g).base.cast());
    (*g).base = data;
    (*g).base_len = len;
    recompute(g);
}

/// Compare the buffer of text_view with the HEAD version of path (read in a
/// worker thread). NULL clears the marks. No effect if not attached.
///
/// # Safety
/// `text_view` is a widget, `path` NULL or a C string.
pub unsafe extern "C" fn diff_gutter_set_file(text_view: *mut GtkWidget, path: *const c_char) {
    let g = gutter_of(text_view);
    if g.is_null() {
        return;
    }
    let path = (!path.is_null()).then(|| CStr::from_ptr(path).to_owned());
    if path != (*g).path {
        (*g).generation = (*g).generation.wrapping_add(1);
        (*g).path = path;
        g_free((*g).base.cast());
        (*g).base = null_mut();
        (*g).base_len = 0;
        clear_marks(g);
    }
    if let Some(id) = (*g).debounce_id.take() {
        id.remove();
    }
    start_head_read(g);
}

/// Show line numbers from buffer line first_line (numbered 1); -1 hides them
///
/// # Safety
/// `text_view` is a widget.
pub unsafe extern "C" fn diff_gutter_set_line_numbers(text_view: *mut GtkWidget, first_line: c_int) {
    let g = gutter_of(text_view);
    if g.is_null() {
        return;
    }
    let from = if first_line < 0 { -1 } else { first_line };
    if from == (*g).numbers_from {
        return;
    }
    (*g).numbers_from = from;
    update_width(g);
}

/// TRUE when text_view shows line numbers
///
/// # Safety
/// `text_view` is a widget.
pub unsafe extern "C" fn diff_gutter_get_line_numbers(text_view: *mut GtkWidget) -> glib::ffi::gboolean {
    let g = gutter_of(text_view);
    (!g.is_null() && (*g).numbers_from >= 0).into()
}

/// Change marks of text_view (one per buffer line), NULL when none
///
/// # Safety
/// `text_view` is a widget, `n_lines` writable.
pub unsafe extern "C" fn diff_gutter_get_marks(text_view: *mut GtkWidget, n_lines: *mut c_uint) -> *const u8 {
    let g = gutter_of(text_view);
    *n_lines = if !g.is_null() && !(*g).marks.is_null() { (*g).n_marks } else { 0 };
    if *n_lines > 0 {
        (*g).marks
    } else {
        std::ptr::null()
    }
}

/// Also redraw widget when the marks change
///
/// # Safety
/// `text_view` is a widget, `widget` NULL or a widget.
pub unsafe extern "C" fn diff_gutter_add_companion(text_view: *mut GtkWidget, widget: *mut GtkWidget) {
    let g = gutter_of(text_view);
    if g.is_null() || (*g).companion == widget {
        return;
    }
    let slot = std::ptr::addr_of_mut!((*g).companion) as *mut *mut c_void;
    if !(*g).companion.is_null() {
        g_object_remove_weak_pointer((*g).companion.cast(), slot);
    }
    (*g).companion = widget;
    if !widget.is_null() {
        g_object_add_weak_pointer(widget.cast(), slot);
    }
}

fn all_gutters() -> Vec<G> {
    GUTTERS.with(|l| l.borrow().clone())
}

/// Read the HEAD version again for every text view showing a file
pub extern "C" fn diff_gutter_refresh_all() {
    for g in all_gutters() {
        // SAFETY: a gutter leaves the list when freed
        unsafe {
            if (*g).path.is_some() {
                start_head_read(g);
            }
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

extern "C" {
    fn pango_cairo_show_layout(cr: *mut c_void, layout: *mut c_void);
}

/// Line number right-aligned before the change bar (the cursor line is
/// brighter in editors)
unsafe fn draw_number(g: G, cr: &cairo::Context, layout: &gtk4::pango::Layout, number: i32, current: bool, y: f64,
                      bar_x: f64) {
    layout.set_text(&number.to_string());
    let w = layout.pixel_size().0;
    set_source_role(cr, if current { PAL_FG } else { PAL_FG_SUBTLE });
    cr.move_to(bar_x - NUMBERS_PAD_RIGHT as f64 - w as f64, y + view(g).pixels_above_lines() as f64);
    pango_cairo_show_layout(cr.to_raw_none().cast(),
                            ToGlibPtr::<*mut gtk4::pango::ffi::PangoLayout>::to_glib_none(layout).0.cast());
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

unsafe fn on_draw(g: G, cr: &cairo::Context, width: i32, height: i32) {
    let numbers = (*g).numbers_from >= 0;
    let debug = marks_width(g) > 0;
    if (*g).width_idle_id.is_none() && wanted_width(g) != (*g).width {
        // Font, line count or mark column changed: resize outside of drawing
        (*g).width_idle_id = Some(glib::idle_add_local(move || {
            // SAFETY: the source is removed when the gutter goes
            unsafe {
                (*g).width_idle_id = None;
                update_width(g);
            }
            glib::ControlFlow::Break
        }));
    }
    if !numbers && !debug && (*g).fold_func.is_none() && ((*g).marks.is_null() || (*g).n_marks == 0) {
        return;
    }
    let v = view(g);
    let fold_x = (width - DIFF_GUTTER_WIDTH - folds_width(g)) as f64;
    let bar_x = (width - DIFF_GUTTER_WIDTH) as f64;
    let mut layout = None;
    let mut cursor_line = -1;
    if numbers {
        layout = Some(v.create_pango_layout(None));
        if (*g).live {
            cursor_line = (*g).buffer.iter_at_mark(&(*g).buffer.get_insert()).line();
        }
    }
    let (mark_func, _, mark_data) = MARK_FUNCS.with(|m| m.get());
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
                if line >= (*g).numbers_from {
                    draw_number(g, cr, layout, line - (*g).numbers_from + 1, line == cursor_line, wy, fold_x);
                }
            }
            if let Some(fold) = (*g).fold_func {
                let state = fold((*g).view, line, (*g).fold_data);
                if state != DIFF_GUTTER_FOLD_NONE {
                    draw_fold(cr, state, fold_x, wy, bhf);
                }
            }
            if debug {
                if let Some(f) = mark_func {
                    draw_debug_marks(cr, f((*g).view, line, mark_data), wy, bhf);
                }
            }
            if (*g).marks.is_null() || line < 0 || line as u32 >= (*g).n_marks {
                break 'line;
            }
            let m = *(*g).marks.add(line as usize);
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

unsafe fn track_vadjustment(g: G) {
    if let Some((adj, a, b)) = (*g).vadj.take() {
        adj.disconnect(a);
        adj.disconnect(b);
    }
    if let Some(adj) = view(g).vadjustment() {
        // SAFETY (both): the handlers are disconnected when the gutter goes
        let a = adj.connect_value_changed(move |_| unsafe { (*g).area.queue_draw() });
        let b = adj.connect_changed(move |_| unsafe { (*g).area.queue_draw() });
        (*g).vadj = Some((adj, a, b));
    }
}

unsafe extern "C" fn diff_gutter_free(data: *mut c_void) {
    let g = data as G;
    GUTTERS.with(|l| l.borrow_mut().retain(|&x| x != g));
    if let Some(c) = (*g).cancelled.take() {
        c.set(true);
    }
    if let Some(id) = (*g).debounce_id.take() {
        id.remove();
    }
    if let Some(id) = (*g).width_idle_id.take() {
        id.remove();
    }
    if let Some(id) = (*g).changed_id.take() {
        (*g).buffer.disconnect(id);
    }
    if let Some(id) = (*g).mark_set_id.take() {
        (*g).buffer.disconnect(id);
    }
    if let Some((adj, a, b)) = (*g).vadj.take() {
        adj.disconnect(a);
        adj.disconnect(b);
    }
    if !(*g).companion.is_null() {
        g_object_remove_weak_pointer((*g).companion.cast(), std::ptr::addr_of_mut!((*g).companion).cast());
    }
    g_free((*g).base.cast());
    g_free((*g).marks.cast());
    drop(Box::from_raw(g));
}

/// A click in the mark column: the debugger's; elsewhere in the gutter, the
/// text view's cursor goes to the line's start
unsafe fn on_gutter_pressed(g: G, gesture: &gtk4::GestureClick, x: f64, y: f64) {
    let v = view(g);
    let (_, by) = v.window_to_buffer_coords(gtk4::TextWindowType::Left, x as i32, y as i32);
    let (it, _) = v.line_at_y(by);
    gesture.set_state(gtk4::EventSequenceState::Claimed);
    let width = (*g).area.width();
    let (_, click_func, mark_data) = MARK_FUNCS.with(|m| m.get());
    let line = it.line();
    if let (Some(click), true) = (click_func, x < marks_width(g) as f64) {
        click((*g).view, line, mark_data);
        return;
    }
    if let (Some(fold_click), Some(fold)) = ((*g).fold_click, (*g).fold_func) {
        if x >= (width - DIFF_GUTTER_WIDTH - folds_width(g)) as f64
            && fold((*g).view, line, (*g).fold_data) != DIFF_GUTTER_FOLD_NONE
        {
            fold_click((*g).view, line, (*g).fold_data);
            return;
        }
    }
    (*g).buffer.place_cursor(&it);
    v.grab_focus();
}

/// Set the debugger's functions (NULL: no mark column); every gutter is
/// resized and redrawn
///
/// # Safety
/// The functions take the data given.
pub unsafe extern "C" fn diff_gutter_set_mark_funcs(marks: DiffGutterMarkFunc, click: DiffGutterClickFunc,
                                                    data: *mut c_void) {
    MARK_FUNCS.with(|m| m.set((marks, click, data)));
    for g in all_gutters() {
        update_width(g);
    }
}

/// Fold arrows of an editor view (NULL fold: no column)
///
/// # Safety
/// `text_view` is a widget; the functions take the data given.
pub unsafe extern "C" fn diff_gutter_set_fold_funcs(text_view: *mut GtkWidget, fold: DiffGutterFoldFunc,
                                                    click: DiffGutterClickFunc, data: *mut c_void) {
    let g = gutter_of(text_view);
    if g.is_null() {
        return;
    }
    (*g).fold_func = fold;
    (*g).fold_click = if fold.is_some() { click } else { None };
    (*g).fold_data = data;
    update_width(g);
}

/// Redraw the marks of every gutter
pub extern "C" fn diff_gutter_queue_draw_all() {
    for g in all_gutters() {
        // SAFETY: a gutter leaves the list when freed
        unsafe { (*g).area.queue_draw() };
    }
}

/// Add a gutter column to the left of text_view. live: the buffer is
/// edited and the marks follow the edits; otherwise (preview) any change of
/// the buffer clears the marks until the next diff_gutter_set_file().
///
/// # Safety
/// `text_view` is a GtkTextView.
pub unsafe extern "C" fn diff_gutter_attach(text_view: *mut GtkWidget, live: glib::ffi::gboolean) {
    if !gutter_of(text_view).is_null() {
        return;
    }
    gtk_glue::adopt();
    let tv = gtk_glue::borrow_c(text_view).clone().downcast::<gtk4::TextView>().expect("a GtkTextView");
    let live = live != 0;
    let area = gtk4::DrawingArea::new();
    let g: G = Box::into_raw(Box::new(DiffGutter {
        view: text_view.cast(),
        area: area.clone(),
        companion: null_mut(),
        buffer: tv.buffer(),
        changed_id: None,
        mark_set_id: None,
        vadj: None,
        live,
        path: None,
        base: null_mut(),
        base_len: 0,
        marks: null_mut(),
        n_marks: 0,
        generation: 0,
        debounce_id: None,
        cancelled: None,
        numbers_from: -1,
        width: DIFF_GUTTER_WIDTH,
        width_idle_id: None,
        fold_func: None,
        fold_click: None,
        fold_data: null_mut(),
    }));
    // SAFETY (all handlers): disconnected or removed when the gutter goes
    (*g).changed_id = Some((*g).buffer.connect_changed(move |_| unsafe { on_buffer_changed(g) }));
    (*g).mark_set_id = Some((*g).buffer.connect_mark_set(move |buffer, _, mark| unsafe {
        // The cursor line number is highlighted: follow the cursor
        if (*g).live && (*g).numbers_from >= 0 && *mark == buffer.get_insert() {
            (*g).area.queue_draw();
        }
    }));

    area.set_content_width(DIFF_GUTTER_WIDTH);
    area.set_size_request(DIFF_GUTTER_WIDTH, -1);
    area.set_can_target(live);
    area.set_draw_func(move |_, cr, w, h| unsafe { on_draw(g, cr, w, h) });
    if live {
        let click = gtk4::GestureClick::new();
        click.set_button(gtk4::gdk::BUTTON_PRIMARY);
        click.connect_pressed(move |gesture, _, x, y| unsafe { on_gutter_pressed(g, gesture, x, y) });
        area.add_controller(click);
    }
    tv.set_gutter(gtk4::TextWindowType::Left, Some(&area));

    track_vadjustment(g);
    tv.connect_notify_local(Some("vadjustment"), move |_, _| unsafe { track_vadjustment(g) });

    gtk_glue::set_data_full(&tv, KEY, g.cast(), Some(diff_gutter_free));
    GUTTERS.with(|l| l.borrow_mut().insert(0, g));
}
