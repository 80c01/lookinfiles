//! Test hook for the headless UI tests (see ui_probe.rs): with
//! LOOKIN_UI_PROBE=<file>, each SIGUSR2 writes an increasing number to
//! <file> once the main loop is idle at G_PRIORITY_LOW.

#![forbid(unsafe_code)]

use std::path::Path;

#[cfg(unix)]
mod unix {
    use gtk4::glib;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::Mutex;

    static PROBE_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
    static PROBE_COUNT: AtomicU32 = AtomicU32::new(0);
    static PROBE_IDLE: AtomicBool = AtomicBool::new(false);

    fn on_probe_idle() -> glib::ControlFlow {
        PROBE_IDLE.store(false, Ordering::Relaxed);
        let n = PROBE_COUNT.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        let text = format!("{n}\n");
        let path = PROBE_PATH.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(path) = path {
            let _ = glib::file_set_contents(path, text.as_bytes());
        }
        glib::ControlFlow::Break
    }

    fn on_probe_signal() -> glib::ControlFlow {
        if !PROBE_IDLE.load(Ordering::Relaxed) {
            glib::idle_add_full(glib::Priority::LOW, on_probe_idle);
            PROBE_IDLE.store(true, Ordering::Relaxed);
        }
        glib::ControlFlow::Continue
    }

    pub fn install(path: &Path) {
        let mut slot = PROBE_PATH.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_some() {
            return;
        }
        *slot = Some(path.to_owned());
        drop(slot);
        // Not SIGUSR1: WebKit's JavaScriptCore takes it for its garbage
        // collector once a browser tab loads, and crashes on a SIGUSR1 it
        // did not send
        glib::unix_signal_add(libc::SIGUSR2, on_probe_signal);
    }
}

/// Each SIGUSR2 writes the next number to path once idle (no-op for an
/// empty path, and after the first call)
pub fn ui_probe_install_file(path: &Path) {
    if path.as_os_str().is_empty() {
        return;
    }
    #[cfg(unix)]
    unix::install(path);
}

/// ui_probe_install_file() of $LOOKIN_UI_PROBE, when set
pub fn ui_probe_install() {
    if let Some(path) = std::env::var_os("LOOKIN_UI_PROBE") {
        ui_probe_install_file(Path::new(&path));
    }
}
