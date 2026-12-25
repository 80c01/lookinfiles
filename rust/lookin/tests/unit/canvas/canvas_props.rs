//! canvas_props: the default style and the colour names (older ones
//! mapped); the panel hidden until a section shows; a style shown (its
//! choices checked, the nearest width, no callback) and the user's choices
//! (callback with the style); the fill row; the selection section (align
//! and distribute by the number of boxes, the lock button unlocking, group,
//! ungroup and crop shown) and its buttons' callbacks.

use crate::support::display::no_display;
use crate::support::gui::{all, all_of, click, has_class, parent, sensitive, to, tooltip, visible};
use crate::support::{setenv, Suite};
use gtk4::gio::ThemedIcon;
use gtk4::prelude::*;
use gtk4::{Align, Button, Image, ToggleButton, Widget};
use lookin::canvas::canvas_doc::ShapeFill;
use lookin::canvas::canvas_page_private::*;
use lookin::canvas::canvas_props::*;
use lookin::theme::icons::icon_image;
use std::cell::RefCell;
use std::ffi::{c_int, CStr};

pub const SUITE: Suite = Suite {
    name: "canvas_props",
    display: true,
    cases: &[("names", names), ("shape", shape), ("selection", selection)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn calls() -> String {
    CALLS.with_borrow(String::clone)
}

fn calls_clear() {
    CALLS.with_borrow_mut(String::clear);
}

fn log(s: String) {
    CALLS.with_borrow_mut(|c| c.push_str(&s));
}

/// Callbacks logging what they are called with, and tag
fn cbs(tag: isize) -> CanvasPropsCallbacks {
    CanvasPropsCallbacks {
        on_shape_style: Box::new(move |st| {
            log(format!("style {} {} {} {} {tag};", st.stroke_color, st.fill as i32, st.stroke_width, st.rough as i32))
        }),
        on_align: Box::new(move |op| log(format!("align {} {tag};", op as i32))),
        on_order: Box::new(move |w| log(format!("order {w} {tag};"))),
        on_lock: Box::new(move || log(format!("lock {tag};"))),
        on_group: Box::new(move |group| log(format!("group {} {tag};", group as i32))),
        on_crop: Box::new(move || log(format!("crop {tag};"))),
    }
}

/// The choices (toggle buttons) of the panel: 7 colours, 3 fills, 3 widths,
/// 2 styles
fn choices(panel: &Widget) -> Vec<ToggleButton> {
    let a = all_of(panel);
    assert_eq!(a.len(), 15);
    a
}

/// The action buttons: 6 align, 2 distribute, 4 layers, lock, group,
/// ungroup, crop
fn actions(panel: &Widget) -> Vec<Button> {
    let a: Vec<Button> = all(panel).into_iter().filter(|w| w.type_() == Button::static_type()).map(to).collect();
    assert_eq!(a.len(), 16);
    a
}

/// Which choices are active, as a string of 0 and 1
fn active(c: &[ToggleButton]) -> String {
    let mut s = String::new();
    for (i, b) in c.iter().enumerate() {
        s.push(if b.is_active() { '1' } else { '0' });
        if i == 6 || i == 9 || i == 12 {
            s.push(' ');
        }
    }
    s
}

fn style(color: &'static str, fill: ShapeFill, width: c_int, rough: bool) -> CanvasShapeStyle {
    CanvasShapeStyle { stroke_color: color, fill, stroke_width: width, rough }
}

fn color_name(n: Option<&str>) -> &'static str {
    canvas_props_color_name(n.unwrap_or(""))
}

fn names() {
    if no_display() {
        return;
    }
    let st = CanvasShapeStyle::default();
    assert_eq!(st.stroke_color, "fg");
    assert_eq!(st.fill, ShapeFill::None);
    assert_eq!(st.stroke_width, 2);
    assert!(st.rough);
    assert_eq!(color_name(Some("danger")), "error");
    assert_eq!(color_name(Some("muted")), "fg_subtle");
    assert_eq!(color_name(Some("icon_purple")), "icon_purple");
    assert_eq!(color_name(Some("success")), "success");
    assert_eq!(color_name(Some("purple")), "fg");
    assert_eq!(color_name(Some("")), "fg");
    assert_eq!(color_name(None), "fg");
}

fn shape() {
    if no_display() {
        return;
    }
    calls_clear();
    let props = CanvasProps::new(cbs(5));
    let panel = &props.widget();
    assert!(has_class(panel, "canvas-props"));
    assert_eq!(panel.halign(), Align::End);
    assert_eq!(panel.valign(), Align::Start);
    assert!(!visible(panel));
    let c = choices(panel);
    let swatch = c[3].child().unwrap();
    assert!(has_class(&swatch, "canvas-c-error"));
    assert_eq!(tooltip(&c[3]).as_deref(), Some("Red"));
    assert_eq!(tooltip(&c[8]).as_deref(), Some("Hatched Fill"));
    assert_eq!(tooltip(&c[12]).as_deref(), Some("Extra Bold"));
    assert_eq!(tooltip(&c[14]).as_deref(), Some("Clean"));
    assert!(!c[0].is_focusable());

    // Shown: checked as the style, no callback
    let mut st = style("danger", ShapeFill::Sketch, 3, false);
    props.show_shape(&st, true);
    assert!(visible(panel));
    assert_eq!(active(&c), "0001000 010 010 01");
    assert_eq!(calls(), "");
    // A width between two: the first nearest
    st.stroke_color = "muted";
    st.stroke_width = 0;
    st.fill = ShapeFill::Solid;
    st.rough = true;
    props.show_shape(&st, false);
    assert_eq!(active(&c), "0100000 001 100 10");
    let fill_row = &parent(parent(&c[7]));
    assert!(!visible(fill_row));
    st.stroke_color = "unknown";
    st.stroke_width = 8;
    props.show_shape(&st, true);
    assert_eq!(active(&c), "1000000 001 001 10");
    assert!(visible(fill_row));
    assert_eq!(calls(), "");

    // The user's choices: the style shown with each change
    c[2].set_active(true);
    assert_eq!(calls(), "style accent 1 8 1 5;");
    calls_clear();
    c[8].set_active(true);
    c[10].set_active(true);
    c[11].set_active(true);
    c[14].set_active(true);
    c[13].set_active(true);
    c[13].set_active(true);
    assert_eq!(
        calls(),
        concat!(
            "style accent 2 8 1 5;style accent 2 1 1 5;style accent 2 2 1 5;style accent 2 2 0 5;",
            "style accent 2 2 1 5;"
        )
    );
    assert_eq!(active(&c), "0010000 010 010 10");
    calls_clear();
    // Extra Bold: 4
    c[12].set_active(true);
    assert_eq!(calls(), "style accent 2 4 1 5;");
    calls_clear();

    // Hidden: the panel too
    props.hide_shape();
    assert!(!visible(panel));
    drop(props);
}

/// The first name of the themed icon of button
fn first_name(image: &Image) -> String {
    image.gicon().and_downcast::<ThemedIcon>().expect("a themed icon").names()[0].to_string()
}

fn icon_of(button: &Button) -> String {
    first_name(&to(button.child().unwrap()))
}

/// The first name icons.rs gives the icon called name: the C test binary
/// had no bundled icons ("<name>-symbolic"); this binary has them, so the
/// set's name comes first ("lookin-set-<name>-symbolic")
fn icon_named(name: &CStr) -> String {
    first_name(&to(icon_image(name)))
}

fn selection() {
    if no_display() {
        return;
    }
    calls_clear();
    let props = CanvasProps::new(cbs(3));
    let panel = &props.widget();
    let a = actions(panel);
    let align_box = &parent(parent(&a[0]));
    let lock = &a[12];
    assert_eq!(tooltip(&a[4]).as_deref(), Some("Align Middles"));
    assert_eq!(tooltip(&a[7]).as_deref(), Some("Distribute Vertically"));
    assert_eq!(tooltip(&a[9]).as_deref(), Some("Bring Forward (Ctrl+])"));

    let mut sel = CanvasPropsSelection {
        selected: 1,
        movable: 1,
        locked: false,
        groupable: false,
        grouped: false,
        picture: true,
    };
    props.show_selection(Some(&sel));
    assert!(visible(panel));
    assert!(!visible(align_box));
    assert!(visible(&a[15]));
    assert!(!visible(&a[13]));
    assert!(!visible(&a[14]));
    assert_eq!(tooltip(lock).as_deref(), Some("Lock (Ctrl+Shift+K)"));
    assert_eq!(icon_of(lock), icon_named(c"canvas-lock")); // "canvas-lock-symbolic" in C

    // Two boxes: align, not distribute; locked; group and ungroup
    sel =
        CanvasPropsSelection { selected: 3, movable: 2, locked: true, groupable: true, grouped: true, picture: false };
    props.show_selection(Some(&sel));
    assert!(visible(align_box));
    assert!(!sensitive(&a[6]));
    assert!(!sensitive(&a[7]));
    assert_eq!(tooltip(lock).as_deref(), Some("Unlock (Ctrl+Shift+K)"));
    assert_eq!(icon_of(lock), icon_named(c"canvas-unlock")); // "canvas-unlock-symbolic" in C
    assert!(visible(&a[13]));
    assert!(visible(&a[14]));
    assert!(!visible(&a[15]));
    sel.movable = 3;
    props.show_selection(Some(&sel));
    assert!(sensitive(&a[6]));

    // The buttons
    for b in &a {
        click(b);
    }
    assert_eq!(
        calls(),
        concat!(
            "align 0 3;align 1 3;align 2 3;align 3 3;align 4 3;align 5 3;align 6 3;align 7 3;",
            "order 2 3;order 1 3;order -1 3;order -2 3;lock 3;group 1 3;group 0 3;crop 3;"
        )
    );

    // With a shape shown, the panel stays when the selection goes
    let st = CanvasShapeStyle::default();
    props.show_shape(&st, true);
    sel.selected = 0;
    props.show_selection(Some(&sel));
    assert!(visible(panel));
    props.hide_shape();
    assert!(!visible(panel));
    sel.selected = 1;
    props.show_selection(Some(&sel));
    assert!(visible(panel));
    props.show_selection(None);
    assert!(!visible(panel));
    drop(props);

    // No callbacks: clicks do nothing
    let props = CanvasProps::new(CanvasPropsCallbacks::default());
    let panel = &props.widget();
    let a = actions(panel);
    for b in &a {
        click(b);
    }
    let c = choices(panel);
    c[4].set_active(true);
    drop(props);
}
