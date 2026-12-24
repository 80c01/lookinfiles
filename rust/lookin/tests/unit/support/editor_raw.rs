//! The editor's notebooks as the suites drive them: raw widgets (NULL: none)
//! over the safe functions of editor_notebooks.

use gtk4::ffi::{GtkNotebook, GtkWidget};
use gtk4::glib::ffi::GPtrArray;
use gtk4::glib::translate::IntoGlibPtr;
use gtk4::prelude::*;
use gtk4::{Notebook, Widget};
use lookin::core::app_types::{App, Tab};
use lookin::editor::editor_defs::{widget_of, EditorMoveDirection};
use lookin::editor::editor_notebooks as nbs;
use lookin::widgets::pane_geometry::{PANE_ZONE_BOTTOM, PANE_ZONE_RIGHT};
use std::ffi::{c_char, c_int, CStr};
use std::ptr::null_mut;

/// The widget of a raw pointer, a floating one left floating (sunk here, it
/// would go with the value)
///
/// # Safety
/// NULL or a live widget.
pub unsafe fn wid(p: *mut GtkWidget) -> Option<Widget> {
    widget_of(p)
}

/// The notebook of a raw pointer, None for another widget
///
/// # Safety
/// NULL or a live widget.
pub unsafe fn nbk(p: *mut GtkNotebook) -> Option<Notebook> {
    // SAFETY: the caller's
    unsafe { wid(p.cast()) }.and_downcast()
}

/// The raw pointer of a widget someone else holds
pub fn raw_of(w: Option<impl IsA<Widget>>) -> *mut GtkWidget {
    w.map_or(null_mut(), |w| w.upcast_ref::<Widget>().as_ptr())
}

/// The bytes of a C string
///
/// # Safety
/// NULL or a C string.
pub unsafe fn bytes(p: *const c_char) -> Option<Vec<u8>> {
    // SAFETY: the caller's
    unsafe { lookin::glib::cstr(p) }.map(<[u8]>::to_vec)
}

fn string(b: Option<Vec<u8>>) -> Option<String> {
    b.map(|b| String::from_utf8(b).expect("UTF-8"))
}

/// Every notebook of the panel, in an array the caller frees
pub fn editor_get_all_notebooks(app: App) -> *mut GPtrArray {
    // SAFETY: a new array of pointers
    unsafe {
        let array = gtk4::glib::ffi::g_ptr_array_new();
        for nb in nbs::panel_notebooks(app) {
            gtk4::glib::ffi::g_ptr_array_add(array, nb.as_ptr().cast());
        }
        array
    }
}

/// A new notebook, a floating reference
pub fn editor_notebook_new(app: App) -> *mut GtkWidget {
    let nb: *mut GtkWidget = nbs::new_notebook(app).upcast::<Widget>().into_glib_ptr();
    // SAFETY: the reference given over
    unsafe { gtk4::glib::gobject_ffi::g_object_force_floating(nb.cast()) };
    nb
}

/// # Safety
/// `page` NULL or a widget, as below.
pub unsafe fn editor_page_set_movable(page: *mut GtkWidget) {
    if let Some(page) = unsafe { wid(page) } {
        nbs::page_set_movable(&page);
    }
}

/// # Safety
/// As above; `path` NULL or a C string.
pub unsafe fn editor_page_set_file(page: *mut GtkWidget, path: *const c_char) {
    if let Some(page) = unsafe { wid(page) } {
        nbs::page_set_file(&page, unsafe { bytes(path) }.as_deref());
    }
}

/// # Safety
/// As above.
pub unsafe fn editor_page_file(page: *mut GtkWidget) -> Option<String> {
    string(unsafe { wid(page) }.and_then(|p| nbs::page_file(&p)))
}

/// # Safety
/// As above.
pub unsafe fn editor_page_set_layout_key(page: *mut GtkWidget, key: &'static CStr) {
    if let Some(page) = unsafe { wid(page) } {
        nbs::page_set_layout_key(&page, key);
    }
}

/// # Safety
/// As above.
pub unsafe fn editor_page_layout_key(page: *mut GtkWidget) -> Option<&'static str> {
    unsafe { wid(page) }.and_then(|p| nbs::page_layout_key(&p)).map(|k| k.to_str().expect("UTF-8"))
}

/// # Safety
/// As above.
pub unsafe fn editor_page_is_movable(page: *mut GtkWidget) -> c_int {
    unsafe { wid(page) }.is_some_and(|p| nbs::page_is_movable(&p)) as c_int
}

/// # Safety
/// `nb` NULL or a widget.
pub unsafe fn editor_notebook_enable_tab_drop(app: App, nb: *mut GtkWidget) {
    if let Some(nb) = unsafe { nbk(nb.cast()) } {
        nbs::enable_tab_drop(app, &nb);
    }
}

/// # Safety
/// `new_nb` NULL or a widget.
pub unsafe fn editor_move_tab_to(app: App, tab: &Tab, new_nb: *mut GtkNotebook, target_pos: c_int, cleanup: c_int) {
    if let Some(nb) = unsafe { nbk(new_nb) } {
        nbs::move_tab(app, tab, &nb, target_pos, cleanup != 0);
    }
}

/// # Safety
/// `nb` NULL or a widget.
pub unsafe fn editor_notebook_split(app: App, nb: *mut GtkNotebook, vertical: c_int) -> *mut GtkWidget {
    let side = if vertical != 0 { PANE_ZONE_BOTTOM } else { PANE_ZONE_RIGHT };
    raw_of(unsafe { nbk(nb) }.and_then(|nb| nbs::split(app, &nb, side)))
}

/// # Safety
/// `child` and `to` NULL or widgets.
pub unsafe fn editor_move_page_to(app: App, child: *mut GtkWidget, to: *mut GtkNotebook, index: c_int) {
    if let (Some(child), Some(to)) = unsafe { (wid(child), nbk(to)) } {
        nbs::move_page(app, &child, &to, index);
    }
}

/// # Safety
/// `nb`, `child` and `label` NULL or widgets.
pub unsafe fn editor_add_page_to(app: App, nb: *mut GtkNotebook, child: *mut GtkWidget, label: *mut GtkWidget) {
    if let (Some(nb), Some(child)) = unsafe { (nbk(nb), wid(child)) } {
        nbs::add_page_to(app, &nb, &child, unsafe { wid(label) }.as_ref());
    }
}

/// # Safety
/// `child` and `label` NULL or widgets.
pub unsafe fn editor_add_page(app: App, child: *mut GtkWidget, label: *mut GtkWidget) {
    if let Some(child) = unsafe { wid(child) } {
        nbs::panel_add_page(app, &child, unsafe { wid(label) }.as_ref());
    }
}

/// # Safety
/// `child` and `label` NULL or widgets.
pub unsafe fn editor_add_page_like_file(app: App, child: *mut GtkWidget, label: *mut GtkWidget) {
    if let Some(child) = unsafe { wid(child) } {
        nbs::add_like_file(app, &child, unsafe { wid(label) }.as_ref());
    }
}

/// # Safety
/// `child` NULL or a widget.
pub unsafe fn editor_move_page_direction(app: App, child: *mut GtkWidget, dir: EditorMoveDirection) -> c_int {
    unsafe { wid(child) }.is_some_and(|c| nbs::move_page_direction(app, &c, dir)) as c_int
}

/// # Safety
/// `child` NULL or a widget.
pub unsafe fn editor_remove_page(app: App, child: *mut GtkWidget) {
    if let Some(child) = unsafe { wid(child) } {
        nbs::take_out_page(app, &child);
    }
}
