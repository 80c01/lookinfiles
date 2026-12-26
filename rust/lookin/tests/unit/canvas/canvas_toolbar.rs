//! canvas_toolbar: the tool of a key, the tools that draw and their
//! shapes; the bar (its tool buttons in their groups, the Select tool
//! checked, the tooltips), set_tool without a callback, a click calling
//! on_tool, the menu's grid check and export items.

use crate::support::display::no_display;
use crate::support::gdk_key;
use crate::support::gui::{children, click, find, has_class, is, nth, tooltip};
use crate::support::{setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{Align, Button, CheckButton, MenuButton, Separator, ToggleButton};
use lookin::canvas::canvas_doc::ShapeKind;
use lookin::canvas::canvas_page_private::*;
use lookin::canvas::canvas_toolbar::*;
use std::cell::RefCell;

pub const SUITE: Suite = Suite {
    name: "canvas_toolbar",
    display: true,
    cases: &[("keys", keys), ("bar", bar)],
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

fn push(s: String) {
    CALLS.with_borrow_mut(|c| c.push_str(&s));
}

/// Callbacks logging what they get and tag
fn cbs(tag: isize) -> CanvasToolbarCallbacks {
    CanvasToolbarCallbacks {
        on_tool: Box::new(move |tool| push(format!("tool {tool} {tag};"))),
        on_toggle_grid: Box::new(move |on| push(format!("grid {} {tag};", on as i32))),
        on_export: Box::new(move |svg| push(format!("export {} {tag};", svg as i32))),
    }
}

fn key(k: i32) -> Option<i32> {
    canvas_tool_for_key(gdk_key(k as u32))
}

fn keys() {
    if no_display() {
        return;
    }
    assert_eq!(key(gdk::GDK_KEY_v), Some(CANVAS_TOOL_SELECT));
    assert_eq!(key(gdk::GDK_KEY_R), Some(CANVAS_TOOL_RECT));
    assert_eq!(key(gdk::GDK_KEY_o), Some(CANVAS_TOOL_ELLIPSE));
    assert_eq!(key(gdk::GDK_KEY_p), Some(CANVAS_TOOL_PENCIL));
    assert_eq!(key(gdk::GDK_KEY_E), Some(CANVAS_TOOL_ERASER));
    assert_eq!(key(gdk::GDK_KEY_q), None);
    assert_eq!(key(gdk::GDK_KEY_1), None);
    assert!(!canvas_tool_draws(CANVAS_TOOL_SELECT));
    assert!(canvas_tool_draws(CANVAS_TOOL_RECT));
    assert!(canvas_tool_draws(CANVAS_TOOL_PENCIL));
    assert!(!canvas_tool_draws(CANVAS_TOOL_TEXT));
    assert!(!canvas_tool_draws(-1));
    assert_eq!(canvas_tool_shape(CANVAS_TOOL_DIAMOND), ShapeKind::Diamond);
    assert_eq!(canvas_tool_shape(CANVAS_TOOL_ARROW), ShapeKind::Arrow);
    assert_eq!(canvas_tool_shape(CANVAS_TOOL_LINE), ShapeKind::Line);
    assert_eq!(canvas_tool_shape(CANVAS_TOOL_PENCIL), ShapeKind::Freehand);
    assert_eq!(canvas_tool_shape(CANVAS_TOOL_TEXT), ShapeKind::Rect);
}

fn bar() {
    if no_display() {
        return;
    }
    CALLS.with_borrow_mut(String::clear);
    let tb = CanvasToolbar::new(cbs(7));
    let bar = tb.widget();
    assert!(has_class(bar, "canvas-island"));
    assert_eq!(bar.halign(), Align::Center);
    // The tools, then the separators of the groups and the menu
    let seps: Vec<_> = children(bar).into_iter().filter(|c| is::<Separator>(c)).collect();
    assert_eq!(seps.len(), 4);
    assert!(seps.iter().all(|c| has_class(c, "canvas-island-sep")));
    let toggle = |tool: i32| nth::<ToggleButton>(bar, tool as usize);
    let select = toggle(CANVAS_TOOL_SELECT);
    let rect = toggle(CANVAS_TOOL_RECT);
    let eraser = toggle(CANVAS_TOOL_ERASER);
    assert!(select.is_active());
    assert_eq!(tooltip(&rect).as_deref(), Some("Rectangle (R)"));
    assert_eq!(tooltip(&eraser).as_deref(), Some("Eraser (E)"));
    assert!(has_class(&rect, "canvas-tool"));
    assert!(!rect.gets_focus_on_click());
    assert_eq!(calls(), "");
    // set_tool: shown, no callback; out of range: nothing
    tb.set_tool(CANVAS_TOOL_ERASER);
    assert!(eraser.is_active());
    assert!(!select.is_active());
    tb.set_tool(CANVAS_TOOL_COUNT);
    tb.set_tool(-1);
    assert!(eraser.is_active());
    assert_eq!(calls(), "");
    // A click: on_tool
    rect.set_active(true);
    assert_eq!(calls(), "tool 1 7;");
    assert!(!eraser.is_active());
    CALLS.with_borrow_mut(String::clear);
    // The menu
    let mb: MenuButton = find(bar).unwrap();
    assert_eq!(tooltip(&mb).as_deref(), Some("Grid and Export"));
    let pop = &mb.popover().unwrap();
    let grid: CheckButton = find(pop).unwrap();
    assert!(grid.is_active());
    assert_eq!(grid.label().as_deref(), Some("Snap to Grid"));
    grid.set_active(false);
    let png: Button = nth(pop, 0);
    let svg: Button = nth(pop, 1);
    assert_eq!(png.label().as_deref(), Some("Export as PNG"));
    assert_eq!(svg.label().as_deref(), Some("Export as SVG"));
    click(&png);
    click(&svg);
    assert_eq!(calls(), "grid 0 7;export 0 7;export 1 7;");
    drop(tb);
    // Callbacks doing nothing: nothing called, nothing fails
    let tb = CanvasToolbar::new(CanvasToolbarCallbacks::default());
    nth::<ToggleButton>(tb.widget(), 3).set_active(true);
    drop(tb);
}
