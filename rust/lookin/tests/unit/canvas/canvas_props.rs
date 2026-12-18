//! canvas_props: the default style and the colour names (older ones
//! mapped); the panel hidden until a section shows; a style shown (its
//! choices checked, the nearest width, no callback) and the user's choices
//! (callback with the style); the fill row; the selection section (align
//! and distribute by the number of boxes, the lock button unlocking, group,
//! ungroup and crop shown) and its buttons' callbacks.

use crate::support::display::no_display;
use crate::support::widget_tree::{emit, has_class, sink, tooltip, unref};
use crate::support::{borrowed, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::canvas::canvas_page_private::*;
use lookin::canvas::canvas_props::*;
use lookin::theme::icons::icon_image_new;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{null, null_mut};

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

unsafe extern "C" fn on_shape_style(st: *const CanvasShapeStyle, d: *mut c_void) {
    // SAFETY: the module passes its style
    let st = unsafe { &*st };
    // SAFETY: a static role name
    let color = unsafe { CStr::from_ptr(st.stroke_color) }.to_str().unwrap();
    log(format!("style {color} {} {} {} {};", st.fill, st.stroke_width, st.rough, d as isize));
}

unsafe extern "C" fn on_align(op: c_int, d: *mut c_void) {
    log(format!("align {op} {};", d as isize));
}

unsafe extern "C" fn on_order(w: c_int, d: *mut c_void) {
    log(format!("order {w} {};", d as isize));
}

unsafe extern "C" fn on_lock(d: *mut c_void) {
    log(format!("lock {};", d as isize));
}

unsafe extern "C" fn on_group(group: i32, d: *mut c_void) {
    log(format!("group {group} {};", d as isize));
}

unsafe extern "C" fn on_crop(d: *mut c_void) {
    log(format!("crop {};", d as isize));
}

const CBS: CanvasPropsCallbacks = CanvasPropsCallbacks {
    on_shape_style: Some(on_shape_style),
    on_align: Some(on_align),
    on_order: Some(on_order),
    on_lock: Some(on_lock),
    on_group: Some(on_group),
    on_crop: Some(on_crop),
};

fn collect(w: *mut GtkWidget, ty: glib::ffi::GType, exact: bool, out: &mut Vec<*mut GtkWidget>) {
    // SAFETY: a live widget tree
    unsafe {
        let m = if exact {
            (*(*w.cast::<glib::gobject_ffi::GTypeInstance>()).g_class).g_type == ty
        } else {
            glib::gobject_ffi::g_type_check_instance_is_a(w.cast(), ty) != 0
        };
        if m {
            out.push(w);
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            collect(c, ty, exact, out);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

/// The choices (toggle buttons) of the panel: 7 colours, 3 fills, 3 widths,
/// 2 styles
fn choices(panel: *mut GtkWidget) -> Vec<*mut GtkWidget> {
    let mut a = Vec::new();
    // SAFETY: a type getter
    collect(panel, unsafe { g::gtk_toggle_button_get_type() }, false, &mut a);
    assert_eq!(a.len(), 15);
    a
}

/// The action buttons: 6 align, 2 distribute, 4 layers, lock, group,
/// ungroup, crop
fn actions(panel: *mut GtkWidget) -> Vec<*mut GtkWidget> {
    let mut a = Vec::new();
    // SAFETY: a type getter
    collect(panel, unsafe { g::gtk_button_get_type() }, true, &mut a);
    assert_eq!(a.len(), 16);
    a
}

/// Which choices are active, as a string of 0 and 1
fn active(c: &[*mut GtkWidget]) -> String {
    let mut s = String::new();
    for (i, &b) in c.iter().enumerate() {
        // SAFETY: a live toggle button
        s.push(if unsafe { g::gtk_toggle_button_get_active(b.cast()) } != 0 { '1' } else { '0' });
        if i == 6 || i == 9 || i == 12 {
            s.push(' ');
        }
    }
    s
}

fn click(a: &[*mut GtkWidget], i: usize) {
    emit(a[i], "clicked");
}

fn set_active(b: *mut GtkWidget) {
    // SAFETY: a live toggle button
    unsafe { g::gtk_toggle_button_set_active(b.cast(), 1) };
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn sensitive(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_sensitive(w) != 0 }
}

fn parent(w: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_parent(w) }
}

fn style(color: &'static CStr, fill: c_int, width: c_int, rough: bool) -> CanvasShapeStyle {
    CanvasShapeStyle { stroke_color: color.as_ptr(), fill, stroke_width: width, rough: rough.into() }
}

fn color_name(n: Option<&CStr>) -> &'static str {
    // SAFETY: NULL or a C string; the result is static
    unsafe { borrowed(canvas_props_color_name(n.map_or(null(), |n| n.as_ptr()))) }.unwrap()
}

fn names() {
    if no_display() {
        return;
    }
    let mut st = style(c"x", CANVAS_FILL_SOLID, 9, false);
    // SAFETY: a writable style
    unsafe { canvas_props_default_style(&mut st) };
    // SAFETY: a static role name
    assert_eq!(unsafe { borrowed(st.stroke_color) }, Some("fg"));
    assert_eq!(st.fill, CANVAS_FILL_NONE);
    assert_eq!(st.stroke_width, 2);
    assert_ne!(st.rough, 0);
    assert_eq!(color_name(Some(c"danger")), "error");
    assert_eq!(color_name(Some(c"muted")), "fg_subtle");
    assert_eq!(color_name(Some(c"icon_purple")), "icon_purple");
    assert_eq!(color_name(Some(c"success")), "success");
    assert_eq!(color_name(Some(c"purple")), "fg");
    assert_eq!(color_name(Some(c"")), "fg");
    assert_eq!(color_name(None), "fg");
}

fn shape() {
    if no_display() {
        return;
    }
    calls_clear();
    // SAFETY: GTK started; the panel and props freed at the end
    unsafe {
        let props = canvas_props_new(&CBS, 5 as *mut c_void);
        let panel: *mut GtkWidget = sink(canvas_props_get_widget(props).cast());
        assert!(has_class(panel, "canvas-props"));
        assert_eq!(g::gtk_widget_get_halign(panel), g::GTK_ALIGN_END);
        assert_eq!(g::gtk_widget_get_valign(panel), g::GTK_ALIGN_START);
        assert!(!visible(panel));
        let c = choices(panel);
        let swatch = g::gtk_button_get_child(c[3].cast());
        assert!(has_class(swatch, "canvas-c-error"));
        assert_eq!(tooltip(c[3]).as_deref(), Some("Red"));
        assert_eq!(tooltip(c[8]).as_deref(), Some("Hatched Fill"));
        assert_eq!(tooltip(c[12]).as_deref(), Some("Extra Bold"));
        assert_eq!(tooltip(c[14]).as_deref(), Some("Clean"));
        assert_eq!(g::gtk_widget_get_focusable(c[0]), 0);

        // Shown: checked as the style, no callback
        let mut st = style(c"danger", CANVAS_FILL_SKETCH, 3, false);
        canvas_props_show_shape(props, &st, 1);
        assert!(visible(panel));
        assert_eq!(active(&c), "0001000 010 010 01");
        assert_eq!(calls(), "");
        // A width between two: the first nearest
        st.stroke_color = c"muted".as_ptr();
        st.stroke_width = 0;
        st.fill = CANVAS_FILL_SOLID;
        st.rough = 1;
        canvas_props_show_shape(props, &st, 0);
        assert_eq!(active(&c), "0100000 001 100 10");
        let fill_row = parent(parent(c[7]));
        assert!(!visible(fill_row));
        st.stroke_color = c"unknown".as_ptr();
        st.stroke_width = 8;
        canvas_props_show_shape(props, &st, 1);
        assert_eq!(active(&c), "1000000 001 001 10");
        assert!(visible(fill_row));
        assert_eq!(calls(), "");
        canvas_props_show_shape(props, null(), 1);
        canvas_props_show_shape(null_mut(), &st, 1);

        // The user's choices: the style shown with each change
        set_active(c[2]);
        assert_eq!(calls(), "style accent 1 8 1 5;");
        calls_clear();
        set_active(c[8]);
        set_active(c[10]);
        set_active(c[11]);
        set_active(c[14]);
        set_active(c[13]);
        set_active(c[13]);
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
        set_active(c[12]);
        assert_eq!(calls(), "style accent 2 4 1 5;");
        calls_clear();

        // Hidden: the panel too
        canvas_props_hide_shape(props);
        assert!(!visible(panel));
        canvas_props_hide_shape(null_mut());
        unref(panel);
        canvas_props_free(props);
    }
}

/// The first name of the themed icon of button
fn first_name(image: *mut GtkWidget) -> String {
    // SAFETY: an image showing a themed icon
    unsafe {
        let icon = g::gtk_image_get_gicon(image.cast());
        assert_ne!(glib::gobject_ffi::g_type_check_instance_is_a(icon.cast(), gtk4::gio::ffi::g_themed_icon_get_type()), 0);
        let names: *const *const c_char = gtk4::gio::ffi::g_themed_icon_get_names(icon.cast()).cast();
        borrowed(*names).unwrap().to_string()
    }
}

fn icon_of(button: *mut GtkWidget) -> String {
    // SAFETY: a button holding an image
    first_name(unsafe { g::gtk_button_get_child(button.cast()) })
}

/// The first name icons.rs gives the icon called name: the C test binary
/// had no bundled icons ("<name>-symbolic"); this binary has them, so the
/// set's name comes first ("lookin-set-<name>-symbolic")
fn icon_named(name: &CStr) -> String {
    // SAFETY: a floating image, sunk and dropped here
    unsafe {
        let image: *mut GtkWidget = glib::gobject_ffi::g_object_ref_sink(icon_image_new(name.as_ptr()).cast()).cast();
        let n = first_name(image);
        glib::gobject_ffi::g_object_unref(image.cast());
        n
    }
}

fn selection() {
    if no_display() {
        return;
    }
    calls_clear();
    // SAFETY: GTK started; the panels and props freed at the end
    unsafe {
        let props = canvas_props_new(&CBS, 3 as *mut c_void);
        let panel: *mut GtkWidget = sink(canvas_props_get_widget(props).cast());
        let a = actions(panel);
        let align_box = parent(parent(a[0]));
        let lock = a[12];
        assert_eq!(tooltip(a[4]).as_deref(), Some("Align Middles"));
        assert_eq!(tooltip(a[7]).as_deref(), Some("Distribute Vertically"));
        assert_eq!(tooltip(a[9]).as_deref(), Some("Bring Forward (Ctrl+])"));

        let mut sel = CanvasPropsSelection { selected: 1, movable: 1, locked: 0, groupable: 0, grouped: 0, picture: 1 };
        canvas_props_show_selection(props, &sel);
        assert!(visible(panel));
        assert!(!visible(align_box));
        assert!(visible(a[15]));
        assert!(!visible(a[13]));
        assert!(!visible(a[14]));
        assert_eq!(tooltip(lock).as_deref(), Some("Lock (Ctrl+Shift+K)"));
        assert_eq!(icon_of(lock), icon_named(c"canvas-lock")); // "canvas-lock-symbolic" in C

        // Two boxes: align, not distribute; locked; group and ungroup
        sel = CanvasPropsSelection { selected: 3, movable: 2, locked: 1, groupable: 1, grouped: 1, picture: 0 };
        canvas_props_show_selection(props, &sel);
        assert!(visible(align_box));
        assert!(!sensitive(a[6]));
        assert!(!sensitive(a[7]));
        assert_eq!(tooltip(lock).as_deref(), Some("Unlock (Ctrl+Shift+K)"));
        assert_eq!(icon_of(lock), icon_named(c"canvas-unlock")); // "canvas-unlock-symbolic" in C
        assert!(visible(a[13]));
        assert!(visible(a[14]));
        assert!(!visible(a[15]));
        sel.movable = 3;
        canvas_props_show_selection(props, &sel);
        assert!(sensitive(a[6]));

        // The buttons
        for i in 0..a.len() {
            click(&a, i);
        }
        assert_eq!(
            calls(),
            concat!(
                "align 0 3;align 1 3;align 2 3;align 3 3;align 4 3;align 5 3;align 6 3;align 7 3;",
                "order 2 3;order 1 3;order -1 3;order -2 3;lock 3;group 1 3;group 0 3;crop 3;"
            )
        );

        // With a shape shown, the panel stays when the selection goes
        let mut st = style(c"x", 0, 0, false);
        canvas_props_default_style(&mut st);
        canvas_props_show_shape(props, &st, 1);
        sel.selected = 0;
        canvas_props_show_selection(props, &sel);
        assert!(visible(panel));
        canvas_props_hide_shape(props);
        assert!(!visible(panel));
        sel.selected = 1;
        canvas_props_show_selection(props, &sel);
        assert!(visible(panel));
        canvas_props_show_selection(props, null());
        assert!(!visible(panel));
        canvas_props_show_selection(null_mut(), &sel);
        assert!(canvas_props_get_widget(null_mut()).is_null());
        unref(panel);
        canvas_props_free(props);

        // No callbacks: clicks do nothing
        let props = canvas_props_new(null(), null_mut());
        let panel: *mut GtkWidget = sink(canvas_props_get_widget(props).cast());
        let a = actions(panel);
        for i in 0..a.len() {
            click(&a, i);
        }
        let c = choices(panel);
        set_active(c[4]);
        unref(panel);
        canvas_props_free(props);
    }
}
