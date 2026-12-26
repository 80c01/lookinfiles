//! A bar chart of files in a few groups (widgets/histogram.rs): two
//! bars per group (the number of files and the room they take, each series
//! scaled to its largest group), a legend, a short label under each group
//! (some left out when they do not fit), the group under the pointer lit,
//! its tooltip, activation by click or keyboard, a chosen group outlined;
//! and the pair of charts side by side or one over the other.

#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::gtk_glue::{self, adopt};
use crate::theme::palette::{
    self, PAL_BG_HOVER, PAL_BG_SELECTED, PAL_BORDER, PAL_FG_MUTED, PAL_FG_STRONG, PAL_FOCUS_RING,
};
use crate::theme::palette::{PAL_ICON_BLUE, PAL_ICON_ORANGE};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const HISTOGRAM_KEY: &str = "lookin-histogram";
/// Strip of the legend, at the top
const LEGEND_H: f64 = 18.0;
/// Strip of the labels, at the bottom
const LABEL_H: f64 = 16.0;
/// Widest bar
const BAR_MAX_W: f64 = 16.0;
/// A chart squeezed
const MIN_HEIGHT: i32 = 48;
const NATURAL_HEIGHT: i32 = 120;
/// Square of a colour in the legend
const SWATCH: f64 = 9.0;
const COUNT_ROLE: usize = PAL_ICON_BLUE;
const SIZE_ROLE: usize = PAL_ICON_ORANGE;
const PANGO_SCALE: f64 = gtk4::pango::ffi::PANGO_SCALE as f64;

struct Bin {
    label: Option<String>,
    tip: Option<String>,
    count: u64,
    size: u64,
}

struct Histogram {
    area: glib::WeakRef<gtk4::DrawingArea>,
    bins: Vec<Bin>,
    /// Group under the pointer, if any
    hover: Option<usize>,
    /// Group chosen, -1: none
    selected: i32,
    /// Group with the keyboard focus
    cursor: i32,
    activate: Option<Rc<dyn Fn(u32)>>,
}

type Shared = Rc<RefCell<Histogram>>;

/// MAX() / MIN() of GLib on doubles
fn max(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

fn min(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

fn set_color(cr: &gtk4::cairo::Context, role: usize, alpha: f64) {
    let (r, g, b) = palette::rgb(role);
    cr.set_source_rgba(r, g, b, alpha);
}

fn show_layout(cr: &gtk4::cairo::Context, layout: &gtk4::pango::Layout) {
    gtk_glue::pango_cairo_show_layout(cr, layout);
}

/// The layout's text, none as empty
fn set_text(layout: &gtk4::pango::Layout, text: Option<&String>) {
    layout.set_text(text.map_or("", |t| t.as_str()));
}

/// Text in one line, centred on x (cut to width) or from x when not
/// centred; its width
#[allow(clippy::too_many_arguments)]
fn draw_text(
    cr: &gtk4::cairo::Context,
    layout: &gtk4::pango::Layout,
    text: Option<&String>,
    x: f64,
    y: f64,
    width: f64,
    centred: bool,
    role: usize,
) -> f64 {
    set_text(layout, text);
    layout.set_width(if width > 0.0 { (width * PANGO_SCALE) as i32 } else { -1 });
    layout.set_alignment(if centred { gtk4::pango::Alignment::Center } else { gtk4::pango::Alignment::Left });
    let (w, _) = layout.pixel_size();
    set_color(cr, role, 1.0);
    cr.move_to(if centred { x - width / 2.0 } else { x }, y);
    show_layout(cr, layout);
    w as f64
}

fn legend_item(cr: &gtk4::cairo::Context, layout: &gtk4::pango::Layout, x: f64, role: usize, name: &String) -> f64 {
    set_color(cr, role, 0.85);
    cr.rectangle(x, (LEGEND_H - SWATCH) / 2.0, SWATCH, SWATCH);
    let _ = cr.fill();
    let x = x + SWATCH + 4.0;
    x + draw_text(cr, layout, Some(name), x, 1.0, -1.0, false, PAL_FG_MUTED) + 14.0
}

/// Height of a bar for value out of top over h (a pixel at least when not 0)
fn bar_height(value: u64, top: u64, h: f64) -> f64 {
    if value == 0 || top == 0 {
        return 0.0;
    }
    max(1.0, h * value as f64 / top as f64)
}

impl Histogram {
    /// Every how many groups a label is drawn, so that they do not overlap
    fn label_step(&self, layout: &gtk4::pango::Layout, slot: f64) -> u32 {
        let mut widest = 0;
        layout.set_width(-1);
        for b in &self.bins {
            set_text(layout, b.label.as_ref());
            let (w, _) = layout.pixel_size();
            widest = widest.max(w);
        }
        if slot <= 0.0 {
            return 1;
        }
        let step = ((widest as f64 + 6.0) / slot) as u32 + 1;
        step.max(1)
    }

    fn draw(&self, area: &gtk4::DrawingArea, cr: &gtk4::cairo::Context, width: i32, height: i32) {
        let n = self.bins.len();
        let layout = area.create_pango_layout(None);
        layout.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        layout.set_single_paragraph_mode(true);
        let x = legend_item(cr, &layout, 0.0, COUNT_ROLE, &tr("Files"));
        legend_item(cr, &layout, x, SIZE_ROLE, &tr("Size"));
        let plot_h = height as f64 - LEGEND_H - LABEL_H - 4.0;
        if n == 0 || plot_h <= 4.0 {
            return;
        }
        let top_count = self.bins.iter().map(|b| b.count).max().unwrap_or(0);
        let top_size = self.bins.iter().map(|b| b.size).max().unwrap_or(0);
        let slot = width as f64 / n as f64;
        let bar_w = min(BAR_MAX_W, max(1.0, (slot - 6.0) / 2.0));
        let base = LEGEND_H + 4.0 + plot_h;
        let step = self.label_step(&layout, slot);
        let focused = self.activate.is_some() && area.has_focus();
        for (i, b) in self.bins.iter().enumerate() {
            let sx = slot * i as f64;
            let cx = sx + slot / 2.0;
            let chosen = i as i32 == self.selected;
            if chosen || Some(i) == self.hover {
                set_color(cr, if chosen { PAL_BG_SELECTED } else { PAL_BG_HOVER }, 1.0);
                cr.rectangle(sx, LEGEND_H, slot, height as f64 - LEGEND_H);
                let _ = cr.fill();
            }
            let alpha = if self.selected < 0 || chosen { 0.85 } else { 0.35 };
            let hc = bar_height(b.count, top_count, plot_h);
            let hs = bar_height(b.size, top_size, plot_h);
            set_color(cr, COUNT_ROLE, alpha);
            cr.rectangle(cx - bar_w - 1.0, base - hc, bar_w, hc);
            let _ = cr.fill();
            set_color(cr, SIZE_ROLE, alpha);
            cr.rectangle(cx + 1.0, base - hs, bar_w, hs);
            let _ = cr.fill();
            if (i as u32) % step == 0 || chosen {
                let role = if chosen { PAL_FG_STRONG } else { PAL_FG_MUTED };
                draw_text(
                    cr,
                    &layout,
                    b.label.as_ref(),
                    cx,
                    base + 2.0,
                    max(slot * step as f64, slot) - 2.0,
                    true,
                    role,
                );
            }
            if focused && i as i32 == self.cursor {
                set_color(cr, PAL_FOCUS_RING, 1.0);
                cr.set_line_width(1.5);
                cr.rectangle(sx + 1.0, LEGEND_H + 1.0, max(slot - 2.0, 1.0), height as f64 - LEGEND_H - 2.0);
                let _ = cr.stroke();
            }
        }
        // The baseline
        set_color(cr, PAL_BORDER, 1.0);
        cr.rectangle(0.0, base, width as f64, 1.0);
        let _ = cr.fill();
    }

    /// The group at x, if any
    fn bin_at(&self, area: &gtk4::DrawingArea, x: f64) -> Option<usize> {
        let width = area.width();
        if self.bins.is_empty() || width <= 0 || x < 0.0 || x >= width as f64 {
            return None;
        }
        Some((x * self.bins.len() as f64 / width as f64) as usize)
    }
}

fn set_hover(s: &Shared, area: &gtk4::DrawingArea, bin: Option<usize>) {
    if s.borrow().hover == bin {
        return;
    }
    s.borrow_mut().hover = bin;
    area.queue_draw();
}

/// Call the activate handler on bin (no borrow held: it may change the chart)
fn activate_bin(s: &Shared, bin: i32) {
    let call = {
        let mut hg = s.borrow_mut();
        match hg.activate.clone() {
            Some(f) if bin >= 0 && (bin as usize) < hg.bins.len() => {
                hg.cursor = bin;
                Some(f)
            }
            _ => None,
        }
    };
    if let Some(f) = call {
        f(bin as u32);
    }
}

mod imp {
    use super::*;

    /// The chart's layout: its height squeezed to MIN_HEIGHT,
    /// NATURAL_HEIGHT when there is room; no child
    #[derive(Default)]
    pub struct ChartLayout;

    #[glib::object_subclass]
    impl ObjectSubclass for ChartLayout {
        const NAME: &'static str = "LookinHistogramChartLayout";
        type Type = super::ChartLayout;
        type ParentType = gtk4::LayoutManager;
    }

    impl ObjectImpl for ChartLayout {}

    impl LayoutManagerImpl for ChartLayout {
        fn request_mode(&self, _widget: &gtk4::Widget) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::ConstantSize
        }

        fn measure(
            &self,
            _widget: &gtk4::Widget,
            orientation: gtk4::Orientation,
            _for_size: i32,
        ) -> (i32, i32, i32, i32) {
            let vertical = orientation == gtk4::Orientation::Vertical;
            (if vertical { MIN_HEIGHT } else { 0 }, if vertical { NATURAL_HEIGHT } else { 0 }, -1, -1)
        }

        fn allocate(&self, _widget: &gtk4::Widget, _width: i32, _height: i32, _baseline: i32) {}
    }

    /// The pair's layout (pair_measure(), pair_allocate())
    #[derive(Default)]
    pub struct PairLayout;

    #[glib::object_subclass]
    impl ObjectSubclass for PairLayout {
        const NAME: &'static str = "LookinHistogramPairLayout";
        type Type = super::PairLayout;
        type ParentType = gtk4::LayoutManager;
    }

    impl ObjectImpl for PairLayout {}

    impl LayoutManagerImpl for PairLayout {
        fn request_mode(&self, _widget: &gtk4::Widget) -> gtk4::SizeRequestMode {
            gtk4::SizeRequestMode::HeightForWidth
        }

        fn measure(
            &self,
            widget: &gtk4::Widget,
            orientation: gtk4::Orientation,
            for_size: i32,
        ) -> (i32, i32, i32, i32) {
            pair_measure(widget, orientation, for_size)
        }

        fn allocate(&self, widget: &gtk4::Widget, width: i32, height: i32, _baseline: i32) {
            pair_allocate(widget, width, height);
        }
    }
}

glib::wrapper! {
    /// The layout manager of a chart
    pub struct ChartLayout(ObjectSubclass<imp::ChartLayout>) @extends gtk4::LayoutManager;
}

glib::wrapper! {
    /// The layout manager of a pair
    pub struct PairLayout(ObjectSubclass<imp::PairLayout>) @extends gtk4::LayoutManager;
}

/// A chart (histogram.rs): a drawing area with its state
pub fn chart_new() -> gtk4::DrawingArea {
    adopt();
    let area = gtk4::DrawingArea::new();
    let s: Shared = Rc::new(RefCell::new(Histogram {
        area: area.downgrade(),
        bins: Vec::new(),
        hover: None,
        selected: -1,
        cursor: 0,
        activate: None,
    }));
    area.add_css_class("histogram");
    area.set_hexpand(true);
    area.set_layout_manager(Some(glib::Object::new::<ChartLayout>()));
    {
        let s = s.clone();
        area.set_draw_func(move |area, cr, w, h| s.borrow().draw(area, cr, w, h));
    }
    area.set_has_tooltip(true);
    {
        let s = s.clone();
        area.connect_query_tooltip(move |area, x, y, keyboard, tooltip| {
            let area = area.downcast_ref::<gtk4::DrawingArea>().unwrap();
            let hg = s.borrow();
            let bin = if keyboard {
                usize::try_from(hg.cursor).ok()
            } else if y as f64 >= LEGEND_H {
                hg.bin_at(area, x as f64)
            } else {
                None
            };
            let Some(tip) = bin.and_then(|bin| hg.bins.get(bin)?.tip.as_ref()) else { return false };
            tooltip.set_text(Some(tip.as_str()));
            true
        });
    }
    let motion = gtk4::EventControllerMotion::new();
    {
        let (s, weak) = (s.clone(), area.downgrade());
        motion.connect_motion(move |_, x, y| {
            let Some(area) = weak.upgrade() else { return };
            let bin = if y >= LEGEND_H { s.borrow().bin_at(&area, x) } else { None };
            set_hover(&s, &area, bin);
        });
    }
    {
        let (s, weak) = (s.clone(), area.downgrade());
        motion.connect_leave(move |_| {
            if let Some(area) = weak.upgrade() {
                set_hover(&s, &area, None);
            }
        });
    }
    area.add_controller(motion);
    let click = gtk4::GestureClick::new();
    click.set_button(gtk4::gdk::BUTTON_PRIMARY);
    {
        let (s, weak) = (s.clone(), area.downgrade());
        click.connect_pressed(move |gesture, _, x, y| {
            let Some(area) = weak.upgrade() else { return };
            let bin = if y >= LEGEND_H { s.borrow().bin_at(&area, x) } else { None };
            let Some(bin) = bin.filter(|_| s.borrow().activate.is_some()) else { return };
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            area.grab_focus();
            activate_bin(&s, bin as i32);
        });
    }
    area.add_controller(click);
    let keys = gtk4::EventControllerKey::new();
    {
        let (s, weak) = (s.clone(), area.downgrade());
        keys.connect_key_pressed(move |_, keyval, _, state| {
            use gtk4::gdk::Key;
            let Some(area) = weak.upgrade() else { return glib::Propagation::Proceed };
            let (n, cursor) = {
                let hg = s.borrow();
                (hg.bins.len() as i32, hg.cursor)
            };
            if s.borrow().activate.is_none()
                || n == 0
                || state.intersects(gtk4::gdk::ModifierType::CONTROL_MASK | gtk4::gdk::ModifierType::ALT_MASK)
            {
                return glib::Propagation::Proceed;
            }
            let cursor = cursor.clamp(0, n - 1);
            let cursor = match keyval {
                Key::Left | Key::KP_Left => (cursor - 1).max(0),
                Key::Right | Key::KP_Right => (cursor + 1).min(n - 1),
                Key::Home => 0,
                Key::End => n - 1,
                Key::Return | Key::KP_Enter | Key::space => {
                    activate_bin(&s, cursor);
                    return glib::Propagation::Stop;
                }
                _ => return glib::Propagation::Proceed,
            };
            s.borrow_mut().cursor = cursor;
            area.trigger_tooltip_query();
            area.queue_draw();
            glib::Propagation::Stop
        });
    }
    area.add_controller(keys);
    let focus = gtk4::EventControllerFocus::new();
    {
        let weak = area.downgrade();
        focus.connect_enter(move |_| {
            if let Some(a) = weak.upgrade() {
                a.queue_draw();
            }
        });
    }
    {
        let weak = area.downgrade();
        focus.connect_leave(move |_| {
            if let Some(a) = weak.upgrade() {
                a.queue_draw();
            }
        });
    }
    area.add_controller(focus);
    gtk_glue::set_rust_data(&area, HISTOGRAM_KEY, s);
    area
}

fn set_activate(s: &Shared, area: &gtk4::DrawingArea, activate: Option<Rc<dyn Fn(u32)>>) {
    let on = activate.is_some();
    s.borrow_mut().activate = activate;
    area.set_focusable(on);
    area.set_cursor_from_name(if on { Some("pointer") } else { None });
}

/// The state of a chart of histogram_chart()
fn shared_of(chart: &gtk4::Widget) -> Option<(Shared, gtk4::DrawingArea)> {
    let s = gtk_glue::rust_data::<_, RefCell<Histogram>>(chart, HISTOGRAM_KEY)?;
    let area = s.borrow().area.upgrade()?;
    Some((s, area))
}

/// A group of histogram_show(): its label, tooltip, number and room
pub struct HistogramGroup {
    pub label: Option<String>,
    pub tip: Option<String>,
    pub count: u64,
    pub size: u64,
}

/// A chart, as histogram_new()
pub fn histogram_chart() -> gtk4::Widget {
    chart_new().upcast()
}

/// Show groups, as histogram_set()
pub fn histogram_show(chart: &gtk4::Widget, groups: Vec<HistogramGroup>) {
    let Some((s, area)) = shared_of(chart) else { return };
    {
        let mut hg = s.borrow_mut();
        let n = groups.len() as i32;
        hg.bins =
            groups.into_iter().map(|g| Bin { label: g.label, tip: g.tip, count: g.count, size: g.size }).collect();
        hg.hover = None;
        if hg.selected >= n {
            hg.selected = -1;
        }
        if hg.cursor >= n {
            hg.cursor = if n > 0 { n - 1 } else { 0 };
        }
    }
    area.queue_draw();
}

/// activate(bin) on a click or a key, as histogram_set_activate()
pub fn histogram_on_activate(chart: &gtk4::Widget, activate: impl Fn(u32) + 'static) {
    if let Some((s, area)) = shared_of(chart) {
        set_activate(&s, &area, Some(Rc::new(activate)));
    }
}

/// No group can be chosen any more (histogram_set_activate() with no handler)
pub fn histogram_off_activate(chart: &gtk4::Widget) {
    if let Some((s, area)) = shared_of(chart) {
        set_activate(&s, &area, None);
    }
}

/// Outline group bin; -1: none, as histogram_set_selected()
pub fn histogram_select(chart: &gtk4::Widget, bin: i32) {
    adopt();
    let Some((s, area)) = shared_of(chart) else { return };
    {
        let mut hg = s.borrow_mut();
        hg.selected = if bin >= 0 && (bin as usize) < hg.bins.len() { bin } else { -1 };
        if hg.selected >= 0 {
            hg.cursor = hg.selected;
        }
    }
    area.queue_draw();
}

/// Two widgets side by side or one over the other, as histogram_pair_new()
pub fn histogram_pair(first: &gtk4::Widget, second: &gtk4::Widget) -> gtk4::Widget {
    adopt();
    // A box for its children, laid out by the pair (no box setters used)
    let pair = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    pair.set_layout_manager(Some(glib::Object::new::<PairLayout>()));
    pair.add_css_class("histogram-pair");
    pair.set_hexpand(true);
    pair.append(first);
    pair.append(second);
    gtk_glue::set_rust_data(
        &pair,
        PAIR_KEY,
        Rc::new(Pair { side: Cell::new(-1), idle: RefCell::new(None), changed: RefCell::new(None) }),
    );
    pair.upcast()
}

/// changed(side_by_side) when the pair goes from one layout to the other,
/// as histogram_pair_set_changed()
pub fn histogram_pair_on_changed(pair: &gtk4::Widget, changed: impl Fn(bool) + 'static) {
    if let Some(p) = pair_of(pair) {
        p.changed.replace(Some(Rc::new(changed)));
    }
}

// The pair

const PAIR_SPACING: i32 = 16;
const PAIR_KEY: &str = "lookin-histogram-pair";
/// HISTOGRAM_PAIR_MIN_WIDTH
const PAIR_MIN_WIDTH: i32 = 280;

struct Pair {
    /// Last layout: 1 side by side, 0 one over the other, -1 none yet
    side: Cell<i32>,
    /// The handler to call
    idle: RefCell<Option<glib::SourceId>>,
    changed: RefCell<Option<Rc<dyn Fn(bool)>>>,
}

impl Drop for Pair {
    fn drop(&mut self) {
        if let Some(id) = self.idle.take() {
            id.remove();
        }
    }
}

fn pair_of(pair: &gtk4::Widget) -> Option<Rc<Pair>> {
    gtk_glue::rust_data::<_, Pair>(pair, PAIR_KEY)
}

fn pair_side_by_side(width: i32) -> bool {
    !(0..2 * PAIR_MIN_WIDTH + PAIR_SPACING).contains(&width)
}

fn kids(widget: &gtk4::Widget) -> [Option<gtk4::Widget>; 2] {
    [widget.first_child(), widget.last_child()]
}

fn laid_out(w: &Option<gtk4::Widget>) -> Option<&gtk4::Widget> {
    w.as_ref().filter(|w| w.should_layout())
}

fn pair_measure(widget: &gtk4::Widget, orientation: gtk4::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
    let kids = kids(widget);
    let mut mins = [0; 2];
    let mut nats = [0; 2];
    let vertical = orientation == gtk4::Orientation::Vertical;
    let side = vertical && pair_side_by_side(for_size);
    for i in 0..2 {
        let Some(k) = laid_out(&kids[i]) else { continue };
        let each = if vertical && for_size >= 0 && side { ((for_size - PAIR_SPACING) / 2).max(0) } else { for_size };
        (mins[i], nats[i], _, _) = k.measure(orientation, each);
    }
    let (minimum, natural) = if !vertical {
        // Narrow: one over the other; natural: side by side (the width
        // taken from the panel, never asked for)
        (mins[0].max(mins[1]), nats[0] + nats[1] + PAIR_SPACING)
    } else if side {
        (mins[0].max(mins[1]), nats[0].max(nats[1]))
    } else {
        (mins[0] + mins[1] + PAIR_SPACING, nats[0] + nats[1] + PAIR_SPACING)
    };
    (minimum, natural, -1, -1)
}

fn pair_allocate(widget: &gtk4::Widget, width: i32, height: i32) {
    let kids = kids(widget);
    let mut side = pair_side_by_side(width);
    if !side {
        // Not tall enough for one over the other: side by side, squeezed,
        // rather than cut
        let mut need = PAIR_SPACING;
        for k in &kids {
            if let Some(k) = laid_out(k) {
                need += k.measure(gtk4::Orientation::Vertical, width).0;
            }
        }
        side = height < need;
    }
    if let Some(p) = pair_of(widget) {
        if p.side.get() != side as i32 {
            let first = p.side.get() < 0;
            p.side.set(side as i32);
            // Told once the layout is over (the handler may move a pane)
            if !first && p.changed.borrow().is_some() && p.idle.borrow().is_none() {
                let weak = Rc::downgrade(&p);
                let id = glib::idle_add_local_full(glib::Priority::DEFAULT_IDLE, move || {
                    if let Some(p) = weak.upgrade() {
                        // The source ends with this run
                        p.idle.take();
                        let f = p.changed.borrow().clone();
                        if let Some(f) = f {
                            f(p.side.get() == 1);
                        }
                    }
                    glib::ControlFlow::Break
                });
                p.idle.replace(Some(id));
            }
        }
    }
    let mut w = if side { ((width - PAIR_SPACING) / 2).max(0) } else { width };
    let mut h = if side { height } else { ((height - PAIR_SPACING) / 2).max(0) };
    for (i, k) in kids.iter().enumerate() {
        let Some(k) = laid_out(k) else { continue };
        let i = i as i32;
        let x = if side { i * (w + PAIR_SPACING) } else { 0 };
        let y = if side { 0 } else { i * (h + PAIR_SPACING) };
        if i == 1 {
            // The second takes what the halves leave over
            if side {
                w = width - x;
            } else {
                h = height - y;
            }
        }
        k.size_allocate(&gtk4::Allocation::new(x, y, w.max(0), h.max(0)), -1);
    }
}
