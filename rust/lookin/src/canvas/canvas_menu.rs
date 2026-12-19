//! Context menu of the Canvas page (canvas/canvas_menu.rs): a right
//! click on the page opens it at the pointer. Paste (Ctrl+V) puts what the
//! clipboard holds there: copied blocks, a picture, or text as a new text
//! box (greyed out when empty).

use crate::canvas::canvas_clip::{canvas_clip_can_paste, canvas_clip_paste_at};
use crate::canvas::canvas_page_private::CanvasPage;
use crate::gettext::tr;
use crate::gtk_glue::adopt;
use gtk4 as gtk;
use gtk4::glib;
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use std::ffi::c_int;

fn menu_item(text: &str, hint: &str) -> gtk::Button {
    let btn = gtk::Button::new();
    btn.set_has_frame(false);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 24);
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    row.append(&label);
    let key = gtk::Label::new(Some(hint));
    key.add_css_class("dim-label");
    row.append(&key);
    btn.set_child(Some(&row));
    btn
}

/// The menu at (x, y) on the page surface
///
/// # Safety
/// `p` the page, with its widgets.
unsafe fn on_right_click(p: *mut CanvasPage, gesture: &gtk::GestureClick, x: f64, y: f64) {
    if (*p).closed != 0 || (*p).dir.is_none() {
        return;
    }
    crate::test_hooks::gtk_gesture_set_state(glib::object::ObjectType::as_ptr(gesture).cast(),
                                             gtk::ffi::GTK_EVENT_SEQUENCE_CLAIMED);

    // The popover hangs on the page root: the surface may be zoomed
    let surface: gtk::Widget = from_glib_none((*p).surface);
    let root: gtk::Widget = from_glib_none((*p).root);
    let Some(on_root) = surface.compute_point(&root, &gtk::graphene::Point::new(x as f32, y as f32)) else {
        return;
    };

    let popover = gtk::Popover::new();
    popover.set_has_arrow(false);
    popover.set_position(gtk::PositionType::Bottom);
    popover.set_halign(gtk::Align::Start);
    popover.set_parent(&root);
    popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(on_root.x() as c_int, on_root.y() as c_int, 1, 1)));
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    });

    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let paste = menu_item(&tr("Paste").to_string_lossy(), "Ctrl+V");
    paste.set_sensitive(canvas_clip_can_paste(p) != 0);
    // Where the menu was opened, in page coordinates
    let (mx, my) = (x as c_int, y as c_int);
    paste.connect_clicked(glib::clone!(#[weak] popover, move |_| {
        popover.popdown();
        // SAFETY: the page outlives its surface's menu; closed checked
        unsafe {
            if (*p).closed == 0 {
                canvas_clip_paste_at(p, mx, my);
            }
        }
    }));
    box_.append(&paste);
    popover.set_child(Some(&box_));
    popover.popup();
}

/// The right click on the page surface (after canvas_drag_attach())
///
/// # Safety
/// `p` the page, with its surface; it outlives the surface.
pub unsafe fn canvas_menu_attach(p: *mut CanvasPage) {
    adopt();
    let click = gtk::GestureClick::new();
    click.set_button(gtk::gdk::BUTTON_SECONDARY);
    // SAFETY: the page outlives its surface and this controller
    click.connect_pressed(move |gesture, _, x, y| unsafe { on_right_click(p, gesture, x, y) });
    let surface: gtk::Widget = from_glib_none((*p).surface);
    surface.add_controller(click);
}
