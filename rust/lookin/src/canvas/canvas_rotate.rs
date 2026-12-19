//! Shapes turned on the Canvas page (canvas/canvas_rotate.rs), as in
//! Excalidraw: a round handle above the shape selected alone turns it
//! around its centre while dragged; Shift keeps the angle to multiples of
//! 15 degrees. The handle is a child of the page surface, on top of the
//! blocks, turned with the shape; it follows it each frame while shown.

use crate::canvas::canvas_geometry::{canvas_handle_angle, canvas_rotate_point};
use crate::canvas::canvas_item::{canvas_item_find, canvas_item_place_of, canvas_item_rotatable};
use crate::canvas::canvas_page::canvas_page_current_item;
use crate::canvas::canvas_page_private::*;
use crate::gettext::tr;
use crate::glib::Gboolean;
use crate::gtk_glue::adopt;
use crate::theme::theme::theme_add_css_str;
use gtk4 as gtk;
use gtk4::glib;
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ptr::null_mut;
use std::rc::{Rc, Weak};

const HANDLE_SIZE: i32 = 10; // the round handle
const HANDLE_GAP: f64 = 18.0; // from the top of the shape to the handle centre
const HANDLE_GRAB: f64 = 9.0; // the pointer this close to the centre grabs it

struct State {
    page: *mut CanvasPage,
    handle: gtk::Box,                  // on the surface while shown
    target: glib::WeakRef<gtk::Widget>, // the frame of the shape
    tick: RefCell<Option<gtk::TickCallbackId>>,
    idle_hide: RefCell<Option<glib::SourceId>>,
}

/// The rotate handle of a page (the page holds it as a CanvasRotate)
pub struct CanvasRotateImpl(Rc<State>);

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css_str(c".canvas-rotate { border-radius: 50%; border: 1px solid @focus_ring; background-color: @bg_view; }.canvas-rotate:hover { background-color: @focus_ring; }");
}

/// The shape the handle is for: rotatable, unlocked, selected alone
fn wanted(st: &State) -> *mut CanvasItem {
    let p = st.page;
    // SAFETY: the page outlives its handle; its selection holds frames
    unsafe {
        if (*p).closed != 0 || (*p).dir.is_null() || (*p).tool != CANVAS_TOOL_SELECT {
            return null_mut();
        }
        let it = canvas_page_current_item(p);
        if canvas_item_rotatable(it) == 0 || (*it).locked != 0 {
            return null_mut();
        }
        let sel = &(*p).selection;
        if sel.len() > 1 || (sel.len() == 1 && gtk::glib::object::ObjectType::as_ptr(&sel[0]) != (*it).frame) {
            return null_mut();
        }
        it
    }
}

fn handle_point(it: &CanvasItem) -> (f64, f64) {
    let mut x = it.x as f64 + it.w as f64 / 2.0;
    let mut y = it.y as f64 - HANDLE_GAP;
    canvas_rotate_point(it.x as f64 + it.w as f64 / 2.0, it.y as f64 + it.h as f64 / 2.0, it.angle, &mut x, &mut y);
    (x, y)
}

fn place(st: &State, it: &CanvasItem) {
    // SAFETY: the page outlives its handle, its surface a GtkFixed
    let surface: gtk::Widget = unsafe { from_glib_none((*st.page).surface) };
    let Some(fixed) = surface.downcast_ref::<gtk::Fixed>() else {
        return;
    };
    if st.handle.parent().as_ref() != Some(&surface) {
        fixed.put(&st.handle, 0.0, 0.0);
    } else if st.handle.next_sibling().is_some() {
        st.handle.insert_before(&surface, None::<&gtk::Widget>); // above the blocks
    }
    let (x, y) = handle_point(it);
    let half = HANDLE_SIZE as f64 / 2.0;
    let t = gtk::gsk::Transform::new().translate(&gtk::graphene::Point::new((x - half) as f32, (y - half) as f32));
    fixed.set_child_transform(&st.handle, Some(&t));
}

fn hide(st: &State) {
    st.target.set(None);
    let tick = st.tick.borrow_mut().take();
    if let Some(tick) = tick {
        tick.remove();
    }
    if let Some(parent) = st.handle.parent().and_downcast::<gtk::Fixed>() {
        parent.remove(&st.handle);
    }
}

fn update(st: &Rc<State>) {
    // SAFETY: the item of a frame on the page
    let Some(it) = (unsafe { wanted(st).as_ref() }) else {
        hide(st);
        return;
    };
    let frame = it.frame_widget();
    if st.target.upgrade() != frame {
        st.target.set(frame.as_ref());
    }
    place(st, it);
    if st.tick.borrow().is_none() {
        let weak: Weak<State> = Rc::downgrade(st);
        let id = st.handle.add_tick_callback(move |_, _| {
            let Some(st) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            // SAFETY: as above
            let it = unsafe { wanted(&st).as_ref() };
            let target = st.target.upgrade();
            match it {
                Some(it) if target.is_some() && it.frame_widget() == target => {
                    place(&st, it);
                    glib::ControlFlow::Continue
                }
                _ => {
                    // (removed by returning Break)
                    let _ = st.tick.borrow_mut().take();
                    if st.idle_hide.borrow().is_none() {
                        let weak = Rc::downgrade(&st);
                        let id = glib::idle_add_local_once(move || {
                            if let Some(st) = weak.upgrade() {
                                let _ = st.idle_hide.borrow_mut().take();
                                update(&st);
                            }
                        });
                        *st.idle_hide.borrow_mut() = Some(id);
                    }
                    glib::ControlFlow::Break
                }
            }
        });
        *st.tick.borrow_mut() = Some(id);
    }
}

/// # Safety
/// `r` NULL or a handle of canvas_rotate_new().
pub unsafe fn canvas_rotate_hide(r: *mut CanvasRotateImpl) {
    if let Some(r) = r.as_ref() {
        hide(&r.0);
    }
}

/// The handle shown above the shape selected alone, else hidden
///
/// # Safety
/// `r` NULL or a handle of canvas_rotate_new().
pub unsafe fn canvas_rotate_update(r: *mut CanvasRotateImpl) {
    if let Some(r) = r.as_ref() {
        update(&r.0);
    }
}

/// The shape whose handle is at (x, y), page coordinates; NULL when none
///
/// # Safety
/// `r` NULL or a handle of canvas_rotate_new().
pub unsafe fn canvas_rotate_handle_at(r: *mut CanvasRotateImpl, x: f64, y: f64) -> *mut CanvasItem {
    let Some(st) = r.as_ref().map(|r| &r.0) else {
        return null_mut();
    };
    let Some(target) = st.target.upgrade() else {
        return null_mut();
    };
    if st.handle.parent().is_none() {
        return null_mut();
    }
    let Some(it) = canvas_item_find(&target) else {
        return null_mut();
    };
    let it: *mut CanvasItem = it;
    if it != wanted(st) {
        return null_mut();
    }
    let (hx, hy) = handle_point(&*it);
    if (x - hx).hypot(y - hy) <= HANDLE_GRAB {
        it
    } else {
        null_mut()
    }
}

/// Turn it towards (x, y), page coordinates; snap: 15 degree steps
///
/// # Safety
/// `it` NULL or an item.
pub unsafe fn canvas_rotate_drag(it: *mut CanvasItem, x: f64, y: f64, snap: Gboolean) {
    if canvas_item_rotatable(it) == 0 {
        return;
    }
    let it = &mut *it;
    it.angle = canvas_handle_angle(it.x as f64 + it.w as f64 / 2.0, it.y as f64 + it.h as f64 / 2.0, x, y, snap != 0);
    canvas_item_place_of(it);
}

/// The handle of page p (free it with canvas_rotate_free())
pub fn canvas_rotate_new(p: *mut CanvasPage) -> *mut CanvasRotateImpl {
    adopt();
    ensure_css();
    let handle = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    handle.add_css_class("canvas-rotate");
    handle.set_size_request(HANDLE_SIZE, HANDLE_SIZE);
    handle.set_cursor_from_name(Some("grab"));
    handle.set_tooltip_text(Some(&tr("Drag to Rotate (Shift: 15° Steps)").to_string_lossy()));
    let st = State { page: p, handle, target: glib::WeakRef::new(), tick: RefCell::new(None),
                      idle_hide: RefCell::new(None) };
    Box::into_raw(Box::new(CanvasRotateImpl(Rc::new(st))))
}

/// # Safety
/// NULL or a handle of canvas_rotate_new(), not used after.
pub unsafe fn canvas_rotate_free(r: *mut CanvasRotateImpl) {
    if r.is_null() {
        return;
    }
    let r = Box::from_raw(r);
    let idle = r.0.idle_hide.borrow_mut().take();
    if let Some(id) = idle {
        id.remove();
    }
    hide(&r.0);
}
