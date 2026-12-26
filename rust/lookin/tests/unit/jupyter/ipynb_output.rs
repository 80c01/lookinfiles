//! ipynb_output: the widgets of a notebook's outputs: text and errors (made
//! valid UTF-8), images (their height capped, bytes that are not one), a
//! formula, HTML without a table (rich text without its trailing blank
//! lines) and with tables (the grid's cells, their classes, a long cell
//! cut, the places left empty filled, a caption, the rows not shown),
//! Markdown, the wheel over a frame going to the outer scrolled window.
//! Needs a display.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::{children, controllers, first, has_class, is, label_text, last, next, to, tooltip};
use crate::support::{setenv, Suite};
use glib::Bytes;
use gtk4::gdk::{MemoryFormat, MemoryTexture};
use gtk4::prelude::*;
use gtk4::{
    Align, ContentFit, EventControllerScroll, EventControllerScrollFlags, Grid, Label, Orientation, Picture,
    PolicyType, PropagationPhase, ScrolledWindow, TextView, Viewport, Widget, Window,
};
use lookin::jupyter::ipynb_output::{ipynb_output_new, IpynbOutput};

pub const SUITE: Suite = Suite {
    name: "ipynb_output",
    display: true,
    init: Some(init),
    cases: &[("text", text), ("image_math", image_math), ("rich", rich), ("table", table), ("wheel", wheel)],
    ..Suite::BASE
};

// IpynbOutputKind of jupyter/ipynb_doc.rs
use lookin::jupyter::ipynb_doc::{
    IPYNB_OUTPUT_ERROR, IPYNB_OUTPUT_HTML, IPYNB_OUTPUT_IMAGE, IPYNB_OUTPUT_MARKDOWN, IPYNB_OUTPUT_MATH,
    IPYNB_OUTPUT_TEXT,
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn window_box() -> (Window, ScrolledWindow, gtk4::Box) {
    let win = Window::new();
    win.set_default_size(400, 200);
    let outer = ScrolledWindow::new();
    let bx = gtk4::Box::new(Orientation::Vertical, 0);
    outer.set_child(Some(&bx));
    win.set_child(Some(&outer));
    win.present();
    (win, outer, bx)
}

/// The widget of an output of kind, with text or an image, not packed
fn output(bx: &gtk4::Box, kind: i32, text: Option<&[u8]>, image: Option<Bytes>) -> Widget {
    let o = IpynbOutput { kind, result: false, text: text.map(<[u8]>::to_vec), image, mime: None };
    ipynb_output_new(&o, bx.upcast_ref(), None)
}

fn make(bx: &gtk4::Box, kind: i32, text: &str) -> Widget {
    let w = output(bx, kind, Some(text.as_bytes()), None);
    bx.append(&w);
    w
}

fn view_in(frame: &Widget) -> TextView {
    to(to::<ScrolledWindow>(frame.clone()).child().unwrap())
}

fn view_text(frame: &Widget) -> String {
    let b = view_in(frame).buffer();
    b.text(&b.start_iter(), &b.end_iter(), false).into()
}

fn text() {
    if no_display() {
        return;
    }
    let (win, _outer, bx) = window_box();
    let l: Label = to(make(&bx, IPYNB_OUTPUT_TEXT, "a\nb"));
    assert_eq!(l.text(), "a\nb");
    assert!(has_class(&l, "ipynb-output"));
    assert!(!has_class(&l, "ipynb-error"));
    assert!(l.is_selectable());
    assert!(l.wraps());
    assert_eq!(l.wrap_mode(), gtk4::pango::WrapMode::WordChar);
    assert!(!l.is_focusable());
    assert_eq!(l.xalign(), 0.0);
    // "bad \xff": not UTF-8
    let l = output(&bx, IPYNB_OUTPUT_ERROR, Some(b"bad \xff"), None);
    bx.append(&l);
    assert!(has_class(&l, "ipynb-error"));
    assert!(label_text(&l).starts_with("bad "));
    win.destroy();
}

fn png(w: i32, h: i32) -> Bytes {
    let pixels = Bytes::from_owned(vec![0u8; (w * h * 4) as usize]);
    MemoryTexture::new(w, h, MemoryFormat::R8g8b8a8, &pixels, (w * 4) as usize).save_to_png_bytes()
}

fn image_of(bx: &gtk4::Box, image: Bytes) -> Widget {
    output(bx, IPYNB_OUTPUT_IMAGE, None, Some(image))
}

fn image_math() {
    if no_display() {
        return;
    }
    let (win, _outer, bx) = window_box();
    let p: Picture = to(image_of(&bx, png(10, 30)));
    assert_eq!(p.size_request().1, 30);
    assert_eq!(p.content_fit(), ContentFit::ScaleDown);
    assert!(p.can_shrink());
    assert_eq!(p.halign(), Align::Start);
    assert_eq!(image_of(&bx, png(4, 900)).size_request().1, 480);
    let p = image_of(&bx, Bytes::from_static(b"nope"));
    assert_eq!(label_text(&p), "(image not shown)");
    let p: Picture = to(make(&bx, IPYNB_OUTPUT_MATH, "x^2"));
    assert_eq!(tooltip(&p).as_deref(), Some("x^2"));
    let h = p.size_request().1;
    assert_eq!(h, p.paintable().unwrap().intrinsic_height());
    assert!(h > 0);
    win.destroy();
}

fn rich() {
    if no_display() {
        return;
    }
    let (win, _outer, bx) = window_box();
    let f = make(&bx, IPYNB_OUTPUT_HTML, "<p>Hello <b>world</b></p>\n\n<p>Two</p>\n\n\n");
    assert_eq!(to::<ScrolledWindow>(f.clone()).policy(), (PolicyType::External, PolicyType::Never));
    let text = view_text(&f);
    assert!(text.starts_with("Hello world"), "{text}");
    assert!(text.ends_with("Two"), "{text}");
    let view = view_in(&f);
    assert!(has_class(&view, "ipynb-rich-output"));
    assert!(!view.is_editable());
    assert!(!view.is_focusable());
    let f = make(&bx, IPYNB_OUTPUT_MARKDOWN, "# Title\n\nsome *text*\n\n");
    assert!(view_text(&f).ends_with("some text"));
    win.destroy();
}

/// The label at col, row of grid
#[track_caller]
fn at(grid: &Grid, col: i32, row: i32) -> Label {
    to(grid.child_at(col, row).expect("a label"))
}

fn table() {
    if no_display() {
        return;
    }
    let (win, _outer, bx) = window_box();
    let mut html = String::from(
        "<p>before</p><table><caption>Cap</caption><thead><tr><th></th><th>a</th><th>b</th></tr></thead><tbody>",
    );
    html += "<tr><th>0</th><td>x</td></tr>";
    html += "<tr><th>1</th><td>this cell is far longer than sixty characters, so the grid cuts it</td><td>z</td></tr>";
    for i in 2..205 {
        html += &format!("<tr><th>{i}</th><td>1</td><td>2</td></tr>");
    }
    html += "</tbody></table>";
    let shown = make(&bx, IPYNB_OUTPUT_HTML, &html);
    assert!(is::<gtk4::Box>(&shown));
    assert_eq!(children(&shown).len(), 2);
    assert_eq!(view_text(&first(&shown)), "before");
    let tbox = last(&shown);
    let caption = first(&tbox);
    assert_eq!(label_text(&caption), "Cap");
    assert!(has_class(&caption, "ipynb-table-note"));
    let frame: ScrolledWindow = to(next(&caption));
    assert_eq!(frame.policy().0, PolicyType::Automatic);
    assert!(frame.propagates_natural_width());
    let inner = frame.child().unwrap();
    let grid: Grid = to(inner.downcast_ref::<Viewport>().and_then(|v| v.child()).unwrap_or(inner));
    let grid = &grid;
    assert!(has_class(grid, "ipynb-table"));
    // The head row
    let a = at(grid, 1, 0);
    assert_eq!(a.text(), "a");
    assert!(has_class(&a, "ipynb-th"));
    assert!(has_class(&a, "ipynb-thead-end"));
    assert!(!at(grid, 0, 0).is_selectable());
    assert_eq!(a.xalign(), 1.0);
    // Body rows: striped from the second, the place left in row 1 filled
    assert!(!has_class(at(grid, 1, 1), "ipynb-row-alt"));
    assert!(!has_class(at(grid, 1, 1), "ipynb-th"));
    assert!(has_class(at(grid, 0, 1), "ipynb-th"));
    assert_eq!(at(grid, 2, 1).text(), "");
    assert!(has_class(at(grid, 1, 2), "ipynb-row-alt"));
    let cut = at(grid, 1, 2);
    assert_eq!(cut.text().chars().count(), 60);
    assert!(cut.text().ends_with('…'));
    assert_eq!(tooltip(&cut).as_deref(), Some("this cell is far longer than sixty characters, so the grid cuts it"));
    // 200 rows shown, the rest said
    assert_eq!(label_text(last(&tbox)), "… (5 more rows not shown)");
    win.destroy();
}

fn wheel() {
    if no_display() {
        return;
    }
    let (win, outer, bx) = window_box();
    for _ in 0..20 {
        make(&bx, IPYNB_OUTPUT_TEXT, "line\nline\nline");
    }
    let f = make(&bx, IPYNB_OUTPUT_MARKDOWN, "text");
    for _ in 0..20 {
        make(&bx, IPYNB_OUTPUT_TEXT, "line\nline\nline");
    }
    spin(500);
    // Its own: vertical only, in the capture phase (not the scrolled window's)
    let mut wheels = controllers::<EventControllerScroll>(&f);
    wheels.retain(|c| {
        c.propagation_phase() == PropagationPhase::Capture && c.flags() == EventControllerScrollFlags::VERTICAL
    });
    let wheel = wheels.pop().expect("the wheel");
    let adj = outer.vadjustment();
    assert_eq!(adj.value(), 0.0);
    assert!(wheel.emit_by_name::<bool>("scroll", &[&0.0f64, &2.0f64]));
    assert!(adj.value() > 0.0);
    assert!(!wheel.emit_by_name::<bool>("scroll", &[&0.0f64, &0.0f64]));
    win.destroy();
}
