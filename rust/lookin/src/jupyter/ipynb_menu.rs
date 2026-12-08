//! The menus of a Jupyter notebook tab's cells (see ipynb_tab_private.h):
//! the cell menu, on a right click outside the text being edited (the run,
//! clipboard, insert, move and delete commands of the cell, or of the
//! selected cells it is in), and the extra entry of the source's own text
//! menu (Split Cell, which takes the cursor)
//!
//! Written on the C API of GTK, as the C was.

use crate::gettext::tr_static;
use crate::jupyter::ipynb_doc::{ipynb_doc_cell_key, ipynb_doc_split_cell, ipynb_split_source};
use crate::jupyter::ipynb_tab_private::*;
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr};
use std::mem::MaybeUninit;
use std::ptr::null;

type Widget = gtk::GtkWidget;
type CellAction = unsafe extern "C" fn(*mut IpynbTab, c_uint);

const MENU_INDEX_KEY: &CStr = c"lookin-ipynb-menu-cell";
const MENU_POPOVER_KEY: &CStr = c"lookin-ipynb-menu-popover";
const MENU_ACTION_KEY: &CStr = c"lookin-ipynb-menu-action";
const MENU_TAB_KEY: &CStr = c"lookin-ipynb-menu-tab";

unsafe fn menu_index(object: *mut c_void) -> c_uint {
    get_data(object, MENU_INDEX_KEY) as usize as c_uint
}

// --- The cell menu ---

unsafe extern "C" fn run_cells(t: *mut IpynbTab, index: c_uint) {
    ipynb_run_range(t, index);
}

unsafe extern "C" fn insert_above(t: *mut IpynbTab, index: c_uint) {
    ipynb_select_clear(t);
    ipynb_tab_insert_cell(t, index, IPYNB_CELL_CODE);
}

unsafe extern "C" fn insert_below(t: *mut IpynbTab, index: c_uint) {
    ipynb_select_clear(t);
    ipynb_tab_insert_cell(t, index.wrapping_add(1), IPYNB_CELL_CODE);
}

unsafe extern "C" fn move_up(t: *mut IpynbTab, index: c_uint) {
    ipynb_select_move(t, index, -1);
}

unsafe extern "C" fn move_down(t: *mut IpynbTab, index: c_uint) {
    ipynb_select_move(t, index, 1);
}

unsafe extern "C" fn on_item_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    let popover = get_data(button.cast(), MENU_POPOVER_KEY);
    let run = get_data(button.cast(), MENU_ACTION_KEY);
    let index = menu_index(button.cast());
    gtk::gtk_popover_popdown(popover.cast());
    if (*t).closed == 0 && !run.is_null() {
        let run = std::mem::transmute::<*mut c_void, CellAction>(run);
        run(t, index);
    }
}

/// An entry: its label, then its keys in a badge, as in the editor tab menu
unsafe fn add_item(t: *mut IpynbTab, bx: *mut Widget, popover: *mut Widget, index: c_uint, label: *const c_char,
                   keys: *const c_char, run: CellAction) {
    let button = gtk::gtk_button_new();
    gtk::gtk_widget_set_name(button, c"tab-context-btn".as_ptr());
    gtk::gtk_button_set_has_frame(button.cast(), 0);
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 12);
    let text = gtk::gtk_label_new(label);
    gtk::gtk_label_set_xalign(text.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(text, 1);
    gtk::gtk_box_append(row.cast(), text);
    if !keys.is_null() {
        let badge = gtk::gtk_label_new(keys);
        gtk::gtk_widget_add_css_class(badge, c"shortcut-badge".as_ptr());
        gtk::gtk_box_append(row.cast(), badge);
    }
    gtk::gtk_button_set_child(button.cast(), row);
    set_data(button.cast(), MENU_INDEX_KEY, index as usize as *mut c_void);
    set_data(button.cast(), MENU_POPOVER_KEY, popover.cast());
    set_data(button.cast(), MENU_ACTION_KEY, run as *mut c_void);
    type Clicked = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
    connect(button.cast(), c"clicked", on_item_clicked as Clicked, t.cast());
    gtk::gtk_box_append(bx.cast(), button);
}

unsafe fn add_separator(bx: *mut Widget) {
    let sep = gtk::gtk_separator_new(gtk::GTK_ORIENTATION_HORIZONTAL);
    gtk::gtk_widget_set_margin_top(sep, 4);
    gtk::gtk_widget_set_margin_bottom(sep, 4);
    gtk::gtk_box_append(bx.cast(), sep);
}

unsafe extern "C" fn unparent(popover: *mut Widget) {
    gtk::gtk_widget_unparent(popover);
}

/// The cell menu of the cell at index, at x, y of widget. The popover hangs
/// on the tab's root: the cells (and widget) are built again by most of its
/// commands.
unsafe fn show_cell_menu(t: *mut IpynbTab, index: c_uint, widget: *mut Widget, x: c_double, y: c_double) {
    let point = gtk4::graphene::ffi::graphene_point_t { x: x as f32, y: y as f32 };
    let mut at = MaybeUninit::<gtk4::graphene::ffi::graphene_point_t>::zeroed();
    if gtk::gtk_widget_compute_point(widget, (*t).root, &point, at.as_mut_ptr()) == 0 {
        return;
    }
    let at = at.assume_init();
    let many = ipynb_select_count_at(t, index) > 1;
    let popover = gtk::gtk_popover_new();
    gtk::gtk_widget_set_parent(popover, (*t).root);
    gtk::gtk_popover_set_has_arrow(popover.cast(), 0);
    // Beside the pointer: a menu taller than the room above and below it
    // slides up or down to stay on the screen (above or below, it would
    // not show at all)
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_RIGHT);
    let rect = gtk4::gdk::ffi::GdkRectangle { x: at.x as c_int, y: at.y as c_int, width: 1, height: 1 };
    gtk::gtk_popover_set_pointing_to(popover.cast(), &rect);
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);
    gtk::gtk_widget_set_margin_start(bx, 4);
    gtk::gtk_widget_set_margin_end(bx, 4);
    gtk::gtk_widget_set_margin_top(bx, 4);
    gtk::gtk_widget_set_margin_bottom(bx, 4);

    let pick = |one: *const c_char, more: *const c_char| if many { more } else { one };
    add_item(t, bx, popover, index, pick(tr_static("Run Cell"), tr_static("Run Cells")), c"Ctrl+Enter".as_ptr(),
             run_cells);
    add_item(t, bx, popover, index, tr_static("Run This Cell and the Ones Below"), null(), ipynb_run_from);
    add_separator(bx);
    add_item(t, bx, popover, index, pick(tr_static("Copy Cell"), tr_static("Copy Cells")), c"Ctrl+Shift+C".as_ptr(),
             ipynb_select_copy);
    add_item(t, bx, popover, index, pick(tr_static("Cut Cell"), tr_static("Cut Cells")), c"Ctrl+Shift+X".as_ptr(),
             ipynb_select_cut);
    add_item(t, bx, popover, index, tr_static("Paste Cells Below"), c"Ctrl+Shift+V".as_ptr(), ipynb_select_paste);
    add_item(t, bx, popover, index, pick(tr_static("Merge with the Next Cell"), tr_static("Merge Cells")),
             c"Ctrl+Shift+M".as_ptr(), ipynb_select_merge);
    add_separator(bx);
    add_item(t, bx, popover, index, tr_static("Insert Code Cell Above"), c"Alt+Shift+Enter".as_ptr(), insert_above);
    add_item(t, bx, popover, index, tr_static("Insert Code Cell Below"), c"Alt+Enter".as_ptr(), insert_below);
    add_item(t, bx, popover, index, pick(tr_static("Move Cell Up"), tr_static("Move Cells Up")), c"Alt+Up".as_ptr(),
             move_up);
    add_item(t, bx, popover, index, pick(tr_static("Move Cell Down"), tr_static("Move Cells Down")),
             c"Alt+Down".as_ptr(), move_down);
    add_separator(bx);
    add_item(t, bx, popover, index, pick(tr_static("Delete Cell"), tr_static("Delete Cells")), c"Alt+Delete".as_ptr(),
             ipynb_select_delete);

    gtk::gtk_popover_set_child(popover.cast(), bx);
    type Closed = unsafe extern "C" fn(*mut Widget);
    connect_swapped(popover.cast(), c"closed", unparent as Closed, popover.cast());
    gtk::gtk_popover_popup(popover.cast());
}

unsafe extern "C" fn on_right_click(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, x: c_double, y: c_double,
                                    data: *mut c_void) {
    let t = data as *mut IpynbTab;
    if (*t).closed != 0 {
        return;
    }
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    let widget = gtk::gtk_event_controller_get_widget(gesture.cast());
    show_cell_menu(t, menu_index(widget.cast()), widget, x, y);
}

/// A right click on widget (of the cell at index) opens the cell menu
///
/// # Safety
/// `t` is a notebook tab, `widget` a widget of its cell at index.
#[no_mangle]
pub unsafe extern "C" fn ipynb_menu_attach(t: *mut IpynbTab, index: c_uint, widget: *mut Widget) {
    set_data(widget.cast(), MENU_INDEX_KEY, index as usize as *mut c_void);
    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), gtk4::gdk::ffi::GDK_BUTTON_SECONDARY as c_uint);
    type Pressed = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, c_double, c_double, *mut c_void);
    connect(click.cast(), c"pressed", on_right_click as Pressed, t.cast());
    gtk::gtk_widget_add_controller(widget, click.cast());
}

// --- The text menu of the source ---

/// Split Cell: at the cursor, or around the selection, as in JupyterLab
unsafe extern "C" fn on_split_cell(_action: *mut gio::GSimpleAction, _param: *mut gl::GVariant, data: *mut c_void) {
    let t = get_data(data, MENU_TAB_KEY) as *mut IpynbTab;
    let mut index = menu_index(data);
    if t.is_null() || (*t).closed != 0 {
        return;
    }
    let buffer = gtk::gtk_text_view_get_buffer(data.cast());
    let mut start = MaybeUninit::<gtk::GtkTextIter>::zeroed();
    let mut end = MaybeUninit::<gtk::GtkTextIter>::zeroed();
    gtk::gtk_text_buffer_get_selection_bounds(buffer, start.as_mut_ptr(), end.as_mut_ptr());
    let from = gtk::gtk_text_iter_get_offset(start.as_ptr());
    let to = gtk::gtk_text_iter_get_offset(end.as_ptr());
    gtk::gtk_text_buffer_get_bounds(buffer, start.as_mut_ptr(), end.as_mut_ptr());
    let text = gtk::gtk_text_buffer_get_text(buffer, start.as_ptr(), end.as_ptr(), 0);
    let parts = ipynb_split_source(text, from as std::ffi::c_long, to as std::ffi::c_long);
    gl::g_free(text.cast());
    if parts.is_null() {
        ipynb_tab_set_status(t, tr_static("Nothing to split here"), 0);
        return;
    }
    // Every part shows the same: the split ends the edit of a Markdown cell
    // (the parts inserted above are rendered, the cell kept is the last)
    gl::g_hash_table_remove((*t).editing, ipynb_doc_cell_key((*t).doc.cast(), index) as usize as *const c_void);
    index = ipynb_doc_split_cell((*t).doc.cast(), index, parts);
    gl::g_strfreev(parts);
    ipynb_tab_mark_changed(t);
    ipynb_tab_queue_rebuild(t, index);
}

/// The text menu of the source view of the cell at index gets Split Cell
///
/// # Safety
/// `t` is a notebook tab, `view` the GtkTextView of its cell at index.
#[no_mangle]
pub unsafe extern "C" fn ipynb_menu_add_text(t: *mut IpynbTab, index: c_uint, view: *mut Widget) {
    set_data(view.cast(), MENU_TAB_KEY, t.cast());
    set_data(view.cast(), MENU_INDEX_KEY, index as usize as *mut c_void);
    let group = gio::g_simple_action_group_new();
    let split = gio::g_simple_action_new(c"split".as_ptr(), null());
    type Activate = unsafe extern "C" fn(*mut gio::GSimpleAction, *mut gl::GVariant, *mut c_void);
    connect(split.cast(), c"activate", on_split_cell as Activate, view.cast());
    gio::g_action_map_add_action(group.cast(), split.cast());
    gobject::g_object_unref(split.cast());
    gtk::gtk_widget_insert_action_group(view, c"cell".as_ptr(), group.cast());
    gobject::g_object_unref(group.cast());
    // In a section of its own: a separator above it, under the text commands
    let section = gio::g_menu_new();
    gio::g_menu_append(section, tr_static("Split Cell"), c"cell.split".as_ptr());
    let menu = gio::g_menu_new();
    gio::g_menu_append_section(menu, null(), section.cast());
    gobject::g_object_unref(section.cast());
    gtk::gtk_text_view_set_extra_menu(view.cast(), menu.cast());
    gobject::g_object_unref(menu.cast());
}
