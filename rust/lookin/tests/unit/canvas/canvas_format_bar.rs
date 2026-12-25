//! canvas_format_bar: the bar's buttons and menus in order (tooltips,
//! items), each calling its callback with its flag, preset, list prefix or
//! indent step, the style buttons and Center Text shown pressed, callbacks
//! missing, the bar shown over a block and hidden.

use crate::support::display::{no_display, window};
use crate::support::widget_tree::{emit, has_class, is_type, sink, tooltip, unref};
use crate::support::{borrowed, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::canvas::canvas_format_bar::*;
use lookin::canvas::canvas_page_private::*;
use std::cell::RefCell;
use std::ffi::c_uint;
use std::ptr::null_mut;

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
        on_style: Box::new(move |flag| log(format!("style {flag} {tag};"))),
        on_preset: Box::new(move |preset: CanvasPreset| log(format!("preset {preset} {tag};"))),
        on_list: Box::new(move |p| log(format!("list [{p}] {tag};"))),
        on_indent: Box::new(move |step| log(format!("indent {step} {tag};"))),
        on_checkbox: Box::new(move || log(format!("checkbox {tag};"))),
        on_center: Box::new(move || log(format!("center {tag};"))),
    }
}

/// The child of w with tooltip tip (in the bar or in a menu)
fn by_tip(w: *mut GtkWidget, tip: &str) -> *mut GtkWidget {
    if tooltip(w).as_deref() == Some(tip) {
        return w;
    }
    // SAFETY: a live widget tree
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = by_tip(c, tip);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
        if is_type(w, g::gtk_menu_button_get_type()) && !g::gtk_menu_button_get_popover(w.cast()).is_null() {
            return by_tip(g::gtk_menu_button_get_popover(w.cast()).cast(), tip);
        }
    }
    null_mut()
}

fn popover_box(mb: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a live menu button with a popover
    unsafe { g::gtk_popover_get_child(g::gtk_menu_button_get_popover(mb.cast())) }
}

/// The menu item labelled label in the menu with tooltip menu
fn item(bar: *mut GtkWidget, menu: &str, label: &str) -> *mut GtkWidget {
    let mb = by_tip(bar, menu);
    assert!(!mb.is_null());
    // SAFETY: the menu's box and its children
    unsafe {
        let mut c = g::gtk_widget_get_first_child(popover_box(mb));
        while !c.is_null() {
            if is_type(c, g::gtk_button_get_type()) && borrowed(g::gtk_button_get_label(c.cast())) == Some(label) {
                return c;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn click(w: *mut GtkWidget) {
    assert!(!w.is_null());
    emit(w, "clicked");
}

fn pressed(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_state_flags(w) & g::GTK_STATE_FLAG_CHECKED != 0 }
}

fn bar_widget(bar: &CanvasFormatBar) -> *mut GtkWidget {
    sink(glib::translate::ToGlibPtr::to_glib_none(bar.widget()).0)
}

fn layout() {
    if no_display() {
        return;
    }
    // SAFETY: GTK started; the bar and its widget freed at the end
    unsafe {
        let bar = CanvasFormatBar::new(cbs(7));
        let w = bar_widget(&bar);
        assert!(is_type(w, g::gtk_box_get_type()));
        assert_eq!(g::gtk_orientable_get_orientation(w.cast()), g::GTK_ORIENTATION_HORIZONTAL);
        assert_eq!(g::gtk_box_get_spacing(w.cast()), 1);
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
        let mut c = g::gtk_widget_get_first_child(w);
        for tip in TIPS {
            assert!(!c.is_null());
            assert_eq!(tooltip(c).as_deref(), tip);
            if tip.is_none() {
                assert!(is_type(c, g::gtk_separator_get_type()));
            } else {
                assert_eq!(g::gtk_widget_get_focus_on_click(c), 0);
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
        assert!(c.is_null());
        // The menus: vertical but the colours, their items
        let mb = by_tip(w, "Text Color");
        let bx = popover_box(mb);
        assert_eq!(g::gtk_orientable_get_orientation(bx.cast()), g::GTK_ORIENTATION_HORIZONTAL);
        assert_eq!(g::gtk_menu_button_get_has_frame(mb.cast()), 0);
        assert!(has_class(mb, "canvas-fmt"));
        let mb = by_tip(w, "More Styles");
        let bx = popover_box(mb);
        assert_eq!(g::gtk_orientable_get_orientation(bx.cast()), g::GTK_ORIENTATION_VERTICAL);
        let mut n = 0;
        let mut i = g::gtk_widget_get_first_child(bx);
        while !i.is_null() {
            assert!(has_class(i, "canvas-pop-item"));
            assert_eq!(g::gtk_button_get_has_frame(i.cast()), 0);
            assert_eq!(g::gtk_label_get_xalign(g::gtk_button_get_child(i.cast()).cast()), 0.0);
            i = g::gtk_widget_get_next_sibling(i);
            n += 1;
        }
        assert_eq!(n, 6);
        // The swatch of the colour menu and of each colour
        let sw = by_tip(w, "Red Text");
        assert!(!sw.is_null());
        let dot = g::gtk_button_get_child(sw.cast());
        assert!(has_class(dot, "canvas-fmt-swatch"));
        assert!(has_class(dot, "canvas-fmt-c-error"));
        let dot = g::gtk_menu_button_get_child(by_tip(w, "Text Color").cast());
        assert!(has_class(dot, "canvas-fmt-c-accent"));
        assert!(has_class(g::gtk_button_get_child(by_tip(w, "Grey Text").cast()), "canvas-fmt-c-fg_subtle"));
        drop(bar);
        unref(w);
    }
}

fn callbacks() {
    if no_display() {
        return;
    }
    calls_clear();
    {
        let bar = CanvasFormatBar::new(cbs(7));
        let w = bar_widget(&bar);
        click(by_tip(w, "Bold (Ctrl+B)"));
        click(by_tip(w, "Italic (Ctrl+I)"));
        click(by_tip(w, "Underline (Ctrl+U)"));
        click(by_tip(w, "Strikethrough (Ctrl+Shift+S)"));
        assert_eq!(calls(), "style 1 7;style 2 7;style 4 7;style 8 7;");
        calls_clear();
        const COLORS: [(&str, c_uint); 5] = [
            ("Grey Text", CANVAS_STYLE_MUTED),
            ("Accent Text", CANVAS_STYLE_ACCENT),
            ("Red Text", CANVAS_STYLE_DANGER),
            ("Green Text", CANVAS_STYLE_SUCCESS),
            ("Yellow Text", CANVAS_STYLE_WARNING),
        ];
        for (tip, flag) in COLORS {
            click(by_tip(w, tip));
            assert_eq!(calls(), format!("style {flag} 7;"));
            calls_clear();
        }
        const MORE: [(&str, c_uint); 6] = [
            ("Highlight (Ctrl+H)", CANVAS_STYLE_HIGHLIGHT),
            ("Code (Ctrl+E)", CANVAS_STYLE_CODE),
            ("Serif Font", CANVAS_STYLE_SERIF),
            ("Monospace Font", CANVAS_STYLE_MONO),
            ("Small Size", CANVAS_STYLE_SMALL),
            ("Large Size", CANVAS_STYLE_LARGE),
        ];
        for (label, flag) in MORE {
            click(item(w, "More Styles", label));
            assert_eq!(calls(), format!("style {flag} 7;"));
            calls_clear();
        }
        const PRESETS: [(&str, CanvasPreset); 4] = [
            ("Heading 1", CANVAS_PRESET_H1),
            ("Heading 2", CANVAS_PRESET_H2),
            ("Body Text", CANVAS_PRESET_BODY),
            ("Quote", CANVAS_PRESET_QUOTE),
        ];
        for (label, preset) in PRESETS {
            click(item(w, "Paragraph Style (Ctrl+Alt+1, 2, 0, Q)", label));
            assert_eq!(calls(), format!("preset {preset} 7;"));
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
        unref(w);

        // No callbacks: nothing called, nothing broken
        calls_clear();
        let bar = CanvasFormatBar::new(CanvasFormatBarCallbacks::default());
        let w = bar_widget(&bar);
        click(by_tip(w, "Bold (Ctrl+B)"));
        click(by_tip(w, "Center Text"));
        click(by_tip(w, "Bullet List"));
        click(by_tip(w, "Task Checkbox (Ctrl+Space)"));
        click(by_tip(w, "Increase Indent"));
        click(item(w, "Paragraph Style (Ctrl+Alt+1, 2, 0, Q)", "Quote"));
        drop(bar);
        unref(w);
        let some = CanvasFormatBarCallbacks { on_center: Box::new(|| log("center 3;".to_string())),
                                              ..CanvasFormatBarCallbacks::default() };
        let bar = CanvasFormatBar::new(some);
        let w = bar_widget(&bar);
        click(by_tip(w, "Bold (Ctrl+B)"));
        click(by_tip(w, "Center Text"));
        assert_eq!(calls(), "center 3;");
        drop(bar);
        unref(w);
    }
}

fn pressed_case() {
    if no_display() {
        return;
    }
    {
        let bar = CanvasFormatBar::new(cbs(0));
        let w = bar_widget(&bar);
        let b = by_tip(w, "Bold (Ctrl+B)");
        let i = by_tip(w, "Italic (Ctrl+I)");
        let u = by_tip(w, "Underline (Ctrl+U)");
        let s = by_tip(w, "Strikethrough (Ctrl+Shift+S)");
        let red = by_tip(w, "Red Text");
        let center = by_tip(w, "Center Text");
        bar.set_styles(CANVAS_STYLE_BOLD | CANVAS_STYLE_STRIKE | CANVAS_STYLE_DANGER);
        assert!(pressed(b));
        assert!(!pressed(i));
        assert!(!pressed(u));
        assert!(pressed(s));
        assert!(!pressed(red)); // colours are not shown pressed
        assert!(!pressed(center));
        bar.set_styles(CANVAS_STYLE_ITALIC | CANVAS_STYLE_UNDERLINE);
        assert!(!pressed(b));
        assert!(pressed(i));
        assert!(pressed(u));
        assert!(!pressed(s));
        bar.set_centered(true);
        assert!(pressed(center));
        bar.set_centered(false);
        bar.set_centered(true);
        assert!(pressed(center));
        bar.set_centered(false);
        assert!(!pressed(center));
        drop(bar);
        unref(w);
    }
}

fn show() {
    if no_display() {
        return;
    }
    // SAFETY: GTK started; the window and bar freed at the end
    unsafe {
        let bar = CanvasFormatBar::new(cbs(0));
        let overlay = g::gtk_overlay_new();
        g::gtk_widget_set_size_request(overlay, 900, 400);
        let page = g::gtk_fixed_new();
        g::gtk_overlay_set_child(overlay.cast(), page);
        let block = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_widget_set_size_request(block, 120, 60);
        g::gtk_fixed_put(page.cast(), block, 100.0, 200.0);
        let w: *mut GtkWidget = glib::translate::ToGlibPtr::to_glib_none(bar.widget()).0;
        g::gtk_overlay_add_overlay(overlay.cast(), w);
        let win = window(overlay);
        assert_eq!(g::gtk_widget_get_visible(w), 0);
        bar.show_for(Some(&crate::support::raw_slots::borrow_c(block)));
        assert_ne!(g::gtk_widget_get_visible(w), 0);
        bar.show_for(None);
        assert_eq!(g::gtk_widget_get_visible(w), 0);
        g::gtk_window_destroy(win.cast());
        drop(bar);
    }
}
