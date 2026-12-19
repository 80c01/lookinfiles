//! Table bar of the Canvas page (canvas/canvas_table_bar.rs): one row
//! floating just above the table being edited or selected (below it when
//! there is no room), over the page overlay. Insert a row above / below,
//! delete the row, insert a column left / right, delete the column, at the
//! current cell.

use crate::canvas::canvas_float::{canvas_float_add_separator, canvas_float_button, CanvasFloat};
use crate::canvas::canvas_table::canvas_table_widget_can;
use crate::gettext::N_;
use crate::gtk_glue::adopt;
use crate::theme::icons::icon_image;
use gtk4 as gtk;
use gtk4::prelude::*;
use std::ffi::{c_int, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::ffi::GtkWidget;

// CanvasTableAction
const ROW_ABOVE: c_int = 0;
const ROW_BELOW: c_int = 1;
const ROW_DELETE: c_int = 2;
const COL_LEFT: c_int = 3;
const COL_RIGHT: c_int = 4;
const COL_DELETE: c_int = 5;

pub type CanvasTableBarAction = Option<unsafe extern "C" fn(c_int, *mut c_void)>;

pub struct CanvasTableBar {
    bx: gtk::Box,
    del_row: gtk::Button,
    del_col: gtk::Button,
    floating: CanvasFloat,
}

impl CanvasTableBar {
    /// A bar calling on_action with user_data
    pub fn new(on_action: CanvasTableBarAction, user_data: *mut c_void) -> CanvasTableBar {
        adopt();
        let bx = gtk::Box::new(gtk::Orientation::Horizontal, 1);
        let floating = CanvasFloat::new(&bx);
        let add = |icon: &CStr, tip: &CStr, action: c_int| {
            let b = canvas_float_button(&icon_image(icon), tip, move |_| {
                if let Some(f) = on_action {
                    // SAFETY: the page's callback with its own data
                    unsafe { f(action, user_data) };
                }
            });
            bx.append(&b);
            b
        };
        add(c"canvas-row-add-above", N_(c"Insert Row Above"), ROW_ABOVE);
        add(c"canvas-row-add-below", N_(c"Insert Row Below"), ROW_BELOW);
        let del_row = add(c"canvas-row-delete", N_(c"Delete Row"), ROW_DELETE);
        canvas_float_add_separator(&bx);
        add(c"canvas-column-add-left", N_(c"Insert Column Left"), COL_LEFT);
        add(c"canvas-column-add-right", N_(c"Insert Column Right"), COL_RIGHT);
        let del_col = add(c"canvas-column-delete", N_(c"Delete Column"), COL_DELETE);
        CanvasTableBar { bx, del_row, del_col, floating }
    }

    /// The bar, to add as an overlay of the GtkOverlay over the page
    pub fn widget(&self) -> &gtk::Widget {
        self.bx.upcast_ref()
    }

    /// Show the bar next to target (a table block frame), its delete buttons
    /// enabled when table (the table widget) has more than one row / column;
    /// it follows the block. None hides it.
    pub fn show_for(&self, target: Option<&gtk::Widget>, table: Option<&gtk::Widget>) {
        if let (Some(_), Some(t)) = (target, table) {
            self.del_row.set_sensitive(canvas_table_widget_can(t, ROW_DELETE));
            self.del_col.set_sensitive(canvas_table_widget_can(t, COL_DELETE));
        }
        self.floating.show_for(if table.is_none() { None } else { target });
    }
}

/// A bar of the page (free it with canvas_table_bar_free())
///
/// # Safety
/// `user_data` is what on_action is called with.
pub unsafe fn canvas_table_bar_new(on_action: CanvasTableBarAction, user_data: *mut c_void) -> *mut CanvasTableBar {
    Box::into_raw(Box::new(CanvasTableBar::new(on_action, user_data)))
}

/// The bar, to add as an overlay of the GtkOverlay over the page
///
/// # Safety
/// NULL or a bar.
pub unsafe fn canvas_table_bar_get_widget(bar: *mut CanvasTableBar) -> *mut Widget {
    bar.as_ref().map_or(null_mut(), |b| gtk4::glib::object::ObjectType::as_ptr(b.widget()))
}

/// # Safety
/// NULL or a bar; target and table NULL or widgets.
pub unsafe fn canvas_table_bar_show_for(bar: *mut CanvasTableBar, target: *mut Widget, table: *mut Widget) {
    if let Some(bar) = bar.as_ref() {
        let target = (!target.is_null()).then(|| crate::gtk_glue::borrow_c(target));
        let table = (!table.is_null()).then(|| crate::gtk_glue::borrow_c(table));
        bar.show_for(target.as_deref(), table.as_deref());
    }
}

/// # Safety
/// NULL or a bar of canvas_table_bar_new(), not used after.
pub unsafe fn canvas_table_bar_free(bar: *mut CanvasTableBar) {
    if !bar.is_null() {
        drop(Box::from_raw(bar));
    }
}
