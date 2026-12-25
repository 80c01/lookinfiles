//! card_view: iCalendar, vCard, desktop entries.

use crate::support::preview_doc::Doc;
use crate::support::{setenv, Suite};
use lookin::formats::card_view::{
    card_view_append_calendar, card_view_append_contacts, card_view_append_desktop, vformat_param, vformat_parse,
    vformat_parse_time, vformat_unescape,
};
use lookin::preview::preview_doc::DocWriter;

pub const SUITE: Suite = Suite {
    name: "card_view",
    display: false,
    cases: &[
        ("content_lines", content_lines),
        ("times", times),
        ("calendar", calendar),
        ("contacts", contacts),
        ("desktop", desktop),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("TZ", "UTC");
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(std::path::Path::new("tests/fixtures/preview").join(name)).unwrap()
}

fn param(params: &[u8], key: &str) -> Option<String> {
    vformat_param(params, key.as_bytes()).map(|v| String::from_utf8(v).unwrap())
}

/// The time, and whether it is a day (0 or 1) when it has the shape of one
fn parse_time(value: &str, all_day: Option<&mut i32>) -> i64 {
    let (t, a) = vformat_parse_time(value.as_bytes());
    if let (Some(a), Some(all_day)) = (a, all_day) {
        *all_day = a as i32;
    }
    t
}

type AppendFn = fn(&mut DocWriter, &[u8]) -> bool;

fn append(f: AppendFn, doc: &mut Doc, text: &[u8]) -> bool {
    f(&mut doc.writer(), text)
}

fn content_lines() {
    let text = "BEGIN:VCARD\r\nitem1.EMAIL;TYPE=\"work,pref\":a@b\r\nNOTE:one\\, two\\n thr\r\n ee\r\nX:\r\n";
    let l = vformat_parse(text.as_bytes());
    assert_eq!(l.len(), 4);
    let email = &l[1];
    assert_eq!(email.name, b"EMAIL");
    assert_eq!(param(&email.params, "TYPE").as_deref(), Some("work,pref"));
    let note = &l[2];
    assert_eq!(vformat_unescape(&note.value), b"one, two\n three");
    assert!(param(b"CHARSET=UTF-8", "TYPE").is_none());
    assert_eq!(param(b"CELL;WORK", "TYPE").as_deref(), Some("CELL,WORK"));
}

fn times() {
    let mut all_day = 0;
    assert_eq!(parse_time("20261029T100000Z", Some(&mut all_day)), 1793268000);
    assert!(all_day == 0);
    assert_eq!(parse_time("20261029", Some(&mut all_day)), 1793232000);
    assert!(all_day != 0);
    assert_eq!(parse_time("bad", None), -1);
    assert_eq!(parse_time("20261029X", None), -1);
}

fn calendar() {
    let text = fixture("meetings.ics");
    let mut doc = Doc::new();
    assert!(append(card_view_append_calendar, &mut doc, &text));
    let out = doc.text();
    assert!(out.starts_with("Team calendar\n2 events · 1 to-do\n"));
    // Sorted by start: the all-day event first, the to-do last
    let release = out.find("Release day");
    let sync = out.find("Weekly sync");
    let todo = out.find("Write the release notes for the next version of the application");
    assert!(release.is_some() && sync.is_some() && todo.is_some());
    assert!(release < sync && sync < todo);
    assert!(out.contains("2026-11-02 Mon (all day)"));
    assert!(out.contains("2026-11-05 Thu 09:00 – 09:30"));
    assert!(out.contains("Room 4, second floor"));
    assert!(out.contains("every week on TH, 10 times"));
    assert!(out.contains("Ada Lovelace <ada@example.org>"));
    assert!(out.contains("Agenda:\n"));
    let mut empty = Doc::new();
    assert!(!append(card_view_append_calendar, &mut empty, &b"BEGIN:VCALENDAR\nEND:VCALENDAR\n"[..30]));
}

fn contacts() {
    let text = fixture("contacts.vcf");
    let mut doc = Doc::new();
    assert!(append(card_view_append_contacts, &mut doc, &text));
    let out = doc.text();
    assert_eq!(doc.n_images(), 1);
    assert!(out.contains("Ada Lovelace\n"));
    assert!(out.contains("Analytical Engines, Research"));
    assert!(out.contains("ada@example.org (work)\n"));
    assert!(out.contains("+44 20 7946 0000 (cell)"));
    assert!(out.contains("12 St James's Square, London, SW1Y 4JH, United Kingdom"));
    // vCard 2.1 without FN: the name comes from N, bare TEL types
    assert!(out.contains("Torvalds Linus\n"));
    assert!(out.contains("+358 40 000 0000 (cell)"));
}

fn desktop() {
    let text = fixture("editor.desktop");
    let mut doc = Doc::new();
    assert!(append(card_view_append_desktop, &mut doc, &text));
    let out = doc.text();
    assert!(out.starts_with("Lookin\nFile Explorer — Look in your files\n"));
    assert!(out.contains("Command        lookin %F"));
    assert!(out.contains("Categories     Utility, FileManager"));
    assert!(out.contains("New Window     lookin --new-window"));
    let mut bad = Doc::new();
    assert!(!append(card_view_append_desktop, &mut bad, b"[Other]\nx=1\n"));
}
