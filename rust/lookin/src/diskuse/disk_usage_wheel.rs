//! The wheel of the Disk Usage tab (a sunburst, src/diskuse/disk_usage_wheel.h),
//! one of the views under its breakdown: the folder shown in the hole at the
//! centre (name and size), what it holds in rings around it, each entry an
//! arc of its share of its folder, a few levels deep (the slimmest arcs left
//! out). An entry of the folder shown and everything below it take one
//! colour, paler at each level; files are grey. The row selected in the
//! breakdown is outlined; a click on an arc selects its row, a double click
//! opens a folder or shows a file in the explorer, a click in the hole goes
//! back to the parent folder; the tooltip names what is under the pointer.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::disk_scan::{disk_node_entries, disk_node_other_files_count, disk_node_path, DiskEntry, DiskNode};
use crate::core::disk_stats::disk_format_percent;
use crate::core::sunburst_layout::{sunburst_frame, sunburst_locate, sunburst_ring_radii, sunburst_split, SunburstFrame};
use crate::gettext::{ntr, tr};
use crate::glib::array_items;
use crate::theme::palette::{rgb, PAL_ACCENT, PAL_BADGE_FG, PAL_BG_BLOCK, PAL_BG_VIEW, PAL_FG_MUTED, PAL_FG_STRONG,
                            PAL_FG_SUBTLE, PAL_ICON_BLUE, PAL_ICON_GREEN, PAL_ICON_GREY, PAL_ICON_GREY_LIGHT,
                            PAL_ICON_ORANGE, PAL_ICON_PINK, PAL_ICON_PURPLE, PAL_ICON_RED, PAL_ICON_YELLOW};
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use std::f64::consts::PI;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;

extern "C" {
    fn pango_cairo_show_layout(cr: *mut c_void, layout: *mut c_void);
}

const WHEEL_KEY: &CStr = c"lookin-disk-usage-wheel";
/// levels drawn around the folder shown
const RINGS: u32 = 4;
/// arcs per folder; the smallest others are summed up
const MAX_ENTRIES: u32 = 200;
/// slimmest arc drawn (radians)
const MIN_ANGLE: f64 = 0.004;
/// shortest arc (pixels, at mid ring) that gets a name
const MIN_LABEL_ARC: f64 = 46.0;
const MARGIN: f64 = 6.0;
const PANGO_SCALE: f64 = 1024.0;

/// DiskUsageWheelHandlers
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DiskUsageWheelHandlers {
    /// A click: name of the entry of the folder shown that holds the point
    pub selected: Option<unsafe extern "C" fn(data: *mut c_void, name: *const c_char)>,
    /// A double click on a folder (any depth)
    pub open: Option<unsafe extern "C" fn(data: *mut c_void, folder: *mut DiskNode)>,
    /// A double click on a file: its full path
    pub reveal: Option<unsafe extern "C" fn(data: *mut c_void, path: *const c_char)>,
    /// A click in the hole: the parent folder
    pub up: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub data: *mut c_void,
}

#[derive(Clone, Copy, PartialEq)]
enum ArcKind {
    Dir,
    File,
    /// files not listed, or the smallest entries, summed up
    Other,
}

#[derive(Clone, Copy)]
struct Arc {
    /// angles, from the top, clockwise
    a0: f64,
    a1: f64,
    /// 0: an entry of the folder shown
    ring: u32,
    kind: ArcKind,
    /// ArcKind::Dir
    dir: *mut DiskNode,
    /// the folder holding it
    parent: *mut DiskNode,
    /// entry name (borrowed from the tree), NULL for ArcKind::Other
    name: *const c_char,
    /// name of the entry of the folder shown holding it, or NULL
    top: *const c_char,
    /// index of the entry of the folder shown holding it
    colour: usize,
    size: u64,
    /// ArcKind::Other: entries summed up
    count: u64,
}

struct Wheel {
    area: *mut Widget,
    handlers: DiskUsageWheelHandlers,
    /// folder drawn (borrowed), NULL: none
    node: *mut DiskNode,
    /// entry outlined
    selected: *mut c_char,
    /// parents before their content
    arcs: Vec<Arc>,
    /// arcs laid out for node
    laid: bool,
}

/// The colours of the entries of the folder shown, in turn
const COLOURS: [usize; 7] = [PAL_ICON_BLUE, PAL_ICON_GREEN, PAL_ICON_ORANGE, PAL_ICON_PURPLE, PAL_ICON_PINK,
                             PAL_ICON_YELLOW, PAL_ICON_RED];

unsafe fn lay_out(w: &mut Wheel, node: *mut DiskNode, a0: f64, a1: f64, ring: u32, top: *const c_char, colour: usize) {
    if ring >= RINGS || a1 - a0 < MIN_ANGLE {
        return;
    }
    let array = disk_node_entries(node, MAX_ENTRIES);
    let entries: Vec<DiskEntry> = array_items::<DiskEntry>(array).to_vec();
    glib::g_array_unref(array.cast());
    let n = entries.len();
    let weights: Vec<f64> = entries.iter().map(|e| e.size as f64).collect();
    let mut starts = vec![0.0f64; n + 1];
    // A folder whose content is not all in its entries keeps the rest empty
    let mut whole = 0.0;
    for &x in &weights {
        whole += x;
    }
    let size = (*node).size;
    let end = if size > 0 && whole < size as f64 { a0 + (a1 - a0) * whole / size as f64 } else { a1 };
    sunburst_split(weights.as_ptr(), n as u32, a0, end, starts.as_mut_ptr());
    for (i, e) in entries.iter().enumerate() {
        if starts[i + 1] - starts[i] < MIN_ANGLE {
            continue;
        }
        let mut arc = Arc { a0: starts[i], a1: starts[i + 1], ring, kind: ArcKind::Other, dir: null_mut(), parent: node,
                            name: null(), top: null(), colour: 0, size: e.size, count: 0 };
        if !e.dir.is_null() {
            arc.kind = ArcKind::Dir;
            arc.dir = e.dir;
            arc.name = (*e.dir).name;
        } else if !e.file.is_null() {
            arc.kind = ArcKind::File;
            arc.name = e.file;
        } else {
            arc.count = e.count;
        }
        arc.top = if ring == 0 { arc.name } else { top };
        arc.colour = if ring == 0 { i % COLOURS.len() } else { colour };
        w.arcs.push(arc);
        if arc.kind == ArcKind::Dir {
            lay_out(w, e.dir, arc.a0, arc.a1, ring + 1, arc.top, arc.colour);
        }
    }
}

unsafe fn ensure_layout(w: &mut Wheel) {
    if w.laid {
        return;
    }
    w.laid = true;
    w.arcs.clear();
    if !w.node.is_null() && (*w.node).size > 0 {
        let node = w.node;
        lay_out(w, node, 0.0, 2.0 * PI, 0, null(), 0);
    }
}

unsafe fn set_color(cr: *mut cairo::cairo_t, role: usize, alpha: f64) {
    let (r, g, b) = rgb(role);
    cairo::cairo_set_source_rgba(cr, r, g, b, alpha);
}

/// The path of an arc (cairo angles start at 3 o'clock)
unsafe fn arc_path(cr: *mut cairo::cairo_t, f: &SunburstFrame, a: &Arc) {
    let (mut inner, mut outer) = (0.0, 0.0);
    sunburst_ring_radii(f, a.ring, &mut inner, &mut outer);
    let (s, e) = (a.a0 - PI / 2.0, a.a1 - PI / 2.0);
    cairo::cairo_new_path(cr);
    cairo::cairo_arc(cr, f.cx, f.cy, outer - 0.5, s, e);
    cairo::cairo_arc_negative(cr, f.cx, f.cy, inner + 0.5, e, s);
    cairo::cairo_close_path(cr);
}

/// "12 other files", or "34 more" for the smallest entries summed up
unsafe fn other_text(a: &Arc) -> *mut c_char {
    let num = glib::g_strdup_printf(c"%lu".as_ptr(), a.count as std::ffi::c_ulong);
    let format = if !a.parent.is_null() && a.count == disk_node_other_files_count(a.parent) {
        ntr("%s other file", "%s other files", a.count)
    } else {
        ntr("%s more", "%s more", a.count)
    };
    let text = glib::g_strdup_printf(format.as_ptr(), num);
    glib::g_free(num.cast());
    text
}

/// text centred on (x, y), cut to width
unsafe fn draw_centred(cr: *mut cairo::cairo_t, layout: *mut pango::PangoLayout, text: *const c_char, x: f64, y: f64,
                       width: f64, role: usize) {
    pango::pango_layout_set_text(layout, text, -1);
    pango::pango_layout_set_width(layout, (f64::max(width, 1.0) * PANGO_SCALE) as c_int);
    let (mut tw, mut th) = (0, 0);
    pango::pango_layout_get_pixel_size(layout, &mut tw, &mut th);
    set_color(cr, role, 1.0);
    cairo::cairo_move_to(cr, x - width / 2.0, y - th as f64 / 2.0);
    pango_cairo_show_layout(cr.cast(), layout.cast());
}

unsafe fn draw_hole(cr: *mut cairo::cairo_t, layout: *mut pango::PangoLayout, f: &SunburstFrame, node: &DiskNode) {
    set_color(cr, PAL_BG_BLOCK, 1.0);
    cairo::cairo_new_path(cr);
    cairo::cairo_arc(cr, f.cx, f.cy, f.hole - 1.0, 0.0, 2.0 * PI);
    cairo::cairo_fill(cr);
    let width = f.hole * 1.6;
    draw_centred(cr, layout, node.name, f.cx, f.cy - 8.0, width, PAL_FG_STRONG);
    let size = glib::g_format_size(node.size);
    draw_centred(cr, layout, size, f.cx, f.cy + 8.0, width, PAL_FG_MUTED);
    glib::g_free(size.cast());
}

unsafe extern "C" fn on_draw(area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, width: c_int, height: c_int,
                             data: *mut c_void) {
    let w = &mut *(data as *mut Wheel);
    set_color(cr, PAL_BG_VIEW, 1.0);
    cairo::cairo_paint(cr);
    let layout = gtk::gtk_widget_create_pango_layout(area.cast(), null());
    pango::pango_layout_set_ellipsize(layout, pango::PANGO_ELLIPSIZE_END);
    pango::pango_layout_set_single_paragraph_mode(layout, 1);
    pango::pango_layout_set_alignment(layout, pango::PANGO_ALIGN_CENTER);
    if w.node.is_null() || (*w.node).size == 0 {
        pango::pango_layout_set_alignment(layout, pango::PANGO_ALIGN_LEFT);
        let text = if w.node.is_null() { tr("The wheel comes once the folder is read") } else { tr("(empty)") };
        pango::pango_layout_set_text(layout, text.as_ptr(), -1);
        pango::pango_layout_set_width(layout, ((width - 24).max(1) as f64 * PANGO_SCALE) as c_int);
        set_color(cr, PAL_FG_SUBTLE, 1.0);
        cairo::cairo_move_to(cr, 12.0, 10.0);
        pango_cairo_show_layout(cr.cast(), layout.cast());
        gobject::g_object_unref(layout.cast());
        return;
    }
    ensure_layout(w);
    let f = sunburst_frame(width as f64, height as f64, RINGS, MARGIN);
    for a in &w.arcs {
        arc_path(cr, &f, a);
        match a.kind {
            ArcKind::Dir => set_color(cr, COLOURS[a.colour], 0.9 - 0.17 * a.ring as f64),
            ArcKind::File => set_color(cr, PAL_ICON_GREY, 0.55),
            ArcKind::Other => set_color(cr, PAL_ICON_GREY_LIGHT, 0.45),
        }
        cairo::cairo_fill(cr);
    }
    // The names of the entries of the folder shown, where they fit
    for a in &w.arcs {
        if a.ring != 0 || a.name.is_null() {
            continue;
        }
        let (mut inner, mut outer) = (0.0, 0.0);
        sunburst_ring_radii(&f, 0, &mut inner, &mut outer);
        let (mid_r, mid_a) = ((inner + outer) / 2.0, (a.a0 + a.a1) / 2.0);
        let arc_len = mid_r * (a.a1 - a.a0);
        if arc_len < MIN_LABEL_ARC {
            continue;
        }
        let (x, y) = (f.cx + mid_r * mid_a.sin(), f.cy - mid_r * mid_a.cos());
        draw_centred(cr, layout, a.name, x, y, f64::min(arc_len, f.ring * 2.2), PAL_BADGE_FG);
    }
    // The entry selected in the breakdown
    if !w.selected.is_null() {
        for a in &w.arcs {
            if a.ring != 0 || glib::g_strcmp0(a.name, w.selected) != 0 {
                continue;
            }
            arc_path(cr, &f, a);
            set_color(cr, PAL_ACCENT, 1.0);
            cairo::cairo_set_line_width(cr, 2.0);
            cairo::cairo_stroke(cr);
            break;
        }
    }
    draw_hole(cr, layout, &f, &*w.node);
    gobject::g_object_unref(layout.cast());
}

/// The arc under (x, y), None if none; the bool true in the hole
unsafe fn arc_at(w: &Wheel, x: f64, y: f64) -> (Option<Arc>, bool) {
    if w.node.is_null() || (*w.node).size == 0 {
        return (None, false);
    }
    let f = sunburst_frame(gtk::gtk_widget_get_width(w.area) as f64, gtk::gtk_widget_get_height(w.area) as f64, RINGS,
                           MARGIN);
    let (mut ring, mut angle): (c_int, f64) = (0, 0.0);
    if sunburst_locate(&f, x, y, &mut ring, &mut angle) == 0 {
        return (None, false);
    }
    if ring < 0 {
        return (None, true);
    }
    let found = w.arcs.iter().find(|a| a.ring as c_int == ring && angle >= a.a0 && angle < a.a1).copied();
    (found, false)
}

/// Full path of an arc, NULL for ArcKind::Other
unsafe fn arc_path_name(a: &Arc) -> *mut c_char {
    match a.kind {
        ArcKind::Dir => disk_node_path(a.dir),
        ArcKind::File => {
            let dir = disk_node_path(a.parent);
            let path = glib::g_build_filename(dir, a.name, null::<c_char>());
            glib::g_free(dir.cast());
            path
        }
        ArcKind::Other => null_mut(),
    }
}

unsafe extern "C" fn on_query_tooltip(_widget: *mut Widget, x: c_int, y: c_int, _keyboard: Gboolean,
                                      tooltip: *mut gtk::GtkTooltip, data: *mut c_void) -> Gboolean {
    let w = &*(data as *const Wheel);
    let (a, hole) = arc_at(w, x as f64, y as f64);
    if hole && !(*w.node).parent.is_null() {
        let text = tr("Parent Folder");
        gtk::gtk_tooltip_set_text(tooltip, text.as_ptr());
        return 1;
    }
    let Some(a) = a else { return 0 };
    let path = arc_path_name(&a);
    let what = if !path.is_null() {
        glib::g_strdup(path)
    } else {
        let parent = disk_node_path(a.parent);
        let other = other_text(&a);
        let what = glib::g_strdup_printf(c"%s (%s)".as_ptr(), other, parent);
        glib::g_free(other.cast());
        glib::g_free(parent.cast());
        what
    };
    let size = glib::g_format_size(a.size);
    let pct = disk_format_percent(a.size, (*w.node).size);
    let text = glib::g_strdup_printf(c"%s\n%s · %s".as_ptr(), what, size, pct);
    gtk::gtk_tooltip_set_text(tooltip, text);
    for p in [text, pct, size, what, path] {
        glib::g_free(p.cast());
    }
    1
}

unsafe extern "C" fn on_pressed(gesture: *mut gtk::GtkGestureClick, n_press: c_int, x: f64, y: f64, data: *mut c_void) {
    let w = &*(data as *const Wheel);
    let h = w.handlers;
    let (a, hole) = arc_at(w, x, y);
    if hole {
        gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
        if n_press == 1 && !(*w.node).parent.is_null() {
            if let Some(up) = h.up {
                up(h.data);
            }
        }
        return;
    }
    let Some(a) = a else { return };
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    if n_press == 1 {
        if let (false, Some(selected)) = (a.top.is_null(), h.selected) {
            selected(h.data, a.top);
        }
        return;
    }
    if n_press != 2 {
        return;
    }
    if let (ArcKind::Dir, Some(open)) = (a.kind, h.open) {
        open(h.data, a.dir);
    } else if let (ArcKind::File, Some(reveal)) = (a.kind, h.reveal) {
        let path = arc_path_name(&a);
        reveal(h.data, path);
        glib::g_free(path.cast());
    }
}

unsafe extern "C" fn wheel_free(data: *mut c_void) {
    let w = Box::from_raw(data as *mut Wheel);
    glib::g_free(w.selected.cast());
}

/// An extern "C" callback of any signature as the GCallback g_signal_connect_data() takes
macro_rules! callback {
    ($f:expr, $t:ty) => {
        Some(std::mem::transmute::<$t, unsafe extern "C" fn()>($f))
    };
}

type PressedHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);
type TooltipHandler = unsafe extern "C" fn(*mut Widget, c_int, c_int, Gboolean, *mut gtk::GtkTooltip, *mut c_void) -> Gboolean;

/// # Safety
/// `handlers` is NULL or valid; its functions take its data.
#[no_mangle]
pub unsafe extern "C" fn disk_usage_wheel_new(handlers: *const DiskUsageWheelHandlers) -> *mut Widget {
    let handlers = handlers.as_ref().copied().unwrap_or(DiskUsageWheelHandlers { selected: None, open: None,
                                                                                  reveal: None, up: None,
                                                                                  data: null_mut() });
    let area = gtk::gtk_drawing_area_new();
    let w = Box::into_raw(Box::new(Wheel { area, handlers, node: null_mut(), selected: null_mut(), arcs: Vec::new(),
                                           laid: false }));
    gtk::gtk_widget_add_css_class(area, c"du-map".as_ptr());
    gtk::gtk_widget_set_hexpand(area, 1);
    gtk::gtk_widget_set_vexpand(area, 1);
    gtk::gtk_widget_set_size_request(area, -1, 80);
    gtk::gtk_drawing_area_set_draw_func(area.cast(), Some(on_draw), w.cast(), None);
    gtk::gtk_widget_set_has_tooltip(area, 1);
    gobject::g_signal_connect_data(area.cast(), c"query-tooltip".as_ptr(), callback!(on_query_tooltip, TooltipHandler),
                                   w.cast(), None, 0);
    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), gtk4::gdk::ffi::GDK_BUTTON_PRIMARY as u32);
    gobject::g_signal_connect_data(click.cast(), c"pressed".as_ptr(), callback!(on_pressed, PressedHandler), w.cast(),
                                   None, 0);
    gtk::gtk_widget_add_controller(area, click.cast());
    gobject::g_object_set_data_full(area.cast(), WHEEL_KEY.as_ptr(), w.cast(), Some(wheel_free));
    area
}

unsafe fn wheel_state(wheel: *mut Widget) -> *mut Wheel {
    if wheel.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data(wheel.cast(), WHEEL_KEY.as_ptr()) as *mut Wheel
    }
}

/// Draw node (borrowed until the next call); NULL: a note that the wheel
/// comes once the folder is read
///
/// # Safety
/// `wheel` is NULL or a widget, `node` NULL or a node alive until the next call.
#[no_mangle]
pub unsafe extern "C" fn disk_usage_wheel_show(wheel: *mut Widget, node: *mut DiskNode) {
    let Some(w) = wheel_state(wheel).as_mut() else { return };
    w.node = node;
    w.laid = false;
    w.arcs.clear();
    gtk::gtk_widget_queue_draw(w.area);
}

/// Outline the entry of the folder shown named name (NULL: none)
///
/// # Safety
/// `wheel` is NULL or a widget, `name` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn disk_usage_wheel_select(wheel: *mut Widget, name: *const c_char) {
    let Some(w) = wheel_state(wheel).as_mut() else { return };
    if glib::g_strcmp0(w.selected, name) == 0 {
        return;
    }
    glib::g_free(w.selected.cast());
    w.selected = glib::g_strdup(name);
    gtk::gtk_widget_queue_draw(w.area);
}
