//! The menu of a split handle (src/widgets/split_menu.h): as soon as the
//! pointer is on the handle of a GtkPaned of the layout, a small bar offers
//! to collapse either side (or to expand the collapsed one), to put the
//! handle at one of the shares of the room (split_ratio) and, where the
//! start side has them, to give that side its default width or fit it to
//! its natural size. The bar is drawn over the window in an overlay, in the
//! middle of the handle and beside its line (which stays free to drag); it
//! hides on a press on the handle (a drag), after a click on the bar, or a
//! second after the pointer has left both.
//!
//! Written on the C API of GTK, as the C was: the share before a collapse
//! and the press position are object data of the paned.

use crate::gettext::tr_static;
use crate::theme::palette::{self, PAL_ACCENT, PAL_FG_BRIGHT, PAL_FG_MUTED};
use crate::widgets::split_ratio::{split_ratio_collapsed, split_ratio_expand, split_ratio_matches,
                                  split_ratio_position, split_ratio_reachable, split_ratio_shares, split_ratio_width,
                                  SHARES_EVEN, SHARES_SIDE, SIDE_END, SIDE_START};
use gtk4::cairo;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::graphene::ffi as graphene;
use std::f64::consts::PI;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const HIDE_DELAY_MS: c_uint = 1000; // pointer away from the handle and the bar before it hides
const BUTTON_SIZE: c_int = 20;
const BEFORE_KEY: &CStr = c"lookin-split-before"; // gdouble*: the share before a collapse
const KIND_KEY: &CStr = c"lookin-split-kind";
/// Position + 1 at the press, 0: none
const PRESS_KEY: &CStr = c"lookin-split-press";

/// SPLIT_RATIO_COUNT, SPLIT_RATIO_SLACK
const RATIO_COUNT: usize = 3;
const RATIO_SLACK: c_int = 3;
/// SplitSide
const SIDE_NONE: c_int = 0;

/// ButtonKind
const BTN_START: usize = 0; // collapse (or expand) the start side
const BTN_DEFAULT: usize = 1; // the start side at its default width
const BTN_FIT: usize = 2; // fit the start side to its content
const BTN_RATIO: usize = 3; // + index into the shares of the paned shown
const BTN_END: usize = BTN_RATIO + RATIO_COUNT;
const BTN_COUNT: usize = BTN_END + 1;

/// SplitMenuHooks
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SplitMenuHooks {
    pub sides: Option<unsafe extern "C" fn(*mut Widget, *mut c_void) -> c_int>,
    pub apply: Option<unsafe extern "C" fn(*mut Widget, c_int, *mut c_void)>,
    pub shares: Option<unsafe extern "C" fn(*mut Widget, *mut c_void) -> c_int>,
    pub default_pos: Option<unsafe extern "C" fn(*mut Widget, *mut c_void) -> c_int>,
    pub fit: Option<unsafe extern "C" fn(*mut Widget, *mut c_void) -> c_int>,
    pub data: *mut c_void,
}

pub struct SplitMenu {
    hooks: SplitMenuHooks,
    overlay: *mut Widget, // weak
    bar: *mut Widget,     // box of the buttons, in the overlay
    buttons: [*mut Widget; BTN_COUNT],
    hovered: *mut Widget, // paned whose handle has the pointer (weak), or NULL
    shown: *mut Widget,   // paned the bar is shown for (weak), or NULL
    on_bar: bool,         // the pointer is over the bar
    shares: c_int,        // shares offered for the paned shown
    n_shares: c_int,      // their number
    def: c_int,           // its default position, -1: none
    fit: c_int,           // its fitted position, -1: no fit
    hide_id: c_uint,
}

type M = *mut SplitMenu;

/// g_set_weak_pointer()
unsafe fn set_weak(slot: *mut *mut Widget, object: *mut Widget) {
    if *slot == object {
        return;
    }
    if !(*slot).is_null() {
        gobject::g_object_remove_weak_pointer((*slot).cast(), slot.cast());
    }
    *slot = object;
    if !object.is_null() {
        gobject::g_object_add_weak_pointer(object.cast(), slot.cast());
    }
}

/// g_clear_weak_pointer()
unsafe fn clear_weak(slot: *mut *mut Widget) {
    set_weak(slot, null_mut());
}

unsafe fn is_a(w: *mut Widget, t: glib::GType) -> bool {
    !w.is_null() && gobject::g_type_check_instance_is_a(w.cast(), t) != 0
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

/// An extern "C" callback of any signature as the GCallback g_signal_connect_data() takes
macro_rules! callback {
    ($f:expr, $t:ty) => {
        std::mem::transmute::<$t, unsafe extern "C" fn()>($f)
    };
}

// --- Geometry of a paned ---------------------------------------------------

unsafe fn paned_handle(paned: *mut Widget) -> *mut Widget {
    let mut c = gtk::gtk_widget_get_first_child(paned);
    while !c.is_null() {
        let name = gtk::gtk_widget_get_css_name(c);
        if !name.is_null() && CStr::from_ptr(name) == c"separator" {
            return c;
        }
        c = gtk::gtk_widget_get_next_sibling(c);
    }
    null_mut()
}

unsafe fn paned_vertical(paned: *mut Widget) -> bool {
    gtk::gtk_orientable_get_orientation(paned.cast()) == gtk::GTK_ORIENTATION_VERTICAL
}

unsafe fn int_property(paned: *mut Widget, name: &CStr) -> c_int {
    let mut v: c_int = 0;
    gobject::g_object_get(paned.cast(), name.as_ptr(), &mut v as *mut c_int, null_mut::<c_char>());
    v
}

unsafe fn paned_max(paned: *mut Widget) -> c_int {
    int_property(paned, c"max-position")
}

unsafe fn paned_min(paned: *mut Widget) -> c_int {
    int_property(paned, c"min-position")
}

unsafe fn position(paned: *mut Widget) -> c_int {
    gtk::gtk_paned_get_position(paned.cast())
}

/// Minimum size of a side along the split, so a share keeps it usable
unsafe fn child_min(paned: *mut Widget, child: *mut Widget) -> c_int {
    if child.is_null() || gtk::gtk_widget_get_visible(child) == FALSE {
        return 0;
    }
    let mut min: c_int = 0;
    gtk::gtk_widget_measure(child, gtk::gtk_orientable_get_orientation(paned.cast()), -1, &mut min, null_mut(),
                            null_mut(), null_mut());
    min
}

/// Room of the two sides (the paned's length less its handle's), as
/// GtkPaned counts it: its max position, plus the end side's minimum size
/// when that side cannot shrink. Shares are of that room.
unsafe fn paned_room(paned: *mut Widget) -> c_int {
    let mut max = paned_max(paned);
    if gtk::gtk_paned_get_shrink_end_child(paned.cast()) == FALSE {
        max += child_min(paned, gtk::gtk_paned_get_end_child(paned.cast()));
    }
    max.max(0)
}

unsafe fn clamp_position(paned: *mut Widget, pos: c_int) -> c_int {
    let (min, max) = (paned_min(paned), paned_max(paned));
    if max >= min {
        pos.clamp(min, max)
    } else {
        pos
    }
}

/// Minimum size of a side that GtkPaned enforces: 0 when it may shrink (a
/// share asked for is then given exactly, whatever the side's natural minimum)
unsafe fn start_min(paned: *mut Widget) -> c_int {
    if gtk::gtk_paned_get_shrink_start_child(paned.cast()) != FALSE {
        return 0;
    }
    child_min(paned, gtk::gtk_paned_get_start_child(paned.cast()))
}

unsafe fn end_min(paned: *mut Widget) -> c_int {
    if gtk::gtk_paned_get_shrink_end_child(paned.cast()) != FALSE {
        return 0;
    }
    child_min(paned, gtk::gtk_paned_get_end_child(paned.cast()))
}

unsafe fn both_sides_shown(paned: *mut Widget) -> bool {
    let a = gtk::gtk_paned_get_start_child(paned.cast());
    let b = gtk::gtk_paned_get_end_child(paned.cast());
    !a.is_null() && !b.is_null() && gtk::gtk_widget_get_visible(a) != FALSE && gtk::gtk_widget_get_visible(b) != FALSE
}

/// The shares of a set, as a slice
unsafe fn shares_of(set: c_int) -> &'static [f64] {
    let mut count: c_int = 0;
    let p = split_ratio_shares(set, &mut count);
    if p.is_null() || count <= 0 {
        return &[];
    }
    std::slice::from_raw_parts(p, count as usize)
}

unsafe fn hook_sides(menu: M, paned: *mut Widget) -> c_int {
    match (*menu).hooks.sides {
        Some(f) => f(paned, (*menu).hooks.data),
        None => 0,
    }
}

unsafe fn hook_shares(menu: M, paned: *mut Widget) -> c_int {
    match (*menu).hooks.shares {
        Some(f) => f(paned, (*menu).hooks.data),
        None => SHARES_EVEN,
    }
}

// --- Drawing ---------------------------------------------------------------

fn set_source(cr: &cairo::Context, role: usize, alpha: f64) {
    let (r, g, b) = palette::rgb(role);
    cr.set_source_rgba(r, g, b, alpha);
}

fn rounded_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI * 0.5, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI * 0.5);
    cr.arc(x + r, y + h - r, r, PI * 0.5, PI);
    cr.arc(x + r, y + r, r, PI, PI * 1.5);
    cr.close_path();
}

fn role_of(lit: bool, current: bool) -> usize {
    if current {
        PAL_ACCENT
    } else if lit {
        PAL_FG_BRIGHT
    } else {
        PAL_FG_MUTED
    }
}

/// A box split at share, the start part filled
fn draw_ratio(cr: &cairo::Context, share: f64, lit: bool, current: bool) {
    let (x, y, w, h) = (3.5, 5.5, 13.0, 9.0);
    let cut = x + w * share;
    cr.rectangle(x, y, cut - x, h);
    set_source(cr, role_of(lit, current), if current { 0.8 } else { 0.45 });
    let _ = cr.fill();
    rounded_rect(cr, x, y, w, h, 1.5);
    set_source(cr, role_of(lit, current), 1.0);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
    cr.move_to(cut, y);
    cr.line_to(cut, y + h);
    let _ = cr.stroke();
}

/// Lines of text of different lengths, a bar at the end of the longest
fn draw_fit(cr: &cairo::Context, lit: bool, current: bool) {
    set_source(cr, role_of(lit, current), 1.0);
    cr.set_line_width(1.6);
    cr.set_line_cap(cairo::LineCap::Round);
    const ENDS: [f64; 3] = [9.0, 13.0, 7.0];
    for (i, end) in ENDS.iter().enumerate() {
        let y = 6.5 + 3.5 * i as f64;
        cr.move_to(4.0, y);
        cr.line_to(*end, y);
    }
    let _ = cr.stroke();
    cr.set_line_width(1.2);
    cr.move_to(15.5, 4.5);
    cr.line_to(15.5, 15.5);
    let _ = cr.stroke();
}

/// A narrow start part, and a circular arrow back to it in the end part
fn draw_default(cr: &cairo::Context, lit: bool, current: bool) {
    let role = role_of(lit, current);
    let (x, y, w, h, cut) = (3.5, 5.5, 13.0, 9.0, 7.5);
    cr.rectangle(x, y, cut - x, h);
    set_source(cr, role, if current { 0.8 } else { 0.45 });
    let _ = cr.fill();
    set_source(cr, role, 1.0);
    cr.set_line_width(1.0);
    rounded_rect(cr, x, y, w, h, 1.5);
    let _ = cr.stroke();
    cr.move_to(cut, y);
    cr.line_to(cut, y + h);
    let _ = cr.stroke();
    // Three quarters of a circle, its head pointing up at the start
    let (cx, cy, r) = (12.0, 10.0, 2.4);
    cr.set_line_width(1.2);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.arc(cx, cy, r, -PI * 0.5, PI);
    let _ = cr.stroke();
    cr.move_to(cx - r - 1.3, cy + 0.9);
    cr.line_to(cx - r, cy - 0.6);
    cr.line_to(cx - r + 1.3, cy + 0.9);
    let _ = cr.stroke();
}

/// An edge with a chevron: towards it (collapse that side) or away (expand it)
fn draw_edge(cr: &cairo::Context, at_start: bool, expand: bool, lit: bool) {
    set_source(cr, if lit { PAL_FG_BRIGHT } else { PAL_FG_MUTED }, 1.0);
    cr.set_line_width(1.6);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);
    let edge = if at_start { 5.0 } else { 15.0 };
    cr.move_to(edge, 5.0);
    cr.line_to(edge, 15.0);
    let _ = cr.stroke();
    // Pointing to the start when collapsing the start side or expanding the end one
    let to_start = at_start != expand;
    let tip = if to_start { 8.5 } else { 11.5 };
    let back = if to_start { 12.5 } else { 7.5 };
    cr.move_to(back, 6.0);
    cr.line_to(tip, 10.0);
    cr.line_to(back, 14.0);
    let _ = cr.stroke();
}

unsafe fn kind_of(button: *mut Widget) -> usize {
    gobject::g_object_get_data(button.cast(), KIND_KEY.as_ptr()) as usize
}

unsafe extern "C" fn on_draw(area: *mut gtk::GtkDrawingArea, raw: *mut cairo::ffi::cairo_t, width: c_int,
                             height: c_int, data: *mut c_void) {
    let menu = data as M;
    let button = gtk::gtk_widget_get_parent(area.cast());
    let paned = (*menu).shown;
    if button.is_null() || paned.is_null() {
        return;
    }
    let cr = cairo::Context::from_raw_none(raw);
    let kind = kind_of(button);
    let state = gtk::gtk_widget_get_state_flags(button);
    let lit = state & gtk::GTK_STATE_FLAG_PRELIGHT != 0;
    let insensitive = state & gtk::GTK_STATE_FLAG_INSENSITIVE != 0;
    if insensitive {
        cr.push_group();
    }

    // Drawn left to right; a vertical paned (top / bottom) swaps the axes
    cr.translate((width - BUTTON_SIZE) as f64 * 0.5, (height - BUTTON_SIZE) as f64 * 0.5);
    if paned_vertical(paned) {
        cr.transform(cairo::Matrix::new(0.0, 1.0, 1.0, 0.0, 0.0, 0.0));
    }
    let pos = position(paned);
    let max = paned_room(paned);
    let collapsed = split_ratio_collapsed(pos, max);
    let near = |p: c_int| p >= 0 && (pos - p).abs() <= RATIO_SLACK;
    if kind == BTN_START {
        draw_edge(&cr, true, collapsed == SIDE_START, lit);
    } else if kind == BTN_END {
        draw_edge(&cr, false, collapsed == SIDE_END, lit);
    } else if kind == BTN_DEFAULT {
        draw_default(&cr, lit, collapsed == SIDE_NONE && near((*menu).def));
    } else if kind == BTN_FIT {
        draw_fit(&cr, lit, collapsed == SIDE_NONE && near((*menu).fit));
    } else {
        if (kind - BTN_RATIO) as c_int >= (*menu).n_shares {
            return;
        }
        let share = shares_of((*menu).shares)[kind - BTN_RATIO];
        let current = collapsed == SIDE_NONE &&
                      split_ratio_matches(pos, max, share, start_min(paned), end_min(paned)) != FALSE;
        draw_ratio(&cr, share, lit, current);
    }
    if insensitive {
        let _ = cr.pop_group_to_source();
        let _ = cr.paint_with_alpha(0.35);
    }
}

// --- Showing and hiding ----------------------------------------------------

unsafe fn clear_timer(id: &mut c_uint) {
    if *id != 0 {
        glib::g_source_remove(*id);
        *id = 0;
    }
}

/// Hide the bar (and forget a pending show)
///
/// # Safety
/// `menu` is NULL or a menu of split_menu_new() not freed.
#[no_mangle]
pub unsafe extern "C" fn split_menu_hide(menu: M) {
    if menu.is_null() {
        return;
    }
    clear_timer(&mut (*menu).hide_id);
    if !(*menu).bar.is_null() {
        gtk::gtk_widget_set_visible((*menu).bar, FALSE);
    }
    clear_weak(&mut (*menu).shown);
    (*menu).on_bar = false;
}

unsafe fn side_tooltip(paned: *mut Widget, at_start: bool, expand: bool) -> *const c_char {
    if paned_vertical(paned) {
        return match (expand, at_start) {
            (true, true) => tr_static("Expand the Top Side"),
            (true, false) => tr_static("Expand the Bottom Side"),
            (false, true) => tr_static("Collapse the Top Side"),
            (false, false) => tr_static("Collapse the Bottom Side"),
        };
    }
    match (expand, at_start) {
        (true, true) => tr_static("Expand the Left Side"),
        (true, false) => tr_static("Expand the Right Side"),
        (false, true) => tr_static("Collapse the Left Side"),
        (false, false) => tr_static("Collapse the Right Side"),
    }
}

/// The tooltips of the even shares name the sides: "a third" alone does
/// not say which one
fn even_tip(vertical: bool, i: usize) -> *const c_char {
    match (vertical, i) {
        (false, 0) => tr_static("Left Side a Third, Right Side Two Thirds"),
        (false, 2) => tr_static("Left Side Two Thirds, Right Side a Third"),
        (true, 0) => tr_static("Top Side a Third, Bottom Side Two Thirds"),
        (true, 2) => tr_static("Top Side Two Thirds, Bottom Side a Third"),
        _ => tr_static("Split in Half (Double-Click the Border)"),
    }
}

unsafe fn queue_draw_child(button: *mut Widget) {
    gtk::gtk_widget_queue_draw(gtk::gtk_button_get_child(button.cast()));
}

/// Buttons for the paned shown: which ones, their tooltips and sensitivity
unsafe fn update_buttons(menu: M, sides: c_int) {
    let m = &mut *menu;
    let paned = m.shown;
    let pos = position(paned);
    let max = paned_room(paned);
    let collapsed = split_ratio_collapsed(pos, max);
    let (smin, emin) = (start_min(paned), end_min(paned));

    // A side collapses only if the paned lets it shrink to nothing; the
    // collapsed side can always expand
    let start_ok = collapsed == SIDE_START ||
                   (sides & SIDE_START != 0 && gtk::gtk_paned_get_shrink_start_child(paned.cast()) != FALSE);
    let end_ok = collapsed == SIDE_END ||
                 (sides & SIDE_END != 0 && gtk::gtk_paned_get_shrink_end_child(paned.cast()) != FALSE);
    gtk::gtk_widget_set_visible(m.buttons[BTN_START], start_ok as Gboolean);
    gtk::gtk_widget_set_visible(m.buttons[BTN_END], end_ok as Gboolean);
    gtk::gtk_widget_set_tooltip_text(m.buttons[BTN_START], side_tooltip(paned, true, collapsed == SIDE_START));
    gtk::gtk_widget_set_tooltip_text(m.buttons[BTN_END], side_tooltip(paned, false, collapsed == SIDE_END));

    let vertical = paned_vertical(paned);
    let side = m.shares == SHARES_SIDE;
    let shares = shares_of(m.shares);
    m.n_shares = shares.len() as c_int;
    for i in 0..RATIO_COUNT {
        let b = m.buttons[BTN_RATIO + i];
        gtk::gtk_widget_set_visible(b, (i < shares.len()) as Gboolean);
        if i >= shares.len() {
            continue;
        }
        // The double click puts the default width, or fits, rather than
        // halves where the paned has them
        let tip = if side {
            // A fifth, then a half
            if i + 1 < shares.len() {
                if vertical {
                    tr_static("Top Side a Fifth, Bottom Side Four Fifths")
                } else {
                    tr_static("Left Side a Fifth, Right Side Four Fifths")
                }
            } else {
                tr_static("Split in Half")
            }
        } else if i == 1 && (m.def >= 0 || m.fit >= 0) {
            tr_static("Split in Half")
        } else {
            even_tip(vertical, i)
        };
        gtk::gtk_widget_set_tooltip_text(b, tip);
        gtk::gtk_widget_set_sensitive(b, split_ratio_reachable(max, shares[i], smin, emin));
    }
    gtk::gtk_widget_set_visible(m.buttons[BTN_DEFAULT], (m.def >= 0) as Gboolean);
    gtk::gtk_widget_set_tooltip_text(m.buttons[BTN_DEFAULT], tr_static("Default Width (Double-Click the Border)"));
    gtk::gtk_widget_set_visible(m.buttons[BTN_FIT], (m.fit >= 0) as Gboolean);
    gtk::gtk_widget_set_tooltip_text(m.buttons[BTN_FIT],
                                     if m.def >= 0 {
                                         tr_static("Fit to the Widest Name")
                                     } else {
                                         tr_static("Fit to the Widest Name (Double-Click the Border)")
                                     });
    for b in m.buttons {
        queue_draw_child(b);
    }
}

/// Place the bar in the middle of the handle of the paned shown, beside its
/// line (after it, or before it at the edge of the window): the line stays
/// free to drag
unsafe fn place_bar(menu: M) -> bool {
    let m = &mut *menu;
    let paned = m.shown;
    let handle = paned_handle(paned);
    let over = m.overlay;
    if handle.is_null() || over.is_null() {
        return false;
    }
    let vertical = paned_vertical(paned);
    // The bar runs along the handle: across a vertical paned's horizontal line
    gtk::gtk_orientable_set_orientation(m.bar.cast(),
                                        if vertical { gtk::GTK_ORIENTATION_HORIZONTAL } else { gtk::GTK_ORIENTATION_VERTICAL });
    // Measured shown (a hidden widget measures 0) and without the margins
    // that placed it last time (they count in the size)
    gtk::gtk_widget_set_margin_start(m.bar, 0);
    gtk::gtk_widget_set_margin_top(m.bar, 0);
    let (mut bw, mut bh): (c_int, c_int) = (0, 0);
    gtk::gtk_widget_measure(m.bar, gtk::GTK_ORIENTATION_HORIZONTAL, -1, null_mut(), &mut bw, null_mut(), null_mut());
    gtk::gtk_widget_measure(m.bar, gtk::GTK_ORIENTATION_VERTICAL, -1, null_mut(), &mut bh, null_mut(), null_mut());
    let (ow, oh) = (gtk::gtk_widget_get_width(over), gtk::gtk_widget_get_height(over));
    let (hw, hh) = (gtk::gtk_widget_get_width(handle), gtk::gtk_widget_get_height(handle));
    let origin = graphene::graphene_point_t { x: 0.0, y: 0.0 };
    let mut at = graphene::graphene_point_t { x: 0.0, y: 0.0 };
    if ow <= 0 || oh <= 0 || hw <= 0 || hh <= 0 || bw <= 0 || bh <= 0 ||
       gtk::gtk_widget_compute_point(handle, over, &origin, &mut at) == FALSE
    {
        return false;
    }
    let (ax, ay) = (at.x as f64, at.y as f64);
    // Visible part of the handle (the window may cut it)
    let from = (if vertical { ax } else { ay }).max(0.0);
    let to = (if vertical { ax + hw as f64 } else { ay + hh as f64 }).min(if vertical { ow } else { oh } as f64);
    let length = if vertical { bw } else { bh } as f64;
    let limit = if vertical { ow } else { oh } as f64;
    let start = ((from + to - length) * 0.5).clamp(0.0, (limit - length).max(0.0));
    let thick = if vertical { bh } else { bw } as f64;
    let room = if vertical { oh } else { ow } as f64;
    let mut across = if vertical { ay + hh as f64 } else { ax + hw as f64 };
    if across + thick > room {
        across = (if vertical { ay } else { ax }) - thick;
    }
    across = across.clamp(0.0, (room - thick).max(0.0));
    gtk::gtk_widget_set_margin_start(m.bar, (if vertical { start } else { across }) as c_int);
    gtk::gtk_widget_set_margin_top(m.bar, (if vertical { across } else { start }) as c_int);
    true
}

/// Fitted position of the start side of paned, clamped to its range; -1: none
unsafe fn paned_fit(menu: M, paned: *mut Widget) -> c_int {
    let fit = match (*menu).hooks.fit {
        Some(f) => f(paned, (*menu).hooks.data),
        None => -1,
    };
    if fit >= 0 {
        clamp_position(paned, fit)
    } else {
        -1
    }
}

/// Default position of the start side of paned, clamped to its range; -1: none
unsafe fn paned_default(menu: M, paned: *mut Widget) -> c_int {
    let width = match (*menu).hooks.default_pos {
        Some(f) => f(paned, (*menu).hooks.data),
        None => -1,
    };
    let def = split_ratio_width(width, paned_room(paned), start_min(paned), end_min(paned));
    if def >= 0 {
        clamp_position(paned, def)
    } else {
        -1
    }
}

unsafe fn show_for(menu: M, paned: *mut Widget) {
    if (*menu).bar.is_null() || gtk::gtk_widget_get_mapped(paned) == FALSE || !both_sides_shown(paned) {
        return;
    }
    let sides = hook_sides(menu, paned);
    if sides < 0 {
        return;
    }
    set_weak(&mut (*menu).shown, paned);
    (*menu).shares = hook_shares(menu, paned);
    (*menu).def = paned_default(menu, paned);
    (*menu).fit = paned_fit(menu, paned);
    update_buttons(menu, sides);
    gtk::gtk_widget_set_visible((*menu).bar, TRUE);
    if !place_bar(menu) {
        split_menu_hide(menu);
    }
}

unsafe extern "C" fn hide_now(data: *mut c_void) -> Gboolean {
    let menu = data as M;
    (*menu).hide_id = 0;
    if !(*menu).on_bar && (*menu).hovered.is_null() {
        split_menu_hide(menu);
    }
    glib::G_SOURCE_REMOVE
}

unsafe fn schedule_hide(menu: M) {
    clear_timer(&mut (*menu).hide_id);
    if !(*menu).shown.is_null() {
        (*menu).hide_id = glib::g_timeout_add(HIDE_DELAY_MS, Some(hide_now), menu.cast());
    }
}

// --- Pointer on a handle ---------------------------------------------------

unsafe fn handle_pointer(menu: M, ctrl: *mut gtk::GtkEventController) {
    let paned = gtk::gtk_widget_get_parent(gtk::gtk_event_controller_get_widget(ctrl));
    if gtk::gtk_event_controller_get_current_event_state(ctrl) & gdk::GDK_BUTTON1_MASK != 0 {
        split_menu_hide(menu); // a drag
        return;
    }
    set_weak(&mut (*menu).hovered, paned);
    clear_timer(&mut (*menu).hide_id);
    if (*menu).shown == paned {
        return; // the bar stays where it is
    }
    if !(*menu).shown.is_null() {
        split_menu_hide(menu);
    }
    show_for(menu, paned);
}

type MotionHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerMotion, f64, f64, *mut c_void);
type LeaveHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerMotion, *mut c_void);

unsafe extern "C" fn on_handle_enter(ctrl: *mut gtk::GtkEventControllerMotion, _x: f64, _y: f64, data: *mut c_void) {
    handle_pointer(data as M, ctrl.cast());
}

/// Also after a drag: the bar comes back on the first move
unsafe extern "C" fn on_handle_motion(ctrl: *mut gtk::GtkEventControllerMotion, _x: f64, _y: f64, data: *mut c_void) {
    handle_pointer(data as M, ctrl.cast());
}

unsafe extern "C" fn on_handle_leave(_ctrl: *mut gtk::GtkEventControllerMotion, data: *mut c_void) {
    let menu = data as M;
    clear_weak(&mut (*menu).hovered);
    schedule_hide(menu);
}

// --- The bar ---------------------------------------------------------------

unsafe fn move_handle(menu: M, paned: *mut Widget, pos: c_int) {
    let cur = position(paned);
    let max = paned_room(paned);
    let pos = clamp_position(paned, pos);
    // Remember the share before a collapse, to expand back to it
    if split_ratio_collapsed(cur, max) == SIDE_NONE && split_ratio_collapsed(pos, max) != SIDE_NONE && max > 0 {
        let before = glib::g_malloc(std::mem::size_of::<f64>()) as *mut f64;
        *before = cur as f64 / max as f64;
        gobject::g_object_set_data_full(paned.cast(), BEFORE_KEY.as_ptr(), before.cast(), Some(glib::g_free));
    }
    match (*menu).hooks.apply {
        Some(f) => f(paned, pos, (*menu).hooks.data),
        None => gtk::gtk_paned_set_position(paned.cast(), pos),
    }
}

/// Expand the collapsed side of paned back to the share it had
unsafe fn expand_collapsed(menu: M, paned: *mut Widget) {
    let before = gobject::g_object_get_data(paned.cast(), BEFORE_KEY.as_ptr()) as *const f64;
    let share = if before.is_null() { -1.0 } else { *before };
    move_handle(menu, paned, split_ratio_expand(paned_room(paned), share, start_min(paned), end_min(paned)));
}

unsafe extern "C" fn on_button_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let menu = data as M;
    let paned = (*menu).shown;
    if paned.is_null() {
        return;
    }
    gobject::g_object_ref(paned.cast());
    let kind = kind_of(button.cast());
    let pos = position(paned);
    let max = paned_room(paned);
    let (smin, emin) = (start_min(paned), end_min(paned));
    let collapsed = split_ratio_collapsed(pos, max);
    split_menu_hide(menu); // the handle moves away from the bar
    let target = if (kind == BTN_START && collapsed == SIDE_START) || (kind == BTN_END && collapsed == SIDE_END) {
        expand_collapsed(menu, paned);
        None
    } else if kind == BTN_START {
        Some(paned_min(paned))
    } else if kind == BTN_END {
        Some(max)
    } else if kind == BTN_DEFAULT || kind == BTN_FIT {
        // Measured again: the font or the rows may have changed
        let t = if kind == BTN_DEFAULT { paned_default(menu, paned) } else { paned_fit(menu, paned) };
        if t < 0 {
            None
        } else {
            Some(t)
        }
    } else {
        let shares = shares_of(hook_shares(menu, paned));
        shares.get(kind - BTN_RATIO).map(|s| split_ratio_position(max, *s, smin, emin))
    };
    if let Some(t) = target {
        move_handle(menu, paned, t);
    }
    gobject::g_object_unref(paned.cast());
}

// --- A collapsed side ------------------------------------------------------

/// The side of paned collapsed at its border, with both sides shown
unsafe fn paned_collapsed(paned: *mut Widget) -> c_int {
    if !both_sides_shown(paned) {
        return SIDE_NONE;
    }
    split_ratio_collapsed(position(paned), paned_room(paned))
}

unsafe fn collapsed_tooltip(paned: *mut Widget, side: c_int) -> *const c_char {
    let start = side == SIDE_START;
    if paned_vertical(paned) {
        return if start {
            tr_static("Top Side Collapsed: Click to Expand")
        } else {
            tr_static("Bottom Side Collapsed: Click to Expand")
        };
    }
    if start {
        tr_static("Left Side Collapsed: Click to Expand")
    } else {
        tr_static("Right Side Collapsed: Click to Expand")
    }
}

/// Mark the handle of a collapsed split (the theme draws it as a coloured
/// strip, so the collapsed side can be seen at the window's edge)
unsafe fn update_collapsed_mark(paned: *mut Widget) {
    let handle = paned_handle(paned);
    if handle.is_null() {
        return;
    }
    let side = paned_collapsed(paned);
    if side == SIDE_NONE {
        gtk::gtk_widget_remove_css_class(handle, c"collapsed".as_ptr());
        gtk::gtk_widget_set_tooltip_text(handle, std::ptr::null());
    } else {
        gtk::gtk_widget_add_css_class(handle, c"collapsed".as_ptr());
        gtk::gtk_widget_set_tooltip_text(handle, collapsed_tooltip(paned, side));
    }
}

type NotifyHandler = unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, *mut c_void);

unsafe extern "C" fn on_paned_geometry(object: *mut gobject::GObject, _p: *mut gobject::GParamSpec, _d: *mut c_void) {
    update_collapsed_mark(object.cast());
}

unsafe extern "C" fn on_side_visible(_child: *mut gobject::GObject, _p: *mut gobject::GParamSpec, data: *mut c_void) {
    update_collapsed_mark(data.cast());
}

/// Follow the visibility of the sides of paned (a hidden side has no border)
unsafe fn watch_sides(paned: *mut Widget) {
    let sides = [gtk::gtk_paned_get_start_child(paned.cast()), gtk::gtk_paned_get_end_child(paned.cast())];
    for side in sides {
        if side.is_null() {
            continue;
        }
        gobject::g_signal_handlers_disconnect_matched(side.cast(),
                                                      gobject::G_SIGNAL_MATCH_FUNC | gobject::G_SIGNAL_MATCH_DATA, 0,
                                                      0, null_mut(), on_side_visible as *mut c_void, paned.cast());
        gobject::g_signal_connect_object(side.cast(), c"notify::visible".as_ptr(),
                                         Some(callback!(on_side_visible, NotifyHandler)), paned.cast(), 0);
    }
    update_collapsed_mark(paned);
}

unsafe extern "C" fn on_paned_child(object: *mut gobject::GObject, _p: *mut gobject::GParamSpec, _d: *mut c_void) {
    watch_sides(object.cast());
}

/// A click on the handle of a collapsed split (without a drag: the handle
/// has not moved) expands the side back. The press position is kept on the
/// paned.
unsafe extern "C" fn on_paned_event(ctrl: *mut gtk::GtkEventControllerLegacy, event: *mut gdk::GdkEvent,
                                    data: *mut c_void) -> Gboolean {
    let menu = data as M;
    let paned = gtk::gtk_event_controller_get_widget(ctrl.cast());
    let kind = gdk::gdk_event_get_event_type(event);
    if kind != gdk::GDK_BUTTON_PRESS && kind != gdk::GDK_BUTTON_RELEASE {
        return FALSE;
    }
    if gdk::gdk_button_event_get_button(event.cast()) != gdk::GDK_BUTTON_PRIMARY as c_uint {
        return FALSE;
    }
    let pos = position(paned);
    if kind == gdk::GDK_BUTTON_PRESS {
        let handle = paned_handle(paned);
        let (mut x, mut y) = (0.0, 0.0);
        let mut on_handle = false;
        if !handle.is_null() && gtk::gtk_widget_has_css_class(handle, c"collapsed".as_ptr()) != FALSE &&
           gdk::gdk_event_get_position(event, &mut x, &mut y) != FALSE
        {
            let native = gtk::gtk_widget_get_native(paned);
            let (mut nx, mut ny) = (0.0, 0.0);
            if !native.is_null() {
                gtk::gtk_native_get_surface_transform(native, &mut nx, &mut ny);
            }
            let p = graphene::graphene_point_t { x: (x - nx) as f32, y: (y - ny) as f32 };
            let mut at = graphene::graphene_point_t { x: 0.0, y: 0.0 };
            on_handle = gtk::gtk_widget_compute_point(native.cast(), handle, &p, &mut at) != FALSE &&
                        gtk::gtk_widget_contains(handle, at.x as f64, at.y as f64) != FALSE;
        }
        let v = if on_handle { pos + 1 } else { 0 };
        gobject::g_object_set_data(paned.cast(), PRESS_KEY.as_ptr(), v as isize as *mut c_void);
        return FALSE;
    }
    let pressed = gobject::g_object_get_data(paned.cast(), PRESS_KEY.as_ptr()) as isize as c_int;
    gobject::g_object_set_data(paned.cast(), PRESS_KEY.as_ptr(), null_mut());
    if pressed == 0 || pressed - 1 != pos || paned_collapsed(paned) == SIDE_NONE {
        return FALSE;
    }
    if hook_sides(menu, paned) < 0 {
        return FALSE;
    }
    split_menu_hide(menu);
    expand_collapsed(menu, paned);
    FALSE
}

unsafe extern "C" fn on_bar_enter(_ctrl: *mut gtk::GtkEventControllerMotion, _x: f64, _y: f64, data: *mut c_void) {
    let menu = data as M;
    (*menu).on_bar = true;
    clear_timer(&mut (*menu).hide_id);
}

unsafe extern "C" fn on_bar_leave(_ctrl: *mut gtk::GtkEventControllerMotion, data: *mut c_void) {
    let menu = data as M;
    (*menu).on_bar = false;
    if (*menu).hovered.is_null() {
        schedule_hide(menu);
    }
}

unsafe extern "C" fn on_button_state(button: *mut Widget, _previous: gtk::GtkStateFlags, _data: *mut c_void) {
    queue_draw_child(button);
}

/// The overlay the bar is shown in (over every paned attached); no bar before
///
/// # Safety
/// `menu` is NULL or a live menu, `overlay` NULL or a GtkOverlay.
#[no_mangle]
pub unsafe extern "C" fn split_menu_set_overlay(menu: M, overlay: *mut gtk::GtkOverlay) {
    if menu.is_null() || overlay.is_null() || !(*menu).bar.is_null() {
        return;
    }
    set_weak(&mut (*menu).overlay, overlay.cast());
    let bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 1);
    gtk::gtk_widget_set_name(bar, c"split-menu".as_ptr());
    gtk::gtk_widget_set_halign(bar, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_set_valign(bar, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_set_visible(bar, FALSE);
    type ClickHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
    type StateHandler = unsafe extern "C" fn(*mut Widget, gtk::GtkStateFlags, *mut c_void);
    for i in 0..BTN_COUNT {
        let b = gtk::gtk_button_new();
        gtk::gtk_button_set_has_frame(b.cast(), FALSE);
        gtk::gtk_widget_set_focusable(b, FALSE);
        gtk::gtk_widget_add_css_class(b, c"split-menu-btn".as_ptr());
        gobject::g_object_set_data(b.cast(), KIND_KEY.as_ptr(), i as *mut c_void);
        let area = gtk::gtk_drawing_area_new();
        gtk::gtk_drawing_area_set_content_width(area.cast(), BUTTON_SIZE);
        gtk::gtk_drawing_area_set_content_height(area.cast(), BUTTON_SIZE);
        gtk::gtk_drawing_area_set_draw_func(area.cast(), Some(on_draw), menu.cast(), None);
        gtk::gtk_button_set_child(b.cast(), area);
        connect(b.cast(), c"clicked", callback!(on_button_clicked, ClickHandler), menu.cast());
        connect(b.cast(), c"state-flags-changed", callback!(on_button_state, StateHandler), null_mut());
        gtk::gtk_box_append(bar.cast(), b);
        (*menu).buttons[i] = b;
    }
    let motion = gtk::gtk_event_controller_motion_new();
    connect(motion.cast(), c"enter", callback!(on_bar_enter, MotionHandler), menu.cast());
    connect(motion.cast(), c"leave", callback!(on_bar_leave, LeaveHandler), menu.cast());
    gtk::gtk_widget_add_controller(bar, motion);
    gtk::gtk_overlay_add_overlay(overlay, bar);
    (*menu).bar = bar;
}

/// The double click on the handle of paned: give its start side its
/// default width where the default hook gives a position, else fit that
/// side to its content where the fit hook does, else put the handle at a
/// half
///
/// # Safety
/// `menu` is NULL or a live menu, `paned` NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn split_menu_reset(menu: M, paned: *mut Widget) {
    if menu.is_null() || !is_a(paned, gtk::gtk_paned_get_type()) || !both_sides_shown(paned) {
        return;
    }
    if hook_sides(menu, paned) < 0 {
        return;
    }
    split_menu_hide(menu);
    let mut target = paned_default(menu, paned);
    if target < 0 {
        target = paned_fit(menu, paned);
    }
    if target < 0 {
        target = split_ratio_position(paned_room(paned), 0.5, start_min(paned), end_min(paned));
    }
    move_handle(menu, paned, target);
}

/// Show the bar when the pointer rests on the handle of paned
///
/// # Safety
/// `menu` is NULL or a menu alive as long as paned, `paned` NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn split_menu_attach(menu: M, paned: *mut Widget) {
    let handle = if !menu.is_null() && is_a(paned, gtk::gtk_paned_get_type()) { paned_handle(paned) } else { null_mut() };
    if handle.is_null() {
        return;
    }
    let motion = gtk::gtk_event_controller_motion_new();
    connect(motion.cast(), c"enter", callback!(on_handle_enter, MotionHandler), menu.cast());
    connect(motion.cast(), c"motion", callback!(on_handle_motion, MotionHandler), menu.cast());
    connect(motion.cast(), c"leave", callback!(on_handle_leave, LeaveHandler), menu.cast());
    gtk::gtk_widget_add_controller(handle, motion);

    let legacy = gtk::gtk_event_controller_legacy_new();
    gtk::gtk_event_controller_set_propagation_phase(legacy, gtk::GTK_PHASE_CAPTURE);
    type EventHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerLegacy, *mut gdk::GdkEvent, *mut c_void)
                                             -> Gboolean;
    connect(legacy.cast(), c"event", callback!(on_paned_event, EventHandler), menu.cast());
    gtk::gtk_widget_add_controller(paned, legacy);

    connect(paned.cast(), c"notify::position", callback!(on_paned_geometry, NotifyHandler), null_mut());
    connect(paned.cast(), c"notify::max-position", callback!(on_paned_geometry, NotifyHandler), null_mut());
    connect(paned.cast(), c"notify::start-child", callback!(on_paned_child, NotifyHandler), null_mut());
    connect(paned.cast(), c"notify::end-child", callback!(on_paned_child, NotifyHandler), null_mut());
    watch_sides(paned);
}

/// A menu with hooks (NULL: none)
///
/// # Safety
/// `hooks` is NULL or a SplitMenuHooks.
#[no_mangle]
pub unsafe extern "C" fn split_menu_new(hooks: *const SplitMenuHooks) -> M {
    let menu = Box::new(SplitMenu {
        hooks: if hooks.is_null() {
            SplitMenuHooks { sides: None, apply: None, shares: None, default_pos: None, fit: None, data: null_mut() }
        } else {
            *hooks
        },
        overlay: null_mut(),
        bar: null_mut(),
        buttons: [null_mut(); BTN_COUNT],
        hovered: null_mut(),
        shown: null_mut(),
        on_bar: false,
        shares: SHARES_EVEN,
        n_shares: 0,
        def: 0,
        fit: -1,
        hide_id: 0,
    });
    Box::into_raw(menu)
}

/// # Safety
/// `menu` is NULL or a menu of split_menu_new(), not used after.
#[no_mangle]
pub unsafe extern "C" fn split_menu_free(menu: M) {
    if menu.is_null() {
        return;
    }
    clear_timer(&mut (*menu).hide_id);
    clear_weak(&mut (*menu).hovered);
    clear_weak(&mut (*menu).shown);
    clear_weak(&mut (*menu).overlay);
    drop(Box::from_raw(menu));
}
