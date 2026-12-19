//! Table bar of the Canvas page (canvas/canvas_table_bar.rs): one row
//! floating just above the table being edited or selected (below it when
//! there is no room), over the page overlay. Insert a row above / below,
//! delete the row, insert a column left / right, delete the column, at the
//! current cell.

#![forbid(unsafe_code)]

use crate::canvas::canvas_float::{canvas_float_add_separator, canvas_float_button, CanvasFloat};
use crate::canvas::canvas_table::canvas_table_widget_can;
use crate::gettext::N_;
use crate::gtk_glue::adopt;
use crate::theme::icons::icon_image;
use gtk4 as gtk;
use gtk4::prelude::*;
use std::ffi::{c_int, CStr};

// CanvasTableAction
const ROW_ABOVE: c_int = 0;
const ROW_BELOW: c_int = 1;
const ROW_DELETE: c_int = 2;
const COL_LEFT: c_int = 3;
const COL_RIGHT: c_int = 4;
const COL_DELETE: c_int = 5;

/// Called with the action of the button clicked (CanvasTableAction)
pub type CanvasTableBarAction = Box<dyn Fn(c_int)>;

pub struct CanvasTableBar {
    bx: gtk::Box,
    del_row: gtk::Button,
    del_col: gtk::Button,
    floating: CanvasFloat,
}

impl CanvasTableBar {
    /// A bar calling on_action
    pub fn new(on_action: CanvasTableBarAction) -> CanvasTableBar {
        adopt();
        let on_action = std::rc::Rc::new(on_action);
        let bx = gtk::Box::new(gtk::Orientation::Horizontal, 1);
        let floating = CanvasFloat::new(&bx);
        let add = |icon: &CStr, tip: &CStr, action: c_int| {
            let on_action = on_action.clone();
            let b = canvas_float_button(&icon_image(icon), tip, move |_| on_action(action));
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
