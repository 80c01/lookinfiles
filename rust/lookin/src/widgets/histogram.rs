//! A bar chart of files in a few groups (widgets/histogram.rs): two
//! bars per group (the number of files and the room they take, each series
//! scaled to its largest group), a legend, a short label under each group
//! (some left out when they do not fit), the group under the pointer lit,
//! its tooltip, activation by click or keyboard, a chosen group outlined;
//! and the pair of charts side by side or one over the other.

use crate::gettext::tr;
use crate::gtk_glue::{adopt, to_c};
use crate::theme::palette::{self, PAL_BG_HOVER, PAL_BG_SELECTED, PAL_BORDER, PAL_FG_MUTED, PAL_FG_STRONG, PAL_FOCUS_RING};
use crate::theme::palette::{PAL_ICON_BLUE, PAL_ICON_ORANGE};
use gtk4::glib;
use gtk4::glib::translate::ToGlibPtr;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;
use std::rc::Rc;

use gtk4::ffi::GtkWidget;
use gtk4::glib::gobject_ffi as gobject;

const HISTOGRAM_KEY: &CStr = c"lookin-histogram";
/// Strip of the legend, at the top
const LEGEND_H: f64 = 18.0;
/// Strip of the labels, at the bottom
const LABEL_H: f64 = 16.0;
/// Widest bar
const BAR_MAX_W: f64 = 16.0;
/// A chart squeezed
const MIN_HEIGHT: c_int = 48;
const NATURAL_HEIGHT: c_int = 120;
/// Square of a colour in the legend
const SWATCH: f64 = 9.0;
const COUNT_ROLE: usize = PAL_ICON_BLUE;
const SIZE_ROLE: usize = PAL_ICON_ORANGE;
const PANGO_SCALE: f64 = gtk4::pango::ffi::PANGO_SCALE as f64;

extern "C" {
    fn pango_cairo_show_layout(cr: *mut c_void, layout: *mut c_void);
}

/// HistogramBin of histogram.rs
#[repr(C)]
pub struct HistogramBin {
    pub label: *const c_char,
    pub tip: *const c_char,
    pub count: u64,
    pub size: u64,
}

struct Bin {
    label: Option<CString>,
    tip: Option<CString>,
    count: u64,
    size: u64,
}

type Activate = unsafe extern "C" fn(data: *mut c_void, bin: c_uint);

struct Histogram {
    area: glib::WeakRef<gtk4::DrawingArea>,
    bins: Vec<Bin>,
    /// Group under the pointer, -1: none
    hover: i32,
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
    // SAFETY: a live context and layout
    unsafe {
        pango_cairo_show_layout(
            cr.to_raw_none().cast(),
            ToGlibPtr::<*mut gtk4::pango::ffi::PangoLayout>::to_glib_none(layout).0.cast(),
        )
    };
}

/// pango_layout_set_text() with a C string (NULL as C passes it)
fn set_text(layout: &gtk4::pango::Layout, text: Option<&CString>) {
    // SAFETY: a live layout, a C string
    unsafe {
        gtk4::pango::ffi::pango_layout_set_text(
            layout.to_glib_none().0,
            text.map_or(std::ptr::null(), |t| t.as_ptr()),
            -1,
        )
    };
}

/// Text in one line, centred on x (cut to width) or from x when not
/// centred; its width
#[allow(clippy::too_many_arguments)]
fn draw_text(
    cr: &gtk4::cairo::Context,
    layout: &gtk4::pango::Layout,
    text: Option<&CString>,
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

fn legend_item(cr: &gtk4::cairo::Context, layout: &gtk4::pango::Layout, x: f64, role: usize, name: &CString) -> f64 {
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

/// Every how many groups a label is drawn, so that they do not overlap
fn label_step(hg: &Histogram, layout: &gtk4::pango::Layout, slot: f64) -> u32 {
    let mut widest = 0;
    layout.set_width(-1);
    for b in &hg.bins {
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

fn draw(hg: &Histogram, area: &gtk4::DrawingArea, cr: &gtk4::cairo::Context, width: i32, height: i32) {
    let n = hg.bins.len();
    let layout = area.create_pango_layout(None);
    layout.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    layout.set_single_paragraph_mode(true);
    let x = legend_item(cr, &layout, 0.0, COUNT_ROLE, &tr("Files"));
    legend_item(cr, &layout, x, SIZE_ROLE, &tr("Size"));
    let plot_h = height as f64 - LEGEND_H - LABEL_H - 4.0;
    if n == 0 || plot_h <= 4.0 {
        return;
    }
    let top_count = hg.bins.iter().map(|b| b.count).max().unwrap_or(0);
    let top_size = hg.bins.iter().map(|b| b.size).max().unwrap_or(0);
    let slot = width as f64 / n as f64;
    let bar_w = min(BAR_MAX_W, max(1.0, (slot - 6.0) / 2.0));
    let base = LEGEND_H + 4.0 + plot_h;
    let step = label_step(hg, &layout, slot);
    let focused = hg.activate.is_some() && area.has_focus();
    for (i, b) in hg.bins.iter().enumerate() {
        let sx = slot * i as f64;
        let cx = sx + slot / 2.0;
        let chosen = i as i32 == hg.selected;
        if chosen || i as i32 == hg.hover {
            set_color(cr, if chosen { PAL_BG_SELECTED } else { PAL_BG_HOVER }, 1.0);
            cr.rectangle(sx, LEGEND_H, slot, height as f64 - LEGEND_H);
            let _ = cr.fill();
        }
        let alpha = if hg.selected < 0 || chosen { 0.85 } else { 0.35 };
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
            draw_text(cr, &layout, b.label.as_ref(), cx, base + 2.0, max(slot * step as f64, slot) - 2.0, true, role);
        }
        if focused && i as i32 == hg.cursor {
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

/// The group at x, -1 if none
fn bin_at(hg: &Histogram, area: &gtk4::DrawingArea, x: f64) -> i32 {
    let width = area.width();
    if hg.bins.is_empty() || width <= 0 || x < 0.0 || x >= width as f64 {
        return -1;
    }
    (x * hg.bins.len() as f64 / width as f64) as i32
}

fn set_hover(s: &Shared, area: &gtk4::DrawingArea, bin: i32) {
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

/// Its height: squeezed to MIN_HEIGHT, NATURAL_HEIGHT when there is room
unsafe extern "C" fn chart_measure(
    _widget: *mut GtkWidget,
    orientation: gtk4::ffi::GtkOrientation,
    _for_size: c_int,
    minimum: *mut c_int,
    natural: *mut c_int,
    minimum_baseline: *mut c_int,
    natural_baseline: *mut c_int,
) {
    let vertical = orientation == gtk4::ffi::GTK_ORIENTATION_VERTICAL;
    *minimum = if vertical { MIN_HEIGHT } else { 0 };
    *natural = if vertical { NATURAL_HEIGHT } else { 0 };
    *minimum_baseline = -1;
    *natural_baseline = -1;
}

/// No child
unsafe extern "C" fn chart_allocate(_widget: *mut GtkWidget, _width: c_int, _height: c_int, _baseline: c_int) {}

unsafe extern "C" fn histogram_free(p: *mut c_void) {
    drop(Box::from_raw(p as *mut Shared));
}

pub extern "C" fn histogram_new() -> *mut GtkWidget {
    adopt();
    let area = gtk4::DrawingArea::new();
    let s: Shared = Rc::new(RefCell::new(Histogram {
        area: area.downgrade(),
        bins: Vec::new(),
        hover: -1,
        selected: -1,
        cursor: 0,
        activate: None,
    }));
    area.add_css_class("histogram");
    area.set_hexpand(true);
    // SAFETY: a new layout manager for the area (it takes the reference)
    unsafe {
        let layout = gtk4::ffi::gtk_custom_layout_new(None, Some(chart_measure), Some(chart_allocate));
        gtk4::ffi::gtk_widget_set_layout_manager(area.upcast_ref::<gtk4::Widget>().to_glib_none().0, layout);
    }
    {
        let s = s.clone();
        area.set_draw_func(move |area, cr, w, h| draw(&s.borrow(), area, cr, w, h));
    }
    area.set_has_tooltip(true);
    {
        let s = s.clone();
        area.connect_query_tooltip(move |area, x, y, keyboard, tooltip| {
            let area = area.downcast_ref::<gtk4::DrawingArea>().unwrap();
            let hg = s.borrow();
            let bin = if keyboard {
                hg.cursor
            } else if y as f64 >= LEGEND_H {
                bin_at(&hg, area, x as f64)
            } else {
                -1
            };
            if bin < 0 || bin as usize >= hg.bins.len() {
                return false;
            }
            let Some(tip) = &hg.bins[bin as usize].tip else { return false };
            // SAFETY: a live tooltip, a C string
            unsafe { gtk4::ffi::gtk_tooltip_set_text(tooltip.to_glib_none().0, tip.as_ptr()) };
            true
        });
    }
    let motion = gtk4::EventControllerMotion::new();
    {
        let (s, weak) = (s.clone(), area.downgrade());
        motion.connect_motion(move |_, x, y| {
            let Some(area) = weak.upgrade() else { return };
            let bin = if y >= LEGEND_H { bin_at(&s.borrow(), &area, x) } else { -1 };
            set_hover(&s, &area, bin);
        });
    }
    {
        let (s, weak) = (s.clone(), area.downgrade());
        motion.connect_leave(move |_| {
            if let Some(area) = weak.upgrade() {
                set_hover(&s, &area, -1);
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
            let bin = if y >= LEGEND_H { bin_at(&s.borrow(), &area, x) } else { -1 };
            if s.borrow().activate.is_none() || bin < 0 {
                return;
            }
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            area.grab_focus();
            activate_bin(&s, bin);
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
    crate::gtk_glue::set_data_full(&area, HISTOGRAM_KEY, Box::into_raw(Box::new(s)).cast(), Some(histogram_free));
    to_c(area)
}

/// The chart's state, None when chart is NULL or not a chart
unsafe fn of_chart(chart: *mut GtkWidget) -> Option<(Shared, gtk4::DrawingArea)> {
    adopt();
    if chart.is_null() {
        return None;
    }
    let p = gobject::g_object_get_data(chart.cast(), HISTOGRAM_KEY.as_ptr()) as *const Shared;
    let s = p.as_ref()?.clone();
    let area = s.borrow().area.upgrade()?;
    Some((s, area))
}

/// Show n groups (copied)
///
/// # Safety
/// `chart` is NULL or a widget; bins holds n groups.
pub unsafe extern "C" fn histogram_set(chart: *mut GtkWidget, bins: *const HistogramBin, n: c_uint) {
    let Some((s, area)) = of_chart(chart) else { return };
    let copy = |p: *const c_char| (!p.is_null()).then(|| CStr::from_ptr(p).to_owned());
    {
        let mut hg = s.borrow_mut();
        hg.bins = (0..n as usize)
            .map(|i| {
                let b = &*bins.add(i);
                Bin { label: copy(b.label), tip: copy(b.tip), count: b.count, size: b.size }
            })
            .collect();
        hg.hover = -1;
        if hg.selected >= n as i32 {
            hg.selected = -1;
        }
        if hg.cursor >= n as i32 {
            hg.cursor = if n > 0 { n as i32 - 1 } else { 0 };
        }
    }
    area.queue_draw();
}

/// A click on a group, or Enter / Space on the one with the focus, calls
/// activate (the chart takes the focus then)
///
/// # Safety
/// `chart` is NULL or a widget; activate takes data.
pub unsafe extern "C" fn histogram_set_activate(chart: *mut GtkWidget, activate: Option<Activate>, data: *mut c_void) {
    let Some((s, area)) = of_chart(chart) else { return };
    // SAFETY: the caller's handler takes data
    let f = activate.map(|f| Rc::new(move |bin: u32| unsafe { f(data, bin as c_uint) }) as Rc<dyn Fn(u32)>);
    set_activate(&s, &area, f);
}

fn set_activate(s: &Shared, area: &gtk4::DrawingArea, activate: Option<Rc<dyn Fn(u32)>>) {
    let on = activate.is_some();
    s.borrow_mut().activate = activate;
    area.set_focusable(on);
    area.set_cursor_from_name(if on { Some("pointer") } else { None });
}

/// The state of a chart of histogram_chart()
fn shared_of(chart: &gtk4::Widget) -> Option<(Shared, gtk4::DrawingArea)> {
    let p = crate::gtk_glue::get_data_ptr(chart, HISTOGRAM_KEY) as *const Shared;
    // SAFETY: NULL or the state the chart holds (histogram_new()), alive as long as it
    let s = unsafe { p.as_ref() }?.clone();
    let area = s.borrow().area.upgrade()?;
    Some((s, area))
}

/// A group of histogram_show(): its label, tooltip, number and room
pub struct HistogramGroup {
    pub label: Option<CString>,
    pub tip: Option<CString>,
    pub count: u64,
    pub size: u64,
}

/// A chart, as histogram_new()
pub fn histogram_chart() -> gtk4::Widget {
    // SAFETY: the new chart, floating, taken here
    unsafe { gtk4::glib::translate::from_glib_none(histogram_new()) }
}

/// Show groups, as histogram_set()
pub fn histogram_show(chart: &gtk4::Widget, groups: Vec<HistogramGroup>) {
    let Some((s, area)) = shared_of(chart) else { return };
    {
        let mut hg = s.borrow_mut();
        let n = groups.len() as i32;
        hg.bins = groups.into_iter()
            .map(|g| Bin { label: g.label, tip: g.tip, count: g.count, size: g.size })
            .collect();
        hg.hover = -1;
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

/// Outline group bin; -1: none, as histogram_set_selected()
pub fn histogram_select(chart: &gtk4::Widget, bin: i32) {
    let p: *mut GtkWidget = chart.to_glib_none().0;
    // SAFETY: a live widget
    unsafe { histogram_set_selected(p, bin) };
}

/// Two widgets side by side or one over the other, as histogram_pair_new()
pub fn histogram_pair(first: &gtk4::Widget, second: &gtk4::Widget) -> gtk4::Widget {
    let (a, b): (*mut GtkWidget, *mut GtkWidget) = (first.to_glib_none().0, second.to_glib_none().0);
    // SAFETY: live widgets; the new pair, floating, taken here
    unsafe { gtk4::glib::translate::from_glib_none(histogram_pair_new(a, b)) }
}

/// changed(side_by_side) when the pair goes from one layout to the other,
/// as histogram_pair_set_changed()
pub fn histogram_pair_on_changed(pair: &gtk4::Widget, changed: impl Fn(bool) + 'static) {
    let p = crate::gtk_glue::get_data_ptr(pair, PAIR_KEY) as *mut Pair;
    // SAFETY: NULL or the state the pair holds (histogram_pair_new()), alive as long as it
    if let Some(p) = unsafe { p.as_mut() } {
        p.changed = Some(Rc::new(changed));
    }
}

/// Outline group bin as the one chosen; -1: none
///
/// # Safety
/// `chart` is NULL or a widget.
pub unsafe extern "C" fn histogram_set_selected(chart: *mut GtkWidget, bin: c_int) {
    let Some((s, area)) = of_chart(chart) else { return };
    {
        let mut hg = s.borrow_mut();
        hg.selected = if bin >= 0 && (bin as usize) < hg.bins.len() { bin } else { -1 };
        if hg.selected >= 0 {
            hg.cursor = hg.selected;
        }
    }
    area.queue_draw();
}

// The pair

const PAIR_SPACING: c_int = 16;
const PAIR_KEY: &CStr = c"lookin-histogram-pair";
/// HISTOGRAM_PAIR_MIN_WIDTH
const PAIR_MIN_WIDTH: c_int = 280;

type Changed = unsafe extern "C" fn(data: *mut c_void, side_by_side: c_int);

struct Pair {
    /// Last layout: 1 side by side, 0 one over the other, -1 none yet
    side: i32,
    /// The handler to call
    idle: c_uint,
    changed: Option<Rc<dyn Fn(bool)>>,
}

fn pair_side_by_side(width: c_int) -> bool {
    width < 0 || width >= 2 * PAIR_MIN_WIDTH + PAIR_SPACING
}

unsafe extern "C" fn pair_changed_idle(data: *mut c_void) -> c_int {
    let p = &mut *(data as *mut Pair);
    p.idle = 0;
    if let Some(f) = p.changed.clone() {
        f(p.side == 1);
    }
    0
}

unsafe extern "C" fn pair_free(data: *mut c_void) {
    let p = Box::from_raw(data as *mut Pair);
    if p.idle != 0 {
        glib::ffi::g_source_remove(p.idle);
    }
}

unsafe extern "C" fn pair_request_mode(_widget: *mut GtkWidget) -> gtk4::ffi::GtkSizeRequestMode {
    gtk4::ffi::GTK_SIZE_REQUEST_HEIGHT_FOR_WIDTH
}

unsafe fn kids(widget: *mut GtkWidget) -> [*mut GtkWidget; 2] {
    [gtk4::ffi::gtk_widget_get_first_child(widget), gtk4::ffi::gtk_widget_get_last_child(widget)]
}

unsafe fn laid_out(w: *mut GtkWidget) -> bool {
    !w.is_null() && gtk4::ffi::gtk_widget_should_layout(w) != 0
}

unsafe extern "C" fn pair_measure(
    widget: *mut GtkWidget,
    orientation: gtk4::ffi::GtkOrientation,
    for_size: c_int,
    minimum: *mut c_int,
    natural: *mut c_int,
    minimum_baseline: *mut c_int,
    natural_baseline: *mut c_int,
) {
    let kids = kids(widget);
    let mut mins = [0; 2];
    let mut nats = [0; 2];
    let vertical = orientation == gtk4::ffi::GTK_ORIENTATION_VERTICAL;
    let side = vertical && pair_side_by_side(for_size);
    for i in 0..2 {
        if !laid_out(kids[i]) {
            continue;
        }
        let each = if vertical && for_size >= 0 && side { ((for_size - PAIR_SPACING) / 2).max(0) } else { for_size };
        gtk4::ffi::gtk_widget_measure(kids[i], orientation, each, &mut mins[i], &mut nats[i], null_mut(), null_mut());
    }
    if !vertical {
        // Narrow: one over the other; natural: side by side (the width
        // taken from the panel, never asked for)
        *minimum = mins[0].max(mins[1]);
        *natural = nats[0] + nats[1] + PAIR_SPACING;
    } else if side {
        *minimum = mins[0].max(mins[1]);
        *natural = nats[0].max(nats[1]);
    } else {
        *minimum = mins[0] + mins[1] + PAIR_SPACING;
        *natural = nats[0] + nats[1] + PAIR_SPACING;
    }
    *minimum_baseline = -1;
    *natural_baseline = -1;
}

unsafe extern "C" fn pair_allocate(widget: *mut GtkWidget, width: c_int, height: c_int, _baseline: c_int) {
    let kids = kids(widget);
    let mut side = pair_side_by_side(width);
    if !side {
        // Not tall enough for one over the other: side by side, squeezed,
        // rather than cut
        let mut need = PAIR_SPACING;
        for k in kids {
            let mut min = 0;
            if laid_out(k) {
                gtk4::ffi::gtk_widget_measure(
                    k,
                    gtk4::ffi::GTK_ORIENTATION_VERTICAL,
                    width,
                    &mut min,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                );
            }
            need += min;
        }
        side = height < need;
    }
    let p = gobject::g_object_get_data(widget.cast(), PAIR_KEY.as_ptr()) as *mut Pair;
    if let Some(p) = p.as_mut() {
        if p.side != side as i32 {
            let first = p.side < 0;
            p.side = side as i32;
            // Told once the layout is over (the handler may move a pane)
            if !first && p.changed.is_some() && p.idle == 0 {
                p.idle = glib::ffi::g_idle_add(Some(pair_changed_idle), (p as *mut Pair).cast());
            }
        }
    }
    let mut w = if side { ((width - PAIR_SPACING) / 2).max(0) } else { width };
    let mut h = if side { height } else { ((height - PAIR_SPACING) / 2).max(0) };
    for (i, &k) in kids.iter().enumerate() {
        if !laid_out(k) {
            continue;
        }
        let i = i as c_int;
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
        let a = gtk4::gdk::ffi::GdkRectangle { x, y, width: w.max(0), height: h.max(0) };
        gtk4::ffi::gtk_widget_size_allocate(k, &a, -1);
    }
}

/// Two charts (or boxes holding one) side by side or one over the other
///
/// # Safety
/// `first` and `second` are widgets.
pub unsafe extern "C" fn histogram_pair_new(first: *mut GtkWidget, second: *mut GtkWidget) -> *mut GtkWidget {
    adopt();
    // A box for its children, laid out by the pair (no box setters used)
    let pair = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    let pw: *mut GtkWidget = pair.upcast_ref::<gtk4::Widget>().to_glib_none().0;
    let layout = gtk4::ffi::gtk_custom_layout_new(Some(pair_request_mode), Some(pair_measure), Some(pair_allocate));
    gtk4::ffi::gtk_widget_set_layout_manager(pw, layout);
    pair.add_css_class("histogram-pair");
    pair.set_hexpand(true);
    gtk4::ffi::gtk_box_append(pw.cast(), first);
    gtk4::ffi::gtk_box_append(pw.cast(), second);
    let p = Box::new(Pair { side: -1, idle: 0, changed: None });
    crate::gtk_glue::set_data_full(&pair, PAIR_KEY, Box::into_raw(p).cast(), Some(pair_free));
    to_c(pair)
}

/// changed(data, side_by_side) is called when the pair goes from one
/// layout to the other
///
/// # Safety
/// `pair` is NULL or a widget; changed takes data.
pub unsafe extern "C" fn histogram_pair_set_changed(pair: *mut GtkWidget, changed: Option<Changed>, data: *mut c_void) {
    if pair.is_null() {
        return;
    }
    let p = gobject::g_object_get_data(pair.cast(), PAIR_KEY.as_ptr()) as *mut Pair;
    if let Some(p) = p.as_mut() {
        // SAFETY: the caller's handler takes data
        p.changed = changed.map(|f| Rc::new(move |side: bool| unsafe { f(data, side as c_int) }) as Rc<dyn Fn(bool)>);
    }
}

