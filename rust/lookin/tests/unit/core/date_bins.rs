//! date_bins: the unit chosen for a span, the groups of days, months and
//! years, their bounds and labels.

use crate::support::{owned, Suite};
use lookin::core::date_bins::{
    date_bins_day_of, date_bins_day_span, date_bins_days, date_bins_key, date_bins_label, date_bins_name, date_bins_next, date_bins_span,
    date_bins_unit,
};

pub const SUITE: Suite = Suite {
    name: "date_bins",
    display: false,
    cases: &[("day_of", day_of), ("span", span), ("unit", unit), ("next", next), ("days", days), ("labels", labels)],
    ..Suite::BASE
};

// DateBinUnit (src/core/date_bins.h)
const DATE_BIN_DAY: i32 = 0;
const DATE_BIN_MONTH: i32 = 1;
const DATE_BIN_YEAR: i32 = 2;

fn day_of() {
    let t = glib::DateTime::from_local(2025, 3, 14, 15, 9, 26.0).unwrap().to_unix();
    assert_eq!(date_bins_day_of(t), 20250314);
    let (mut start, mut end) = (0i64, 0i64);
    // SAFETY: valid pointers
    assert_eq!(unsafe { date_bins_day_span(t, &mut start, &mut end) }, 20250314);
    assert!(start <= t);
    assert!(end > t);
    assert_eq!(date_bins_day_of(start), 20250314);
    assert_eq!(date_bins_day_of(end - 1), 20250314);
    assert_eq!(date_bins_day_of(end), 20250315);
}

fn span() {
    assert_eq!(date_bins_span(20250101, 20250101, DATE_BIN_DAY), 1);
    assert_eq!(date_bins_span(20250228, 20250301, DATE_BIN_DAY), 2);
    assert_eq!(date_bins_span(20241231, 20250101, DATE_BIN_DAY), 2);
    assert_eq!(date_bins_span(202411, 202502, DATE_BIN_MONTH), 4);
    assert_eq!(date_bins_span(2000, 2025, DATE_BIN_YEAR), 26);
    assert_eq!(date_bins_span(2025, 2000, DATE_BIN_YEAR), 0);
}

fn unit() {
    assert_eq!(date_bins_unit(20251101, 20251119, 31), DATE_BIN_DAY);
    assert_eq!(date_bins_unit(20251001, 20251119, 31), DATE_BIN_MONTH);
    assert_eq!(date_bins_unit(20240101, 20251119, 24), DATE_BIN_MONTH);
    assert_eq!(date_bins_unit(20231101, 20251119, 24), DATE_BIN_YEAR);
    assert_eq!(date_bins_unit(19700101, 20251119, 24), DATE_BIN_YEAR);
}

fn next() {
    assert_eq!(date_bins_next(20250228, DATE_BIN_DAY), 20250301);
    assert_eq!(date_bins_next(20240228, DATE_BIN_DAY), 20240229);
    assert_eq!(date_bins_next(20251231, DATE_BIN_DAY), 20260101);
    assert_eq!(date_bins_next(202511, DATE_BIN_MONTH), 202512);
    assert_eq!(date_bins_next(202512, DATE_BIN_MONTH), 202601);
    assert_eq!(date_bins_next(2025, DATE_BIN_YEAR), 2026);
    assert_eq!(date_bins_key(20251119, DATE_BIN_MONTH), 202511);
    assert_eq!(date_bins_key(20251119, DATE_BIN_YEAR), 2025);
}

fn bounds(key: i32, unit: i32) -> (i32, i32) {
    let (mut f, mut l) = (0, 0);
    // SAFETY: valid pointers
    unsafe { date_bins_days(key, unit, &mut f, &mut l) };
    (f, l)
}

fn days() {
    assert_eq!(bounds(20251119, DATE_BIN_DAY), (20251119, 20251119));
    assert_eq!(bounds(202402, DATE_BIN_MONTH), (20240201, 20240229));
    assert_eq!(bounds(202504, DATE_BIN_MONTH).1, 20250430);
    assert_eq!(bounds(2025, DATE_BIN_YEAR), (20250101, 20251231));
}

fn labels() {
    // SAFETY: strings handed over
    unsafe {
        assert_eq!(owned(date_bins_label(20251104, DATE_BIN_DAY)).as_deref(), Some("11-04"));
        assert_eq!(owned(date_bins_name(20251104, DATE_BIN_DAY)).as_deref(), Some("2025-11-04"));
        assert_eq!(owned(date_bins_label(202503, DATE_BIN_MONTH)).as_deref(), Some("2025-03"));
        assert_eq!(owned(date_bins_label(2025, DATE_BIN_YEAR)).as_deref(), Some("2025"));
    }
}
