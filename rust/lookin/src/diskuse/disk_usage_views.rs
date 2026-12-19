//! The views of the Disk Usage tab under its breakdown
//! (diskuse/disk_usage_views.rs), one shown at a time: the treemap
//! (disk_usage_map.rs), the wheel (disk_usage_wheel.rs) and the histograms
//! (disk_usage_charts.rs), all of the folder shown, chosen by three linked
//! buttons above them or in turn with v.
//!
//! Written on the C API of GTK, as the C was.

use super::disk_usage_charts::{disk_usage_charts_new, disk_usage_charts_show, disk_usage_search_fn, DiskUsageSearch};
use gtk4::glib::translate::ToGlibPtr;
use super::disk_usage_map::{disk_usage_map_c_handlers, disk_usage_map_new, disk_usage_map_select, disk_usage_map_show};
use super::disk_usage_wheel::{disk_usage_wheel_c_handlers, disk_usage_wheel_new, disk_usage_wheel_select,
                              disk_usage_wheel_show};
use crate::core::disk_scan::DiskNode;
use crate::gettext::tr;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;

const VIEWS_KEY: &CStr = c"lookin-disk-usage-views";

const VIEW_MAP: usize = 0;
const VIEW_WHEEL: usize = 1;
const VIEW_CHARTS: usize = 2;
const VIEW_COUNT: usize = 3;

const VIEW_NAMES: [&CStr; VIEW_COUNT] = [c"map", c"wheel", c"charts"];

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
    stack: *mut Widget,
    buttons: [*mut Widget; VIEW_COUNT],
    map: Option<gtk4::Widget>,
    wheel: Option<gtk4::Widget>,
    charts: Option<gtk4::Widget>,
}

unsafe fn views_state(views: *mut Widget) -> *mut Views {
    if views.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data(views.cast(), VIEWS_KEY.as_ptr()) as *mut Views
    }
}

unsafe extern "C" fn on_toggled(button: *mut gtk::GtkToggleButton, data: *mut c_void) {
    let v = &*(data as *const Views);
    if gtk::gtk_toggle_button_get_active(button) == 0 {
        return;
    }
    for (i, &b) in v.buttons.iter().enumerate() {
        if b == button.cast() {
            gtk::gtk_stack_set_visible_child_name(v.stack.cast(), VIEW_NAMES[i].as_ptr());
        }
    }
}

type ToggledHandler = unsafe extern "C" fn(*mut gtk::GtkToggleButton, *mut c_void);

unsafe fn view_button(v: *mut Views, view: usize, label: &CStr, tooltip: &CStr) -> *mut Widget {
    let b = gtk::gtk_toggle_button_new_with_label(label.as_ptr());
    // Cut in a narrow panel rather than widen it
    let text = gtk::gtk_button_get_child(b.cast());
    if !text.is_null()
        && gobject::g_type_check_instance_is_a(text.cast(), gtk::gtk_label_get_type()) != 0
    {
        gtk::gtk_label_set_ellipsize(text.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    }
    gtk::gtk_widget_set_tooltip_text(b, tooltip.as_ptr());
    gtk::gtk_widget_set_focus_on_click(b, 0);
    if view > 0 {
        gtk::gtk_toggle_button_set_group(b.cast(), (*v).buttons[0].cast());
    }
    gobject::g_signal_connect_data(b.cast(), c"toggled".as_ptr(),
                                   Some(std::mem::transmute::<ToggledHandler, unsafe extern "C" fn()>(on_toggled)),
                                   v.cast(), None, 0);
    (*v).buttons[view] = b;
    b
}

unsafe extern "C" fn views_free(data: *mut c_void) {
    drop(Box::from_raw(data as *mut Views));
}

/// # Safety
/// `handlers` is NULL or valid; its functions take its data.
pub unsafe extern "C" fn disk_usage_views_new(handlers: *const DiskUsageViewsHandlers) -> *mut Widget {
    let v = Box::into_raw(Box::new(Views { stack: null_mut(), buttons: [null_mut(); VIEW_COUNT], map: None,
                                           wheel: None, charts: None }));
    let h = handlers.as_ref().copied().unwrap_or(DiskUsageViewsHandlers { selected: None, open: None, reveal: None,
                                                                          up: None, search: None, data: null_mut() });
    let map_handlers = disk_usage_map_c_handlers(h.selected, h.open, h.reveal, h.data);
    let wheel_handlers = disk_usage_wheel_c_handlers(h.selected, h.open, h.reveal, h.up, h.data);
    let map = disk_usage_map_new(map_handlers);
    let wheel = disk_usage_wheel_new(wheel_handlers);
    let charts = disk_usage_charts_new(disk_usage_search_fn(h.search, h.data));

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_add_css_class(bx, c"du-views".as_ptr());
    let switcher = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_add_css_class(switcher, c"linked".as_ptr());
    gtk::gtk_widget_add_css_class(switcher, c"du-switcher".as_ptr());
    gtk::gtk_widget_set_halign(switcher, gtk::GTK_ALIGN_END);
    // TRANSLATORS: the views of the Disk Usage tab; v shows the next one
    let (label, tip) = (tr("Treemap"), tr("Nested Rectangles (v: Next View)"));
    gtk::gtk_box_append(switcher.cast(), view_button(v, VIEW_MAP, &label, &tip));
    let (label, tip) = (tr("Wheel"), tr("Rings Around the Folder (v: Next View)"));
    gtk::gtk_box_append(switcher.cast(), view_button(v, VIEW_WHEEL, &label, &tip));
    let (label, tip) = (tr("Histograms"), tr("Files by Size and by Age (v: Next View)"));
    gtk::gtk_box_append(switcher.cast(), view_button(v, VIEW_CHARTS, &label, &tip));
    gtk::gtk_box_append(bx.cast(), switcher);

    let stack = gtk::gtk_stack_new();
    (*v).stack = stack;
    gtk::gtk_widget_set_vexpand(stack, 1);
    gtk::gtk_stack_add_named(stack.cast(), map.to_glib_none().0, VIEW_NAMES[VIEW_MAP].as_ptr());
    (*v).map = Some(map);
    gtk::gtk_stack_add_named(stack.cast(), wheel.to_glib_none().0, VIEW_NAMES[VIEW_WHEEL].as_ptr());
    (*v).wheel = Some(wheel);
    gtk::gtk_stack_add_named(stack.cast(), charts.to_glib_none().0, VIEW_NAMES[VIEW_CHARTS].as_ptr());
    (*v).charts = Some(charts);
    gtk::gtk_box_append(bx.cast(), stack);
    gtk::gtk_toggle_button_set_active((*v).buttons[VIEW_MAP].cast(), 1);
    gobject::g_object_set_data_full(bx.cast(), VIEWS_KEY.as_ptr(), v.cast(), Some(views_free));
    bx
}

/// Show node in every view (borrowed until the next call); NULL: their
/// notes that they come once the folder is read
///
/// # Safety
/// `views` is NULL or a widget, `node` NULL or a node alive until the next call.
pub unsafe extern "C" fn disk_usage_views_show(views: *mut Widget, node: *mut DiskNode, searchable: Gboolean) {
    let Some(v) = views_state(views).as_ref() else { return };
    if let Some(map) = &v.map {
        disk_usage_map_show(map, node);
    }
    if let Some(wheel) = &v.wheel {
        disk_usage_wheel_show(wheel, node);
    }
    if let Some(charts) = &v.charts {
        disk_usage_charts_show(charts, node, searchable != 0);
    }
}

/// Outline the entry of the folder shown named name (NULL: none)
///
/// # Safety
/// `views` is NULL or a widget, `name` NULL or a C string.
pub unsafe extern "C" fn disk_usage_views_select(views: *mut Widget, name: *const c_char) {
    let Some(v) = views_state(views).as_ref() else { return };
    if let Some(map) = &v.map {
        disk_usage_map_select(map, (!name.is_null()).then(|| CStr::from_ptr(name)));
    }
    if let Some(wheel) = &v.wheel {
        disk_usage_wheel_select(wheel, (!name.is_null()).then(|| CStr::from_ptr(name)));
    }
}

/// The next view (v), after the last the first
///
/// # Safety
/// `views` is NULL or a widget.
pub unsafe extern "C" fn disk_usage_views_next(views: *mut Widget) {
    let Some(v) = views_state(views).as_ref() else { return };
    for i in 0..VIEW_COUNT {
        if gtk::gtk_toggle_button_get_active(v.buttons[i].cast()) == 0 {
            continue;
        }
        gtk::gtk_toggle_button_set_active(v.buttons[(i + 1) % VIEW_COUNT].cast(), 1);
        return;
    }
}
