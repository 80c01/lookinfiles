//! For the suites of widget modules (`display: true`): GTK started once,
//! the case skipped without a display, a window to map a widget in, what a
//! widget drew.

use gtk4::ffi::GtkWidget;
use gtk4::glib::ffi::gpointer;
use std::cell::Cell;
use std::time::Duration;

thread_local! {
    static STATE: Cell<i8> = const { Cell::new(-1) };
}

/// true (and the case skipped) without a display; start each case with
/// `if no_display() { return; }`
pub fn no_display() -> bool {
    if STATE.get() < 0 {
        // No accessibility bus: its warning would be fatal in a test
        super::setenv("GTK_A11Y", "none");
        // Mesa warns on stderr under an X server without DRI3 (Xvfb on CI):
        // keep it out of the tests that compare stderr
        super::setenv("EGL_LOG_LEVEL", "fatal");
        // Built without GStreamer, a media stream is GTK's own GtkMediaFile:
        // keep GTK's GStreamer backend (installed on CI) out of the tests, as
        // on a machine without it; it asserts on a stream with no file
        #[cfg(not(have_gstreamer))]
        super::setenv("GTK_MEDIA", "none");
        // SAFETY: on the main thread, once
        let ok = unsafe { gtk4::ffi::gtk_init_check() } != 0;
        if ok {
            // SAFETY: GTK was just initialized on this thread
            unsafe { gtk4::set_initialized() };
        }
        STATE.set(ok as i8);
    }
    if STATE.get() > 0 {
        return false;
    }
    super::skip("no display (run under xvfb-run)");
    true
}

unsafe extern "C" fn tick(_w: *mut GtkWidget, _clock: *mut gtk4::gdk::ffi::GdkFrameClock, data: gpointer) -> glib::ffi::gboolean {
    // SAFETY: data is the frame counter of render()
    unsafe { *(data as *mut i32) += 1 };
    glib::ffi::GTRUE
}

/// A window of the test holding w, presented and mapped (destroy it with
/// `gtk_window_destroy()`)
///
/// # Safety
/// w is a widget without a parent, GTK initialized
pub unsafe fn window(w: *mut GtkWidget) -> *mut GtkWidget {
    unsafe {
        let win = gtk4::ffi::gtk_window_new();
        gtk4::ffi::gtk_window_set_child(win.cast(), w);
        gtk4::ffi::gtk_window_present(win.cast());
        super::wait_for(Duration::from_secs(2), || gtk4::ffi::gtk_widget_get_mapped(w) != 0);
        assert!(gtk4::ffi::gtk_widget_get_mapped(w) != 0);
        win
    }
}

/// What w (mapped) last drew, after two frames, as an image surface of its
/// size
///
/// # Safety
/// w is a mapped widget
pub unsafe fn render(w: *mut GtkWidget) -> gtk4::cairo::ImageSurface {
    use gtk4::ffi as g;
    unsafe {
        let mut frames = 0i32;
        let id = g::gtk_widget_add_tick_callback(w, Some(tick), (&mut frames as *mut i32).cast(), None);
        super::wait_for(Duration::from_secs(1), || std::ptr::read_volatile(&frames) >= 2);
        g::gtk_widget_remove_tick_callback(w, id);
        let width = g::gtk_widget_get_width(w).max(1);
        let height = g::gtk_widget_get_height(w).max(1);
        let paintable = g::gtk_widget_paintable_new(w);
        let snapshot = g::gtk_snapshot_new();
        gtk4::gdk::ffi::gdk_paintable_snapshot(paintable.cast(), snapshot.cast(), width as f64, height as f64);
        let node = g::gtk_snapshot_free_to_node(snapshot);
        let surface = gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, width, height).expect("surface");
        if !node.is_null() {
            let cr = gtk4::cairo::Context::new(&surface).expect("cairo context");
            gtk4::gsk::ffi::gsk_render_node_draw(node, cr.to_raw_none());
            drop(cr);
            gtk4::gsk::ffi::gsk_render_node_unref(node);
        }
        surface.flush();
        glib::gobject_ffi::g_object_unref(paintable.cast());
        surface
    }
}

/// Pixels of a surface not fully transparent
pub fn painted(s: &mut gtk4::cairo::ImageSurface) -> usize {
    let (w, h, stride) = (s.width() as usize, s.height() as usize, s.stride() as usize);
    let data = s.data().expect("surface data");
    (0..h)
        .flat_map(|y| (0..w).map(move |x| y * stride + x * 4))
        .filter(|&o| u32::from_ne_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]) >> 24 != 0)
        .count()
}
