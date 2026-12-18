//! Pictures of the Canvas page cropped (src/canvas/canvas_crop.h): drawn
//! with their crop rectangle, and the Crop dialog: the whole picture, as
//! large as the window allows, under a crop frame. Dragging a corner handle
//! resizes the frame (the opposite corner stays), dragging inside it moves
//! it.
//!
//! Written on the C API of GTK, as the C was.

use crate::gettext::tr;
use crate::gtk_glue::adopt;
use crate::theme::palette::{palette_rgb, PAL_BG_VIEW, PAL_FOCUS_RING};
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area,
                             app_dialog_new_empty, app_dialog_present, app_dialog_set_default_response,
                             app_dialog_set_width};
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gdk_pixbuf::ffi as pixbuf;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::f64::consts::PI;
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = gl::gboolean;
const TRUE: Gboolean = 1;

const CROP_MARGIN: f64 = 14.0; // room around the picture to grab the handles
const CROP_HANDLE_R: f64 = 6.0; // drawn radius of a corner handle
const CROP_HIT_R: f64 = 14.0; // grab radius of a corner handle
const CROP_MIN_PX: f64 = 8.0; // smallest frame, in picture pixels

// AppResponse
use gtk4::ffi::GTK_RESPONSE_REJECT as RESPONSE_REJECT;
use gtk4::ffi::GTK_RESPONSE_OK as RESPONSE_OK;
use gtk4::ffi::GTK_RESPONSE_CANCEL as RESPONSE_CANCEL;
use gtk4::ffi::GTK_RESPONSE_APPLY as RESPONSE_APPLY;

// CropDrag
const DRAG_NONE: c_int = -1;
const DRAG_TL: c_int = 0;
const DRAG_TR: c_int = 1;
const DRAG_BR: c_int = 2;
const DRAG_BL: c_int = 3;
const DRAG_MOVE: c_int = 4;

/// Called on Apply with the new crop rectangle (0..1)
pub type CanvasCropCallback = Option<unsafe extern "C" fn(f64, f64, f64, f64, *mut c_void)>;

struct CropState {
    on_done: CanvasCropCallback,
    user_data: *mut c_void,
    destroy: gl::GDestroyNotify,
    area: *mut Widget,
    size_label: *mut Widget,
    pixbuf: *mut pixbuf::GdkPixbuf,     // the picture, loaded once
    scaled: *mut cairo::cairo_surface_t, // the picture at its shown size (cache)
    cx: f64,
    cy: f64,
    cw: f64,
    ch: f64,
    // Picture placement in the area, from the last draw
    ox: f64,
    oy: f64,
    scale: f64,
    drag: c_int,
    start_x: f64,
    start_y: f64,
    start_w: f64,
    start_h: f64,
}

fn clamp_i(x: c_int, lo: c_int, hi: c_int) -> c_int {
    if x > hi {
        hi
    } else if x < lo {
        lo
    } else {
        x
    }
}

fn clamp_d(x: f64, lo: f64, hi: f64) -> f64 {
    if x > hi {
        hi
    } else if x < lo {
        lo
    } else {
        x
    }
}

/// pixbuf as a premultiplied cairo image surface (GDK converts the pixels)
unsafe fn surface_from_pixbuf(pb: *mut pixbuf::GdkPixbuf) -> *mut cairo::cairo_surface_t {
    let w = pixbuf::gdk_pixbuf_get_width(pb);
    let h = pixbuf::gdk_pixbuf_get_height(pb);
    let bytes = pixbuf::gdk_pixbuf_read_pixel_bytes(pb);
    let format = if pixbuf::gdk_pixbuf_get_has_alpha(pb) != 0 { gdk::GDK_MEMORY_R8G8B8A8 } else { gdk::GDK_MEMORY_R8G8B8 };
    let texture = gdk::gdk_memory_texture_new(w, h, format, bytes, pixbuf::gdk_pixbuf_get_rowstride(pb) as usize);
    gl::g_bytes_unref(bytes);
    let surface = cairo::cairo_image_surface_create(cairo::FORMAT_A_RGB32, w, h);
    cairo::cairo_surface_flush(surface);
    gdk::gdk_texture_download(texture.cast(), cairo::cairo_image_surface_get_data(surface),
                              cairo::cairo_image_surface_get_stride(surface) as usize);
    cairo::cairo_surface_mark_dirty(surface);
    gobject::g_object_unref(texture.cast());
    surface
}

/// Draw image with relative crop (0..1) into destination rectangle
///
/// # Safety
/// `cr` NULL or a cairo context, `full_path` NULL or a C string.
pub unsafe extern "C" fn canvas_draw_cropped_image(cr: *mut cairo::cairo_t, full_path: *const c_char, crop_x: f64,
                                                   crop_y: f64, crop_w: f64, crop_h: f64, dest_w: c_int,
                                                   dest_h: c_int) {
    if cr.is_null() || full_path.is_null() || dest_w <= 0 || dest_h <= 0 {
        return;
    }
    let mut err: *mut gl::GError = null_mut();
    let pb = pixbuf::gdk_pixbuf_new_from_file(full_path, &mut err);
    if pb.is_null() {
        if !err.is_null() {
            gl::g_error_free(err);
        }
        return;
    }
    let pw = pixbuf::gdk_pixbuf_get_width(pb);
    let ph = pixbuf::gdk_pixbuf_get_height(pb);
    let sub_x = clamp_i((crop_x * pw as f64) as c_int, 0, pw - 1);
    let sub_y = clamp_i((crop_y * ph as f64) as c_int, 0, ph - 1);
    let sub_w = clamp_i((crop_w * pw as f64) as c_int, 1, pw - sub_x);
    let sub_h = clamp_i((crop_h * ph as f64) as c_int, 1, ph - sub_y);

    let sub = pixbuf::gdk_pixbuf_new_subpixbuf(pb, sub_x, sub_y, sub_w, sub_h);
    let scaled = pixbuf::gdk_pixbuf_scale_simple(sub, dest_w, dest_h, pixbuf::GDK_INTERP_BILINEAR);
    if !scaled.is_null() {
        let surface = surface_from_pixbuf(scaled);
        cairo::cairo_set_source_surface(cr, surface, 0.0, 0.0);
        cairo::cairo_paint(cr);
        cairo::cairo_surface_destroy(surface);
        gobject::g_object_unref(scaled.cast());
    }
    gobject::g_object_unref(sub.cast());
    gobject::g_object_unref(pb.cast());
}

// --- Geometry --------------------------------------------------------------

unsafe fn pic_w(st: *const CropState) -> c_int {
    pixbuf::gdk_pixbuf_get_width((*st).pixbuf)
}

unsafe fn pic_h(st: *const CropState) -> c_int {
    pixbuf::gdk_pixbuf_get_height((*st).pixbuf)
}

/// Fit the picture in the area, centred, keeping its proportions
unsafe fn update_placement(st: *mut CropState, width: c_int, height: c_int) {
    let aw = (width as f64 - 2.0 * CROP_MARGIN).max(1.0);
    let ah = (height as f64 - 2.0 * CROP_MARGIN).max(1.0);
    let a = aw / pic_w(st) as f64;
    let b = ah / pic_h(st) as f64;
    (*st).scale = if a < b { a } else { b };
    (*st).ox = (width as f64 - pic_w(st) as f64 * (*st).scale) / 2.0;
    (*st).oy = (height as f64 - pic_h(st) as f64 * (*st).scale) / 2.0;
}

/// Frame in area coordinates
unsafe fn frame_rect(st: *const CropState) -> (f64, f64, f64, f64) {
    let sw = pic_w(st) as f64 * (*st).scale;
    let sh = pic_h(st) as f64 * (*st).scale;
    ((*st).ox + (*st).cx * sw, (*st).oy + (*st).cy * sh, (*st).cw * sw, (*st).ch * sh)
}

unsafe fn corner_point(st: *const CropState, corner: c_int) -> (f64, f64) {
    let (x, y, w, h) = frame_rect(st);
    (if corner == DRAG_TR || corner == DRAG_BR { x + w } else { x },
     if corner == DRAG_BL || corner == DRAG_BR { y + h } else { y })
}

/// What a press at (x, y) grabs: a corner (the nearest), the frame, or nothing
unsafe fn hit_test(st: *const CropState, x: f64, y: f64) -> c_int {
    if (*st).scale <= 0.0 {
        return DRAG_NONE;
    }
    let mut best = DRAG_NONE;
    let mut best_d = CROP_HIT_R;
    for c in DRAG_TL..=DRAG_BL {
        let (px, py) = corner_point(st, c);
        let d = (x - px).hypot(y - py);
        if d <= best_d {
            best_d = d;
            best = c;
        }
    }
    if best != DRAG_NONE {
        return best;
    }
    let (fx, fy, fw, fh) = frame_rect(st);
    if x >= fx && x <= fx + fw && y >= fy && y <= fy + fh {
        return DRAG_MOVE;
    }
    DRAG_NONE
}

fn drag_cursor(drag: c_int) -> *const c_char {
    match drag {
        DRAG_TL | DRAG_BR => c"nwse-resize".as_ptr(),
        DRAG_TR | DRAG_BL => c"nesw-resize".as_ptr(),
        DRAG_MOVE => c"move".as_ptr(),
        _ => std::ptr::null(),
    }
}

unsafe fn update_size_label(st: *mut CropState) {
    let w = ((*st).cw * pic_w(st) as f64).round() as c_int;
    let h = ((*st).ch * pic_h(st) as f64).round() as c_int;
    // TRANSLATORS: size of the cropped picture, in pixels
    let format = tr("%1$d × %2$d pixels");
    let text = gl::g_strdup_printf(format.as_ptr(), w.max(1), h.max(1));
    gtk::gtk_label_set_text((*st).size_label.cast(), text);
    gl::g_free(text.cast());
}

unsafe fn crop_changed(st: *mut CropState) {
    update_size_label(st);
    gtk::gtk_widget_queue_draw((*st).area);
}

// --- Drawing ---------------------------------------------------------------

fn rgb(role: c_int) -> (f64, f64, f64) {
    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
    // SAFETY: writable doubles
    unsafe { palette_rgb(role, &mut r, &mut g, &mut b) };
    (r, g, b)
}

unsafe fn draw_handle(cr: *mut cairo::cairo_t, x: f64, y: f64) {
    let (fr, fg, fb) = rgb(PAL_FOCUS_RING as c_int);
    let (br, bg, bb) = rgb(PAL_BG_VIEW as c_int);
    cairo::cairo_new_sub_path(cr);
    cairo::cairo_arc(cr, x, y, CROP_HANDLE_R, 0.0, 2.0 * PI);
    cairo::cairo_set_source_rgb(cr, br, bg, bb);
    cairo::cairo_fill_preserve(cr);
    cairo::cairo_set_source_rgb(cr, fr, fg, fb);
    cairo::cairo_set_line_width(cr, 2.0);
    cairo::cairo_stroke(cr);
}

unsafe extern "C" fn on_crop_draw(_area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, width: c_int,
                                  height: c_int, user_data: *mut c_void) {
    let st = user_data as *mut CropState;
    if (*st).pixbuf.is_null() {
        return;
    }
    update_placement(st, width, height);
    let sw = ((pic_w(st) as f64 * (*st).scale).round() as c_int).max(1);
    let sh = ((pic_h(st) as f64 * (*st).scale).round() as c_int).max(1);
    if (*st).scaled.is_null() || cairo::cairo_image_surface_get_width((*st).scaled) != sw
        || cairo::cairo_image_surface_get_height((*st).scaled) != sh
    {
        if !(*st).scaled.is_null() {
            cairo::cairo_surface_destroy((*st).scaled);
            (*st).scaled = null_mut();
        }
        let scaled = pixbuf::gdk_pixbuf_scale_simple((*st).pixbuf, sw, sh, pixbuf::GDK_INTERP_BILINEAR);
        if !scaled.is_null() {
            (*st).scaled = surface_from_pixbuf(scaled);
            gobject::g_object_unref(scaled.cast());
        }
    }
    if (*st).scaled.is_null() {
        return;
    }
    let px = (*st).ox.round();
    let py = (*st).oy.round();
    cairo::cairo_set_source_surface(cr, (*st).scaled, px, py);
    cairo::cairo_rectangle(cr, px, py, sw as f64, sh as f64);
    cairo::cairo_fill(cr);

    // Dim what is cut off
    let (x, y, w, h) = frame_rect(st);
    let (br, bg, bb) = rgb(PAL_BG_VIEW as c_int);
    cairo::cairo_save(cr);
    cairo::cairo_set_fill_rule(cr, cairo::FILL_RULE_EVEN_ODD);
    cairo::cairo_rectangle(cr, px, py, sw as f64, sh as f64);
    cairo::cairo_rectangle(cr, x, y, w, h);
    cairo::cairo_set_source_rgba(cr, br, bg, bb, 0.65);
    cairo::cairo_fill(cr);
    cairo::cairo_restore(cr);

    // Frame, rule-of-thirds guides, corner handles
    let (fr, fg, fb) = rgb(PAL_FOCUS_RING as c_int);
    cairo::cairo_set_source_rgba(cr, fr, fg, fb, 0.45);
    cairo::cairo_set_line_width(cr, 1.0);
    for i in 1..=2 {
        let i = i as f64;
        cairo::cairo_move_to(cr, x + w * i / 3.0, y);
        cairo::cairo_line_to(cr, x + w * i / 3.0, y + h);
        cairo::cairo_move_to(cr, x, y + h * i / 3.0);
        cairo::cairo_line_to(cr, x + w, y + h * i / 3.0);
    }
    cairo::cairo_stroke(cr);
    cairo::cairo_set_source_rgb(cr, fr, fg, fb);
    cairo::cairo_set_line_width(cr, 1.5);
    cairo::cairo_rectangle(cr, x, y, w, h);
    cairo::cairo_stroke(cr);
    for c in DRAG_TL..=DRAG_BL {
        let (hx, hy) = corner_point(st, c);
        draw_handle(cr, hx, hy);
    }
}

// --- Pointer ---------------------------------------------------------------

unsafe extern "C" fn on_motion(_motion: *mut c_void, x: f64, y: f64, user_data: *mut c_void) {
    let st = user_data as *mut CropState;
    if (*st).drag != DRAG_NONE {
        return;
    }
    gtk::gtk_widget_set_cursor_from_name((*st).area, drag_cursor(hit_test(st, x, y)));
}

unsafe extern "C" fn on_drag_begin(gesture: *mut gtk::GtkGestureDrag, x: f64, y: f64, user_data: *mut c_void) {
    let st = user_data as *mut CropState;
    (*st).drag = hit_test(st, x, y);
    if (*st).drag == DRAG_NONE {
        gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_DENIED);
        return;
    }
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    (*st).start_x = (*st).cx;
    (*st).start_y = (*st).cy;
    (*st).start_w = (*st).cw;
    (*st).start_h = (*st).ch;
}

unsafe extern "C" fn on_drag_update(_gesture: *mut gtk::GtkGestureDrag, dx: f64, dy: f64, user_data: *mut c_void) {
    let st = user_data as *mut CropState;
    if (*st).drag == DRAG_NONE || (*st).scale <= 0.0 {
        return;
    }
    let ux = dx / (pic_w(st) as f64 * (*st).scale);
    let uy = dy / (pic_h(st) as f64 * (*st).scale);
    let min_w = 1.0f64.min(CROP_MIN_PX / pic_w(st) as f64);
    let min_h = 1.0f64.min(CROP_MIN_PX / pic_h(st) as f64);
    let mut left = (*st).start_x;
    let mut top = (*st).start_y;
    let mut right = (*st).start_x + (*st).start_w;
    let mut bottom = (*st).start_y + (*st).start_h;

    if (*st).drag == DRAG_MOVE {
        (*st).cx = clamp_d((*st).start_x + ux, 0.0, 1.0 - (*st).start_w);
        (*st).cy = clamp_d((*st).start_y + uy, 0.0, 1.0 - (*st).start_h);
        crop_changed(st);
        return;
    }
    if (*st).drag == DRAG_TL || (*st).drag == DRAG_BL {
        left = clamp_d(left + ux, 0.0, right - min_w);
    } else {
        right = clamp_d(right + ux, left + min_w, 1.0);
    }
    if (*st).drag == DRAG_TL || (*st).drag == DRAG_TR {
        top = clamp_d(top + uy, 0.0, bottom - min_h);
    } else {
        bottom = clamp_d(bottom + uy, top + min_h, 1.0);
    }
    (*st).cx = left;
    (*st).cy = top;
    (*st).cw = right - left;
    (*st).ch = bottom - top;
    crop_changed(st);
}

unsafe extern "C" fn on_drag_end(_gesture: *mut gtk::GtkGestureDrag, _dx: f64, _dy: f64, user_data: *mut c_void) {
    (*(user_data as *mut CropState)).drag = DRAG_NONE;
}

// --- Dialog ----------------------------------------------------------------

unsafe extern "C" fn on_crop_dialog_response(dialog: *mut c_void, response: c_int, user_data: *mut c_void) {
    let st = user_data as *mut CropState;
    if response == RESPONSE_APPLY || response == RESPONSE_OK {
        if let Some(f) = (*st).on_done {
            f((*st).cx, (*st).cy, (*st).cw, (*st).ch, (*st).user_data);
        }
        app_dialog_destroy(dialog);
    } else if response == RESPONSE_REJECT {
        (*st).cx = 0.0;
        (*st).cy = 0.0;
        (*st).cw = 1.0;
        (*st).ch = 1.0;
        crop_changed(st);
    } else {
        app_dialog_destroy(dialog);
    }
}

unsafe extern "C" fn on_crop_state_destroy(data: *mut c_void) {
    let st = Box::from_raw(data as *mut CropState);
    if let Some(d) = st.destroy {
        d(st.user_data);
    }
    if !st.scaled.is_null() {
        cairo::cairo_surface_destroy(st.scaled);
    }
    if !st.pixbuf.is_null() {
        gobject::g_object_unref(st.pixbuf.cast());
    }
}

unsafe fn connect<F: Copy>(object: *mut c_void, signal: &CStr, handler: F, data: *mut c_void) {
    assert!(std::mem::size_of::<F>() == std::mem::size_of::<unsafe extern "C" fn()>());
    let h = std::mem::transmute_copy::<F, unsafe extern "C" fn()>(&handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(h), data, None, 0);
}

/// Show the Crop dialog (AppDialog) for a picture, starting from the crop
/// rectangle given (w or h <= 0: full picture). The dialog owns user_data
/// and calls destroy on it when it closes (destroy may be NULL).
///
/// # Safety
/// `parent_window` NULL or a window, `full_path` NULL or a C string.
pub unsafe extern "C" fn canvas_crop_dialog_show(parent_window: *mut gtk::GtkWindow, full_path: *const c_char, x: f64,
                                                 y: f64, w: f64, h: f64, on_done: CanvasCropCallback,
                                                 user_data: *mut c_void, destroy: gl::GDestroyNotify) {
    adopt();
    let mut pb: *mut pixbuf::GdkPixbuf = null_mut();
    if !parent_window.is_null() && !full_path.is_null() {
        pb = pixbuf::gdk_pixbuf_new_from_file(full_path, null_mut());
    }
    if pb.is_null() {
        if let Some(d) = destroy {
            d(user_data);
        }
        return;
    }
    let valid = w > 0.0 && h > 0.0 && x >= 0.0 && y >= 0.0 && x + w <= 1.0001 && y + h <= 1.0001;
    let cx = if valid { x } else { 0.0 };
    let cy = if valid { y } else { 0.0 };
    let st = Box::into_raw(Box::new(CropState {
        on_done,
        user_data,
        destroy,
        area: null_mut(),
        size_label: null_mut(),
        pixbuf: pb,
        scaled: null_mut(),
        cx,
        cy,
        cw: if valid { w.min(1.0 - cx) } else { 1.0 },
        ch: if valid { h.min(1.0 - cy) } else { 1.0 },
        ox: 0.0,
        oy: 0.0,
        scale: 0.0,
        drag: DRAG_NONE,
        start_x: 0.0,
        start_y: 0.0,
        start_w: 0.0,
        start_h: 0.0,
    }));

    let dlg = app_dialog_new_empty(tr("Crop Image").as_ptr(), parent_window);
    app_dialog_add_button(dlg.cast(), tr("_Reset").as_ptr(), RESPONSE_REJECT);
    app_dialog_add_button(dlg.cast(), tr("_Cancel").as_ptr(), RESPONSE_CANCEL);
    app_dialog_add_button(dlg.cast(), tr("_Apply").as_ptr(), RESPONSE_APPLY);
    app_dialog_set_default_response(dlg.cast(), RESPONSE_APPLY);
    gobject::g_object_set_data_full(dlg.cast(), c"crop-state".as_ptr(), st.cast(), Some(on_crop_state_destroy));
    type Response = unsafe extern "C" fn(*mut c_void, c_int, *mut c_void);
    connect(dlg.cast(), c"response", on_crop_dialog_response as Response, st.cast());

    // As large as the window allows, around the dialog's frame and buttons
    let win_w = gtk::gtk_widget_get_width(parent_window.cast());
    let win_h = gtk::gtk_widget_get_height(parent_window.cast());
    let area_w = 360.max((win_w as f64 * 0.85) as c_int - 48);
    let area_h = 240.max((win_h as f64 * 0.85) as c_int - 160);
    app_dialog_set_width(dlg.cast(), area_w + 32);

    let content = app_dialog_get_content_area(dlg.cast());
    gtk::gtk_box_set_spacing(content.cast(), 8);

    (*st).area = gtk::gtk_drawing_area_new();
    gtk::gtk_widget_set_size_request((*st).area, area_w, area_h);
    gtk::gtk_widget_set_hexpand((*st).area, TRUE);
    gtk::gtk_widget_set_vexpand((*st).area, TRUE);
    gtk::gtk_drawing_area_set_draw_func((*st).area.cast(), Some(on_crop_draw), st.cast(), None);
    gtk::gtk_box_append(content.cast(), (*st).area);

    let drag = gtk::gtk_gesture_drag_new();
    gtk::gtk_gesture_single_set_button(drag.cast(), gdk::GDK_BUTTON_PRIMARY as u32);
    type Drag = unsafe extern "C" fn(*mut gtk::GtkGestureDrag, f64, f64, *mut c_void);
    connect(drag.cast(), c"drag-begin", on_drag_begin as Drag, st.cast());
    connect(drag.cast(), c"drag-update", on_drag_update as Drag, st.cast());
    connect(drag.cast(), c"drag-end", on_drag_end as Drag, st.cast());
    gtk::gtk_widget_add_controller((*st).area, drag.cast());

    let motion = gtk::gtk_event_controller_motion_new();
    type Motion = unsafe extern "C" fn(*mut c_void, f64, f64, *mut c_void);
    connect(motion.cast(), c"motion", on_motion as Motion, st.cast());
    gtk::gtk_widget_add_controller((*st).area, motion);

    let hint = gtk::gtk_label_new(tr("Drag a corner to crop, the inside of the frame to move it.").as_ptr());
    gtk::gtk_widget_add_css_class(hint, c"dim-label".as_ptr());
    gtk::gtk_label_set_wrap(hint.cast(), TRUE);
    gtk::gtk_widget_set_halign(hint, gtk::GTK_ALIGN_START);
    (*st).size_label = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_widget_add_css_class((*st).size_label, c"dim-label".as_ptr());
    gtk::gtk_widget_set_hexpand((*st).size_label, TRUE);
    gtk::gtk_widget_set_halign((*st).size_label, gtk::GTK_ALIGN_END);
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 12);
    gtk::gtk_box_append(row.cast(), hint);
    gtk::gtk_box_append(row.cast(), (*st).size_label);
    gtk::gtk_box_append(content.cast(), row);
    update_size_label(st);

    app_dialog_present(dlg.cast());
}
