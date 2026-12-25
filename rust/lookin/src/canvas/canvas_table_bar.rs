//! Table bar of the Canvas page (canvas/canvas_table_bar.rs): one row
//! floating just above the table being edited or selected (below it when
//! there is no room), over the page overlay. Insert a row above / below,
//! delete the row, insert a column left / right, delete the column, at the
//! current cell.

#![forbid(unsafe_code)]

use crate::canvas::canvas_float::{canvas_float_add_separator, canvas_float_button, CanvasFloat};
use crate::canvas::canvas_table::canvas_table_widget_can;
use crate::canvas::canvas_table::TableEdit;
use crate::gettext::N_;
use crate::gtk_glue::adopt;
use crate::theme::icons::icon_image;
use gtk4 as gtk;
use gtk4::prelude::*;
use std::ffi::CStr;

/// Called with the action of the button clicked (TableEdit)
pub type CanvasTableBarAction = Box<dyn Fn(TableEdit)>;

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
        let add = |icon: &CStr, tip: &CStr, action: TableEdit| {
            let on_action = on_action.clone();
            let b = canvas_float_button(&icon_image(icon), tip, move |_| on_action(action));
            bx.append(&b);
            b
        };
        add(c"canvas-row-add-above", N_(c"Insert Row Above"), TableEdit::RowAbove);
        add(c"canvas-row-add-below", N_(c"Insert Row Below"), TableEdit::RowBelow);
        let del_row = add(c"canvas-row-delete", N_(c"Delete Row"), TableEdit::RowDelete);
        canvas_float_add_separator(&bx);
        add(c"canvas-column-add-left", N_(c"Insert Column Left"), TableEdit::ColLeft);
        add(c"canvas-column-add-right", N_(c"Insert Column Right"), TableEdit::ColRight);
        let del_col = add(c"canvas-column-delete", N_(c"Delete Column"), TableEdit::ColDelete);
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
            self.del_row.set_sensitive(canvas_table_widget_can(t, TableEdit::RowDelete));
            self.del_col.set_sensitive(canvas_table_widget_can(t, TableEdit::ColDelete));
        }
        self.floating.show_for(if table.is_none() { None } else { target });
    }
}
