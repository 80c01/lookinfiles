//! ui_probe: SIGUSR2 writes a counter once idle.

use crate::support::Suite;

pub const SUITE: Suite = Suite { name: "ui_probe", display: false, cases: &[("signal_counts", signal_counts)], ..Suite::BASE };

/// The number at the start of the probe file (g_ascii_strtoull), None
/// while it is not there
#[cfg(unix)]
fn read_probe(path: &std::path::Path) -> Option<u64> {
    let text = std::fs::read_to_string(path).ok()?;
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    Some(digits.parse().unwrap_or(0))
}

#[cfg(unix)]
unsafe extern "C" fn on_busy(data: glib::ffi::gpointer) -> glib::ffi::gboolean {
    // SAFETY: data is the case's counter, alive while the source runs
    let runs = unsafe { &mut *(data as *mut i32) };
    *runs += 1;
    if *runs < 3 {
        glib::ffi::G_SOURCE_CONTINUE
    } else {
        glib::ffi::G_SOURCE_REMOVE
    }
}

fn signal_counts() {
    #[cfg(unix)] // SIGUSR2 only
    {
        use lookin::core::ui_probe::ui_probe_install_file;
        let dir = crate::support::tmp_dir("ui_probe_XXXXXX");
        let path = dir.join("probe");
        let p = crate::support::cstr(path.to_str().unwrap());
        // SAFETY: a C string
        unsafe { ui_probe_install_file(p.as_ptr()) };

        for n in 1..=2u64 {
            // Higher-priority work pending: the counter is written after it
            let mut runs = 0i32;
            // SAFETY: runs outlives the source (it ends at 3 runs, before
            // the counter is written); raise() on this process
            unsafe {
                glib::ffi::g_idle_add_full(glib::ffi::G_PRIORITY_DEFAULT_IDLE, Some(on_busy), (&mut runs as *mut i32).cast(), None);
                libc::raise(libc::SIGUSR2);
            }
            let mut value;
            loop {
                value = read_probe(&path);
                if value.is_some_and(|v| v >= n) {
                    break;
                }
                crate::support::iterate(true);
            }
            assert_eq!(value, Some(n));
            // SAFETY: written by on_busy on this thread
            assert_eq!(unsafe { std::ptr::read_volatile(&runs) }, 3);
        }
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }
}
