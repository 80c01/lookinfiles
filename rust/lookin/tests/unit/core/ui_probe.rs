//! ui_probe: SIGUSR2 writes a counter once idle.

use crate::support::Suite;

pub const SUITE: Suite =
    Suite { name: "ui_probe", display: false, cases: &[("signal_counts", signal_counts)], ..Suite::BASE };

/// The number at the start of the probe file (g_ascii_strtoull), None
/// while it is not there
#[cfg(unix)]
fn read_probe(path: &std::path::Path) -> Option<u64> {
    let text = std::fs::read_to_string(path).ok()?;
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    Some(digits.parse().unwrap_or(0))
}

fn signal_counts() {
    #[cfg(unix)] // SIGUSR2 only
    {
        use lookin::core::ui_probe::ui_probe_install_file;
        let dir = crate::support::tmp_dir("ui_probe_XXXXXX");
        let path = dir.join("probe");
        ui_probe_install_file(&path, || "1 2 3 4 text\n".into());

        for n in 1..=2u64 {
            // Higher-priority work pending: the counter is written after it
            let runs = std::rc::Rc::new(std::cell::Cell::new(0i32));
            let r = runs.clone();
            glib::idle_add_local_full(glib::Priority::DEFAULT_IDLE, move || {
                r.set(r.get() + 1);
                if r.get() < 3 {
                    glib::ControlFlow::Continue
                } else {
                    glib::ControlFlow::Break
                }
            });
            // SAFETY: raise() on this process
            unsafe { libc::raise(libc::SIGUSR2) };
            let mut value;
            loop {
                value = read_probe(&path);
                if value.is_some_and(|v| v >= n) {
                    break;
                }
                crate::support::iterate(true);
            }
            assert_eq!(value, Some(n));
            assert_eq!(runs.get(), 3);
        }
        let labels = dir.join("probe.labels");
        assert_eq!(std::fs::read_to_string(&labels).unwrap(), "1 2 3 4 text\n");
        std::fs::remove_file(&labels).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }
}
