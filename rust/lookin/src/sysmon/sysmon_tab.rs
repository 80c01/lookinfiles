//! The System Monitor tab (src/sysmon/sysmon_tab.h): a dashboard of the
//! machine in a page of the preview notebook (after the Git tab and the
//! result pages), opened by a click on the CPU chart of the top bar, which
//! closes it when shown. Cards with a chart of the last two minutes,
//! updated every second: CPU (and each core), memory and swap, load
//! average, network, disk I/O; the mounted filesystems (every 5 seconds)
//! and the processes (sysmon_procs). Read only. The statistics are read in
//! a worker thread; the processes and filesystems only while the page is on
//! screen. Each workspace has its own tab.
//!
//! Written on the C API of GTK, as the C was.

use crate::capi::git_tab::git_tab_page;
use crate::capi::remote_path::remote_path_active;
use crate::core::app_events::{app_emit, app_layout_begin, APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::core::ssh_session::{ssh_exec_async, SshTarget};
use crate::core::sysstat::{sysstat_mem_used, sysstat_page_size, sysstat_sample_free, sysstat_sample_rates, SysMount,
                           SysSample, MOUNTS, PROCS};
use crate::core::sysstat_host::{sysstat_host_available, sysstat_host_has_load, sysstat_host_os, sysstat_host_sample};
use crate::core::sysstat_remote::{sysstat_remote_command, sysstat_remote_parse};
use crate::gettext::{ntr, tr_static};
use crate::sysmon::sysmon_procs::{sysmon_procs_counts, sysmon_procs_filtered, sysmon_procs_new,
                                  sysmon_procs_set_filter, sysmon_procs_set_page_size, sysmon_procs_update,
                                  sysmon_procs_view};
use crate::theme::icons::{icon_button_new, icon_label_new};
use crate::theme::palette::{palette_rgb, PAL_ACCENT_FG, PAL_BG_INPUT, PAL_DIFF_HUNK_FG, PAL_GIT_MODIFIED, PAL_LINK,
                            PAL_SUCCESS, PAL_SYN_CONTROL, PAL_WARNING};
use crate::theme::theme::theme_add_css;
use crate::widgets::focus_route::{focus_route_list_search, focus_route_return, focus_route_return_target};
use crate::widgets::panels::paned_use_thin_handle;
use crate::widgets::sparkline::{sparkline_add_series, sparkline_new, sparkline_push, sparkline_set_grid,
                                sparkline_set_max};
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const PAGE_KEY: &CStr = c"lookin-sysmon-tab";
const HISTORY: u32 = 120; // chart points: two minutes
const MOUNTS_EVERY: i64 = 5; // seconds between two readings of the filesystems
const WARN_PERCENT: f64 = 80.0;
const CRIT_PERCENT: f64 = 95.0;
// Widths in characters of the texts that change every second: fixed, so
// the cards and the columns do not move with what they show
const VALUE_CHARS: c_int = 14;
const DETAIL_CHARS: c_int = 30;
const MOUNT_SIZE_CHARS: c_int = 42;

/// A card of the dashboard: title and value, chart, details
#[derive(Clone, Copy)]
struct Card {
    value: *mut Widget,
    chart: *mut Widget,
    detail: *mut Widget,
}

const NO_CARD: Card = Card { value: null_mut(), chart: null_mut(), detail: null_mut() };

struct SysmonTab {
    app: *mut AppData,
    page: *mut Widget,  // the notebook page (app->sysmon_page)
    label: *mut Widget, // tab label (owned ref: kept while the page is detached)
    info: *mut Widget,  // header: uptime, CPUs, tasks
    cpu: Card,
    mem: Card,
    load: Card,
    net: Card,
    disk: Card,
    cores: *mut Widget, // drawing area: a bar per core
    core_values: Vec<f64>,
    swap_bar: *mut Widget,
    mounts: *mut Widget, // GtkGrid of the filesystems
    procs: *mut Widget,  // sysmon_procs
    procs_title: *mut Widget,
    procs_filter: *mut Widget, // search entry: filters the processes
    os: *mut c_char,           // system and version of this machine
    source: *mut c_char,       // the remote machine read (the workspace's), NULL: this one
    remote_host: *mut c_char,  // its host name and system, once read
    remote_os: *mut c_char,
    generation: c_uint, // bumped when the source changes: older readings are dropped
    net_rx: u32,
    net_tx: u32,
    disk_read: u32,
    disk_write: u32,
    load_peak: f64, // highest load shown

    prev: *mut SysSample, // last sample read
    cancel: *mut gio::GCancellable,
    busy: bool,      // a reading is running
    in_thread: bool, // that reading is local: its worker borrows prev
    timer: c_uint,
    mounts_at: i64, // time of the last filesystem reading, 0: never
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    // SAFETY: a C string
    unsafe {
        theme_add_css(c".sysmon { background-color: @bg_view; }.sysmon .sysmon-header { padding: 4px 10px; color: @fg; }.sysmon .sysmon-info { color: @fg_subtle; font-size: @size_small; }.sysmon .sysmon-card { background-color: @bg_block; border: 1px solid @border;  border-radius: 6px; padding: 8px 10px; }.sysmon .sysmon-card-title { color: @fg_muted; font-size: @size_small; font-weight: bold; }.sysmon .sysmon-card-value { color: @fg_strong; font-size: @size_title; }.sysmon .sysmon-detail { color: @fg_subtle; font-size: @size_small; }.sysmon .sysmon-section { color: @fg_strong; font-weight: bold; padding: 10px 12px 4px 12px; }.sysmon .sysmon-mount { color: @fg_text; }.sysmon .sysmon-num { font-feature-settings: \"tnum\"; }.sysmon flowbox, .sysmon flowboxchild { background: none; padding: 0; }.sysmon levelbar trough { background-color: @bg_input; border: none; border-radius: 3px;  min-height: 6px; padding: 0; }.sysmon levelbar block { min-height: 6px; border: none; border-radius: 3px; }.sysmon levelbar block.filled { background-color: @accent; }.sysmon levelbar block.empty { background-color: transparent; }.sysmon levelbar.sysmon-warn block.filled { background-color: @warning; }.sysmon levelbar.sysmon-crit block.filled { background-color: @error; }".as_ptr());
    }
}

unsafe fn tab_state(app: *mut AppData) -> *mut SysmonTab {
    if app.is_null() || (*app).sysmon_page.is_null() {
        return null_mut();
    }
    gobject::g_object_get_data((*app).sysmon_page.cast(), PAGE_KEY.as_ptr()).cast()
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

/// "12.3 MB/s"
unsafe fn format_rate(bytes_per_second: f64) -> *mut c_char {
    let size = glib::g_format_size((bytes_per_second + 0.5) as u64);
    let text = glib::g_strdup_printf(tr_static("%s/s"), size);
    glib::g_free(size.cast());
    text
}

unsafe fn format_uptime(seconds: f64) -> *mut c_char {
    let s = seconds as u64;
    let days = (s / 86400) as c_uint;
    let hours = (s % 86400 / 3600) as c_uint;
    let minutes = (s % 3600 / 60) as c_uint;
    if days == 0 {
        return glib::g_strdup_printf(c"%u:%02u".as_ptr(), hours, minutes);
    }
    let format = ntr("%u day", "%u days", days as u64);
    let d = glib::g_strdup_printf(format.as_ptr(), days);
    let text = glib::g_strdup_printf(c"%s %u:%02u".as_ptr(), d, hours, minutes);
    glib::g_free(d.cast());
    text
}

/// Colour of a level bar by how full it is
unsafe fn level_set(bar: *mut Widget, percent: f64) {
    gtk::gtk_level_bar_set_value(bar.cast(), (percent / 100.0).clamp(0.0, 1.0));
    gtk::gtk_widget_remove_css_class(bar, c"sysmon-warn".as_ptr());
    gtk::gtk_widget_remove_css_class(bar, c"sysmon-crit".as_ptr());
    if percent >= CRIT_PERCENT {
        gtk::gtk_widget_add_css_class(bar, c"sysmon-crit".as_ptr());
    } else if percent >= WARN_PERCENT {
        gtk::gtk_widget_add_css_class(bar, c"sysmon-warn".as_ptr());
    }
}

unsafe fn level_new() -> *mut Widget {
    let bar = gtk::gtk_level_bar_new_for_interval(0.0, 1.0);
    // No offsets: the colour comes from level_set()
    for name in [c"low", c"high", c"full"] {
        gtk::gtk_level_bar_remove_offset_value(bar.cast(), name.as_ptr());
    }
    gtk::gtk_widget_set_valign(bar, gtk::GTK_ALIGN_CENTER);
    bar
}

/// A label of a fixed natural width: the text is ellipsized beyond it when
/// the room is short
unsafe fn label_fix_width(label: *mut Widget, chars: c_int) {
    gtk::gtk_label_set_ellipsize(label.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_width_chars(label.cast(), chars);
    gtk::gtk_label_set_max_width_chars(label.cast(), chars);
}

unsafe fn small_label(css: &CStr) -> *mut Widget {
    let l = gtk::gtk_label_new(std::ptr::null());
    gtk::gtk_label_set_xalign(l.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(l.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_add_css_class(l, css.as_ptr());
    l
}

/// A card in flow: title and value on a row, the chart, then the details
unsafe fn card_new(c: &mut Card, flow: *mut Widget, title: *const c_char, role: usize, max: f64) -> *mut Widget {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 4);
    gtk::gtk_widget_add_css_class(bx, c"sysmon-card".as_ptr());
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    let t = small_label(c"sysmon-card-title");
    gtk::gtk_label_set_text(t.cast(), title);
    gtk::gtk_widget_set_hexpand(t, TRUE);
    gtk::gtk_box_append(row.cast(), t);
    c.value = gtk::gtk_label_new(c"–".as_ptr());
    label_fix_width(c.value, VALUE_CHARS);
    gtk::gtk_label_set_xalign(c.value.cast(), 1.0);
    gtk::gtk_widget_add_css_class(c.value, c"sysmon-card-value".as_ptr());
    gtk::gtk_widget_add_css_class(c.value, c"sysmon-num".as_ptr());
    gtk::gtk_box_append(row.cast(), c.value);
    gtk::gtk_box_append(bx.cast(), row);
    c.chart = sparkline_new(HISTORY);
    sparkline_add_series(c.chart, role as i32);
    sparkline_set_max(c.chart, max);
    sparkline_set_grid(c.chart, 1);
    gtk::gtk_widget_set_size_request(c.chart, 220, 64);
    gtk::gtk_box_append(bx.cast(), c.chart);
    // No wrapping: the lines of the details stay the same, so does the
    // height of the cards
    c.detail = small_label(c"sysmon-detail");
    label_fix_width(c.detail, DETAIL_CHARS);
    gtk::gtk_box_append(bx.cast(), c.detail);
    gtk::gtk_flow_box_append(flow.cast(), bx);
    bx
}

/// Sets text (freed) on label
unsafe fn set_label(label: *mut Widget, text: *mut c_char) {
    gtk::gtk_label_set_text(label.cast(), text);
    glib::g_free(text.cast());
}

/// The details of a card, also in the tooltip when they do not fit
unsafe fn set_detail(label: *mut Widget, text: *mut c_char) {
    gtk::gtk_widget_set_tooltip_text(label, text);
    set_label(label, text);
}

/// A bar per core, the height its use
unsafe extern "C" fn on_draw_cores(_area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, width: c_int,
                                   height: c_int, data: *mut c_void) {
    let st = &*(data as *const SysmonTab);
    let n = st.core_values.len();
    if n == 0 {
        return;
    }
    let gap = if n > 32 { 1.0 } else { 2.0 };
    let w = ((width as f64 - gap * (n - 1) as f64) / n as f64).max(1.0);
    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
    palette_rgb(PAL_BG_INPUT as c_int, &mut r, &mut g, &mut b);
    cairo::cairo_set_source_rgb(cr, r, g, b);
    for i in 0..n {
        cairo::cairo_rectangle(cr, (w + gap) * i as f64, 0.0, w, height as f64);
    }
    cairo::cairo_fill(cr);
    palette_rgb(PAL_ACCENT_FG as c_int, &mut r, &mut g, &mut b);
    cairo::cairo_set_source_rgb(cr, r, g, b);
    for (i, value) in st.core_values.iter().enumerate() {
        let v = value.clamp(0.0, 100.0) / 100.0;
        let h = height as f64 * v;
        cairo::cairo_rectangle(cr, (w + gap) * i as f64, height as f64 - h, w, h);
    }
    cairo::cairo_fill(cr);
}

/// "used / total (percent), free" of a filesystem
unsafe fn mount_size_text(m: &SysMount, percent: f64) -> *mut c_char {
    let used = glib::g_format_size(m.used);
    let total = glib::g_format_size(m.total);
    let avail = glib::g_format_size(m.avail);
    // used / total (percent), free
    let text = glib::g_strdup_printf(tr_static("%s / %s (%.0f%%), %s free"), used, total, percent, avail);
    for s in [used, total, avail] {
        glib::g_free(s.cast());
    }
    text
}

unsafe fn mount_device_text(m: &SysMount) -> *mut c_char {
    glib::g_strdup_printf(c"%s · %s".as_ptr(), m.device, m.fs_type)
}

unsafe fn mount_at<'a>(mounts: *mut glib::GPtrArray, i: c_uint) -> &'a SysMount {
    &*(*(*mounts).pdata.add(i as usize) as *const SysMount)
}

fn mount_percent(m: &SysMount) -> f64 {
    if m.total > 0 {
        100.0 * m.used as f64 / m.total as f64
    } else {
        0.0
    }
}

unsafe fn is_label(w: *mut Widget) -> bool {
    !w.is_null() && gobject::g_type_check_instance_is_a(w.cast(), gtk::gtk_label_get_type()) != FALSE
}

/// Does the grid show these filesystems, in this order?
unsafe fn mounts_shown(st: &SysmonTab, mounts: *mut glib::GPtrArray) -> bool {
    let grid: *mut gtk::GtkGrid = st.mounts.cast();
    let len = (*mounts).len;
    if len == 0 || !gtk::gtk_grid_get_child_at(grid, 0, len as c_int).is_null() {
        return false;
    }
    for i in 0..len {
        let m = mount_at(mounts, i);
        let dir = gtk::gtk_grid_get_child_at(grid, 0, i as c_int);
        let dev = gtk::gtk_grid_get_child_at(grid, 1, i as c_int);
        if !is_label(dir) || !is_label(dev) || gtk::gtk_grid_get_child_at(grid, 3, i as c_int).is_null() {
            return false;
        }
        if glib::g_strcmp0(gtk::gtk_label_get_text(dir.cast()), m.mount_point) != 0 {
            return false;
        }
        let device = mount_device_text(m);
        let same = glib::g_strcmp0(gtk::gtk_label_get_text(dev.cast()), device) == 0;
        glib::g_free(device.cast());
        if !same {
            return false;
        }
    }
    true
}

/// The filesystems: the same ones get their sizes updated in place, the
/// rows are built again only when the list changes
unsafe fn show_mounts(st: &SysmonTab, mounts: *mut glib::GPtrArray) {
    let grid: *mut gtk::GtkGrid = st.mounts.cast();
    let len = (*mounts).len;
    if mounts_shown(st, mounts) {
        for i in 0..len {
            let m = mount_at(mounts, i);
            let percent = mount_percent(m);
            level_set(gtk::gtk_grid_get_child_at(grid, 2, i as c_int), percent);
            let size = gtk::gtk_grid_get_child_at(grid, 3, i as c_int);
            let text = mount_size_text(m, percent);
            if glib::g_strcmp0(gtk::gtk_label_get_text(size.cast()), text) != 0 {
                gtk::gtk_label_set_text(size.cast(), text);
            }
            glib::g_free(text.cast());
        }
        return;
    }
    if len == 0 && !gtk::gtk_grid_get_child_at(grid, 0, 0).is_null() && gtk::gtk_grid_get_child_at(grid, 1, 0).is_null()
    {
        return; // "(empty)" already
    }
    loop {
        let child = gtk::gtk_widget_get_first_child(st.mounts);
        if child.is_null() {
            break;
        }
        gtk::gtk_grid_remove(grid, child);
    }
    for i in 0..len {
        let m = mount_at(mounts, i);
        let row = i as c_int;
        let percent = mount_percent(m);

        let dir = small_label(c"sysmon-mount");
        gtk::gtk_label_set_text(dir.cast(), m.mount_point);
        gtk::gtk_widget_set_tooltip_text(dir, m.mount_point);
        gtk::gtk_label_set_max_width_chars(dir.cast(), 28);
        gtk::gtk_grid_attach(grid, dir, 0, row, 1, 1);

        let dev = small_label(c"sysmon-detail");
        set_label(dev, mount_device_text(m));
        gtk::gtk_label_set_max_width_chars(dev.cast(), 30);
        gtk::gtk_grid_attach(grid, dev, 1, row, 1, 1);

        let bar = level_new();
        gtk::gtk_widget_set_hexpand(bar, TRUE);
        gtk::gtk_widget_set_size_request(bar, 80, -1);
        level_set(bar, percent);
        gtk::gtk_grid_attach(grid, bar, 2, row, 1, 1);

        let size = small_label(c"sysmon-detail");
        gtk::gtk_widget_add_css_class(size, c"sysmon-num".as_ptr());
        gtk::gtk_label_set_xalign(size.cast(), 1.0);
        label_fix_width(size, MOUNT_SIZE_CHARS);
        set_label(size, mount_size_text(m, percent));
        gtk::gtk_grid_attach(grid, size, 3, row, 1, 1);
    }
    if len == 0 {
        let none = small_label(c"sysmon-detail");
        gtk::gtk_label_set_text(none.cast(), tr_static("(empty)"));
        gtk::gtk_grid_attach(grid, none, 0, 0, 1, 1);
    }
}

/// Title of the process list: how many, and how many match the filter
unsafe fn show_procs_count(st: &SysmonTab) {
    let (mut shown, mut total): (c_uint, c_uint) = (0, 0);
    sysmon_procs_counts(st.procs, &mut shown, &mut total);
    if sysmon_procs_filtered(st.procs) != FALSE {
        // TRANSLATORS: processes matching the filter, of all the processes
        set_label(st.procs_title, glib::g_strdup_printf(tr_static("Processes (%u of %u)"), shown, total));
    } else {
        set_label(st.procs_title, glib::g_strdup_printf(tr_static("Processes (%u)"), total));
    }
}

unsafe fn garray_f64<'a>(a: *mut glib::GArray) -> &'a [f64] {
    if (*a).len == 0 {
        return &[];
    }
    std::slice::from_raw_parts((*a).data as *const f64, (*a).len as usize)
}

unsafe fn host_name<'a>(st: &'a SysmonTab) -> *const c_char {
    if st.source.is_null() {
        glib::g_get_host_name()
    } else if !st.remote_host.is_null() {
        st.remote_host
    } else {
        st.source
    }
}

/// A new sample (rates filled): every card, and what was read with it
unsafe fn show_sample(st: &mut SysmonTab, s: &SysSample) {
    let cpu_len = (*s.cpu).len;
    let ncpu: c_uint = if cpu_len > 1 { cpu_len - 1 } else { 1 };

    sparkline_push(st.cpu.chart, 0, s.cpu_percent);
    set_label(st.cpu.value, glib::g_strdup_printf(c"%.0f%%".as_ptr(), s.cpu_percent));
    st.core_values.clear();
    st.core_values.extend_from_slice(garray_f64(s.core_percent.cast()));
    gtk::gtk_widget_queue_draw(st.cores);
    let busiest = st.core_values.iter().fold(0.0f64, |m, v| if *v > m { *v } else { m });
    let format = ntr("%u core, busiest at %.0f%%", "%u cores, busiest at %.0f%%", ncpu as u64);
    set_detail(st.cpu.detail, glib::g_strdup_printf(format.as_ptr(), ncpu, busiest));

    let used = sysstat_mem_used(&s.mem);
    let mem_percent = if s.mem.total > 0 { 100.0 * used as f64 / s.mem.total as f64 } else { 0.0 };
    sparkline_push(st.mem.chart, 0, mem_percent);
    set_label(st.mem.value, glib::g_strdup_printf(c"%.0f%%".as_ptr(), mem_percent));
    let u = glib::g_format_size(used);
    let t = glib::g_format_size(s.mem.total);
    let c = glib::g_format_size(s.mem.cached.wrapping_add(s.mem.buffers));
    let swap_used = s.mem.swap_total.saturating_sub(s.mem.swap_free);
    let su = glib::g_format_size(swap_used);
    let stot = glib::g_format_size(s.mem.swap_total);
    // used of total, cache; swap used of total
    let detail = if s.mem.swap_total > 0 {
        glib::g_strdup_printf(tr_static("%s of %s used, %s cache\nSwap: %s of %s"), u, t, c, su, stot)
    } else {
        glib::g_strdup_printf(tr_static("%s of %s used, %s cache\nNo swap"), u, t, c)
    };
    set_detail(st.mem.detail, detail);
    let swap_percent = if s.mem.swap_total > 0 { 100.0 * swap_used as f64 / s.mem.swap_total as f64 } else { 0.0 };
    level_set(st.swap_bar, swap_percent);
    gtk::gtk_widget_set_visible(st.swap_bar, (s.mem.swap_total > 0) as Gboolean);
    for p in [u, t, c, su, stot] {
        glib::g_free(p.cast());
    }

    // Scale of the load: the number of CPUs, or more when the load goes over
    if !st.load.chart.is_null() {
        st.load_peak = st.load_peak.max(s.load[0]);
        sparkline_set_max(st.load.chart, (ncpu as f64).max(st.load_peak * 1.1));
        sparkline_push(st.load.chart, 0, s.load[0]);
        set_label(st.load.value, glib::g_strdup_printf(c"%.2f".as_ptr(), s.load[0]));
        set_detail(st.load.detail,
                   glib::g_strdup_printf(tr_static("1, 5, 15 minutes: %.2f  %.2f  %.2f\n%u running of %u tasks"),
                                         s.load[0], s.load[1], s.load[2], s.tasks_running, s.tasks_total));
    }

    sparkline_push(st.net.chart, st.net_rx, s.net_rx_rate);
    sparkline_push(st.net.chart, st.net_tx, s.net_tx_rate);
    let rx = format_rate(s.net_rx_rate);
    let tx = format_rate(s.net_tx_rate);
    set_label(st.net.value, glib::g_strdup_printf(c"↓ %s".as_ptr(), rx));
    set_detail(st.net.detail,
               glib::g_strdup_printf(tr_static("Received %s, sent %s (%u interfaces)"), rx, tx, (*s.net).len));
    glib::g_free(rx.cast());
    glib::g_free(tx.cast());

    sparkline_push(st.disk.chart, st.disk_read, s.disk_read_rate);
    sparkline_push(st.disk.chart, st.disk_write, s.disk_write_rate);
    set_label(st.disk.value, glib::g_strdup_printf(c"%.0f%%".as_ptr(), s.disk_busy));
    let rd = format_rate(s.disk_read_rate);
    let wr = format_rate(s.disk_write_rate);
    set_detail(st.disk.detail,
               glib::g_strdup_printf(tr_static("Read %s, written %s; busiest disk at %.0f%%"), rd, wr, s.disk_busy));
    glib::g_free(rd.cast());
    glib::g_free(wr.cast());

    let up = format_uptime(s.uptime);
    // host · system and version · uptime · CPUs
    let os = if st.source.is_null() {
        st.os.cast_const()
    } else if st.remote_os.is_null() {
        c"".as_ptr()
    } else {
        st.remote_os
    };
    set_label(st.info, glib::g_strdup_printf(tr_static("%s · %s · up %s · %u CPUs"), host_name(st), os, up, ncpu));
    glib::g_free(up.cast());

    if !s.mounts.is_null() {
        show_mounts(st, s.mounts.cast());
    }
    if !s.procs.is_null() {
        sysmon_procs_update(st.procs, s.procs.cast());
        show_procs_count(st);
    }
}

#[repr(C)]
struct ReadJob {
    prev: *mut SysSample, // borrowed: the tab keeps it until the reading is done
    flags: c_int,
    generation: c_uint,
}

/// A sample read (rates filled): show it, keep it for the next rates
unsafe fn take_sample(st: &mut SysmonTab, s: *mut SysSample) {
    if !st.prev.is_null() {
        show_sample(st, &*s);
    } else {
        set_label(st.procs_title, glib::g_strdup(tr_static("Processes")));
        if !(*s).mounts.is_null() {
            show_mounts(st, (*s).mounts.cast());
        }
    }
    if !(*s).mounts.is_null() {
        st.mounts_at = glib::g_get_monotonic_time();
    }
    sysstat_sample_free(st.prev);
    st.prev = s;
}

unsafe extern "C" fn sample_free(data: *mut c_void) {
    sysstat_sample_free(data.cast());
}

unsafe extern "C" fn read_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                 _cancel: *mut gio::GCancellable) {
    let job = &*(data as *const ReadJob);
    let s = sysstat_host_sample(job.flags);
    sysstat_sample_rates(s, job.prev);
    gio::g_task_return_pointer(task, s.cast(), Some(sample_free));
}

unsafe extern "C" fn on_read(source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let st = gobject::g_object_get_data(source, PAGE_KEY.as_ptr()) as *mut SysmonTab;
    let s = gio::g_task_propagate_pointer(res.cast(), null_mut()) as *mut SysSample;
    if st.is_null() || s.is_null() {
        sysstat_sample_free(s);
        return;
    }
    let st = &mut *st;
    st.busy = false;
    st.in_thread = false;
    let job = &*(gio::g_task_get_task_data(res.cast()) as *const ReadJob);
    if gio::g_cancellable_is_cancelled(st.cancel) != FALSE || job.generation != st.generation {
        sysstat_sample_free(s); // the tab now shows another machine
        return;
    }
    take_sample(st, s);
}

struct RemoteRead {
    st: *mut SysmonTab,
    cancel: *mut gio::GCancellable, // the tab's: once cancelled, st is gone
    flags: c_int,
    generation: c_uint,
}

unsafe extern "C" fn on_remote_read(status: c_int, out: *const c_char, err: *const c_char, error: *const c_void,
                                    data: *mut c_void) {
    let r = Box::from_raw(data as *mut RemoteRead);
    if gio::g_cancellable_is_cancelled(r.cancel) != FALSE {
        gobject::g_object_unref(r.cancel.cast());
        return;
    }
    let st = &mut *r.st;
    st.busy = false;
    if r.generation == st.generation {
        let mut host: *mut c_char = null_mut();
        let mut os: *mut c_char = null_mut();
        let mut page_size: u64 = 0;
        let s = if status == 0 {
            sysstat_remote_parse(out, r.flags, &mut host, &mut os, &mut page_size)
        } else {
            null_mut()
        };
        if !s.is_null() {
            glib::g_free(st.remote_host.cast());
            st.remote_host = host;
            glib::g_free(st.remote_os.cast());
            st.remote_os = os;
            sysmon_procs_set_page_size(st.procs, page_size);
            sysstat_sample_rates(s, st.prev);
            take_sample(st, s);
        } else {
            let error = error as *const glib::GError;
            let reason: *const c_char = if !err.is_null() && *err != 0 {
                err
            } else if !error.is_null() {
                (*error).message
            } else {
                tr_static("no Linux /proc there")
            };
            let why = glib::g_strchomp(glib::g_strchug(glib::g_strdup(reason)));
            set_label(st.info, glib::g_strdup_printf(tr_static("Cannot read the statistics of %s: %s"), st.source, why));
            glib::g_free(why.cast());
            glib::g_free(host.cast());
            glib::g_free(os.cast());
        }
    }
    gobject::g_object_unref(r.cancel.cast());
}

/// The machine to read changed (the workspace connected to another one, or
/// went back to this machine): start again from nothing
unsafe fn switch_source(st: &mut SysmonTab, machine: *mut c_char) {
    glib::g_free(st.source.cast());
    st.source = machine;
    glib::g_free(st.remote_host.cast());
    st.remote_host = null_mut();
    glib::g_free(st.remote_os.cast());
    st.remote_os = null_mut();
    st.generation = st.generation.wrapping_add(1);
    st.busy = false; // a reading still running is dropped when it ends
    sysstat_sample_free(st.prev);
    st.prev = null_mut();
    st.mounts_at = 0;
    st.load_peak = 0.0;
    let none = glib::g_ptr_array_new();
    sysmon_procs_update(st.procs, none);
    glib::g_ptr_array_unref(none);
    sysmon_procs_set_page_size(st.procs, sysstat_page_size());
    if !machine.is_null() {
        set_label(st.info, glib::g_strdup_printf(tr_static("Reading the statistics of %s…"), machine));
    } else {
        let text = if sysstat_host_available() != FALSE {
            c"".as_ptr()
        } else {
            tr_static("System statistics are only available on Linux and Windows")
        };
        set_label(st.info, glib::g_strdup(text));
    }
}

/// Every second: read the statistics in a worker (the processes and the
/// filesystems only while the page is on screen)
unsafe extern "C" fn on_tick(data: *mut c_void) -> Gboolean {
    let st = &mut *(data as *mut SysmonTab);
    if st.in_thread {
        return glib::G_SOURCE_CONTINUE; // switching now would free the prev it reads
    }
    let mut target = std::mem::MaybeUninit::<SshTarget>::zeroed();
    let mut remote = false;
    if !gtk::gtk_widget_get_parent(st.page).is_null() {
        // The machine of the workspace shown (the tab is in its notebook)
        let mut machine: *mut c_char = null_mut();
        remote = remote_path_active(st.app, target.as_mut_ptr(), &mut machine) != FALSE;
        if glib::g_strcmp0(machine, st.source) != 0 {
            switch_source(st, machine);
        } else {
            glib::g_free(machine.cast());
        }
    } else if !st.source.is_null() {
        return glib::G_SOURCE_CONTINUE; // in a hidden workspace: no remote reading
    }
    if st.busy || (!remote && sysstat_host_available() == FALSE) {
        return glib::G_SOURCE_CONTINUE;
    }
    let shown = gtk::gtk_widget_get_mapped(st.page) != FALSE;
    let mut flags: c_int = 0;
    if shown {
        flags |= PROCS;
        if st.mounts_at == 0 || glib::g_get_monotonic_time() - st.mounts_at >= MOUNTS_EVERY * 1_000_000 {
            flags |= MOUNTS;
        }
    }
    st.busy = true;
    if remote {
        // One shell command over the machine's master connection, never on
        // this thread: the reading is parsed when it comes back
        let r = Box::into_raw(Box::new(RemoteRead { st, cancel: gobject::g_object_ref(st.cancel.cast()).cast(),
                                                    flags, generation: st.generation }));
        let cmd = sysstat_remote_command(flags);
        ssh_exec_async(target.as_ptr(), cmd, std::ptr::null(), st.cancel.cast(), Some(on_remote_read), r.cast());
        glib::g_free(cmd.cast());
        return glib::G_SOURCE_CONTINUE;
    }
    let job = Box::into_raw(Box::new(ReadJob { prev: st.prev, flags, generation: st.generation }));
    st.in_thread = true;
    let task = gio::g_task_new(st.page.cast(), st.cancel, Some(on_read), null_mut());
    gio::g_task_set_task_data(task, job.cast(), Some(job_free));
    gio::g_task_run_in_thread(task, Some(read_thread));
    gobject::g_object_unref(task.cast());
    glib::G_SOURCE_CONTINUE
}

unsafe extern "C" fn job_free(data: *mut c_void) {
    drop(Box::from_raw(data as *mut ReadJob));
}

/// The page is shown again: read now rather than at the next tick
unsafe extern "C" fn on_map(_page: *mut Widget, data: *mut c_void) {
    (*(data as *mut SysmonTab)).mounts_at = 0;
    on_tick(data);
}

unsafe fn stop(st: &mut SysmonTab) {
    if st.timer != 0 {
        glib::g_source_remove(st.timer);
        st.timer = 0;
    }
    gio::g_cancellable_cancel(st.cancel);
}

unsafe extern "C" fn tab_free(data: *mut c_void) {
    let mut st = Box::from_raw(data as *mut SysmonTab);
    stop(&mut st);
    gobject::g_object_unref(st.cancel.cast());
    sysstat_sample_free(st.prev);
    for s in [st.os, st.source, st.remote_host, st.remote_os] {
        glib::g_free(s.cast());
    }
    if !st.label.is_null() {
        gobject::g_object_unref(st.label.cast());
    }
}

unsafe fn close_page(app: *mut AppData) {
    if (*app).sysmon_page.is_null() || (*app).notebook.is_null() {
        return;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let closed = (*app).sysmon_page;
    let st = tab_state(app);
    if !st.is_null() {
        stop(&mut *st);
    }
    let focus_back = focus_route_return_target(app, closed);
    gobject::g_object_ref(closed.cast());
    let num = gtk::gtk_notebook_page_num(nb, closed);
    (*app).sysmon_page = null_mut();
    if num >= 0 {
        gtk::gtk_notebook_remove_page(nb, num);
    }
    focus_route_return(app, focus_back, closed);
    gobject::g_object_unref(closed.cast()); // frees the state, once a reading still running is done
    app_emit(app, APP_EVENT_CHROME_CHANGED); // the top bar chart
}

unsafe extern "C" fn on_close_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    close_page((*(data as *mut SysmonTab)).app);
}

unsafe extern "C" fn on_label_middle_click(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: f64, _y: f64,
                                           data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    close_page((*(data as *mut SysmonTab)).app);
}

/// Put the page in the notebook: after the Git tab and the result pages
unsafe fn insert_page(app: *mut AppData, st: &SysmonTab) {
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let git_page = git_tab_page(app);
    let mut after = if git_page.is_null() { 0 } else { gtk::gtk_notebook_page_num(nb, git_page) };
    for page in [(*app).refs_page, (*app).search_page, (*app).help_page] {
        if !page.is_null() {
            after = after.max(gtk::gtk_notebook_page_num(nb, page));
        }
    }
    gtk::gtk_notebook_insert_page(nb, st.page, st.label, after + 1);
    (*app).sysmon_page = st.page;
    app_emit(app, APP_EVENT_CHROME_CHANGED);
}

/// Take the page out of the notebook with its tab: an owned ref, or NULL
unsafe fn detach_page(app: *mut AppData) -> *mut Widget {
    let page = (*app).sysmon_page;
    if page.is_null() || (*app).notebook.is_null() {
        return null_mut();
    }
    let root = gtk::gtk_widget_get_root(page);
    let focus = if root.is_null() { null_mut() } else { gtk::gtk_root_get_focus(root) };
    if !focus.is_null() && gtk::gtk_widget_is_ancestor(focus, page) != FALSE {
        gtk::gtk_root_set_focus(root, null_mut());
    }
    gobject::g_object_ref(page.cast());
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let n = gtk::gtk_notebook_page_num(nb, page);
    (*app).sysmon_page = null_mut();
    if n >= 0 {
        gtk::gtk_notebook_remove_page(nb, n);
    }
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    page
}

unsafe fn section_title(text: *const c_char) -> *mut Widget {
    let l = small_label(c"sysmon-section");
    gtk::gtk_label_set_text(l.cast(), text);
    l
}

unsafe extern "C" fn on_filter_changed(entry: *mut gtk::GtkSearchEntry, data: *mut c_void) {
    let st = &*(data as *const SysmonTab);
    sysmon_procs_set_filter(st.procs, gtk::gtk_editable_get_text(entry.cast()));
    if !st.prev.is_null() {
        show_procs_count(st);
    }
}

type ButtonHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type ClickHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);
type SearchHandler = unsafe extern "C" fn(*mut gtk::GtkSearchEntry, *mut c_void);
type MapHandler = unsafe extern "C" fn(*mut Widget, *mut c_void);

unsafe fn ensure_page(app: *mut AppData) -> *mut SysmonTab {
    let st = tab_state(app);
    if !st.is_null() || (*app).notebook.is_null() {
        return st;
    }
    ensure_css();
    let st = Box::into_raw(Box::new(SysmonTab {
        app,
        page: null_mut(),
        label: null_mut(),
        info: null_mut(),
        cpu: NO_CARD,
        mem: NO_CARD,
        load: NO_CARD,
        net: NO_CARD,
        disk: NO_CARD,
        cores: null_mut(),
        core_values: Vec::new(),
        swap_bar: null_mut(),
        mounts: null_mut(),
        procs: null_mut(),
        procs_title: null_mut(),
        procs_filter: null_mut(),
        os: sysstat_host_os(),
        source: null_mut(),
        remote_host: null_mut(),
        remote_os: null_mut(),
        generation: 0,
        net_rx: 0,
        net_tx: 0,
        disk_read: 0,
        disk_write: 0,
        load_peak: 0.0,
        prev: null_mut(),
        cancel: gio::g_cancellable_new(),
        busy: false,
        in_thread: false,
        timer: 0,
        mounts_at: 0,
    }));
    let s = &mut *st;
    let data: *mut c_void = st.cast();

    let page = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_add_css_class(page, c"sysmon".as_ptr());
    gtk::gtk_widget_set_hexpand(page, TRUE);
    gtk::gtk_widget_set_vexpand(page, TRUE);
    s.page = page;

    // Header: title, machine, close button
    let bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    gtk::gtk_widget_add_css_class(bar, c"sysmon-header".as_ptr());
    gtk::gtk_box_append(bar.cast(), icon_label_new(c"utilities-system-monitor".as_ptr(), tr_static("System Monitor")));
    s.info = small_label(c"sysmon-info");
    gtk::gtk_widget_set_hexpand(s.info, TRUE);
    gtk::gtk_box_append(bar.cast(), s.info);
    let close = icon_button_new(c"window-close".as_ptr(), tr_static("Close System Monitor"));
    connect(close.cast(), c"clicked", std::mem::transmute::<ButtonHandler, unsafe extern "C" fn()>(on_close_clicked),
            data);
    gtk::gtk_box_append(bar.cast(), close);
    gtk::gtk_box_append(page.cast(), bar);

    // Top: the cards and the filesystems
    let flow = gtk::gtk_flow_box_new();
    gtk::gtk_flow_box_set_selection_mode(flow.cast(), gtk::GTK_SELECTION_NONE);
    gtk::gtk_flow_box_set_homogeneous(flow.cast(), TRUE);
    gtk::gtk_flow_box_set_min_children_per_line(flow.cast(), 1);
    gtk::gtk_flow_box_set_max_children_per_line(flow.cast(), 5);
    gtk::gtk_flow_box_set_row_spacing(flow.cast(), 8);
    gtk::gtk_flow_box_set_column_spacing(flow.cast(), 8);
    gtk::gtk_widget_set_margin_start(flow, 10);
    gtk::gtk_widget_set_margin_end(flow, 10);
    gtk::gtk_widget_set_margin_top(flow, 6);
    gtk::gtk_widget_set_focusable(flow, FALSE);

    let cpu = card_new(&mut s.cpu, flow, tr_static("CPU"), PAL_ACCENT_FG, 100.0);
    s.cores = gtk::gtk_drawing_area_new();
    gtk::gtk_widget_set_size_request(s.cores, -1, 18);
    gtk::gtk_drawing_area_set_draw_func(s.cores.cast(), Some(on_draw_cores), data, None);
    gtk::gtk_box_insert_child_after(cpu.cast(), s.cores, s.cpu.chart);
    let mem = card_new(&mut s.mem, flow, tr_static("Memory"), PAL_SYN_CONTROL, 100.0);
    s.swap_bar = level_new();
    gtk::gtk_widget_set_tooltip_text(s.swap_bar, tr_static("Swap in use"));
    gtk::gtk_box_append(mem.cast(), s.swap_bar);
    if sysstat_host_has_load() != FALSE {
        card_new(&mut s.load, flow, tr_static("Load Average"), PAL_WARNING, 0.0);
    }
    card_new(&mut s.net, flow, tr_static("Network"), PAL_SUCCESS, 0.0);
    s.net_rx = 0;
    s.net_tx = sparkline_add_series(s.net.chart, PAL_LINK as i32);
    gtk::gtk_widget_set_tooltip_text(s.net.chart, tr_static("Received and sent per second"));
    card_new(&mut s.disk, flow, tr_static("Disk I/O"), PAL_DIFF_HUNK_FG, 0.0);
    s.disk_read = 0;
    s.disk_write = sparkline_add_series(s.disk.chart, PAL_GIT_MODIFIED as i32);
    gtk::gtk_widget_set_tooltip_text(s.disk.chart, tr_static("Read and written per second"));

    s.mounts = gtk::gtk_grid_new();
    gtk::gtk_grid_set_row_spacing(s.mounts.cast(), 4);
    gtk::gtk_grid_set_column_spacing(s.mounts.cast(), 12);
    gtk::gtk_widget_set_margin_start(s.mounts, 12);
    gtk::gtk_widget_set_margin_end(s.mounts, 12);
    gtk::gtk_widget_set_margin_bottom(s.mounts, 10);

    let top = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_box_append(top.cast(), flow);
    gtk::gtk_box_append(top.cast(), section_title(tr_static("Filesystems")));
    gtk::gtk_box_append(top.cast(), s.mounts);
    let top_scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(top_scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_child(top_scroll.cast(), top);
    gtk::gtk_widget_set_vexpand(top_scroll, TRUE);

    // Bottom: the processes
    let bottom = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    let procs_head = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    s.procs_title = section_title(tr_static("Processes"));
    gtk::gtk_widget_set_hexpand(s.procs_title, TRUE);
    gtk::gtk_box_append(procs_head.cast(), s.procs_title);
    s.procs = sysmon_procs_new(app);
    s.procs_filter = gtk::gtk_search_entry_new();
    let filter = s.procs_filter;
    gtk::gtk_search_entry_set_search_delay(filter.cast(), 150);
    gtk::gtk_search_entry_set_placeholder_text(filter.cast(), tr_static("Filter the processes"));
    gtk::gtk_widget_set_tooltip_text(filter, tr_static("Only the processes whose name, user or PID hold every word, and whose values meet every condition: cpu>10, mem>100M (no unit: MB), threads>=50; also < and <="));
    gtk::gtk_editable_set_width_chars(filter.cast(), 24);
    gtk::gtk_widget_set_valign(filter, gtk::GTK_ALIGN_END);
    gtk::gtk_widget_set_margin_top(filter, 6);
    gtk::gtk_widget_set_margin_end(filter, 12);
    gtk::gtk_widget_set_margin_bottom(filter, 4);
    connect(filter.cast(), c"search-changed",
            std::mem::transmute::<SearchHandler, unsafe extern "C" fn()>(on_filter_changed), data);
    focus_route_list_search(app, sysmon_procs_view(s.procs), filter);
    gtk::gtk_box_append(procs_head.cast(), filter);
    gtk::gtk_box_append(bottom.cast(), procs_head);
    gtk::gtk_box_append(bottom.cast(), s.procs);

    let paned = gtk::gtk_paned_new(gtk::GTK_ORIENTATION_VERTICAL);
    paned_use_thin_handle(paned);
    gtk::gtk_widget_set_vexpand(paned, TRUE);
    gtk::gtk_paned_set_start_child(paned.cast(), top_scroll);
    gtk::gtk_paned_set_resize_start_child(paned.cast(), TRUE);
    gtk::gtk_paned_set_shrink_start_child(paned.cast(), FALSE);
    gtk::gtk_paned_set_end_child(paned.cast(), bottom);
    gtk::gtk_paned_set_resize_end_child(paned.cast(), TRUE);
    gtk::gtk_paned_set_shrink_end_child(paned.cast(), FALSE);
    gtk::gtk_paned_set_position(paned.cast(), 330);
    gtk::gtk_box_append(page.cast(), paned);

    if sysstat_host_available() == FALSE {
        gtk::gtk_label_set_text(s.info.cast(), tr_static("System statistics are only available on Linux and Windows"));
    }

    gobject::g_object_set_data_full(page.cast(), PAGE_KEY.as_ptr(), data, Some(tab_free));
    connect(page.cast(), c"map", std::mem::transmute::<MapHandler, unsafe extern "C" fn()>(on_map), data);

    s.label = gobject::g_object_ref(icon_label_new(c"utilities-system-monitor".as_ptr(), tr_static("System Monitor"))
                                        .cast())
              .cast();
    let mclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(mclick.cast(), 2); // GDK_BUTTON_MIDDLE
    connect(mclick.cast(), c"released",
            std::mem::transmute::<ClickHandler, unsafe extern "C" fn()>(on_label_middle_click), data);
    gtk::gtk_widget_add_controller(s.label, mclick.cast());

    s.timer = glib::g_timeout_add_seconds(1, Some(on_tick), data); // a remote machine may be read anyway
    insert_page(app, s);
    st
}

/// Open the tab when needed and show it; the focus goes into it
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn sysmon_tab_show(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let st = ensure_page(app);
    if st.is_null() {
        return;
    }
    // The preview panel holds the tab: show it when hidden
    let viewer = (*app).viewer_box;
    if !viewer.is_null() && gtk::gtk_widget_get_visible(viewer) == FALSE {
        app_layout_begin(app);
        gtk::gtk_widget_set_visible(viewer, TRUE);
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    gtk::gtk_notebook_set_current_page(nb, gtk::gtk_notebook_page_num(nb, (*st).page));
    gtk::gtk_widget_grab_focus(sysmon_procs_view((*st).procs));
}

/// TRUE when the tab is open in the shown workspace
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn sysmon_tab_is_open(app: *mut AppData) -> Gboolean {
    (!tab_state(app).is_null()) as Gboolean
}

/// Close the tab if it is the current page of the preview notebook (Ctrl+W,
/// the top bar chart). Returns TRUE if it was closed.
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn sysmon_tab_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() || (*app).sysmon_page.is_null() || (*app).notebook.is_null() {
        return FALSE;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    if gtk::gtk_notebook_get_current_page(nb) != gtk::gtk_notebook_page_num(nb, (*app).sysmon_page) {
        return FALSE;
    }
    if gtk::gtk_widget_get_mapped((*app).sysmon_page) == FALSE {
        return FALSE;
    }
    close_page(app);
    TRUE
}

/// Workspace switch: the tab of the workspace left is put aside
///
/// # Safety
/// `app` and `ws` are NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn sysmon_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let page = detach_page(app);
    if page.is_null() {
        return;
    }
    if !(*ws).sysmon_page.is_null() {
        gobject::g_object_unref((*ws).sysmon_page.cast());
    }
    (*ws).sysmon_page = page;
}

/// Workspace switch: the tab of the workspace shown comes back
///
/// # Safety
/// `app` and `ws` are NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn sysmon_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).sysmon_page.is_null() {
        return;
    }
    let page = (*ws).sysmon_page;
    (*ws).sysmon_page = null_mut();
    let st = gobject::g_object_get_data(page.cast(), PAGE_KEY.as_ptr()) as *mut SysmonTab;
    if !st.is_null() && !(*app).notebook.is_null() && (*app).sysmon_page.is_null() {
        insert_page(app, &*st);
    }
    gobject::g_object_unref(page.cast());
}

/// A workspace is removed: its tab goes
///
/// # Safety
/// `app` and `ws` are NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn sysmon_tab_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let a = &mut *app;
    if a.current_ws >= 0 && a.current_ws < a.num_workspaces
       && std::ptr::eq(ws, &a.workspaces[a.current_ws as usize])
    {
        let page = detach_page(app);
        if !page.is_null() {
            let st = gobject::g_object_get_data(page.cast(), PAGE_KEY.as_ptr()) as *mut SysmonTab;
            if !st.is_null() {
                stop(&mut *st);
            }
            gobject::g_object_unref(page.cast());
        }
    }
    if !(*ws).sysmon_page.is_null() {
        let st = gobject::g_object_get_data((*ws).sysmon_page.cast(), PAGE_KEY.as_ptr()) as *mut SysmonTab;
        if !st.is_null() {
            stop(&mut *st);
        }
        gobject::g_object_unref((*ws).sysmon_page.cast());
        (*ws).sysmon_page = null_mut();
    }
}
