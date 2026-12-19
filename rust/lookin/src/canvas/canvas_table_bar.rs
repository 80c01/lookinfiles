//! Table bar of the Canvas page (canvas/canvas_table_bar.rs): one row
//! floating just above the table being edited or selected (below it when
//! there is no room), over the page overlay. Insert a row above / below,
//! delete the row, insert a column left / right, delete the column, at the
//! current cell.
//!
//! Written on the C API of GTK, as the C was.

use crate::canvas::canvas_float::{canvas_float_add_separator, canvas_float_button, canvas_float_free,
                                  canvas_float_new, canvas_float_show_for, CanvasFloat};
use crate::canvas::canvas_table::canvas_table_widget_can;
use crate::gettext::N_;
use crate::gtk_glue::adopt;
use crate::theme::icons::icon_image_new;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_int, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;

const ACTION_KEY: &CStr = c"canvas-table-action";

// CanvasTableAction
const ROW_ABOVE: c_int = 0;
const ROW_BELOW: c_int = 1;
const ROW_DELETE: c_int = 2;
const COL_LEFT: c_int = 3;
const COL_RIGHT: c_int = 4;
const COL_DELETE: c_int = 5;

pub type CanvasTableBarAction = Option<unsafe extern "C" fn(c_int, *mut c_void)>;

#[repr(C)]
pub struct CanvasTableBar {
    box_: *mut Widget,
    del_row: *mut Widget,
    del_col: *mut Widget,
    floating: *mut CanvasFloat,
    on_action: CanvasTableBarAction,
    user_data: *mut c_void,
}

unsafe extern "C" fn on_clicked(btn: *mut gtk::GtkButton, data: *mut c_void) {
    let bar = data as *mut CanvasTableBar;
    let action = gobject::g_object_get_data(btn.cast(), ACTION_KEY.as_ptr()) as isize as c_int;
    if let Some(f) = (*bar).on_action {
        f(action, (*bar).user_data);
    }
}

unsafe fn add_button(bar: *mut CanvasTableBar, icon: &CStr, tip: &CStr, action: c_int) -> *mut Widget {
    type Clicked = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
    let cb: Clicked = on_clicked;
    let b = canvas_float_button(icon_image_new(icon.as_ptr()), tip.as_ptr(),
                                Some(std::mem::transmute::<Clicked, unsafe extern "C" fn()>(cb)), bar.cast());
    gobject::g_object_set_data(b.cast(), ACTION_KEY.as_ptr(), action as isize as *mut c_void);
    gtk::gtk_box_append((*bar).box_.cast(), b);
    b
}

/// # Safety
/// `user_data` is what on_action is called with.
pub unsafe extern "C" fn canvas_table_bar_new(on_action: CanvasTableBarAction, user_data: *mut c_void)
                                              -> *mut CanvasTableBar {
    adopt();
    let bar = gl::g_malloc0(std::mem::size_of::<CanvasTableBar>()) as *mut CanvasTableBar;
    (*bar).on_action = on_action;
    (*bar).user_data = user_data;
    (*bar).box_ = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 1);
    (*bar).floating = canvas_float_new((*bar).box_);
    add_button(bar, c"canvas-row-add-above", N_(c"Insert Row Above"), ROW_ABOVE);
    add_button(bar, c"canvas-row-add-below", N_(c"Insert Row Below"), ROW_BELOW);
    (*bar).del_row = add_button(bar, c"canvas-row-delete", N_(c"Delete Row"), ROW_DELETE);
    canvas_float_add_separator((*bar).box_);
    add_button(bar, c"canvas-column-add-left", N_(c"Insert Column Left"), COL_LEFT);
    add_button(bar, c"canvas-column-add-right", N_(c"Insert Column Right"), COL_RIGHT);
    (*bar).del_col = add_button(bar, c"canvas-column-delete", N_(c"Delete Column"), COL_DELETE);
    bar
}

/// The bar, to add as an overlay of the GtkOverlay over the page
///
/// # Safety
/// NULL or a bar.
pub unsafe extern "C" fn canvas_table_bar_get_widget(bar: *mut CanvasTableBar) -> *mut Widget {
    if bar.is_null() {
        null_mut()
    } else {
        (*bar).box_
    }
}

/// Show the bar next to target (a table block frame), its delete buttons
/// enabled when table (the table widget) has more than one row / column;
/// it follows the block. NULL hides it.
///
/// # Safety
/// NULL or a bar; target and table NULL or widgets.
pub unsafe extern "C" fn canvas_table_bar_show_for(bar: *mut CanvasTableBar, target: *mut Widget, table: *mut Widget) {
    if bar.is_null() {
        return;
    }
    if !target.is_null() && !table.is_null() {
        let t = crate::gtk_glue::borrow_c(table);
        gtk::gtk_widget_set_sensitive((*bar).del_row, canvas_table_widget_can(&*t, ROW_DELETE) as gl::gboolean);
        gtk::gtk_widget_set_sensitive((*bar).del_col, canvas_table_widget_can(&*t, COL_DELETE) as gl::gboolean);
    }
    canvas_float_show_for((*bar).floating, if table.is_null() { null_mut() } else { target });
}

/// # Safety
/// NULL or a bar of canvas_table_bar_new(), not used after.
pub unsafe extern "C" fn canvas_table_bar_free(bar: *mut CanvasTableBar) {
    if bar.is_null() {
        return;
    }
    canvas_float_free((*bar).floating);
    gl::g_free(bar.cast());
}
