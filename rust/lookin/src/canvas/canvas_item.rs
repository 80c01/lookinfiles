//! A block of the Canvas page (canvas/canvas_item.rs): its frame on
//! the page's surface (grip, resize handles) around a text view, a picture,
//! a shape (with its label) or a table; its document block back.
//!
//! The item is Rust data owned by its frame (dropped with it); the page
//! and its parts reach it through a pointer (canvas_item_of()).

use crate::canvas::canvas_crop::canvas_draw_cropped_image;
use crate::canvas::canvas_doc::{canvas_doc_angle, CanvasBlock, CanvasDoc};
use crate::canvas::canvas_geometry::{canvas_rotated_bounds, CanvasRect};
use crate::canvas::canvas_page_private::*;
use crate::canvas::canvas_rough_draw::{canvas_rough_draw_line_handles, canvas_rough_draw_shape, RoughShape};
use crate::canvas::canvas_table::{canvas_table_block, canvas_table_widget_new};
use crate::canvas::canvas_text::{
    canvas_text_apply_styles, canvas_text_click_checkbox, canvas_text_ensure_tags, canvas_text_styles_at,
};
use crate::gettext::tr;
use crate::glib::Gboolean;
use crate::gtk_glue::{adopt, rust_data, set_rust_data};
use gtk4 as gtk;
use gtk4::glib;
use gtk4::glib::translate::ToGlibPtr;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::rc::{Rc, Weak};

pub use crate::canvas::canvas_page_private::{CANVAS_SELECTED_CLASS, MIN_IMAGE_SIZE, MIN_SHAPE_SIZE, MIN_TEXT_WIDTH};

/// The key of the item on its frame (see canvas_item_attach())
const ITEM_DATA: &str = "canvas-item";
const LABEL_FIT_FRAMES: c_int = 10;

/// The item of its frame, or of the frame holding w; None when none
pub fn canvas_item_find(w: &gtk::Widget) -> Option<CanvasItemRef> {
    let mut w = Some(w.clone());
    while let Some(c) = w {
        if let Some(it) = rust_data::<_, RefCell<CanvasItem>>(&c, ITEM_DATA) {
            return Some(it);
        }
        w = c.parent();
    }
    None
}

/// Give item to frame, which owns it from now on (dropped with it)
pub fn canvas_item_attach(frame: &gtk::Widget, item: CanvasItem) -> CanvasItemRef {
    item.frame.set(Some(frame));
    let it = Rc::new(RefCell::new(item));
    set_rust_data(frame, ITEM_DATA, it.clone());
    it
}

/// Its frame focused
pub fn canvas_item_select(it: &CanvasItemRef) {
    let frame = it.borrow().frame_widget();
    let Some(frame) = frame else {
        return;
    };
    if let Some(root) = frame.root() {
        root.set_focus(Some(&frame));
    }
}

/// Type in it: a text box, or the label of a shape
pub fn canvas_item_edit(it: &CanvasItemRef) {
    let (kind, content, label) = {
        let i = it.borrow();
        (i.kind, i.content_widget(), i.label.clone())
    };
    if let (CANVAS_BLOCK_TEXT, Some(content)) = (kind, content) {
        content.grab_focus();
    } else if let Some(label) = label {
        label.set_visible(true);
        label.set_can_target(true);
        label.grab_focus();
    } else {
        canvas_item_select(it);
    }
}

fn clear_selection_in(w: &gtk::Widget) {
    if let Some(view) = w.downcast_ref::<gtk::TextView>() {
        let buf = view.buffer();
        let at = buf.iter_at_mark(&buf.get_insert());
        if buf.has_selection() {
            buf.select_range(&at, &at);
        }
        return;
    }
    if let Some(e) = w.dynamic_cast_ref::<gtk::Editable>() {
        if e.selection_bounds().is_some() {
            let pos = e.position();
            e.select_region(pos, pos);
        }
        return;
    }
    let mut c = w.first_child();
    while let Some(w) = c {
        clear_selection_in(&w);
        c = w.next_sibling();
    }
}

/// No text selected in it any more (it left the selection)
pub fn canvas_item_clear_text_selection(it: &CanvasItemRef) {
    let frame = it.borrow().frame_widget();
    if let Some(frame) = frame {
        clear_selection_in(&frame);
    }
}

fn rotatable(i: &CanvasItem) -> bool {
    i.kind == CANVAS_BLOCK_SHAPE
        && matches!(
            i.shape_type,
            CANVAS_SHAPE_RECT | CANVAS_SHAPE_ROUND_RECT | CANVAS_SHAPE_ELLIPSE | CANVAS_SHAPE_DIAMOND
        )
}

/// A rectangle, an ellipse or a diamond: it can be turned
pub fn canvas_item_rotatable(i: &CanvasItem) -> bool {
    rotatable(i)
}

/// Box holding the block on the page, turned if it is
pub fn canvas_item_bounds_of(i: &CanvasItem) -> CanvasRect {
    let mut b = CanvasRect { x: i.x, y: i.y, w: i.w, h: i.h };
    if let Some(frame) = i.frame_widget() {
        b.w = b.w.max(frame.width());
        b.h = b.h.max(frame.height());
    }
    canvas_rotated_bounds(&b, if rotatable(i) { i.angle } else { 0.0 })
}

/// Box holding the block on the page, turned if it is
pub fn canvas_item_bounds(it: &CanvasItemRef) -> CanvasRect {
    canvas_item_bounds_of(&it.borrow())
}

/// Its box: x, y and its size, at least its frame's
pub fn canvas_item_box(i: &CanvasItem) -> CanvasRect {
    let (fw, fh) = i.frame_widget().map_or((0, 0), |f| (f.width(), f.height()));
    CanvasRect { x: i.x, y: i.y, w: i.w.max(fw), h: i.h.max(fh) }
}

/// The height of its frame (0 without one)
pub fn canvas_item_frame_height(i: &CanvasItem) -> c_int {
    i.frame_widget().map_or(0, |f| f.height())
}

/// Its frame put at (x, y) with its size, turned by angle around its centre
pub fn canvas_item_place_of(i: &mut CanvasItem) {
    let Some(frame) = i.frame_widget() else {
        return;
    };
    i.x = i.x.max(0);
    i.y = i.y.max(0);
    if let Some(surface) = frame.parent().and_downcast::<gtk::Fixed>() {
        if i.angle != 0.0 && rotatable(i) {
            // Turned around the centre of its box (x, y, w, h)
            let cx = i.w as f32 / 2.0;
            let cy = i.h as f32 / 2.0;
            let t = gtk::gsk::Transform::new()
                .translate(&gtk::graphene::Point::new(i.x as f32 + cx, i.y as f32 + cy))
                .rotate(i.angle as f32)
                .translate(&gtk::graphene::Point::new(-cx, -cy));
            surface.set_child_transform(&frame, Some(&t));
        } else {
            surface.move_(&frame, i.x as f64, i.y as f64);
        }
    }
    if i.kind == CANVAS_BLOCK_TEXT {
        frame.set_size_request(i.w, -1);
    } else if i.kind == CANVAS_BLOCK_TABLE {
        frame.set_size_request(i.w, i.h);
    } else if let Some(content) = i.content_widget() {
        content.set_size_request(i.w, i.h);
    }
}

/// Its frame put at (x, y) with its size, turned by angle around its centre
pub fn canvas_item_place(it: &CanvasItemRef) {
    canvas_item_place_of(&mut it.borrow_mut());
}

fn is_line(i: &CanvasItem) -> bool {
    i.kind == CANVAS_BLOCK_SHAPE && (i.shape_type == CANVAS_SHAPE_LINE || i.shape_type == CANVAS_SHAPE_ARROW)
}

/// Cursor of the resize handle on side (sx, sy)
fn side_cursor(sx: c_int, sy: c_int) -> &'static str {
    if sx == 0 {
        return "ns-resize";
    }
    if sy == 0 {
        return "ew-resize";
    }
    if sx == sy {
        "nwse-resize"
    } else {
        "nesw-resize"
    }
}

fn align_side(a: gtk::Align) -> c_int {
    match a {
        gtk::Align::Start => -1,
        gtk::Align::End => 1,
        _ => 0,
    }
}

/// The side (sx, sy) of w when it is a resize handle of a block
pub fn canvas_item_handle_side(w: &gtk::Widget) -> Option<(c_int, c_int)> {
    w.has_css_class("canvas-corner").then(|| (align_side(w.halign()), align_side(w.valign())))
}

/// w is the grip of a block (the bar above it that moves it)
pub fn canvas_item_is_grip(w: &gtk::Widget) -> bool {
    w.has_css_class("canvas-grip")
}

/// Cursors of the grip, the resize handles and a shape or picture: none
/// when locked
fn set_cursors(w: &gtk::Widget, i: &CanvasItem) {
    let locked = i.locked != 0;
    let content = i.content_widget();
    let mut c = w.first_child();
    while let Some(w) = c {
        if canvas_item_is_grip(&w) {
            w.set_cursor_from_name(if locked { None } else { Some("move") });
        } else if let Some((sx, sy)) = canvas_item_handle_side(&w) {
            w.set_cursor_from_name(if locked { None } else { Some(side_cursor(sx, sy)) });
        } else if Some(&w) == content.as_ref() && (i.kind == CANVAS_BLOCK_SHAPE || i.kind == CANVAS_BLOCK_IMAGE) {
            // A line: set as the pointer moves over it (canvas_line.c)
            if !is_line(i) {
                w.set_cursor_from_name(if locked { None } else { Some("move") });
            }
        } else if w.is::<gtk::Box>() || w.is::<gtk::Overlay>() {
            set_cursors(&w, i);
        }
        c = w.next_sibling();
    }
}

/// Lock it in place (its grip and corner hidden), or unlock it
pub fn canvas_item_set_locked(it: &CanvasItemRef, locked: bool) {
    let locked = locked as Gboolean;
    let frame = {
        let mut i = it.borrow_mut();
        let Some(frame) = i.frame_widget() else {
            return;
        };
        if i.locked != locked {
            i.locked = locked;
            set_cursors(&frame, &i);
            redraw_content(&i);
        }
        frame
    };
    if locked != 0 {
        frame.add_css_class("canvas-locked");
    } else {
        frame.remove_css_class("canvas-locked");
    }
}

/// The note moved to dir: pictures are read from there
pub fn canvas_item_set_dir(it: &CanvasItemRef, dir: Option<&std::path::Path>) {
    let mut i = it.borrow_mut();
    if i.kind != CANVAS_BLOCK_IMAGE || i.frame_widget().is_none() {
        return;
    }
    i.dir = dir.map(std::path::Path::to_path_buf);
    redraw_content(&i);
}

/// The page told the block changed (no borrow of it held meanwhile)
fn trigger_notify(it: &Weak<RefCell<CanvasItem>>) {
    let f = it.upgrade().and_then(|it| it.try_borrow().ok().and_then(|i| i.on_change.clone()));
    if let Some(f) = f {
        f();
    }
}

fn add_resize_handle(overlay: &gtk::Overlay, sx: c_int, sy: c_int) {
    let aligns = [gtk::Align::Start, gtk::Align::Center, gtk::Align::End];
    let handle = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    handle.add_css_class("canvas-corner");
    handle.set_halign(aligns[(sx + 1) as usize]);
    handle.set_valign(aligns[(sy + 1) as usize]);
    handle.set_cursor_from_name(Some(side_cursor(sx, sy)));
    handle.set_tooltip_text(Some(&tr("Drag to Resize").to_string_lossy()));
    overlay.add_overlay(&handle);
}

/// The frame of a new item on surface, around content; the item, owned by
/// the frame
fn item_base_new(
    page: Weak<CanvasPage>,
    surface: &gtk::Fixed,
    kind: c_int,
    content: Option<&gtk::Widget>,
    on_change: CanvasItemNotify,
) -> CanvasItemRef {
    let mut it = CanvasItem::new(page, kind);
    it.content = content.cloned();
    it.on_change = on_change;

    let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
    frame.add_css_class("canvas-block");
    frame.set_focusable(true);
    // A shape is moved by dragging it: no bar above it
    if kind != CANVAS_BLOCK_SHAPE {
        let grip = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        grip.add_css_class("canvas-grip");
        grip.set_cursor_from_name(Some("move"));
        grip.set_tooltip_text(Some(&tr("Drag to Move (Esc, then Arrows)").to_string_lossy()));
        frame.append(&grip);
    }

    let overlay = gtk::Overlay::new();
    if let Some(content) = content {
        overlay.set_child(Some(content));
    }
    // A shape: a handle on each corner and side; the others: bottom-right
    for sy in -1..=1 {
        for sx in -1..=1 {
            if (sx != 0 || sy != 0) && (kind == CANVAS_BLOCK_SHAPE || (sx == 1 && sy == 1)) {
                add_resize_handle(&overlay, sx, sy);
            }
        }
    }
    frame.append(&overlay);

    let it = canvas_item_attach(frame.upcast_ref(), it);
    surface.put(&frame, 0.0, 0.0);
    it
}

/// The text view of a text box with its lines centred, or left-aligned
fn set_view_centered(view: &gtk::TextView, centered: bool) {
    view.set_justification(if centered { gtk::Justification::Center } else { gtk::Justification::Left });
}

fn text_view(i: &CanvasItem) -> Option<gtk::TextView> {
    if i.kind != CANVAS_BLOCK_TEXT {
        return None;
    }
    i.content_widget().and_downcast()
}

/// A text box with its lines centred (true), or left-aligned
pub fn canvas_item_centered(i: &CanvasItem) -> bool {
    text_view(i).is_some_and(|v| v.justification() == gtk::Justification::Center)
}

pub fn canvas_item_set_centered(i: &CanvasItem, centered: bool) {
    if let Some(view) = text_view(i) {
        set_view_centered(&view, centered);
    }
}

/// Text typed in a text box takes the styles of the text before it, with
/// the styles toggled since the cursor moved (pending) switched
fn watch_buffer(it: &Weak<RefCell<CanvasItem>>, buf: &gtk::TextBuffer) {
    let w = it.clone();
    buf.connect_insert_text(move |_, _, _| {
        if let Some(mut i) = w.upgrade().as_ref().and_then(|it| it.try_borrow_mut().ok()) {
            i.insert_styles = i.pending;
            i.pending = 0;
        }
    });
    let w = it.clone();
    buf.connect_local("insert-text", true, move |args| {
        let buffer = args[0].get::<gtk::TextBuffer>().ok()?;
        let location = args[1].get::<gtk::TextIter>().ok()?;
        let text = args[2].get::<&str>().ok()?;
        let len = args[3].get::<i32>().ok()?;
        let end = location.offset();
        let inserted = if len < 0 { text } else { text.get(..len as usize).unwrap_or(text) };
        let start = end - inserted.chars().count() as c_int;
        let mut styles = 0;
        if start > 0 {
            let prev = buffer.iter_at_offset(start - 1);
            if prev.char() != '\n' {
                styles = canvas_text_styles_at(&buffer, &prev);
            }
        }
        if let Some(mut i) = w.upgrade().as_ref().and_then(|it| it.try_borrow_mut().ok()) {
            styles ^= i.insert_styles;
            i.insert_styles = 0;
        }
        if styles != 0 {
            canvas_text_apply_styles(&buffer, start, end, styles);
        }
        // The caller's iterator made valid again, at the end of the text
        let fresh = buffer.iter_at_offset(end);
        // SAFETY: the signal's iterator, passed by reference (static scope):
        // written in place as the C handler did
        unsafe {
            let at = glib::gobject_ffi::g_value_get_boxed(args[1].to_glib_none().0) as *mut gtk::ffi::GtkTextIter;
            if !at.is_null() {
                *at = *fresh.to_glib_none().0;
            }
        }
        None
    });
    let w = it.clone();
    buf.connect_mark_set(move |buffer, _, mark| {
        if *mark == buffer.get_insert() {
            if let Some(mut i) = w.upgrade().as_ref().and_then(|it| it.try_borrow_mut().ok()) {
                i.pending = 0;
            }
        }
    });
    let w = it.clone();
    buf.connect_changed(move |_| trigger_notify(&w));
    for signal in ["apply-tag", "remove-tag"] {
        let w = it.clone();
        buf.connect_local(signal, true, move |_| {
            trigger_notify(&w);
            None
        });
    }
}

fn add_text(
    page: Weak<CanvasPage>,
    surface: &gtk::Fixed,
    b: &CanvasBlock,
    on_change: CanvasItemNotify,
) -> CanvasItemRef {
    let view = gtk::TextView::new();
    view.add_css_class("canvas-text");
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.set_accepts_tab(false);
    set_view_centered(&view, b.centered);
    let it = item_base_new(page, surface, CANVAS_BLOCK_TEXT, Some(view.upcast_ref()), on_change);
    let buffer = view.buffer();
    {
        let mut i = it.borrow_mut();
        i.buffer = Some(buffer.clone());
        i.x = b.x;
        i.y = b.y;
        i.w = b.w.max(MIN_TEXT_WIDTH);
    }
    canvas_text_ensure_tags(&buffer);
    buffer.set_text(&b.text);
    for r in &b.runs {
        canvas_text_apply_styles(&buffer, r.start, r.end, r.styles);
    }
    let weak = Rc::downgrade(&it);
    watch_buffer(&weak, &buffer);

    let click = gtk::GestureClick::new();
    click.connect_pressed(move |gesture, _, x, y| {
        let Some(view) = gesture.widget().and_downcast::<gtk::TextView>() else {
            return;
        };
        if canvas_text_click_checkbox(&view, x, y) {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            trigger_notify(&weak);
        }
    });
    view.add_controller(click);

    canvas_item_place(&it);
    it
}

fn draw_image(i: &CanvasItem, cr: &gtk::cairo::Context, width: c_int, height: c_int) {
    let Some(dir) = &i.dir else {
        return;
    };
    let full = dir.join(&i.src);
    let cx = if i.crop_w > 0.0 { i.crop_x } else { 0.0 };
    let cy = if i.crop_h > 0.0 { i.crop_y } else { 0.0 };
    let cw = if i.crop_w > 0.0 { i.crop_w } else { 1.0 };
    let ch = if i.crop_h > 0.0 { i.crop_h } else { 1.0 };
    canvas_draw_cropped_image(cr, &full, cx, cy, cw, ch, width, height);
}

/// The draw function of the item's own area
fn set_draw(area: &gtk::DrawingArea, it: &CanvasItemRef, draw: fn(&CanvasItem, &gtk::cairo::Context, c_int, c_int)) {
    let weak = Rc::downgrade(it);
    area.set_draw_func(move |_, cr, width, height| {
        if let Some(i) = weak.upgrade().as_ref().and_then(|it| it.try_borrow().ok()) {
            draw(&i, cr, width, height);
        }
    });
}

fn add_image(
    page: Weak<CanvasPage>,
    surface: &gtk::Fixed,
    dir: Option<&std::path::Path>,
    b: &CanvasBlock,
    on_change: CanvasItemNotify,
) -> CanvasItemRef {
    let area = gtk::DrawingArea::new();
    area.set_cursor_from_name(Some("move"));
    let it = item_base_new(page, surface, CANVAS_BLOCK_IMAGE, Some(area.upcast_ref()), on_change);
    {
        let mut i = it.borrow_mut();
        i.dir = dir.map(std::path::Path::to_path_buf);
        i.src = b.src.clone();
        i.crop_x = b.crop_x;
        i.crop_y = b.crop_y;
        i.crop_w = if b.crop_w > 0.0 { b.crop_w } else { 1.0 };
        i.crop_h = if b.crop_h > 0.0 { b.crop_h } else { 1.0 };
        i.x = b.x;
        i.y = b.y;
        i.w = b.w.max(MIN_IMAGE_SIZE);
        i.h = b.h.max(MIN_IMAGE_SIZE);
        i.aspect = i.w as f64 / i.h as f64;
    }
    set_draw(&area, &it, draw_image);
    canvas_item_place(&it);
    it
}

/// Draws from the item's own fields: the block it was made from is gone
fn draw_shape(i: &CanvasItem, cr: &gtk::cairo::Context, width: c_int, height: c_int) {
    let view = RoughShape {
        kind: CANVAS_BLOCK_SHAPE,
        shape_type: i.shape_type,
        stroke_color: i.stroke_color.as_bytes(),
        fill_style: i.fill_style,
        stroke_width: i.stroke_width,
        rough: i.rough != 0,
        points: &i.points,
    };
    canvas_rough_draw_shape(cr, &view, width, height);
    // A selected line or arrow: its handles instead of a frame
    let Some(frame) = i.frame_widget() else {
        return;
    };
    if is_line(i) && i.locked == 0 && (frame.has_focus() || frame.has_css_class(CANVAS_SELECTED_CLASS)) {
        canvas_rough_draw_line_handles(cr, view.points, width, height, i.active_point);
    }
}

fn redraw_content(i: &CanvasItem) {
    if let Some(content) = i.content_widget() {
        content.queue_draw();
    }
}

/// A line or an arrow: picked on its stroke, its handles drawn when it is
/// selected (canvas_line.c), so no frame, no resize corner
fn make_line(it: &CanvasItemRef) {
    let (Some(frame), Some(content)) = ({
        let i = it.borrow();
        (i.frame_widget(), i.content_widget())
    }) else {
        return;
    };
    frame.add_css_class("canvas-line");
    content.set_cursor(None);
    if let Some(overlay) = content.parent() {
        let mut c = overlay.first_child();
        while let Some(w) = c {
            if canvas_item_handle_side(&w).is_some() {
                w.set_visible(false);
            }
            c = w.next_sibling();
        }
    }
    let focus = gtk::EventControllerFocus::new();
    focus.connect_enter(glib::clone!(
        #[weak]
        content,
        move |_| content.queue_draw()
    ));
    let weak = Rc::downgrade(it);
    focus.connect_leave(glib::clone!(
        #[weak]
        content,
        move |_| {
            // The line lost the focus: no point picked any more
            if let Some(mut i) = weak.upgrade().as_ref().and_then(|it| it.try_borrow_mut().ok()) {
                i.active_point = -1;
            }
            content.queue_draw();
        }
    ));
    frame.add_controller(focus);
    frame.connect_notify_local(
        Some("css-classes"),
        glib::clone!(
            #[weak]
            content,
            move |_, _| content.queue_draw()
        ),
    );
}

/// hit (a widget picked on the page) is in the label being typed in
pub fn canvas_item_in_label(i: &CanvasItem, hit: Option<&gtk::Widget>) -> bool {
    let (Some(label), Some(hit)) = (i.label.as_ref(), hit) else {
        return false;
    };
    label.has_focus() && (hit == label.upcast_ref::<gtk::Widget>() || hit.is_ancestor(label))
}

/// Label of a shape; None when it has none or it is empty
pub fn canvas_item_label(i: &CanvasItem) -> Option<String> {
    let buf = i.label.as_ref()?.buffer();
    let (s, e) = buf.bounds();
    let text = buf.text(&s, &e, false);
    (!text.is_empty()).then(|| text.to_string())
}

/// A text view first laid out at height 0 never asks for its text height
/// again: once shown, it is laid out again until it has that height (at
/// most a few frames, the height may be cut to the shape's)
fn fit_label_on_map(view: &gtk::TextView) {
    view.connect_map(|view| {
        let frames = Rc::new(Cell::new(0));
        view.add_tick_callback(move |view, _| {
            frames.set(frames.get() + 1);
            let width = view.width();
            if width <= 0 {
                return if frames.get() < LABEL_FIT_FRAMES {
                    glib::ControlFlow::Continue
                } else {
                    glib::ControlFlow::Break
                };
            }
            let (_, nat, _, _) = view.measure(gtk::Orientation::Vertical, width);
            if nat == view.height() || frames.get() >= LABEL_FIT_FRAMES {
                return glib::ControlFlow::Break;
            }
            view.queue_resize();
            glib::ControlFlow::Continue
        });
    });
}

/// The label of a shape, centred over it (shown once it has text)
fn add_label(it: &CanvasItemRef, text: &str) {
    let view = gtk::TextView::new();
    view.add_css_class("canvas-shape-label");
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.set_justification(gtk::Justification::Center);
    view.set_accepts_tab(false);
    view.set_halign(gtk::Align::Fill);
    view.set_valign(gtk::Align::Center);
    view.set_margin_start(8);
    view.set_margin_end(8);
    view.set_can_target(false);
    view.buffer().set_text(text);
    view.set_visible(!text.is_empty());
    let weak = Rc::downgrade(it);
    view.buffer().connect_changed(move |_| trigger_notify(&weak));
    fit_label_on_map(&view);
    let focus = gtk::EventControllerFocus::new();
    // Typing done: an empty label goes away; the pointer moves the shape again
    focus.connect_leave(|ctrl| {
        let Some(label) = ctrl.widget().and_downcast::<gtk::TextView>() else {
            return;
        };
        label.set_can_target(false);
        if label.buffer().char_count() == 0 {
            label.set_visible(false);
        }
    });
    view.add_controller(focus);
    let mut i = it.borrow_mut();
    // Under the resize handles: right above the shape
    if let Some(content) = i.content_widget() {
        if let Some(overlay) = content.parent().and_downcast::<gtk::Overlay>() {
            overlay.add_overlay(&view);
            view.insert_after(&overlay, Some(&content));
        }
    }
    i.label = Some(view);
}

fn add_shape(
    page: Weak<CanvasPage>,
    surface: &gtk::Fixed,
    b: &CanvasBlock,
    on_change: CanvasItemNotify,
) -> CanvasItemRef {
    let area = gtk::DrawingArea::new();
    area.set_cursor_from_name(Some("move"));
    let it = item_base_new(page, surface, CANVAS_BLOCK_SHAPE, Some(area.upcast_ref()), on_change);
    let line = {
        let mut i = it.borrow_mut();
        i.shape_type = b.shape_type;
        i.stroke_color = if b.stroke_color.is_empty() { "fg".to_string() } else { b.stroke_color.clone() };
        i.fill_style = b.fill_style;
        i.stroke_width = if b.stroke_width > 0 { b.stroke_width } else { 2 };
        i.rough = b.rough as Gboolean;
        i.points = b.points.clone();
        i.x = b.x;
        i.y = b.y;
        i.w = b.w.max(MIN_SHAPE_SIZE);
        i.h = b.h.max(MIN_SHAPE_SIZE);
        i.aspect = i.w as f64 / i.h as f64;
        if rotatable(&i) {
            i.angle = canvas_doc_angle(b.angle);
        }
        is_line(&i)
    };
    set_draw(&area, &it, draw_shape);
    if line {
        make_line(&it);
    } else if b.shape_type != CANVAS_SHAPE_FREEHAND {
        add_label(&it, &b.text);
    }
    canvas_item_place(&it);
    it
}

fn add_table(
    page: Weak<CanvasPage>,
    surface: &gtk::Fixed,
    b: &CanvasBlock,
    on_change: CanvasItemNotify,
) -> CanvasItemRef {
    let it = item_base_new(page, surface, CANVAS_BLOCK_TABLE, None, on_change);
    // The table's own copy of its cells, edited by its widget
    let tb = CanvasBlock {
        kind: CANVAS_BLOCK_TABLE,
        table_rows: b.table_rows,
        table_cols: b.table_cols,
        cells: b.cells.clone(),
        col_widths: b.col_widths.clone(),
        ..CanvasBlock::default()
    };
    let weak = Rc::downgrade(&it);
    let on_change: Rc<dyn Fn()> = Rc::new(move || {
        if let Some(it) = weak.upgrade() {
            if let Ok(mut i) = it.try_borrow_mut() {
                canvas_item_place_of(&mut i);
            }
        }
        trigger_notify(&weak);
    });
    let tbl = canvas_table_widget_new(&tb, Some(on_change));
    let mut i = it.borrow_mut();
    i.content = Some(tbl.clone().upcast());
    // Under the resize corner, like the content of the other blocks
    if let Some(overlay) = i.frame_widget().and_then(|f| f.last_child()).and_downcast::<gtk::Overlay>() {
        overlay.set_child(Some(&tbl));
    }
    i.x = b.x;
    i.y = b.y;
    i.w = b.w.max(80);
    i.h = b.h.max(40);
    canvas_item_place_of(&mut i);
    drop(i);
    it
}

/// A block of the page on surface (pictures read from dir); None when
/// its kind has no widget
pub fn canvas_item_new(
    page: Weak<CanvasPage>,
    surface: &gtk::Fixed,
    dir: Option<&std::path::Path>,
    b: &CanvasBlock,
    on_change: CanvasItemNotify,
) -> Option<CanvasItemRef> {
    adopt();
    let it = match b.kind {
        CANVAS_BLOCK_TEXT => add_text(page, surface, b, on_change),
        CANVAS_BLOCK_IMAGE => add_image(page, surface, dir, b, on_change),
        CANVAS_BLOCK_SHAPE => add_shape(page, surface, b, on_change),
        CANVAS_BLOCK_TABLE => add_table(page, surface, b, on_change),
        _ => return None,
    };
    {
        let mut i = it.borrow_mut();
        i.id = b.id;
        i.start_id = b.start_id;
        i.end_id = b.end_id;
        i.group = b.group;
    }
    canvas_item_set_locked(&it, b.locked);
    Some(it)
}

/// The block of it, added to doc
fn item_to_block<'a>(doc: &'a mut CanvasDoc, i: &CanvasItem) -> &'a mut CanvasBlock {
    if i.kind == CANVAS_BLOCK_IMAGE {
        let b = doc.add_image(i.x, i.y, i.w, i.h, &i.src);
        b.crop_x = i.crop_x;
        b.crop_y = i.crop_y;
        b.crop_w = i.crop_w;
        b.crop_h = i.crop_h;
        return b;
    }
    if i.kind == CANVAS_BLOCK_SHAPE {
        let label = canvas_item_label(i);
        let b = doc.add_shape(i.x, i.y, i.w, i.h, i.shape_type);
        b.stroke_color = i.stroke_color.clone();
        b.fill_style = i.fill_style;
        b.stroke_width = i.stroke_width;
        b.rough = i.rough != 0;
        b.angle = if rotatable(i) { i.angle } else { 0.0 };
        b.points = i.points.clone();
        b.text = label.unwrap_or_default();
        return b;
    }
    let tb = if i.kind == CANVAS_BLOCK_TABLE { i.content_widget().and_then(|c| canvas_table_block(&c)) } else { None };
    if let Some(tb) = tb {
        let b = doc.add_table(i.x, i.y, tb.table_rows, tb.table_cols);
        b.w = i.w;
        b.h = i.h;
        for r in 0..b.table_rows {
            for col in 0..b.table_cols {
                b.set_cell(r, col, tb.cell(r, col));
            }
        }
        for col in 0..b.table_cols {
            b.set_col_width(col, tb.col_width(col));
        }
        return b;
    }
    let centered = text_view(i).is_some_and(|v| v.justification() == gtk::Justification::Center);
    let Some(buffer) = i.buffer.clone() else {
        let b = doc.add_text(i.x, i.y, i.w, "");
        b.centered = centered;
        return b;
    };
    let (s, e) = buffer.bounds();
    let b = doc.add_text(i.x, i.y, i.w, &buffer.text(&s, &e, true));
    b.centered = centered;
    let mut at = s;
    while !at.is_end() {
        let mut next = at;
        next.forward_to_tag_toggle(None::<&gtk::TextTag>);
        b.add_run(at.offset(), next.offset(), canvas_text_styles_at(&buffer, &at));
        at = next;
    }
    b
}

/// The document of the blocks on surface, in drawing order
pub fn canvas_items_doc(surface: &gtk::Widget) -> CanvasDoc {
    let mut doc = CanvasDoc::new();
    let mut c = surface.first_child();
    while let Some(w) = c {
        if let Some(it) = rust_data::<_, RefCell<CanvasItem>>(&w, ITEM_DATA) {
            let i = it.borrow();
            let b = item_to_block(&mut doc, &i);
            if i.id > 0 {
                b.id = i.id;
            }
            b.start_id = i.start_id;
            b.end_id = i.end_id;
            b.locked = i.locked != 0;
            b.group = i.group;
        }
        c = w.next_sibling();
    }
    doc
}

/// The blocks on surface, in drawing order
pub fn canvas_items(surface: &gtk::Widget) -> Vec<CanvasItemRef> {
    let mut out = Vec::new();
    let mut c = surface.first_child();
    while let Some(w) = c {
        if let Some(it) = rust_data::<_, RefCell<CanvasItem>>(&w, ITEM_DATA) {
            out.push(it);
        }
        c = w.next_sibling();
    }
    out
}
