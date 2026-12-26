//! Unit tests of preview_table (rust/lookin/src/preview/preview_table.rs):
//! the bar shown with a table only, a click on a header sorting by its
//! column (ascending, descending, file order), the drop-down and the
//! direction button, the filter typed, the state kept per file, Tab to the
//! filter, the place sideways kept after a change, all the
//! sheets or one, each with its own order. Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::gdk_key;
use crate::support::{iterate, setenv, wait_until, Suite};
use gtk4::gdk;
use gtk4::glib::translate::IntoGlib;
use gtk4::prelude::*;
use lookin::core::app_events::app_events_subscribe;
use lookin::core::app_events::AppEvent;
use lookin::core::app_types::App;
use lookin::preview::preview_doc::{PreviewColumn, PreviewDoc, TableSort};
use lookin::preview::preview_table::*;
use std::cell::Cell;

pub const SUITE: Suite = Suite {
    name: "preview_table",
    display: true,
    cases: &[("click", click), ("bar", bar), ("files", files), ("sideways", sideways), ("sheets", sheets)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

thread_local! {
    static STALE: Cell<i32> = const { Cell::new(0) };
}

fn on_stale(_app: App) {
    STALE.set(STALE.get() + 1);
}

struct Fixture {
    app: App,
    win: gtk4::Window,
    view: gtk4::TextView,
    bar: gtk4::Box,
    sheets: gtk4::DropDown,
    filter: gtk4::SearchEntry,
    order: gtk4::DropDown,
    direction: gtk4::Button,
}

fn spin() {
    for _ in 0..50 {
        iterate(false);
    }
}

fn setup() -> Fixture {
    STALE.set(0);
    let app: App = crate::support::app::app_new();
    app_events_subscribe(app, AppEvent::PreviewStale, Some(on_stale));
    let view = gtk4::TextView::new();
    app.preview.text_view.set(Some(&view));
    app.preview.buffer.set(Some(view.buffer().upcast_ref()));
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_vexpand(true);
    scroll.set_child(Some(&view));
    let wrap = preview_table_wrap(app, scroll.upcast_ref());
    let bar: gtk4::Box = wrap.first_child().and_downcast().expect("the bar");
    let sheets: gtk4::DropDown = bar.first_child().and_downcast().expect("the sheets");
    let filter: gtk4::SearchEntry = sheets.next_sibling().and_downcast().expect("the filter");
    let order: gtk4::DropDown = filter.next_sibling().and_downcast().expect("the columns");
    let direction: gtk4::Button = bar.last_child().and_downcast().expect("the direction");
    let win = gtk4::Window::new();
    win.set_default_size(500, 300);
    win.set_child(Some(&wrap));
    win.present();
    spin();
    Fixture { app, win, view, bar, sheets, filter, order, direction }
}

fn teardown(f: Fixture) {
    preview_table_free(f.app);
    f.win.destroy();
    spin();
}

/// "name │ qty" on the first line, then a long one
fn show(f: &Fixture, path: &str) {
    f.view.buffer().set_text(&format!("name │ qty\n{}\n", "x".repeat(400)));
    let mut doc = PreviewDoc::new();
    for (column, (start, end, name)) in [(0, 4, "name"), (7, 10, "qty")].into_iter().enumerate() {
        doc.columns.push(PreviewColumn { start, end, name: name.into(), label: None, sheet: 0, column: column as u32 });
    }
    preview_table_shown(f.app, Some(&doc), path.as_bytes());
    spin();
}

fn click_at(f: &Fixture, offset: i32) -> bool {
    let r = f.view.iter_location(&f.view.buffer().iter_at_offset(offset));
    let (x, y) = f.view.buffer_to_window_coords(gtk4::TextWindowType::Widget, r.x() + 1, r.y() + r.height() / 2);
    preview_table_click(f.app, x as f64, y as f64)
}

fn sort_of(f: &Fixture, path: &str) -> Option<(u32, bool)> {
    preview_table_state(f.app, path.as_bytes()).and_then(|v| v.sort(0)).map(|s| (s.column, s.descending))
}

fn click() {
    if no_display() {
        return;
    }
    let f = setup();
    assert!(!f.bar.is_visible());
    assert!(!click_at(&f, 0)); // no table
    show(&f, "/a.csv");
    assert!(f.bar.is_visible());
    assert!(!click_at(&f, 5)); // the separator
    assert!(!click_at(&f, 12)); // a row
    assert_eq!(STALE.get(), 0);
    assert!(click_at(&f, 8));
    assert_eq!((sort_of(&f, "/a.csv"), f.order.selected(), STALE.get()), (Some((1, false)), 2, 1));
    assert!(click_at(&f, 8));
    assert_eq!((sort_of(&f, "/a.csv"), STALE.get()), (Some((1, true)), 2));
    assert!(click_at(&f, 1));
    assert_eq!(sort_of(&f, "/a.csv"), Some((0, false)));
    click_at(&f, 1);
    click_at(&f, 1);
    // The file's order again: nothing kept
    assert!(preview_table_state(f.app, b"/a.csv").is_none());
    assert_eq!(f.order.selected(), 0);
    preview_table_shown(f.app, None, b"/a.txt");
    assert!(!f.bar.is_visible());
    teardown(f);
}

fn bar() {
    if no_display() {
        return;
    }
    let f = setup();
    let tab = gdk::Key::Tab.into_glib();
    let none = gdk::ModifierType::empty();
    assert!(!preview_table_key(f.app, gdk_key(tab), none));
    show(&f, "/a.csv");
    assert_eq!(STALE.get(), 0); // filled, not changed
    assert!(!f.direction.is_sensitive());
    f.order.set_selected(2);
    assert_eq!(sort_of(&f, "/a.csv"), Some((1, false)));
    assert!(f.direction.is_sensitive());
    f.direction.emit_clicked();
    assert_eq!(sort_of(&f, "/a.csv"), Some((1, true)));
    assert_eq!(STALE.get(), 2);
    assert!(!preview_table_key(f.app, gdk_key(tab), gdk::ModifierType::CONTROL_MASK));
    assert!(preview_table_key(f.app, gdk_key(tab), none));
    assert!(f.filter.focus_child().is_some());
    f.filter.set_text(" bob ");
    wait_until(|| STALE.get() == 3);
    let v = preview_table_state(f.app, b"/a.csv").expect("a state");
    assert_eq!((v.filter.as_str(), v.sort(0)), ("bob", Some(TableSort { column: 1, descending: true })));
    // Built again while typing: the text typed stays
    f.filter.set_text(" bob x");
    show(&f, "/a.csv");
    assert_eq!(f.filter.text(), " bob x");
    f.filter.emit_stop_search();
    assert!(f.filter.focus_child().is_none());
    teardown(f);
}

fn files() {
    if no_display() {
        return;
    }
    let f = setup();
    show(&f, "/a.csv");
    f.filter.set_text("bob");
    wait_until(|| STALE.get() == 1);
    // Another file has its own filter and order, a file seen again too
    preview_table_reset(f.app, Some(b"/b.csv"));
    assert!(!f.bar.is_visible());
    show(&f, "/b.csv");
    assert_eq!(f.filter.text(), "");
    assert!(preview_table_state(f.app, b"/b.csv").is_none());
    show(&f, "/a.csv");
    assert_eq!(f.filter.text(), "bob");
    preview_table_reset(f.app, Some(b"/a.csv"));
    assert!(f.bar.is_visible());
    // (longer than the delay of the filter: filling it asked for nothing)
    let end = std::time::Instant::now() + std::time::Duration::from_millis(400);
    while std::time::Instant::now() < end {
        iterate(false);
    }
    assert_eq!(STALE.get(), 1);
    assert_eq!(preview_table_state(f.app, b"/a.csv").map(|v| v.filter), Some("bob".to_string()));
    teardown(f);
}

fn sideways() {
    if no_display() {
        return;
    }
    let f = setup();
    show(&f, "/a.csv");
    let adj = f.view.hadjustment().expect("an adjustment");
    wait_until(|| {
        iterate(false);
        adj.upper() > adj.page_size() + 60.0
    });
    adj.set_value(50.0);
    f.order.set_selected(1);
    assert!(preview_table_changing(f.app, Some(b"/a.csv")));
    assert!(!preview_table_changing(f.app, Some(b"/b.csv")) && !preview_table_changing(f.app, None));
    adj.set_value(0.0); // as preview_sync_showing() does
    show(&f, "/a.csv");
    assert!(!preview_table_changing(f.app, Some(b"/a.csv")));
    assert_eq!(adj.value(), 50.0);
    teardown(f);
}

/// The preview of a workbook of two sheets, the second one empty
fn show_sheet(f: &Fixture, sheet: Option<u32>) {
    f.view.buffer().set_text("A\nname\nbob\n");
    let mut doc = PreviewDoc::new();
    if sheet != Some(1) {
        doc.columns.push(PreviewColumn {
            start: 0,
            end: 1,
            name: b"name".to_vec(),
            label: Some((2, 6)),
            sheet: 0,
            column: 0,
        });
    }
    doc.sheets = vec![b"One".to_vec(), b"Two".to_vec()];
    doc.sheet = sheet;
    doc.all_sheets = b"All Sheets".to_vec();
    preview_table_shown(f.app, Some(&doc), b"/a.ods");
    spin();
}

fn sheets() {
    if no_display() {
        return;
    }
    let f = setup();
    show(&f, "/a.csv");
    assert!(!f.sheets.is_visible() && f.order.is_visible());
    // All of them: a click sorts, the view stays where it is
    show_sheet(&f, None);
    assert!(f.sheets.is_visible() && !f.order.is_visible() && !f.direction.is_visible());
    assert_eq!(f.sheets.selected(), 0);
    assert!(click_at(&f, 3)); // the name, below the letter
    assert_eq!((sort_of(&f, "/a.ods"), STALE.get()), (Some((0, false)), 1));
    assert!(!preview_table_changing(f.app, Some(b"/a.ods")));
    show_sheet(&f, None);
    // One: empty, the bar stays to choose another
    f.sheets.set_selected(2);
    assert_eq!(STALE.get(), 2);
    assert!(preview_table_changing(f.app, Some(b"/a.ods")));
    assert_eq!(preview_table_state(f.app, b"/a.ods").expect("a state").sheet, Some(1));
    show_sheet(&f, Some(1));
    assert!(f.bar.is_visible() && f.order.is_visible() && !f.order.is_sensitive());
    assert_eq!((f.sheets.selected(), f.order.selected()), (2, 0));
    // The other has the order of the page of all of them
    f.sheets.set_selected(1);
    show_sheet(&f, Some(0));
    assert_eq!(f.order.selected(), 1);
    f.order.set_selected(0);
    f.sheets.set_selected(0);
    assert!(preview_table_state(f.app, b"/a.ods").is_none());
    teardown(f);
}
