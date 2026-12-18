//! Context menu of the Canvas page (src/canvas/canvas_menu.h): a right
//! click on the page opens it at the pointer. Paste (Ctrl+V) puts what the
//! clipboard holds there: copied blocks, a picture, or text as a new text
//! box (greyed out when empty).
//!
//! Written on the C API of GTK, as the C was.

use crate::canvas::canvas_clip::{canvas_clip_can_paste, canvas_clip_paste_at};
use crate::canvas::canvas_page_private::*;
use crate::gettext::tr;
use crate::gtk_glue::adopt;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::graphene::ffi::graphene_point_t;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;

/// Where the menu was opened, in page coordinates
const MENU_X_KEY: &CStr = c"canvas-menu-x";
const MENU_Y_KEY: &CStr = c"canvas-menu-y";

unsafe extern "C" fn unparent_idle(data: *mut c_void) -> gl::gboolean {
    gtk::gtk_widget_unparent(data.cast());
    gobject::g_object_unref(data.cast());
    gl::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_popover_closed(popover: *mut gtk::GtkPopover, _data: *mut c_void) {
    gl::g_idle_add(Some(unparent_idle), gobject::g_object_ref(popover.cast()).cast());
}

unsafe extern "C" fn on_paste(btn: *mut gtk::GtkButton, data: *mut c_void) {
    let p = data as *mut CanvasPage;
    let popover = gtk::gtk_widget_get_ancestor(btn.cast(), gtk::gtk_popover_get_type());
    let x = gobject::g_object_get_data(popover.cast(), MENU_X_KEY.as_ptr()) as isize as c_int;
    let y = gobject::g_object_get_data(popover.cast(), MENU_Y_KEY.as_ptr()) as isize as c_int;
    gtk::gtk_popover_popdown(popover.cast());
    if (*p).closed == 0 {
        canvas_clip_paste_at(p, x, y);
    }
}

unsafe fn menu_item(text: *const c_char, hint: *const c_char) -> *mut Widget {
    let btn = gtk::gtk_button_new();
    gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 24);
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(label, TRUE);
    gtk::gtk_box_append(row.cast(), label);
    let key = gtk::gtk_label_new(hint);
    gtk::gtk_widget_add_css_class(key, c"dim-label".as_ptr());
    gtk::gtk_box_append(row.cast(), key);
    gtk::gtk_button_set_child(btn.cast(), row);
    btn
}

unsafe extern "C" fn on_right_click(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, x: f64, y: f64,
                                    data: *mut c_void) {
    let p = data as *mut CanvasPage;
    if (*p).closed != 0 || (*p).dir.is_null() {
        return;
    }
    crate::test_hooks::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);

    // The popover hangs on the page root: the surface may be zoomed
    let at = graphene_point_t { x: x as f32, y: y as f32 };
    let mut on_root = graphene_point_t { x: 0.0, y: 0.0 };
    if gtk::gtk_widget_compute_point((*p).surface, (*p).root, &at, &mut on_root) == 0 {
        return;
    }

    let popover = gtk::gtk_popover_new();
    gtk::gtk_popover_set_has_arrow(popover.cast(), FALSE);
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_BOTTOM);
    gtk::gtk_widget_set_halign(popover, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_set_parent(popover, (*p).root);
    let rect = gdk::GdkRectangle { x: on_root.x as c_int, y: on_root.y as c_int, width: 1, height: 1 };
    gtk::gtk_popover_set_pointing_to(popover.cast(), &rect);
    gobject::g_object_set_data(popover.cast(), MENU_X_KEY.as_ptr(), x as c_int as isize as *mut c_void);
    gobject::g_object_set_data(popover.cast(), MENU_Y_KEY.as_ptr(), y as c_int as isize as *mut c_void);
    type Closed = unsafe extern "C" fn(*mut gtk::GtkPopover, *mut c_void);
    connect(popover.cast(), c"closed", on_popover_closed as Closed, null_mut());

    let box_ = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    let paste = menu_item(tr("Paste").as_ptr(), c"Ctrl+V".as_ptr());
    gtk::gtk_widget_set_sensitive(paste, canvas_clip_can_paste(p));
    type Clicked = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
    connect(paste.cast(), c"clicked", on_paste as Clicked, p.cast());
    gtk::gtk_box_append(box_.cast(), paste);
    gtk::gtk_popover_set_child(popover.cast(), box_);
    gtk::gtk_popover_popup(popover.cast());
}

/// The right click on the page surface (after canvas_drag_attach())
///
/// # Safety
/// `p` the page, with its surface.
#[no_mangle]
pub unsafe extern "C" fn canvas_menu_attach(p: *mut CanvasPage) {
    adopt();
    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), gdk::GDK_BUTTON_SECONDARY as u32);
    type Pressed = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);
    connect(click.cast(), c"pressed", on_right_click as Pressed, p.cast());
    gtk::gtk_widget_add_controller((*p).surface, click.cast());
}
