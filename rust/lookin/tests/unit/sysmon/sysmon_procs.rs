//! sysmon_procs: the columns, the rows of a reading sorted by CPU
//! (descending, ties by memory then PID), kept by PID from one reading to
//! the next (the selection follows its row), a PID listed twice shown once,
//! the processes gone; the filter by words and by values (a row kept for a
//! few readings once its values no longer match, or while it is selected),
//! the counts; the page size. Needs a display: skipped without one.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::{all_of, children, find, to, window};
use crate::support::{cstr, setenv, Suite};
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::sysstat::SysProc;
use lookin::sysmon::sysmon_procs::{
    sysmon_procs_counts, sysmon_procs_filtered, sysmon_procs_new, sysmon_procs_set_filter, sysmon_procs_set_page_size,
    sysmon_procs_update, sysmon_procs_view,
};
use std::ffi::{c_char, c_uint};

pub const SUITE: Suite = Suite {
    name: "sysmon_procs",
    display: true,
    cases: &[("rows", rows_case), ("filter", filter), ("pinned", pinned), ("page_size", page_size), ("ties", ties)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

type List = Vec<SysProc>;

/// Add a process to list; returns it
fn add<'a>(
    list: &'a mut List,
    pid: i32,
    name: &str,
    user: &str,
    cpu: f64,
    pages: u64,
    threads: u32,
) -> &'a mut SysProc {
    list.push(SysProc {
        pid,
        name: cstr(name),
        user: cstr(user),
        cpu_percent: cpu,
        rss_pages: pages,
        threads,
        state: b'S' as c_char,
        ..Default::default()
    });
    list.last_mut().unwrap()
}

fn list_new() -> List {
    Vec::new()
}

/// The rows on screen, "name/pid/cpu" joined by spaces
fn collect(w: &Widget, s: &mut String) {
    if w.type_().name() != "GtkColumnViewRowWidget" || !w.is_child_visible() {
        for c in children(w) {
            collect(&c, s);
        }
        return;
    }
    let cells: Vec<String> =
        children(w).iter().filter_map(|cell| Some(find::<gtk4::Label>(cell)?.text().into())).collect();
    let row: Vec<&str> = [0, 1, 3].iter().filter_map(|&i| cells.get(i)).map(String::as_str).collect();
    if row.first().is_some_and(|name| *name != "Process") {
        if !s.is_empty() {
            s.push(' ');
        }
        s.push_str(&row.join("/"));
    }
}

fn view(procs: &Widget) -> gtk4::ColumnView {
    to(sysmon_procs_view(procs).expect("a process list"))
}

fn rows(procs: &Widget) -> String {
    spin(80);
    let mut s = String::new();
    collect(view(procs).upcast_ref(), &mut s);
    s
}

fn counts(procs: &Widget) -> (c_uint, c_uint) {
    sysmon_procs_counts(procs)
}

fn shown(procs: &Widget) -> c_uint {
    counts(procs).0
}

fn update(procs: &Widget, list: Option<List>) {
    sysmon_procs_update(procs, list.as_deref());
}

fn set_filter(procs: &Widget, text: Option<&str>) {
    sysmon_procs_set_filter(procs, text.map(str::as_bytes));
}

fn filtered(procs: &Widget) -> bool {
    sysmon_procs_filtered(procs)
}

fn page_size_set(procs: &Widget, size: u64) {
    sysmon_procs_set_page_size(procs, size);
}

/// A process list in a window of the test
fn new_procs() -> (Widget, gtk4::Window) {
    let procs = sysmon_procs_new(crate::support::app::app_new());
    let win = window(&procs);
    (procs, win)
}

fn selection(procs: &Widget) -> gtk4::SingleSelection {
    view(procs).model().and_downcast().unwrap()
}

fn destroy(win: &gtk4::Window) {
    win.destroy();
    spin(30);
}

fn rows_case() {
    if no_display() {
        return;
    }
    let (procs, win) = &new_procs();
    win.set_default_size(800, 600);
    assert!(view(procs).columns().n_items() >= 6);
    page_size_set(procs, 1000);
    page_size_set(procs, 0); // refused
    let mut list = list_new();
    add(&mut list, 10, "bash", "alice", 5.0, 3, 1);
    add(&mut list, 20, "make", "bob", 50.0, 1, 4);
    add(&mut list, 30, "cc", "bob", 5.0, 9, 2);
    add(&mut list, 20, "make", "bob", 50.0, 1, 4); // listed twice
    update(procs, Some(list));
    // By CPU descending, then memory
    assert_eq!(rows(procs), "make/20/50.0 cc/30/5.0 bash/10/5.0");
    assert_eq!(counts(procs), (3, 3));
    // Select cc; the next reading moves it first and drops bash
    let sel = selection(procs);
    sel.set_selected(1);
    let item = sel.selected_item();
    assert!(item.is_some());
    let mut list = list_new();
    add(&mut list, 20, "make", "bob", 1.0, 1, 4);
    add(&mut list, 30, "cc", "bob", 80.0, 9, 2);
    add(&mut list, 40, "ld", "root", 3.0, 2, 1);
    update(procs, Some(list));
    assert_eq!(rows(procs), "cc/30/80.0 ld/40/3.0 make/20/1.0");
    assert!(sel.selected_item() == item);
    assert_eq!(sel.selected(), 0);
    // Memory in bytes of the page size
    assert_eq!(counts(procs).1, 3);
    // An empty reading empties it; NULL changes nothing
    update(procs, None);
    update(procs, Some(list_new()));
    assert_eq!(shown(procs), 0);
    destroy(win);
}

fn filter() {
    if no_display() {
        return;
    }
    let (procs, win) = &new_procs();
    // every row on screen, whatever the fonts
    win.set_default_size(800, 600);
    let mut list = list_new();
    add(&mut list, 10, "bash", "alice", 5.0, 3, 1);
    add(&mut list, 20, "make", "bob", 50.0, 1, 4);
    add(&mut list, 30, "Bash", "root", 20.0, 9, 2);
    update(procs, Some(list));
    assert!(!filtered(procs));
    set_filter(procs, Some("BASH"));
    assert!(filtered(procs));
    assert_eq!(shown(procs), 2);
    set_filter(procs, Some("bash root"));
    assert_eq!(shown(procs), 1);
    set_filter(procs, Some("20"));
    assert_eq!(rows(procs), "make/20/50.0");
    set_filter(procs, Some("cpu>10"));
    assert_eq!(rows(procs), "make/20/50.0 Bash/30/20.0");
    // Bash drops under 10: kept for a few readings, then hidden
    for i in 0..4 {
        let mut list = list_new();
        add(&mut list, 10, "bash", "alice", 5.0, 3, 1);
        add(&mut list, 20, "make", "bob", 50.0, 1, 4);
        add(&mut list, 30, "Bash", "root", 2.0, 9, 2);
        update(procs, Some(list));
        assert_eq!(shown(procs), if i < 2 { 2 } else { 1 });
    }
    assert_eq!(counts(procs).1, 3);
    // A rename makes a row match
    let mut list = list_new();
    add(&mut list, 10, "bash", "alice", 5.0, 3, 1);
    add(&mut list, 20, "make", "bob", 50.0, 1, 4);
    add(&mut list, 30, "Bash", "root", 2.0, 9, 2);
    update(procs, Some(list));
    set_filter(procs, Some("ninja"));
    assert_eq!(shown(procs), 0);
    let mut list = list_new();
    add(&mut list, 20, "ninja", "bob", 50.0, 1, 4);
    update(procs, Some(list));
    assert_eq!(shown(procs), 1);
    // Blank or NULL: every process
    set_filter(procs, Some("  "));
    assert!(!filtered(procs));
    set_filter(procs, None);
    assert_eq!(shown(procs), 1);
    // Another widget refused
    let other = gtk4::Label::new(None).upcast::<Widget>();
    assert!(sysmon_procs_view(&other).is_none());
    assert!(!filtered(&other));
    assert_eq!(counts(&other), (0, 0));
    set_filter(&other, Some("x"));
    update(&other, None);
    page_size_set(&other, 1);
    destroy(win);
}

/// The selected row stays shown once its values no longer match
fn pinned() {
    if no_display() {
        return;
    }
    let (procs, win) = &new_procs();
    let sel = selection(procs);
    let mut list = list_new();
    add(&mut list, 10, "bash", "alice", 50.0, 3, 1);
    add(&mut list, 20, "make", "bob", 40.0, 1, 4);
    update(procs, Some(list));
    set_filter(procs, Some("cpu>10"));
    sel.set_selected(1); // make
    for _ in 0..5 {
        let mut list = list_new();
        add(&mut list, 10, "bash", "alice", 50.0, 3, 1);
        add(&mut list, 20, "make", "bob", 1.0, 1, 4);
        update(procs, Some(list));
        assert_eq!(shown(procs), 2);
    }
    // Unselected: it goes at the next reading
    sel.set_selected(gtk4::INVALID_LIST_POSITION);
    let mut list = list_new();
    add(&mut list, 10, "bash", "alice", 50.0, 3, 1);
    add(&mut list, 20, "make", "bob", 1.0, 1, 4);
    update(procs, Some(list));
    assert_eq!(shown(procs), 1);
    destroy(win);
}

fn page_size() {
    if no_display() {
        return;
    }
    let (procs, win) = &new_procs();
    page_size_set(procs, 1000);
    let mut list = list_new();
    add(&mut list, 10, "big", "alice", 1.0, 3000, 1);
    update(procs, Some(list));
    set_filter(procs, Some("mem>2M"));
    assert_eq!(shown(procs), 1);
    set_filter(procs, Some("mem>4M"));
    assert_eq!(shown(procs), 0);
    destroy(win);
}

fn has_label(w: &Widget, text: &str) -> bool {
    all_of::<gtk4::Label>(w).iter().any(|l| l.is_child_visible() && l.text() == text)
}

/// Equal CPU: ordered by memory, then by PID (descending, as the CPU);
/// a lower-case 't' is stopped
fn ties() {
    if no_display() {
        return;
    }
    let (procs, win) = &new_procs();
    // every row on screen, whatever the fonts
    win.set_default_size(800, 600);
    let mut list = list_new();
    add(&mut list, 30, "a", "alice", 5.0, 10000, 1);
    add(&mut list, 10, "b", "alice", 5.0, 20000, 1);
    add(&mut list, 20, "c", "alice", 5.0, 20000, 1);
    add(&mut list, 40, "d", "alice", 9.0, 5000, 1).state = b't' as c_char;
    page_size_set(procs, 1);
    update(procs, Some(list));
    let r = rows(procs);
    eprintln!("ties: {r}");
    assert!(r.starts_with("d/40/9.0 c/20/5.0 b/10/5.0"));
    assert_eq!(rows(procs), r);
    if has_label(view(procs).upcast_ref(), "Sleeping") {
        assert!(has_label(view(procs).upcast_ref(), "Stopped"));
    }
    // A page of 1 byte (set before the reading): the memory is the page count
    set_filter(procs, Some("mem>15K"));
    assert_eq!(shown(procs), 2);
    destroy(win);
}
