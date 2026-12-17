//! The preview of a Canvas note (src/canvas/canvas_preview.h): its page
//! drawn by the same block widgets as the Canvas tab, read-only, at 100 %
//! from the top-left corner of the page. Ctrl+wheel zooms, a middle-button
//! drag moves the view. Shown as the "canvas" page of the preview stack.

use crate::canvas::canvas_bind::canvas_bind_follow;
use crate::canvas::canvas_doc::{canvas_doc_free, canvas_doc_load, CanvasBlock};
use crate::canvas::canvas_geometry::CanvasRect;
use crate::canvas::canvas_item::{canvas_item_add, canvas_item_bounds};
use crate::canvas::canvas_page_private::*;
use crate::canvas::canvas_viewport::{canvas_viewport_free, canvas_viewport_get_widget, canvas_viewport_new};
use crate::canvas::canvas_view::canvas_view_ensure_css;
use crate::core::app_types::AppData;
use crate::glib::Gboolean;
use crate::gtk_glue::adopt;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gl;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;

const STACK_NAME: &std::ffi::CStr = c"canvas";
const PAGE_MARGIN: c_int = 400; // room around the blocks, as on the Canvas tab

unsafe extern "C" fn on_preview_destroy(_widget: *mut Widget, data: *mut c_void) {
    canvas_viewport_free(data.cast());
}

/// Nothing on the page reacts: no hover frame, grip, tooltip or focus
unsafe fn make_read_only(w: *mut Widget) {
    let mut c = gtk::gtk_widget_get_first_child(w);
    while !c.is_null() {
        if is_a(c.cast(), gtk::gtk_text_view_get_type()) {
            gtk::gtk_text_view_set_editable(c.cast(), FALSE);
            gtk::gtk_text_view_set_cursor_visible(c.cast(), FALSE);
        } else if is_a(c.cast(), gtk::gtk_editable_get_type()) {
            gtk::gtk_editable_set_editable(c.cast(), FALSE);
        }
        make_read_only(c);
        c = gtk::gtk_widget_get_next_sibling(c);
    }
}

/// Show the note in directory dir; FALSE (nothing changed) when its page
/// cannot be read or has no block
///
/// # Safety
/// `app` NULL or the application, `dir` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn canvas_preview_show(app: *mut AppData, dir: *const c_char) -> Gboolean {
    adopt();
    if app.is_null() || (*app).preview_stack.is_null() || dir.is_null() {
        return FALSE;
    }
    let mut error: *mut gl::GError = null_mut();
    let doc = canvas_doc_load(dir, std::ptr::addr_of_mut!(error).cast());
    if !error.is_null() {
        gl::g_error_free(error);
    }
    if doc.is_null() {
        return FALSE;
    }
    if (*(*doc).blocks).len == 0 {
        canvas_doc_free(doc);
        return FALSE;
    }

    canvas_view_ensure_css();
    let surface = gtk::gtk_fixed_new();
    gtk::gtk_widget_add_css_class(surface, c"canvas-surface".as_ptr());
    gtk::gtk_widget_set_hexpand(surface, TRUE);
    gtk::gtk_widget_set_vexpand(surface, TRUE);
    let (mut w, mut h) = (0, 0);
    for i in 0..(*(*doc).blocks).len {
        let it = canvas_item_add(null_mut(), surface, dir, ptr_index::<CanvasBlock>((*doc).blocks, i), None, TRUE);
        if it.is_null() {
            continue;
        }
        let mut b = CanvasRect { x: 0, y: 0, w: 0, h: 0 };
        canvas_item_bounds(it, &mut b);
        w = w.max(b.x + b.w);
        h = h.max(b.y + b.h);
    }
    canvas_bind_follow(surface);
    make_read_only(surface);
    gtk::gtk_widget_set_can_target(surface, FALSE);
    gtk::gtk_widget_set_can_focus(surface, FALSE);
    gtk::gtk_widget_set_size_request(surface, w + PAGE_MARGIN, h + PAGE_MARGIN);

    let viewport = canvas_viewport_new(surface, None, null_mut());
    let page = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_add_css_class(page, c"canvas-page".as_ptr());
    gtk::gtk_box_append(page.cast(), canvas_viewport_get_widget(viewport));
    type Destroy = unsafe extern "C" fn(*mut Widget, *mut c_void);
    connect(page.cast(), c"destroy", on_preview_destroy as Destroy, viewport.cast());

    let stack = (*app).preview_stack as *mut gtk::GtkStack;
    // The new page shown before the previous one goes (the stack never
    // falls back to another page meanwhile), then named in its place
    let old = gtk::gtk_stack_get_child_by_name(stack, STACK_NAME.as_ptr());
    gtk::gtk_stack_add_child(stack, page);
    gtk::gtk_stack_set_visible_child(stack, page);
    if !old.is_null() {
        gtk::gtk_stack_remove(stack, old);
    }
    gtk::gtk_stack_page_set_name(gtk::gtk_stack_get_page(stack, page), STACK_NAME.as_ptr());
    canvas_doc_free(doc);
    TRUE
}
