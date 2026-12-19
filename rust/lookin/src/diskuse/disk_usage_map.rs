//! The treemap of the Disk Usage tab (diskuse/disk_usage_map.rs), under
//! its breakdown: the folder shown as nested rectangles whose areas are the
//! sizes of what it holds (folders drawn with their name and their own
//! content, a few levels deep; files coloured by kind). The row selected in
//! the breakdown is outlined; a click on a rectangle selects its row, a
//! double click opens a folder or shows a file in the explorer; the tooltip
//! names what is under the pointer.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::disk_scan::{disk_node_entries, disk_node_other_files_count, disk_node_path, DiskEntry, DiskNode};
use crate::core::disk_stats::{disk_format_percent, disk_kind_of_extension};
use crate::core::treemap_layout::{squarify, TreemapRect};
use crate::gettext::{ntr, tr};
use crate::glib::array_items;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::theme::palette::{rgb, PAL_ACCENT, PAL_BADGE_FG, PAL_BG_BLOCK, PAL_BG_VIEW, PAL_BORDER, PAL_FG_SUBTLE,
                            PAL_FG_TEXT, PAL_ICON_BLUE, PAL_ICON_GREEN, PAL_ICON_GREY, PAL_ICON_GREY_LIGHT,
                            PAL_ICON_ORANGE, PAL_ICON_PINK, PAL_ICON_PURPLE, PAL_ICON_RED, PAL_ICON_YELLOW};
use gtk4::cairo;
use gtk4::glib::ffi as glib;
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::{null, null_mut};
use std::rc::Rc;

const MAP_KEY: &str = "lookin-disk-usage-map";
/// folder levels drawn inside the folder shown
const MAX_DEPTH: u32 = 3;
/// rectangles per folder; the smallest others are summed up
const MAX_ENTRIES: u32 = 300;
/// height of a folder's name strip
const HEADER: f64 = 16.0;
/// smallest rectangle that gets a name
const MIN_LABEL_W: f64 = 44.0;
const MIN_LABEL_H: f64 = 15.0;
const PANGO_SCALE: f64 = pango::SCALE as f64;

// DiskKind
const KIND_DOCUMENTS: c_int = 0;
const KIND_IMAGES: c_int = 1;
const KIND_VIDEOS: c_int = 2;
const KIND_AUDIO: c_int = 3;
const KIND_ARCHIVES: c_int = 4;
const KIND_CODE: c_int = 5;
const KIND_PROGRAMS: c_int = 6;

/// What a click on the map asks
#[derive(Clone, Default)]
pub struct DiskUsageMapHandlers {
    /// A click: name of the entry of the folder shown that holds the point
    pub selected: Option<Rc<dyn Fn(&CStr)>>,
    /// A double click on a folder (any depth)
    pub open: Option<Rc<dyn Fn(*mut DiskNode)>>,
    /// A double click on a file: its full path
    pub reveal: Option<Rc<dyn Fn(&CStr)>>,
}

/// A C-shaped handler of a name (selected, reveal)
pub type NameHandler = unsafe extern "C" fn(data: *mut c_void, name: *const c_char);
/// A C-shaped handler of a folder (open)
pub type FolderHandler = unsafe extern "C" fn(data: *mut c_void, folder: *mut DiskNode);

/// The handlers of C-shaped functions taking data
///
/// # Safety
/// The functions take data, alive as long as the map.
pub unsafe fn disk_usage_map_c_handlers(selected: Option<NameHandler>, open: Option<FolderHandler>,
                                        reveal: Option<NameHandler>, data: *mut c_void) -> DiskUsageMapHandlers {
    let name = |f: NameHandler| Rc::new(move |name: &CStr| unsafe { f(data, name.as_ptr()) }) as Rc<dyn Fn(&CStr)>;
    DiskUsageMapHandlers {
        selected: selected.map(name),
        open: open.map(|f| Rc::new(move |folder: *mut DiskNode| unsafe { f(data, folder) }) as Rc<dyn Fn(*mut DiskNode)>),
        reveal: reveal.map(name),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum TileKind {
    Dir,
    File,
    /// files not listed, or the smallest entries, summed up
    Other,
}

/// A rectangle drawn, and what it stands for
#[derive(Clone, Copy)]
struct Tile {
    r: TreemapRect,
    kind: TileKind,
    /// 0: an entry of the folder shown
    depth: u32,
    /// TileKind::Dir
    dir: *mut DiskNode,
    /// the folder holding it
    parent: *mut DiskNode,
    /// entry name (borrowed from the tree), NULL for TileKind::Other
    name: *const c_char,
    /// name of the entry of the folder shown holding it, or NULL
    top: *const c_char,
    size: u64,
    /// TileKind::Other: entries summed up
    count: u64,
    /// TileKind::File
    file_kind: c_int,
    /// TileKind::Dir: its content is drawn inside
    nested: bool,
}

struct Map {
    /// folder drawn (borrowed), NULL: none
    node: *mut DiskNode,
    /// entry outlined
    selected: Option<CString>,
    /// parents before their content
    tiles: Vec<Tile>,
    /// size the tiles were laid out for, -1: to do
    laid_w: c_int,
    laid_h: c_int,
}

/// The state of a map widget
struct MapState {
    area: gtk4::glib::WeakRef<gtk4::DrawingArea>,
    handlers: DiskUsageMapHandlers,
    map: RefCell<Map>,
}

unsafe fn kind_of_name(name: *const c_char) -> c_int {
    let bytes = CStr::from_ptr(name).to_bytes();
    let mut ext = [0u8; 16];
    if let Some(dot) = bytes.iter().rposition(|&b| b == b'.') {
        let rest = &bytes[dot + 1..];
        if dot != 0 && rest.len() < ext.len() {
            for (i, &b) in rest.iter().enumerate() {
                ext[i] = b.to_ascii_lowercase();
            }
        }
    }
    disk_kind_of_extension(ext.as_ptr().cast())
}

unsafe fn lay_out(m: &mut Map, node: *mut DiskNode, area: TreemapRect, depth: u32, top: *const c_char) {
    let array = disk_node_entries(node, MAX_ENTRIES);
    let entries: Vec<DiskEntry> = array_items::<DiskEntry>(array).to_vec();
    glib::g_array_unref(array.cast());
    if entries.is_empty() {
        return;
    }
    let weights: Vec<f64> = entries.iter().map(|e| e.size as f64).collect();
    let mut rects = vec![TreemapRect::default(); entries.len()];
    squarify(&weights, area, &mut rects);
    for (e, r) in entries.iter().zip(&rects) {
        if r.w < 1.0 || r.h < 1.0 {
            continue; // too small to be seen
        }
        let mut t = Tile { r: *r, kind: TileKind::Other, depth, dir: null_mut(), parent: node, name: null(), top: null(),
                           size: e.size, count: 0, file_kind: 0, nested: false };
        if !e.dir.is_null() {
            t.kind = TileKind::Dir;
            t.dir = e.dir;
            t.name = (*e.dir).name;
        } else if !e.file.is_null() {
            t.kind = TileKind::File;
            t.name = e.file;
            t.file_kind = kind_of_name(e.file);
        } else {
            t.count = e.count;
        }
        t.top = if depth == 0 { t.name } else { top };
        let inner = TreemapRect { x: r.x + 2.0, y: r.y + HEADER, w: r.w - 4.0, h: r.h - HEADER - 2.0 };
        t.nested = t.kind == TileKind::Dir && depth + 1 < MAX_DEPTH && inner.w >= 12.0 && inner.h >= 12.0;
        m.tiles.push(t);
        if t.nested {
            lay_out(m, e.dir, inner, depth + 1, t.top);
        }
    }
}

unsafe fn ensure_layout(m: &mut Map, width: c_int, height: c_int) {
    if m.laid_w == width && m.laid_h == height {
        return;
    }
    m.tiles.clear();
    m.laid_w = width;
    m.laid_h = height;
    if m.node.is_null() || (*m.node).size == 0 {
        return;
    }
    let node = m.node;
    lay_out(m, node, TreemapRect { x: 0.0, y: 0.0, w: width as f64, h: height as f64 }, 0, null());
}

fn kind_role(kind: c_int) -> usize {
    match kind {
        KIND_DOCUMENTS => PAL_ICON_BLUE,
        KIND_IMAGES => PAL_ICON_PURPLE,
        KIND_VIDEOS => PAL_ICON_PINK,
        KIND_AUDIO => PAL_ICON_ORANGE,
        KIND_ARCHIVES => PAL_ICON_YELLOW,
        KIND_CODE => PAL_ICON_GREEN,
        KIND_PROGRAMS => PAL_ICON_RED,
        _ => PAL_ICON_GREY,
    }
}

fn set_color(cr: &cairo::Context, role: usize, alpha: f64) {
    let (r, g, b) = rgb(role);
    cr.set_source_rgba(r, g, b, alpha);
}

/// "12 other files", or "34 more" for the smallest entries summed up
fn other_text(t: &Tile) -> String {
    // SAFETY: the parent of a tile is a live node of the folder shown
    let others = !t.parent.is_null() && t.count == unsafe { disk_node_other_files_count(t.parent) };
    let format = if others { ntr("%s other file", "%s other files", t.count) } else { ntr("%s more", "%s more", t.count) };
    format.to_string_lossy().replacen("%s", &t.count.to_string(), 1)
}

/// A string of the tree as text
fn text_of(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: a C string of the tree, alive with it
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}

/// text in one line from (x, y), cut to width
fn draw_text(cr: &cairo::Context, layout: &pango::Layout, text: &str, x: f64, y: f64, width: f64, role: usize) {
    layout.set_text(text);
    layout.set_width((width * PANGO_SCALE) as c_int);
    set_color(cr, role, 1.0);
    cr.move_to(x, y);
    pangocairo::functions::show_layout(cr, layout);
}

/// The name of a rectangle (and its size when there is room)
fn draw_label(cr: &cairo::Context, layout: &pango::Layout, t: &Tile, role: usize) {
    if t.r.w < MIN_LABEL_W || t.r.h < MIN_LABEL_H {
        return;
    }
    let name = if t.kind == TileKind::Other { other_text(t) } else { text_of(t.name) };
    let text = if t.r.w >= 120.0 { format!("{} · {}", name, gtk4::glib::format_size(t.size)) } else { name };
    draw_text(cr, layout, &text, t.r.x + 4.0, t.r.y + 1.0, t.r.w - 8.0, role);
}

fn draw(area: &gtk4::DrawingArea, cr: &cairo::Context, width: c_int, height: c_int, m: &mut Map) {
    set_color(cr, PAL_BG_VIEW, 1.0);
    let _ = cr.paint();
    let layout = area.create_pango_layout(None);
    layout.set_ellipsize(pango::EllipsizeMode::End);
    layout.set_single_paragraph_mode(true);
    // SAFETY: NULL or the node shown, alive until the next show
    let size = unsafe { m.node.as_ref() }.map(|n| n.size);
    if size.unwrap_or(0) == 0 {
        let text = if size.is_none() { tr("The map comes once the folder is read") } else { tr("(empty)") };
        draw_text(cr, &layout, &text.to_string_lossy(), 12.0, 10.0, width as f64 - 24.0, PAL_FG_SUBTLE);
        return;
    }
    // SAFETY: the node shown, alive until the next show
    unsafe { ensure_layout(m, width, height) };
    cr.set_line_width(1.0);
    for t in &m.tiles {
        // A pixel between neighbours
        let (x, y, w, h) = (t.r.x + 0.5, t.r.y + 0.5, t.r.w - 1.0, t.r.h - 1.0);
        if w <= 0.0 || h <= 0.0 {
            continue;
        }
        cr.rectangle(x, y, w, h);
        match t.kind {
            TileKind::Dir => {
                if t.nested {
                    set_color(cr, PAL_BG_BLOCK, 1.0);
                } else {
                    set_color(cr, PAL_ICON_GREY_LIGHT, 0.35);
                }
                let _ = cr.fill_preserve();
                set_color(cr, PAL_BORDER, 1.0);
                let _ = cr.stroke();
            }
            TileKind::File => {
                set_color(cr, kind_role(t.file_kind), 0.8);
                let _ = cr.fill();
            }
            TileKind::Other => {
                set_color(cr, PAL_ICON_GREY, 0.45);
                let _ = cr.fill();
            }
        }
        let _ = cr.save();
        cr.rectangle(t.r.x, t.r.y, t.r.w, t.r.h);
        cr.clip();
        draw_label(cr, &layout, t, if t.kind == TileKind::File { PAL_BADGE_FG } else { PAL_FG_TEXT });
        let _ = cr.restore();
    }
    // The entry selected in the breakdown
    if let Some(selected) = &m.selected {
        for t in &m.tiles {
            // SAFETY: NULL or a name of the tree
            if t.depth != 0 || t.name.is_null() || unsafe { CStr::from_ptr(t.name) } != selected.as_c_str() {
                continue;
            }
            set_color(cr, PAL_ACCENT, 1.0);
            cr.set_line_width(2.0);
            cr.rectangle(t.r.x + 1.0, t.r.y + 1.0, f64::max(t.r.w - 2.0, 0.0), f64::max(t.r.h - 2.0, 0.0));
            let _ = cr.stroke();
            break;
        }
    }
}

fn contains(r: &TreemapRect, x: f64, y: f64) -> bool {
    x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
}

/// The deepest rectangle under (x, y), None if none
fn tile_at(m: &Map, x: f64, y: f64) -> Option<Tile> {
    m.tiles.iter().rev().find(|t| contains(&t.r, x, y)).copied()
}

/// The full path of a node of the tree
fn node_path(node: *const DiskNode) -> Vec<u8> {
    // SAFETY: a live node of the folder shown; the new string taken here
    unsafe { crate::glib::take(disk_node_path(node)) }.unwrap_or_default()
}

/// Full path of a rectangle, None for TileKind::Other
fn tile_path(t: &Tile) -> Option<Vec<u8>> {
    match t.kind {
        TileKind::Dir => Some(node_path(t.dir)),
        TileKind::File => {
            let dir = node_path(t.parent);
            // SAFETY: the name of a file of the tree
            let name = unsafe { CStr::from_ptr(t.name) }.to_bytes();
            let path = std::path::Path::new(&crate::glib::path_from_bytes(&dir)).join(crate::glib::path_from_bytes(name));
            Some(path.into_os_string().into_encoded_bytes())
        }
        TileKind::Other => None,
    }
}

fn query_tooltip(m: &Map, x: c_int, y: c_int, tooltip: &gtk4::Tooltip) -> bool {
    let Some(t) = tile_at(m, x as f64, y as f64) else { return false };
    // SAFETY: NULL or the node shown, alive until the next show
    let Some(node) = (unsafe { m.node.as_ref() }) else { return false };
    let what = match tile_path(&t) {
        Some(path) => String::from_utf8_lossy(&path).into_owned(),
        None => format!("{} ({})", other_text(&t), String::from_utf8_lossy(&node_path(t.parent))),
    };
    // SAFETY: the new string taken here
    let pct = unsafe { crate::glib::take(disk_format_percent(t.size, node.size)) }.unwrap_or_default();
    tooltip.set_text(Some(&format!("{}\n{} · {}", what, gtk4::glib::format_size(t.size), String::from_utf8_lossy(&pct))));
    true
}

fn pressed(st: &MapState, gesture: &gtk4::GestureClick, n_press: c_int, x: f64, y: f64) {
    let Some(t) = tile_at(&st.map.borrow(), x, y) else { return };
    gesture.set_state(gtk4::EventSequenceState::Claimed);
    let h = &st.handlers;
    if n_press == 1 {
        if let (false, Some(selected)) = (t.top.is_null(), &h.selected) {
            // SAFETY: a name of the tree
            selected(unsafe { CStr::from_ptr(t.top) });
        }
        return;
    }
    if n_press != 2 {
        return;
    }
    if let (TileKind::Dir, Some(open)) = (t.kind, &h.open) {
        open(t.dir);
    } else if let (TileKind::File, Some(reveal)) = (t.kind, &h.reveal) {
        let path = crate::glib::cstring(&tile_path(&t).unwrap_or_default());
        reveal(&path);
    }
}

/// The treemap; handlers: what a click asks
pub fn disk_usage_map_new(handlers: DiskUsageMapHandlers) -> gtk4::Widget {
    let area = gtk4::DrawingArea::new();
    let st = Rc::new(MapState {
        area: area.downgrade(),
        handlers,
        map: RefCell::new(Map { node: null_mut(), selected: None, tiles: Vec::new(), laid_w: -1, laid_h: 0 }),
    });
    area.add_css_class("du-map");
    area.set_hexpand(true);
    area.set_vexpand(true);
    area.set_size_request(-1, 80);
    let weak = Rc::downgrade(&st);
    area.set_draw_func(move |area, cr, width, height| {
        if let Some(st) = weak.upgrade() {
            draw(area, cr, width, height, &mut st.map.borrow_mut());
        }
    });
    let weak = Rc::downgrade(&st);
    area.connect_resize(move |_, _, _| {
        if let Some(st) = weak.upgrade() {
            st.map.borrow_mut().laid_w = -1;
        }
    });
    area.set_has_tooltip(true);
    let weak = Rc::downgrade(&st);
    area.connect_query_tooltip(move |_, x, y, _, tooltip| {
        weak.upgrade().is_some_and(|st| query_tooltip(&st.map.borrow(), x, y, tooltip))
    });
    let click = gtk4::GestureClick::new();
    click.set_button(gtk4::gdk::BUTTON_PRIMARY);
    let weak = Rc::downgrade(&st);
    click.connect_pressed(move |gesture, n_press, x, y| {
        if let Some(st) = weak.upgrade() {
            pressed(&st, gesture, n_press, x, y);
        }
    });
    area.add_controller(click);
    set_rust_data(&area, MAP_KEY, st);
    area.upcast()
}

/// Draw node (borrowed until the next call); NULL: a note that the map
/// comes once the folder is read
///
/// # Safety
/// `node` is NULL or a node alive until the next call.
pub unsafe fn disk_usage_map_show(map: &gtk4::Widget, node: *mut DiskNode) {
    let Some(st) = rust_data::<_, MapState>(map, MAP_KEY) else { return };
    {
        let mut m = st.map.borrow_mut();
        m.node = node;
        m.laid_w = -1;
        m.tiles.clear();
    }
    if let Some(area) = st.area.upgrade() {
        area.queue_draw();
    }
}

/// Outline the entry of the folder shown named name (None: none)
pub fn disk_usage_map_select(map: &gtk4::Widget, name: Option<&CStr>) {
    let Some(st) = rust_data::<_, MapState>(map, MAP_KEY) else { return };
    {
        let mut m = st.map.borrow_mut();
        if m.selected.as_deref() == name {
            return;
        }
        m.selected = name.map(CStr::to_owned);
    }
    if let Some(area) = st.area.upgrade() {
        area.queue_draw();
    }
}
