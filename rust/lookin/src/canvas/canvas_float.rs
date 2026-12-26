//! Bar floating next to a Canvas block (canvas/canvas_float.rs): just
//! above it (below it when the tool bar is in the way), clear of the other
//! floating panels, following it each frame while it moves, the view
//! scrolls or zooms. Shared by the text format bar and the table bar; also
//! gives them the same look (.canvas-float-bar, and .canvas-fmt for their
//! buttons).

#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::gtk_glue::adopt;
use crate::theme::theme::theme_add_css_str;
use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, CStr};
use std::rc::{Rc, Weak};

const BAR_GAP: c_int = 6; // between the bar and the block
const EDGE: c_int = 8; // the bar keeps this far from the overlay sides

struct State {
    bx: gtk::Widget,
    target: glib::WeakRef<gtk::Widget>,
    tick: RefCell<Option<gtk::TickCallbackId>>,
}

/// A floating bar (cheap to clone: the same bar)
#[derive(Clone)]
pub struct CanvasFloat(Rc<State>);

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css_str(
        c".canvas-float-bar { background-color: @bg_raised; border: 1px solid @border; border-radius: 8px; padding: 3px 4px; box-shadow: 0 2px 8px @shadow; }.canvas-fmt { min-width: 26px; min-height: 26px; padding: 2px; border-radius: 6px; background: none; border: none; box-shadow: none; color: @fg; }.canvas-fmt:hover { background-color: @bg_hover; }.canvas-fmt:checked { background-color: @accent; color: @accent_text; }.canvas-fmt:disabled { opacity: 0.4; }.canvas-fmt-sep { margin: 4px 3px; }",
    );
}

fn clamp(x: c_int, lo: c_int, hi: c_int) -> c_int {
    if x > hi {
        hi
    } else if x < lo {
        lo
    } else {
        x
    }
}

/// The first other visible overlay (tool bar, properties panel...) that the
/// bar would cover at (x, y), or None
fn find_obstacle(
    bx: &gtk::Widget,
    overlay: &gtk::Widget,
    x: c_int,
    y: c_int,
    bw: c_int,
    bh: c_int,
) -> Option<gtk::graphene::Rect> {
    let bar = gtk::graphene::Rect::new(x as f32, y as f32, bw as f32, bh as f32);
    let child = overlay.downcast_ref::<gtk::Overlay>().and_then(|o| o.child());
    let mut w = overlay.first_child();
    while let Some(c) = w {
        let skip = c == *bx || Some(&c) == child.as_ref() || !c.get_visible();
        if !skip {
            if let Some(hit) = c.compute_bounds(overlay) {
                if bar.intersection(&hit).is_some() {
                    return Some(hit);
                }
            }
        }
        w = c.next_sibling();
    }
    None
}

/// Clear of the other overlays at height y: moved right of them, or (when
/// down is set) below them. false when there is no room.
fn clear_spot(
    bx: &gtk::Widget,
    overlay: &gtk::Widget,
    x: &mut c_int,
    y: &mut c_int,
    bw: c_int,
    bh: c_int,
    down: bool,
) -> bool {
    let ow = overlay.width();
    let oh = overlay.height();
    for _ in 0..6 {
        if *y < EDGE || *y + bh > oh - EDGE {
            return false;
        }
        let Some(hit) = find_obstacle(bx, overlay, *x, *y, bw, bh) else {
            return true;
        };
        let right = (hit.x() + hit.width()) as c_int + BAR_GAP;
        if right + bw <= ow - EDGE {
            *x = right;
        } else if down {
            *y = (hit.y() + hit.height()) as c_int + BAR_GAP;
        } else {
            return false;
        }
    }
    false
}

/// Above the block, at its left; else below it; clear of the tool bar and
/// the properties panel; inside the overlay
fn place(st: &State) {
    let bx = &st.bx;
    let (Some(overlay), Some(target)) = (bx.parent(), st.target.upgrade()) else {
        return;
    };
    // Border boxes: gtk_widget_get_width() / _height() leave out the CSS
    // border and padding, and the bar would cover the block's grip
    let (Some(target), Some(bar)) = (target.compute_bounds(&overlay), bx.compute_bounds(bx)) else {
        return;
    };
    let (top_x, top_y) = (target.x(), target.y());
    let bottom_y = target.y() + target.height();
    let bw = bar.width().ceil() as c_int;
    let bh = bar.height().ceil() as c_int;
    let ow = overlay.width();
    let oh = overlay.height();
    let x0 = clamp(top_x as c_int, EDGE, (ow - bw - EDGE).max(EDGE));
    let mut x = x0;
    let mut y = top_y as c_int - bh - BAR_GAP;
    if !clear_spot(bx, &overlay, &mut x, &mut y, bw, bh, false) {
        x = x0;
        y = (bottom_y as c_int + BAR_GAP).max(EDGE);
        if !clear_spot(bx, &overlay, &mut x, &mut y, bw, bh, true) {
            x = x0; // no free spot: below the block, inside the overlay
            y = clamp(bottom_y as c_int + BAR_GAP, EDGE, (oh - bh - EDGE).max(EDGE));
        }
    }
    if bx.margin_start() != x {
        bx.set_margin_start(x);
    }
    if bx.margin_top() != y {
        bx.set_margin_top(y);
    }
}

impl CanvasFloat {
    /// box: the bar, hidden until shown; add it as an overlay of the
    /// GtkOverlay over the page
    pub fn new(bx: &impl IsA<gtk::Widget>) -> CanvasFloat {
        adopt();
        ensure_css();
        let bx = bx.as_ref().clone();
        bx.add_css_class("canvas-float-bar");
        bx.set_halign(gtk::Align::Start);
        bx.set_valign(gtk::Align::Start);
        bx.set_visible(false);
        CanvasFloat(Rc::new(State { bx, target: glib::WeakRef::new(), tick: RefCell::new(None) }))
    }

    /// The bar's widget
    pub fn widget(&self) -> &gtk::Widget {
        &self.0.bx
    }

    /// Show the bar next to target (a block frame on the page); None hides it
    pub fn show_for(&self, target: Option<&gtk::Widget>) {
        let st = &self.0;
        let Some(target) = target else {
            st.target.set(None);
            let tick = st.tick.borrow_mut().take();
            if let Some(tick) = tick {
                tick.remove();
            }
            st.bx.set_visible(false);
            return;
        };
        st.target.set(Some(target));
        st.bx.set_visible(true);
        place(st);
        if st.tick.borrow().is_none() {
            let weak: Weak<State> = Rc::downgrade(st);
            // Each frame while shown: the block may move, the view scroll or zoom
            let id = st.bx.add_tick_callback(move |_, _| {
                let Some(st) = weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                if st.target.upgrade().and_then(|t| t.root()).is_none() {
                    // (removed by returning Break)
                    let _ = st.tick.borrow_mut().take();
                    CanvasFloat(st).show_for(None);
                    return glib::ControlFlow::Break;
                }
                place(&st);
                glib::ControlFlow::Continue
            });
            *st.tick.borrow_mut() = Some(id);
        }
    }
}

/// A button of the bar; it never takes the focus, the block keeps it.
/// tip: an N_() string, translated here
pub fn canvas_float_button(
    child: &impl IsA<gtk::Widget>,
    tip: &CStr,
    on_clicked: impl Fn(&gtk::Button) + 'static,
) -> gtk::Button {
    adopt();
    let b = gtk::Button::new();
    b.set_child(Some(child));
    b.add_css_class("canvas-fmt");
    b.set_focus_on_click(false);
    b.set_focusable(false);
    b.set_tooltip_text(Some(&tr(&tip.to_string_lossy()).to_string_lossy()));
    b.connect_clicked(move |b| on_clicked(b));
    b
}

pub fn canvas_float_add_separator(bar: &gtk::Box) {
    let sep = gtk::Separator::new(gtk::Orientation::Vertical);
    sep.add_css_class("canvas-fmt-sep");
    bar.append(&sep);
}
