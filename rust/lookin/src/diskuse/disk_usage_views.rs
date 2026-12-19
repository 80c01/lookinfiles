//! The views of the Disk Usage tab under its breakdown
//! (diskuse/disk_usage_views.rs), one shown at a time: the treemap
//! (disk_usage_map.rs), the wheel (disk_usage_wheel.rs) and the histograms
//! (disk_usage_charts.rs), all of the folder shown, chosen by three linked
//! buttons above them or in turn with v.

use super::disk_usage_charts::{disk_usage_charts_new, disk_usage_charts_show, disk_usage_search_fn, DiskUsageSearch,
                               DiskUsageSearchFn};
use super::disk_usage_map::{disk_usage_map_new, disk_usage_map_select, disk_usage_map_show, DiskUsageMapHandlers};
use super::disk_usage_wheel::{disk_usage_wheel_c_handlers, disk_usage_wheel_new, disk_usage_wheel_select,
                              disk_usage_wheel_show, DiskUsageWheelHandlers};
use crate::core::disk_scan::DiskNode;
use crate::gettext::tr;
use crate::gtk_glue::{rust_data, set_rust_data};
use gtk4::prelude::*;
use std::ffi::{c_char, c_void, CStr};
use std::rc::Rc;

const VIEWS_KEY: &str = "lookin-disk-usage-views";

const VIEW_MAP: usize = 0;
const VIEW_WHEEL: usize = 1;
const VIEW_CHARTS: usize = 2;
const VIEW_COUNT: usize = 3;

const VIEW_NAMES: [&str; VIEW_COUNT] = ["map", "wheel", "charts"];

/// DiskUsageViewsHandlers
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DiskUsageViewsHandlers {
    /// A click on the treemap or the wheel: name of the entry of the folder
    /// shown that holds the point
    pub selected: Option<unsafe extern "C" fn(data: *mut c_void, name: *const c_char)>,
    /// A double click on a folder (any depth)
    pub open: Option<unsafe extern "C" fn(data: *mut c_void, folder: *mut DiskNode)>,
    /// A double click on a file: its full path
    pub reveal: Option<unsafe extern "C" fn(data: *mut c_void, path: *const c_char)>,
    /// A click in the hole of the wheel: the parent folder
    pub up: Option<unsafe extern "C" fn(data: *mut c_void)>,
    /// A group of the histograms chosen (disk_usage_charts.rs)
    pub search: DiskUsageSearch,
    pub data: *mut c_void,
}

struct Views {
    buttons: [gtk4::ToggleButton; VIEW_COUNT],
    map: gtk4::Widget,
    wheel: gtk4::Widget,
    charts: gtk4::Widget,
}

/// A translated text
fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

fn view_button(label: &str, tooltip: &str) -> gtk4::ToggleButton {
    let b = gtk4::ToggleButton::with_label(label);
    // Cut in a narrow panel rather than widen it
    if let Some(text) = b.child().and_downcast::<gtk4::Label>() {
        text.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    }
    b.set_tooltip_text(Some(tooltip));
    b.set_focus_on_click(false);
    b
}

/// The views; handlers: what their clicks ask
///
/// # Safety
/// The functions of handlers take its data, alive as long as the views.
pub unsafe fn disk_usage_views_new(handlers: Option<&DiskUsageViewsHandlers>) -> gtk4::Widget {
    let h = handlers.copied().unwrap_or(DiskUsageViewsHandlers { selected: None, open: None, reveal: None, up: None,
                                                                 search: None, data: std::ptr::null_mut() });
    disk_usage_views_new_with(disk_usage_wheel_c_handlers(h.selected, h.open, h.reveal, h.up, h.data),
                              disk_usage_search_fn(h.search, h.data))
}

/// disk_usage_views_new() with closures: the clicks of the treemap and the
/// wheel (the treemap takes all but up), the search of the histograms
pub fn disk_usage_views_new_with(clicks: DiskUsageWheelHandlers, search: Option<DiskUsageSearchFn>) -> gtk4::Widget {
    let map = disk_usage_map_new(DiskUsageMapHandlers { selected: clicks.selected.clone(), open: clicks.open.clone(),
                                                        reveal: clicks.reveal.clone() });
    let wheel = disk_usage_wheel_new(clicks);
    let charts = disk_usage_charts_new(search);

    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    bx.add_css_class("du-views");
    let switcher = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    switcher.add_css_class("linked");
    switcher.add_css_class("du-switcher");
    switcher.set_halign(gtk4::Align::End);
    // TRANSLATORS: the views of the Disk Usage tab; v shows the next one
    let buttons = [view_button(&tr_text("Treemap"), &tr_text("Nested Rectangles (v: Next View)")),
                   view_button(&tr_text("Wheel"), &tr_text("Rings Around the Folder (v: Next View)")),
                   view_button(&tr_text("Histograms"), &tr_text("Files by Size and by Age (v: Next View)"))];
    for b in &buttons {
        switcher.append(b);
    }
    bx.append(&switcher);

    let stack = gtk4::Stack::new();
    stack.set_vexpand(true);
    stack.add_named(&map, Some(VIEW_NAMES[VIEW_MAP]));
    stack.add_named(&wheel, Some(VIEW_NAMES[VIEW_WHEEL]));
    stack.add_named(&charts, Some(VIEW_NAMES[VIEW_CHARTS]));
    bx.append(&stack);
    for (i, b) in buttons.iter().enumerate() {
        if i > 0 {
            b.set_group(Some(&buttons[0]));
        }
        let stack = stack.downgrade();
        b.connect_toggled(move |b| {
            if let (true, Some(stack)) = (b.is_active(), stack.upgrade()) {
                stack.set_visible_child_name(VIEW_NAMES[i]);
            }
        });
    }
    buttons[VIEW_MAP].set_active(true);
    set_rust_data(&bx, VIEWS_KEY, Rc::new(Views { buttons, map, wheel, charts }));
    bx.upcast()
}

/// Show node in every view (borrowed until the next call); NULL: their
/// notes that they come once the folder is read
///
/// # Safety
/// `node` is NULL or a node alive until the next call.
pub unsafe fn disk_usage_views_show(views: &gtk4::Widget, node: *mut DiskNode, searchable: bool) {
    let Some(v) = rust_data::<_, Views>(views, VIEWS_KEY) else { return };
    disk_usage_map_show(&v.map, node);
    disk_usage_wheel_show(&v.wheel, node);
    disk_usage_charts_show(&v.charts, node, searchable);
}

/// Outline the entry of the folder shown named name (None: none)
pub fn disk_usage_views_select(views: &gtk4::Widget, name: Option<&CStr>) {
    let Some(v) = rust_data::<_, Views>(views, VIEWS_KEY) else { return };
    disk_usage_map_select(&v.map, name);
    disk_usage_wheel_select(&v.wheel, name);
}

/// The next view (v), after the last the first
pub fn disk_usage_views_next(views: &gtk4::Widget) {
    let Some(v) = rust_data::<_, Views>(views, VIEWS_KEY) else { return };
    if let Some(i) = v.buttons.iter().position(|b| b.is_active()) {
        v.buttons[(i + 1) % VIEW_COUNT].set_active(true);
    }
}
