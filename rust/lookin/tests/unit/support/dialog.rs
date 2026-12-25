//! The dialogs of the suites holding raw pointers: what the app_dialog_*
//! C functions did, over the Rust API of widgets/dialog.rs (AppDialog).
//! app_dialog_get_type() and app_dialog_is_open() stay in the program (the
//! C of web_engine_win.c).

use glib::translate::{from_glib_borrow, from_glib_full, Borrowed, IntoGlibPtr, ToGlibPtr};
use gtk4::ffi::{GtkWidget, GtkWindow};
use gtk4::prelude::*;
use lookin::widgets::dialog::{self, AppDialog};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;

/// The dialog of a pointer, borrowed; None for one that is not a dialog
unsafe fn dialog_of(ptr: *mut c_void) -> Option<Borrowed<AppDialog>> {
    if ptr.is_null() {
        return None;
    }
    let obj: Borrowed<glib::Object> = from_glib_borrow(ptr as *mut glib::gobject_ffi::GObject);
    obj.is::<AppDialog>().then(|| from_glib_borrow(ptr as *mut <AppDialog as glib::object::ObjectType>::GlibType))
}

unsafe fn window_of(window: *mut GtkWindow) -> Option<Borrowed<gtk4::Window>> {
    (!window.is_null()).then(|| from_glib_borrow(window))
}

fn widget_ptr(w: Option<&impl IsA<gtk4::Widget>>) -> *mut GtkWidget {
    w.map_or(null_mut(), |w| w.upcast_ref::<gtk4::Widget>().to_glib_none().0)
}

/// The overlay of a window's child, around content (floating)
///
/// # Safety
/// `content` is NULL or a widget.
pub unsafe fn app_dialog_window_overlay_new(content: *mut GtkWidget) -> *mut GtkWidget {
    let content: Option<Borrowed<gtk4::Widget>> = (!content.is_null()).then(|| from_glib_borrow(content));
    crate::support::raw_slots::to_c(dialog::window_overlay_new(content.as_deref()))
}

/// Answer the topmost dialog of the window (Escape)
///
/// # Safety
/// `window` is NULL or a window.
pub unsafe fn app_dialog_dismiss_top(window: *mut GtkWindow) {
    if let Some(w) = window_of(window) {
        dialog::dismiss_top(&*w);
    }
}

/// Emit "response"
///
/// # Safety
/// `dialog` is NULL or an object.
pub unsafe fn app_dialog_response(dialog: *mut c_void, response: c_int) {
    if let Some(d) = dialog_of(dialog) {
        d.response(response);
    }
}

/// A new dialog without buttons, owned by the caller until presented
///
/// # Safety
/// `title` is NULL or a C string; `parent` NULL or a window.
pub unsafe fn app_dialog_new_empty(title: *const c_char, parent: *mut GtkWindow) -> *mut GtkWidget {
    let title = (!title.is_null()).then(|| CStr::from_ptr(title).to_string_lossy().into_owned());
    let parent = window_of(parent);
    let d = AppDialog::new(title.as_deref(), parent.as_deref());
    let ptr: *mut glib::gobject_ffi::GObject = d.upcast::<glib::Object>().into_glib_ptr();
    ptr.cast()
}

/// The content area of a dialog
///
/// # Safety
/// `dialog` is a dialog.
pub unsafe fn app_dialog_get_content_area(dialog: *mut c_void) -> *mut GtkWidget {
    dialog_of(dialog).map_or(null_mut(), |d| widget_ptr(Some(&d.content_area())))
}

/// Add a button emitting response
///
/// # Safety
/// `dialog` is a dialog, `label` a C string.
pub unsafe fn app_dialog_add_button(dialog: *mut c_void, label: *const c_char, response: c_int) -> *mut GtkWidget {
    let Some(d) = dialog_of(dialog) else { return null_mut() };
    widget_ptr(Some(&d.add_button(&CStr::from_ptr(label).to_string_lossy(), response)))
}

/// The button of response, NULL when none
///
/// # Safety
/// `dialog` is a dialog.
pub unsafe fn app_dialog_get_widget_for_response(dialog: *mut c_void, response: c_int) -> *mut GtkWidget {
    dialog_of(dialog).map_or(null_mut(), |d| widget_ptr(d.widget_for_response(response).as_ref()))
}

/// Show the dialog: the window's overlay takes over the caller's reference
///
/// # Safety
/// `dialog` is a dialog of app_dialog_new_empty(), not presented yet.
pub unsafe fn app_dialog_present(dialog: *mut c_void) {
    if dialog_of(dialog).is_some() {
        let d: AppDialog = from_glib_full(dialog as *mut <AppDialog as glib::object::ObjectType>::GlibType);
        d.present();
        if d.parent().is_none() {
            // Not shown (no overlay): the reference stays the caller's
            std::mem::forget(d);
        }
    }
}

/// Remove the dialog (presented), or drop the caller's reference (never
/// presented)
///
/// # Safety
/// `dialog` is a dialog of app_dialog_new_empty().
pub unsafe fn app_dialog_destroy(dialog: *mut c_void) {
    let Some(d) = dialog_of(dialog) else { return };
    if d.parent().is_none() {
        drop(d);
        drop::<AppDialog>(from_glib_full(dialog as *mut <AppDialog as glib::object::ObjectType>::GlibType));
        return;
    }
    let d: AppDialog = (*d).clone();
    d.destroy();
}
