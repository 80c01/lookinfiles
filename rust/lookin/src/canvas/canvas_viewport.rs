//! The scrolled, zoomed view of a Canvas page (canvas/canvas_viewport.rs).
//!
//! The page (surface) is drawn scaled; its own coordinates stay page
//! coordinates, so the pointer positions its controllers get need no change.
//! Ctrl+wheel zooms around the pointer (10 % to 400 %); a drag with the
//! middle button, or with the left one while the pan key (Space) is held,
//! moves the view. The zoom box is a GObject type of its own
//! (CanvasZoomBox).

#![forbid(unsafe_code)]

use crate::gtk_glue::adopt;
use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

pub const CANVAS_ZOOM_MIN: f64 = 0.1;
pub const CANVAS_ZOOM_MAX: f64 = 4.0;

const WHEEL_FACTOR: f64 = 1.1; // zoom per wheel notch
const KEY_FACTOR: f64 = 1.25; // zoom per key press
const MAX_WHEEL_STEP: f64 = 5.0;

/// Called when the scale changes
pub type CanvasZoomNotify = Box<dyn Fn(f64)>;

// --- Zoom box: its child drawn (and picked) at a scale ----------------------

mod imp {
    use super::*;

    pub struct CanvasZoomBox {
        pub child: RefCell<Option<gtk::Widget>>,
        pub scale: Cell<f64>,
    }

    impl Default for CanvasZoomBox {
        fn default() -> Self {
            CanvasZoomBox { child: RefCell::new(None), scale: Cell::new(1.0) }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CanvasZoomBox {
        const NAME: &'static str = "CanvasZoomBox";
        type Type = super::CanvasZoomBox;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for CanvasZoomBox {
        fn dispose(&self) {
            let child = self.child.borrow_mut().take();
            if let Some(child) = child {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for CanvasZoomBox {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let scale = self.scale.get();
            let child = self.child.borrow().clone();
            let (min, nat) = match child {
                Some(child) => {
                    let for_child = if for_size < 0 { -1 } else { (for_size as f64 / scale) as i32 };
                    let (min, nat, _, _) = child.measure(orientation, for_child);
                    (min, nat)
                }
                None => (0, 0),
            };
            ((min as f64 * scale).ceil() as i32, (nat as f64 * scale).ceil() as i32, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let Some(child) = self.child.borrow().clone() else {
                return;
            };
            let scale = self.scale.get();
            let t = gtk::gsk::Transform::new().scale(scale as f32, scale as f32);
            child.allocate(
                (width as f64 / scale + 1e-6).floor() as i32,
                (height as f64 / scale + 1e-6).floor() as i32,
                -1,
                Some(t),
            );
        }
    }
}

glib::wrapper! {
    pub struct CanvasZoomBox(ObjectSubclass<imp::CanvasZoomBox>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl CanvasZoomBox {
    fn new(child: &gtk::Widget) -> CanvasZoomBox {
        let z: CanvasZoomBox = glib::Object::new();
        child.set_parent(&z);
        *z.imp().child.borrow_mut() = Some(child.clone());
        z.set_hexpand(true);
        z.set_vexpand(true);
        z
    }

    fn scale(&self) -> f64 {
        self.imp().scale.get()
    }
}

// --- Viewport --------------------------------------------------------------

struct State {
    scroll: gtk::ScrolledWindow,
    zoom: CanvasZoomBox,
    surface: gtk::Widget,
    on_zoom: Option<CanvasZoomNotify>,
    // Pointer over the scrolled window
    pointer_in: Cell<bool>,
    pointer_x: Cell<f64>,
    pointer_y: Cell<f64>,
    // Pan: key held, drag in progress from these scroll values
    pan_key: Cell<bool>,
    panning: Cell<bool>,
    pan_h: Cell<f64>,
    pan_v: Cell<f64>,
    /// The page's own cursor while the pan cursor shows (inner None: none)
    saved_cursor: RefCell<Option<Option<gtk::gdk::Cursor>>>,
    // Window whose focus is watched while the view is mapped
    focus_watch: RefCell<Option<(glib::WeakRef<gtk::Root>, glib::SignalHandlerId)>>,
    reveal_tick: RefCell<Option<gtk::TickCallbackId>>, // pending reveal on the next frame
    top_inset: Cell<i32>,                              // view pixels above the page, under the tool bar
    right_inset: Cell<i32>,                            // view pixels right of the page, under the properties panel
}

/// The view of a page; dropped with the page (its widgets may live on)
pub struct CanvasViewport(Rc<State>);

impl State {
    fn adjustment(&self, o: gtk::Orientation) -> gtk::Adjustment {
        if o == gtk::Orientation::Horizontal {
            self.scroll.hadjustment()
        } else {
            self.scroll.vadjustment()
        }
    }

    fn axis_inset(&self, o: gtk::Orientation) -> i32 {
        if o == gtk::Orientation::Vertical {
            self.top_inset.get()
        } else {
            self.right_inset.get()
        }
    }

    /// Scroll to value on one axis at the new scale. The view is laid out
    /// again later: the range it will have is set now, so the value is not
    /// clamped to the old one.
    fn scroll_axis(&self, o: gtk::Orientation, value: f64) {
        let adj = self.adjustment(o);
        let (_, nat, _, _) = self.surface.measure(o, -1);
        let page = adj.page_size();
        let upper = page.max((nat as f64 * self.zoom.scale()).ceil() + self.axis_inset(o) as f64);
        let hi = (upper - page).max(0.0);
        let clamped = value.clamp(0.0, hi);
        adj.configure(clamped, 0.0, upper, adj.step_increment(), adj.page_increment(), page);
    }

    /// Zoom to scale keeping the page point under (sx, sy) of the view there
    fn zoom_at(&self, scale: f64, sx: f64, sy: f64) {
        let scale = scale.clamp(CANVAS_ZOOM_MIN, CANVAS_ZOOM_MAX);
        let old = self.zoom.scale();
        if (scale - old).abs() < 1e-4 {
            return;
        }
        let h = self.adjustment(gtk::Orientation::Horizontal);
        let v = self.adjustment(gtk::Orientation::Vertical);
        let px = (h.value() + sx) / old;
        let py = (v.value() + sy - self.top_inset.get() as f64) / old;
        self.zoom.imp().scale.set(scale);
        self.zoom.queue_resize();
        self.scroll_axis(gtk::Orientation::Horizontal, px * scale - sx);
        self.scroll_axis(gtk::Orientation::Vertical, py * scale + self.top_inset.get() as f64 - sy);
        if let Some(f) = &self.on_zoom {
            f(scale);
        }
    }

    fn zoom_at_centre(&self, scale: f64) {
        self.zoom_at(
            scale,
            self.adjustment(gtk::Orientation::Horizontal).page_size() / 2.0,
            self.adjustment(gtk::Orientation::Vertical).page_size() / 2.0,
        );
    }

    /// The page shows the pan cursor while the pan key is held or a pan goes on
    fn update_cursor(&self) {
        let pan = self.pan_key.get() || self.panning.get();
        if pan && self.saved_cursor.borrow().is_none() {
            let own = self.surface.cursor();
            *self.saved_cursor.borrow_mut() = Some(own);
        }
        if pan {
            self.surface.set_cursor_from_name(Some(if self.panning.get() { "grabbing" } else { "grab" }));
        } else {
            let saved = self.saved_cursor.borrow_mut().take();
            if let Some(own) = saved {
                self.surface.set_cursor(own.as_ref());
            }
        }
    }

    /// Shift one axis just enough to bring [start, end) (view coordinates) in
    fn reveal_axis(&self, o: gtk::Orientation, start: f64, end: f64) {
        let adj = self.adjustment(o);
        let page = adj.page_size();
        let value = adj.value();
        if start < 0.0 || end - start > page {
            adj.set_value(value + start);
        } else if end > page {
            adj.set_value(value + end - page);
        }
    }

    /// A block (or a widget in it) took the focus: scroll to it only when it
    /// is wholly out of sight. The page itself taking the focus (deselect,
    /// click on an empty spot) never moves the view. false when the block is
    /// not laid out yet.
    fn reveal_focus(&self) -> bool {
        let root = self.focus_watch.borrow().as_ref().and_then(|(root, _)| root.upgrade());
        let Some(root) = root else {
            return true;
        };
        let Some(w) = root.focus() else {
            return true;
        };
        if w == self.surface || !w.is_ancestor(&self.surface) {
            return true;
        }
        let Some(view) = self.scroll.child() else {
            return true;
        };
        // Unallocated, its bounds would be the page's top-left corner
        if w.width() <= 0 && w.height() <= 0 {
            return false;
        }
        let Some(r) = w.compute_bounds(&view) else {
            return true;
        };
        let vw = view.width() as f64;
        let vh = view.height() as f64;
        let (x, y) = (r.x() as f64, r.y() as f64);
        let (rw, rh) = (r.width() as f64, r.height() as f64);
        if x + rw > 0.0 && x < vw && y + rh > 0.0 && y < vh {
            return true;
        }
        self.reveal_axis(gtk::Orientation::Horizontal, x, x + rw);
        self.reveal_axis(gtk::Orientation::Vertical, y, y + rh);
        true
    }

    fn cancel_reveal(&self) {
        let tick = self.reveal_tick.borrow_mut().take();
        if let Some(tick) = tick {
            tick.remove();
        }
    }

    fn unwatch_focus(&self) {
        self.cancel_reveal();
        let watch = self.focus_watch.borrow_mut().take();
        if let Some((root, handler)) = watch {
            if let Some(root) = root.upgrade() {
                root.disconnect(handler);
            }
        }
    }
}

fn on_focus_widget(st: &Rc<State>) {
    st.cancel_reveal();
    if st.reveal_focus() {
        return;
    }
    // A new block is focused before it is laid out: check again next frame
    let weak = Rc::downgrade(st);
    let id = st.scroll.add_tick_callback(move |_, _| {
        if let Some(st) = weak.upgrade() {
            // (it ends here: nothing to remove)
            drop(st.reveal_tick.borrow_mut().take());
            st.reveal_focus();
        }
        glib::ControlFlow::Break
    });
    *st.reveal_tick.borrow_mut() = Some(id);
}

fn on_map(st: &Rc<State>) {
    st.unwatch_focus();
    let Some(root) = st.scroll.root() else {
        return;
    };
    let weak = Rc::downgrade(st);
    let handler = root.connect_notify_local(Some("focus-widget"), move |_, _| {
        if let Some(st) = weak.upgrade() {
            on_focus_widget(&st);
        }
    });
    *st.focus_watch.borrow_mut() = Some((root.downgrade(), handler));
}

/// Runs f on the state while the viewport lives
fn with(weak: &Weak<State>, f: impl FnOnce(&Rc<State>)) {
    if let Some(st) = weak.upgrade() {
        f(&st);
    }
}

impl CanvasViewport {
    /// The view of surface (a widget without a parent); on_zoom is called
    /// when the scale changes
    pub fn new(surface: &impl IsA<gtk::Widget>, on_zoom: Option<CanvasZoomNotify>) -> CanvasViewport {
        adopt();
        let surface = surface.as_ref().clone();
        let zoom = CanvasZoomBox::new(&surface);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
        scroll.set_vexpand(true);
        scroll.set_child(Some(&zoom));
        // The page is wrapped in a viewport, which would scroll to the
        // focused widget: to the page's top-left corner when the page takes
        // the focus. on_focus_widget() scrolls to blocks instead.
        if let Some(view) = scroll.child().and_downcast::<gtk::Viewport>() {
            view.set_scroll_to_focus(false);
        }
        let st = Rc::new(State {
            scroll: scroll.clone(),
            zoom,
            surface,
            on_zoom,
            pointer_in: Cell::new(false),
            pointer_x: Cell::new(0.0),
            pointer_y: Cell::new(0.0),
            pan_key: Cell::new(false),
            panning: Cell::new(false),
            pan_h: Cell::new(0.0),
            pan_v: Cell::new(0.0),
            saved_cursor: RefCell::new(None),
            focus_watch: RefCell::new(None),
            reveal_tick: RefCell::new(None),
            top_inset: Cell::new(0),
            right_inset: Cell::new(0),
        });
        let weak = Rc::downgrade(&st);
        scroll.connect_map(glib::clone!(
            #[strong]
            weak,
            move |_| with(&weak, on_map)
        ));
        scroll.connect_unmap(glib::clone!(
            #[strong]
            weak,
            move |_| with(&weak, |st| st.unwatch_focus())
        ));

        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
        wheel.connect_scroll(glib::clone!(
            #[strong]
            weak,
            move |ctrl, _, dy| {
                let Some(st) = weak.upgrade() else {
                    return glib::Propagation::Proceed;
                };
                if !ctrl.current_event_state().contains(gtk::gdk::ModifierType::CONTROL_MASK) {
                    return glib::Propagation::Proceed;
                }
                if dy == 0.0 {
                    return glib::Propagation::Stop;
                }
                let factor = WHEEL_FACTOR.powf(-dy.clamp(-MAX_WHEEL_STEP, MAX_WHEEL_STEP));
                let scale = st.zoom.scale() * factor;
                if st.pointer_in.get() {
                    st.zoom_at(scale, st.pointer_x.get(), st.pointer_y.get());
                } else {
                    st.zoom_at_centre(scale);
                }
                glib::Propagation::Stop
            }
        ));
        scroll.add_controller(wheel);

        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(glib::clone!(
            #[strong]
            weak,
            move |_, x, y| with(&weak, |st| {
                st.pointer_in.set(true);
                st.pointer_x.set(x);
                st.pointer_y.set(y);
            })
        ));
        motion.connect_leave(glib::clone!(
            #[strong]
            weak,
            move |_| with(&weak, |st| st.pointer_in.set(false))
        ));
        scroll.add_controller(motion);

        // Before the page's own drag (capture phase, on an ancestor)
        let pan = gtk::GestureDrag::new();
        pan.set_button(0);
        pan.set_propagation_phase(gtk::PropagationPhase::Capture);
        pan.connect_drag_begin(glib::clone!(
            #[strong]
            weak,
            move |gesture, _, _| with(&weak, |st| {
                let button = gesture.current_button();
                if button != gtk::gdk::BUTTON_MIDDLE && !(button == gtk::gdk::BUTTON_PRIMARY && st.pan_key.get()) {
                    gesture.set_state(gtk::EventSequenceState::Denied);
                    return;
                }
                gesture.set_state(gtk::EventSequenceState::Claimed);
                st.panning.set(true);
                st.pan_h.set(st.adjustment(gtk::Orientation::Horizontal).value());
                st.pan_v.set(st.adjustment(gtk::Orientation::Vertical).value());
                st.update_cursor();
            })
        ));
        pan.connect_drag_update(glib::clone!(
            #[strong]
            weak,
            move |_, dx, dy| with(&weak, |st| {
                if !st.panning.get() {
                    return;
                }
                st.adjustment(gtk::Orientation::Horizontal).set_value(st.pan_h.get() - dx);
                st.adjustment(gtk::Orientation::Vertical).set_value(st.pan_v.get() - dy);
            })
        ));
        pan.connect_end(move |_, _| {
            with(&weak, |st| {
                if !st.panning.get() {
                    return;
                }
                st.panning.set(false);
                st.update_cursor();
            })
        });
        scroll.add_controller(pan);
        CanvasViewport(st)
    }

    /// The scrolled window showing the page
    pub fn widget(&self) -> gtk::Widget {
        self.0.scroll.clone().upcast()
    }

    pub fn scale(&self) -> f64 {
        self.0.zoom.scale()
    }

    /// Zoom in (step > 0) or out by steps, or back to 100 % (0)
    pub fn zoom_step(&self, step: i32) {
        let cur = self.scale();
        let mut scale = if step == 0 { 1.0 } else { cur * KEY_FACTOR.powf(step as f64) };
        // Stop at 100 % on the way, so it is easy to get back to
        if step != 0 && (cur - 1.0) * (scale - 1.0) < 0.0 {
            scale = 1.0;
        }
        self.0.zoom_at_centre(scale);
    }

    /// View pixels above the page (never negative)
    pub fn set_top_inset(&self, inset: i32) {
        self.0.top_inset.set(inset.max(0));
        self.0.zoom.set_margin_top(self.0.top_inset.get());
    }

    /// View pixels right of the page: it only grows
    pub fn reserve_right(&self, inset: i32) {
        if inset <= self.0.right_inset.get() {
            return;
        }
        self.0.right_inset.set(inset);
        self.0.zoom.set_margin_end(inset);
    }

    /// 100 %, scrolled to the top-left corner
    pub fn reset(&self) {
        self.0.zoom_at(1.0, 0.0, 0.0);
        self.0.adjustment(gtk::Orientation::Horizontal).set_value(0.0);
        self.0.adjustment(gtk::Orientation::Vertical).set_value(0.0);
    }

    /// The page point at the top-left corner of the view
    pub fn origin(&self) -> (i32, i32) {
        let s = self.scale();
        (
            (self.0.adjustment(gtk::Orientation::Horizontal).value() / s) as i32,
            (self.0.adjustment(gtk::Orientation::Vertical).value() / s) as i32,
        )
    }

    /// The pan key (Space) held or released
    pub fn set_pan_key(&self, held: bool) {
        if self.0.pan_key.get() == held {
            return;
        }
        self.0.pan_key.set(held);
        self.0.update_cursor();
    }
}

impl Drop for CanvasViewport {
    fn drop(&mut self) {
        self.0.unwatch_focus();
    }
}
