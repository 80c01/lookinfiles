//! The time a run took (src/core/run_time.h)

use crate::glib;
use std::ffi::c_char;

/// "0.4s", "1m 05s", "2h 03m"
pub fn format(usec: i64) -> String {
    let usec = usec.max(0);
    let tenths = usec / 100_000;
    if tenths < 600 {
        return format!("{}.{}s", tenths / 10, tenths % 10);
    }
    let seconds = usec / 1_000_000;
    if seconds < 3600 {
        return format!("{}m {:02}s", seconds / 60, seconds % 60);
    }
    let minutes = seconds / 60;
    format!("{}h {:02}m", minutes / 60, minutes % 60)
}

#[no_mangle]
pub extern "C" fn run_time_format(usec: i64) -> *mut c_char {
    glib::strdup(format(usec).as_bytes())
}

#[cfg(test)]
mod tests {
    #[test]
    fn extremes() {
        assert_eq!(super::format(i64::MIN), "0.0s");
        assert_eq!(super::format(59_999_999), "59.9s");
        assert!(super::format(i64::MAX).ends_with('m'));
    }
}
