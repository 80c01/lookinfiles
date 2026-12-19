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
use crate::canvas::canvas_text::{canvas_text_apply_styles, canvas_text_click_checkbox, canvas_text_ensure_tags,
                                 canvas_text_styles_at};
use crate::gettext::tr;
use crate::glib::Gboolean;
use crate::gtk_glue::adopt;
use gtk4 as gtk;
use gtk4::glib;
use gtk4::glib::translate::{from_glib_borrow, ToGlibPtr};
use gtk4::prelude::*;
use std::cell::Cell;
use std::ffi::{c_char, c_int};
use std::ptr::null_mut;
use std::rc::Rc;

pub use crate::canvas::canvas_page_private::{CANVAS_SELECTED_CLASS, MIN_IMAGE_SIZE, MIN_SHAPE_SIZE,
                                             MIN_TEXT_WIDTH};

type Widget = gtk::ffi::GtkWidget;

/// The key of the item on its frame (a CanvasItem: see canvas_item_attach())
const ITEM_DATA: &str = "canvas-item";
const LABEL_FIT_FRAMES: c_int = 10;

/// The item of its frame, or of the frame holding w; NULL when none
pub fn canvas_item_of_widget(w: &gtk::Widget) -> *mut CanvasItem {
    let mut w = Some(w.clone());
    while let Some(c) = w {
        // SAFETY: ITEM_DATA holds a CanvasItem only (canvas_item_attach())
        if let Some(it) = unsafe { c.data::<CanvasItem>(ITEM_DATA) } {
            return it.as_ptr();
        }
        w = c.parent();
    }
    null_mut()
}

/// The item of the frame holding w (or w itself)
pub fn canvas_item_find(w: &gtk::Widget) -> Option<&mut CanvasItem> {
    // SAFETY: the item of a frame alive (w or an ancestor of w), dropped
    // only with it; GTK runs on one thread
    unsafe { canvas_item_of_widget(w).as_mut() }
}

/// # Safety
/// `w` NULL or a widget.
pub unsafe fn canvas_item_of(w: *mut Widget) -> *mut CanvasItem {
    if w.is_null() {
        return null_mut();
    }
    canvas_item_of_widget(&from_glib_borrow(w))
}

/// Give item to frame, which owns it from now on (dropped with it); its
/// pointer back
pub fn canvas_item_attach(frame: &gtk::Widget, mut item: CanvasItem) -> *mut CanvasItem {
    item.frame = frame.as_ptr();
    // SAFETY: ITEM_DATA holds a CanvasItem only, read back as one; glib
    // keeps it boxed (its address stays) until the frame goes
    unsafe {
        frame.set_data(ITEM_DATA, item);
        frame.data::<CanvasItem>(ITEM_DATA).map_or(null_mut(), |p| p.as_ptr())
    }
}

/// The item behind a pointer of its own widgets' handlers
///
/// # Safety
/// `it` is the item of a frame still alive.
unsafe fn item<'a>(it: *mut CanvasItem) -> &'a mut CanvasItem {
    &mut *it
}

/// # Safety
/// `it` NULL or an item.
pub unsafe fn canvas_item_select(it: *mut CanvasItem) {
    let Some(frame) = it.as_ref().and_then(CanvasItem::frame_widget) else {
        return;
    };
    if let Some(root) = frame.root() {
        root.set_focus(Some(&frame));
    }
}

/// Type in it: a text box, or the label of a shape
///
/// # Safety
/// `it` NULL or an item.
pub unsafe fn canvas_item_edit(it: *mut CanvasItem) {
    let Some(i) = it.as_ref() else {
        return;
    };
    if let (CANVAS_BLOCK_TEXT, Some(content)) = (i.kind, i.content_widget()) {
        content.grab_focus();
    } else if let Some(label) = i.label.clone() {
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
///
/// # Safety
/// `it` NULL or an item.
pub unsafe fn canvas_item_clear_text_selection(it: *mut CanvasItem) {
    if let Some(frame) = it.as_ref().and_then(CanvasItem::frame_widget) {
        clear_selection_in(&frame);
    }
}

fn rotatable(i: &CanvasItem) -> bool {
    i.kind == CANVAS_BLOCK_SHAPE
        && matches!(i.shape_type, CANVAS_SHAPE_RECT | CANVAS_SHAPE_ROUND_RECT | CANVAS_SHAPE_ELLIPSE | CANVAS_SHAPE_DIAMOND)
}

/// A rectangle, an ellipse or a diamond: it can be turned
///
/// # Safety
/// `it` NULL or an item.
pub unsafe fn canvas_item_rotatable(it: *const CanvasItem) -> Gboolean {
    it.as_ref().is_some_and(rotatable) as Gboolean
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
///
/// # Safety
/// `it` an item, `out` writable.
pub unsafe fn canvas_item_bounds(it: *const CanvasItem, out: *mut CanvasRect) {
    *out = canvas_item_bounds_of(&*it);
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
///
/// # Safety
/// `it` NULL or an item.
pub unsafe fn canvas_item_place(it: *mut CanvasItem) {
    if let Some(i) = it.as_mut() {
        canvas_item_place_of(i);
    }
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

/// w is a resize handle of a block, on side (*sx, *sy)
///
/// # Safety
/// `w` NULL or a widget, `sx` and `sy` NULL or writable.
pub unsafe fn canvas_item_resize_side(w: *mut Widget, sx: *mut c_int, sy: *mut c_int) -> Gboolean {
    if w.is_null() {
        return FALSE;
    }
    let Some((x, y)) = canvas_item_handle_side(&from_glib_borrow(w)) else {
        return FALSE;
    };
    if !sx.is_null() {
        *sx = x;
    }
    if !sy.is_null() {
        *sy = y;
    }
    TRUE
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
///
/// # Safety
/// `it` NULL or an item.
pub unsafe fn canvas_item_set_locked(it: *mut CanvasItem, locked: Gboolean) {
    let Some(i) = it.as_mut() else {
        return;
    };
    let Some(frame) = i.frame_widget() else {
        return;
    };
    if i.locked != locked {
        i.locked = locked;
        set_cursors(&frame, i);
        redraw_content(i);
    }
    if locked != 0 {
        frame.add_css_class("canvas-locked");
    } else {
        frame.remove_css_class("canvas-locked");
    }
}

/// The note moved to dir: pictures are read from there
///
/// # Safety
/// `it` NULL or an item.
pub unsafe fn canvas_item_set_dir(it: *mut CanvasItem, dir: Option<&std::path::Path>) {
    let Some(i) = it.as_mut() else {
        return;
    };
    if i.kind != CANVAS_BLOCK_IMAGE || i.frame.is_null() {
        return;
    }
    i.dir = dir.map(std::path::Path::to_path_buf);
    redraw_content(i);
}

fn trigger_notify(i: &CanvasItem) {
    if let Some(f) = i.on_change {
        // SAFETY: the page's callback, given its own page
        unsafe { f(i.page) };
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
fn item_base_new(p: *mut CanvasPage, surface: &gtk::Fixed, kind: c_int, content: Option<&gtk::Widget>,
                 on_change: CanvasItemNotify) -> *mut CanvasItem {
    let mut it = CanvasItem::new(p, kind);
    it.content = content.map_or(null_mut(), |c| c.as_ptr());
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

/// A text box with its lines centred (TRUE), or left-aligned
///
/// # Safety
/// `it` NULL or an item.
pub unsafe fn canvas_item_centered(it: *const CanvasItem) -> Gboolean {
    it.as_ref().and_then(text_view).is_some_and(|v| v.justification() == gtk::Justification::Center) as Gboolean
}

/// # Safety
/// `it` NULL or an item.
pub unsafe fn canvas_item_set_centered(it: *mut CanvasItem, centered: Gboolean) {
    if let Some(view) = it.as_ref().and_then(text_view) {
        set_view_centered(&view, centered != 0);
    }
}

/// Text typed in a text box takes the styles of the text before it, with
/// the styles toggled since the cursor moved (pending) switched
fn watch_buffer(it: *mut CanvasItem, buf: &gtk::TextBuffer) {
    buf.connect_insert_text(move |_, _, _| {
        // SAFETY: the buffer of the item's text view, which goes with it
        let i = unsafe { item(it) };
        i.insert_styles = i.pending;
        i.pending = 0;
    });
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
        // SAFETY: as above
        let i = unsafe { item(it) };
        styles ^= i.insert_styles;
        i.insert_styles = 0;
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
    buf.connect_mark_set(move |buffer, _, mark| {
        if *mark == buffer.get_insert() {
            // SAFETY: as above
            unsafe { item(it) }.pending = 0;
        }
    });
    buf.connect_changed(move |_| {
        // SAFETY: as above
        trigger_notify(unsafe { item(it) });
    });
    for signal in ["apply-tag", "remove-tag"] {
        buf.connect_local(signal, true, move |_| {
            // SAFETY: as above
            trigger_notify(unsafe { item(it) });
            None
        });
    }
}

fn add_text(p: *mut CanvasPage, surface: &gtk::Fixed, b: &CanvasBlock, on_change: CanvasItemNotify)
            -> *mut CanvasItem {
    let view = gtk::TextView::new();
    view.add_css_class("canvas-text");
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.set_accepts_tab(false);
    set_view_centered(&view, b.centered);
    let it = item_base_new(p, surface, CANVAS_BLOCK_TEXT, Some(view.upcast_ref()), on_change);
    let buffer = view.buffer();
    {
        // SAFETY: the new item of the frame
        let i = unsafe { item(it) };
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
    watch_buffer(it, &buffer);

    let click = gtk::GestureClick::new();
    click.connect_pressed(move |gesture, _, x, y| {
        let Some(view) = gesture.widget().and_downcast::<gtk::TextView>() else {
            return;
        };
        if canvas_text_click_checkbox(&view, x, y) {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            // SAFETY: a controller of the item's text view
            trigger_notify(unsafe { item(it) });
        }
    });
    view.add_controller(click);

    // SAFETY: the new item
    canvas_item_place_of(unsafe { item(it) });
    it
}

fn draw_image(i: &CanvasItem, cr: &gtk::cairo::Context, width: c_int, height: c_int) {
    let Some(dir) = &i.dir else {
        return;
    };
    let full = crate::glib::cstring(&crate::glib::path_bytes(&dir.join(&i.src)));
    let cx = if i.crop_w > 0.0 { i.crop_x } else { 0.0 };
    let cy = if i.crop_h > 0.0 { i.crop_y } else { 0.0 };
    let cw = if i.crop_w > 0.0 { i.crop_w } else { 1.0 };
    let ch = if i.crop_h > 0.0 { i.crop_h } else { 1.0 };
    // SAFETY: the draw function's context, a path
    unsafe { canvas_draw_cropped_image(cr.to_raw_none().cast(), full.as_ptr(), cx, cy, cw, ch, width, height) };
}

fn add_image(p: *mut CanvasPage, surface: &gtk::Fixed, dir: Option<&std::path::Path>, b: &CanvasBlock,
             on_change: CanvasItemNotify) -> *mut CanvasItem {
    let area = gtk::DrawingArea::new();
    area.set_cursor_from_name(Some("move"));
    let it = item_base_new(p, surface, CANVAS_BLOCK_IMAGE, Some(area.upcast_ref()), on_change);
    // SAFETY: the new item of the frame
    let i = unsafe { item(it) };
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
    area.set_draw_func(move |_, cr, width, height| {
        // SAFETY: the draw function of the item's own area
        draw_image(unsafe { item(it) }, cr, width, height);
    });
    canvas_item_place_of(i);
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
    if is_line(i) && i.locked == 0 && (frame.has_focus() || frame.has_css_class(&CANVAS_SELECTED_CLASS.to_string_lossy()))
    {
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
fn make_line(it: *mut CanvasItem) {
    // SAFETY: the new item of the frame
    let i = unsafe { item(it) };
    let (Some(frame), Some(content)) = (i.frame_widget(), i.content_widget()) else {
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
    // SAFETY (each): a handler of the item's own frame
    focus.connect_enter(move |_| redraw_content(unsafe { item(it) }));
    focus.connect_leave(move |_| {
        // The line lost the focus: no point picked any more
        let i = unsafe { item(it) };
        i.active_point = -1;
        redraw_content(i);
    });
    frame.add_controller(focus);
    frame.connect_notify_local(Some("css-classes"), move |_, _| redraw_content(unsafe { item(it) }));
}

/// hit (a widget picked on the page) is in the label being typed in
///
/// # Safety
/// `it` NULL or an item, `hit` NULL or a widget.
pub unsafe fn canvas_item_in_label(it: *mut CanvasItem, hit: *mut Widget) -> Gboolean {
    let Some(label) = it.as_ref().and_then(|i| i.label.as_ref()) else {
        return FALSE;
    };
    if hit.is_null() || !label.has_focus() {
        return FALSE;
    }
    let hit: glib::translate::Borrowed<gtk::Widget> = from_glib_borrow(hit);
    (*hit == *label.upcast_ref::<gtk::Widget>() || hit.is_ancestor(label)) as Gboolean
}

/// Label of a shape; None when it has none or it is empty
pub fn canvas_item_label(i: &CanvasItem) -> Option<String> {
    let buf = i.label.as_ref()?.buffer();
    let (s, e) = buf.bounds();
    let text = buf.text(&s, &e, false);
    (!text.is_empty()).then(|| text.to_string())
}

/// Label of a shape (free it); NULL when it has none
///
/// # Safety
/// `it` NULL or an item.
pub unsafe fn canvas_item_label_text(it: *const CanvasItem) -> *mut c_char {
    match it.as_ref().and_then(canvas_item_label) {
        Some(text) => crate::glib::strdup(text.as_bytes()),
        None => null_mut(),
    }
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
                return if frames.get() < LABEL_FIT_FRAMES { glib::ControlFlow::Continue } else { glib::ControlFlow::Break };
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
fn add_label(it: *mut CanvasItem, text: &str) {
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
    // SAFETY (each): the label's own buffer and controller, in the frame
    view.buffer().connect_changed(move |_| trigger_notify(unsafe { item(it) }));
    fit_label_on_map(&view);
    let focus = gtk::EventControllerFocus::new();
    // Typing done: an empty label goes away; the pointer moves the shape again
    focus.connect_leave(move |ctrl| {
        let Some(label) = ctrl.widget() else {
            return;
        };
        label.set_can_target(false);
        if canvas_item_label(unsafe { item(it) }).is_none() {
            label.set_visible(false);
        }
    });
    view.add_controller(focus);
    // SAFETY: the new item of the frame
    let i = unsafe { item(it) };
    // Under the resize handles: right above the shape
    if let Some(content) = i.content_widget() {
        if let Some(overlay) = content.parent().and_downcast::<gtk::Overlay>() {
            overlay.add_overlay(&view);
            view.insert_after(&overlay, Some(&content));
        }
    }
    i.label = Some(view);
}

fn add_shape(p: *mut CanvasPage, surface: &gtk::Fixed, b: &CanvasBlock, on_change: CanvasItemNotify)
             -> *mut CanvasItem {
    let area = gtk::DrawingArea::new();
    area.set_cursor_from_name(Some("move"));
    let it = item_base_new(p, surface, CANVAS_BLOCK_SHAPE, Some(area.upcast_ref()), on_change);
    // SAFETY: the new item of the frame
    let i = unsafe { item(it) };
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
    if rotatable(i) {
        i.angle = canvas_doc_angle(b.angle);
    }
    area.set_draw_func(move |_, cr, width, height| {
        // SAFETY: the draw function of the item's own area
        draw_shape(unsafe { item(it) }, cr, width, height);
    });
    if is_line(i) {
        make_line(it);
    } else if b.shape_type != CANVAS_SHAPE_FREEHAND {
        add_label(it, &b.text);
    }
    // SAFETY: as above
    canvas_item_place_of(unsafe { item(it) });
    it
}

fn add_table(p: *mut CanvasPage, surface: &gtk::Fixed, b: &CanvasBlock, on_change: CanvasItemNotify)
             -> *mut CanvasItem {
    let it = item_base_new(p, surface, CANVAS_BLOCK_TABLE, None, on_change);
    // The table's own copy of its cells, edited by its widget
    let tb = CanvasBlock { kind: CANVAS_BLOCK_TABLE, table_rows: b.table_rows, table_cols: b.table_cols,
                           cells: b.cells.clone(), col_widths: b.col_widths.clone(), ..CanvasBlock::default() };
    let on_change: Rc<dyn Fn()> = Rc::new(move || {
        // SAFETY: the item lives as long as its frame, the table's parent
        let i = unsafe { item(it) };
        canvas_item_place_of(i);
        trigger_notify(i);
    });
    let tbl = canvas_table_widget_new(&tb, Some(on_change));
    // SAFETY: the new item of the frame
    let i = unsafe { item(it) };
    i.content = tbl.as_ptr();
    // Under the resize corner, like the content of the other blocks
    if let Some(overlay) = i.frame_widget().and_then(|f| f.last_child()).and_downcast::<gtk::Overlay>() {
        overlay.set_child(Some(&tbl));
    }
    i.x = b.x;
    i.y = b.y;
    i.w = b.w.max(80);
    i.h = b.h.max(40);
    canvas_item_place_of(i);
    it
}

/// A block of the page on surface (pictures read from dir); NULL when
/// its kind has no widget
pub fn canvas_item_new(p: *mut CanvasPage, surface: &gtk::Fixed, dir: Option<&std::path::Path>, b: &CanvasBlock,
                       on_change: CanvasItemNotify) -> *mut CanvasItem {
    adopt();
    let it = match b.kind {
        CANVAS_BLOCK_TEXT => add_text(p, surface, b, on_change),
        CANVAS_BLOCK_IMAGE => add_image(p, surface, dir, b, on_change),
        CANVAS_BLOCK_SHAPE => add_shape(p, surface, b, on_change),
        CANVAS_BLOCK_TABLE => add_table(p, surface, b, on_change),
        _ => return null_mut(),
    };
    // SAFETY: the new item of its frame
    let i = unsafe { item(it) };
    i.id = b.id;
    i.start_id = b.start_id;
    i.end_id = b.end_id;
    i.group = b.group;
    // SAFETY: as above
    unsafe { canvas_item_set_locked(it, b.locked as Gboolean) };
    it
}

/// # Safety
/// `p` NULL or the page, `surface` NULL or a GtkFixed (not floating: its
/// blocks take references to it), `dir` NULL or a C string.
pub unsafe fn canvas_item_add(p: *mut CanvasPage, surface: *mut Widget, dir: *const c_char, b: &CanvasBlock,
                              on_change: CanvasItemNotify, _loading: Gboolean) -> *mut CanvasItem {
    if surface.is_null() {
        return null_mut();
    }
    // (borrowed: the surface of a preview may be new, still floating)
    let surface: glib::translate::Borrowed<gtk::Widget> = from_glib_borrow(surface);
    let Some(surface) = surface.downcast_ref::<gtk::Fixed>() else {
        return null_mut();
    };
    let dir = (!dir.is_null()).then(|| c_path(dir));
    canvas_item_new(p, surface, dir.as_deref(), b, on_change)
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
        let it = canvas_item_of_widget(&w);
        // SAFETY: the item of a frame on the surface
        if let Some(i) = unsafe { it.as_ref() } {
            let b = item_to_block(&mut doc, i);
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

/// The document of the blocks on surface, in drawing order
///
/// # Safety
/// `surface` a widget.
pub unsafe fn canvas_items_to_doc(surface: *mut Widget) -> CanvasDoc {
    canvas_items_doc(&from_glib_borrow(surface))
}
