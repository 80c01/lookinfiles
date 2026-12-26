//! canvas_format_bar: the bar's buttons and menus in order (tooltips,
//! items), each calling its callback with its flag, preset, list prefix or
//! indent step, the style buttons and Center Text shown pressed, callbacks
//! missing, the bar shown over a block and hidden.

use crate::support::display::no_display;
use crate::support::gui::{all, children, click, has_class, is, to, tooltip, visible, window};
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use gtk4::{Button, Fixed, Label, MenuButton, Orientation, Overlay, Separator, StateFlags, Widget};
use lookin::canvas::canvas_format_bar::*;
use lookin::canvas::canvas_page_private::*;
use lookin::canvas::canvas_text::TextPreset;
use std::cell::RefCell;

pub const SUITE: Suite = Suite {
    name: "canvas_format_bar",
    display: true,
    cases: &[("layout", layout), ("callbacks", callbacks), ("pressed", pressed_case), ("show", show)],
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

/// Callbacks logging what they get and tag
fn cbs(tag: isize) -> CanvasFormatBarCallbacks {
    CanvasFormatBarCallbacks {
        on_style: Box::new(move |flag| log(format!("style {} {tag};", flag.bits()))),
        on_preset: Box::new(move |preset| log(format!("preset {preset:?} {tag};"))),
        on_list: Box::new(move |p| log(format!("list [{p}] {tag};"))),
        on_indent: Box::new(move |step| log(format!("indent {step} {tag};"))),
        on_checkbox: Box::new(move || log(format!("checkbox {tag};"))),
        on_center: Box::new(move || log(format!("center {tag};"))),
    }
}

/// The child of w with tooltip tip (in the bar or in a menu)
#[track_caller]
fn by_tip(w: &Widget, tip: &str) -> Widget {
    find_tip(w, tip).unwrap_or_else(|| panic!("no {tip}"))
}

fn find_tip(w: &Widget, tip: &str) -> Option<Widget> {
    let menus = all(w).into_iter().filter_map(|w| w.downcast::<MenuButton>().ok()?.popover());
    all(w).into_iter().chain(menus.flat_map(all)).find(|w| tooltip(w).as_deref() == Some(tip))
}

fn popover_box(menu: &MenuButton) -> gtk4::Box {
    to(menu.popover().and_then(|p| p.child()).expect("a popover"))
}

/// The menu item labelled label in the menu with tooltip menu
#[track_caller]
fn item(bar: &Widget, menu: &str, label: &str) -> Button {
    let items = children(popover_box(&to(by_tip(bar, menu))));
    let mut buttons = items.into_iter().filter_map(|w| w.downcast::<Button>().ok());
    buttons.find(|b| b.label().as_deref() == Some(label)).expect("a menu item")
}

fn pressed(w: &Widget) -> bool {
    w.state_flags().contains(StateFlags::CHECKED)
}

fn layout() {
    if no_display() {
        return;
    }
    let bar = CanvasFormatBar::new(cbs(7));
    let w = bar.widget();
    let bx: gtk4::Box = to(w);
    assert_eq!(bx.orientation(), Orientation::Horizontal);
    assert_eq!(bx.spacing(), 1);
    // In order: Paragraph Style, |, B, I, U, S, colours, more, |, center, |,
    // bullet, numbered, checkbox, indent less, indent more
    const TIPS: [Option<&str>; 16] = [
        Some("Paragraph Style (Ctrl+Alt+1, 2, 0, Q)"),
        None,
        Some("Bold (Ctrl+B)"),
        Some("Italic (Ctrl+I)"),
        Some("Underline (Ctrl+U)"),
        Some("Strikethrough (Ctrl+Shift+S)"),
        Some("Text Color"),
        Some("More Styles"),
        None,
        Some("Center Text"),
        None,
        Some("Bullet List"),
        Some("Numbered List"),
        Some("Task Checkbox (Ctrl+Space)"),
        Some("Decrease Indent"),
        Some("Increase Indent"),
    ];
    let parts = children(w);
    assert_eq!(parts.len(), TIPS.len());
    for (c, tip) in parts.iter().zip(TIPS) {
        assert_eq!(tooltip(c).as_deref(), tip);
        assert!(if tip.is_none() { is::<Separator>(c) } else { !c.gets_focus_on_click() });
    }
    // The menus: vertical but the colours, their items
    let colors: MenuButton = to(by_tip(w, "Text Color"));
    assert_eq!(popover_box(&colors).orientation(), Orientation::Horizontal);
    assert!(!colors.has_frame());
    assert!(has_class(&colors, "canvas-fmt"));
    let more = popover_box(&to(by_tip(w, "More Styles")));
    assert_eq!(more.orientation(), Orientation::Vertical);
    let items = children(&more);
    assert_eq!(items.len(), 6);
    for i in items {
        assert!(has_class(&i, "canvas-pop-item"));
        let i: Button = to(i);
        assert!(!i.has_frame());
        assert_eq!(to::<Label>(i.child().unwrap()).xalign(), 0.0);
    }
    // The swatch of the colour menu and of each colour
    let dot = |tip| to::<Button>(by_tip(w, tip)).child().unwrap();
    assert!(has_class(dot("Red Text"), "canvas-fmt-swatch"));
    assert!(has_class(dot("Red Text"), "canvas-fmt-c-error"));
    assert!(has_class(colors.child().unwrap(), "canvas-fmt-c-accent"));
    assert!(has_class(dot("Grey Text"), "canvas-fmt-c-fg_subtle"));
    drop(bar);
}

fn callbacks() {
    if no_display() {
        return;
    }
    calls_clear();
    let bar = CanvasFormatBar::new(cbs(7));
    let w = bar.widget();
    click(by_tip(w, "Bold (Ctrl+B)"));
    click(by_tip(w, "Italic (Ctrl+I)"));
    click(by_tip(w, "Underline (Ctrl+U)"));
    click(by_tip(w, "Strikethrough (Ctrl+Shift+S)"));
    assert_eq!(calls(), "style 1 7;style 2 7;style 4 7;style 8 7;");
    calls_clear();
    const COLORS: [(&str, CanvasStyles); 5] = [
        ("Grey Text", CanvasStyles::MUTED),
        ("Accent Text", CanvasStyles::ACCENT),
        ("Red Text", CanvasStyles::DANGER),
        ("Green Text", CanvasStyles::SUCCESS),
        ("Yellow Text", CanvasStyles::WARNING),
    ];
    for (tip, flag) in COLORS {
        click(by_tip(w, tip));
        assert_eq!(calls(), format!("style {} 7;", flag.bits()));
        calls_clear();
    }
    const MORE: [(&str, CanvasStyles); 6] = [
        ("Highlight (Ctrl+H)", CanvasStyles::HIGHLIGHT),
        ("Code (Ctrl+E)", CanvasStyles::CODE),
        ("Serif Font", CanvasStyles::SERIF),
        ("Monospace Font", CanvasStyles::MONO),
        ("Small Size", CanvasStyles::SMALL),
        ("Large Size", CanvasStyles::LARGE),
    ];
    for (label, flag) in MORE {
        click(item(w, "More Styles", label));
        assert_eq!(calls(), format!("style {} 7;", flag.bits()));
        calls_clear();
    }
    const PRESETS: [(&str, TextPreset); 4] = [
        ("Heading 1", TextPreset::H1),
        ("Heading 2", TextPreset::H2),
        ("Body Text", TextPreset::Body),
        ("Quote", TextPreset::Quote),
    ];
    for (label, preset) in PRESETS {
        click(item(w, "Paragraph Style (Ctrl+Alt+1, 2, 0, Q)", label));
        assert_eq!(calls(), format!("preset {preset:?} 7;"));
        calls_clear();
    }
    click(by_tip(w, "Center Text"));
    click(by_tip(w, "Bullet List"));
    click(by_tip(w, "Numbered List"));
    click(by_tip(w, "Task Checkbox (Ctrl+Space)"));
    click(by_tip(w, "Decrease Indent"));
    click(by_tip(w, "Increase Indent"));
    assert_eq!(calls(), "center 7;list [- ] 7;list [1. ] 7;checkbox 7;indent -1 7;indent 1 7;");
    drop(bar);

    // No callbacks: nothing called, nothing broken
    calls_clear();
    let bar = CanvasFormatBar::new(CanvasFormatBarCallbacks::default());
    let w = bar.widget();
    click(by_tip(w, "Bold (Ctrl+B)"));
    click(by_tip(w, "Center Text"));
    click(by_tip(w, "Bullet List"));
    click(by_tip(w, "Task Checkbox (Ctrl+Space)"));
    click(by_tip(w, "Increase Indent"));
    click(item(w, "Paragraph Style (Ctrl+Alt+1, 2, 0, Q)", "Quote"));
    drop(bar);
    let some = CanvasFormatBarCallbacks {
        on_center: Box::new(|| log("center 3;".to_string())),
        ..CanvasFormatBarCallbacks::default()
    };
    let bar = CanvasFormatBar::new(some);
    let w = bar.widget();
    click(by_tip(w, "Bold (Ctrl+B)"));
    click(by_tip(w, "Center Text"));
    assert_eq!(calls(), "center 3;");
    drop(bar);
}

fn pressed_case() {
    if no_display() {
        return;
    }
    let bar = CanvasFormatBar::new(cbs(0));
    let w = bar.widget();
    let b = by_tip(w, "Bold (Ctrl+B)");
    let i = by_tip(w, "Italic (Ctrl+I)");
    let u = by_tip(w, "Underline (Ctrl+U)");
    let s = by_tip(w, "Strikethrough (Ctrl+Shift+S)");
    let red = by_tip(w, "Red Text");
    let center = by_tip(w, "Center Text");
    bar.set_styles(CanvasStyles::BOLD | CanvasStyles::STRIKE | CanvasStyles::DANGER);
    assert!(pressed(&b));
    assert!(!pressed(&i));
    assert!(!pressed(&u));
    assert!(pressed(&s));
    assert!(!pressed(&red)); // colours are not shown pressed
    assert!(!pressed(&center));
    bar.set_styles(CanvasStyles::ITALIC | CanvasStyles::UNDERLINE);
    assert!(!pressed(&b));
    assert!(pressed(&i));
    assert!(pressed(&u));
    assert!(!pressed(&s));
    bar.set_centered(true);
    assert!(pressed(&center));
    bar.set_centered(false);
    bar.set_centered(true);
    assert!(pressed(&center));
    bar.set_centered(false);
    assert!(!pressed(&center));
    drop(bar);
}

fn show() {
    if no_display() {
        return;
    }
    let bar = CanvasFormatBar::new(cbs(0));
    let overlay = Overlay::new();
    overlay.set_size_request(900, 400);
    let page = Fixed::new();
    overlay.set_child(Some(&page));
    let block = gtk4::Box::new(Orientation::Vertical, 0);
    block.set_size_request(120, 60);
    page.put(&block, 100.0, 200.0);
    let w = bar.widget();
    overlay.add_overlay(w);
    let win = window(&overlay);
    assert!(!visible(w));
    bar.show_for(Some(block.upcast_ref()));
    assert!(visible(w));
    bar.show_for(None);
    assert!(!visible(w));
    win.destroy();
    drop(bar);
}
