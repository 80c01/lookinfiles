//! Unit tests of markdown_table (rust/lookin/src/markup/markdown_table.rs):
//! rows split into trimmed cells (border pipes, escaped pipes, a trailing
//! pipe), a text table with box-drawing borders and its tags (inline
//! Markdown removed from the cells), a grid anchored in a text view (header
//! and body classes, alignments, markup of code, bold, italic, strike and
//! links, width in characters, a link of a cell followed when the view's
//! links are on), its frame fitted to the view's width. Needs a display:
//! skipped without one.

use crate::support::display::{no_display, window};
use crate::support::md_out::{span_tag, Out};
use crate::support::{iterate, setenv, Suite};
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use lookin::markup::markdown_link::markdown_link_attach;
use lookin::markup::markdown_table::*;
use lookin::markup::md_out::md_out_new;
use std::cell::RefCell;
use std::ffi::c_int;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "markdown_table",
    display: true,
    cases: &[("split", split), ("text", text), ("grid", grid)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn joined(cells: &[Vec<u8>]) -> String {
    cells.iter().map(|c| format!("{{{}}}", std::str::from_utf8(c).unwrap())).collect()
}

#[track_caller]
fn check_split(row: &str, expected: &str) {
    assert_eq!(joined(&markdown_table_split_row(row.as_bytes())), expected);
}

fn split() {
    check_split("| a | b |", "{a}{b}");
    check_split("  |a|b|c", "{a}{b}{c}");
    check_split("a | b", "{a}{b}");
    check_split("| x \\| y | z |  ", "{x | y}{z}");
    check_split("|  |", "{}");
    check_split("", "");
    check_split("| `c` | **b** ", "{`c`}{**b**}");
}

fn rows_of(rows: &[&[&str]]) -> Vec<Vec<Vec<u8>>> {
    rows.iter().map(|r| r.iter().map(|c| c.as_bytes().to_vec()).collect()).collect()
}

fn text() {
    let mut rs = rows_of(&[&["Name", "`Size`"], &["**big** file", "[a link](x.md)"], &["\\*x"]]);
    let mut md = Out(md_out_new());
    markdown_table_append_text(&mut md.0, &mut rs, 2);
    assert_eq!(
        md.text(),
        concat!(
            "┌──────────┬────────┐\n",
            "│ Name     │ Size   │\n",
            "├──────────┼────────┤\n",
            "│ big file │ a link │\n",
            "│ *x       │        │\n",
            "└──────────┴────────┘\n"
        )
    );
    assert_eq!(md.spans().len(), 6);
    let sp = &md.spans()[1];
    assert_eq!(span_tag(sp), "md_table_header");
    assert_eq!(sp.start, 22);
    assert_eq!(sp.end, 44);
    assert_eq!(span_tag(&md.spans()[2]), "md_table_border");
    assert_eq!(span_tag(&md.spans()[3]), "md_table");
    // The cells are now plain
    assert_eq!(rs[1][0], b"big file");
    drop(md);
    // No column: nothing
    let mut md = Out(md_out_new());
    markdown_table_append_text(&mut md.0, &mut rs, 0);
    assert_eq!(md.n_chars(), 0);
}

thread_local! {
    static FOLLOWED: RefCell<String> = const { RefCell::new(String::new()) };
}

fn on_link(_view: &gtk4::TextView, url: &[u8]) {
    let u = std::str::from_utf8(url).unwrap().to_string();
    FOLLOWED.with_borrow_mut(|f| f.push_str(&u));
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn label_of(l: &gtk4::Widget) -> String {
    l.downcast_ref::<gtk4::Label>().expect("a label").label().to_string()
}

fn grid() {
    if no_display() {
        return;
    }
    FOLLOWED.with_borrow_mut(String::clear);
    let sw = gtk4::ScrolledWindow::new();
    sw.set_size_request(400, 300);
    let view = gtk4::TextView::new();
    sw.set_child(Some(&view));
    let sw_ptr: *mut gtk4::ffi::GtkWidget = sw.upcast_ref::<gtk4::Widget>().to_glib_none().0;
    // SAFETY: a new widget without a parent
    let win: gtk4::Window = unsafe { from_glib_none(window(sw_ptr).cast::<gtk4::ffi::GtkWindow>()) };
    markdown_link_attach(&view, on_link);
    let buf = view.buffer();
    buf.set_text("before\nafter\n");
    let rs = rows_of(&[&["H1", "H2", "H3"], &["`code`", "**b** _i_", "[go](target.md)"], &["~~s~~"]]);
    let aligns: Vec<Vec<u8>> = [":--", "--:", ":-:"].iter().map(|s| s.as_bytes().to_vec()).collect();
    let mut it = buf.iter_at_line(1).expect("line 1");
    markdown_table_insert_grid(&buf, &view, &mut it, &rs, &aligns, 3);
    let anchor = buf.iter_at_offset(7).child_anchor().expect("an anchor");
    let ws = anchor.widgets();
    assert_eq!(ws.len(), 1);
    let frame = ws[0].clone().downcast::<gtk4::ScrolledWindow>().expect("a scrolled window");
    assert!(frame.has_css_class("md-table-frame"));
    let grid = frame.child().and_then(|c| c.first_child()).and_downcast::<gtk4::Grid>().expect("a grid");
    assert!(grid.has_css_class("md-table"));
    let at = |col: c_int, row: c_int| grid.child_at(col, row).expect("a cell");
    let h2 = at(1, 0);
    assert!(h2.has_css_class("md-th"));
    let h2l = h2.downcast_ref::<gtk4::Label>().unwrap();
    assert_eq!(h2l.xalign(), 1.0f32);
    assert_eq!(h2l.width_chars(), 3);
    assert_eq!(h2l.max_width_chars(), 48);
    let b = at(1, 1);
    assert_eq!(label_of(&b), "<b>b</b> <i>i</i>");
    assert!(b.has_css_class("md-td"));
    assert!(!b.has_css_class("md-td-sep"));
    let code = at(0, 1);
    assert!(label_of(&code).starts_with("<span font_family="));
    assert!(label_of(&code).ends_with(">code</span>"));
    let link = at(2, 1);
    assert!(label_of(&link).starts_with("<a href=\"target.md\"><span foreground="));
    assert_eq!(link.downcast_ref::<gtk4::Label>().unwrap().xalign(), 0.5f32);
    let s = at(0, 2);
    assert_eq!(label_of(&s), "<s>s</s>");
    assert!(s.has_css_class("md-td-sep"));
    let empty = at(2, 2);
    assert_eq!(label_of(&empty), "");
    let handled: bool = link.emit_by_name("activate-link", &[&"target.md"]);
    assert!(handled);
    assert_eq!(FOLLOWED.with_borrow(String::clone), "target.md");
    // Fitted at the next frame: at most the text's width
    let (mut w, mut h) = (-1, -1);
    let mut i = 0;
    while i < 100 && w <= 0 {
        spin(10);
        (w, h) = frame.size_request();
        i += 1;
    }
    assert!(w > 0);
    assert!(w <= 400);
    assert!(h > 0);
    win.destroy();
}
