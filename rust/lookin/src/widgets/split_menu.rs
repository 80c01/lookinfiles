//! The menu of a split handle (widgets/split_menu.rs): as soon as the
//! pointer is on the handle of a GtkPaned of the layout, a small bar offers
//! to collapse either side (or to expand the collapsed one), to put the
//! handle at one of the shares of the room (split_ratio) and, where the
//! start side has them, to give that side its default width or fit it to
//! its natural size. The bar is drawn over the window in an overlay, in the
//! middle of the handle and beside its line (which stays free to drag); it
//! hides on a press on the handle (a drag), after a click on the bar, or a
//! second after the pointer has left both.
//!
//! Rust API: `SplitMenu::new()` with its `SplitMenuHooks`, then
//! `set_overlay()`, `attach()`, `reset()`, `hide()`. The share before a
//! collapse is Rust data of the paned.

#![forbid(unsafe_code)]

use crate::gettext::tr_static_cstr;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::theme::palette::{self, PAL_ACCENT, PAL_FG_BRIGHT, PAL_FG_MUTED};
use crate::widgets::split_ratio::{split_ratio_collapsed, split_ratio_expand, split_ratio_matches,
                                  split_ratio_position, split_ratio_reachable, split_ratio_shares, split_ratio_width,
                                  SHARES_EVEN, SHARES_SIDE, SIDE_END, SIDE_START};
use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{cairo, gdk, glib, graphene};
use std::cell::{Cell, OnceCell, RefCell};
use std::f64::consts::PI;
use std::ffi::{c_int, CStr};
use std::rc::{Rc, Weak};
use std::time::Duration;

const HIDE_DELAY_MS: u64 = 1000; // pointer away from the handle and the bar before it hides
const BUTTON_SIZE: c_int = 20;
const BEFORE_KEY: &str = "lookin-split-before"; // f64: the share before a collapse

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

/// A hook on a paned giving a number
pub type PanedHook = Box<dyn Fn(&gtk::Paned) -> c_int>;

/// What the owner of the menu decides (None: the default)
#[derive(Default)]
pub struct SplitMenuHooks {
    /// SIDE_* that may collapse; negative: no bar for that paned (default 0)
    pub sides: Option<PanedHook>,
    /// Put the handle at a position (default: set the position)
    pub apply: Option<Box<dyn Fn(&gtk::Paned, c_int)>>,
    /// SHARES_* offered (default SHARES_EVEN)
    pub shares: Option<PanedHook>,
    /// The start side's default width, -1: none (default)
    pub default_pos: Option<PanedHook>,
    /// The start side's fitted position, -1: none (default)
    pub fit: Option<PanedHook>,
}

struct Inner {
    hooks: SplitMenuHooks,
    overlay: glib::WeakRef<gtk::Overlay>,
    bar: OnceCell<gtk::Box>,              // box of the buttons, in the overlay
    buttons: OnceCell<Vec<gtk::Button>>,  // BTN_COUNT of them
    hovered: glib::WeakRef<gtk::Widget>,  // paned whose handle has the pointer
    shown: glib::WeakRef<gtk::Paned>,     // paned the bar is shown for
    on_bar: Cell<bool>,                   // the pointer is over the bar
    shares: Cell<c_int>,                  // shares offered for the paned shown
    n_shares: Cell<c_int>,                // their number
    def: Cell<c_int>,                     // its default position, -1: none
    fit: Cell<c_int>,                     // its fitted position, -1: no fit
    hide_id: Cell<Option<glib::SourceId>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(id) = self.hide_id.take() {
            id.remove();
        }
    }
}

/// The menu of the split handles of a window (cloned: the same menu)
#[derive(Clone)]
pub struct SplitMenu(Rc<Inner>);

// --- Geometry of a paned ---------------------------------------------------

fn paned_handle(paned: &gtk::Paned) -> Option<gtk::Widget> {
    let mut c = paned.first_child();
    while let Some(child) = c {
        if child.css_name() == "separator" {
            return Some(child);
        }
        c = child.next_sibling();
    }
    None
}

fn paned_vertical(paned: &gtk::Paned) -> bool {
    paned.orientation() == gtk::Orientation::Vertical
}

fn paned_max(paned: &gtk::Paned) -> c_int {
    paned.property::<c_int>("max-position")
}

fn paned_min(paned: &gtk::Paned) -> c_int {
    paned.property::<c_int>("min-position")
}

/// Minimum size of a side along the split, so a share keeps it usable
fn child_min(paned: &gtk::Paned, child: Option<gtk::Widget>) -> c_int {
    match child {
        Some(c) if c.get_visible() => c.measure(paned.orientation(), -1).0,
        _ => 0,
    }
}

/// Room of the two sides (the paned's length less its handle's), as
/// GtkPaned counts it: its max position, plus the end side's minimum size
/// when that side cannot shrink. Shares are of that room.
fn paned_room(paned: &gtk::Paned) -> c_int {
    let mut max = paned_max(paned);
    if !paned.shrinks_end_child() {
        max += child_min(paned, paned.end_child());
    }
    max.max(0)
}

fn clamp_position(paned: &gtk::Paned, pos: c_int) -> c_int {
    let (min, max) = (paned_min(paned), paned_max(paned));
    if max >= min {
        pos.clamp(min, max)
    } else {
        pos
    }
}

/// Minimum size of a side that GtkPaned enforces: 0 when it may shrink (a
/// share asked for is then given exactly, whatever the side's natural minimum)
fn start_min(paned: &gtk::Paned) -> c_int {
    if paned.shrinks_start_child() {
        return 0;
    }
    child_min(paned, paned.start_child())
}

fn end_min(paned: &gtk::Paned) -> c_int {
    if paned.shrinks_end_child() {
        return 0;
    }
    child_min(paned, paned.end_child())
}

fn both_sides_shown(paned: &gtk::Paned) -> bool {
    paned.start_child().is_some_and(|a| a.get_visible()) && paned.end_child().is_some_and(|b| b.get_visible())
}

/// The shares of a set, as a slice
fn shares_of(set: c_int) -> &'static [f64] {
    split_ratio_shares(set)
}

/// A translated string as a &str
fn text(s: &'static CStr) -> &'static str {
    s.to_str().unwrap_or_default()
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

fn side_tooltip(paned: &gtk::Paned, at_start: bool, expand: bool) -> &'static CStr {
    if paned_vertical(paned) {
        return match (expand, at_start) {
            (true, true) => tr_static_cstr("Expand the Top Side"),
            (true, false) => tr_static_cstr("Expand the Bottom Side"),
            (false, true) => tr_static_cstr("Collapse the Top Side"),
            (false, false) => tr_static_cstr("Collapse the Bottom Side"),
        };
    }
    match (expand, at_start) {
        (true, true) => tr_static_cstr("Expand the Left Side"),
        (true, false) => tr_static_cstr("Expand the Right Side"),
        (false, true) => tr_static_cstr("Collapse the Left Side"),
        (false, false) => tr_static_cstr("Collapse the Right Side"),
    }
}

/// The tooltips of the even shares name the sides: "a third" alone does
/// not say which one
fn even_tip(vertical: bool, i: usize) -> &'static CStr {
    match (vertical, i) {
        (false, 0) => tr_static_cstr("Left Side a Third, Right Side Two Thirds"),
        (false, 2) => tr_static_cstr("Left Side Two Thirds, Right Side a Third"),
        (true, 0) => tr_static_cstr("Top Side a Third, Bottom Side Two Thirds"),
        (true, 2) => tr_static_cstr("Top Side Two Thirds, Bottom Side a Third"),
        _ => tr_static_cstr("Split in Half (Double-Click the Border)"),
    }
}

fn queue_draw_child(button: &gtk::Button) {
    if let Some(child) = button.child() {
        child.queue_draw();
    }
}

impl Inner {
    fn hook_sides(&self, paned: &gtk::Paned) -> c_int {
        self.hooks.sides.as_ref().map_or(0, |f| f(paned))
    }

    fn hook_shares(&self, paned: &gtk::Paned) -> c_int {
        self.hooks.shares.as_ref().map_or(SHARES_EVEN, |f| f(paned))
    }

    fn draw(&self, button: &gtk::Widget, cr: &cairo::Context, width: c_int, height: c_int, kind: usize) {
        let Some(paned) = self.shown.upgrade() else {
            return;
        };
        let state = button.state_flags();
        let lit = state.contains(gtk::StateFlags::PRELIGHT);
        let insensitive = state.contains(gtk::StateFlags::INSENSITIVE);
        if insensitive {
            cr.push_group();
        }

        // Drawn left to right; a vertical paned (top / bottom) swaps the axes
        cr.translate((width - BUTTON_SIZE) as f64 * 0.5, (height - BUTTON_SIZE) as f64 * 0.5);
        if paned_vertical(&paned) {
            cr.transform(cairo::Matrix::new(0.0, 1.0, 1.0, 0.0, 0.0, 0.0));
        }
        let pos = paned.position();
        let max = paned_room(&paned);
        let collapsed = split_ratio_collapsed(pos, max);
        let near = |p: c_int| p >= 0 && (pos - p).abs() <= RATIO_SLACK;
        if kind == BTN_START {
            draw_edge(cr, true, collapsed == SIDE_START, lit);
        } else if kind == BTN_END {
            draw_edge(cr, false, collapsed == SIDE_END, lit);
        } else if kind == BTN_DEFAULT {
            draw_default(cr, lit, collapsed == SIDE_NONE && near(self.def.get()));
        } else if kind == BTN_FIT {
            draw_fit(cr, lit, collapsed == SIDE_NONE && near(self.fit.get()));
        } else {
            if (kind - BTN_RATIO) as c_int >= self.n_shares.get() {
                return;
            }
            let share = shares_of(self.shares.get())[kind - BTN_RATIO];
            let current = collapsed == SIDE_NONE &&
                          split_ratio_matches(pos, max, share, start_min(&paned), end_min(&paned));
            draw_ratio(cr, share, lit, current);
        }
        if insensitive {
            let _ = cr.pop_group_to_source();
            let _ = cr.paint_with_alpha(0.35);
        }
    }

    fn clear_timer(&self) {
        if let Some(id) = self.hide_id.take() {
            id.remove();
        }
    }

    fn hide(&self) {
        self.clear_timer();
        if let Some(bar) = self.bar.get() {
            bar.set_visible(false);
        }
        self.shown.set(None);
        self.on_bar.set(false);
    }

    /// Buttons for the paned shown: which ones, their tooltips and sensitivity
    fn update_buttons(&self, paned: &gtk::Paned, sides: c_int) {
        let Some(buttons) = self.buttons.get() else {
            return;
        };
        let pos = paned.position();
        let max = paned_room(paned);
        let collapsed = split_ratio_collapsed(pos, max);
        let (smin, emin) = (start_min(paned), end_min(paned));

        // A side collapses only if the paned lets it shrink to nothing; the
        // collapsed side can always expand
        let start_ok = collapsed == SIDE_START || (sides & SIDE_START != 0 && paned.shrinks_start_child());
        let end_ok = collapsed == SIDE_END || (sides & SIDE_END != 0 && paned.shrinks_end_child());
        buttons[BTN_START].set_visible(start_ok);
        buttons[BTN_END].set_visible(end_ok);
        buttons[BTN_START].set_tooltip_text(Some(text(side_tooltip(paned, true, collapsed == SIDE_START))));
        buttons[BTN_END].set_tooltip_text(Some(text(side_tooltip(paned, false, collapsed == SIDE_END))));

        let vertical = paned_vertical(paned);
        let side = self.shares.get() == SHARES_SIDE;
        let shares = shares_of(self.shares.get());
        self.n_shares.set(shares.len() as c_int);
        let (def, fit) = (self.def.get(), self.fit.get());
        for i in 0..RATIO_COUNT {
            let b = &buttons[BTN_RATIO + i];
            b.set_visible(i < shares.len());
            if i >= shares.len() {
                continue;
            }
            // The double click puts the default width, or fits, rather than
            // halves where the paned has them
            let tip = if side {
                // A fifth, then a half
                if i + 1 < shares.len() {
                    if vertical {
                        tr_static_cstr("Top Side a Fifth, Bottom Side Four Fifths")
                    } else {
                        tr_static_cstr("Left Side a Fifth, Right Side Four Fifths")
                    }
                } else {
                    tr_static_cstr("Split in Half")
                }
            } else if i == 1 && (def >= 0 || fit >= 0) {
                tr_static_cstr("Split in Half")
            } else {
                even_tip(vertical, i)
            };
            b.set_tooltip_text(Some(text(tip)));
            b.set_sensitive(split_ratio_reachable(max, shares[i], smin, emin));
        }
        buttons[BTN_DEFAULT].set_visible(def >= 0);
        buttons[BTN_DEFAULT].set_tooltip_text(Some(text(tr_static_cstr("Default Width (Double-Click the Border)"))));
        buttons[BTN_FIT].set_visible(fit >= 0);
        buttons[BTN_FIT].set_tooltip_text(Some(text(if def >= 0 {
            tr_static_cstr("Fit to the Widest Name")
        } else {
            tr_static_cstr("Fit to the Widest Name (Double-Click the Border)")
        })));
        for b in buttons {
            queue_draw_child(b);
        }
    }

    /// Place the bar in the middle of the handle of the paned shown, beside
    /// its line (after it, or before it at the edge of the window): the line
    /// stays free to drag
    fn place_bar(&self, paned: &gtk::Paned) -> bool {
        let (Some(handle), Some(over), Some(bar)) = (paned_handle(paned), self.overlay.upgrade(), self.bar.get())
        else {
            return false;
        };
        let vertical = paned_vertical(paned);
        // The bar runs along the handle: across a vertical paned's horizontal line
        bar.set_orientation(if vertical { gtk::Orientation::Horizontal } else { gtk::Orientation::Vertical });
        // Measured shown (a hidden widget measures 0) and without the margins
        // that placed it last time (they count in the size)
        bar.set_margin_start(0);
        bar.set_margin_top(0);
        let bw = bar.measure(gtk::Orientation::Horizontal, -1).1;
        let bh = bar.measure(gtk::Orientation::Vertical, -1).1;
        let (ow, oh) = (over.width(), over.height());
        let (hw, hh) = (handle.width(), handle.height());
        if ow <= 0 || oh <= 0 || hw <= 0 || hh <= 0 || bw <= 0 || bh <= 0 {
            return false;
        }
        let Some(at) = handle.compute_point(&over, &graphene::Point::new(0.0, 0.0)) else {
            return false;
        };
        let (ax, ay) = (at.x() as f64, at.y() as f64);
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
        bar.set_margin_start((if vertical { start } else { across }) as c_int);
        bar.set_margin_top((if vertical { across } else { start }) as c_int);
        true
    }

    /// Fitted position of the start side of paned, clamped to its range; -1: none
    fn paned_fit(&self, paned: &gtk::Paned) -> c_int {
        let fit = self.hooks.fit.as_ref().map_or(-1, |f| f(paned));
        if fit >= 0 {
            clamp_position(paned, fit)
        } else {
            -1
        }
    }

    /// Default position of the start side of paned, clamped to its range; -1: none
    fn paned_default(&self, paned: &gtk::Paned) -> c_int {
        let width = self.hooks.default_pos.as_ref().map_or(-1, |f| f(paned));
        let def = split_ratio_width(width, paned_room(paned), start_min(paned), end_min(paned));
        if def >= 0 {
            clamp_position(paned, def)
        } else {
            -1
        }
    }

    fn show_for(&self, paned: &gtk::Paned) {
        let Some(bar) = self.bar.get() else {
            return;
        };
        if !paned.is_mapped() || !both_sides_shown(paned) {
            return;
        }
        let sides = self.hook_sides(paned);
        if sides < 0 {
            return;
        }
        self.shown.set(Some(paned));
        self.shares.set(self.hook_shares(paned));
        self.def.set(self.paned_default(paned));
        self.fit.set(self.paned_fit(paned));
        self.update_buttons(paned, sides);
        bar.set_visible(true);
        if !self.place_bar(paned) {
            self.hide();
        }
    }

    fn move_handle(&self, paned: &gtk::Paned, pos: c_int) {
        let cur = paned.position();
        let max = paned_room(paned);
        let pos = clamp_position(paned, pos);
        // Remember the share before a collapse, to expand back to it
        if split_ratio_collapsed(cur, max) == SIDE_NONE && split_ratio_collapsed(pos, max) != SIDE_NONE && max > 0 {
            set_rust_data(paned, BEFORE_KEY, Rc::new(cur as f64 / max as f64));
        }
        match &self.hooks.apply {
            Some(f) => f(paned, pos),
            None => paned.set_position(pos),
        }
    }

    /// Expand the collapsed side of paned back to the share it had
    fn expand_collapsed(&self, paned: &gtk::Paned) {
        let share = rust_data::<_, f64>(paned, BEFORE_KEY).map_or(-1.0, |s| *s);
        self.move_handle(paned, split_ratio_expand(paned_room(paned), share, start_min(paned), end_min(paned)));
    }

    fn button_clicked(&self, kind: usize) {
        let Some(paned) = self.shown.upgrade() else {
            return;
        };
        let pos = paned.position();
        let max = paned_room(&paned);
        let (smin, emin) = (start_min(&paned), end_min(&paned));
        let collapsed = split_ratio_collapsed(pos, max);
        self.hide(); // the handle moves away from the bar
        let target = if (kind == BTN_START && collapsed == SIDE_START) || (kind == BTN_END && collapsed == SIDE_END) {
            self.expand_collapsed(&paned);
            None
        } else if kind == BTN_START {
            Some(paned_min(&paned))
        } else if kind == BTN_END {
            Some(max)
        } else if kind == BTN_DEFAULT || kind == BTN_FIT {
            // Measured again: the font or the rows may have changed
            let t = if kind == BTN_DEFAULT { self.paned_default(&paned) } else { self.paned_fit(&paned) };
            (t >= 0).then_some(t)
        } else {
            let shares = shares_of(self.hook_shares(&paned));
            shares.get(kind - BTN_RATIO).map(|s| split_ratio_position(max, *s, smin, emin))
        };
        if let Some(t) = target {
            self.move_handle(&paned, t);
        }
    }
}

fn schedule_hide(inner: &Rc<Inner>) {
    inner.clear_timer();
    if inner.shown.upgrade().is_some() {
        let weak = Rc::downgrade(inner);
        let id = glib::timeout_add_local_once(Duration::from_millis(HIDE_DELAY_MS), move || {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            drop(inner.hide_id.take()); // the source ends here
            if !inner.on_bar.get() && inner.hovered.upgrade().is_none() {
                inner.hide();
            }
        });
        inner.hide_id.set(Some(id));
    }
}

// --- Pointer on a handle ---------------------------------------------------

fn handle_pointer(inner: &Rc<Inner>, ctrl: &gtk::EventControllerMotion) {
    let Some(paned) = ctrl.widget().and_then(|h| h.parent()).and_then(|p| p.downcast::<gtk::Paned>().ok()) else {
        return;
    };
    if ctrl.current_event_state().contains(gdk::ModifierType::BUTTON1_MASK) {
        inner.hide(); // a drag
        return;
    }
    inner.hovered.set(Some(paned.upcast_ref()));
    inner.clear_timer();
    let shown = inner.shown.upgrade();
    if shown.as_ref() == Some(&paned) {
        return; // the bar stays where it is
    }
    if shown.is_some() {
        inner.hide();
    }
    inner.show_for(&paned);
}

// --- A collapsed side ------------------------------------------------------

/// The side of paned collapsed at its border, with both sides shown
fn paned_collapsed(paned: &gtk::Paned) -> c_int {
    if !both_sides_shown(paned) {
        return SIDE_NONE;
    }
    split_ratio_collapsed(paned.position(), paned_room(paned))
}

fn collapsed_tooltip(paned: &gtk::Paned, side: c_int) -> &'static CStr {
    let start = side == SIDE_START;
    if paned_vertical(paned) {
        return if start {
            tr_static_cstr("Top Side Collapsed: Click to Expand")
        } else {
            tr_static_cstr("Bottom Side Collapsed: Click to Expand")
        };
    }
    if start {
        tr_static_cstr("Left Side Collapsed: Click to Expand")
    } else {
        tr_static_cstr("Right Side Collapsed: Click to Expand")
    }
}

/// Mark the handle of a collapsed split (the theme draws it as a coloured
/// strip, so the collapsed side can be seen at the window's edge)
fn update_collapsed_mark(paned: &gtk::Paned) {
    let Some(handle) = paned_handle(paned) else {
        return;
    };
    let side = paned_collapsed(paned);
    if side == SIDE_NONE {
        handle.remove_css_class("collapsed");
        handle.set_tooltip_text(None);
    } else {
        handle.add_css_class("collapsed");
        handle.set_tooltip_text(Some(text(collapsed_tooltip(paned, side))));
    }
}

/// The sides of a paned watched for their visibility, and the position at
/// the last press on its collapsed handle (+ 1; 0: none)
#[derive(Default)]
struct PanedWatch {
    sides: RefCell<Vec<(glib::WeakRef<gtk::Widget>, glib::SignalHandlerId)>>,
    press: Cell<c_int>,
}

/// Follow the visibility of the sides of paned (a hidden side has no border)
fn watch_sides(paned: &gtk::Paned, watch: &PanedWatch) {
    for side in [paned.start_child(), paned.end_child()].into_iter().flatten() {
        // One handler per side and paned
        let old = {
            let mut sides = watch.sides.borrow_mut();
            sides.iter().position(|(w, _)| w.upgrade().as_ref() == Some(&side)).map(|i| sides.remove(i).1)
        };
        if let Some(id) = old {
            side.disconnect(id);
        }
        let weak = paned.downgrade();
        let id = side.connect_visible_notify(move |_| {
            if let Some(paned) = weak.upgrade() {
                update_collapsed_mark(&paned);
            }
        });
        watch.sides.borrow_mut().push((side.downgrade(), id));
    }
    update_collapsed_mark(paned);
}

/// Where a button event is in the coordinates of widget
fn event_point(event: &gdk::Event, paned: &gtk::Paned, widget: &gtk::Widget) -> Option<graphene::Point> {
    let (x, y) = event.position()?;
    let native = paned.native()?;
    let (nx, ny) = native.surface_transform();
    native.compute_point(widget, &graphene::Point::new((x - nx) as f32, (y - ny) as f32))
}

/// A click on the handle of a collapsed split (without a drag: the handle
/// has not moved) expands the side back
fn paned_event(inner: &Inner, paned: &gtk::Paned, watch: &PanedWatch, event: &gdk::Event) {
    let kind = event.event_type();
    if kind != gdk::EventType::ButtonPress && kind != gdk::EventType::ButtonRelease {
        return;
    }
    if event.downcast_ref::<gdk::ButtonEvent>().map(|b| b.button()) != Some(gdk::BUTTON_PRIMARY) {
        return;
    }
    let pos = paned.position();
    if kind == gdk::EventType::ButtonPress {
        let on_handle = paned_handle(paned).filter(|h| h.has_css_class("collapsed")).is_some_and(|handle| {
            event_point(event, paned, &handle).is_some_and(|at| handle.contains(at.x() as f64, at.y() as f64))
        });
        watch.press.set(if on_handle { pos + 1 } else { 0 });
        return;
    }
    let pressed = watch.press.replace(0);
    if pressed == 0 || pressed - 1 != pos || paned_collapsed(paned) == SIDE_NONE {
        return;
    }
    if inner.hook_sides(paned) < 0 {
        return;
    }
    inner.hide();
    inner.expand_collapsed(paned);
}

impl SplitMenu {
    /// A menu with its hooks
    pub fn new(hooks: SplitMenuHooks) -> SplitMenu {
        SplitMenu(Rc::new(Inner {
            hooks,
            overlay: glib::WeakRef::new(),
            bar: OnceCell::new(),
            buttons: OnceCell::new(),
            hovered: glib::WeakRef::new(),
            shown: glib::WeakRef::new(),
            on_bar: Cell::new(false),
            shares: Cell::new(SHARES_EVEN),
            n_shares: Cell::new(0),
            def: Cell::new(0),
            fit: Cell::new(-1),
            hide_id: Cell::new(None),
        }))
    }

    /// Hide the bar (and forget a pending show)
    pub fn hide(&self) {
        self.0.hide();
    }

    /// The overlay the bar is shown in (over every paned attached); no bar
    /// before. Once only.
    pub fn set_overlay(&self, overlay: &gtk::Overlay) {
        let inner = &self.0;
        if inner.bar.get().is_some() {
            return;
        }
        inner.overlay.set(Some(overlay));
        let bar = gtk::Box::new(gtk::Orientation::Vertical, 1);
        bar.set_widget_name("split-menu");
        bar.set_halign(gtk::Align::Start);
        bar.set_valign(gtk::Align::Start);
        bar.set_visible(false);
        let mut buttons = Vec::with_capacity(BTN_COUNT);
        for kind in 0..BTN_COUNT {
            let b = gtk::Button::new();
            b.set_has_frame(false);
            b.set_focusable(false);
            b.add_css_class("split-menu-btn");
            let area = gtk::DrawingArea::new();
            area.set_content_width(BUTTON_SIZE);
            area.set_content_height(BUTTON_SIZE);
            let weak = Rc::downgrade(inner);
            area.set_draw_func(move |area, cr, width, height| {
                if let (Some(inner), Some(button)) = (weak.upgrade(), area.parent()) {
                    inner.draw(&button, cr, width, height, kind);
                }
            });
            b.set_child(Some(&area));
            let weak = Rc::downgrade(inner);
            b.connect_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    inner.button_clicked(kind);
                }
            });
            b.connect_state_flags_changed(|b, _| queue_draw_child(b));
            bar.append(&b);
            buttons.push(b);
        }
        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(inner);
        motion.connect_enter(move |_, _, _| {
            if let Some(inner) = weak.upgrade() {
                inner.on_bar.set(true);
                inner.clear_timer();
            }
        });
        let weak = Rc::downgrade(inner);
        motion.connect_leave(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.on_bar.set(false);
                if inner.hovered.upgrade().is_none() {
                    schedule_hide(&inner);
                }
            }
        });
        bar.add_controller(motion);
        overlay.add_overlay(&bar);
        let _ = inner.buttons.set(buttons);
        let _ = inner.bar.set(bar);
    }

    /// The double click on the handle of paned: give its start side its
    /// default width where the default hook gives a position, else fit that
    /// side to its content where the fit hook does, else put the handle at
    /// a half. Nothing on a widget that is not a paned.
    pub fn reset(&self, paned: &gtk::Widget) {
        let Some(paned) = paned.downcast_ref::<gtk::Paned>() else {
            return;
        };
        let inner = &self.0;
        if !both_sides_shown(paned) || inner.hook_sides(paned) < 0 {
            return;
        }
        inner.hide();
        let mut target = inner.paned_default(paned);
        if target < 0 {
            target = inner.paned_fit(paned);
        }
        if target < 0 {
            target = split_ratio_position(paned_room(paned), 0.5, start_min(paned), end_min(paned));
        }
        inner.move_handle(paned, target);
    }

    /// Show the bar when the pointer rests on the handle of paned (nothing
    /// on a widget that is not a paned)
    pub fn attach(&self, paned: &gtk::Widget) {
        let Some(paned) = paned.downcast_ref::<gtk::Paned>() else {
            return;
        };
        let Some(handle) = paned_handle(paned) else {
            return;
        };
        let motion = gtk::EventControllerMotion::new();
        let weak: Weak<Inner> = Rc::downgrade(&self.0);
        motion.connect_enter(move |ctrl, _, _| {
            if let Some(inner) = weak.upgrade() {
                handle_pointer(&inner, ctrl);
            }
        });
        // Also after a drag: the bar comes back on the first move
        let weak = Rc::downgrade(&self.0);
        motion.connect_motion(move |ctrl, _, _| {
            if let Some(inner) = weak.upgrade() {
                handle_pointer(&inner, ctrl);
            }
        });
        let weak = Rc::downgrade(&self.0);
        motion.connect_leave(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.hovered.set(None);
                schedule_hide(&inner);
            }
        });
        handle.add_controller(motion);

        let watch = Rc::new(PanedWatch::default());
        let legacy = gtk::EventControllerLegacy::new();
        legacy.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&self.0);
        let w = watch.clone();
        legacy.connect_event(move |ctrl, event| {
            let paned = ctrl.widget().and_then(|p| p.downcast::<gtk::Paned>().ok());
            if let (Some(inner), Some(paned)) = (weak.upgrade(), paned) {
                paned_event(&inner, &paned, &w, event);
            }
            glib::Propagation::Proceed
        });
        paned.add_controller(legacy);

        paned.connect_position_notify(update_collapsed_mark);
        paned.connect_max_position_notify(update_collapsed_mark);
        let w = watch.clone();
        paned.connect_start_child_notify(move |p| watch_sides(p, &w));
        let w = watch.clone();
        paned.connect_end_child_notify(move |p| watch_sides(p, &w));
        watch_sides(paned, &watch);
    }
}
