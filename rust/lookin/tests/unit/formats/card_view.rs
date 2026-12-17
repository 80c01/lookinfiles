//! card_view: iCalendar, vCard, desktop entries.

use crate::support::garray::items;
use crate::support::preview_doc::Doc;
use crate::support::{cstr, owned, setenv, Suite};
use lookin::formats::card_view::{
    card_view_append_calendar, card_view_append_contacts, card_view_append_desktop, vformat_param, vformat_parse, vformat_parse_time,
    vformat_unescape,
};
use std::ffi::c_char;

pub const SUITE: Suite = Suite {
    name: "card_view",
    display: false,
    cases: &[("content_lines", content_lines), ("times", times), ("calendar", calendar), ("contacts", contacts), ("desktop", desktop)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("TZ", "UTC");
}

/// VLine of src/formats/card_view.h (its Rust fields are private)
#[repr(C)]
struct VLine {
    name: *mut c_char,
    params: *mut c_char,
    value: *mut c_char,
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(std::path::Path::new("tests/fixtures/preview").join(name)).unwrap()
}

fn param(params: *const c_char, key: &str) -> Option<String> {
    let k = cstr(key);
    // SAFETY: C strings; the result handed over
    unsafe { owned(vformat_param(params, k.as_ptr())) }
}

fn parse_time(value: &str, all_day: Option<&mut i32>) -> i64 {
    let v = cstr(value);
    // SAFETY: a C string; all_day NULL or valid
    unsafe { vformat_parse_time(v.as_ptr(), all_day.map_or(std::ptr::null_mut(), |a| a as *mut i32)) }
}

type AppendFn = unsafe extern "C" fn(*mut lookin::preview::preview_doc::PreviewDoc, *const c_char, usize) -> i32;

fn append(f: AppendFn, doc: &Doc, text: &[u8]) -> bool {
    // SAFETY: a live document, text holds len bytes
    unsafe { f(doc.ptr(), text.as_ptr().cast(), text.len()) != 0 }
}

fn content_lines() {
    let text = "BEGIN:VCARD\r\nitem1.EMAIL;TYPE=\"work,pref\":a@b\r\nNOTE:one\\, two\\n thr\r\n ee\r\nX:\r\n";
    // SAFETY: text holds len bytes; the array of VLine handed over, freed at the end
    unsafe {
        let lines = vformat_parse(text.as_ptr().cast(), text.len()) as *mut glib::ffi::GArray;
        let l: &[VLine] = items(lines);
        assert_eq!(l.len(), 4);
        let email = &l[1];
        assert_eq!(crate::support::borrowed(email.name), Some("EMAIL"));
        assert_eq!(param(email.params, "TYPE").as_deref(), Some("work,pref"));
        let note = &l[2];
        assert_eq!(owned(vformat_unescape(note.value)).as_deref(), Some("one, two\n three"));
        assert!(param(c"CHARSET=UTF-8".as_ptr(), "TYPE").is_none());
        assert_eq!(param(c"CELL;WORK".as_ptr(), "TYPE").as_deref(), Some("CELL,WORK"));
        glib::ffi::g_array_free(lines, 1);
    }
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
    let doc = Doc::new();
    assert!(append(card_view_append_calendar, &doc, &text));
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
    let empty = Doc::new();
    assert!(!append(card_view_append_calendar, &empty, &b"BEGIN:VCALENDAR\nEND:VCALENDAR\n"[..30]));
}

fn contacts() {
    let text = fixture("contacts.vcf");
    let doc = Doc::new();
    assert!(append(card_view_append_contacts, &doc, &text));
    let out = doc.text();
    // SAFETY: a live GArray
    assert_eq!(unsafe { (*doc.get().images.cast::<glib::ffi::GArray>()).len }, 1);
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
    let doc = Doc::new();
    assert!(append(card_view_append_desktop, &doc, &text));
    let out = doc.text();
    assert!(out.starts_with("Lookin\nFile Explorer — Look in your files\n"));
    assert!(out.contains("Command        lookin %F"));
    assert!(out.contains("Categories     Utility, FileManager"));
    assert!(out.contains("New Window     lookin --new-window"));
    let bad = Doc::new();
    assert!(!append(card_view_append_desktop, &bad, b"[Other]\nx=1\n"));
}
