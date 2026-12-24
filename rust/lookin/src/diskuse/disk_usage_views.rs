//! The views of the Disk Usage tab under its breakdown
//! (diskuse/disk_usage_views.rs), one shown at a time: the treemap
//! (disk_usage_map.rs), the wheel (disk_usage_wheel.rs) and the histograms
//! (disk_usage_charts.rs), all of the folder shown, chosen by three linked
//! buttons above them or in turn with v.
#![forbid(unsafe_code)]

use super::disk_usage_charts::{disk_usage_charts_new, disk_usage_charts_show, DiskUsageSearchFn};
use super::disk_usage_map::{disk_usage_map_new, disk_usage_map_select, disk_usage_map_show, DiskUsageMapHandlers};
use super::disk_usage_wheel::{disk_usage_wheel_new, disk_usage_wheel_select, disk_usage_wheel_show,
                              DiskUsageWheelHandlers};
use crate::core::disk_scan::DiskFolder;
use crate::gettext::tr;
use crate::gtk_glue::{rust_data, set_rust_data};
use gtk4::prelude::*;
use std::ffi::CStr;
use std::rc::Rc;

const VIEWS_KEY: &str = "lookin-disk-usage-views";

const VIEW_MAP: usize = 0;
const VIEW_WHEEL: usize = 1;
const VIEW_CHARTS: usize = 2;
const VIEW_COUNT: usize = 3;

const VIEW_NAMES: [&str; VIEW_COUNT] = ["map", "wheel", "charts"];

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

/// The views: what the clicks of the treemap and the wheel ask (the treemap takes all but up), the search of the histograms
pub fn disk_usage_views_new(clicks: DiskUsageWheelHandlers, search: Option<DiskUsageSearchFn>) -> gtk4::Widget {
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

/// Show folder in every view; None: their notes that they come once the
/// folder is read
pub fn disk_usage_views_show(views: &gtk4::Widget, folder: Option<&DiskFolder>, searchable: bool) {
    let Some(v) = rust_data::<_, Views>(views, VIEWS_KEY) else { return };
    disk_usage_map_show(&v.map, folder);
    disk_usage_wheel_show(&v.wheel, folder);
    disk_usage_charts_show(&v.charts, folder, searchable);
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
