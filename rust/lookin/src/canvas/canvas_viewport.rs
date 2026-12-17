//! The scrolled, zoomed view of a Canvas page (src/canvas/canvas_viewport.h).
//!
//! The page (surface) is drawn scaled; its own coordinates stay page
//! coordinates, so the pointer positions its controllers get need no change.
//! Ctrl+wheel zooms around the pointer (10 % to 400 %); a drag with the
//! middle button, or with the left one while the pan key (Space) is held,
//! moves the view.
//!
//! Written on the C API of GTK, as the C was; the zoom box is a GObject
//! type of its own (CanvasZoomBox).

use crate::gtk_glue::adopt;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::translate::{from_glib_borrow, Borrowed, IntoGlib, ToGlibPtr};
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::Cell;
use std::ffi::{c_int, c_uint, c_ulong, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = gl::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

pub const CANVAS_ZOOM_MIN: f64 = 0.1;
pub const CANVAS_ZOOM_MAX: f64 = 4.0;

const WHEEL_FACTOR: f64 = 1.1; // zoom per wheel notch
const KEY_FACTOR: f64 = 1.25; // zoom per key press
const MAX_WHEEL_STEP: f64 = 5.0;

/// Called when the scale changes
pub type CanvasZoomNotify = Option<unsafe extern "C" fn(scale: f64, data: *mut c_void)>;

// --- Zoom box: its child drawn (and picked) at a scale ----------------------

mod imp {
    use super::*;

    pub struct CanvasZoomBox {
        pub child: Cell<*mut Widget>,
        pub scale: Cell<f64>,
    }

    impl Default for CanvasZoomBox {
        fn default() -> Self {
            CanvasZoomBox { child: Cell::new(null_mut()), scale: Cell::new(1.0) }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CanvasZoomBox {
        const NAME: &'static str = "CanvasZoomBox";
        type Type = super::CanvasZoomBox;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for CanvasZoomBox {
        fn dispose(&self) {
            let child = self.child.replace(null_mut());
            if !child.is_null() {
                // SAFETY: the child set by zoom_box_new()
                unsafe { gtk::gtk_widget_unparent(child) };
            }
        }
    }

    impl WidgetImpl for CanvasZoomBox {
        fn measure(&self, orientation: gtk4::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let scale = self.scale.get();
            let (mut min, mut nat): (c_int, c_int) = (0, 0);
            let child = self.child.get();
            if !child.is_null() {
                let for_child = if for_size < 0 { -1 } else { (for_size as f64 / scale) as c_int };
                // SAFETY: a live child
                unsafe {
                    gtk::gtk_widget_measure(child, orientation.into_glib(), for_child, &mut min, &mut nat,
                                            null_mut(), null_mut())
                };
            }
            ((min as f64 * scale).ceil() as i32, (nat as f64 * scale).ceil() as i32, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let child = self.child.get();
            if child.is_null() {
                return;
            }
            let scale = self.scale.get();
            // SAFETY: a live child; the transform is handed over
            unsafe {
                let t = gtk4::gsk::ffi::gsk_transform_scale(null_mut(), scale as f32, scale as f32);
                gtk::gtk_widget_allocate(child, (width as f64 / scale + 1e-6).floor() as c_int,
                                         (height as f64 / scale + 1e-6).floor() as c_int, -1, t);
            }
        }
    }
}

glib::wrapper! {
    pub struct CanvasZoomBox(ObjectSubclass<imp::CanvasZoomBox>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

unsafe fn zoom_imp<'a>(z: *mut Widget) -> &'a imp::CanvasZoomBox {
    let obj: Borrowed<CanvasZoomBox> = from_glib_borrow(z as *mut <CanvasZoomBox as glib::object::ObjectType>::GlibType);
    // SAFETY: the box lives as long as the viewport's scrolled window
    &*(obj.imp() as *const imp::CanvasZoomBox)
}

unsafe fn zoom_box_new(child: *mut Widget) -> *mut Widget {
    let z: CanvasZoomBox = glib::Object::new();
    let ptr: *mut Widget = z.upcast_ref::<gtk4::Widget>().to_glib_none().0;
    zoom_imp(ptr).child.set(child);
    gtk::gtk_widget_set_parent(child, ptr);
    gtk::gtk_widget_set_hexpand(ptr, TRUE);
    gtk::gtk_widget_set_vexpand(ptr, TRUE);
    // As g_object_new() of a widget: the caller gets a floating reference
    let raw = glib::translate::IntoGlibPtr::<*mut <CanvasZoomBox as glib::object::ObjectType>::GlibType>::into_glib_ptr(z);
    gobject::g_object_force_floating(raw.cast());
    ptr
}

// --- Viewport --------------------------------------------------------------

#[repr(C)]
pub struct CanvasViewport {
    scroll: *mut Widget,
    zoom: *mut Widget,
    surface: *mut Widget,
    on_zoom: CanvasZoomNotify,
    data: *mut c_void,
    // Pointer over the scrolled window
    pointer_in: bool,
    pointer_x: f64,
    pointer_y: f64,
    // Pan: key held, drag in progress from these scroll values
    pan_key: Gboolean,
    panning: bool,
    pan_h: f64,
    pan_v: f64,
    cursor_saved: bool,
    saved_cursor: *mut gdk::GdkCursor, // the page's own cursor (may be NULL)
    // Window whose focus is watched while the view is mapped
    root: *mut gtk::GtkRoot,
    focus_handler: c_ulong,
    reveal_tick: c_uint, // pending on_reveal_tick()
    top_inset: c_int,    // view pixels above the page, under the tool bar
    right_inset: c_int,  // view pixels right of the page, under the properties panel
}

unsafe fn scale_of(v: *const CanvasViewport) -> f64 {
    zoom_imp((*v).zoom).scale.get()
}

unsafe fn adjustment(v: *const CanvasViewport, o: gtk::GtkOrientation) -> *mut gtk::GtkAdjustment {
    let sw = (*v).scroll as *mut gtk::GtkScrolledWindow;
    if o == gtk::GTK_ORIENTATION_HORIZONTAL {
        gtk::gtk_scrolled_window_get_hadjustment(sw)
    } else {
        gtk::gtk_scrolled_window_get_vadjustment(sw)
    }
}

unsafe fn axis_inset(v: *const CanvasViewport, o: gtk::GtkOrientation) -> c_int {
    if o == gtk::GTK_ORIENTATION_VERTICAL {
        (*v).top_inset
    } else {
        (*v).right_inset
    }
}

/// Scroll to value on one axis at the new scale. The view is laid out again
/// later: the range it will have is set now, so the value is not clamped to
/// the old one.
unsafe fn scroll_axis(v: *mut CanvasViewport, o: gtk::GtkOrientation, value: f64) {
    let adj = adjustment(v, o);
    let mut nat: c_int = 0;
    gtk::gtk_widget_measure((*v).surface, o, -1, null_mut(), &mut nat, null_mut(), null_mut());
    let page = gtk::gtk_adjustment_get_page_size(adj);
    let upper = page.max((nat as f64 * scale_of(v)).ceil() + axis_inset(v, o) as f64);
    let hi = (upper - page).max(0.0);
    let clamped = if value > hi { hi } else if value < 0.0 { 0.0 } else { value };
    gtk::gtk_adjustment_configure(adj, clamped, 0.0, upper, gtk::gtk_adjustment_get_step_increment(adj),
                                  gtk::gtk_adjustment_get_page_increment(adj), page);
}

fn clamp(x: f64, lo: f64, hi: f64) -> f64 {
    if x > hi {
        hi
    } else if x < lo {
        lo
    } else {
        x
    }
}

/// Zoom to scale keeping the page point under (sx, sy) of the view there
unsafe fn zoom_at(v: *mut CanvasViewport, scale: f64, sx: f64, sy: f64) {
    let scale = clamp(scale, CANVAS_ZOOM_MIN, CANVAS_ZOOM_MAX);
    let old = scale_of(v);
    if (scale - old).abs() < 1e-4 {
        return;
    }
    let h = adjustment(v, gtk::GTK_ORIENTATION_HORIZONTAL);
    let vv = adjustment(v, gtk::GTK_ORIENTATION_VERTICAL);
    let px = (gtk::gtk_adjustment_get_value(h) + sx) / old;
    let py = (gtk::gtk_adjustment_get_value(vv) + sy - (*v).top_inset as f64) / old;
    zoom_imp((*v).zoom).scale.set(scale);
    gtk::gtk_widget_queue_resize((*v).zoom);
    scroll_axis(v, gtk::GTK_ORIENTATION_HORIZONTAL, px * scale - sx);
    scroll_axis(v, gtk::GTK_ORIENTATION_VERTICAL, py * scale + (*v).top_inset as f64 - sy);
    if let Some(f) = (*v).on_zoom {
        f(scale, (*v).data);
    }
}

unsafe fn zoom_at_centre(v: *mut CanvasViewport, scale: f64) {
    zoom_at(v, scale, gtk::gtk_adjustment_get_page_size(adjustment(v, gtk::GTK_ORIENTATION_HORIZONTAL)) / 2.0,
            gtk::gtk_adjustment_get_page_size(adjustment(v, gtk::GTK_ORIENTATION_VERTICAL)) / 2.0);
}

unsafe extern "C" fn on_scroll(ctrl: *mut gtk::GtkEventControllerScroll, _dx: f64, dy: f64, data: *mut c_void)
                               -> Gboolean {
    let v = data as *mut CanvasViewport;
    let state = gtk::gtk_event_controller_get_current_event_state(ctrl.cast());
    if state & gdk::GDK_CONTROL_MASK == 0 {
        return FALSE;
    }
    if dy == 0.0 {
        return TRUE;
    }
    let factor = WHEEL_FACTOR.powf(-clamp(dy, -MAX_WHEEL_STEP, MAX_WHEEL_STEP));
    if (*v).pointer_in {
        zoom_at(v, scale_of(v) * factor, (*v).pointer_x, (*v).pointer_y);
    } else {
        zoom_at_centre(v, scale_of(v) * factor);
    }
    TRUE
}

unsafe extern "C" fn on_motion(_ctrl: *mut c_void, x: f64, y: f64, data: *mut c_void) {
    let v = data as *mut CanvasViewport;
    (*v).pointer_in = true;
    (*v).pointer_x = x;
    (*v).pointer_y = y;
}

unsafe extern "C" fn on_leave(_ctrl: *mut c_void, data: *mut c_void) {
    (*(data as *mut CanvasViewport)).pointer_in = false;
}

/// The page shows the pan cursor while the pan key is held or a pan goes on
unsafe fn update_cursor(v: *mut CanvasViewport) {
    let pan = (*v).pan_key != FALSE || (*v).panning;
    if pan && !(*v).cursor_saved {
        let c = gtk::gtk_widget_get_cursor((*v).surface);
        (*v).saved_cursor = if c.is_null() { null_mut() } else { gobject::g_object_ref(c.cast()).cast() };
        (*v).cursor_saved = true;
    }
    if pan {
        let name: &CStr = if (*v).panning { c"grabbing" } else { c"grab" };
        gtk::gtk_widget_set_cursor_from_name((*v).surface, name.as_ptr());
    } else if (*v).cursor_saved {
        gtk::gtk_widget_set_cursor((*v).surface, (*v).saved_cursor);
        if !(*v).saved_cursor.is_null() {
            gobject::g_object_unref((*v).saved_cursor.cast());
            (*v).saved_cursor = null_mut();
        }
        (*v).cursor_saved = false;
    }
}

unsafe extern "C" fn on_pan_begin(gesture: *mut gtk::GtkGestureDrag, _x: f64, _y: f64, data: *mut c_void) {
    let v = data as *mut CanvasViewport;
    let button = gtk::gtk_gesture_single_get_current_button(gesture.cast());
    if button != gdk::GDK_BUTTON_MIDDLE as c_uint && !(button == gdk::GDK_BUTTON_PRIMARY as c_uint && (*v).pan_key != FALSE) {
        gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_DENIED);
        return;
    }
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    (*v).panning = true;
    (*v).pan_h = gtk::gtk_adjustment_get_value(adjustment(v, gtk::GTK_ORIENTATION_HORIZONTAL));
    (*v).pan_v = gtk::gtk_adjustment_get_value(adjustment(v, gtk::GTK_ORIENTATION_VERTICAL));
    update_cursor(v);
}

unsafe extern "C" fn on_pan_update(_gesture: *mut gtk::GtkGestureDrag, dx: f64, dy: f64, data: *mut c_void) {
    let v = data as *mut CanvasViewport;
    if !(*v).panning {
        return;
    }
    gtk::gtk_adjustment_set_value(adjustment(v, gtk::GTK_ORIENTATION_HORIZONTAL), (*v).pan_h - dx);
    gtk::gtk_adjustment_set_value(adjustment(v, gtk::GTK_ORIENTATION_VERTICAL), (*v).pan_v - dy);
}

unsafe extern "C" fn on_pan_end(_gesture: *mut gtk::GtkGesture, _sequence: *mut c_void, data: *mut c_void) {
    let v = data as *mut CanvasViewport;
    if !(*v).panning {
        return;
    }
    (*v).panning = false;
    update_cursor(v);
}

/// Shift one axis just enough to bring [start, end) (view coordinates) in
unsafe fn reveal_axis(v: *mut CanvasViewport, o: gtk::GtkOrientation, start: f64, end: f64) {
    let adj = adjustment(v, o);
    let page = gtk::gtk_adjustment_get_page_size(adj);
    let value = gtk::gtk_adjustment_get_value(adj);
    if start < 0.0 || end - start > page {
        gtk::gtk_adjustment_set_value(adj, value + start);
    } else if end > page {
        gtk::gtk_adjustment_set_value(adj, value + end - page);
    }
}

/// A block (or a widget in it) took the focus: scroll to it only when it is
/// wholly out of sight. The page itself taking the focus (deselect, click on
/// an empty spot) never moves the view. FALSE when the block is not laid
/// out yet.
unsafe fn reveal_focus(v: *mut CanvasViewport) -> bool {
    if (*v).root.is_null() {
        return true;
    }
    let w = gtk::gtk_root_get_focus((*v).root);
    if w.is_null() || w == (*v).surface || gtk::gtk_widget_is_ancestor(w, (*v).surface) == FALSE {
        return true;
    }
    let view = gtk::gtk_scrolled_window_get_child((*v).scroll.cast());
    if view.is_null() {
        return true;
    }
    // Unallocated, its bounds would be the page's top-left corner
    if gtk::gtk_widget_get_width(w) <= 0 && gtk::gtk_widget_get_height(w) <= 0 {
        return false;
    }
    let mut r: gtk4::graphene::ffi::graphene_rect_t = std::mem::zeroed();
    if gtk::gtk_widget_compute_bounds(w, view, &mut r) == FALSE {
        return true;
    }
    let vw = gtk::gtk_widget_get_width(view) as f64;
    let vh = gtk::gtk_widget_get_height(view) as f64;
    let x = r.origin.x as f64;
    let y = r.origin.y as f64;
    let (rw, rh) = (r.size.width as f64, r.size.height as f64);
    if x + rw > 0.0 && x < vw && y + rh > 0.0 && y < vh {
        return true;
    }
    reveal_axis(v, gtk::GTK_ORIENTATION_HORIZONTAL, x, x + rw);
    reveal_axis(v, gtk::GTK_ORIENTATION_VERTICAL, y, y + rh);
    true
}

/// A new block is focused before it is laid out: check again next frame
unsafe extern "C" fn on_reveal_tick(_widget: *mut Widget, _clock: *mut gdk::GdkFrameClock, data: *mut c_void)
                                    -> Gboolean {
    let v = data as *mut CanvasViewport;
    (*v).reveal_tick = 0;
    reveal_focus(v);
    gl::G_SOURCE_REMOVE
}

unsafe fn cancel_reveal(v: *mut CanvasViewport) {
    if (*v).reveal_tick != 0 {
        gtk::gtk_widget_remove_tick_callback((*v).scroll, (*v).reveal_tick);
    }
    (*v).reveal_tick = 0;
}

unsafe extern "C" fn on_focus_widget(_object: *mut c_void, _pspec: *mut c_void, data: *mut c_void) {
    let v = data as *mut CanvasViewport;
    cancel_reveal(v);
    if !reveal_focus(v) {
        (*v).reveal_tick = gtk::gtk_widget_add_tick_callback((*v).scroll, Some(on_reveal_tick), v.cast(), None);
    }
}

unsafe fn unwatch_focus(v: *mut CanvasViewport) {
    cancel_reveal(v);
    if !(*v).root.is_null() && (*v).focus_handler != 0 {
        gobject::g_signal_handler_disconnect((*v).root.cast(), (*v).focus_handler);
    }
    (*v).focus_handler = 0;
    // g_clear_weak_pointer()
    if !(*v).root.is_null() {
        gobject::g_object_remove_weak_pointer((*v).root.cast(), std::ptr::addr_of_mut!((*v).root).cast());
        (*v).root = null_mut();
    }
}

unsafe extern "C" fn on_map(widget: *mut Widget, data: *mut c_void) {
    let v = data as *mut CanvasViewport;
    unwatch_focus(v);
    let root = gtk::gtk_widget_get_root(widget);
    if root.is_null() {
        return;
    }
    // g_set_weak_pointer()
    (*v).root = root;
    gobject::g_object_add_weak_pointer(root.cast(), std::ptr::addr_of_mut!((*v).root).cast());
    (*v).focus_handler = connect(root.cast(), c"notify::focus-widget", on_focus_widget as Notify, v.cast());
}

unsafe extern "C" fn on_unmap(_widget: *mut Widget, data: *mut c_void) {
    unwatch_focus(data.cast());
}

type Notify = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);

/// g_signal_connect() of a handler of any signature
unsafe fn connect<F: Copy>(object: *mut c_void, signal: &CStr, handler: F, data: *mut c_void) -> c_ulong {
    assert!(std::mem::size_of::<F>() == std::mem::size_of::<unsafe extern "C" fn()>());
    let h = std::mem::transmute_copy::<F, unsafe extern "C" fn()>(&handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(h), data, None, 0)
}

/// # Safety
/// `surface` is a widget without a parent.
#[no_mangle]
pub unsafe extern "C" fn canvas_viewport_new(surface: *mut Widget, on_zoom: CanvasZoomNotify, data: *mut c_void)
                                             -> *mut CanvasViewport {
    adopt();
    let v = gl::g_malloc0(std::mem::size_of::<CanvasViewport>()) as *mut CanvasViewport;
    (*v).surface = surface;
    (*v).on_zoom = on_zoom;
    (*v).data = data;
    (*v).zoom = zoom_box_new(surface);

    (*v).scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy((*v).scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_widget_set_vexpand((*v).scroll, TRUE);
    gtk::gtk_scrolled_window_set_child((*v).scroll.cast(), (*v).zoom);
    // The page is wrapped in a viewport, which would scroll to the focused
    // widget: to the page's top-left corner when the page takes the focus.
    // on_focus_widget() scrolls to blocks instead.
    let view = gtk::gtk_scrolled_window_get_child((*v).scroll.cast());
    if !view.is_null() && gobject::g_type_check_instance_is_a(view.cast(), gtk::gtk_viewport_get_type()) != FALSE {
        gtk::gtk_viewport_set_scroll_to_focus(view.cast(), FALSE);
    }
    type WidgetCb = unsafe extern "C" fn(*mut Widget, *mut c_void);
    connect((*v).scroll.cast(), c"map", on_map as WidgetCb, v.cast());
    connect((*v).scroll.cast(), c"unmap", on_unmap as WidgetCb, v.cast());

    let scroll = gtk::gtk_event_controller_scroll_new(gtk::GTK_EVENT_CONTROLLER_SCROLL_VERTICAL);
    gtk::gtk_event_controller_set_propagation_phase(scroll, gtk::GTK_PHASE_CAPTURE);
    type ScrollCb = unsafe extern "C" fn(*mut gtk::GtkEventControllerScroll, f64, f64, *mut c_void) -> Gboolean;
    connect(scroll.cast(), c"scroll", on_scroll as ScrollCb, v.cast());
    gtk::gtk_widget_add_controller((*v).scroll, scroll);

    let motion = gtk::gtk_event_controller_motion_new();
    type MotionCb = unsafe extern "C" fn(*mut c_void, f64, f64, *mut c_void);
    type LeaveCb = unsafe extern "C" fn(*mut c_void, *mut c_void);
    connect(motion.cast(), c"motion", on_motion as MotionCb, v.cast());
    connect(motion.cast(), c"leave", on_leave as LeaveCb, v.cast());
    gtk::gtk_widget_add_controller((*v).scroll, motion);

    // Before the page's own drag (capture phase, on an ancestor)
    let pan = gtk::gtk_gesture_drag_new();
    gtk::gtk_gesture_single_set_button(pan.cast(), 0);
    gtk::gtk_event_controller_set_propagation_phase(pan.cast(), gtk::GTK_PHASE_CAPTURE);
    type DragCb = unsafe extern "C" fn(*mut gtk::GtkGestureDrag, f64, f64, *mut c_void);
    type EndCb = unsafe extern "C" fn(*mut gtk::GtkGesture, *mut c_void, *mut c_void);
    connect(pan.cast(), c"drag-begin", on_pan_begin as DragCb, v.cast());
    connect(pan.cast(), c"drag-update", on_pan_update as DragCb, v.cast());
    connect(pan.cast(), c"end", on_pan_end as EndCb, v.cast());
    gtk::gtk_widget_add_controller((*v).scroll, pan.cast());
    v
}

/// # Safety
/// NULL or a viewport of canvas_viewport_new(), not used after.
#[no_mangle]
pub unsafe extern "C" fn canvas_viewport_free(v: *mut CanvasViewport) {
    if v.is_null() {
        return;
    }
    unwatch_focus(v);
    if !(*v).saved_cursor.is_null() {
        gobject::g_object_unref((*v).saved_cursor.cast());
        (*v).saved_cursor = null_mut();
    }
    gl::g_free(v.cast());
}

/// # Safety
/// `v` is a viewport.
#[no_mangle]
pub unsafe extern "C" fn canvas_viewport_get_widget(v: *mut CanvasViewport) -> *mut Widget {
    (*v).scroll
}

/// # Safety
/// `v` is a viewport.
#[no_mangle]
pub unsafe extern "C" fn canvas_viewport_get_scale(v: *mut CanvasViewport) -> f64 {
    scale_of(v)
}

/// # Safety
/// `v` is a viewport.
#[no_mangle]
pub unsafe extern "C" fn canvas_viewport_zoom_step(v: *mut CanvasViewport, step: c_int) {
    let cur = scale_of(v);
    let mut scale = if step == 0 { 1.0 } else { cur * KEY_FACTOR.powf(step as f64) };
    // Stop at 100 % on the way, so it is easy to get back to
    if step != 0 && (cur - 1.0) * (scale - 1.0) < 0.0 {
        scale = 1.0;
    }
    zoom_at_centre(v, scale);
}

/// # Safety
/// `v` is a viewport.
#[no_mangle]
pub unsafe extern "C" fn canvas_viewport_set_top_inset(v: *mut CanvasViewport, inset: c_int) {
    (*v).top_inset = inset.max(0);
    gtk::gtk_widget_set_margin_top((*v).zoom, (*v).top_inset);
}

/// # Safety
/// `v` is a viewport.
#[no_mangle]
pub unsafe extern "C" fn canvas_viewport_reserve_right(v: *mut CanvasViewport, inset: c_int) {
    if inset <= (*v).right_inset {
        return;
    }
    (*v).right_inset = inset;
    gtk::gtk_widget_set_margin_end((*v).zoom, (*v).right_inset);
}

/// # Safety
/// `v` is a viewport.
#[no_mangle]
pub unsafe extern "C" fn canvas_viewport_reset(v: *mut CanvasViewport) {
    zoom_at(v, 1.0, 0.0, 0.0);
    gtk::gtk_adjustment_set_value(adjustment(v, gtk::GTK_ORIENTATION_HORIZONTAL), 0.0);
    gtk::gtk_adjustment_set_value(adjustment(v, gtk::GTK_ORIENTATION_VERTICAL), 0.0);
}

/// # Safety
/// `v` is a viewport, `x` and `y` writable.
#[no_mangle]
pub unsafe extern "C" fn canvas_viewport_origin(v: *mut CanvasViewport, x: *mut c_int, y: *mut c_int) {
    *x = (gtk::gtk_adjustment_get_value(adjustment(v, gtk::GTK_ORIENTATION_HORIZONTAL)) / scale_of(v)) as c_int;
    *y = (gtk::gtk_adjustment_get_value(adjustment(v, gtk::GTK_ORIENTATION_VERTICAL)) / scale_of(v)) as c_int;
}

/// # Safety
/// `v` is a viewport.
#[no_mangle]
pub unsafe extern "C" fn canvas_viewport_set_pan_key(v: *mut CanvasViewport, held: Gboolean) {
    if (*v).pan_key == held {
        return;
    }
    (*v).pan_key = held;
    update_cursor(v);
}
