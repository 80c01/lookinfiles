//! org_time: Org-mode timestamps.

use crate::support::Suite;
use lookin::org::org_time::{
    org_timestamp_add, org_timestamp_apply_repeater, org_timestamp_field_at, org_timestamp_find, org_timestamp_format,
    org_timestamp_minutes_between, org_timestamp_parse, org_timestamp_read, Now, OrgTimestamp,
};
use std::ffi::{c_int, CStr};

pub const SUITE: Suite = Suite {
    name: "org_time",
    display: false,
    cases: &[
        ("parse_format", parse_format),
        ("find_and_fields", find_and_fields),
        ("add", add),
        ("repeater", repeater),
        ("read", read),
        ("minutes_between", minutes_between),
    ],
    ..Suite::BASE
};

// OrgTsField of org/org_time.rs
const ORG_TS_FIELD_YEAR: c_int = 0;
const ORG_TS_FIELD_MONTH: c_int = 1;
use lookin::org::org_time::ORG_TS_FIELD_DAY;
const ORG_TS_FIELD_HOUR: c_int = 3;
use lookin::org::org_time::ORG_TS_FIELD_MINUTE;
const ORG_TS_FIELD_REPEAT: c_int = 5;

/// A NUL-ended char array as text
fn chars(a: &[u8; 3]) -> &str {
    CStr::from_bytes_until_nul(a).ok().and_then(|c| c.to_str().ok()).unwrap_or("")
}

fn fixed_now() -> Now {
    Now::new(&gtk4::glib::TimeZone::utc(), 2026, 10, 29, 9, 30, 0.0).expect("a date")
    // a Thursday
}

fn parse(s: &str) -> OrgTimestamp {
    let mut ts = OrgTimestamp::default();
    assert!(org_timestamp_parse(s.as_bytes(), &mut ts));
    ts
}

/// ASSERT_FORMAT() of the C
fn assert_format(ts: &OrgTimestamp, expected: &str) {
    let got = org_timestamp_format(ts);
    assert_eq!(std::str::from_utf8(&got).ok(), Some(expected));
}

fn parse_format() {
    let mut ts = parse("<2026-10-29 Thu 10:00-11:30 +1w -2d>");
    assert!(ts.active != 0);
    assert_eq!(ts.year, 2026);
    assert_eq!(ts.month, 10);
    assert_eq!(ts.day, 29);
    assert!(ts.has_time != 0 && ts.has_end != 0);
    assert_eq!(ts.end_hour, 11);
    assert_eq!(chars(&ts.repeat_kind), "+");
    assert_eq!(ts.repeat_n, 1);
    assert_eq!(ts.repeat_unit, b'w');
    assert_eq!(chars(&ts.warn_kind), "-");
    assert_format(&ts, "<2026-10-29 Thu 10:00-11:30 +1w -2d>");

    // Wrong day name is corrected; inactive
    ts = parse("[2026-10-29 Mon]");
    assert!(ts.active == 0);
    assert_format(&ts, "[2026-10-29 Thu]");
    // No day name, .+ repeater
    ts = parse("<2026-02-28 .+2d>");
    assert_format(&ts, "<2026-02-28 Sat .+2d>");

    let mut bad = OrgTimestamp::default();
    assert!(!org_timestamp_parse(b"<2026-13-01>", &mut bad));
    assert!(!org_timestamp_parse(b"<2026-10-29]", &mut bad));
    assert!(!org_timestamp_parse(b"[[link]]", &mut bad));
}

fn find(line: &CStr, col: c_int, s: &mut c_int, e: &mut c_int, ts: &mut OrgTimestamp) -> bool {
    match org_timestamp_find(line.to_bytes(), col) {
        Some((fs, fe, fts)) => {
            (*s, *e, *ts) = (fs, fe, fts);
            true
        }
        None => false,
    }
}

fn field_at(ts: &OrgTimestamp, rel: c_int) -> c_int {
    org_timestamp_field_at(ts, rel)
}

fn find_and_fields() {
    let line = c"SCHEDULED: <2026-10-29 Thu 10:15 +1d> and [2026-01-02]";
    let (mut s, mut e) = (0, 0);
    let mut ts = OrgTimestamp::default();
    assert!(find(line, 13, &mut s, &mut e, &mut ts));
    assert_eq!(s, 11);
    assert_eq!(e, 37);
    assert_eq!(field_at(&ts, 13 - s), ORG_TS_FIELD_YEAR);
    assert_eq!(field_at(&ts, 17 - s), ORG_TS_FIELD_MONTH);
    assert_eq!(field_at(&ts, 20 - s), ORG_TS_FIELD_DAY);
    assert_eq!(field_at(&ts, 24 - s), ORG_TS_FIELD_DAY); // day name
    assert_eq!(field_at(&ts, 27 - s), ORG_TS_FIELD_HOUR);
    assert_eq!(field_at(&ts, 30 - s), ORG_TS_FIELD_MINUTE);
    assert_eq!(field_at(&ts, 34 - s), ORG_TS_FIELD_REPEAT);
    assert!(find(line, 50, &mut s, &mut e, &mut ts));
    assert_eq!(s, 42);
    assert!(!find(line, 39, &mut s, &mut e, &mut ts));
}

fn add_field(ts: &mut OrgTimestamp, field: c_int, n: c_int) {
    org_timestamp_add(ts, field, n);
}

fn add() {
    let mut ts = parse("<2026-01-31 Sat>");
    add_field(&mut ts, ORG_TS_FIELD_MONTH, 1);
    assert_format(&ts, "<2026-02-28 Sat>");
    add_field(&mut ts, ORG_TS_FIELD_DAY, 1);
    assert_format(&ts, "<2026-03-01 Sun>");
    add_field(&mut ts, ORG_TS_FIELD_YEAR, -1);
    assert_format(&ts, "<2025-03-01 Sat>");
    ts = parse("<2026-12-31 Thu 23:50-23:55>");
    add_field(&mut ts, ORG_TS_FIELD_MINUTE, 15);
    assert_format(&ts, "<2027-01-01 Fri 00:05-00:10>");
    add_field(&mut ts, ORG_TS_FIELD_HOUR, -1);
    assert_format(&ts, "<2026-12-31 Thu 23:05-23:10>");
    ts = parse("<2026-10-29 Thu +1w>");
    add_field(&mut ts, ORG_TS_FIELD_REPEAT, 2);
    assert_format(&ts, "<2026-10-29 Thu +3w>");
}

fn apply_repeater(ts: &mut OrgTimestamp, now: &Now) -> bool {
    org_timestamp_apply_repeater(ts, now)
}

fn repeater() {
    let now = fixed_now();
    let mut ts = parse("<2026-10-01 Thu +1m>");
    assert!(apply_repeater(&mut ts, &now));
    assert_format(&ts, "<2026-11-01 Sun +1m>");
    ts = parse("<2026-10-01 Thu ++1w>");
    assert!(apply_repeater(&mut ts, &now));
    assert_format(&ts, "<2026-11-05 Thu ++1w>"); // first one after today
    ts = parse("<2026-10-01 Thu 08:00 .+2d>");
    assert!(apply_repeater(&mut ts, &now));
    assert_format(&ts, "<2026-10-31 Sat 08:00 .+2d>");
    ts = parse("<2026-10-01 Thu>");
    assert!(!apply_repeater(&mut ts, &now));
}

fn check_read(input: &str, expected: Option<&str>) {
    let now = fixed_now();
    let mut ts = OrgTimestamp { active: 1, ..Default::default() };
    let ok = org_timestamp_read(Some(input.as_bytes()), &now, &mut ts);
    match expected {
        None => assert!(!ok),
        Some(expected) => {
            assert!(ok);
            assert_format(&ts, expected);
        }
    }
}

fn read() {
    check_read("", Some("<2026-10-29 Thu>"));
    check_read("+3", Some("<2026-11-01 Sun>"));
    check_read("+2w", Some("<2026-11-12 Thu>"));
    check_read("-1m", Some("<2026-09-29 Tue>"));
    check_read("now", Some("<2026-10-29 Thu 09:30>"));
    check_read("tomorrow", Some("<2026-10-30 Fri>"));
    check_read("mon", Some("<2026-11-02 Mon>"));
    check_read("thu", Some("<2026-11-05 Thu>"));
    check_read("2027-01-05", Some("<2027-01-05 Tue>"));
    check_read("12-25 18:00", Some("<2026-12-25 Fri 18:00>"));
    check_read("14:30", Some("<2026-10-29 Thu 14:30>"));
    check_read("9:00-10:30", Some("<2026-10-29 Thu 09:00-10:30>"));
    check_read("2026-02-30", None);
    check_read("whenever", None);
}

fn minutes_between() {
    let a = parse("[2026-10-29 Thu 23:30]");
    let b = parse("[2026-10-30 Fri 01:05]");
    assert_eq!(org_timestamp_minutes_between(&a, &b), 95);
}
