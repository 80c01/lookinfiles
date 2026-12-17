//! canvas_toolbar: the tool of a key, the tools that draw and their
//! shapes; the bar (its tool buttons in their groups, the Select tool
//! checked, the tooltips), set_tool without a callback, a click calling
//! on_tool, the menu's grid check and export items.

use crate::support::display::no_display;
use crate::support::widget_tree::{children, emit, find, has_class, is_type, sink, tooltip, unref};
use crate::support::{borrowed, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use lookin::canvas::canvas_page_private::*;
use lookin::canvas::canvas_toolbar::*;
use std::cell::RefCell;
use std::ffi::{c_int, c_void};
use std::ptr::{null, null_mut};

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

unsafe extern "C" fn on_tool(tool: c_int, data: *mut c_void) {
    push(format!("tool {} {};", tool, data as isize));
}

unsafe extern "C" fn on_grid(on: c_int, data: *mut c_void) {
    push(format!("grid {} {};", on, data as isize));
}

unsafe extern "C" fn on_export(svg: c_int, data: *mut c_void) {
    push(format!("export {} {};", svg, data as isize));
}

fn key(k: i32) -> c_int {
    canvas_tool_for_key(k as u32)
}

fn keys() {
    if no_display() {
        return;
    }
    assert_eq!(key(gdk::GDK_KEY_v), CANVAS_TOOL_SELECT);
    assert_eq!(key(gdk::GDK_KEY_R), CANVAS_TOOL_RECT);
    assert_eq!(key(gdk::GDK_KEY_o), CANVAS_TOOL_ELLIPSE);
    assert_eq!(key(gdk::GDK_KEY_p), CANVAS_TOOL_PENCIL);
    assert_eq!(key(gdk::GDK_KEY_E), CANVAS_TOOL_ERASER);
    assert_eq!(key(gdk::GDK_KEY_q), -1);
    assert_eq!(key(gdk::GDK_KEY_1), -1);
    assert_eq!(canvas_tool_draws(CANVAS_TOOL_SELECT), 0);
    assert_ne!(canvas_tool_draws(CANVAS_TOOL_RECT), 0);
    assert_ne!(canvas_tool_draws(CANVAS_TOOL_PENCIL), 0);
    assert_eq!(canvas_tool_draws(CANVAS_TOOL_TEXT), 0);
    assert_eq!(canvas_tool_draws(-1), 0);
    assert_eq!(canvas_tool_shape(CANVAS_TOOL_DIAMOND), CANVAS_SHAPE_DIAMOND);
    assert_eq!(canvas_tool_shape(CANVAS_TOOL_ARROW), CANVAS_SHAPE_ARROW);
    assert_eq!(canvas_tool_shape(CANVAS_TOOL_LINE), CANVAS_SHAPE_LINE);
    assert_eq!(canvas_tool_shape(CANVAS_TOOL_PENCIL), CANVAS_SHAPE_FREEHAND);
    assert_eq!(canvas_tool_shape(CANVAS_TOOL_TEXT), CANVAS_SHAPE_RECT);
}

fn toggle_active(w: *mut GtkWidget) -> bool {
    // SAFETY: a toggle button
    unsafe { g::gtk_toggle_button_get_active(w.cast()) != 0 }
}

fn bar() {
    if no_display() {
        return;
    }
    CALLS.with_borrow_mut(String::clear);
    let cbs = CanvasToolbarCallbacks { on_tool: Some(on_tool), on_toggle_grid: Some(on_grid), on_export: Some(on_export) };
    // SAFETY: GTK started; the toolbar and its widgets live until freed below
    unsafe {
        let tb = canvas_toolbar_new(&cbs, 7 as *mut c_void);
        let bar: *mut GtkWidget = canvas_toolbar_get_widget(tb).cast();
        assert!(has_class(bar, "canvas-island"));
        assert_eq!(g::gtk_widget_get_halign(bar), g::GTK_ALIGN_CENTER);
        // The tools, then the separators of the groups and the menu
        let mut seps = 0;
        for c in children(bar) {
            if is_type(c, g::gtk_separator_get_type()) {
                seps += 1;
                assert!(has_class(c, "canvas-island-sep"));
            }
        }
        assert_eq!(seps, 4);
        let toggle = g::gtk_toggle_button_get_type();
        let select = find(bar, toggle, CANVAS_TOOL_SELECT);
        let rect = find(bar, toggle, CANVAS_TOOL_RECT);
        let eraser = find(bar, toggle, CANVAS_TOOL_ERASER);
        assert!(toggle_active(select));
        assert_eq!(tooltip(rect).as_deref(), Some("Rectangle (R)"));
        assert_eq!(tooltip(eraser).as_deref(), Some("Eraser (E)"));
        assert!(has_class(rect, "canvas-tool"));
        assert_eq!(g::gtk_widget_get_focus_on_click(rect), 0);
        assert_eq!(calls(), "");
        // set_tool: shown, no callback; out of range: nothing
        canvas_toolbar_set_tool(tb, CANVAS_TOOL_ERASER);
        assert!(toggle_active(eraser));
        assert!(!toggle_active(select));
        canvas_toolbar_set_tool(tb, CANVAS_TOOL_COUNT);
        canvas_toolbar_set_tool(tb, -1);
        assert!(toggle_active(eraser));
        assert_eq!(calls(), "");
        // A click: on_tool
        g::gtk_toggle_button_set_active(rect.cast(), 1);
        assert_eq!(calls(), "tool 1 7;");
        assert!(!toggle_active(eraser));
        CALLS.with_borrow_mut(String::clear);
        // The menu
        let mb = find(bar, g::gtk_menu_button_get_type(), 0);
        assert_eq!(tooltip(mb).as_deref(), Some("Grid and Export"));
        let pop: *mut GtkWidget = g::gtk_menu_button_get_popover(mb.cast()).cast();
        let grid = find(pop, g::gtk_check_button_get_type(), 0);
        assert!(g::gtk_check_button_get_active(grid.cast()) != 0);
        assert_eq!(borrowed(g::gtk_check_button_get_label(grid.cast())), Some("Snap to Grid"));
        g::gtk_check_button_set_active(grid.cast(), 0);
        let png = find(pop, g::gtk_button_get_type(), 0);
        let svg = find(pop, g::gtk_button_get_type(), 1);
        assert_eq!(borrowed(g::gtk_button_get_label(png.cast())), Some("Export as PNG"));
        assert_eq!(borrowed(g::gtk_button_get_label(svg.cast())), Some("Export as SVG"));
        emit(png, "clicked");
        emit(svg, "clicked");
        assert_eq!(calls(), "grid 0 7;export 0 7;export 1 7;");
        sink(bar);
        unref(bar);
        canvas_toolbar_free(tb);
        // No callbacks: nothing called, nothing fails
        let tb = canvas_toolbar_new(null(), null_mut());
        g::gtk_toggle_button_set_active(find(canvas_toolbar_get_widget(tb).cast(), toggle, 3).cast(), 1);
        sink(canvas_toolbar_get_widget(tb));
        unref(canvas_toolbar_get_widget(tb));
        canvas_toolbar_free(tb);
        assert!(canvas_toolbar_get_widget(null_mut()).is_null());
    }
}
