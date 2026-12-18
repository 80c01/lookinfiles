//! minimap (minimap.rs and minimap_render.rs): shown while the text is
//! taller than the view (the view's scrollbar given to it then, back when
//! hidden), turned off one by one and all at once (the ones made next too),
//! the extra condition, the preview's minimap only on the Preview page; a
//! press below the slider and the wheel scrolling the view; the render
//! drawing the text and following it. Needs a display: skipped without one.

use crate::support::display::{self, no_display};
use crate::support::{cstr, owned, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkTextIter, GtkWidget};
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::app_types::AppData;
use lookin::widgets::minimap::*;
use std::ffi::{c_char, c_int, c_void};
use std::mem::MaybeUninit;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "minimap",
    display: true,
    cases: &[("shown", shown), ("enabled", enabled), ("viewer", viewer), ("scrolling", scrolling), ("render", render_case)],
    ..Suite::BASE
};

struct World {
    win: *mut GtkWidget,
    view: *mut GtkWidget,
    sw: *mut GtkWidget,
    minimap: *mut GtkWidget,
    allowed: bool,
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !crate::support::iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

/// The minimap shows or hides once the text is laid out, later under load
/// (make check): wait up to 5 s for the expected state
fn visible_soon(m: *mut GtkWidget, want: bool) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while visible(m) != want && Instant::now() < end {
        spin(10);
    }
    visible(m)
}

fn set_lines(w: &World, n: i32) {
    let mut s = String::new();
    for i in 0..n {
        s.push_str(&format!("line {i} of the text, some words\n"));
    }
    let t = cstr(&s);
    // SAFETY: a text view, a C string
    unsafe { g::gtk_text_buffer_set_text(g::gtk_text_view_get_buffer(w.view.cast()), t.as_ptr(), -1) };
    spin(300);
}

fn new_world() -> World {
    World { win: null_mut(), view: null_mut(), sw: null_mut(), minimap: null_mut(), allowed: false }
}

fn row_of(w: &mut World) -> *mut GtkWidget {
    // SAFETY: GTK initialized
    unsafe {
        w.view = g::gtk_text_view_new();
        w.sw = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(w.sw.cast(), w.view);
        g::gtk_widget_set_hexpand(w.sw, 1);
        g::gtk_widget_set_size_request(w.sw, 300, 200);
        let row = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        g::gtk_box_append(row.cast(), w.sw);
        row
    }
}

fn world() -> Box<World> {
    let mut w = Box::new(new_world());
    let row = row_of(&mut w);
    // SAFETY: the row's text view, a C string
    unsafe {
        w.minimap = minimap_new_for_view(w.view, c"test".as_ptr());
        g::gtk_box_append(row.cast(), w.minimap);
        w.win = display::window(row);
    }
    spin(100);
    w
}

fn world_free(w: Box<World>) {
    // SAFETY: the world's window
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    spin(50);
}

fn vpolicy(w: &World) -> g::GtkPolicyType {
    let (mut h, mut v) = (0, 0);
    // SAFETY: the world's scrolled window
    unsafe { g::gtk_scrolled_window_get_policy(w.sw.cast(), &mut h, &mut v) };
    v
}

fn value(w: &World) -> f64 {
    // SAFETY: the world's scrolled window
    unsafe { g::gtk_adjustment_get_value(g::gtk_scrolled_window_get_vadjustment(w.sw.cast())) }
}

fn shown() {
    if no_display() {
        return;
    }
    let w = world();
    assert!(!visible_soon(w.minimap, false));
    set_lines(&w, 300);
    assert!(visible_soon(w.minimap, true));
    assert_eq!(vpolicy(&w), g::GTK_POLICY_EXTERNAL);
    set_lines(&w, 2);
    assert!(!visible_soon(w.minimap, false));
    assert_eq!(vpolicy(&w), g::GTK_POLICY_AUTOMATIC);
    world_free(w);
}

unsafe extern "C" fn shown_if(data: *mut c_void) -> gffi::gboolean {
    // SAFETY: the World given with it
    unsafe { (*(data as *const World)).allowed as gffi::gboolean }
}

fn enabled() {
    if no_display() {
        return;
    }
    let mut w = world();
    set_lines(&w, 300);
    // SAFETY (the calls of the case): the world's minimap
    unsafe {
        assert!(minimap_view_enabled(w.minimap) != 0);
        minimap_view_set_enabled(w.minimap, 0);
        spin(50);
        assert!(!visible_soon(w.minimap, false));
        assert_eq!(vpolicy(&w), g::GTK_POLICY_AUTOMATIC);
        minimap_view_set_enabled(w.minimap, 1);
        spin(100);
        assert!(visible_soon(w.minimap, true));
        // All of them, and the next ones
        minimap_set_enabled(0);
        spin(50);
        assert!(!visible_soon(w.minimap, false));
        let view = g::gtk_text_view_new();
        gobject::g_object_ref_sink(view.cast());
        let next = minimap_new_for_view(view, c"next".as_ptr());
        gobject::g_object_ref_sink(next.cast());
        assert!(minimap_view_enabled(next) == 0);
        gobject::g_object_unref(next.cast());
        gobject::g_object_unref(view.cast());
        minimap_set_enabled(1);
        spin(100);
        assert!(visible_soon(w.minimap, true));
        // The extra condition
        w.allowed = false;
        let data: *mut World = &mut *w;
        minimap_view_set_shown_if(w.minimap, Some(shown_if), data.cast());
        minimap_view_update_visibility(w.minimap);
        spin(100);
        assert!(!visible_soon(w.minimap, false));
        (*data).allowed = true;
        minimap_view_update_visibility(w.minimap);
        spin(100);
        assert!(visible_soon(w.minimap, true));
        // NULL is refused quietly
        assert!(minimap_view_enabled(null_mut()) == 0);
        minimap_view_update_visibility(null_mut());
        minimap_view_cache_clear(null_mut());
    }
    world_free(w);
}

fn viewer() {
    if no_display() {
        return;
    }
    let mut w = new_world();
    // SAFETY (the calls of the case): a zeroed AppData (as g_new0) and the
    // widgets of the case
    unsafe {
        let app = gffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        assert!(minimap_viewer_is_hidden(app) == 0);
        minimap_update_visibility(app); // before it exists: nothing
        let row = row_of(&mut w);
        (*app).text_view = w.view;
        let nb = g::gtk_notebook_new();
        g::gtk_notebook_append_page(nb.cast(), row, g::gtk_label_new(c"Preview".as_ptr()));
        g::gtk_notebook_append_page(nb.cast(), g::gtk_label_new(c"other".as_ptr()), g::gtk_label_new(c"Git".as_ptr()));
        (*app).notebook = nb;
        w.minimap = minimap_viewer_new(app);
        assert!((*app).viewer_minimap == w.minimap);
        g::gtk_box_append(row.cast(), w.minimap);
        w.win = display::window(nb);
        set_lines(&w, 300);
        assert!(visible_soon(w.minimap, true));
        assert!(minimap_viewer_is_hidden(app) == 0);
        // Another page: hidden
        g::gtk_notebook_set_current_page(nb.cast(), 1);
        minimap_update_visibility(app);
        spin(100);
        assert!(!visible_soon(w.minimap, false));
        assert!(minimap_viewer_is_hidden(app) != 0);
        g::gtk_notebook_set_current_page(nb.cast(), 0);
        minimap_update_visibility(app);
        spin(100);
        assert!(visible_soon(w.minimap, true));
        // Turned off: not "hidden" (it would not show)
        minimap_viewer_set_enabled(app, 0);
        spin(50);
        assert!(minimap_viewer_enabled(app) == 0);
        assert!(minimap_viewer_is_hidden(app) == 0);
        minimap_viewer_set_enabled(app, 1);
        minimap_viewer_cache_clear(app);
        minimap_invalidate(app);
        spin(100);
        assert!(visible_soon(w.minimap, true));
        g::gtk_window_destroy(w.win.cast());
        spin(50);
        gffi::g_free(app.cast());
    }
}

fn scrolling() {
    if no_display() {
        return;
    }
    let w = world();
    set_lines(&w, 1000);
    assert_eq!(value(&w), 0.0);
    // A press near the bottom: the view centred on what is there
    // SAFETY (the calls of the case): the world's minimap and its controllers
    // (kept by it)
    unsafe {
        let controllers = g::gtk_widget_observe_controllers(w.minimap);
        let mut click: *mut gobject::GObject = null_mut();
        let mut wheel: *mut gobject::GObject = null_mut();
        for i in 0..gio::g_list_model_get_n_items(controllers) {
            let c = gio::g_list_model_get_item(controllers, i) as *mut gobject::GObject;
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0 {
                click = c;
            }
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_scroll_get_type()) != 0 {
                wheel = c;
            }
            gobject::g_object_unref(c);
        }
        gobject::g_object_unref(controllers.cast());
        assert!(!click.is_null());
        assert!(!wheel.is_null());
        // Under load (make check) the layout and the scroll come late: poll
        let end = Instant::now() + Duration::from_secs(5);
        while g::gtk_widget_get_height(w.minimap) <= 0 && Instant::now() < end {
            spin(10);
        }
        let h = g::gtk_widget_get_height(w.minimap);
        gobject::g_signal_emit_by_name(click.cast(), c"pressed".as_ptr(), 1 as c_int, 10.0f64, h as f64 - 5.0);
        gobject::g_signal_emit_by_name(click.cast(), c"released".as_ptr(), 1 as c_int, 10.0f64, h as f64 - 5.0);
        spin(30);
        while value(&w) <= 0.0 && Instant::now() < end {
            spin(10);
        }
        let pressed = value(&w);
        assert!(pressed > 0.0);
        // The wheel: up scrolls back
        let mut handled: gffi::gboolean = 0;
        gobject::g_signal_emit_by_name(wheel.cast(), c"scroll".as_ptr(), 0.0f64, -1.0f64, &mut handled as *mut gffi::gboolean);
        assert!(handled != 0);
        assert!(value(&w) < pressed);
        gobject::g_signal_emit_by_name(wheel.cast(), c"scroll".as_ptr(), 0.0f64, 0.0f64, &mut handled as *mut gffi::gboolean);
        assert!(handled == 0);
    }
    world_free(w);
}

/// What w draws now, as a checksum
fn render(w: *mut GtkWidget) -> String {
    // SAFETY: a mapped widget; the snapshot objects freed here
    unsafe {
        let (width, height) = (g::gtk_widget_get_width(w), g::gtk_widget_get_height(w));
        let paintable = g::gtk_widget_paintable_new(w);
        let snapshot = g::gtk_snapshot_new();
        gdk::gdk_paintable_snapshot(paintable.cast(), snapshot.cast(), width as f64, height as f64);
        let node = g::gtk_snapshot_free_to_node(snapshot);
        let mut surface = gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, width, height).expect("surface");
        if !node.is_null() {
            let cr = gtk4::cairo::Context::new(&surface).expect("cairo context");
            gtk4::gsk::ffi::gsk_render_node_draw(node, cr.to_raw_none());
            drop(cr);
            gtk4::gsk::ffi::gsk_render_node_unref(node);
        }
        surface.flush();
        let stride = surface.stride() as usize;
        let sum = {
            let data = surface.data().expect("surface data");
            let bytes = &data[..stride * height as usize];
            owned(gffi::g_compute_checksum_for_data(gffi::G_CHECKSUM_MD5, bytes.as_ptr(), bytes.len())).unwrap()
        };
        gobject::g_object_unref(paintable.cast());
        sum
    }
}

fn render_case() {
    if no_display() {
        return;
    }
    let w = world();
    set_lines(&w, 300);
    let first = render(w.minimap);
    // The same text: the same render
    let again = render(w.minimap);
    assert_eq!(first, again);
    // Scrolled: the slider moves
    // SAFETY: the world's scrolled window
    unsafe { g::gtk_adjustment_set_value(g::gtk_scrolled_window_get_vadjustment(w.sw.cast()), 2000.0) };
    spin(100);
    let scrolled = render(w.minimap);
    assert_ne!(first, scrolled);
    // A tag coloured: the render follows
    // SAFETY: the world's text view; the tag kept by its buffer's table
    unsafe {
        let b = g::gtk_text_view_get_buffer(w.view.cast());
        let mut a = MaybeUninit::<GtkTextIter>::uninit();
        let mut z = MaybeUninit::<GtkTextIter>::uninit();
        g::gtk_text_buffer_get_bounds(b, a.as_mut_ptr(), z.as_mut_ptr());
        let tag = g::gtk_text_buffer_create_tag(
            b,
            std::ptr::null(),
            c"paragraph-background".as_ptr(),
            c"#ff0000".as_ptr(),
            std::ptr::null::<c_char>(),
        );
        g::gtk_text_buffer_apply_tag(b, tag, a.as_ptr(), z.as_ptr());
    }
    spin(300);
    let coloured = render(w.minimap);
    assert_ne!(scrolled, coloured);
    world_free(w);
}
