//! Test hook for the headless UI tests (see ui_probe.h): with
//! LOOKIN_UI_PROBE=<file>, each SIGUSR2 writes an increasing number to
//! <file> once the main loop is idle at G_PRIORITY_LOW.

use std::ffi::c_char;

#[cfg(unix)]
mod unix {
    use crate::glib::Gboolean;
    use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
    use std::ptr::null_mut;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Mutex;

    type SourceFunc = unsafe extern "C" fn(*mut c_void) -> Gboolean;

    extern "C" {
        fn g_unix_signal_add(signum: c_int, handler: SourceFunc, data: *mut c_void) -> c_uint;
        fn g_idle_add_full(priority: c_int, function: SourceFunc, data: *mut c_void, notify: *mut c_void) -> c_uint;
        fn g_file_set_contents(filename: *const c_char, contents: *const c_char, length: isize, error: *mut *mut c_void) -> Gboolean;
    }

    const G_PRIORITY_LOW: c_int = 300;
    const G_SOURCE_REMOVE: Gboolean = 0;
    const G_SOURCE_CONTINUE: Gboolean = 1;

    static PROBE_PATH: Mutex<Option<CString>> = Mutex::new(None);
    static PROBE_COUNT: AtomicU32 = AtomicU32::new(0);
    static PROBE_IDLE: AtomicU32 = AtomicU32::new(0);

    unsafe extern "C" fn on_probe_idle(_data: *mut c_void) -> Gboolean {
        PROBE_IDLE.store(0, Ordering::Relaxed);
        let n = PROBE_COUNT.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        let text = format!("{n}\n");
        let path = PROBE_PATH.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(path) = path {
            g_file_set_contents(path.as_ptr(), text.as_ptr().cast(), text.len() as isize, null_mut());
        }
        G_SOURCE_REMOVE
    }

    unsafe extern "C" fn on_probe_signal(_data: *mut c_void) -> Gboolean {
        if PROBE_IDLE.load(Ordering::Relaxed) == 0 {
            PROBE_IDLE.store(g_idle_add_full(G_PRIORITY_LOW, on_probe_idle, null_mut(), null_mut()), Ordering::Relaxed);
        }
        G_SOURCE_CONTINUE
    }

    pub fn install(path: &CStr) {
        let mut slot = PROBE_PATH.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_some() {
            return;
        }
        *slot = Some(path.to_owned());
        drop(slot);
        // Not SIGUSR1: WebKit's JavaScriptCore takes it for its garbage
        // collector once a browser tab loads, and crashes on a SIGUSR1 it
        // did not send
        // SAFETY: the handler is a plain function with no data
        unsafe {
            g_unix_signal_add(libc::SIGUSR2, on_probe_signal, null_mut());
        }
    }
}

/// # Safety
/// `path` is NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn ui_probe_install_file(path: *const c_char) {
    if path.is_null() || *path == 0 {
        return;
    }
    #[cfg(unix)]
    unix::install(std::ffi::CStr::from_ptr(path));
}

#[no_mangle]
pub extern "C" fn ui_probe_install() {
    extern "C" {
        fn g_getenv(variable: *const c_char) -> *const c_char;
    }
    // SAFETY: g_getenv() gives NULL or a C string
    unsafe { ui_probe_install_file(g_getenv(c"LOOKIN_UI_PROBE".as_ptr())) }
}
