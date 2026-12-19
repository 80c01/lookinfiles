//! The top-bar workspace minimap (a part of workspace.rs, see
//! workspace/workspace.rs): a miniature of each workspace's panels, the
//! '+' button, and its clicks, hover and scroll.

use crate::core::app_types::{AppData, VirtualLayout, MAX_VIRTUAL_LAYOUTS};
use crate::theme::palette::{self, PAL_ACCENT, PAL_ACCENT_FG, PAL_ANSI_BRIGHT_GREEN, PAL_BG_BAR, PAL_BG_HOVER, PAL_BG_SELECTED,
                            PAL_BG_VIEW, PAL_BORDER_STRONG, PAL_FG, PAL_FG_SUBTLE, PAL_SYN_ESCAPE};
use crate::widgets::add_button::add_button_draw;
use crate::workspace::workspace::{clamp, view_get, workspace_add, workspace_remove, workspace_switch,
                                  SPLIT_SIDE_DEFAULT_SHARE};
use crate::workspace::workspace_menu::workspace_menu_popup;
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_int, c_void, CStr};
use std::f64::consts::PI;

type Widget = gtk::GtkWidget;

const WS_CELL_W: c_int = 32;
const WS_ADD_W: c_int = 22; // ADD_BUTTON_WIDTH
const WS_CELL_H: c_int = 20;
const WS_CELL_GAP: c_int = 5;
const WS_PAD_X: c_int = 2;
const WS_PAD_Y: c_int = 2;

/// GDK_BUTTON_PRIMARY / MIDDLE / SECONDARY
const BUTTON_PRIMARY: u32 = gtk4::gdk::ffi::GDK_BUTTON_PRIMARY as u32;
const BUTTON_MIDDLE: u32 = gtk4::gdk::ffi::GDK_BUTTON_MIDDLE as u32;
const BUTTON_SECONDARY: u32 = gtk4::gdk::ffi::GDK_BUTTON_SECONDARY as u32;

const MAX_WS: c_int = MAX_VIRTUAL_LAYOUTS as c_int;

unsafe fn ws_at(app: *mut AppData, idx: c_int) -> *mut VirtualLayout {
    (&raw mut (*app).workspaces).cast::<VirtualLayout>().add(idx as usize)
}

pub(crate) unsafe fn ws_minimap_update_size(app: *mut AppData) {
    if app.is_null() || (*app).workspace_view.is_null() || (*view_get(app)).minimap.is_null() {
        return;
    }
    let v = view_get(app);
    let n = (*app).num_workspaces;
    let has_add = n < MAX_WS;
    let total_w = WS_PAD_X * 2 + n * WS_CELL_W + (n - 1) * WS_CELL_GAP + if has_add { WS_CELL_GAP + WS_ADD_W } else { 0 };
    let total_h = WS_CELL_H + WS_PAD_Y * 2;
    gtk::gtk_drawing_area_set_content_width((*v).minimap.cast(), total_w);
    gtk::gtk_drawing_area_set_content_height((*v).minimap.cast(), total_h);
    gtk::gtk_widget_queue_draw((*v).minimap);
}

/// Palette colour a, mixed with t of colour b, at alpha
unsafe fn set_source_mix(cr: *mut cairo::cairo_t, a: usize, b: usize, t: f64, alpha: f64) {
    let (ar, ag, ab) = palette::rgb(a);
    let (br, bg, bb) = palette::rgb(b);
    cairo::cairo_set_source_rgba(cr, ar + (br - ar) * t, ag + (bg - ag) * t, ab + (bb - ab) * t, alpha);
}

unsafe fn set_source_role(cr: *mut cairo::cairo_t, role: usize, alpha: f64) {
    set_source_mix(cr, role, role, 0.0, alpha);
}

unsafe fn fill_rect(cr: *mut cairo::cairo_t, x: f64, y: f64, w: f64, h: f64) {
    cairo::cairo_rectangle(cr, x, y, w, h);
    cairo::cairo_fill(cr);
}

/// The preview and the editor panel of a miniature, in their order
unsafe fn draw_mini_center(cr: *mut cairo::cairo_t, ws: &VirtualLayout, x: f64, y: f64, w: f64, h: f64, alpha: f64) {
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

unsafe fn draw_rounded_rect(cr: *mut cairo::cairo_t, x: f64, y: f64, w: f64, h: f64, r: f64) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let mut r = r;
    if r > w * 0.5 {
        r = w * 0.5;
    }
    if r > h * 0.5 {
        r = h * 0.5;
    }
    cairo::cairo_new_sub_path(cr);
    cairo::cairo_arc(cr, x + w - r, y + r, r, -PI * 0.5, 0.0);
    cairo::cairo_arc(cr, x + w - r, y + h - r, r, 0.0, PI * 0.5);
    cairo::cairo_arc(cr, x + r, y + h - r, r, PI * 0.5, PI);
    cairo::cairo_arc(cr, x + r, y + r, r, PI, PI * 1.5);
    cairo::cairo_close_path(cr);
}

unsafe extern "C" fn on_ws_minimap_draw(_area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, _width: c_int, height: c_int,
                                        data: gffi::gpointer) {
    let app = data as *mut AppData;
    let v = view_get(app);
    let start_y = (height - WS_CELL_H) as f64 * 0.5;

    for i in 0..(*app).num_workspaces {
        let ws = &*ws_at(app, i);
        let is_active = i == (*app).current_ws;
        let is_hover = i == (*v).hover;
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
        cairo::cairo_fill_preserve(cr);

        if is_active {
            set_source_role(cr, PAL_ACCENT, 1.0);
            cairo::cairo_set_line_width(cr, 1.5);
        } else if is_hover {
            set_source_role(cr, PAL_FG_SUBTLE, 1.0);
            cairo::cairo_set_line_width(cr, 1.0);
        } else {
            set_source_role(cr, PAL_BORDER_STRONG, 1.0);
            cairo::cairo_set_line_width(cr, 1.0);
        }
        cairo::cairo_stroke(cr);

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
                if ws.right_orient == gtk::GTK_ORIENTATION_VERTICAL {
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
    if (*app).num_workspaces < MAX_WS {
        let add_hover = (*v).hover == (*app).num_workspaces;
        let ax = (WS_PAD_X + (*app).num_workspaces * (WS_CELL_W + WS_CELL_GAP)) as f64;
        add_button_draw(cr.cast(), ax, start_y, WS_ADD_W as f64, WS_CELL_H as f64, add_hover as i32);
    }
}

/// Returns 0..num_workspaces-1 for a workspace cell, num_workspaces for '+', or -1
unsafe fn ws_index_at_x(app: *mut AppData, x: f64) -> c_int {
    for i in 0..(*app).num_workspaces {
        let bx = (WS_PAD_X + i * (WS_CELL_W + WS_CELL_GAP)) as f64;
        if x >= bx && x <= bx + WS_CELL_W as f64 {
            return i;
        }
    }
    if (*app).num_workspaces < MAX_WS {
        let ax = (WS_PAD_X + (*app).num_workspaces * (WS_CELL_W + WS_CELL_GAP)) as f64;
        if x >= ax && x <= ax + WS_ADD_W as f64 {
            return (*app).num_workspaces;
        }
    }
    -1
}

unsafe extern "C" fn on_ws_minimap_pressed(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, x: f64, y: f64,
                                           data: gffi::gpointer) {
    let app = data as *mut AppData;
    let button = gtk::gtk_gesture_single_get_current_button(gesture.cast());
    let idx = ws_index_at_x(app, x);
    if idx < 0 {
        return;
    }
    if idx == (*app).num_workspaces {
        if button == BUTTON_PRIMARY {
            workspace_add(app);
        }
        return;
    }
    if button == BUTTON_SECONDARY {
        let map: Option<gtk4::Widget> = gtk4::glib::translate::from_glib_none((*view_get(app)).minimap);
        if let Some(map) = map {
            workspace_menu_popup(app, &map, x, y, idx, |app, idx| unsafe { workspace_remove(app, idx) });
        }
    } else if button == BUTTON_MIDDLE {
        workspace_remove(app, idx);
    } else if button == BUTTON_PRIMARY {
        workspace_switch(app, idx);
    }
}

unsafe extern "C" fn on_ws_minimap_motion(_ctrl: *mut gtk::GtkEventControllerMotion, x: f64, _y: f64, data: gffi::gpointer) {
    let app = data as *mut AppData;
    let v = view_get(app);
    let idx = ws_index_at_x(app, x);
    if idx != (*v).hover {
        (*v).hover = idx;
        gtk::gtk_widget_queue_draw((*v).minimap);
    }
}

unsafe extern "C" fn on_ws_minimap_leave(_ctrl: *mut gtk::GtkEventControllerMotion, data: gffi::gpointer) {
    let app = data as *mut AppData;
    let v = view_get(app);
    if (*v).hover != -1 {
        (*v).hover = -1;
        gtk::gtk_widget_queue_draw((*v).minimap);
    }
}

unsafe extern "C" fn on_ws_minimap_scroll(_ctrl: *mut gtk::GtkEventControllerScroll, dx: f64, dy: f64,
                                          data: gffi::gpointer) -> gffi::gboolean {
    let app = data as *mut AppData;
    if (*app).num_workspaces <= 1 {
        return 0;
    }
    let step = if dy > 0.0 || dx > 0.0 {
        1
    } else if dy < 0.0 || dx < 0.0 {
        -1
    } else {
        0
    };
    if step != 0 {
        let next = ((*app).current_ws + step + (*app).num_workspaces) % (*app).num_workspaces;
        workspace_switch(app, next);
        return 1;
    }
    0
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

/// # Safety
/// `app` the application.
pub unsafe extern "C" fn create_workspace_minimap(app: *mut AppData) -> *mut Widget {
    let area = gtk::gtk_drawing_area_new();
    gtk::gtk_widget_set_valign(area, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_tooltip_text(area, c"Workspaces: left-click to switch, click '+' to add new workspace (Alt++), right-click for the menu, middle-click to close (Alt+-)".as_ptr());
    gtk::gtk_drawing_area_set_draw_func(area.cast(), Some(on_ws_minimap_draw), app.cast(), None);

    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), 0);
    connect(click.cast(), c"pressed", on_ws_minimap_pressed as *const (), app.cast());
    gtk::gtk_widget_add_controller(area, click.cast());

    let motion = gtk::gtk_event_controller_motion_new();
    connect(motion.cast(), c"motion", on_ws_minimap_motion as *const (), app.cast());
    connect(motion.cast(), c"leave", on_ws_minimap_leave as *const (), app.cast());
    gtk::gtk_widget_add_controller(area, motion);

    let scroll = gtk::gtk_event_controller_scroll_new(gtk::GTK_EVENT_CONTROLLER_SCROLL_BOTH_AXES);
    connect(scroll.cast(), c"scroll", on_ws_minimap_scroll as *const (), app.cast());
    gtk::gtk_widget_add_controller(area, scroll);

    (*view_get(app)).minimap = area;
    ws_minimap_update_size(app);
    area
}
