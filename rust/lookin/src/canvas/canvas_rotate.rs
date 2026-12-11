//! Shapes turned on the Canvas page (src/canvas/canvas_rotate.h), as in
//! Excalidraw: a round handle above the shape selected alone turns it
//! around its centre while dragged; Shift keeps the angle to multiples of
//! 15 degrees. The handle is a child of the page surface, on top of the
//! blocks, turned with the shape; it follows it each frame while shown.
//!
//! Written on the C API of GTK, as the C was.

use crate::canvas::canvas_geometry::{canvas_handle_angle, canvas_rotate_point};
use crate::canvas::canvas_item::{canvas_item_of, canvas_item_place, canvas_item_rotatable};
use crate::canvas::canvas_page_private::*;
use crate::canvas::canvas_page::canvas_page_current_item;
use crate::gettext::tr;
use crate::glib::Gboolean;
use crate::gtk_glue::adopt;
use crate::theme::theme::theme_add_css;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::graphene::ffi::graphene_point_t;
use gtk4::gsk::ffi as gsk;
use std::cell::Cell;
use std::ffi::{c_uint, c_void};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;

const HANDLE_SIZE: i32 = 10; // the round handle
const HANDLE_GAP: f64 = 18.0; // from the top of the shape to the handle centre
const HANDLE_GRAB: f64 = 9.0; // the pointer this close to the centre grabs it

#[repr(C)]
pub struct CanvasRotateImpl {
    page: *mut CanvasPage,
    handle: *mut Widget, // referenced; on the surface while shown
    target: *mut Widget, // weak: the frame of the shape
    tick: c_uint,
    idle_hide: c_uint,
}

type Rotate = CanvasRotateImpl;

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    // SAFETY: a C string
    unsafe {
        theme_add_css(c".canvas-rotate { border-radius: 50%; border: 1px solid @focus_ring; background-color: @bg_view; }.canvas-rotate:hover { background-color: @focus_ring; }".as_ptr());
    }
}

/// The block that shows the handle: the current one, selected alone, not
/// locked, with the Select tool
unsafe fn wanted(r: *mut Rotate) -> *mut CanvasItem {
    let p = (*r).page;
    if (*p).closed != 0 || (*p).dir.is_null() || (*p).tool != CANVAS_TOOL_SELECT {
        return null_mut();
    }
    let it = canvas_page_current_item(p);
    if canvas_item_rotatable(it) == 0 || (*it).locked != 0 {
        return null_mut();
    }
    let sel = (*p).selection;
    if (*sel).len > 1 || ((*sel).len == 1 && ptr_index::<Widget>(sel, 0) != (*it).frame) {
        return null_mut();
    }
    it
}

/// Centre of the handle of it on the page
unsafe fn handle_point(it: *const CanvasItem) -> (f64, f64) {
    let mut x = (*it).x as f64 + (*it).w as f64 / 2.0;
    let mut y = (*it).y as f64 - HANDLE_GAP;
    canvas_rotate_point((*it).x as f64 + (*it).w as f64 / 2.0, (*it).y as f64 + (*it).h as f64 / 2.0, (*it).angle,
                        &mut x, &mut y);
    (x, y)
}

unsafe fn place(r: *mut Rotate, it: *const CanvasItem) {
    let surface = (*(*r).page).surface;
    if gtk::gtk_widget_get_parent((*r).handle) != surface {
        gtk::gtk_fixed_put(surface.cast(), (*r).handle, 0.0, 0.0);
    } else if !gtk::gtk_widget_get_next_sibling((*r).handle).is_null() {
        gtk::gtk_widget_insert_before((*r).handle, surface, null_mut()); // above the blocks
    }
    let (x, y) = handle_point(it);
    let half = HANDLE_SIZE as f64 / 2.0;
    let t = gsk::gsk_transform_translate(null_mut(), &graphene_point_t { x: (x - half) as f32, y: (y - half) as f32 });
    gtk::gtk_fixed_set_child_transform(surface.cast(), (*r).handle, t);
    gsk::gsk_transform_unref(t);
}

unsafe extern "C" fn on_idle_hide(data: *mut c_void) -> gl::gboolean {
    let r = data as *mut Rotate;
    (*r).idle_hide = 0;
    canvas_rotate_update(r);
    gl::G_SOURCE_REMOVE
}

/// Each frame while shown: the shape may move, turn, grow or be locked
unsafe extern "C" fn on_tick(_widget: *mut Widget, _clock: *mut gtk4::gdk::ffi::GdkFrameClock, data: *mut c_void)
                             -> gl::gboolean {
    let r = data as *mut Rotate;
    let it = wanted(r);
    if it.is_null() || (*r).target.is_null() || (*it).frame != (*r).target {
        // Not removed from the surface inside its own tick
        (*r).tick = 0;
        if (*r).idle_hide == 0 {
            (*r).idle_hide = gl::g_idle_add(Some(on_idle_hide), r.cast());
        }
        return gl::G_SOURCE_REMOVE;
    }
    place(r, it);
    gl::G_SOURCE_CONTINUE
}

unsafe fn clear_target(r: *mut Rotate) {
    if !(*r).target.is_null() {
        gobject::g_object_remove_weak_pointer((*r).target.cast(), std::ptr::addr_of_mut!((*r).target).cast());
        (*r).target = null_mut();
    }
}

/// Hide the handle (the blocks are about to be removed)
///
/// # Safety
/// `r` NULL or a handle.
#[no_mangle]
pub unsafe extern "C" fn canvas_rotate_hide(r: *mut Rotate) {
    if r.is_null() {
        return;
    }
    clear_target(r);
    if (*r).tick != 0 {
        gtk::gtk_widget_remove_tick_callback((*r).handle, (*r).tick);
    }
    (*r).tick = 0;
    let parent = gtk::gtk_widget_get_parent((*r).handle);
    if !parent.is_null() {
        gtk::gtk_fixed_remove(parent.cast(), (*r).handle);
    }
}

/// Show the handle over the current block if it can be turned, or hide it
///
/// # Safety
/// `r` NULL or a handle.
#[no_mangle]
pub unsafe extern "C" fn canvas_rotate_update(r: *mut Rotate) {
    if r.is_null() {
        return;
    }
    let it = wanted(r);
    if it.is_null() {
        canvas_rotate_hide(r);
        return;
    }
    // g_set_weak_pointer()
    if (*r).target != (*it).frame {
        clear_target(r);
        (*r).target = (*it).frame;
        gobject::g_object_add_weak_pointer((*r).target.cast(), std::ptr::addr_of_mut!((*r).target).cast());
    }
    place(r, it);
    if (*r).tick == 0 {
        (*r).tick = gtk::gtk_widget_add_tick_callback((*r).handle, Some(on_tick), r.cast(), None);
    }
}

/// The block whose handle is at (x, y) on the page, NULL if none
///
/// # Safety
/// `r` NULL or a handle.
#[no_mangle]
pub unsafe extern "C" fn canvas_rotate_handle_at(r: *mut Rotate, x: f64, y: f64) -> *mut CanvasItem {
    if r.is_null() || (*r).target.is_null() || gtk::gtk_widget_get_parent((*r).handle).is_null() {
        return null_mut();
    }
    let it = canvas_item_of((*r).target);
    if it.is_null() || it != wanted(r) {
        return null_mut();
    }
    let (hx, hy) = handle_point(it);
    if (x - hx).hypot(y - hy) <= HANDLE_GRAB {
        it
    } else {
        null_mut()
    }
}

/// Turn it so its handle points at (x, y); snap: multiples of 15 degrees
///
/// # Safety
/// `it` NULL or an item.
#[no_mangle]
pub unsafe extern "C" fn canvas_rotate_drag(it: *mut CanvasItem, x: f64, y: f64, snap: Gboolean) {
    if canvas_item_rotatable(it) == 0 {
        return;
    }
    (*it).angle =
        canvas_handle_angle((*it).x as f64 + (*it).w as f64 / 2.0, (*it).y as f64 + (*it).h as f64 / 2.0, x, y, snap);
    canvas_item_place(it);
}

/// # Safety
/// `p` the page.
#[no_mangle]
pub unsafe extern "C" fn canvas_rotate_new(p: *mut CanvasPage) -> *mut Rotate {
    adopt();
    ensure_css();
    let r = gl::g_malloc0(std::mem::size_of::<Rotate>()) as *mut Rotate;
    (*r).page = p;
    (*r).handle = gobject::g_object_ref_sink(gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0).cast()).cast();
    gtk::gtk_widget_add_css_class((*r).handle, c"canvas-rotate".as_ptr());
    gtk::gtk_widget_set_size_request((*r).handle, HANDLE_SIZE, HANDLE_SIZE);
    gtk::gtk_widget_set_cursor_from_name((*r).handle, c"grab".as_ptr());
    gtk::gtk_widget_set_tooltip_text((*r).handle, tr("Drag to Rotate (Shift: 15° Steps)").as_ptr());
    r
}

/// # Safety
/// `r` NULL or a handle, not used after.
#[no_mangle]
pub unsafe extern "C" fn canvas_rotate_free(r: *mut Rotate) {
    if r.is_null() {
        return;
    }
    if (*r).idle_hide != 0 {
        gl::g_source_remove((*r).idle_hide);
    }
    canvas_rotate_hide(r);
    gobject::g_object_unref((*r).handle.cast());
    gl::g_free(r.cast());
}
