//! The wheel of the Disk Usage tab (a sunburst, diskuse/disk_usage_wheel.rs),
//! one of the views under its breakdown: the folder shown in the hole at the
//! centre (name and size), what it holds in rings around it, each entry an
//! arc of its share of its folder, a few levels deep (the slimmest arcs left
//! out). An entry of the folder shown and everything below it take one
//! colour, paler at each level; files are grey. The row selected in the
//! breakdown is outlined; a click on an arc selects its row, a double click
//! opens a folder or shows a file in the explorer, a click in the hole goes
//! back to the parent folder; the tooltip names what is under the pointer.
#![forbid(unsafe_code)]

use crate::core::disk_scan::{DiskFolder, DiskNode, DiskTree, NodeId};
use crate::core::disk_stats::disk_format_percent;
use crate::core::sunburst_layout::{sunburst_frame, sunburst_split, SunburstFrame};
use crate::gettext::{ntr, tr};
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::theme::palette::{
    rgb, PAL_ACCENT, PAL_BADGE_FG, PAL_BG_BLOCK, PAL_BG_VIEW, PAL_FG_MUTED, PAL_FG_STRONG, PAL_FG_SUBTLE,
    PAL_ICON_BLUE, PAL_ICON_GREEN, PAL_ICON_GREY, PAL_ICON_GREY_LIGHT, PAL_ICON_ORANGE, PAL_ICON_PINK, PAL_ICON_PURPLE,
    PAL_ICON_RED, PAL_ICON_YELLOW,
};
use gtk4::cairo;
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::f64::consts::PI;
use std::rc::Rc;

const WHEEL_KEY: &str = "lookin-disk-usage-wheel";
/// levels drawn around the folder shown
const RINGS: u32 = 4;
/// arcs per folder; the smallest others are summed up
const MAX_ENTRIES: usize = 200;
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
    pub selected: Option<Rc<dyn Fn(&[u8])>>,
    /// A double click on a folder (any depth)
    pub open: Option<Rc<dyn Fn(&DiskFolder)>>,
    /// A double click on a file: its full path
    pub reveal: Option<Rc<dyn Fn(&[u8])>>,
    /// A click in the hole: the parent folder
    pub up: Option<Rc<dyn Fn()>>,
}

#[derive(Clone, Copy, PartialEq)]
enum ArcKind {
    Dir,
    File,
    /// files not listed, or the smallest entries, summed up
    Other,
}

#[derive(Clone)]
struct Arc {
    /// angles, from the top, clockwise
    a0: f64,
    a1: f64,
    /// 0: an entry of the folder shown
    ring: u32,
    kind: ArcKind,
    /// ArcKind::Dir
    dir: Option<NodeId>,
    /// the folder holding it
    parent: NodeId,
    /// entry name, None for ArcKind::Other
    name: Option<Rc<[u8]>>,
    /// name of the entry of the folder shown holding it
    top: Option<Rc<[u8]>>,
    /// index of the entry of the folder shown holding it
    colour: usize,
    size: u64,
    /// ArcKind::Other: entries summed up
    count: u64,
    /// ArcKind::Other: all the files of parent not listed, and no more
    others: bool,
}

struct Wheel {
    /// folder drawn
    folder: Option<DiskFolder>,
    /// entry outlined
    selected: Option<Vec<u8>>,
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
const COLOURS: [usize; 7] =
    [PAL_ICON_BLUE, PAL_ICON_GREEN, PAL_ICON_ORANGE, PAL_ICON_PURPLE, PAL_ICON_PINK, PAL_ICON_YELLOW, PAL_ICON_RED];

/// The arcs of what parent holds between the angles a0 and a1; top: the name
/// and the colour of the entry of the folder shown holding it
fn lay_out(
    arcs: &mut Vec<Arc>,
    tree: &DiskTree,
    parent: NodeId,
    (a0, a1): (f64, f64),
    ring: u32,
    top: Option<(&Rc<[u8]>, usize)>,
) {
    if ring >= RINGS || a1 - a0 < MIN_ANGLE {
        return;
    }
    let entries = tree.entries(parent, MAX_ENTRIES);
    let others = tree.node(parent).other_files_count();
    let weights: Vec<f64> = entries.iter().map(|e| e.size as f64).collect();
    // A folder whose content is not all in its entries keeps the rest empty
    let mut whole = 0.0;
    for &x in &weights {
        whole += x;
    }
    let size = tree.node(parent).size;
    let end = if size > 0 && whole < size as f64 { a0 + (a1 - a0) * whole / size as f64 } else { a1 };
    let starts = sunburst_split(&weights, a0, end);
    for (i, e) in entries.iter().enumerate() {
        let (from, to) = (starts[i], starts[i + 1]);
        if to - from < MIN_ANGLE {
            continue;
        }
        let name: Option<Rc<[u8]>> =
            e.dir.map(|d| &tree.node(d).name).or(e.file.as_ref()).map(|n| Rc::from(n.to_vec()));
        let (top, colour) = match top {
            Some((top, colour)) => (Some(top.clone()), colour),
            None => (name.clone(), i % COLOURS.len()),
        };
        arcs.push(Arc {
            a0: from,
            a1: to,
            ring,
            kind: match (e.dir, &e.file) {
                (Some(_), _) => ArcKind::Dir,
                (None, Some(_)) => ArcKind::File,
                (None, None) => ArcKind::Other,
            },
            dir: e.dir,
            parent,
            name,
            top: top.clone(),
            colour,
            size: e.size,
            count: e.count,
            others: e.count == others,
        });
        if let Some(dir) = e.dir {
            lay_out(arcs, tree, dir, (from, to), ring + 1, top.as_ref().map(|t| (t, colour)));
        }
    }
}

impl Wheel {
    fn ensure_layout(&mut self) {
        if self.laid {
            return;
        }
        self.laid = true;
        self.arcs.clear();
        let Some(folder) = &self.folder else { return };
        folder.read(|tree, node| {
            if node.size > 0 {
                lay_out(&mut self.arcs, tree, folder.id(), (0.0, 2.0 * PI), 0, None);
            }
        });
    }
}

fn set_color(cr: &cairo::Context, role: usize, alpha: f64) {
    let (r, g, b) = rgb(role);
    cr.set_source_rgba(r, g, b, alpha);
}

/// The path of an arc (cairo angles start at 3 o'clock)
fn arc_path(cr: &cairo::Context, f: &SunburstFrame, a: &Arc) {
    let (inner, outer) = f.ring_radii(a.ring);
    let (s, e) = (a.a0 - PI / 2.0, a.a1 - PI / 2.0);
    cr.new_path();
    cr.arc(f.cx, f.cy, outer - 0.5, s, e);
    cr.arc_negative(f.cx, f.cy, inner + 0.5, e, s);
    cr.close_path();
}

impl Arc {
    /// "12 other files", or "34 more" for the smallest entries summed up
    fn other_text(&self) -> String {
        let format = if self.others {
            ntr("%s other file", "%s other files", self.count)
        } else {
            ntr("%s more", "%s more", self.count)
        };
        format.as_str().replacen("%s", &self.count.to_string(), 1)
    }
}

/// text centred on (x, y), cut to width
fn draw_centred(cr: &cairo::Context, layout: &pango::Layout, text: &str, x: f64, y: f64, width: f64, role: usize) {
    layout.set_text(text);
    layout.set_width((f64::max(width, 1.0) * PANGO_SCALE) as i32);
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
    draw_centred(cr, layout, &String::from_utf8_lossy(&node.name), f.cx, f.cy - 8.0, width, PAL_FG_STRONG);
    draw_centred(cr, layout, &gtk4::glib::format_size(node.size), f.cx, f.cy + 8.0, width, PAL_FG_MUTED);
}

fn draw(area: &gtk4::DrawingArea, cr: &cairo::Context, width: i32, height: i32, w: &mut Wheel) {
    set_color(cr, PAL_BG_VIEW, 1.0);
    let _ = cr.paint();
    let layout = area.create_pango_layout(None);
    layout.set_ellipsize(pango::EllipsizeMode::End);
    layout.set_single_paragraph_mode(true);
    layout.set_alignment(pango::Alignment::Center);
    let node = w.folder.as_ref().map(DiskFolder::values);
    let Some(node) = node.filter(|n| n.size > 0) else {
        layout.set_alignment(pango::Alignment::Left);
        let text = if w.folder.is_none() { tr("The wheel comes once the folder is read") } else { tr("(empty)") };
        layout.set_text(text.as_str());
        layout.set_width(((width - 24).max(1) as f64 * PANGO_SCALE) as i32);
        set_color(cr, PAL_FG_SUBTLE, 1.0);
        cr.move_to(12.0, 10.0);
        pangocairo::functions::show_layout(cr, &layout);
        return;
    };
    w.ensure_layout();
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
        let Some(name) = a.name.as_ref().filter(|_| a.ring == 0) else { continue };
        let (inner, outer) = f.ring_radii(0);
        let (mid_r, mid_a) = ((inner + outer) / 2.0, (a.a0 + a.a1) / 2.0);
        let arc_len = mid_r * (a.a1 - a.a0);
        if arc_len < MIN_LABEL_ARC {
            continue;
        }
        let (x, y) = (f.cx + mid_r * mid_a.sin(), f.cy - mid_r * mid_a.cos());
        draw_centred(cr, &layout, &String::from_utf8_lossy(name), x, y, f64::min(arc_len, f.ring * 2.2), PAL_BADGE_FG);
    }
    // The entry selected in the breakdown
    if let Some(selected) = &w.selected {
        for a in &w.arcs {
            if a.ring != 0 || a.name.as_deref() != Some(selected) {
                continue;
            }
            arc_path(cr, &f, a);
            set_color(cr, PAL_ACCENT, 1.0);
            cr.set_line_width(2.0);
            let _ = cr.stroke();
            break;
        }
    }
    draw_hole(cr, &layout, &f, &node);
}

impl Wheel {
    /// The arc under (x, y) of an area of that size, None if none; the bool
    /// true in the hole
    fn arc_at(&self, area: &gtk4::DrawingArea, x: f64, y: f64) -> (Option<Arc>, bool) {
        if self.folder.as_ref().is_none_or(|f| f.read(|_, n| n.size == 0)) {
            return (None, false);
        }
        let f = sunburst_frame(area.width() as f64, area.height() as f64, RINGS, MARGIN);
        let Some((ring, angle)) = f.locate(x, y) else {
            return (None, false);
        };
        if ring < 0 {
            return (None, true);
        }
        let found = self.arcs.iter().find(|a| a.ring as i32 == ring && angle >= a.a0 && angle < a.a1).cloned();
        (found, false)
    }
}

/// Full path of an arc of folder, None for ArcKind::Other
fn arc_path_name(folder: &DiskFolder, a: &Arc) -> Option<Vec<u8>> {
    match a.dir {
        Some(dir) => Some(folder.at(dir).path()),
        None => a.name.as_ref().map(|n| crate::glib::build_filename(&folder.at(a.parent).path(), n)),
    }
}

impl Wheel {
    /// The folder shown has a parent
    fn has_parent(&self) -> bool {
        self.folder.as_ref().is_some_and(|f| f.parent().is_some())
    }

    fn query_tooltip(&self, area: &gtk4::DrawingArea, x: i32, y: i32, tooltip: &gtk4::Tooltip) -> bool {
        let (a, hole) = self.arc_at(area, x as f64, y as f64);
        if hole && self.has_parent() {
            tooltip.set_text(Some(&tr("Parent Folder")));
            return true;
        }
        let (Some(a), Some(folder)) = (a, &self.folder) else { return false };
        let what = match arc_path_name(folder, &a) {
            Some(path) => String::from_utf8_lossy(&path).into_owned(),
            None => format!("{} ({})", a.other_text(), String::from_utf8_lossy(&folder.at(a.parent).path())),
        };
        let pct = disk_format_percent(a.size, folder.read(|_, n| n.size));
        tooltip.set_text(Some(&format!("{}\n{} · {}", what, gtk4::glib::format_size(a.size), pct)));
        true
    }
}

impl WheelState {
    fn pressed(&self, area: &gtk4::DrawingArea, gesture: &gtk4::GestureClick, n_press: i32, x: f64, y: f64) {
        let h = &self.handlers;
        let ((a, hole), parent, folder) = {
            let w = self.wheel.borrow();
            (w.arc_at(area, x, y), w.has_parent(), w.folder.clone())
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
        let (Some(a), Some(folder)) = (a, folder) else { return };
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        if n_press == 1 {
            if let (Some(top), Some(selected)) = (&a.top, &h.selected) {
                selected(top);
            }
            return;
        }
        if n_press != 2 {
            return;
        }
        if let (Some(dir), Some(open)) = (a.dir, &h.open) {
            open(&folder.at(dir));
        } else if let (ArcKind::File, Some(reveal)) = (a.kind, &h.reveal) {
            reveal(&arc_path_name(&folder, &a).unwrap_or_default());
        }
    }
}

/// The wheel; handlers: what a click asks
pub fn disk_usage_wheel_new(handlers: DiskUsageWheelHandlers) -> gtk4::Widget {
    let area = gtk4::DrawingArea::new();
    let st = Rc::new(WheelState {
        area: area.downgrade(),
        handlers,
        wheel: RefCell::new(Wheel { folder: None, selected: None, arcs: Vec::new(), laid: false }),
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
        weak.upgrade().is_some_and(|st| st.wheel.borrow().query_tooltip(area, x, y, tooltip))
    });
    let click = gtk4::GestureClick::new();
    click.set_button(gtk4::gdk::BUTTON_PRIMARY);
    let weak = Rc::downgrade(&st);
    click.connect_pressed(move |gesture, n_press, x, y| {
        let Some(st) = weak.upgrade() else { return };
        let Some(area) = st.area.upgrade() else { return };
        st.pressed(&area, gesture, n_press, x, y);
    });
    area.add_controller(click);
    set_rust_data(&area, WHEEL_KEY, st);
    area.upcast()
}

/// Draw folder; None: a note that the wheel comes once the folder is read
pub fn disk_usage_wheel_show(wheel: &gtk4::Widget, folder: Option<&DiskFolder>) {
    let Some(st) = rust_data::<_, WheelState>(wheel, WHEEL_KEY) else { return };
    {
        let mut w = st.wheel.borrow_mut();
        w.folder = folder.cloned();
        w.laid = false;
        w.arcs.clear();
    }
    if let Some(area) = st.area.upgrade() {
        area.queue_draw();
    }
}

/// Outline the entry of the folder shown named name (None: none)
pub fn disk_usage_wheel_select(wheel: &gtk4::Widget, name: Option<&[u8]>) {
    let Some(st) = rust_data::<_, WheelState>(wheel, WHEEL_KEY) else { return };
    {
        let mut w = st.wheel.borrow_mut();
        if w.selected.as_deref() == name {
            return;
        }
        w.selected = name.map(<[u8]>::to_vec);
    }
    if let Some(area) = st.area.upgrade() {
        area.queue_draw();
    }
}
