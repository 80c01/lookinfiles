//! The preview of a Canvas note (canvas/canvas_preview.rs): its page
//! drawn by the same block widgets as the Canvas tab, read-only, at 100 %
//! from the top-left corner of the page. Ctrl+wheel zooms, a middle-button
//! drag moves the view. Shown as the "canvas" page of the preview stack.

use crate::canvas::canvas_bind::canvas_bind_follow;
use crate::canvas::canvas_doc::CanvasDoc;
use crate::canvas::canvas_item::{canvas_item_bounds_of, canvas_item_new};
use crate::canvas::canvas_page_private::{c_path, FALSE, TRUE};
use crate::canvas::canvas_view::canvas_view_ensure_css;
use crate::canvas::canvas_viewport::{canvas_viewport_free, canvas_viewport_get_widget, canvas_viewport_new};
use crate::core::app_types::AppData;
use crate::glib::Gboolean;
use crate::gtk_glue::adopt;
use gtk4 as gtk;
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use std::ffi::{c_char, c_int};
use std::ptr::null_mut;

const STACK_NAME: &str = "canvas";
const PAGE_MARGIN: c_int = 400; // room around the blocks, as on the Canvas tab

/// Nothing on the page reacts: no hover frame, grip, tooltip or focus
fn make_read_only(w: &gtk::Widget) {
    let mut c = w.first_child();
    while let Some(w) = c {
        if let Some(view) = w.downcast_ref::<gtk::TextView>() {
            view.set_editable(false);
            view.set_cursor_visible(false);
        } else if let Some(e) = w.dynamic_cast_ref::<gtk::Editable>() {
            e.set_editable(false);
        }
        make_read_only(&w);
        c = w.next_sibling();
    }
}

/// Show the note in directory dir; false (nothing changed) when its page
/// cannot be read or has no block
pub fn canvas_preview_show_dir(stack: &gtk::Stack, dir: &std::path::Path) -> bool {
    adopt();
    let Ok(doc) = CanvasDoc::load(dir) else {
        return false;
    };
    if doc.blocks.is_empty() {
        return false;
    }

    canvas_view_ensure_css();
    let surface = gtk::Fixed::new();
    surface.add_css_class("canvas-surface");
    surface.set_hexpand(true);
    surface.set_vexpand(true);
    let (mut w, mut h) = (0, 0);
    for b in &doc.blocks {
        let it = canvas_item_new(null_mut(), &surface, Some(dir), b, None);
        // SAFETY: the new item of a frame on the surface
        let Some(it) = (unsafe { it.as_ref() }) else {
            continue;
        };
        let b = canvas_item_bounds_of(it);
        w = w.max(b.x + b.w);
        h = h.max(b.y + b.h);
    }
    canvas_bind_follow(surface.upcast_ref());
    make_read_only(surface.upcast_ref());
    surface.set_can_target(false);
    surface.set_can_focus(false);
    surface.set_size_request(w + PAGE_MARGIN, h + PAGE_MARGIN);

    // SAFETY: the surface, without a parent; the viewport freed with its page
    let (viewport, view) = unsafe {
        let viewport = canvas_viewport_new(surface.upcast_ref::<gtk::Widget>().to_glib_none().0, None, null_mut());
        let view: gtk::Widget = from_glib_none(canvas_viewport_get_widget(viewport));
        (viewport, view)
    };
    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page.add_css_class("canvas-page");
    page.append(&view);
    // SAFETY: the viewport of this page only, freed once
    page.connect_destroy(move |_| unsafe { canvas_viewport_free(viewport) });

    // The new page shown before the previous one goes (the stack never
    // falls back to another page meanwhile), then named in its place
    let old = stack.child_by_name(STACK_NAME);
    stack.add_child(&page);
    stack.set_visible_child(&page);
    if let Some(old) = old {
        stack.remove(&old);
    }
    stack.page(&page).set_name(STACK_NAME);
    true
}

/// Show the note in directory dir; FALSE (nothing changed) when its page
/// cannot be read or has no block
///
/// # Safety
/// `app` NULL or the application, `dir` NULL or a C string.
pub unsafe fn canvas_preview_show(app: *mut AppData, dir: *const c_char) -> Gboolean {
    if app.is_null() || (*app).preview_stack.is_null() || dir.is_null() {
        return FALSE;
    }
    let stack: gtk::Widget = from_glib_none((*app).preview_stack);
    let Some(stack) = stack.downcast_ref::<gtk::Stack>() else {
        return FALSE;
    };
    if canvas_preview_show_dir(stack, &c_path(dir)) {
        TRUE
    } else {
        FALSE
    }
}
