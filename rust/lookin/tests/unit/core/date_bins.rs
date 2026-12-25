//! date_bins: the unit chosen for a span, the groups of days, months and
//! years, their bounds and labels.

use crate::support::Suite;
use lookin::core::date_bins::DateUnit;
use lookin::core::date_bins::{
    date_bins_day_of, date_bins_day_span, date_bins_days, date_bins_key, date_bins_label, date_bins_name,
    date_bins_next, date_bins_span, date_bins_unit,
};

pub const SUITE: Suite = Suite {
    name: "date_bins",
    display: false,
    cases: &[("day_of", day_of), ("span", span), ("unit", unit), ("next", next), ("days", days), ("labels", labels)],
    ..Suite::BASE
};

fn day_of() {
    let t = glib::DateTime::from_local(2025, 3, 14, 15, 9, 26.0).unwrap().to_unix();
    assert_eq!(date_bins_day_of(t), 20250314);
    let (day, start, end) = date_bins_day_span(t);
    assert_eq!(day, 20250314);
    assert!(start <= t);
    assert!(end > t);
    assert_eq!(date_bins_day_of(start), 20250314);
    assert_eq!(date_bins_day_of(end - 1), 20250314);
    assert_eq!(date_bins_day_of(end), 20250315);
}

fn span() {
    assert_eq!(date_bins_span(20250101, 20250101, DateUnit::Day), 1);
    assert_eq!(date_bins_span(20250228, 20250301, DateUnit::Day), 2);
    assert_eq!(date_bins_span(20241231, 20250101, DateUnit::Day), 2);
    assert_eq!(date_bins_span(202411, 202502, DateUnit::Month), 4);
    assert_eq!(date_bins_span(2000, 2025, DateUnit::Year), 26);
    assert_eq!(date_bins_span(2025, 2000, DateUnit::Year), 0);
}

fn unit() {
    assert_eq!(date_bins_unit(20251101, 20251119, 31), DateUnit::Day);
    assert_eq!(date_bins_unit(20251001, 20251119, 31), DateUnit::Month);
    assert_eq!(date_bins_unit(20240101, 20251119, 24), DateUnit::Month);
    assert_eq!(date_bins_unit(20231101, 20251119, 24), DateUnit::Year);
    assert_eq!(date_bins_unit(19700101, 20251119, 24), DateUnit::Year);
}

fn next() {
    assert_eq!(date_bins_next(20250228, DateUnit::Day), 20250301);
    assert_eq!(date_bins_next(20240228, DateUnit::Day), 20240229);
    assert_eq!(date_bins_next(20251231, DateUnit::Day), 20260101);
    assert_eq!(date_bins_next(202511, DateUnit::Month), 202512);
    assert_eq!(date_bins_next(202512, DateUnit::Month), 202601);
    assert_eq!(date_bins_next(2025, DateUnit::Year), 2026);
    assert_eq!(date_bins_key(20251119, DateUnit::Month), 202511);
    assert_eq!(date_bins_key(20251119, DateUnit::Year), 2025);
}

fn bounds(key: i32, unit: DateUnit) -> (i32, i32) {
    date_bins_days(key, unit)
}

fn days() {
    assert_eq!(bounds(20251119, DateUnit::Day), (20251119, 20251119));
    assert_eq!(bounds(202402, DateUnit::Month), (20240201, 20240229));
    assert_eq!(bounds(202504, DateUnit::Month).1, 20250430);
    assert_eq!(bounds(2025, DateUnit::Year), (20250101, 20251231));
}

fn labels() {
    assert_eq!(date_bins_label(20251104, DateUnit::Day), "11-04");
    assert_eq!(date_bins_name(20251104, DateUnit::Day), "2025-11-04");
    assert_eq!(date_bins_label(202503, DateUnit::Month), "2025-03");
    assert_eq!(date_bins_label(2025, DateUnit::Year), "2025");
}
