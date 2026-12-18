//! frame_watch: with LOOKIN_PROFILE set, the frames of the watched window
//! are logged, the first one marked "first frame", then "startup done"; a
//! slow paint names its phase. Needs a display.

use crate::support::display::no_display;
use crate::support::{cstr, tmp_dir, Suite};
use gtk4::ffi as g;
use lookin::core::profile::profile_init_file;
use lookin::widgets::frame_watch::frame_watch_attach;
use std::cell::Cell;
use std::ffi::{c_int, c_void};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite { name: "frame_watch", display: true, cases: &[("frames", frames)], ..Suite::BASE };

thread_local! {
    static SLOW: Cell<bool> = const { Cell::new(false) };
    static FRAMES: Cell<i32> = const { Cell::new(0) };
}

unsafe extern "C" fn on_draw(_area: *mut g::GtkDrawingArea, cr: *mut gtk4::cairo::ffi::cairo_t, w: c_int, h: c_int, _data: *mut c_void) {
    // SAFETY: GTK's cairo context of the draw
    unsafe {
        gtk4::cairo::ffi::cairo_rectangle(cr, 0.0, 0.0, w as f64, h as f64);
        gtk4::cairo::ffi::cairo_fill(cr);
    }
    if SLOW.get() {
        SLOW.set(false);
        let end = Instant::now() + Duration::from_millis(40);
        while Instant::now() < end {}
    }
}

unsafe extern "C" fn on_frame(_clock: *mut gtk4::gdk::ffi::GdkFrameClock, _data: *mut c_void) {
    FRAMES.set(FRAMES.get() + 1);
}

fn rest() {
    let end = Instant::now() + Duration::from_secs(3);
    let mut quiet = Instant::now();
    let mut seen = FRAMES.get();
    while quiet.elapsed() < Duration::from_millis(200) && Instant::now() < end {
        crate::support::iterate(false);
        if FRAMES.get() != seen {
            seen = FRAMES.get();
            quiet = Instant::now();
        }
    }
}

/// The number after `key` in s (g_ascii_strtod)
fn number_after(s: &str, key: &str) -> f64 {
    let rest = &s[s.find(key).unwrap() + key.len()..];
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
    rest[..end].parse().unwrap()
}

fn frames() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("test_frame_watch_XXXXXX");
    let path = dir.join("p.log");
    let p = cstr(path.to_str().unwrap());
    // SAFETY: GTK initialized; the window is destroyed at the end
    unsafe {
        profile_init_file(p.as_ptr());
        let win = g::gtk_window_new();
        let area = g::gtk_drawing_area_new();
        g::gtk_drawing_area_set_content_width(area.cast(), 50);
        g::gtk_drawing_area_set_content_height(area.cast(), 50);
        g::gtk_drawing_area_set_draw_func(area.cast(), Some(on_draw), std::ptr::null_mut(), None);
        g::gtk_window_set_child(win.cast(), area);
        frame_watch_attach(win.cast());
        g::gtk_window_present(win.cast());
        let cb: unsafe extern "C" fn(*mut gtk4::gdk::ffi::GdkFrameClock, *mut c_void) = on_frame;
        glib::gobject_ffi::g_signal_connect_data(
            g::gtk_widget_get_frame_clock(win).cast(),
            c"after-paint".as_ptr(),
            Some(std::mem::transmute::<unsafe extern "C" fn(*mut gtk4::gdk::ffi::GdkFrameClock, *mut c_void), unsafe extern "C" fn()>(cb)),
            std::ptr::null_mut(),
            None,
            0,
        );
        rest();
        assert!(FRAMES.get() > 0);
        SLOW.set(true);
        g::gtk_widget_queue_draw(area);
        rest();
        let text = std::fs::read_to_string(&path).unwrap();
        // The first frame, then its mark, then the start-up over
        let first = text.find("profile: frame ");
        let mark = text.find(" first frame\n");
        let done = text.find(" startup done\n");
        assert!(first.is_some());
        assert!(mark.is_some());
        assert!(done.is_some());
        let (first, mark, done) = (first.unwrap(), mark.unwrap(), done.unwrap());
        assert!(first < mark && mark < done);
        assert!(!text[mark + 1..].contains(" first frame\n"));
        // The slow frame: paint over 25 ms, update and layout not
        let detail = text[done..].find(" slow (update ").map(|d| &text[done + d..]);
        assert!(detail.is_some());
        let detail = detail.unwrap();
        let update = number_after(detail, "update ");
        let layout = number_after(detail, "layout ");
        let paint = number_after(detail, "paint ");
        assert!(paint > 25.0);
        assert!(update < 25.0);
        assert!(layout < 25.0);
        g::gtk_window_destroy(win.cast());
    }
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}
