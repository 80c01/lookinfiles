//! Pictures of the Canvas page cropped (canvas/canvas_crop.rs): drawn
//! with their crop rectangle, and the Crop dialog: the whole picture, as
//! large as the window allows, under a crop frame. Dragging a corner handle
//! resizes the frame (the opposite corner stays), dragging inside it moves
//! it.

#![forbid(unsafe_code)]

use crate::core::jpeg_size::jpeg_file_too_large;
use crate::gettext::tr;
use crate::gtk_glue::adopt;
use crate::theme::palette::{palette_rgb, PAL_BG_VIEW, PAL_FOCUS_RING};
use crate::widgets::dialog::AppDialog;
use gtk4 as gtk;
use gtk4::cairo;
use gtk4::gdk_pixbuf::{InterpType, Pixbuf};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::ResponseType;
use std::cell::{Cell, RefCell};
use std::f64::consts::PI;
use std::path::Path;
use std::rc::{Rc, Weak};

const CROP_MARGIN: f64 = 14.0; // room around the picture to grab the handles
const CROP_HANDLE_R: f64 = 6.0; // drawn radius of a corner handle
const CROP_HIT_R: f64 = 14.0; // grab radius of a corner handle
const CROP_MIN_PX: f64 = 8.0; // smallest frame, in picture pixels

/// What the pointer drags: a corner of the frame, or the frame
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CropDrag {
    TopLeft,
    TopRight,
    BottomRight,
    BottomLeft,
    Move,
}

const CORNERS: [CropDrag; 4] = [CropDrag::TopLeft, CropDrag::TopRight, CropDrag::BottomRight, CropDrag::BottomLeft];

/// Called on Apply with the new crop rectangle (0..1): x, y, w, h
pub type CanvasCropCallback = Box<dyn Fn(f64, f64, f64, f64)>;

struct CropState {
    on_done: CanvasCropCallback,
    area: glib::WeakRef<gtk::DrawingArea>,
    size_label: glib::WeakRef<gtk::Label>,
    pixbuf: Pixbuf,                               // the picture, loaded once
    scaled: RefCell<Option<cairo::ImageSurface>>, // the picture at its shown size (cache)
    cx: Cell<f64>,
    cy: Cell<f64>,
    cw: Cell<f64>,
    ch: Cell<f64>,
    // Picture placement in the area, from the last draw
    ox: Cell<f64>,
    oy: Cell<f64>,
    scale: Cell<f64>,
    drag: Cell<Option<CropDrag>>,
    start: Cell<(f64, f64, f64, f64)>,
}

/// pixbuf as a premultiplied cairo image surface (GDK converts the pixels)
fn surface_from_pixbuf(pb: &Pixbuf) -> Option<cairo::ImageSurface> {
    let (w, h) = (pb.width(), pb.height());
    let format = if pb.has_alpha() { gtk::gdk::MemoryFormat::R8g8b8a8 } else { gtk::gdk::MemoryFormat::R8g8b8 };
    let texture = gtk::gdk::MemoryTexture::new(w, h, format, &pb.read_pixel_bytes(), pb.rowstride() as usize);
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).ok()?;
    let stride = surface.stride() as usize;
    surface.flush();
    {
        let mut data = surface.data().ok()?;
        texture.download(&mut data, stride);
    }
    surface.mark_dirty();
    Some(surface)
}

/// Draw the picture at full_path with relative crop (0..1) into a
/// destination rectangle of dest_w x dest_h at the origin
pub fn canvas_draw_cropped_image(
    cr: &cairo::Context,
    full_path: &Path,
    crop_x: f64,
    crop_y: f64,
    crop_w: f64,
    crop_h: f64,
    dest_w: i32,
    dest_h: i32,
) {
    if dest_w <= 0 || dest_h <= 0 {
        return;
    }
    if jpeg_file_too_large(full_path) {
        return;
    }
    let Ok(pb) = Pixbuf::from_file(full_path) else {
        return;
    };
    let (pw, ph) = (pb.width(), pb.height());
    let sub_x = ((crop_x * pw as f64) as i32).clamp(0, pw - 1);
    let sub_y = ((crop_y * ph as f64) as i32).clamp(0, ph - 1);
    let sub_w = ((crop_w * pw as f64) as i32).clamp(1, pw - sub_x);
    let sub_h = ((crop_h * ph as f64) as i32).clamp(1, ph - sub_y);
    let sub = pb.new_subpixbuf(sub_x, sub_y, sub_w, sub_h);
    let Some(surface) = sub.scale_simple(dest_w, dest_h, InterpType::Bilinear).as_ref().and_then(surface_from_pixbuf)
    else {
        return;
    };
    if cr.set_source_surface(&surface, 0.0, 0.0).is_ok() {
        let _ = cr.paint();
    }
}

// --- Geometry --------------------------------------------------------------

impl CropState {
    fn pic_w(&self) -> f64 {
        self.pixbuf.width() as f64
    }

    fn pic_h(&self) -> f64 {
        self.pixbuf.height() as f64
    }

    /// Fit the picture in the area, centred, keeping its proportions
    fn update_placement(&self, width: i32, height: i32) {
        let aw = (width as f64 - 2.0 * CROP_MARGIN).max(1.0);
        let ah = (height as f64 - 2.0 * CROP_MARGIN).max(1.0);
        let a = aw / self.pic_w();
        let b = ah / self.pic_h();
        let scale = if a < b { a } else { b };
        self.scale.set(scale);
        self.ox.set((width as f64 - self.pic_w() * scale) / 2.0);
        self.oy.set((height as f64 - self.pic_h() * scale) / 2.0);
    }

    /// Frame in area coordinates
    fn frame_rect(&self) -> (f64, f64, f64, f64) {
        let sw = self.pic_w() * self.scale.get();
        let sh = self.pic_h() * self.scale.get();
        (self.ox.get() + self.cx.get() * sw, self.oy.get() + self.cy.get() * sh, self.cw.get() * sw, self.ch.get() * sh)
    }

    fn corner_point(&self, corner: CropDrag) -> (f64, f64) {
        let (x, y, w, h) = self.frame_rect();
        (
            if corner == CropDrag::TopRight || corner == CropDrag::BottomRight { x + w } else { x },
            if corner == CropDrag::BottomLeft || corner == CropDrag::BottomRight { y + h } else { y },
        )
    }

    /// What a press at (x, y) grabs: a corner (the nearest), the frame, or
    /// nothing
    fn hit_test(&self, x: f64, y: f64) -> Option<CropDrag> {
        if self.scale.get() <= 0.0 {
            return None;
        }
        let mut best = None;
        let mut best_d = CROP_HIT_R;
        for c in CORNERS {
            let (px, py) = self.corner_point(c);
            let d = (x - px).hypot(y - py);
            if d <= best_d {
                best_d = d;
                best = Some(c);
            }
        }
        if best.is_some() {
            return best;
        }
        let (fx, fy, fw, fh) = self.frame_rect();
        if x >= fx && x <= fx + fw && y >= fy && y <= fy + fh {
            return Some(CropDrag::Move);
        }
        None
    }

    fn update_size_label(&self) {
        let w = ((self.cw.get() * self.pic_w()).round() as i32).max(1);
        let h = ((self.ch.get() * self.pic_h()).round() as i32).max(1);
        // TRANSLATORS: size of the cropped picture, in pixels
        let format = tr("%1$d × %2$d pixels");
        let text = format.replace("%1$d", &w.to_string()).replace("%2$d", &h.to_string());
        if let Some(label) = self.size_label.upgrade() {
            label.set_text(&text);
        }
    }

    fn crop_changed(&self) {
        self.update_size_label();
        if let Some(area) = self.area.upgrade() {
            area.queue_draw();
        }
    }
}

fn drag_cursor(drag: Option<CropDrag>) -> Option<&'static str> {
    match drag? {
        CropDrag::TopLeft | CropDrag::BottomRight => Some("nwse-resize"),
        CropDrag::TopRight | CropDrag::BottomLeft => Some("nesw-resize"),
        CropDrag::Move => Some("move"),
    }
}

// --- Drawing ---------------------------------------------------------------

fn draw_handle(cr: &cairo::Context, x: f64, y: f64) {
    let (fr, fg, fb) = palette_rgb(PAL_FOCUS_RING as i32);
    let (br, bg, bb) = palette_rgb(PAL_BG_VIEW as i32);
    cr.new_sub_path();
    cr.arc(x, y, CROP_HANDLE_R, 0.0, 2.0 * PI);
    cr.set_source_rgb(br, bg, bb);
    let _ = cr.fill_preserve();
    cr.set_source_rgb(fr, fg, fb);
    cr.set_line_width(2.0);
    let _ = cr.stroke();
}

fn on_crop_draw(st: &CropState, cr: &cairo::Context, width: i32, height: i32) {
    st.update_placement(width, height);
    let sw = ((st.pic_w() * st.scale.get()).round() as i32).max(1);
    let sh = ((st.pic_h() * st.scale.get()).round() as i32).max(1);
    let stale = st.scaled.borrow().as_ref().is_none_or(|s| s.width() != sw || s.height() != sh);
    if stale {
        let scaled = st.pixbuf.scale_simple(sw, sh, InterpType::Bilinear).as_ref().and_then(surface_from_pixbuf);
        *st.scaled.borrow_mut() = scaled;
    }
    let Some(scaled) = st.scaled.borrow().clone() else {
        return;
    };
    let px = st.ox.get().round();
    let py = st.oy.get().round();
    let _ = cr.set_source_surface(&scaled, px, py);
    cr.rectangle(px, py, sw as f64, sh as f64);
    let _ = cr.fill();

    // Dim what is cut off
    let (x, y, w, h) = st.frame_rect();
    let (br, bg, bb) = palette_rgb(PAL_BG_VIEW as i32);
    let _ = cr.save();
    cr.set_fill_rule(cairo::FillRule::EvenOdd);
    cr.rectangle(px, py, sw as f64, sh as f64);
    cr.rectangle(x, y, w, h);
    cr.set_source_rgba(br, bg, bb, 0.65);
    let _ = cr.fill();
    let _ = cr.restore();

    // Frame, rule-of-thirds guides, corner handles
    let (fr, fg, fb) = palette_rgb(PAL_FOCUS_RING as i32);
    cr.set_source_rgba(fr, fg, fb, 0.45);
    cr.set_line_width(1.0);
    for i in 1..=2 {
        let i = i as f64;
        cr.move_to(x + w * i / 3.0, y);
        cr.line_to(x + w * i / 3.0, y + h);
        cr.move_to(x, y + h * i / 3.0);
        cr.line_to(x + w, y + h * i / 3.0);
    }
    let _ = cr.stroke();
    cr.set_source_rgb(fr, fg, fb);
    cr.set_line_width(1.5);
    cr.rectangle(x, y, w, h);
    let _ = cr.stroke();
    for c in CORNERS {
        let (hx, hy) = st.corner_point(c);
        draw_handle(cr, hx, hy);
    }
}

// --- Pointer ---------------------------------------------------------------

fn on_drag_update(st: &CropState, dx: f64, dy: f64) {
    let Some(drag) = st.drag.get().filter(|_| st.scale.get() > 0.0) else { return };
    let ux = dx / (st.pic_w() * st.scale.get());
    let uy = dy / (st.pic_h() * st.scale.get());
    let min_w = 1.0f64.min(CROP_MIN_PX / st.pic_w());
    let min_h = 1.0f64.min(CROP_MIN_PX / st.pic_h());
    let (sx, sy, sw, sh) = st.start.get();
    let (mut left, mut top, mut right, mut bottom) = (sx, sy, sx + sw, sy + sh);

    if drag == CropDrag::Move {
        st.cx.set((sx + ux).clamp(0.0, 1.0 - sw));
        st.cy.set((sy + uy).clamp(0.0, 1.0 - sh));
        st.crop_changed();
        return;
    }
    if drag == CropDrag::TopLeft || drag == CropDrag::BottomLeft {
        left = (left + ux).clamp(0.0, right - min_w);
    } else {
        right = (right + ux).clamp(left + min_w, 1.0);
    }
    if drag == CropDrag::TopLeft || drag == CropDrag::TopRight {
        top = (top + uy).clamp(0.0, bottom - min_h);
    } else {
        bottom = (bottom + uy).clamp(top + min_h, 1.0);
    }
    st.cx.set(left);
    st.cy.set(top);
    st.cw.set(right - left);
    st.ch.set(bottom - top);
    st.crop_changed();
}

/// Runs f on the state while the dialog lives
fn with(weak: &Weak<CropState>, f: impl FnOnce(&CropState)) {
    if let Some(st) = weak.upgrade() {
        f(&st);
    }
}

// --- Dialog ----------------------------------------------------------------

fn on_response(dialog: &AppDialog, st: &CropState, response: ResponseType) {
    if response == ResponseType::Reject {
        st.cx.set(0.0);
        st.cy.set(0.0);
        st.cw.set(1.0);
        st.ch.set(1.0);
        st.crop_changed();
        return;
    }
    if response == ResponseType::Apply || response == ResponseType::Ok {
        (st.on_done)(st.cx.get(), st.cy.get(), st.cw.get(), st.ch.get());
    }
    dialog.destroy();
}

/// A new AppDialog for parent with the buttons of the Crop dialog, and its
/// content area
fn dialog_new(parent: &gtk::Window) -> (AppDialog, gtk::Box) {
    let dlg = AppDialog::new(Some(&tr("Crop Image")), Some(parent));
    dlg.add_button(&tr("_Reset"), ResponseType::Reject);
    dlg.add_button(&tr("_Cancel"), ResponseType::Cancel);
    dlg.add_button(&tr("_Apply"), ResponseType::Apply);
    dlg.set_default_response(ResponseType::Apply);
    let content = dlg.content_area();
    (dlg, content)
}

/// Show the Crop dialog (AppDialog) for the picture at full_path, starting
/// from the crop rectangle given (w or h <= 0: full picture); on_done is
/// called on Apply, and dropped when the dialog closes (or at once when the
/// picture cannot be read or there is no window)
pub fn canvas_crop_dialog_show(
    parent_window: Option<&gtk::Window>,
    full_path: Option<&Path>,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    on_done: CanvasCropCallback,
) {
    adopt();
    let (Some(parent), Some(path)) = (parent_window, full_path) else {
        return;
    };
    if jpeg_file_too_large(path) {
        return;
    }
    let Ok(pb) = Pixbuf::from_file(path) else {
        return;
    };
    let valid = w > 0.0 && h > 0.0 && x >= 0.0 && y >= 0.0 && x + w <= 1.0001 && y + h <= 1.0001;
    let cx = if valid { x } else { 0.0 };
    let cy = if valid { y } else { 0.0 };
    let st = Rc::new(CropState {
        on_done,
        area: glib::WeakRef::new(),
        size_label: glib::WeakRef::new(),
        pixbuf: pb,
        scaled: RefCell::new(None),
        cx: Cell::new(cx),
        cy: Cell::new(cy),
        cw: Cell::new(if valid { w.min(1.0 - cx) } else { 1.0 }),
        ch: Cell::new(if valid { h.min(1.0 - cy) } else { 1.0 }),
        ox: Cell::new(0.0),
        oy: Cell::new(0.0),
        scale: Cell::new(0.0),
        drag: Cell::new(None),
        start: Cell::new((0.0, 0.0, 0.0, 0.0)),
    });

    let (dlg, content) = dialog_new(parent);
    // The dialog holds the state (its handler goes with it); the widgets in
    // it see it while it lives
    let held = st.clone();
    dlg.connect_response(move |dialog, response| on_response(dialog, &held, response));
    let weak = Rc::downgrade(&st);

    // As large as the window allows, around the dialog's frame and buttons
    let area_w = 360.max((parent.width() as f64 * 0.85) as i32 - 48);
    let area_h = 240.max((parent.height() as f64 * 0.85) as i32 - 160);
    dlg.set_width(area_w + 32);
    content.set_spacing(8);

    let area = gtk::DrawingArea::new();
    area.set_size_request(area_w, area_h);
    area.set_hexpand(true);
    area.set_vexpand(true);
    area.set_draw_func(glib::clone!(
        #[strong]
        weak,
        move |_, cr, width, height| with(&weak, |st| on_crop_draw(st, cr, width, height))
    ));
    content.append(&area);
    st.area.set(Some(&area));

    let drag = gtk::GestureDrag::new();
    drag.set_button(gtk::gdk::BUTTON_PRIMARY);
    drag.connect_drag_begin(glib::clone!(
        #[strong]
        weak,
        move |gesture, x, y| with(&weak, |st| {
            st.drag.set(st.hit_test(x, y));
            if st.drag.get().is_none() {
                gesture.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            gesture.set_state(gtk::EventSequenceState::Claimed);
            st.start.set((st.cx.get(), st.cy.get(), st.cw.get(), st.ch.get()));
        })
    ));
    drag.connect_drag_update(glib::clone!(
        #[strong]
        weak,
        move |_, dx, dy| with(&weak, |st| on_drag_update(st, dx, dy))
    ));
    drag.connect_drag_end(glib::clone!(
        #[strong]
        weak,
        move |_, _, _| with(&weak, |st| st.drag.set(None))
    ));
    area.add_controller(drag);

    let motion = gtk::EventControllerMotion::new();
    motion.connect_motion(move |ctrl, x, y| {
        with(&weak, |st| {
            if st.drag.get().is_some() {
                return;
            }
            if let Some(area) = ctrl.widget() {
                area.set_cursor_from_name(drag_cursor(st.hit_test(x, y)));
            }
        })
    });
    area.add_controller(motion);

    let hint = gtk::Label::new(Some(&tr("Drag a corner to crop, the inside of the frame to move it.")));
    hint.add_css_class("dim-label");
    hint.set_wrap(true);
    hint.set_halign(gtk::Align::Start);
    let size_label = gtk::Label::new(None);
    size_label.add_css_class("dim-label");
    size_label.set_hexpand(true);
    size_label.set_halign(gtk::Align::End);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    row.append(&hint);
    row.append(&size_label);
    content.append(&row);
    st.size_label.set(Some(&size_label));
    st.update_size_label();
    drop(st);

    // Presented, the overlay holds the dialog
    dlg.present();
}
