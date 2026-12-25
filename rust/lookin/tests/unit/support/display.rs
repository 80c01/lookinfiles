//! For the suites of widget modules (`display: true`): GTK started once,
//! the case skipped without a display.

use std::cell::Cell;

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

/// Pixels of a surface not fully transparent
pub fn painted(s: &mut gtk4::cairo::ImageSurface) -> usize {
    let (w, h, stride) = (s.width() as usize, s.height() as usize, s.stride() as usize);
    let data = s.data().expect("surface data");
    (0..h)
        .flat_map(|y| (0..w).map(move |x| y * stride + x * 4))
        .filter(|&o| u32::from_ne_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]) >> 24 != 0)
        .count()
}
