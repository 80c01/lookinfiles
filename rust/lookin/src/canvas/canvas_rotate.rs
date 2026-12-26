//! Shapes turned on the Canvas page (canvas/canvas_rotate.rs), as in
//! Excalidraw: a round handle above the shape selected alone turns it
//! around its centre while dragged; Shift keeps the angle to multiples of
//! 15 degrees. The handle is a child of the page surface, on top of the
//! blocks, turned with the shape; it follows it each frame while shown.

#![forbid(unsafe_code)]

use crate::canvas::canvas_geometry::{canvas_handle_angle, canvas_rotate_point};
use crate::canvas::canvas_page_private::*;
use crate::gettext::tr;
use crate::gtk_glue::adopt;
use crate::theme::theme::theme_add_css_str;
use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Weak;

const HANDLE_SIZE: i32 = 10; // the round handle
const HANDLE_GAP: f64 = 18.0; // from the top of the shape to the handle centre
const HANDLE_GRAB: f64 = 9.0; // the pointer this close to the centre grabs it

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css_str(".canvas-rotate { border-radius: 50%; border: 1px solid @focus_ring; background-color: @bg_view; }.canvas-rotate:hover { background-color: @focus_ring; }");
}

/// The shape the handle is for: rotatable, unlocked, selected alone
fn wanted(p: &CanvasPage) -> Option<CanvasItemRef> {
    if p.closed.get() || !p.has_dir() || p.tool.get() != CanvasTool::Select {
        return None;
    }
    let it = p.current_item()?;
    let frame = {
        let i = it.borrow();
        if !i.is_rotatable() || i.locked {
            return None;
        }
        i.frame_widget()
    };
    let sel = p.selection.borrow();
    if sel.len() > 1 || (sel.len() == 1 && Some(&sel[0]) != frame.as_ref()) {
        return None;
    }
    Some(it.clone())
}

fn handle_point(it: &CanvasItem) -> (f64, f64) {
    let mut x = it.x as f64 + it.w as f64 / 2.0;
    let mut y = it.y as f64 - HANDLE_GAP;
    canvas_rotate_point(it.x as f64 + it.w as f64 / 2.0, it.y as f64 + it.h as f64 / 2.0, it.angle, &mut x, &mut y);
    (x, y)
}

fn place(p: &CanvasPage, it: &CanvasItem) {
    let st = &p.ui().rotate;
    let fixed = p.surface();
    let surface: &gtk::Widget = fixed.upcast_ref();
    if st.handle.parent().as_ref() != Some(surface) {
        fixed.put(&st.handle, 0.0, 0.0);
    } else if st.handle.next_sibling().is_some() {
        st.handle.insert_before(surface, None::<&gtk::Widget>); // above the blocks
    }
    let (x, y) = handle_point(it);
    let half = HANDLE_SIZE as f64 / 2.0;
    let t = gtk::gsk::Transform::new().translate(&gtk::graphene::Point::new((x - half) as f32, (y - half) as f32));
    fixed.set_child_transform(&st.handle, Some(&t));
}

fn hide(st: &CanvasRotateState) {
    st.target.set(None);
    let tick = st.tick.borrow_mut().take();
    if let Some(tick) = tick {
        tick.remove();
    }
    if let Some(parent) = st.handle.parent().and_downcast::<gtk::Fixed>() {
        parent.remove(&st.handle);
    }
}

impl CanvasPage {
    /// The handle shown above the shape selected alone, else hidden
    pub fn update_rotate_handle(&self) {
        let st = &self.ui().rotate;
        let Some(it) = wanted(self) else {
            hide(st);
            return;
        };
        let frame = it.borrow().frame_widget();
        if st.target.upgrade() != frame {
            st.target.set(frame.as_ref());
        }
        place(self, &it.borrow());
        if st.tick.borrow().is_some() {
            return;
        }
        let weak: Weak<CanvasPage> = self.this.clone();
        let id = st.handle.add_tick_callback(move |_, _| {
            let Some(p) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let st = &p.ui().rotate;
            let it = wanted(&p);
            let target = st.target.upgrade();
            match it {
                Some(it) if target.is_some() && it.borrow().frame_widget() == target => {
                    place(&p, &it.borrow());
                    glib::ControlFlow::Continue
                }
                _ => {
                    // (removed by returning Break)
                    let _ = st.tick.borrow_mut().take();
                    if st.idle_hide.borrow().is_none() {
                        let weak = p.this.clone();
                        let id = glib::idle_add_local_once(move || {
                            if let Some(p) = weak.upgrade() {
                                let _ = p.ui().rotate.idle_hide.borrow_mut().take();
                                p.update_rotate_handle();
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

    pub fn hide_rotate_handle(&self) {
        hide(&self.ui().rotate);
    }

    /// The shape whose handle is at (x, y), page coordinates; None when none
    pub fn rotate_handle_at(&self, x: f64, y: f64) -> Option<CanvasItemRef> {
        let st = &self.ui().rotate;
        let target = st.target.upgrade()?;
        st.handle.parent()?;
        let it = CanvasItemRef::find(&target)?;
        if !wanted(self).is_some_and(|w| w == it) {
            return None;
        }
        let (hx, hy) = handle_point(&it.borrow());
        ((x - hx).hypot(y - hy) <= HANDLE_GRAB).then_some(it)
    }
}

impl Default for CanvasRotateState {
    /// The rotate handle of a new page
    fn default() -> CanvasRotateState {
        adopt();
        ensure_css();
        let handle = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        handle.add_css_class("canvas-rotate");
        handle.set_size_request(HANDLE_SIZE, HANDLE_SIZE);
        handle.set_cursor_from_name(Some("grab"));
        handle.set_tooltip_text(Some(&tr("Drag to Rotate (Shift: 15° Steps)")));
        CanvasRotateState {
            handle,
            target: glib::WeakRef::new(),
            tick: RefCell::new(None),
            idle_hide: RefCell::new(None),
        }
    }
}

impl Drop for CanvasRotateState {
    fn drop(&mut self) {
        let idle = self.idle_hide.borrow_mut().take();
        if let Some(id) = idle {
            id.remove();
        }
        hide(self);
    }
}

impl CanvasItem {
    /// Turn it towards (x, y), page coordinates; snap: 15 degree steps
    pub fn turn_to(&mut self, x: f64, y: f64, snap: bool) {
        if !self.is_rotatable() {
            return;
        }
        self.angle =
            canvas_handle_angle(self.x as f64 + self.w as f64 / 2.0, self.y as f64 + self.h as f64 / 2.0, x, y, snap);
        self.place();
    }
}
