//! The top-bar workspace minimap (a part of workspace.rs, see
//! workspace/workspace.rs): a miniature of each workspace's panels, the
//! '+' button, and its clicks, hover and scroll.
//!
//! AppData stays a raw pointer until step 6: the functions taking `app`
//! want the application.

use crate::core::app_types::{AppData, VirtualLayout, MAX_VIRTUAL_LAYOUTS};
use crate::theme::palette::{self, PAL_ACCENT, PAL_ACCENT_FG, PAL_ANSI_BRIGHT_GREEN, PAL_BG_BAR, PAL_BG_HOVER, PAL_BG_SELECTED,
                            PAL_BG_VIEW, PAL_BORDER_STRONG, PAL_FG, PAL_FG_SUBTLE, PAL_SYN_ESCAPE};
use crate::widgets::add_button;
use crate::workspace::workspace::{clamp, view_get, workspace_add, workspace_remove, workspace_switch, WorkspaceView,
                                  SPLIT_SIDE_DEFAULT_SHARE};
use crate::workspace::workspace_menu::workspace_menu_popup;
use gtk4::cairo;
use gtk4::glib;
use gtk4::prelude::*;
use std::f64::consts::PI;
use std::ffi::c_int;

const WS_CELL_W: c_int = 32;
const WS_ADD_W: c_int = 22; // ADD_BUTTON_WIDTH
const WS_CELL_H: c_int = 20;
const WS_CELL_GAP: c_int = 5;
const WS_PAD_X: c_int = 2;
const WS_PAD_Y: c_int = 2;

/// GDK_BUTTON_PRIMARY / MIDDLE / SECONDARY
const BUTTON_PRIMARY: u32 = gtk4::gdk::BUTTON_PRIMARY;
const BUTTON_MIDDLE: u32 = gtk4::gdk::BUTTON_MIDDLE;
const BUTTON_SECONDARY: u32 = gtk4::gdk::BUTTON_SECONDARY;

const MAX_WS: c_int = MAX_VIRTUAL_LAYOUTS as c_int;

/// The number of workspaces and the current one
fn counts(app: *mut AppData) -> (c_int, c_int) {
    // SAFETY: the application (step 6)
    unsafe { ((*app).num_workspaces, (*app).current_ws) }
}

/// Workspace idx of the application
fn ws_at<'a>(app: *mut AppData, idx: c_int) -> &'a VirtualLayout {
    // SAFETY: the application (step 6), idx below its number of workspaces
    unsafe { &(*app).workspaces[idx as usize] }
}

/// The workspace view state of the application (created on first use)
fn view<'a>(app: *mut AppData) -> &'a mut WorkspaceView {
    // SAFETY: the application (step 6); its view lives as long as it does
    unsafe { &mut *view_get(app) }
}

/// The minimap of the application, None before create_workspace_minimap()
fn minimap(app: *mut AppData) -> Option<gtk4::DrawingArea> {
    let w = view(app).minimap;
    // SAFETY: NULL or the live drawing area of create_workspace_minimap()
    let w: Option<gtk4::Widget> = unsafe { glib::translate::from_glib_none(w) };
    w.and_then(|w| w.downcast().ok())
}

/// Size the minimap for the number of workspaces (`app` NULL or the
/// application)
pub(crate) fn ws_minimap_update_size(app: *mut AppData) {
    // SAFETY: NULL or the application (step 6)
    if app.is_null() || unsafe { (*app).workspace_view.is_null() } {
        return;
    }
    let Some(area) = minimap(app) else { return };
    let (n, _) = counts(app);
    let has_add = n < MAX_WS;
    let total_w = WS_PAD_X * 2 + n * WS_CELL_W + (n - 1) * WS_CELL_GAP + if has_add { WS_CELL_GAP + WS_ADD_W } else { 0 };
    let total_h = WS_CELL_H + WS_PAD_Y * 2;
    area.set_content_width(total_w);
    area.set_content_height(total_h);
    area.queue_draw();
}

/// Palette colour a, mixed with t of colour b, at alpha
fn set_source_mix(cr: &cairo::Context, a: usize, b: usize, t: f64, alpha: f64) {
    let (ar, ag, ab) = palette::rgb(a);
    let (br, bg, bb) = palette::rgb(b);
    cr.set_source_rgba(ar + (br - ar) * t, ag + (bg - ag) * t, ab + (bb - ab) * t, alpha);
}

fn set_source_role(cr: &cairo::Context, role: usize, alpha: f64) {
    set_source_mix(cr, role, role, 0.0, alpha);
}

fn fill_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64) {
    cr.rectangle(x, y, w, h);
    let _ = cr.fill();
}

/// The preview and the editor panel of a miniature, in their order
fn draw_mini_center(cr: &cairo::Context, ws: &VirtualLayout, x: f64, y: f64, w: f64, h: f64, alpha: f64) {
    if ws.preview_vis != 0 && ws.editor_dedicated != 0 {
        let pw = w * clamp(ws.editor_frac, 0.20, 0.80) - 0.8;
        let ew = w - pw - 1.5;
        let px = if ws.editor_first != 0 { x + ew + 1.5 } else { x };
        let ex = if ws.editor_first != 0 { x } else { x + pw + 1.5 };
        set_source_role(cr, PAL_FG, alpha); // Preview
        fill_rect(cr, px, y, pw, h);
        set_source_role(cr, PAL_SYN_ESCAPE, alpha); // Editor
        fill_rect(cr, ex, y, ew, h);
    } else {
        set_source_role(cr, if ws.preview_vis != 0 { PAL_FG } else { PAL_SYN_ESCAPE }, alpha); // Preview or Editor
        fill_rect(cr, x, y, w, h);
    }
}

fn draw_rounded_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let r = r.min(w * 0.5).min(h * 0.5);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI * 0.5, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI * 0.5);
    cr.arc(x + r, y + h - r, r, PI * 0.5, PI);
    cr.arc(x + r, y + r, r, PI, PI * 1.5);
    cr.close_path();
}

fn draw_minimap(app: *mut AppData, cr: &cairo::Context, height: c_int) {
    let hover = view(app).hover;
    let (num, current) = counts(app);
    let start_y = (height - WS_CELL_H) as f64 * 0.5;

    for i in 0..num {
        let ws = ws_at(app, i);
        let is_active = i == current;
        let is_hover = i == hover;
        let bx = (WS_PAD_X + i * (WS_CELL_W + WS_CELL_GAP)) as f64;
        let by = start_y;

        // Outer desktop frame
        draw_rounded_rect(cr, bx, by, WS_CELL_W as f64, WS_CELL_H as f64, 3.0);
        if is_active {
            set_source_mix(cr, PAL_BG_BAR, PAL_BG_SELECTED, 0.4, 1.0);
        } else if is_hover {
            set_source_role(cr, PAL_BG_HOVER, 1.0);
        } else {
            set_source_role(cr, PAL_BG_VIEW, 1.0);
        }
        let _ = cr.fill_preserve();

        if is_active {
            set_source_role(cr, PAL_ACCENT, 1.0);
            cr.set_line_width(1.5);
        } else if is_hover {
            set_source_role(cr, PAL_FG_SUBTLE, 1.0);
            cr.set_line_width(1.0);
        } else {
            set_source_role(cr, PAL_BORDER_STRONG, 1.0);
            cr.set_line_width(1.0);
        }
        let _ = cr.stroke();

        // Inner miniature panes
        let ix = bx + 2.5;
        let iy = by + 2.5;
        let iw = WS_CELL_W as f64 - 5.0;
        let ih = WS_CELL_H as f64 - 5.0;
        let alpha = if is_active { 0.82 } else if is_hover { 0.58 } else { 0.38 };

        let mut rx = ix;
        let mut rw = iw;

        let center_vis = ws.preview_vis != 0 || ws.editor_dedicated != 0;
        let term_vis = ws.term_vis != 0;

        if ws.files_vis != 0 {
            let fw = if center_vis || term_vis {
                iw * clamp(if ws.main_frac > 0.0 { ws.main_frac } else { SPLIT_SIDE_DEFAULT_SHARE }, 0.22, 0.72) - 0.8
            } else {
                iw
            };
            set_source_role(cr, PAL_ACCENT_FG, alpha); // Files
            fill_rect(cr, ix, iy, fw, ih);
            rx = ix + fw + 1.5;
            rw = iw - fw - 1.5;
        }

        if rw > 1.0 && (center_vis || term_vis) {
            if center_vis && term_vis {
                if ws.right_orient == gtk4::ffi::GTK_ORIENTATION_VERTICAL {
                    let ph = ih * clamp(ws.right_frac, 0.25, 0.75) - 0.8;
                    // Top: Center area
                    draw_mini_center(cr, ws, rx, iy, rw, ph, alpha);
                    // Bottom: Terminal
                    set_source_role(cr, PAL_ANSI_BRIGHT_GREEN, alpha); // Terminal
                    fill_rect(cr, rx, iy + ph + 1.5, rw, ih - ph - 1.5);
                } else {
                    let pw = rw * clamp(ws.right_frac, 0.25, 0.75) - 0.8;
                    // Left: Center area
                    draw_mini_center(cr, ws, rx, iy, pw, ih, alpha);
                    // Right: Terminal
                    set_source_role(cr, PAL_ANSI_BRIGHT_GREEN, alpha); // Terminal
                    fill_rect(cr, rx + pw + 1.5, iy, rw - pw - 1.5, ih);
                }
            } else if center_vis {
                draw_mini_center(cr, ws, rx, iy, rw, ih, alpha);
            } else if term_vis {
                set_source_role(cr, PAL_ANSI_BRIGHT_GREEN, alpha); // Terminal
                fill_rect(cr, rx, iy, rw, ih);
            }
        }
    }

    // Draw the '+' Add Workspace button at the right end (Ubuntu style)
    if num < MAX_WS {
        let ax = (WS_PAD_X + num * (WS_CELL_W + WS_CELL_GAP)) as f64;
        add_button::draw(cr, ax, start_y, WS_ADD_W as f64, WS_CELL_H as f64, hover == num);
    }
}

/// Returns 0..num_workspaces-1 for a workspace cell, num_workspaces for '+', or -1
fn ws_index_at_x(app: *mut AppData, x: f64) -> c_int {
    let (num, _) = counts(app);
    for i in 0..num {
        let bx = (WS_PAD_X + i * (WS_CELL_W + WS_CELL_GAP)) as f64;
        if x >= bx && x <= bx + WS_CELL_W as f64 {
            return i;
        }
    }
    if num < MAX_WS {
        let ax = (WS_PAD_X + num * (WS_CELL_W + WS_CELL_GAP)) as f64;
        if x >= ax && x <= ax + WS_ADD_W as f64 {
            return num;
        }
    }
    -1
}

fn on_pressed(app: *mut AppData, area: &gtk4::DrawingArea, button: u32, x: f64, y: f64) {
    let idx = ws_index_at_x(app, x);
    if idx < 0 {
        return;
    }
    if idx == counts(app).0 {
        if button == BUTTON_PRIMARY {
            // SAFETY: the application
            unsafe { workspace_add(app) };
        }
        return;
    }
    if button == BUTTON_SECONDARY {
        // SAFETY: the application, an index of its workspaces
        workspace_menu_popup(app, area, x, y, idx, |app, idx| unsafe { workspace_remove(app, idx) });
    } else if button == BUTTON_MIDDLE {
        // SAFETY: the application, an index of its workspaces
        unsafe { workspace_remove(app, idx) };
    } else if button == BUTTON_PRIMARY {
        // SAFETY: the application, an index of its workspaces
        unsafe { workspace_switch(app, idx) };
    }
}

/// The workspace under the pointer becomes idx (-1: none)
fn set_hover(app: *mut AppData, area: &gtk4::DrawingArea, idx: c_int) {
    let v = view(app);
    if idx != v.hover {
        v.hover = idx;
        area.queue_draw();
    }
}

fn on_scroll(app: *mut AppData, dx: f64, dy: f64) -> glib::Propagation {
    let (num, current) = counts(app);
    if num <= 1 {
        return glib::Propagation::Proceed;
    }
    let step = if dy > 0.0 || dx > 0.0 {
        1
    } else if dy < 0.0 || dx < 0.0 {
        -1
    } else {
        0
    };
    if step == 0 {
        return glib::Propagation::Proceed;
    }
    // SAFETY: the application, an index of its workspaces
    unsafe { workspace_switch(app, (current + step + num) % num) };
    glib::Propagation::Stop
}

/// The minimap of the top bar (`app` the application)
pub fn create_workspace_minimap(app: *mut AppData) -> gtk4::DrawingArea {
    let area = gtk4::DrawingArea::new();
    area.set_valign(gtk4::Align::Center);
    area.set_tooltip_text(Some("Workspaces: left-click to switch, click '+' to add new workspace (Alt++), right-click for the menu, middle-click to close (Alt+-)"));
    area.set_draw_func(move |_, cr, _width, height| draw_minimap(app, cr, height));

    let click = gtk4::GestureClick::new();
    click.set_button(0);
    click.connect_pressed(glib::clone!(#[weak] area, move |gesture, _n, x, y| {
        on_pressed(app, &area, gesture.current_button(), x, y);
    }));
    area.add_controller(click);

    let motion = gtk4::EventControllerMotion::new();
    motion.connect_motion(glib::clone!(#[weak] area, move |_, x, _y| set_hover(app, &area, ws_index_at_x(app, x))));
    motion.connect_leave(glib::clone!(#[weak] area, move |_| set_hover(app, &area, -1)));
    area.add_controller(motion);

    let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
    scroll.connect_scroll(move |_, dx, dy| on_scroll(app, dx, dy));
    area.add_controller(scroll);

    view(app).minimap = glib::translate::ToGlibPtr::<*mut gtk4::ffi::GtkWidget>::to_glib_none(area.upcast_ref::<gtk4::Widget>()).0;
    ws_minimap_update_size(app);
    area
}
