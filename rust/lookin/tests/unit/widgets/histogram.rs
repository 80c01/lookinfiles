//! histogram: the chart's size, activation by click and keys (Left /
//! Right / Home / End, Enter; not with Control), the tooltip of the group,
//! the selection and its bounds, the bars drawn in their colours, the pair
//! side by side or one over the other and its handler. Needs a display:
//! skipped without one.

use crate::support::display::{self, no_display};
use crate::support::Suite;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkEventController, GtkWidget};
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::theme::palette::*;
use lookin::widgets::histogram::*;
use std::cell::RefCell;
use std::ffi::{c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "histogram",
    display: true,
    cases: &[("size", size), ("activate", activate), ("draw", draw), ("pair", pair), ("safe_api", safe_api)],
    ..Suite::BASE
};

/// HISTOGRAM_PAIR_MIN_WIDTH (histogram.rs)
const HISTOGRAM_PAIR_MIN_WIDTH: c_int = 280;

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

unsafe extern "C" fn on_activate(data: *mut c_void, bin: c_uint) {
    // SAFETY: data is a static C string
    let d = unsafe { CStr::from_ptr(data as *const _) }.to_str().unwrap();
    CALLS.with(|c| c.borrow_mut().push_str(&format!("{d}{bin} ")));
}

fn calls() -> String {
    CALLS.with(|c| c.borrow().clone())
}

fn controller(w: *mut GtkWidget, t: glib::ffi::GType) -> *mut GtkEventController {
    let mut found = null_mut();
    // SAFETY: the controllers of a live widget (kept by it)
    unsafe {
        let list = g::gtk_widget_observe_controllers(w);
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i) as *mut GtkEventController;
            if gobject::g_type_check_instance_is_a(c.cast(), t) != 0 {
                found = c;
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(list.cast());
    }
    found
}

fn key(chart: *mut GtkWidget, keyval: c_int, mods: c_uint) -> bool {
    let mut handled: glib::ffi::gboolean = 0;
    // SAFETY: the chart's key controller; key-pressed (guint, guint,
    // GdkModifierType) returns a gboolean
    unsafe {
        gobject::g_signal_emit_by_name(
            controller(chart, g::gtk_event_controller_key_get_type()).cast(),
            c"key-pressed".as_ptr(),
            keyval as c_uint,
            0 as c_uint,
            mods,
            &mut handled,
        );
    }
    handled != 0
}

fn bins() -> [HistogramBin; 4] {
    [
        HistogramBin { label: c"1k".as_ptr(), tip: c"small files".as_ptr(), count: 10, size: 100 },
        HistogramBin { label: c"1M".as_ptr(), tip: null(), count: 5, size: 50000 },
        HistogramBin { label: c"1G".as_ptr(), tip: c"big".as_ptr(), count: 0, size: 0 },
        HistogramBin { label: c"more".as_ptr(), tip: c"the rest".as_ptr(), count: 1, size: 1 },
    ]
}

fn set(c: *mut GtkWidget, n: c_uint) {
    let b = bins();
    // SAFETY: NULL or a chart, n bins (copied by the chart)
    unsafe { histogram_set(c, b.as_ptr(), n) };
}

fn size() {
    if no_display() {
        return;
    }
    // SAFETY (the calls of the case): GTK initialized; the chart of the case
    unsafe {
        let c: *mut GtkWidget = gobject::g_object_ref_sink(histogram_new().cast()).cast();
        assert!(gobject::g_type_check_instance_is_a(c.cast(), g::gtk_drawing_area_get_type()) != 0);
        assert!(g::gtk_widget_has_css_class(c, c"histogram".as_ptr()) != 0);
        let (mut min, mut nat) = (0, 0);
        g::gtk_widget_measure(c, g::GTK_ORIENTATION_VERTICAL, -1, &mut min, &mut nat, null_mut(), null_mut());
        assert_eq!(min, 48);
        assert_eq!(nat, 120);
        g::gtk_widget_measure(c, g::GTK_ORIENTATION_HORIZONTAL, -1, &mut min, &mut nat, null_mut(), null_mut());
        assert_eq!(nat, 0);
        assert!(g::gtk_widget_get_focusable(c) == 0);
        gobject::g_object_unref(c.cast());
    }
}

fn activate() {
    if no_display() {
        return;
    }
    CALLS.with(|c| c.borrow_mut().clear());
    // SAFETY (the calls of the case): GTK initialized; the chart of the case
    unsafe {
        let c = histogram_new();
        g::gtk_widget_set_size_request(c, 400, 120);
        let win = display::window(c);
        set(c, 4);
        // Laid out (the clicks need its width)
        drop(display::render(c));
        // No handler: keys and clicks do nothing
        assert!(!key(c, gdk::GDK_KEY_Return, 0));
        histogram_set_activate(c, Some(on_activate), c"a".as_ptr() as *mut c_void);
        assert!(g::gtk_widget_get_focusable(c) != 0);
        assert!(key(c, gdk::GDK_KEY_Right, 0));
        assert!(key(c, gdk::GDK_KEY_Right, 0));
        assert!(key(c, gdk::GDK_KEY_Return, 0));
        assert!(key(c, gdk::GDK_KEY_End, 0));
        assert!(key(c, gdk::GDK_KEY_Right, 0)); // stays on the last
        assert!(key(c, gdk::GDK_KEY_space, 0));
        assert!(key(c, gdk::GDK_KEY_Home, 0));
        assert!(key(c, gdk::GDK_KEY_KP_Enter, 0));
        assert!(!key(c, gdk::GDK_KEY_Return, gdk::GDK_CONTROL_MASK));
        assert!(!key(c, gdk::GDK_KEY_a, 0));
        assert_eq!(calls(), "a2 a3 a0 ");
        // Fewer groups: the focus goes to the new last one
        assert!(key(c, gdk::GDK_KEY_End, 0));
        set(c, 2);
        assert!(key(c, gdk::GDK_KEY_Return, 0));
        assert_eq!(calls(), "a2 a3 a0 a1 ");
        set(c, 4);
        // A click on the second quarter, below the legend; none above it
        CALLS.with(|c| c.borrow_mut().clear());
        let click = controller(c, g::gtk_gesture_click_get_type());
        gobject::g_signal_emit_by_name(click.cast(), c"pressed".as_ptr(), 1 as c_int, 150.0f64, 60.0f64);
        gobject::g_signal_emit_by_name(click.cast(), c"pressed".as_ptr(), 1 as c_int, 150.0f64, 5.0f64);
        gobject::g_signal_emit_by_name(click.cast(), c"pressed".as_ptr(), 1 as c_int, 399.0f64, 60.0f64);
        assert_eq!(calls(), "a1 a3 ");
        // The tooltip of the group under the pointer, none without a tip
        let tooltip = gobject::g_object_new(g::gtk_tooltip_get_type(), null());
        let mut shown: glib::ffi::gboolean = 0;
        gobject::g_signal_emit_by_name(c.cast(), c"query-tooltip".as_ptr(), 10 as c_int, 60 as c_int, 0 as c_int, tooltip, &mut shown);
        assert!(shown != 0);
        gobject::g_signal_emit_by_name(c.cast(), c"query-tooltip".as_ptr(), 150 as c_int, 60 as c_int, 0 as c_int, tooltip, &mut shown);
        assert!(shown == 0);
        gobject::g_signal_emit_by_name(c.cast(), c"query-tooltip".as_ptr(), 10 as c_int, 5 as c_int, 0 as c_int, tooltip, &mut shown);
        assert!(shown == 0);
        gobject::g_object_unref(tooltip);
        histogram_set_activate(c, None, null_mut());
        assert!(g::gtk_widget_get_focusable(c) == 0);
        g::gtk_window_destroy(win.cast());
    }
}

/// Pixels of the render close to role's colour
fn count_colour(s: &mut gtk4::cairo::ImageSurface, role: usize) -> i32 {
    let (r, gr, b) = palette_rgb(role as c_int);
    let (w, h, stride) = (s.width() as usize, s.height() as usize, s.stride() as usize);
    let data = s.data().expect("surface data");
    let mut n = 0;
    for y in 0..h {
        for x in 0..w {
            let o = y * stride + x * 4;
            let p = u32::from_ne_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
            let a = (p >> 24) as i32;
            if a < 200 {
                continue;
            }
            let pr = ((p >> 16) & 0xff) as i32 * 255 / a;
            let pg = ((p >> 8) & 0xff) as i32 * 255 / a;
            let pb = (p & 0xff) as i32 * 255 / a;
            if (pr - (r * 255.0) as i32).abs() < 12 && (pg - (gr * 255.0) as i32).abs() < 12 && (pb - (b * 255.0) as i32).abs() < 12 {
                n += 1;
            }
        }
    }
    n
}

fn draw() {
    if no_display() {
        return;
    }
    // SAFETY (the calls of the case): GTK initialized; the chart of the case
    unsafe {
        let c = histogram_new();
        g::gtk_widget_set_size_request(c, 200, 120);
        let win = display::window(c);
        let mut s = display::render(c);
        // No group: only the legend's swatches
        let blue = count_colour(&mut s, PAL_ICON_BLUE);
        assert!(blue > 0);
        drop(s);
        set(c, 4);
        let mut s = display::render(c);
        assert!(count_colour(&mut s, PAL_ICON_BLUE) > blue + 100);
        assert!(count_colour(&mut s, PAL_ICON_ORANGE) > 100);
        drop(s);
        // A group chosen: its background drawn, out of range ignored
        histogram_set_selected(c, 1);
        let mut s = display::render(c);
        assert!(count_colour(&mut s, PAL_BG_SELECTED) > 100);
        drop(s);
        histogram_set_selected(c, 9);
        let mut s = display::render(c);
        assert_eq!(count_colour(&mut s, PAL_BG_SELECTED), 0);
        drop(s);
        set(null_mut(), 1);
        histogram_set_selected(null_mut(), 0);
        g::gtk_window_destroy(win.cast());
    }
}

/// A frame drawn, then the idles run
fn settle(w: *mut GtkWidget) {
    // SAFETY: a mapped widget
    drop(unsafe { display::render(w) });
    for _ in 0..10 {
        crate::support::iterate(false);
    }
}

unsafe extern "C" fn on_changed(data: *mut c_void, side: c_int) {
    // SAFETY: data is the case's String
    unsafe { (*(data as *mut String)).push_str(&format!("{side} ")) };
}

fn pair() {
    if no_display() {
        return;
    }
    // SAFETY (the calls of the case): GTK initialized; the widgets of the case
    unsafe {
        let a = histogram_new();
        let b = histogram_new();
        let pair = histogram_pair_new(a, b);
        assert!(g::gtk_widget_has_css_class(pair, c"histogram-pair".as_ptr()) != 0);
        let mut changes = Box::new(String::new());
        histogram_pair_set_changed(pair, Some(on_changed), (&mut *changes as *mut String).cast());
        let fixed = g::gtk_fixed_new();
        g::gtk_fixed_put(fixed.cast(), pair, 0.0, 0.0);
        g::gtk_widget_set_size_request(pair, 2 * HISTOGRAM_PAIR_MIN_WIDTH + 16, 120);
        let win = display::window(fixed);
        settle(fixed);
        let mut r: gtk4::graphene::ffi::graphene_rect_t = std::mem::zeroed();
        assert!(g::gtk_widget_compute_bounds(b, pair, &mut r) != 0);
        assert!(r.origin.x > 0.0);
        assert!(r.origin.y == 0.0);
        // Narrow and tall: one over the other, told once the layout is over
        g::gtk_widget_set_size_request(pair, 300, 300);
        settle(fixed);
        assert!(g::gtk_widget_compute_bounds(b, pair, &mut r) != 0);
        assert!(r.origin.x == 0.0);
        assert!(r.origin.y > 0.0);
        assert_eq!(*changes, "0 ");
        // Measures: one over the other when narrow, side by side when wide
        let (mut min, mut nat) = (0, 0);
        g::gtk_widget_set_size_request(pair, -1, -1);
        g::gtk_widget_measure(pair, g::GTK_ORIENTATION_VERTICAL, 300, &mut min, &mut nat, null_mut(), null_mut());
        assert_eq!(min, 48 + 48 + 16);
        assert_eq!(nat, 120 + 120 + 16);
        g::gtk_widget_measure(pair, g::GTK_ORIENTATION_VERTICAL, 2 * HISTOGRAM_PAIR_MIN_WIDTH + 16, &mut min, &mut nat, null_mut(), null_mut());
        assert_eq!(min, 48);
        assert_eq!(nat, 120);
        assert_eq!(g::gtk_widget_get_request_mode(pair), g::GTK_SIZE_REQUEST_HEIGHT_FOR_WIDTH);
        g::gtk_window_destroy(win.cast());
        drop(changes);
    }
}

/// The Rust API: a chart with groups, activation, the pair and its changes
fn safe_api() {
    use gtk4::prelude::*;
    use lookin::widgets::histogram::*;
    if no_display() {
        return;
    }
    let a = histogram_chart();
    let b = histogram_chart();
    assert!(a.has_css_class("histogram"));
    assert_eq!(a.measure(gtk4::Orientation::Vertical, -1).0, 48);
    assert_eq!(a.measure(gtk4::Orientation::Vertical, -1).1, 120);
    histogram_show(&a, vec![HistogramGroup { label: Some(c"one".into()), tip: None, count: 2, size: 10 },
                            HistogramGroup { label: None, tip: Some(c"two".into()), count: 1, size: 30 }]);
    histogram_select(&a, 1);
    histogram_select(&a, 7); // out of range: none
    assert!(!a.is_focusable());
    histogram_on_activate(&a, |_| {});
    assert!(a.is_focusable());
    histogram_select(&gtk4::Label::new(None).upcast(), 0); // not a chart: ignored
    let pair = histogram_pair(&a, &b);
    assert!(pair.has_css_class("histogram-pair"));
    assert_eq!(pair.request_mode(), gtk4::SizeRequestMode::HeightForWidth);
    let changes = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
    let seen = changes.clone();
    histogram_pair_on_changed(&pair, move |side| seen.borrow_mut().push_str(if side { "1 " } else { "0 " }));
    let fixed = gtk4::Fixed::new();
    fixed.put(&pair, 0.0, 0.0);
    pair.set_size_request(2 * HISTOGRAM_PAIR_MIN_WIDTH + 16, 120);
    let win = gtk4::Window::new();
    win.set_child(Some(&fixed));
    win.present();
    crate::support::wait_for(std::time::Duration::from_secs(2), || fixed.is_mapped());
    settle(fixed.upcast_ref::<gtk4::Widget>().as_ptr());
    let r = b.compute_bounds(&pair).expect("bounds");
    assert!(r.x() > 0.0 && r.y() == 0.0);
    pair.set_size_request(300, 300);
    settle(fixed.upcast_ref::<gtk4::Widget>().as_ptr());
    let r = b.compute_bounds(&pair).expect("bounds");
    assert!(r.x() == 0.0 && r.y() > 0.0);
    assert_eq!(*changes.borrow(), "0 ");
    pair.set_size_request(-1, -1);
    assert_eq!(pair.measure(gtk4::Orientation::Vertical, 300).0, 48 + 48 + 16);
    win.destroy();
}
