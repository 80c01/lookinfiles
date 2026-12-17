//! The bar at the top of a Jupyter notebook tab (see ipynb_tab_private.h):
//! run buttons, new cells and Undo on the left, cut on the right in
//! a narrow pane; the kernel menu, the headings button and the menu of the
//! rarer actions (Clear Outputs, Edit as JSON) always in sight at the right
//! end.
//!
//! Written on the C API of GTK, as the C was.

use crate::editor::editor::editor_open_text_file;
use crate::gettext::tr_static;
use crate::jupyter::ipynb_doc::ipynb_doc_clear_outputs;
use crate::jupyter::ipynb_tab_private::*;
use crate::jupyter::ipynb_tagbar::ipynb_tagbar_toggle;
use crate::theme::icons::{icon_button_new, icon_button_set_content, icon_image_new};
use gtk4::ffi as gtk;
use std::ffi::{c_char, c_void};
use std::ptr::null;

type Widget = gtk::GtkWidget;
type Clicked = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);

unsafe extern "C" fn on_add_code(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    ipynb_tab_insert_cell(t, (*t).current.wrapping_add(1), IPYNB_CELL_CODE);
}

unsafe extern "C" fn on_add_markdown(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    ipynb_tab_insert_cell(t, (*t).current.wrapping_add(1), IPYNB_CELL_MARKDOWN);
}

unsafe extern "C" fn on_undo_delete(_button: *mut gtk::GtkButton, data: *mut c_void) {
    ipynb_select_undo_delete(data.cast());
}

unsafe extern "C" fn on_clear_outputs(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    if ipynb_doc_clear_outputs((*t).doc.cast(), u32::MAX) == 0 {
        return;
    }
    ipynb_tab_mark_changed(t);
    ipynb_tab_rebuild_cells(t);
}

unsafe extern "C" fn on_edit_json(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    if (*t).path.is_null() && ipynb_save_as(t) == 0 {
        return; // a file to open first
    }
    ipynb_tab_save_now(t);
    editor_open_text_file((*t).app, (*t).name, (*t).path);
}

unsafe extern "C" fn on_tagbar(_button: *mut gtk::GtkButton, data: *mut c_void) {
    ipynb_tagbar_toggle(data.cast());
}

/// An icon button, with a text after the icon unless NULL
unsafe fn bar_button(t: *mut IpynbTab, icon: *const c_char, text: *const c_char, tooltip: *const c_char,
                     cb: Clicked) -> *mut Widget {
    let b = icon_button_new(icon, tooltip);
    if !text.is_null() {
        icon_button_set_content(b, icon, text);
    }
    connect(b.cast(), c"clicked", cb, t.cast());
    b
}

// --- The menu of the rarer actions ---

/// Connected before the action: the menu closes first
unsafe extern "C" fn on_item_clicked(item: *mut gtk::GtkButton, _data: *mut c_void) {
    let popover = gtk::gtk_widget_get_ancestor(item.cast(), gtk::gtk_popover_get_type());
    if !popover.is_null() {
        gtk::gtk_popover_popdown(popover.cast());
    }
}

unsafe fn add_item(menu: *mut Widget, t: *mut IpynbTab, text: *const c_char, tooltip: *const c_char, cb: Clicked) {
    let item = gtk::gtk_button_new_with_label(text);
    gtk::gtk_widget_add_css_class(item, c"flat".as_ptr());
    gtk::gtk_widget_set_tooltip_text(item, tooltip);
    let label = gtk::gtk_button_get_child(item.cast());
    if is_a(label.cast(), gtk::gtk_label_get_type()) {
        gtk::gtk_label_set_xalign(label.cast(), 0.0);
    }
    connect(item.cast(), c"clicked", on_item_clicked as Clicked, std::ptr::null_mut());
    connect(item.cast(), c"clicked", cb, t.cast());
    gtk::gtk_box_append(menu.cast(), item);
}

unsafe fn more_menu_new(t: *mut IpynbTab) -> *mut Widget {
    let button = gtk::gtk_menu_button_new();
    gtk::gtk_menu_button_set_child(button.cast(), icon_image_new(c"view-more".as_ptr()));
    gtk::gtk_menu_button_set_has_frame(button.cast(), 0);
    gtk::gtk_widget_set_tooltip_text(button, tr_static("More Actions"));
    let popover = gtk::gtk_popover_new();
    gtk::gtk_popover_set_has_arrow(popover.cast(), 0);
    let menu = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 1);
    add_item(menu, t, tr_static("Clear Outputs"), tr_static("Clear the Outputs of Every Cell"), on_clear_outputs);
    add_item(menu, t, tr_static("Edit as JSON"), tr_static("Open the File as Text in an Editor Tab"), on_edit_json);
    gtk::gtk_popover_set_child(popover.cast(), menu);
    gtk::gtk_menu_button_set_popover(button.cast(), popover.cast());
    button
}

/// The bar at the top of the tab: run buttons, new cells, Undo (creates
/// t->undo_button), kernel menu, headings and a menu of the rarer actions
///
/// # Safety
/// `t` is a notebook tab being built.
#[no_mangle]
pub unsafe extern "C" fn ipynb_bar_new(t: *mut IpynbTab) -> *mut Widget {
    let actions = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 2);
    let kernel_button = ipynb_run_bar(t, actions);
    gtk::gtk_box_append(actions.cast(), bar_button(t, c"cell-code".as_ptr(), null(),
                                                   tr_static("Insert Code Cell Below (Alt+Enter)"), on_add_code));
    gtk::gtk_box_append(actions.cast(), bar_button(t, c"cell-markdown".as_ptr(), null(),
                                                   tr_static("Insert Markdown Cell Below"), on_add_markdown));
    (*t).undo_button = bar_button(t, c"edit-undo".as_ptr(), tr_static("Undo"),
                                  tr_static("Undo the Last Delete, Cut or Merge"), on_undo_delete);
    gtk::gtk_widget_set_visible((*t).undo_button, 0);
    gtk::gtk_box_append(actions.cast(), (*t).undo_button);
    // In a narrow pane only the actions are cut on the right, instead of
    // widening the tab past the pane: the kernel menu, the headings button
    // and the menu stay in sight at the right end
    let actions_clip = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(actions_clip.cast(), gtk::GTK_POLICY_EXTERNAL, gtk::GTK_POLICY_NEVER);
    gtk::gtk_scrolled_window_set_propagate_natural_height(actions_clip.cast(), 1);
    gtk::gtk_scrolled_window_set_child(actions_clip.cast(), actions);
    gtk::gtk_widget_set_hexpand(actions_clip, 1);
    let bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 2);
    gtk::gtk_widget_add_css_class(bar, c"ipynb-bar".as_ptr());
    gtk::gtk_box_append(bar.cast(), actions_clip);
    gtk::gtk_box_append(bar.cast(), kernel_button);
    let tagbar = icon_button_new(c"view-list-bullet".as_ptr(), tr_static("Show / Hide the Headings (Ctrl+K Ctrl+O)"));
    connect(tagbar.cast(), c"clicked", on_tagbar as Clicked, t.cast());
    gtk::gtk_box_append(bar.cast(), tagbar);
    gtk::gtk_box_append(bar.cast(), more_menu_new(t));
    bar
}
