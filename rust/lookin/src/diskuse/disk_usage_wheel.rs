//! The wheel of the Disk Usage tab (a sunburst, diskuse/disk_usage_wheel.rs),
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

use super::disk_usage_map::{disk_usage_map_c_handlers, FolderHandler, NameHandler};
use crate::core::disk_scan::{disk_node_entries, disk_node_other_files_count, disk_node_path, DiskEntry, DiskNode};
use crate::core::disk_stats::disk_format_percent;
use crate::core::sunburst_layout::{sunburst_frame, sunburst_locate, sunburst_ring_radii, sunburst_split, SunburstFrame};
use crate::gettext::{ntr, tr};
use crate::glib::array_items;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::theme::palette::{rgb, PAL_ACCENT, PAL_BADGE_FG, PAL_BG_BLOCK, PAL_BG_VIEW, PAL_FG_MUTED, PAL_FG_STRONG,
                            PAL_FG_SUBTLE, PAL_ICON_BLUE, PAL_ICON_GREEN, PAL_ICON_GREY, PAL_ICON_GREY_LIGHT,
                            PAL_ICON_ORANGE, PAL_ICON_PINK, PAL_ICON_PURPLE, PAL_ICON_RED, PAL_ICON_YELLOW};
use gtk4::cairo;
use gtk4::glib::ffi as glib;
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::f64::consts::PI;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::{null, null_mut};
use std::rc::Rc;

const WHEEL_KEY: &str = "lookin-disk-usage-wheel";
/// levels drawn around the folder shown
const RINGS: u32 = 4;
/// arcs per folder; the smallest others are summed up
const MAX_ENTRIES: u32 = 200;
/// slimmest arc drawn (radians)
const MIN_ANGLE: f64 = 0.004;
/// shortest arc (pixels, at mid ring) that gets a name
const MIN_LABEL_ARC: f64 = 46.0;
const MARGIN: f64 = 6.0;
const PANGO_SCALE: f64 = pango::SCALE as f64;

/// What a click on the wheel asks
#[derive(Clone, Default)]
pub struct DiskUsageWheelHandlers {
    /// A click: name of the entry of the folder shown that holds the point
    pub selected: Option<Rc<dyn Fn(&CStr)>>,
    /// A double click on a folder (any depth)
    pub open: Option<Rc<dyn Fn(*mut DiskNode)>>,
    /// A double click on a file: its full path
    pub reveal: Option<Rc<dyn Fn(&CStr)>>,
    /// A click in the hole: the parent folder
    pub up: Option<Rc<dyn Fn()>>,
}

/// The handlers of C-shaped functions taking data
///
/// # Safety
/// The functions take data, alive as long as the wheel.
pub unsafe fn disk_usage_wheel_c_handlers(selected: Option<NameHandler>, open: Option<FolderHandler>,
                                          reveal: Option<NameHandler>, up: Option<unsafe extern "C" fn(*mut c_void)>,
                                          data: *mut c_void) -> DiskUsageWheelHandlers {
    let h = disk_usage_map_c_handlers(selected, open, reveal, data);
    DiskUsageWheelHandlers { selected: h.selected, open: h.open, reveal: h.reveal,
                             up: up.map(|f| Rc::new(move || unsafe { f(data) }) as Rc<dyn Fn()>) }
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
    /// folder drawn (borrowed), NULL: none
    node: *mut DiskNode,
    /// entry outlined
    selected: Option<CString>,
    /// parents before their content
    arcs: Vec<Arc>,
    /// arcs laid out for node
    laid: bool,
}

/// The state of a wheel widget
struct WheelState {
    area: gtk4::glib::WeakRef<gtk4::DrawingArea>,
    handlers: DiskUsageWheelHandlers,
    wheel: RefCell<Wheel>,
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
    let weights: Vec<f64> = entries.iter().map(|e| e.size as f64).collect();
    // A folder whose content is not all in its entries keeps the rest empty
    let mut whole = 0.0;
    for &x in &weights {
        whole += x;
    }
    let size = (*node).size;
    let end = if size > 0 && whole < size as f64 { a0 + (a1 - a0) * whole / size as f64 } else { a1 };
    let starts = sunburst_split(&weights, a0, end);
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

fn set_color(cr: &cairo::Context, role: usize, alpha: f64) {
    let (r, g, b) = rgb(role);
    cr.set_source_rgba(r, g, b, alpha);
}

/// The path of an arc (cairo angles start at 3 o'clock)
fn arc_path(cr: &cairo::Context, f: &SunburstFrame, a: &Arc) {
    let (inner, outer) = sunburst_ring_radii(f, a.ring);
    let (s, e) = (a.a0 - PI / 2.0, a.a1 - PI / 2.0);
    cr.new_path();
    cr.arc(f.cx, f.cy, outer - 0.5, s, e);
    cr.arc_negative(f.cx, f.cy, inner + 0.5, e, s);
    cr.close_path();
}

/// "12 other files", or "34 more" for the smallest entries summed up
fn other_text(a: &Arc) -> String {
    // SAFETY: the parent of an arc is a live node of the folder shown
    let others = !a.parent.is_null() && a.count == unsafe { disk_node_other_files_count(a.parent) };
    let format = if others { ntr("%s other file", "%s other files", a.count) } else { ntr("%s more", "%s more", a.count) };
    format.to_string_lossy().replacen("%s", &a.count.to_string(), 1)
}

/// A string of the tree as text
fn text_of(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: a C string of the tree, alive with it
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// text centred on (x, y), cut to width
fn draw_centred(cr: &cairo::Context, layout: &pango::Layout, text: &str, x: f64, y: f64, width: f64, role: usize) {
    layout.set_text(text);
    layout.set_width((f64::max(width, 1.0) * PANGO_SCALE) as c_int);
    let (_, th) = layout.pixel_size();
    set_color(cr, role, 1.0);
    cr.move_to(x - width / 2.0, y - th as f64 / 2.0);
    pangocairo::functions::show_layout(cr, layout);
}

fn draw_hole(cr: &cairo::Context, layout: &pango::Layout, f: &SunburstFrame, node: &DiskNode) {
    set_color(cr, PAL_BG_BLOCK, 1.0);
    cr.new_path();
    cr.arc(f.cx, f.cy, f.hole - 1.0, 0.0, 2.0 * PI);
    let _ = cr.fill();
    let width = f.hole * 1.6;
    draw_centred(cr, layout, &text_of(node.name), f.cx, f.cy - 8.0, width, PAL_FG_STRONG);
    draw_centred(cr, layout, &gtk4::glib::format_size(node.size), f.cx, f.cy + 8.0, width, PAL_FG_MUTED);
}

fn draw(area: &gtk4::DrawingArea, cr: &cairo::Context, width: c_int, height: c_int, w: &mut Wheel) {
    set_color(cr, PAL_BG_VIEW, 1.0);
    let _ = cr.paint();
    let layout = area.create_pango_layout(None);
    layout.set_ellipsize(pango::EllipsizeMode::End);
    layout.set_single_paragraph_mode(true);
    layout.set_alignment(pango::Alignment::Center);
    // SAFETY: NULL or the node shown, alive until the next show
    let node = unsafe { w.node.as_ref() };
    let Some(node) = node.filter(|n| n.size > 0) else {
        layout.set_alignment(pango::Alignment::Left);
        let text = if node.is_none() { tr("The wheel comes once the folder is read") } else { tr("(empty)") };
        layout.set_text(&text.to_string_lossy());
        layout.set_width(((width - 24).max(1) as f64 * PANGO_SCALE) as c_int);
        set_color(cr, PAL_FG_SUBTLE, 1.0);
        cr.move_to(12.0, 10.0);
        pangocairo::functions::show_layout(cr, &layout);
        return;
    };
    // SAFETY: the node shown, alive until the next show
    unsafe { ensure_layout(w) };
    let f = sunburst_frame(width as f64, height as f64, RINGS, MARGIN);
    for a in &w.arcs {
        arc_path(cr, &f, a);
        match a.kind {
            ArcKind::Dir => set_color(cr, COLOURS[a.colour], 0.9 - 0.17 * a.ring as f64),
            ArcKind::File => set_color(cr, PAL_ICON_GREY, 0.55),
            ArcKind::Other => set_color(cr, PAL_ICON_GREY_LIGHT, 0.45),
        }
        let _ = cr.fill();
    }
    // The names of the entries of the folder shown, where they fit
    for a in &w.arcs {
        if a.ring != 0 || a.name.is_null() {
            continue;
        }
        let (inner, outer) = sunburst_ring_radii(&f, 0);
        let (mid_r, mid_a) = ((inner + outer) / 2.0, (a.a0 + a.a1) / 2.0);
        let arc_len = mid_r * (a.a1 - a.a0);
        if arc_len < MIN_LABEL_ARC {
            continue;
        }
        let (x, y) = (f.cx + mid_r * mid_a.sin(), f.cy - mid_r * mid_a.cos());
        draw_centred(cr, &layout, &text_of(a.name), x, y, f64::min(arc_len, f.ring * 2.2), PAL_BADGE_FG);
    }
    // The entry selected in the breakdown
    if let Some(selected) = &w.selected {
        for a in &w.arcs {
            // SAFETY: NULL or a name of the tree
            if a.ring != 0 || a.name.is_null() || unsafe { CStr::from_ptr(a.name) } != selected.as_c_str() {
                continue;
            }
            arc_path(cr, &f, a);
            set_color(cr, PAL_ACCENT, 1.0);
            cr.set_line_width(2.0);
            let _ = cr.stroke();
            break;
        }
    }
    draw_hole(cr, &layout, &f, node);
}

/// The arc under (x, y) of an area of that size, None if none; the bool
/// true in the hole
fn arc_at(w: &Wheel, area: &gtk4::DrawingArea, x: f64, y: f64) -> (Option<Arc>, bool) {
    // SAFETY: NULL or the node shown, alive until the next show
    if unsafe { w.node.as_ref() }.is_none_or(|n| n.size == 0) {
        return (None, false);
    }
    let f = sunburst_frame(area.width() as f64, area.height() as f64, RINGS, MARGIN);
    let Some((ring, angle)) = sunburst_locate(&f, x, y) else {
        return (None, false);
    };
    if ring < 0 {
        return (None, true);
    }
    let found = w.arcs.iter().find(|a| a.ring as c_int == ring && angle >= a.a0 && angle < a.a1).copied();
    (found, false)
}

/// The full path of a node of the tree
fn node_path(node: *const DiskNode) -> Vec<u8> {
    // SAFETY: a live node of the folder shown; the new string taken here
    unsafe { crate::glib::take(disk_node_path(node)) }.unwrap_or_default()
}

/// Full path of an arc, None for ArcKind::Other
fn arc_path_name(a: &Arc) -> Option<Vec<u8>> {
    match a.kind {
        ArcKind::Dir => Some(node_path(a.dir)),
        ArcKind::File => {
            let dir = node_path(a.parent);
            // SAFETY: the name of a file of the tree
            let name = unsafe { CStr::from_ptr(a.name) }.to_bytes();
            let path = std::path::Path::new(&crate::glib::path_from_bytes(&dir)).join(crate::glib::path_from_bytes(name));
            Some(path.into_os_string().into_encoded_bytes())
        }
        ArcKind::Other => None,
    }
}

/// The folder shown has a parent
fn has_parent(w: &Wheel) -> bool {
    // SAFETY: the node shown, alive until the next show
    unsafe { w.node.as_ref() }.is_some_and(|n| !n.parent.is_null())
}

fn query_tooltip(w: &Wheel, area: &gtk4::DrawingArea, x: c_int, y: c_int, tooltip: &gtk4::Tooltip) -> bool {
    let (a, hole) = arc_at(w, area, x as f64, y as f64);
    if hole && has_parent(w) {
        tooltip.set_text(Some(&tr("Parent Folder").to_string_lossy()));
        return true;
    }
    let Some(a) = a else { return false };
    let what = match arc_path_name(&a) {
        Some(path) => String::from_utf8_lossy(&path).into_owned(),
        None => format!("{} ({})", other_text(&a), String::from_utf8_lossy(&node_path(a.parent))),
    };
    // SAFETY: the node shown (an arc found); the new string taken here
    let pct = unsafe { crate::glib::take(disk_format_percent(a.size, (*w.node).size)) }.unwrap_or_default();
    tooltip.set_text(Some(&format!("{}\n{} · {}", what, gtk4::glib::format_size(a.size), String::from_utf8_lossy(&pct))));
    true
}

fn pressed(st: &WheelState, area: &gtk4::DrawingArea, gesture: &gtk4::GestureClick, n_press: c_int, x: f64, y: f64) {
    let h = &st.handlers;
    let ((a, hole), parent) = {
        let w = st.wheel.borrow();
        (arc_at(&w, area, x, y), has_parent(&w))
    };
    if hole {
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        if n_press == 1 && parent {
            if let Some(up) = &h.up {
                up();
            }
        }
        return;
    }
    let Some(a) = a else { return };
    gesture.set_state(gtk4::EventSequenceState::Claimed);
    if n_press == 1 {
        if let (false, Some(selected)) = (a.top.is_null(), &h.selected) {
            // SAFETY: a name of the tree
            selected(unsafe { CStr::from_ptr(a.top) });
        }
        return;
    }
    if n_press != 2 {
        return;
    }
    if let (ArcKind::Dir, Some(open)) = (a.kind, &h.open) {
        open(a.dir);
    } else if let (ArcKind::File, Some(reveal)) = (a.kind, &h.reveal) {
        reveal(&crate::glib::cstring(&arc_path_name(&a).unwrap_or_default()));
    }
}

/// The wheel; handlers: what a click asks
pub fn disk_usage_wheel_new(handlers: DiskUsageWheelHandlers) -> gtk4::Widget {
    let area = gtk4::DrawingArea::new();
    let st = Rc::new(WheelState {
        area: area.downgrade(),
        handlers,
        wheel: RefCell::new(Wheel { node: null_mut(), selected: None, arcs: Vec::new(), laid: false }),
    });
    area.add_css_class("du-map");
    area.set_hexpand(true);
    area.set_vexpand(true);
    area.set_size_request(-1, 80);
    let weak = Rc::downgrade(&st);
    area.set_draw_func(move |area, cr, width, height| {
        if let Some(st) = weak.upgrade() {
            draw(area, cr, width, height, &mut st.wheel.borrow_mut());
        }
    });
    area.set_has_tooltip(true);
    let weak = Rc::downgrade(&st);
    area.connect_query_tooltip(move |widget, x, y, _, tooltip| {
        let Some(area) = widget.downcast_ref::<gtk4::DrawingArea>() else { return false };
        weak.upgrade().is_some_and(|st| query_tooltip(&st.wheel.borrow(), area, x, y, tooltip))
    });
    let click = gtk4::GestureClick::new();
    click.set_button(gtk4::gdk::BUTTON_PRIMARY);
    let weak = Rc::downgrade(&st);
    click.connect_pressed(move |gesture, n_press, x, y| {
        let Some(st) = weak.upgrade() else { return };
        let Some(area) = st.area.upgrade() else { return };
        pressed(&st, &area, gesture, n_press, x, y);
    });
    area.add_controller(click);
    set_rust_data(&area, WHEEL_KEY, st);
    area.upcast()
}

/// Draw node (borrowed until the next call); NULL: a note that the wheel
/// comes once the folder is read
///
/// # Safety
/// `node` is NULL or a node alive until the next call.
pub unsafe fn disk_usage_wheel_show(wheel: &gtk4::Widget, node: *mut DiskNode) {
    let Some(st) = rust_data::<_, WheelState>(wheel, WHEEL_KEY) else { return };
    {
        let mut w = st.wheel.borrow_mut();
        w.node = node;
        w.laid = false;
        w.arcs.clear();
    }
    if let Some(area) = st.area.upgrade() {
        area.queue_draw();
    }
}

/// Outline the entry of the folder shown named name (None: none)
pub fn disk_usage_wheel_select(wheel: &gtk4::Widget, name: Option<&CStr>) {
    let Some(st) = rust_data::<_, WheelState>(wheel, WHEEL_KEY) else { return };
    {
        let mut w = st.wheel.borrow_mut();
        if w.selected.as_deref() == name {
            return;
        }
        w.selected = name.map(CStr::to_owned);
    }
    if let Some(area) = st.area.upgrade() {
        area.queue_draw();
    }
}
