//! The treemap of the Disk Usage tab (src/diskuse/disk_usage_map.h), under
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
use crate::theme::palette::{rgb, PAL_ACCENT, PAL_BADGE_FG, PAL_BG_BLOCK, PAL_BG_VIEW, PAL_BORDER, PAL_FG_SUBTLE,
                            PAL_FG_TEXT, PAL_ICON_BLUE, PAL_ICON_GREEN, PAL_ICON_GREY, PAL_ICON_GREY_LIGHT,
                            PAL_ICON_ORANGE, PAL_ICON_PINK, PAL_ICON_PURPLE, PAL_ICON_RED, PAL_ICON_YELLOW};
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;

extern "C" {
    fn pango_cairo_show_layout(cr: *mut c_void, layout: *mut c_void);
}

const MAP_KEY: &CStr = c"lookin-disk-usage-map";
/// folder levels drawn inside the folder shown
const MAX_DEPTH: u32 = 3;
/// rectangles per folder; the smallest others are summed up
const MAX_ENTRIES: u32 = 300;
/// height of a folder's name strip
const HEADER: f64 = 16.0;
/// smallest rectangle that gets a name
const MIN_LABEL_W: f64 = 44.0;
const MIN_LABEL_H: f64 = 15.0;
const PANGO_SCALE: f64 = 1024.0;

// DiskKind
const KIND_DOCUMENTS: c_int = 0;
const KIND_IMAGES: c_int = 1;
const KIND_VIDEOS: c_int = 2;
const KIND_AUDIO: c_int = 3;
const KIND_ARCHIVES: c_int = 4;
const KIND_CODE: c_int = 5;
const KIND_PROGRAMS: c_int = 6;

/// DiskUsageMapHandlers
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DiskUsageMapHandlers {
    /// A click: name of the entry of the folder shown that holds the point
    pub selected: Option<unsafe extern "C" fn(data: *mut c_void, name: *const c_char)>,
    /// A double click on a folder (any depth)
    pub open: Option<unsafe extern "C" fn(data: *mut c_void, folder: *mut DiskNode)>,
    /// A double click on a file: its full path
    pub reveal: Option<unsafe extern "C" fn(data: *mut c_void, path: *const c_char)>,
    pub data: *mut c_void,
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
    area: *mut Widget,
    handlers: DiskUsageMapHandlers,
    /// folder drawn (borrowed), NULL: none
    node: *mut DiskNode,
    /// entry outlined
    selected: *mut c_char,
    /// parents before their content
    tiles: Vec<Tile>,
    /// size the tiles were laid out for, -1: to do
    laid_w: c_int,
    laid_h: c_int,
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

unsafe fn set_color(cr: *mut cairo::cairo_t, role: usize, alpha: f64) {
    let (r, g, b) = rgb(role);
    cairo::cairo_set_source_rgba(cr, r, g, b, alpha);
}

/// "12 other files", or "34 more" for the smallest entries summed up
unsafe fn other_text(t: &Tile) -> *mut c_char {
    let num = glib::g_strdup_printf(c"%lu".as_ptr(), t.count as std::ffi::c_ulong);
    let format = if !t.parent.is_null() && t.count == disk_node_other_files_count(t.parent) {
        ntr("%s other file", "%s other files", t.count)
    } else {
        ntr("%s more", "%s more", t.count)
    };
    let text = glib::g_strdup_printf(format.as_ptr(), num);
    glib::g_free(num.cast());
    text
}

/// text in one line from (x, y), cut to width
unsafe fn draw_text(cr: *mut cairo::cairo_t, layout: *mut pango::PangoLayout, text: *const c_char, x: f64, y: f64,
                    width: f64, role: usize) {
    pango::pango_layout_set_text(layout, text, -1);
    pango::pango_layout_set_width(layout, (width * PANGO_SCALE) as c_int);
    set_color(cr, role, 1.0);
    cairo::cairo_move_to(cr, x, y);
    pango_cairo_show_layout(cr.cast(), layout.cast());
}

/// The name of a rectangle (and its size when there is room)
unsafe fn draw_label(cr: *mut cairo::cairo_t, layout: *mut pango::PangoLayout, t: &Tile, role: usize) {
    if t.r.w < MIN_LABEL_W || t.r.h < MIN_LABEL_H {
        return;
    }
    let name = if t.kind == TileKind::Other { other_text(t) } else { glib::g_strdup(t.name) };
    let size = glib::g_format_size(t.size);
    let text = if t.r.w >= 120.0 {
        glib::g_strdup_printf(c"%s · %s".as_ptr(), name, size)
    } else {
        glib::g_strdup(name)
    };
    draw_text(cr, layout, text, t.r.x + 4.0, t.r.y + 1.0, t.r.w - 8.0, role);
    glib::g_free(text.cast());
    glib::g_free(size.cast());
    glib::g_free(name.cast());
}

unsafe extern "C" fn on_draw(area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, width: c_int, height: c_int,
                             data: *mut c_void) {
    let m = &mut *(data as *mut Map);
    set_color(cr, PAL_BG_VIEW, 1.0);
    cairo::cairo_paint(cr);
    let layout = gtk::gtk_widget_create_pango_layout(area.cast(), null());
    pango::pango_layout_set_ellipsize(layout, pango::PANGO_ELLIPSIZE_END);
    pango::pango_layout_set_single_paragraph_mode(layout, 1);
    if m.node.is_null() || (*m.node).size == 0 {
        let text = if m.node.is_null() { tr("The map comes once the folder is read") } else { tr("(empty)") };
        draw_text(cr, layout, text.as_ptr(), 12.0, 10.0, width as f64 - 24.0, PAL_FG_SUBTLE);
        gobject::g_object_unref(layout.cast());
        return;
    }
    ensure_layout(m, width, height);
    cairo::cairo_set_line_width(cr, 1.0);
    for t in &m.tiles {
        // A pixel between neighbours
        let (x, y, w, h) = (t.r.x + 0.5, t.r.y + 0.5, t.r.w - 1.0, t.r.h - 1.0);
        if w <= 0.0 || h <= 0.0 {
            continue;
        }
        cairo::cairo_rectangle(cr, x, y, w, h);
        match t.kind {
            TileKind::Dir => {
                if t.nested {
                    set_color(cr, PAL_BG_BLOCK, 1.0);
                } else {
                    set_color(cr, PAL_ICON_GREY_LIGHT, 0.35);
                }
                cairo::cairo_fill_preserve(cr);
                set_color(cr, PAL_BORDER, 1.0);
                cairo::cairo_stroke(cr);
            }
            TileKind::File => {
                set_color(cr, kind_role(t.file_kind), 0.8);
                cairo::cairo_fill(cr);
            }
            TileKind::Other => {
                set_color(cr, PAL_ICON_GREY, 0.45);
                cairo::cairo_fill(cr);
            }
        }
        cairo::cairo_save(cr);
        cairo::cairo_rectangle(cr, t.r.x, t.r.y, t.r.w, t.r.h);
        cairo::cairo_clip(cr);
        draw_label(cr, layout, t, if t.kind == TileKind::File { PAL_BADGE_FG } else { PAL_FG_TEXT });
        cairo::cairo_restore(cr);
    }
    // The entry selected in the breakdown
    if !m.selected.is_null() {
        for t in &m.tiles {
            if t.depth != 0 || glib::g_strcmp0(t.name, m.selected) != 0 {
                continue;
            }
            set_color(cr, PAL_ACCENT, 1.0);
            cairo::cairo_set_line_width(cr, 2.0);
            cairo::cairo_rectangle(cr, t.r.x + 1.0, t.r.y + 1.0, f64::max(t.r.w - 2.0, 0.0), f64::max(t.r.h - 2.0, 0.0));
            cairo::cairo_stroke(cr);
            break;
        }
    }
    gobject::g_object_unref(layout.cast());
}

fn contains(r: &TreemapRect, x: f64, y: f64) -> bool {
    x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
}

/// The deepest rectangle under (x, y), None if none
fn tile_at(m: &Map, x: f64, y: f64) -> Option<Tile> {
    m.tiles.iter().rev().find(|t| contains(&t.r, x, y)).copied()
}

/// Full path of a rectangle, NULL for TileKind::Other
unsafe fn tile_path(t: &Tile) -> *mut c_char {
    match t.kind {
        TileKind::Dir => disk_node_path(t.dir),
        TileKind::File => {
            let dir = disk_node_path(t.parent);
            let path = glib::g_build_filename(dir, t.name, null::<c_char>());
            glib::g_free(dir.cast());
            path
        }
        TileKind::Other => null_mut(),
    }
}

unsafe extern "C" fn on_query_tooltip(_widget: *mut Widget, x: c_int, y: c_int, _keyboard: Gboolean,
                                      tooltip: *mut gtk::GtkTooltip, data: *mut c_void) -> Gboolean {
    let m = &*(data as *const Map);
    let Some(t) = tile_at(m, x as f64, y as f64) else { return 0 };
    if m.node.is_null() {
        return 0;
    }
    let path = tile_path(&t);
    let what = if !path.is_null() {
        glib::g_strdup(path)
    } else {
        let parent = disk_node_path(t.parent);
        let other = other_text(&t);
        let what = glib::g_strdup_printf(c"%s (%s)".as_ptr(), other, parent);
        glib::g_free(other.cast());
        glib::g_free(parent.cast());
        what
    };
    let size = glib::g_format_size(t.size);
    let pct = disk_format_percent(t.size, (*m.node).size);
    let text = glib::g_strdup_printf(c"%s\n%s · %s".as_ptr(), what, size, pct);
    gtk::gtk_tooltip_set_text(tooltip, text);
    for p in [text, pct, size, what, path] {
        glib::g_free(p.cast());
    }
    1
}

unsafe extern "C" fn on_pressed(gesture: *mut gtk::GtkGestureClick, n_press: c_int, x: f64, y: f64, data: *mut c_void) {
    let m = &*(data as *const Map);
    let Some(t) = tile_at(m, x, y) else { return };
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    let h = m.handlers;
    if n_press == 1 {
        if let (false, Some(selected)) = (t.top.is_null(), h.selected) {
            selected(h.data, t.top);
        }
        return;
    }
    if n_press != 2 {
        return;
    }
    if let (TileKind::Dir, Some(open)) = (t.kind, h.open) {
        open(h.data, t.dir);
    } else if let (TileKind::File, Some(reveal)) = (t.kind, h.reveal) {
        let path = tile_path(&t);
        reveal(h.data, path);
        glib::g_free(path.cast());
    }
}

unsafe extern "C" fn on_resize(_area: *mut gtk::GtkDrawingArea, _width: c_int, _height: c_int, data: *mut c_void) {
    (*(data as *mut Map)).laid_w = -1;
}

unsafe extern "C" fn map_free(data: *mut c_void) {
    let m = Box::from_raw(data as *mut Map);
    glib::g_free(m.selected.cast());
}

/// An extern "C" callback of any signature as the GCallback g_signal_connect_data() takes
macro_rules! callback {
    ($f:expr, $t:ty) => {
        Some(std::mem::transmute::<$t, unsafe extern "C" fn()>($f))
    };
}

type PressedHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);
type TooltipHandler = unsafe extern "C" fn(*mut Widget, c_int, c_int, Gboolean, *mut gtk::GtkTooltip, *mut c_void) -> Gboolean;
type ResizeHandler = unsafe extern "C" fn(*mut gtk::GtkDrawingArea, c_int, c_int, *mut c_void);

/// # Safety
/// `handlers` is NULL or valid; its functions take its data.
#[no_mangle]
pub unsafe extern "C" fn disk_usage_map_new(handlers: *const DiskUsageMapHandlers) -> *mut Widget {
    let area = gtk::gtk_drawing_area_new();
    let handlers = handlers.as_ref().copied().unwrap_or(DiskUsageMapHandlers { selected: None, open: None,
                                                                                reveal: None, data: null_mut() });
    let m = Box::into_raw(Box::new(Map { area, handlers, node: null_mut(), selected: null_mut(), tiles: Vec::new(),
                                         laid_w: -1, laid_h: 0 }));
    gtk::gtk_widget_add_css_class(area, c"du-map".as_ptr());
    gtk::gtk_widget_set_hexpand(area, 1);
    gtk::gtk_widget_set_vexpand(area, 1);
    gtk::gtk_widget_set_size_request(area, -1, 80);
    gtk::gtk_drawing_area_set_draw_func(area.cast(), Some(on_draw), m.cast(), None);
    gobject::g_signal_connect_data(area.cast(), c"resize".as_ptr(), callback!(on_resize, ResizeHandler), m.cast(), None, 0);
    gtk::gtk_widget_set_has_tooltip(area, 1);
    gobject::g_signal_connect_data(area.cast(), c"query-tooltip".as_ptr(), callback!(on_query_tooltip, TooltipHandler),
                                   m.cast(), None, 0);
    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), gtk4::gdk::ffi::GDK_BUTTON_PRIMARY as u32);
    gobject::g_signal_connect_data(click.cast(), c"pressed".as_ptr(), callback!(on_pressed, PressedHandler), m.cast(),
                                   None, 0);
    gtk::gtk_widget_add_controller(area, click.cast());
    gobject::g_object_set_data_full(area.cast(), MAP_KEY.as_ptr(), m.cast(), Some(map_free));
    area
}

unsafe fn map_state(map: *mut Widget) -> *mut Map {
    if map.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data(map.cast(), MAP_KEY.as_ptr()) as *mut Map
    }
}

/// Draw node (borrowed until the next call); NULL: a note that the map
/// comes once the folder is read
///
/// # Safety
/// `map` is NULL or a widget, `node` NULL or a node alive until the next call.
#[no_mangle]
pub unsafe extern "C" fn disk_usage_map_show(map: *mut Widget, node: *mut DiskNode) {
    let Some(m) = map_state(map).as_mut() else { return };
    m.node = node;
    m.laid_w = -1;
    m.tiles.clear();
    gtk::gtk_widget_queue_draw(m.area);
}

/// Outline the entry of the folder shown named name (NULL: none)
///
/// # Safety
/// `map` is NULL or a widget, `name` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn disk_usage_map_select(map: *mut Widget, name: *const c_char) {
    let Some(m) = map_state(map).as_mut() else { return };
    if glib::g_strcmp0(m.selected, name) == 0 {
        return;
    }
    glib::g_free(m.selected.cast());
    m.selected = glib::g_strdup(name);
    gtk::gtk_widget_queue_draw(m.area);
}
