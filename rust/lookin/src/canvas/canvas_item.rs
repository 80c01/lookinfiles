//! A block of the Canvas page (canvas/canvas_item.rs): its frame on
//! the page's surface (grip, resize handles) around a text view, a picture,
//! a shape (with its label) or a table; its document block back.
//!
//! Written on the C API of GTK, as the C was.

use crate::canvas::canvas_crop::canvas_draw_cropped_image;
use crate::canvas::canvas_doc::{canvas_block_add_run, canvas_doc_add_image, canvas_doc_add_shape,
                                canvas_doc_add_table, canvas_doc_add_text, canvas_doc_angle, canvas_doc_new,
                                canvas_table_get_cell, canvas_table_get_col_width, canvas_table_set_cell,
                                canvas_table_set_col_width, CanvasBlock, CanvasDoc, CanvasRun};
use crate::canvas::canvas_geometry::{canvas_rotated_bounds, CanvasRect};
use crate::canvas::canvas_page_private::*;
use crate::canvas::canvas_rough_draw::{canvas_rough_draw_line_handles, canvas_rough_draw_shape, RoughShape};
use crate::canvas::canvas_table::canvas_table_widget_new;
use crate::canvas::canvas_text::{canvas_text_apply_styles, canvas_text_click_checkbox, canvas_text_ensure_tags,
                                 canvas_text_styles_at};
use crate::gettext::tr;
use crate::glib::Gboolean;
use crate::gtk_glue::adopt;
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::graphene::ffi::graphene_point_t;
use gtk4::gsk::ffi as gsk;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

pub use crate::canvas::canvas_page_private::{CANVAS_SELECTED_CLASS, MIN_IMAGE_SIZE, MIN_SHAPE_SIZE,
                                             MIN_TEXT_WIDTH};

type Widget = gtk::GtkWidget;
type Buffer = gtk::GtkTextBuffer;
type Iter = gtk::GtkTextIter;

const SIDE_KEY: &CStr = c"canvas-corner";
const DIR_KEY: &CStr = c"note-dir";
/// Static key for change notify callback
const NOTIFY_KEY: &CStr = c"canvas-item-notify";
const LABEL_FIT_FRAMES: c_int = 10;
const LABEL_FIT_KEY: &CStr = c"canvas-label-fit";

unsafe fn data(object: *mut Widget, key: &CStr) -> *mut c_void {
    gobject::g_object_get_data(object.cast(), key.as_ptr())
}

/// # Safety
/// `w` NULL or a widget.
pub unsafe extern "C" fn canvas_item_of(mut w: *mut Widget) -> *mut CanvasItem {
    while !w.is_null() {
        let it = data(w, ITEM_KEY) as *mut CanvasItem;
        if !it.is_null() {
            return it;
        }
        w = gtk::gtk_widget_get_parent(w);
    }
    null_mut()
}

unsafe extern "C" fn item_free(p: *mut c_void) {
    let it = p as *mut CanvasItem;
    gl::g_free((*it).src.cast());
    gl::g_free((*it).stroke_color.cast());
    if !(*it).points.is_null() {
        gl::g_array_unref((*it).points.cast());
    }
    let tb = (*it).table_block;
    if !tb.is_null() {
        if !(*tb).cells.is_null() {
            gl::g_ptr_array_unref((*tb).cells.cast());
        }
        if !(*tb).col_widths.is_null() {
            gl::g_array_unref((*tb).col_widths.cast());
        }
        gl::g_free(tb.cast());
    }
    gl::g_free(it.cast());
}

/// # Safety
/// `it` NULL or an item.
pub unsafe extern "C" fn canvas_item_select(it: *mut CanvasItem) {
    if it.is_null() || (*it).frame.is_null() {
        return;
    }
    let root = gtk::gtk_widget_get_root((*it).frame);
    if !root.is_null() {
        gtk::gtk_root_set_focus(root, (*it).frame);
    }
}

/// Type in it: a text box, or the label of a shape
///
/// # Safety
/// `it` NULL or an item.
pub unsafe extern "C" fn canvas_item_edit(it: *mut CanvasItem) {
    if it.is_null() {
        return;
    }
    if (*it).kind == CANVAS_BLOCK_TEXT && !(*it).content.is_null() {
        gtk::gtk_widget_grab_focus((*it).content);
    } else if !(*it).label.is_null() {
        gtk::gtk_widget_set_visible((*it).label, TRUE);
        gtk::gtk_widget_set_can_target((*it).label, TRUE);
        gtk::gtk_widget_grab_focus((*it).label);
    } else {
        canvas_item_select(it);
    }
}

unsafe fn clear_selection_in(w: *mut Widget) {
    if is_a(w.cast(), gtk::gtk_text_view_get_type()) {
        let buf = gtk::gtk_text_view_get_buffer(w.cast());
        let mut at: Iter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut at, gtk::gtk_text_buffer_get_insert(buf));
        if gtk::gtk_text_buffer_get_has_selection(buf) != 0 {
            gtk::gtk_text_buffer_select_range(buf, &at, &at);
        }
        return;
    }
    if is_a(w.cast(), gtk::gtk_editable_get_type()) {
        let (mut start, mut end) = (0, 0);
        if gtk::gtk_editable_get_selection_bounds(w.cast(), &mut start, &mut end) != 0 {
            let pos = gtk::gtk_editable_get_position(w.cast());
            gtk::gtk_editable_select_region(w.cast(), pos, pos);
        }
        return;
    }
    let mut c = gtk::gtk_widget_get_first_child(w);
    while !c.is_null() {
        clear_selection_in(c);
        c = gtk::gtk_widget_get_next_sibling(c);
    }
}

/// No text selected in it any more (it left the selection)
///
/// # Safety
/// `it` NULL or an item.
pub unsafe extern "C" fn canvas_item_clear_text_selection(it: *mut CanvasItem) {
    if !it.is_null() && !(*it).frame.is_null() {
        clear_selection_in((*it).frame);
    }
}

/// A rectangle, an ellipse or a diamond: it can be turned
///
/// # Safety
/// `it` NULL or an item.
pub unsafe extern "C" fn canvas_item_rotatable(it: *const CanvasItem) -> Gboolean {
    if it.is_null() || (*it).kind != CANVAS_BLOCK_SHAPE {
        return FALSE;
    }
    matches!((*it).shape_type, CANVAS_SHAPE_RECT | CANVAS_SHAPE_ROUND_RECT | CANVAS_SHAPE_ELLIPSE | CANVAS_SHAPE_DIAMOND)
        as Gboolean
}

/// Box holding the block on the page, turned if it is
///
/// # Safety
/// `it` an item, `out` writable.
pub unsafe extern "C" fn canvas_item_bounds(it: *const CanvasItem, out: *mut CanvasRect) {
    let mut b = CanvasRect { x: (*it).x, y: (*it).y, w: (*it).w, h: (*it).h };
    if !(*it).frame.is_null() {
        b.w = b.w.max(gtk::gtk_widget_get_width((*it).frame));
        b.h = b.h.max(gtk::gtk_widget_get_height((*it).frame));
    }
    *out = canvas_rotated_bounds(&b, if canvas_item_rotatable(it) != 0 { (*it).angle } else { 0.0 });
}

/// Its frame put at (x, y) with its size, turned by angle around its centre
///
/// # Safety
/// `it` NULL or an item.
pub unsafe extern "C" fn canvas_item_place(it: *mut CanvasItem) {
    if it.is_null() || (*it).frame.is_null() {
        return;
    }
    (*it).x = (*it).x.max(0);
    (*it).y = (*it).y.max(0);
    let surface = gtk::gtk_widget_get_parent((*it).frame);
    if !surface.is_null() && (*it).angle != 0.0 && canvas_item_rotatable(it) != 0 {
        // Turned around the centre of its box (x, y, w, h)
        let cx = (*it).w as f32 / 2.0;
        let cy = (*it).h as f32 / 2.0;
        let mut t = gsk::gsk_transform_translate(null_mut(),
                                                 &graphene_point_t { x: (*it).x as f32 + cx, y: (*it).y as f32 + cy });
        t = gsk::gsk_transform_rotate(t, (*it).angle as f32);
        t = gsk::gsk_transform_translate(t, &graphene_point_t { x: -cx, y: -cy });
        gtk::gtk_fixed_set_child_transform(surface.cast(), (*it).frame, t);
        gsk::gsk_transform_unref(t);
    } else if !surface.is_null() {
        gtk::gtk_fixed_move(surface.cast(), (*it).frame, (*it).x as f64, (*it).y as f64);
    }
    if (*it).kind == CANVAS_BLOCK_TEXT {
        gtk::gtk_widget_set_size_request((*it).frame, (*it).w, -1);
    } else if (*it).kind == CANVAS_BLOCK_TABLE {
        gtk::gtk_widget_set_size_request((*it).frame, (*it).w, (*it).h);
    } else {
        gtk::gtk_widget_set_size_request((*it).content, (*it).w, (*it).h);
    }
}

unsafe fn is_line(it: *const CanvasItem) -> bool {
    (*it).kind == CANVAS_BLOCK_SHAPE && ((*it).shape_type == CANVAS_SHAPE_LINE || (*it).shape_type == CANVAS_SHAPE_ARROW)
}

/// Cursor of the resize handle on side (sx, sy)
fn side_cursor(sx: c_int, sy: c_int) -> *const c_char {
    if sx == 0 {
        return c"ns-resize".as_ptr();
    }
    if sy == 0 {
        return c"ew-resize".as_ptr();
    }
    if sx == sy { c"nwse-resize" } else { c"nesw-resize" }.as_ptr()
}

/// w is a resize handle of a block, on side (*sx, *sy)
///
/// # Safety
/// `w` NULL or a widget, `sx` and `sy` NULL or writable.
pub unsafe extern "C" fn canvas_item_resize_side(w: *mut Widget, sx: *mut c_int, sy: *mut c_int) -> Gboolean {
    let code = if w.is_null() { 0 } else { data(w, SIDE_KEY) as isize as c_int };
    if code == 0 {
        return FALSE;
    }
    if !sx.is_null() {
        *sx = (code - 1) / 3 - 1;
    }
    if !sy.is_null() {
        *sy = (code - 1) % 3 - 1;
    }
    TRUE
}

/// Cursors of the grip, the resize handles and a shape or picture: none
/// when locked
unsafe fn set_cursors(w: *mut Widget, it: *const CanvasItem) {
    let (mut sx, mut sy) = (0, 0);
    let locked = (*it).locked != 0;
    let mut c = gtk::gtk_widget_get_first_child(w);
    while !c.is_null() {
        if !data(c, c"canvas-grip").is_null() {
            gtk::gtk_widget_set_cursor_from_name(c, if locked { std::ptr::null() } else { c"move".as_ptr() });
        } else if canvas_item_resize_side(c, &mut sx, &mut sy) != 0 {
            gtk::gtk_widget_set_cursor_from_name(c, if locked { std::ptr::null() } else { side_cursor(sx, sy) });
        } else if c == (*it).content && ((*it).kind == CANVAS_BLOCK_SHAPE || (*it).kind == CANVAS_BLOCK_IMAGE) {
            // A line: set as the pointer moves over it (canvas_line.c)
            if !is_line(it) {
                gtk::gtk_widget_set_cursor_from_name(c, if locked { std::ptr::null() } else { c"move".as_ptr() });
            }
        } else if is_a(c.cast(), gtk::gtk_box_get_type()) || is_a(c.cast(), gtk::gtk_overlay_get_type()) {
            set_cursors(c, it);
        }
        c = gtk::gtk_widget_get_next_sibling(c);
    }
}

/// Lock it in place (its grip and corner hidden), or unlock it
///
/// # Safety
/// `it` NULL or an item.
pub unsafe extern "C" fn canvas_item_set_locked(it: *mut CanvasItem, locked: Gboolean) {
    if it.is_null() || (*it).frame.is_null() {
        return;
    }
    if (*it).locked != locked {
        (*it).locked = locked;
        set_cursors((*it).frame, it);
        if !(*it).content.is_null() {
            gtk::gtk_widget_queue_draw((*it).content);
        }
    }
    if locked != 0 {
        gtk::gtk_widget_add_css_class((*it).frame, c"canvas-locked".as_ptr());
    } else {
        gtk::gtk_widget_remove_css_class((*it).frame, c"canvas-locked".as_ptr());
    }
}

/// The note moved to dir: pictures are read from there
///
/// # Safety
/// `it` NULL or an item, `dir` NULL or a C string.
pub unsafe extern "C" fn canvas_item_set_dir(it: *mut CanvasItem, dir: *const c_char) {
    if it.is_null() || (*it).kind != CANVAS_BLOCK_IMAGE || (*it).frame.is_null() {
        return;
    }
    gobject::g_object_set_data_full((*it).frame.cast(), DIR_KEY.as_ptr(), gl::g_strdup(dir).cast(), Some(gl::g_free));
    if !(*it).content.is_null() {
        gtk::gtk_widget_queue_draw((*it).content);
    }
}

unsafe fn trigger_notify(it: *mut CanvasItem) {
    let f = data((*it).frame, NOTIFY_KEY);
    if !f.is_null() {
        let f: unsafe extern "C" fn(*mut CanvasPage) = std::mem::transmute(f);
        f((*it).page);
    }
}

unsafe fn set_notify(it: *mut CanvasItem, on_change: CanvasItemNotify) {
    let p = match on_change {
        Some(f) => f as *mut c_void,
        None => null_mut(),
    };
    gobject::g_object_set_data((*it).frame.cast(), NOTIFY_KEY.as_ptr(), p);
}

unsafe extern "C" fn on_insert_before(_buffer: *mut Buffer, _location: *mut Iter, _text: *mut c_char, _len: c_int,
                                      data: *mut c_void) {
    let it = data as *mut CanvasItem;
    (*it).insert_styles = (*it).pending;
    (*it).pending = 0;
}

unsafe extern "C" fn on_insert_after(buffer: *mut Buffer, location: *mut Iter, text: *mut c_char, len: c_int,
                                     data: *mut c_void) {
    let it = data as *mut CanvasItem;
    let end = gtk::gtk_text_iter_get_offset(location);
    let start = end - gl::g_utf8_strlen(text, len as isize) as c_int;
    let mut styles: c_uint = 0;
    use gtk4::prelude::TextBufferExt;
    let tb = &*gtk4::glib::translate::from_glib_borrow::<_, gtk4::TextBuffer>(buffer);
    if start > 0 {
        let prev = tb.iter_at_offset(start - 1);
        if prev.char() != '\n' {
            styles = canvas_text_styles_at(tb, &prev);
        }
    }
    styles ^= (*it).insert_styles;
    (*it).insert_styles = 0;
    if styles != 0 {
        canvas_text_apply_styles(tb, start, end, styles);
    }
    gtk::gtk_text_buffer_get_iter_at_offset(buffer, location, end);
}

unsafe extern "C" fn on_mark_set(buffer: *mut Buffer, _location: *const Iter, mark: *mut gtk::GtkTextMark,
                                 data: *mut c_void) {
    if mark == gtk::gtk_text_buffer_get_insert(buffer) {
        (*(data as *mut CanvasItem)).pending = 0;
    }
}

unsafe extern "C" fn on_buffer_changed(_buffer: *mut Buffer, data: *mut c_void) {
    trigger_notify(data.cast());
}

unsafe extern "C" fn on_tag_changed(_buffer: *mut Buffer, _tag: *mut gtk::GtkTextTag, _s: *const Iter,
                                    _e: *const Iter, data: *mut c_void) {
    trigger_notify(data.cast());
}

unsafe extern "C" fn on_text_view_click(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, x: f64, y: f64,
                                        data: *mut c_void) {
    let it = data as *mut CanvasItem;
    if canvas_text_click_checkbox(&*gtk4::glib::translate::from_glib_borrow::<_, gtk4::TextView>((*it).content.cast::<gtk::GtkTextView>()), x, y) {
        gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
        trigger_notify(it);
    }
}

unsafe fn add_resize_handle(overlay: *mut Widget, sx: c_int, sy: c_int) {
    let aligns = [gtk::GTK_ALIGN_START, gtk::GTK_ALIGN_CENTER, gtk::GTK_ALIGN_END];
    let handle = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_add_css_class(handle, c"canvas-corner".as_ptr());
    gtk::gtk_widget_set_halign(handle, aligns[(sx + 1) as usize]);
    gtk::gtk_widget_set_valign(handle, aligns[(sy + 1) as usize]);
    gtk::gtk_widget_set_cursor_from_name(handle, side_cursor(sx, sy));
    gtk::gtk_widget_set_tooltip_text(handle, tr("Drag to Resize").as_ptr());
    gobject::g_object_set_data(handle.cast(), SIDE_KEY.as_ptr(), ((sx + 1) * 3 + (sy + 1) + 1) as isize as *mut c_void);
    gtk::gtk_overlay_add_overlay(overlay.cast(), handle);
}

unsafe fn item_base_new(p: *mut CanvasPage, surface: *mut Widget, kind: c_int, content: *mut Widget)
                        -> *mut CanvasItem {
    let it = gl::g_malloc0(std::mem::size_of::<CanvasItem>()) as *mut CanvasItem;
    (*it).page = p;
    (*it).kind = kind;
    (*it).active_point = -1;
    (*it).content = content;

    let frame = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_add_css_class(frame, c"canvas-block".as_ptr());
    gtk::gtk_widget_set_focusable(frame, TRUE);
    // A shape is moved by dragging it: no bar above it
    if kind != CANVAS_BLOCK_SHAPE {
        let grip = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
        gtk::gtk_widget_add_css_class(grip, c"canvas-grip".as_ptr());
        gtk::gtk_widget_set_cursor_from_name(grip, c"move".as_ptr());
        gtk::gtk_widget_set_tooltip_text(grip, tr("Drag to Move (Esc, then Arrows)").as_ptr());
        gobject::g_object_set_data(grip.cast(), c"canvas-grip".as_ptr(), 1 as *mut c_void);
        gtk::gtk_box_append(frame.cast(), grip);
    }

    let overlay = gtk::gtk_overlay_new();
    if !content.is_null() {
        gtk::gtk_overlay_set_child(overlay.cast(), content);
    }
    // A shape: a handle on each corner and side; the others: bottom-right
    for sy in -1..=1 {
        for sx in -1..=1 {
            if (sx != 0 || sy != 0) && (kind == CANVAS_BLOCK_SHAPE || (sx == 1 && sy == 1)) {
                add_resize_handle(overlay, sx, sy);
            }
        }
    }
    gtk::gtk_box_append(frame.cast(), overlay);

    (*it).frame = frame;
    gobject::g_object_set_data_full(frame.cast(), ITEM_KEY.as_ptr(), it.cast(), Some(item_free));
    gtk::gtk_fixed_put(surface.cast(), frame, 0.0, 0.0);
    it
}

/// The text view of a text box with its lines centred, or left-aligned
unsafe fn set_view_centered(view: *mut Widget, centered: Gboolean) {
    gtk::gtk_text_view_set_justification(view.cast(),
                                         if centered != 0 { gtk::GTK_JUSTIFY_CENTER } else { gtk::GTK_JUSTIFY_LEFT });
}

/// A text box with its lines centred (TRUE), or left-aligned
///
/// # Safety
/// `it` NULL or an item.
pub unsafe extern "C" fn canvas_item_centered(it: *const CanvasItem) -> Gboolean {
    (!it.is_null()
        && (*it).kind == CANVAS_BLOCK_TEXT
        && !(*it).content.is_null()
        && gtk::gtk_text_view_get_justification((*it).content.cast()) == gtk::GTK_JUSTIFY_CENTER) as Gboolean
}

/// # Safety
/// `it` NULL or an item.
pub unsafe extern "C" fn canvas_item_set_centered(it: *mut CanvasItem, centered: Gboolean) {
    if !it.is_null() && (*it).kind == CANVAS_BLOCK_TEXT && !(*it).content.is_null() {
        set_view_centered((*it).content, centered);
    }
}

type InsertText = unsafe extern "C" fn(*mut Buffer, *mut Iter, *mut c_char, c_int, *mut c_void);
type TagChanged = unsafe extern "C" fn(*mut Buffer, *mut gtk::GtkTextTag, *const Iter, *const Iter, *mut c_void);

unsafe fn connect_after<F: Copy>(object: *mut c_void, signal: &CStr, handler: F, data: *mut c_void) {
    assert!(std::mem::size_of::<F>() == std::mem::size_of::<unsafe extern "C" fn()>());
    let h = std::mem::transmute_copy::<F, unsafe extern "C" fn()>(&handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(h), data, None, gobject::G_CONNECT_AFTER);
}

unsafe fn add_text(p: *mut CanvasPage, surface: *mut Widget, b: *const CanvasBlock, on_change: CanvasItemNotify)
                   -> *mut CanvasItem {
    let view = gtk::gtk_text_view_new();
    gtk::gtk_widget_add_css_class(view, c"canvas-text".as_ptr());
    gtk::gtk_text_view_set_wrap_mode(view.cast(), gtk::GTK_WRAP_WORD_CHAR);
    gtk::gtk_text_view_set_accepts_tab(view.cast(), FALSE);
    set_view_centered(view, (*b).centered);
    let it = item_base_new(p, surface, CANVAS_BLOCK_TEXT, view);
    set_notify(it, on_change);
    (*it).buffer = gtk::gtk_text_view_get_buffer(view.cast());
    (*it).x = (*b).x;
    (*it).y = (*b).y;
    (*it).w = (*b).w.max(MIN_TEXT_WIDTH);
    canvas_text_ensure_tags(&*gtk4::glib::translate::from_glib_borrow::<_, gtk4::TextBuffer>((*it).buffer));

    let valid = gl::g_utf8_make_valid(if (*b).text.is_null() { c"".as_ptr() } else { (*b).text }, -1);
    gtk::gtk_text_buffer_set_text((*it).buffer, valid, -1);
    gl::g_free(valid.cast());
    let runs = (*b).runs;
    if !runs.is_null() {
        for i in 0..(*runs).len {
            let r = index::<CanvasRun>(runs, i);
            canvas_text_apply_styles(&*gtk4::glib::translate::from_glib_borrow::<_, gtk4::TextBuffer>((*it).buffer), (*r).start, (*r).end, (*r).styles);
        }
    }

    let buf = (*it).buffer.cast::<c_void>();
    connect(buf, c"insert-text", on_insert_before as InsertText, it.cast());
    connect_after(buf, c"insert-text", on_insert_after as InsertText, it.cast());
    type MarkSet = unsafe extern "C" fn(*mut Buffer, *const Iter, *mut gtk::GtkTextMark, *mut c_void);
    connect(buf, c"mark-set", on_mark_set as MarkSet, it.cast());
    type Changed = unsafe extern "C" fn(*mut Buffer, *mut c_void);
    connect(buf, c"changed", on_buffer_changed as Changed, it.cast());
    connect_after(buf, c"apply-tag", on_tag_changed as TagChanged, it.cast());
    connect_after(buf, c"remove-tag", on_tag_changed as TagChanged, it.cast());

    let click = gtk::gtk_gesture_click_new();
    type Pressed = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);
    connect(click.cast(), c"pressed", on_text_view_click as Pressed, it.cast());
    gtk::gtk_widget_add_controller(view, click.cast());

    canvas_item_place(it);
    it
}

unsafe extern "C" fn on_img_draw(_area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, width: c_int,
                                 height: c_int, user_data: *mut c_void) {
    let it = user_data as *mut CanvasItem;
    let dir = data((*it).frame, DIR_KEY) as *const c_char;
    if (*it).src.is_null() || dir.is_null() {
        return;
    }
    let full = gl::g_build_filename(dir, (*it).src, std::ptr::null::<c_char>());
    let cx = if (*it).crop_w > 0.0 { (*it).crop_x } else { 0.0 };
    let cy = if (*it).crop_h > 0.0 { (*it).crop_y } else { 0.0 };
    let cw = if (*it).crop_w > 0.0 { (*it).crop_w } else { 1.0 };
    let ch = if (*it).crop_h > 0.0 { (*it).crop_h } else { 1.0 };
    canvas_draw_cropped_image(cr, full, cx, cy, cw, ch, width, height);
    gl::g_free(full.cast());
}

unsafe fn add_image(p: *mut CanvasPage, surface: *mut Widget, dir: *const c_char, b: *const CanvasBlock,
                    on_change: CanvasItemNotify) -> *mut CanvasItem {
    let area = gtk::gtk_drawing_area_new();
    gtk::gtk_widget_set_cursor_from_name(area, c"move".as_ptr());
    let it = item_base_new(p, surface, CANVAS_BLOCK_IMAGE, area);
    set_notify(it, on_change);
    canvas_item_set_dir(it, dir);
    (*it).src = gl::g_strdup((*b).src);
    (*it).crop_x = (*b).crop_x;
    (*it).crop_y = (*b).crop_y;
    (*it).crop_w = if (*b).crop_w > 0.0 { (*b).crop_w } else { 1.0 };
    (*it).crop_h = if (*b).crop_h > 0.0 { (*b).crop_h } else { 1.0 };
    (*it).x = (*b).x;
    (*it).y = (*b).y;
    (*it).w = (*b).w.max(MIN_IMAGE_SIZE);
    (*it).h = (*b).h.max(MIN_IMAGE_SIZE);
    (*it).aspect = (*it).w as f64 / (*it).h as f64;
    gtk::gtk_drawing_area_set_draw_func(area.cast(), Some(on_img_draw), it.cast(), None);
    canvas_item_place(it);
    it
}

/// Draws from the item's own fields: the block it was made from is gone
unsafe extern "C" fn on_shape_draw(_area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, width: c_int,
                                   height: c_int, user_data: *mut c_void) {
    let it = user_data as *const CanvasItem;
    let cr = gtk4::cairo::Context::from_raw_none(cr.cast());
    let color = (*it).stroke_color;
    let view = RoughShape {
        kind: CANVAS_BLOCK_SHAPE,
        shape_type: (*it).shape_type,
        stroke_color: if color.is_null() { b"" } else { CStr::from_ptr(color).to_bytes() },
        fill_style: (*it).fill_style,
        stroke_width: (*it).stroke_width,
        rough: (*it).rough != 0,
        points: crate::glib::array_items((*it).points.cast()),
    };
    canvas_rough_draw_shape(&cr, &view, width, height);
    // A selected line or arrow: its handles instead of a frame
    if is_line(it)
        && (*it).locked == 0
        && (gtk::gtk_widget_has_focus((*it).frame) != 0
            || gtk::gtk_widget_has_css_class((*it).frame, CANVAS_SELECTED_CLASS.as_ptr()) != 0)
    {
        canvas_rough_draw_line_handles(&cr, view.points, width, height, (*it).active_point);
    }
}

unsafe fn redraw_content(it: *mut CanvasItem) {
    if !(*it).content.is_null() {
        gtk::gtk_widget_queue_draw((*it).content);
    }
}

unsafe extern "C" fn on_line_focus(_ctrl: *mut c_void, data: *mut c_void) {
    redraw_content(data.cast());
}

/// The line lost the focus: no point picked any more
unsafe extern "C" fn on_line_leave(ctrl: *mut c_void, data: *mut c_void) {
    (*(data as *mut CanvasItem)).active_point = -1;
    on_line_focus(ctrl, data);
}

unsafe extern "C" fn on_line_classes(_frame: *mut c_void, _pspec: *mut c_void, data: *mut c_void) {
    redraw_content(data.cast());
}

type Focus = unsafe extern "C" fn(*mut c_void, *mut c_void);

/// A line or an arrow: picked on its stroke, its handles drawn when it is
/// selected (canvas_line.c), so no frame, no resize corner
unsafe fn make_line(it: *mut CanvasItem) {
    gtk::gtk_widget_add_css_class((*it).frame, c"canvas-line".as_ptr());
    gtk::gtk_widget_set_cursor((*it).content, null_mut());
    let overlay = gtk::gtk_widget_get_parent((*it).content);
    let mut c = gtk::gtk_widget_get_first_child(overlay);
    while !c.is_null() {
        if canvas_item_resize_side(c, null_mut(), null_mut()) != 0 {
            gtk::gtk_widget_set_visible(c, FALSE);
        }
        c = gtk::gtk_widget_get_next_sibling(c);
    }
    let focus = gtk::gtk_event_controller_focus_new();
    connect(focus.cast(), c"enter", on_line_focus as Focus, it.cast());
    connect(focus.cast(), c"leave", on_line_leave as Focus, it.cast());
    gtk::gtk_widget_add_controller((*it).frame, focus);
    type Notify = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);
    connect((*it).frame.cast(), c"notify::css-classes", on_line_classes as Notify, it.cast());
}

/// hit (a widget picked on the page) is in the label being typed in
///
/// # Safety
/// `it` NULL or an item, `hit` NULL or a widget.
pub unsafe extern "C" fn canvas_item_in_label(it: *mut CanvasItem, hit: *mut Widget) -> Gboolean {
    (!it.is_null()
        && !(*it).label.is_null()
        && !hit.is_null()
        && gtk::gtk_widget_has_focus((*it).label) != 0
        && (hit == (*it).label || gtk::gtk_widget_is_ancestor(hit, (*it).label) != 0)) as Gboolean
}

/// Label of a shape (free it); NULL when it has none
///
/// # Safety
/// `it` NULL or an item.
pub unsafe extern "C" fn canvas_item_label_text(it: *const CanvasItem) -> *mut c_char {
    if it.is_null() || (*it).label.is_null() {
        return null_mut();
    }
    let buf = gtk::gtk_text_view_get_buffer((*it).label.cast());
    let mut s: Iter = std::mem::zeroed();
    let mut e: Iter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_bounds(buf, &mut s, &mut e);
    let text = gtk::gtk_text_buffer_get_text(buf, &s, &e, FALSE);
    if *text == 0 {
        gl::g_free(text.cast());
        return null_mut();
    }
    text
}

/// Typing done: an empty label goes away; the pointer moves the shape again
unsafe extern "C" fn on_label_leave(_ctrl: *mut c_void, data: *mut c_void) {
    let it = data as *mut CanvasItem;
    gtk::gtk_widget_set_can_target((*it).label, FALSE);
    let text = canvas_item_label_text(it);
    if text.is_null() {
        gtk::gtk_widget_set_visible((*it).label, FALSE);
    }
    gl::g_free(text.cast());
}

/// A text view first laid out at height 0 never asks for its text height
/// again: once shown, it is laid out again until it has that height (at
/// most a few frames, the height may be cut to the shape's)
unsafe extern "C" fn on_label_tick(view: *mut Widget, _clock: *mut gtk4::gdk::ffi::GdkFrameClock, _data: *mut c_void)
                                   -> Gboolean {
    let frames = data(view, LABEL_FIT_KEY) as isize as c_int + 1;
    gobject::g_object_set_data(view.cast(), LABEL_FIT_KEY.as_ptr(), frames as isize as *mut c_void);
    let width = gtk::gtk_widget_get_width(view);
    if width <= 0 {
        return (frames < LABEL_FIT_FRAMES) as Gboolean;
    }
    let mut nat = 0;
    gtk::gtk_widget_measure(view, gtk::GTK_ORIENTATION_VERTICAL, width, null_mut(), &mut nat, null_mut(), null_mut());
    if nat == gtk::gtk_widget_get_height(view) || frames >= LABEL_FIT_FRAMES {
        return FALSE;
    }
    gtk::gtk_widget_queue_resize(view);
    TRUE
}

unsafe extern "C" fn on_label_map(view: *mut Widget, _data: *mut c_void) {
    gobject::g_object_set_data(view.cast(), LABEL_FIT_KEY.as_ptr(), null_mut());
    gtk::gtk_widget_add_tick_callback(view, Some(on_label_tick), null_mut(), None);
}

/// The label of a shape, centred over it (shown once it has text)
unsafe fn add_label(it: *mut CanvasItem, text: *const c_char) {
    let view = gtk::gtk_text_view_new();
    gtk::gtk_widget_add_css_class(view, c"canvas-shape-label".as_ptr());
    gtk::gtk_text_view_set_wrap_mode(view.cast(), gtk::GTK_WRAP_WORD_CHAR);
    gtk::gtk_text_view_set_justification(view.cast(), gtk::GTK_JUSTIFY_CENTER);
    gtk::gtk_text_view_set_accepts_tab(view.cast(), FALSE);
    gtk::gtk_widget_set_halign(view, gtk::GTK_ALIGN_FILL);
    gtk::gtk_widget_set_valign(view, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_margin_start(view, 8);
    gtk::gtk_widget_set_margin_end(view, 8);
    gtk::gtk_widget_set_can_target(view, FALSE);
    let buf = gtk::gtk_text_view_get_buffer(view.cast());
    let valid = gl::g_utf8_make_valid(if text.is_null() { c"".as_ptr() } else { text }, -1);
    gtk::gtk_text_buffer_set_text(buf, valid, -1);
    gtk::gtk_widget_set_visible(view, (*valid != 0) as Gboolean);
    gl::g_free(valid.cast());
    type Changed = unsafe extern "C" fn(*mut Buffer, *mut c_void);
    connect(buf.cast(), c"changed", on_buffer_changed as Changed, it.cast());
    type Map = unsafe extern "C" fn(*mut Widget, *mut c_void);
    connect(view.cast(), c"map", on_label_map as Map, null_mut());
    let focus = gtk::gtk_event_controller_focus_new();
    connect(focus.cast(), c"leave", on_label_leave as Focus, it.cast());
    gtk::gtk_widget_add_controller(view, focus);
    // Under the resize handles: right above the shape
    let overlay = gtk::gtk_widget_get_parent((*it).content);
    gtk::gtk_overlay_add_overlay(overlay.cast(), view);
    gtk::gtk_widget_insert_after(view, overlay, (*it).content);
    (*it).label = view;
}

unsafe fn add_shape(p: *mut CanvasPage, surface: *mut Widget, b: *const CanvasBlock, on_change: CanvasItemNotify)
                    -> *mut CanvasItem {
    let area = gtk::gtk_drawing_area_new();
    gtk::gtk_widget_set_cursor_from_name(area, c"move".as_ptr());
    let it = item_base_new(p, surface, CANVAS_BLOCK_SHAPE, area);
    set_notify(it, on_change);
    (*it).shape_type = (*b).shape_type;
    (*it).stroke_color = gl::g_strdup(if (*b).stroke_color.is_null() { c"fg".as_ptr() } else { (*b).stroke_color });
    (*it).fill_style = (*b).fill_style;
    (*it).stroke_width = if (*b).stroke_width > 0 { (*b).stroke_width } else { 2 };
    (*it).rough = (*b).rough;
    let pts = (*b).points;
    if !pts.is_null() {
        (*it).points = gl::g_array_sized_new(FALSE, FALSE, std::mem::size_of::<[f64; 2]>() as c_uint, (*pts).len)
            .cast();
        gl::g_array_append_vals((*it).points.cast(), (*pts).data.cast(), (*pts).len);
    }
    (*it).x = (*b).x;
    (*it).y = (*b).y;
    (*it).w = (*b).w.max(MIN_SHAPE_SIZE);
    (*it).h = (*b).h.max(MIN_SHAPE_SIZE);
    (*it).aspect = (*it).w as f64 / (*it).h as f64;
    if canvas_item_rotatable(it) != 0 {
        (*it).angle = canvas_doc_angle((*b).angle);
    }
    gtk::gtk_drawing_area_set_draw_func(area.cast(), Some(on_shape_draw), it.cast(), None);
    if is_line(it) {
        make_line(it);
    } else if (*b).shape_type != CANVAS_SHAPE_FREEHAND {
        add_label(it, (*b).text);
    }
    canvas_item_place(it);
    it
}

unsafe extern "C" fn on_tbl_change(_b: *mut CanvasBlock, user_data: *mut c_void) {
    let it = user_data as *mut CanvasItem;
    canvas_item_place(it);
    trigger_notify(it);
}

unsafe fn add_table(p: *mut CanvasPage, surface: *mut Widget, b: *const CanvasBlock, on_change: CanvasItemNotify)
                    -> *mut CanvasItem {
    let it = item_base_new(p, surface, CANVAS_BLOCK_TABLE, null_mut());
    set_notify(it, on_change);
    let tb = gl::g_malloc0(std::mem::size_of::<CanvasBlock>()) as *mut CanvasBlock;
    (*it).table_block = tb;
    (*tb).kind = CANVAS_BLOCK_TABLE;
    (*tb).table_rows = (*b).table_rows;
    (*tb).table_cols = (*b).table_cols;
    (*tb).cells = gl::g_ptr_array_new_with_free_func(Some(gl::g_free)).cast();
    let cells = (*b).cells;
    if !cells.is_null() {
        for i in 0..(*cells).len {
            gl::g_ptr_array_add((*tb).cells.cast(), gl::g_strdup(ptr_index::<c_char>(cells, i)).cast());
        }
    }
    (*tb).col_widths = gl::g_array_new(FALSE, TRUE, std::mem::size_of::<c_int>() as c_uint).cast();
    let widths = (*b).col_widths;
    if !widths.is_null() {
        for i in 0..(*widths).len {
            let cw = *index::<c_int>(widths, i);
            gl::g_array_append_vals((*tb).col_widths.cast(), (&cw as *const c_int).cast(), 1);
        }
    }
    let tbl = canvas_table_widget_new(tb, Some(on_tbl_change), it.cast());
    (*it).content = tbl;
    // Under the resize corner, like the content of the other blocks
    gtk::gtk_overlay_set_child(gtk::gtk_widget_get_last_child((*it).frame).cast(), tbl);
    (*it).x = (*b).x;
    (*it).y = (*b).y;
    (*it).w = (*b).w.max(80);
    (*it).h = (*b).h.max(40);
    canvas_item_place(it);
    it
}

/// # Safety
/// `p` NULL or the page, `surface` NULL or a GtkFixed, `dir` NULL or a C
/// string, `b` NULL or a block.
pub unsafe extern "C" fn canvas_item_add(p: *mut CanvasPage, surface: *mut Widget, dir: *const c_char,
                                         b: *const CanvasBlock, on_change: CanvasItemNotify, _loading: Gboolean)
                                         -> *mut CanvasItem {
    adopt();
    if b.is_null() || surface.is_null() {
        return null_mut();
    }
    let it = match (*b).kind {
        CANVAS_BLOCK_TEXT => add_text(p, surface, b, on_change),
        CANVAS_BLOCK_IMAGE => add_image(p, surface, dir, b, on_change),
        CANVAS_BLOCK_SHAPE => add_shape(p, surface, b, on_change),
        CANVAS_BLOCK_TABLE => add_table(p, surface, b, on_change),
        _ => return null_mut(),
    };
    if !it.is_null() {
        (*it).id = (*b).id;
        (*it).start_id = (*b).start_id;
        (*it).end_id = (*b).end_id;
        (*it).group = (*b).group;
        canvas_item_set_locked(it, (*b).locked);
    }
    it
}

/// The block of it, added to doc
unsafe fn item_to_block(doc: *mut CanvasDoc, it: *const CanvasItem) -> *mut CanvasBlock {
    if (*it).kind == CANVAS_BLOCK_IMAGE {
        let b = canvas_doc_add_image(doc, (*it).x, (*it).y, (*it).w, (*it).h, (*it).src);
        (*b).crop_x = (*it).crop_x;
        (*b).crop_y = (*it).crop_y;
        (*b).crop_w = (*it).crop_w;
        (*b).crop_h = (*it).crop_h;
        return b;
    }
    if (*it).kind == CANVAS_BLOCK_SHAPE {
        let b = canvas_doc_add_shape(doc, (*it).x, (*it).y, (*it).w, (*it).h, (*it).shape_type);
        gl::g_free((*b).stroke_color.cast());
        (*b).stroke_color = gl::g_strdup((*it).stroke_color);
        (*b).fill_style = (*it).fill_style;
        (*b).stroke_width = (*it).stroke_width;
        (*b).rough = (*it).rough;
        (*b).angle = if canvas_item_rotatable(it) != 0 { (*it).angle } else { 0.0 };
        if !(*it).points.is_null() {
            gl::g_array_append_vals((*b).points.cast(), (*(*it).points).data.cast(), (*(*it).points).len);
        }
        (*b).text = canvas_item_label_text(it);
        return b;
    }
    let tb = (*it).table_block;
    if (*it).kind == CANVAS_BLOCK_TABLE && !tb.is_null() {
        let b = canvas_doc_add_table(doc, (*it).x, (*it).y, (*tb).table_rows, (*tb).table_cols);
        (*b).w = (*it).w;
        (*b).h = (*it).h;
        for r in 0..(*b).table_rows {
            for col in 0..(*b).table_cols {
                canvas_table_set_cell(b, r, col, canvas_table_get_cell(tb, r, col));
            }
        }
        for col in 0..(*b).table_cols {
            canvas_table_set_col_width(b, col, canvas_table_get_col_width(tb, col));
        }
        return b;
    }
    let mut s: Iter = std::mem::zeroed();
    let mut e: Iter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_bounds((*it).buffer, &mut s, &mut e);
    let text = gtk::gtk_text_buffer_get_text((*it).buffer, &s, &e, TRUE);
    let b = canvas_doc_add_text(doc, (*it).x, (*it).y, (*it).w, text);
    gl::g_free(text.cast());
    (*b).centered = canvas_item_centered(it);
    let mut i = s;
    while gtk::gtk_text_iter_is_end(&i) == 0 {
        let mut next = i;
        gtk::gtk_text_iter_forward_to_tag_toggle(&mut next, null_mut());
        canvas_block_add_run(b, gtk::gtk_text_iter_get_offset(&i), gtk::gtk_text_iter_get_offset(&next),
                             canvas_text_styles_at(&*gtk4::glib::translate::from_glib_borrow::<_, gtk4::TextBuffer>((*it).buffer),
                                                   &gtk4::glib::translate::from_glib_none(&i as *const Iter)));
        i = next;
    }
    b
}

/// The document of the blocks on surface, in drawing order (free it)
///
/// # Safety
/// `surface` a widget.
pub unsafe extern "C" fn canvas_items_to_doc(surface: *mut Widget) -> *mut CanvasDoc {
    let doc = canvas_doc_new();
    let mut c = gtk::gtk_widget_get_first_child(surface);
    while !c.is_null() {
        let it = canvas_item_of(c);
        if !it.is_null() {
            let b = item_to_block(doc, it);
            if (*it).id > 0 {
                (*b).id = (*it).id;
            }
            (*b).start_id = (*it).start_id;
            (*b).end_id = (*it).end_id;
            (*b).locked = (*it).locked;
            (*b).group = (*it).group;
        }
        c = gtk::gtk_widget_get_next_sibling(c);
    }
    doc
}
