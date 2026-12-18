//! Unit tests of markdown_link (rust/lookin/src/markup/markdown_link.rs):
//! links off until attached, recorded with their ranges, read back, looked
//! up by offset, cleared; activation calling the view's handler; a table
//! label's link followed; a click on a link followed (not a double click,
//! not at the end of a selection), the hand cursor over links. Needs a
//! display: skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{iterate, setenv, Suite};
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use lookin::markup::markdown_link::*;
use std::cell::RefCell;

pub const SUITE: Suite = Suite {
    name: "markdown_link",
    display: true,
    cases: &[
        ("off_until_attached", off_until_attached),
        ("record", record),
        ("label", label),
        ("click", click),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

thread_local! {
    static FOLLOWED: RefCell<String> = const { RefCell::new(String::new()) };
}

fn followed() -> String {
    FOLLOWED.with_borrow(String::clone)
}

fn spin() {
    for _ in 0..200 {
        if !iterate(false) {
            break;
        }
    }
}

fn new_view(text: &str) -> gtk4::TextView {
    let view = gtk4::TextView::new();
    view.buffer().set_text(text);
    view
}

fn add(buf: &gtk4::TextBuffer, a: i32, b: i32, url: &str) {
    markdown_link_add(buf, &buf.iter_at_offset(a), &buf.iter_at_offset(b), url.as_bytes());
}

fn index_at(buf: &gtk4::TextBuffer, offset: i32) -> i32 {
    markdown_link_index_at(buf, &buf.iter_at_offset(offset))
}

/// URL of link i and its offsets
fn get(buf: &gtk4::TextBuffer, i: u32) -> Option<(String, i32, i32)> {
    markdown_link_get(buf, i).map(|(u, s, e)| (String::from_utf8(u).unwrap(), s.offset(), e.offset()))
}

fn attach(view: &gtk4::TextView, data: &'static str) {
    markdown_link_attach(view, move |_, url| {
        let url = std::str::from_utf8(url).unwrap();
        FOLLOWED.with_borrow_mut(|f| f.push_str(&format!("{data}:{url};")));
    });
}

fn module_controller<T: IsA<gtk4::EventController> + IsA<gtk4::glib::Object>>(view: &gtk4::TextView) -> Option<T> {
    let list = view.observe_controllers();
    (0..list.n_items()).filter_map(|i| list.item(i)).find_map(|c| {
        let primary = c.downcast_ref::<gtk4::GestureClick>().is_none_or(|g| g.button() == gtk4::gdk::BUTTON_PRIMARY);
        if primary { c.downcast::<T>().ok() } else { None }
    })
}

fn off_until_attached() {
    if no_display() {
        return;
    }
    let view = new_view("hello world");
    let buf = view.buffer();
    assert!(!markdown_link_enabled(&buf));
    add(&buf, 0, 5, "x");
    assert_eq!(markdown_link_count(&buf), 0);
    assert!(get(&buf, 0).is_none());
    assert_eq!(index_at(&buf, 1), -1);
}

fn record() {
    if no_display() {
        return;
    }
    FOLLOWED.with_borrow_mut(String::clear);
    let view = new_view("hello world, a link");
    let buf = view.buffer();
    attach(&view, "v");
    assert!(markdown_link_enabled(&buf));
    add(&buf, 0, 5, "first.md");
    add(&buf, 15, 19, "#second");
    assert_eq!(markdown_link_count(&buf), 2);
    assert_eq!(get(&buf, 1), Some(("#second".into(), 15, 19)));
    assert_eq!(get(&buf, 0), Some(("first.md".into(), 0, 5)));
    assert!(get(&buf, 2).is_none());
    assert_eq!(index_at(&buf, 0), 0);
    assert_eq!(index_at(&buf, 4), 0);
    assert_eq!(index_at(&buf, 5), -1); // end excluded
    assert_eq!(index_at(&buf, 15), 1);
    assert_eq!(index_at(&buf, 19), -1);

    markdown_link_activate(&view, b"other.md");
    markdown_link_activate(&new_view("no handler"), b"nothing");
    assert_eq!(followed(), "v:other.md;");

    markdown_link_clear(&buf);
    assert_eq!(markdown_link_count(&buf), 0);
    assert!(markdown_link_enabled(&buf));
    assert_eq!(index_at(&buf, 1), -1);
}

fn label() {
    if no_display() {
        return;
    }
    FOLLOWED.with_borrow_mut(String::clear);
    let view = new_view("x");
    attach(&view, "t");
    let label = gtk4::Label::new(None);
    label.set_markup("<a href=\"cell.md\">cell</a>");
    markdown_link_connect_label(&label, &view);
    let handled: bool = label.emit_by_name("activate-link", &[&"cell.md"]);
    assert!(handled);
    assert_eq!(followed(), "t:cell.md;");
}

fn point_of(view: &gtk4::TextView, offset: i32) -> (f64, f64) {
    let r = view.iter_location(&view.buffer().iter_at_offset(offset));
    let (wx, wy) = view.buffer_to_window_coords(gtk4::TextWindowType::Widget, r.x(), r.y());
    ((wx + 1) as f64, wy as f64 + r.height() as f64 / 2.0)
}

fn click() {
    if no_display() {
        return;
    }
    FOLLOWED.with_borrow_mut(String::clear);
    let view = new_view("plain text then a link");
    let widget: *mut gtk4::ffi::GtkWidget = view.upcast_ref::<gtk4::Widget>().to_glib_none().0;
    // SAFETY: a new view without a parent
    let win: gtk4::Window = unsafe { from_glib_none(window(widget).cast::<gtk4::ffi::GtkWindow>()) };
    let buf = view.buffer();
    attach(&view, "c");
    add(&buf, 18, 22, "target.md");
    spin();
    let click = module_controller::<gtk4::GestureClick>(&view).expect("a click gesture");
    let mot = module_controller::<gtk4::EventControllerMotion>(&view).expect("a motion controller");
    let (x, y) = point_of(&view, 19);
    let (px, py) = point_of(&view, 2);

    click.emit_by_name::<()>("released", &[&1i32, &px, &py]); // not on a link
    click.emit_by_name::<()>("released", &[&2i32, &x, &y]); // a double click
    assert_eq!(followed(), "");
    let (a, b) = (buf.iter_at_offset(0), buf.iter_at_offset(3));
    buf.select_range(&a, &b);
    click.emit_by_name::<()>("released", &[&1i32, &x, &y]); // end of a selection
    assert_eq!(followed(), "");
    buf.select_range(&a, &a);
    click.emit_by_name::<()>("released", &[&1i32, &x, &y]);
    assert_eq!(followed(), "c:target.md;");

    mot.emit_by_name::<()>("motion", &[&x, &y]);
    assert_eq!(view.cursor().and_then(|c| c.name()).as_deref(), Some("pointer"));
    mot.emit_by_name::<()>("motion", &[&px, &py]);
    assert!(view.cursor().is_none());
    win.destroy();
}
