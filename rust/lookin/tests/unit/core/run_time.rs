//! run_time: the time a cell run took.

use crate::support::{owned, Suite};
use lookin::core::run_time::run_time_format;

pub const SUITE: Suite = Suite {
    name: "run_time",
    display: false,
    cases: &[("seconds", seconds), ("minutes_and_hours", minutes_and_hours)],
    ..Suite::BASE
};

const MS: i64 = 1000;
const S: i64 = 1_000_000;

fn check(usec: i64, expected: &str) {
    // SAFETY: a g_malloc'd string handed over
    let text = unsafe { owned(run_time_format(usec)) };
    assert_eq!(text.as_deref(), Some(expected));
}

fn seconds() {
    check(0, "0.0s");
    check(-5 * S, "0.0s");
    check(99 * MS, "0.0s");
    check(450 * MS, "0.4s");
    check(12 * S + 399 * MS, "12.3s");
    check(59 * S + 999 * MS, "59.9s");
}

fn minutes_and_hours() {
    check(60 * S, "1m 00s");
    check(65 * S + 900 * MS, "1m 05s");
    check(3599 * S, "59m 59s");
    check(3600 * S, "1h 00m");
    check(2 * 3600 * S + 3 * 60 * S + 59 * S, "2h 03m");
}
