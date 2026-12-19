//! icon_picker: the grid of toggle buttons, the selected icon, the callback
//! on a change, the reference handed over.

use crate::support::display::no_display;
use crate::support::{CStrv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::widgets::icon_picker::{icon_picker_get_icon, icon_picker_new};
use std::cell::RefCell;
use std::ffi::{c_char, c_void, CStr};

pub const SUITE: Suite = Suite {
    name: "icon_picker",
    display: true,
    cases: &[("layout", layout), ("none_selected", none_selected), ("choose", choose), ("safe_api", safe_api)],
    ..Suite::BASE
};

const ICONS: &[&str] = &[
    "folder", "notebook", "trash", "home", "root", "canvas", "image", "note", "tip", "author", "link", "remote", "missing",
];

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

unsafe extern "C" fn on_changed(icon: *const c_char, data: *mut c_void) {
    // SAFETY: the picker passes its icon, data is the case's C string
    let (icon, data) = unsafe { (CStr::from_ptr(icon), CStr::from_ptr(data as *const c_char)) };
    CALLS.with_borrow_mut(|c| c.push_str(&format!("{}:{} ", icon.to_str().unwrap(), data.to_str().unwrap())));
}

/// A new picker, its floating reference sunk (drop it with unref())
fn picker(icons: &CStrv, selected: *const c_char, cb: bool, data: *const c_char) -> *mut GtkWidget {
    // SAFETY: icons outlives the picker (each case keeps it); the callback
    // data is a static string
    unsafe {
        let grid = icon_picker_new(icons.as_ptr(), selected, if cb { Some(on_changed) } else { None }, data as *mut c_void);
        glib::gobject_ffi::g_object_ref_sink(grid.cast());
        grid
    }
}

fn unref(w: *mut GtkWidget) {
    // SAFETY: the reference picker() took
    unsafe { glib::gobject_ffi::g_object_unref(w.cast()) };
}

fn nth_button(grid: *mut GtkWidget, n: usize) -> *mut GtkWidget {
    // SAFETY: grid is a live widget
    unsafe {
        let mut c = g::gtk_widget_get_first_child(grid);
        for _ in 0..n {
            if c.is_null() {
                break;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
        c
    }
}

fn active(grid: *mut GtkWidget, n: usize) -> bool {
    // SAFETY: the n-th child is a toggle button
    unsafe { g::gtk_toggle_button_get_active(nth_button(grid, n).cast()) != 0 }
}

fn set_active(grid: *mut GtkWidget, n: usize, on: bool) {
    // SAFETY: the n-th child is a toggle button
    unsafe { g::gtk_toggle_button_set_active(nth_button(grid, n).cast(), on.into()) };
}

fn icon(grid: *mut GtkWidget) -> *const c_char {
    // SAFETY: grid is a picker
    unsafe { icon_picker_get_icon(grid) }
}

fn is_type(w: *mut GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: w is NULL or a GObject
    !w.is_null() && unsafe { glib::gobject_ffi::g_type_check_instance_is_a(w.cast(), t) } != 0
}

fn layout() {
    if no_display() {
        return;
    }
    let icons = CStrv::new(ICONS);
    // SAFETY: as picker(), checking the floating reference first
    let grid = unsafe { icon_picker_new(icons.as_ptr(), c"trash".as_ptr(), None, std::ptr::null_mut()) };
    // SAFETY: grid is a new widget
    unsafe {
        assert!(glib::gobject_ffi::g_object_is_floating(grid.cast()) != 0);
        glib::gobject_ffi::g_object_ref_sink(grid.cast());
        assert!(is_type(grid, g::gtk_grid_get_type()));
        assert_eq!(g::gtk_grid_get_row_spacing(grid.cast()), 4);
        assert_eq!(g::gtk_grid_get_column_spacing(grid.cast()), 4);
        // Eleven a row: the 12th icon starts the second row
        let (mut col, mut row) = (0, 0);
        g::gtk_grid_query_child(grid.cast(), nth_button(grid, 11), &mut col, &mut row, std::ptr::null_mut(), std::ptr::null_mut());
        assert_eq!((col, row), (0, 1));
        g::gtk_grid_query_child(grid.cast(), nth_button(grid, 10), &mut col, &mut row, std::ptr::null_mut(), std::ptr::null_mut());
        assert_eq!((col, row), (10, 0));
        assert!(g::gtk_widget_get_next_sibling(nth_button(grid, 12)).is_null());
        assert!(is_type(g::gtk_button_get_child(nth_button(grid, 0).cast()), g::gtk_image_get_type()));
    }
    // The very string of the array
    assert_eq!(icon(grid), icons.item(2));
    assert!(active(grid, 2));
    assert!(!active(grid, 0));
    unref(grid);
}

fn none_selected() {
    if no_display() {
        return;
    }
    let icons = CStrv::new(ICONS);
    let grid = picker(&icons, c"no-such-icon".as_ptr(), false, std::ptr::null());
    assert!(icon(grid).is_null());
    unref(grid);
    let grid = picker(&icons, std::ptr::null(), false, std::ptr::null());
    assert!(icon(grid).is_null());
    unref(grid);
    let none = CStrv::new(&[]);
    let grid = picker(&none, c"folder".as_ptr(), false, std::ptr::null());
    // SAFETY: a live widget
    assert!(unsafe { g::gtk_widget_get_first_child(grid) }.is_null());
    assert!(icon(grid).is_null());
    unref(grid);
}

fn choose() {
    if no_display() {
        return;
    }
    CALLS.with_borrow_mut(String::clear);
    let icons = CStrv::new(ICONS);
    let grid = picker(&icons, c"folder".as_ptr(), true, c"d".as_ptr());
    set_active(grid, 7, true);
    assert_eq!(icon(grid), icons.item(7));
    // One group: the previous one goes off
    assert!(!active(grid, 0));
    // Turning the active one off chooses nothing, keeps the icon
    set_active(grid, 7, false);
    assert_eq!(icon(grid), icons.item(7));
    set_active(grid, 12, true);
    assert_eq!(CALLS.with_borrow(String::clone), "note:d missing:d ");
    unref(grid);
    // Without a callback
    let grid = picker(&icons, std::ptr::null(), false, std::ptr::null());
    set_active(grid, 1, true);
    assert_eq!(icon(grid), icons.item(1));
    unref(grid);
    assert_eq!(CALLS.with_borrow(String::clone), "note:d missing:d ");
}

/// The Rust API: new(), icon(), the closure on a change
fn safe_api() {
    use gtk4::prelude::*;
    if no_display() {
        return;
    }
    let names: [&'static CStr; 3] = [c"folder", c"note", c"tip"];
    let chosen = std::rc::Rc::new(RefCell::new(Vec::new()));
    let seen = chosen.clone();
    let grid = lookin::widgets::icon_picker::new(&names, Some(c"note"), Some(Box::new(move |i| seen.borrow_mut().push(i))));
    assert_eq!(lookin::widgets::icon_picker::icon(&grid), Some(c"note"));
    let third = grid.first_child().and_then(|b| b.next_sibling()).and_then(|b| b.next_sibling());
    let third = third.and_downcast::<gtk4::ToggleButton>().expect("a toggle button");
    third.set_active(true);
    assert_eq!(lookin::widgets::icon_picker::icon(&grid).map(CStr::as_ptr), Some(names[2].as_ptr()));
    assert_eq!(*chosen.borrow(), vec![c"tip"]);
    let none = lookin::widgets::icon_picker::new(&names, None, None);
    assert!(lookin::widgets::icon_picker::icon(&none).is_none());
    assert!(lookin::widgets::icon_picker::icon(&gtk4::Label::new(None)).is_none());
}
