//! log_view: timestamps, levels, tail of logs.

use crate::support::preview_doc::Doc;
use crate::support::Suite;
use lookin::formats::log_view::{log_view_append, log_view_line_level, log_view_timestamp_length, LogStats};

pub const SUITE: Suite = Suite {
    name: "log_view",
    display: false,
    cases: &[("timestamps", timestamps), ("levels", levels), ("append", append), ("last_lines", last_lines)],
    ..Suite::BASE
};

// LogLevel, LOG_VIEW_MAX_LINES (src/formats/log_view.h)
const LOG_LEVEL_NONE: i32 = 0;
const LOG_LEVEL_DEBUG: i32 = 1;
const LOG_LEVEL_INFO: i32 = 2;
const LOG_LEVEL_WARNING: i32 = 3;
const LOG_LEVEL_ERROR: i32 = gtk4::glib::ffi::G_LOG_LEVEL_ERROR as i32;
const LOG_VIEW_MAX_LINES: u32 = 5000;

#[allow(non_snake_case)]
fn TS(s: &str) -> usize {
    // SAFETY: s holds len bytes
    unsafe { log_view_timestamp_length(s.as_ptr().cast(), s.len()) }
}

fn level(line: &str, start: &mut usize) -> i32 {
    let mut len = 0usize;
    // SAFETY: line holds len bytes; valid pointers
    unsafe { log_view_line_level(line.as_ptr().cast(), line.len(), start, &mut len) }
}

fn append_text(doc: &Doc, text: &[u8]) -> LogStats {
    let mut stats = LogStats { lines: 0, errors: 0, warnings: 0 };
    // SAFETY: a live document, text holds len bytes
    unsafe { log_view_append(doc.ptr(), text.as_ptr().cast(), text.len(), &mut stats) };
    stats
}

fn timestamps() {
    assert_eq!(TS("2026-10-29 10:00:00.120 INFO x"), 23);
    assert_eq!(TS("2026-10-29T10:00:02Z ERROR"), 20);
    assert_eq!(TS("2026-10-29T10:00:02+02:00 x"), 25);
    assert_eq!(TS("2026/10/29 10:00 x"), 16);
    assert_eq!(TS("Oct 29 10:00:03 host"), 15);
    assert_eq!(TS("Oct  9 10:00:03 host"), 15);
    assert_eq!(TS("[10:00:04.5] notice"), 12);
    assert_eq!(TS("[2026-10-29 10:00:00] x"), 21);
    assert_eq!(TS("1761732005 fatal"), 10);
    assert_eq!(TS("1761732005.25 x"), 13);
    assert_eq!(TS("hello 2026-10-29"), 0);
    assert_eq!(TS("12345678901 x"), 0);
    assert_eq!(TS("[unclosed 10:00"), 0);
}

fn levels() {
    let mut at = 0usize;
    assert_eq!(level("2026-10-29 10:00:00 ERROR boom", &mut at), LOG_LEVEL_ERROR);
    assert_eq!(at, 20);
    assert_eq!(level("[warn] disk", &mut at), LOG_LEVEL_WARNING);
    assert_eq!(level("x notice: y", &mut at), LOG_LEVEL_INFO);
    assert_eq!(level("I: debug: z", &mut at), LOG_LEVEL_DEBUG);
    // Ordinary words are not levels
    assert_eq!(level("an error happened", &mut at), LOG_LEVEL_NONE);
    assert_eq!(level("information", &mut at), LOG_LEVEL_NONE);
    assert_eq!(level("ERRORS=0", &mut at), LOG_LEVEL_NONE);
}

fn append() {
    let text = std::fs::read_to_string("tests/fixtures/preview/app.log").unwrap();
    let doc = Doc::new();
    let stats = append_text(&doc, text.as_bytes());
    assert_eq!(stats.lines, 9);
    assert_eq!(stats.errors, 2);
    assert_eq!(stats.warnings, 1);
    assert_eq!(doc.text(), text);
}

fn last_lines() {
    let text: String = (1..=LOG_VIEW_MAX_LINES + 10).map(|i| format!("line {i}\n")).collect();
    let doc = Doc::new();
    let stats = append_text(&doc, text.as_bytes());
    assert_eq!(stats.lines, LOG_VIEW_MAX_LINES);
    assert!(doc.text().starts_with("line 11\n"));
}
