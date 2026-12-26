//! The System Monitor tab (sysmon/sysmon_tab.rs): a dashboard of the
//! machine in a page of the preview notebook (after the Git tab and the
//! result pages), opened by a click on the CPU chart of the top bar, which
//! closes it when shown. Cards with a chart of the last two minutes,
//! updated every second: CPU (and each core), memory and swap, load
//! average, network, disk I/O; the mounted filesystems (every 5 seconds)
//! and the processes (sysmon_procs). Read only. The statistics are read in
//! a worker thread; the processes and filesystems only while the page is on
//! screen. Each workspace has its own tab.
//!
//! Written with gtk4-rs: the state of a tab (Tab) is held by its page; the
//! signal handlers, the timer and the readings hold it weakly.

#![forbid(unsafe_code)]

use crate::core::app_events::AppEvent;
use crate::core::app_events::{app_emit, app_layout_begin};
use crate::core::app_types::{App, VirtualLayout};
use crate::core::remote_path;
use crate::core::ssh_session::SshReply;
use crate::core::sysstat::{sysstat_page_size, SysMount, SysParts, SysSample};
use crate::core::sysstat_host::{sysstat_host_available, sysstat_host_has_load, sysstat_host_os, sysstat_host_sample};
use crate::core::sysstat_remote::{sysstat_remote_command, sysstat_remote_parse};
use crate::gettext::{ntr, tr_static};
use crate::git::git_tab::git_tab_page;
use crate::glib::{format_size, printf, Arg};
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::sysmon::sysmon_procs::{
    sysmon_procs_counts, sysmon_procs_filtered, sysmon_procs_new, sysmon_procs_set_filter, sysmon_procs_set_page_size,
    sysmon_procs_update, sysmon_procs_view,
};
use crate::theme::icons::{icon_button, icon_label};
use crate::theme::palette::{
    palette_rgb, PAL_ACCENT_FG, PAL_BG_INPUT, PAL_DIFF_HUNK_FG, PAL_GIT_MODIFIED, PAL_LINK, PAL_SUCCESS,
    PAL_SYN_CONTROL, PAL_WARNING,
};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::focus_route;
use crate::widgets::panels::use_thin_handle;
use crate::widgets::sparkline;
use gtk4 as gtk;
use gtk4::gio;
use gtk4::glib::{self};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

const PAGE_KEY: &str = "lookin-sysmon-tab";
const HISTORY: u32 = 120; // chart points: two minutes
const MOUNTS_EVERY: i64 = 5; // seconds between two readings of the filesystems
const WARN_PERCENT: f64 = 80.0;
const CRIT_PERCENT: f64 = 95.0;
// Widths in characters of the texts that change every second: fixed, so
// the cards and the columns do not move with what they show
const VALUE_CHARS: i32 = 14;
const DETAIL_CHARS: i32 = 30;
const MOUNT_SIZE_CHARS: i32 = 42;

/// A card of the dashboard: title and value, chart, details
struct Card {
    bx: gtk::Box,
    value: gtk::Label,
    chart: gtk::DrawingArea,
    detail: gtk::Label,
}

/// What changes in a tab
#[derive(Default)]
struct State {
    core_values: Vec<f64>,
    source: Option<Vec<u8>>,      // the remote machine read (the workspace's), None: this one
    remote_host: Option<Vec<u8>>, // its host name and system, once read
    remote_os: Option<Vec<u8>>,
    generation: u32,              // bumped when the source changes: older readings are dropped
    load_peak: f64,               // highest load shown
    prev: Option<Arc<SysSample>>, // last sample read
    busy: bool,                   // a reading is running
    in_thread: bool,              // that reading is local: its worker reads prev
    timer: Option<glib::SourceId>,
    mounts_at: i64, // time of the last filesystem reading, 0: never
}

struct Tab {
    app: App,
    page: glib::WeakRef<gtk::Box>, // the notebook page (app.pages.sysmon), which holds the tab
    label: gtk::Widget,            // tab label (kept while the page is detached)
    info: gtk::Label,              // header: uptime, CPUs, tasks
    cpu: Card,
    mem: Card,
    load: Option<Card>,
    net: Card,
    disk: Card,
    cores: gtk::DrawingArea, // a bar per core
    swap_bar: gtk::LevelBar,
    mounts: gtk::Grid,  // the filesystems
    procs: gtk::Widget, // sysmon_procs
    procs_title: gtk::Label,
    os: Vec<u8>, // system and version of this machine
    net_rx: u32,
    net_tx: u32,
    disk_read: u32,
    disk_write: u32,
    cancel: gio::Cancellable,
    state: RefCell<State>,
}

impl Drop for Tab {
    fn drop(&mut self) {
        self.stop();
    }
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css_str(".sysmon { background-color: @bg_view; }.sysmon .sysmon-header { padding: 4px 10px; color: @fg; }.sysmon .sysmon-info { color: @fg_subtle; font-size: @size_small; }.sysmon .sysmon-card { background-color: @bg_block; border: 1px solid @border;  border-radius: 6px; padding: 8px 10px; }.sysmon .sysmon-card-title { color: @fg_muted; font-size: @size_small; font-weight: bold; }.sysmon .sysmon-card-value { color: @fg_strong; font-size: @size_title; }.sysmon .sysmon-detail { color: @fg_subtle; font-size: @size_small; }.sysmon .sysmon-section { color: @fg_strong; font-weight: bold; padding: 10px 12px 4px 12px; }.sysmon .sysmon-mount { color: @fg_text; }.sysmon .sysmon-num { font-feature-settings: \"tnum\"; }.sysmon flowbox, .sysmon flowboxchild { background: none; padding: 0; }.sysmon levelbar trough { background-color: @bg_input; border: none; border-radius: 3px;  min-height: 6px; padding: 0; }.sysmon levelbar block { min-height: 6px; border: none; border-radius: 3px; }.sysmon levelbar block.filled { background-color: @accent; }.sysmon levelbar block.empty { background-color: transparent; }.sysmon levelbar.sysmon-warn block.filled { background-color: @warning; }.sysmon levelbar.sysmon-crit block.filled { background-color: @error; }");
}

/// app.pages.sysmon = page (no reference: the notebook holds it)
fn set_sysmon_page(app: App, page: Option<&gtk::Widget>) {
    app.pages.sysmon.set(page);
}

fn tab_of(page: &impl IsA<glib::Object>) -> Option<Rc<Tab>> {
    rust_data::<_, Tab>(page, PAGE_KEY)
}

fn tab_state(app: App) -> Option<Rc<Tab>> {
    app.pages.sysmon.get().and_then(|p| tab_of(&p))
}

/// "12.3 MB/s"
fn format_rate(bytes_per_second: f64) -> Vec<u8> {
    printf(tr_static("%s/s"), &[Arg::S(&format_size((bytes_per_second + 0.5) as u64))])
}

fn format_uptime(seconds: f64) -> Vec<u8> {
    let s = seconds as u64;
    let days = (s / 86400) as u32;
    let hours = (s % 86400 / 3600) as u32;
    let minutes = (s % 3600 / 60) as u32;
    if days == 0 {
        return printf("%u:%02u", &[Arg::U(hours), Arg::U(minutes)]);
    }
    let format = ntr("%u day", "%u days", days as u64);
    let d = printf(&format, &[Arg::U(days)]);
    printf("%s %u:%02u", &[Arg::S(&d), Arg::U(hours), Arg::U(minutes)])
}

/// printf() of a translated format of five strings
fn printf_5s(format: &str, a: [&[u8]; 5]) -> Vec<u8> {
    printf(format, &a.map(Arg::S))
}

/// printf() of a translated format of three doubles and two
/// unsigned numbers
fn printf_3f2u(format: &str, f: [f64; 3], u: [u32; 2]) -> Vec<u8> {
    printf(format, &[Arg::F(f[0]), Arg::F(f[1]), Arg::F(f[2]), Arg::U(u[0]), Arg::U(u[1])])
}

/// Colour of a level bar by how full it is
fn level_set(bar: &gtk::LevelBar, percent: f64) {
    bar.set_value((percent / 100.0).clamp(0.0, 1.0));
    bar.remove_css_class("sysmon-warn");
    bar.remove_css_class("sysmon-crit");
    if percent >= CRIT_PERCENT {
        bar.add_css_class("sysmon-crit");
    } else if percent >= WARN_PERCENT {
        bar.add_css_class("sysmon-warn");
    }
}

fn level_new() -> gtk::LevelBar {
    let bar = gtk::LevelBar::for_interval(0.0, 1.0);
    // No offsets: the colour comes from level_set()
    for name in ["low", "high", "full"] {
        bar.remove_offset_value(Some(name));
    }
    bar.set_valign(gtk::Align::Center);
    bar
}

/// A label of a fixed natural width: the text is ellipsized beyond it when
/// the room is short
fn label_fix_width(label: &gtk::Label, chars: i32) {
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_width_chars(chars);
    label.set_max_width_chars(chars);
}

fn small_label(css: &str) -> gtk::Label {
    let l = gtk::Label::new(None);
    l.set_xalign(0.0);
    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
    l.add_css_class(css);
    l
}

/// A card in flow: title and value on a row, the chart, then the details
fn card_new(flow: &gtk::FlowBox, title: &str, role: usize, max: f64) -> Card {
    let bx = gtk::Box::new(gtk::Orientation::Vertical, 4);
    bx.add_css_class("sysmon-card");
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let t = small_label("sysmon-card-title");
    t.set_text(title);
    t.set_hexpand(true);
    row.append(&t);
    let value = gtk::Label::new(Some("–"));
    label_fix_width(&value, VALUE_CHARS);
    value.set_xalign(1.0);
    value.add_css_class("sysmon-card-value");
    value.add_css_class("sysmon-num");
    row.append(&value);
    bx.append(&row);
    let chart = sparkline::new(HISTORY);
    sparkline::add_series(&chart, role as i32);
    sparkline::set_max(&chart, max);
    sparkline::set_grid(&chart, true);
    chart.set_size_request(220, 64);
    bx.append(&chart);
    // No wrapping: the lines of the details stay the same, so does the
    // height of the cards
    let detail = small_label("sysmon-detail");
    label_fix_width(&detail, DETAIL_CHARS);
    bx.append(&detail);
    flow.append(&bx);
    Card { bx, value, chart, detail }
}

fn set_label(label: &gtk::Label, t: &[u8]) {
    label.set_text(&String::from_utf8_lossy(t));
}

/// The details of a card, also in the tooltip when they do not fit
fn set_detail(label: &gtk::Label, t: &[u8]) {
    let t = String::from_utf8_lossy(t);
    label.set_tooltip_text(Some(&t));
    label.set_text(&t);
}

/// A bar per core, the height its use
fn draw_cores(values: &[f64], cr: &gtk::cairo::Context, width: i32, height: i32) {
    let n = values.len();
    if n == 0 {
        return;
    }
    let gap = if n > 32 { 1.0 } else { 2.0 };
    let w = ((width as f64 - gap * (n - 1) as f64) / n as f64).max(1.0);
    let (mut r, mut g, mut b) = palette_rgb(PAL_BG_INPUT as i32);
    cr.set_source_rgb(r, g, b);
    for i in 0..n {
        cr.rectangle((w + gap) * i as f64, 0.0, w, height as f64);
    }
    let _ = cr.fill();
    (r, g, b) = palette_rgb(PAL_ACCENT_FG as i32);
    cr.set_source_rgb(r, g, b);
    for (i, value) in values.iter().enumerate() {
        let v = value.clamp(0.0, 100.0) / 100.0;
        let h = height as f64 * v;
        cr.rectangle((w + gap) * i as f64, height as f64 - h, w, h);
    }
    let _ = cr.fill();
}

/// "used / total (percent), free" of a filesystem
fn mount_size_text(m: &SysMount, percent: f64) -> Vec<u8> {
    // used / total (percent), free
    printf(
        tr_static("%s / %s (%.0f%%), %s free"),
        &[Arg::S(&format_size(m.used)), Arg::S(&format_size(m.total)), Arg::F(percent), Arg::S(&format_size(m.avail))],
    )
}

fn mount_device_text(m: &SysMount) -> Vec<u8> {
    printf("%s · %s", &[Arg::S(m.device.as_bytes()), Arg::S(m.fs_type.as_bytes())])
}

fn mount_percent(m: &SysMount) -> f64 {
    if m.total > 0 {
        100.0 * m.used as f64 / m.total as f64
    } else {
        0.0
    }
}

fn label_at(grid: &gtk::Grid, column: i32, row: i32) -> Option<gtk::Label> {
    grid.child_at(column, row).and_downcast::<gtk::Label>()
}

/// Does the grid show these filesystems, in this order?
fn mounts_shown(grid: &gtk::Grid, mounts: &[SysMount]) -> bool {
    let len = mounts.len() as i32;
    if len == 0 || grid.child_at(0, len).is_some() {
        return false;
    }
    for (i, m) in mounts.iter().enumerate() {
        let i = i as i32;
        let (Some(dir), Some(dev)) = (label_at(grid, 0, i), label_at(grid, 1, i)) else { return false };
        if grid.child_at(3, i).is_none() {
            return false;
        }
        if dir.text().as_str() != String::from_utf8_lossy(m.mount_point.to_bytes()) {
            return false;
        }
        if dev.text().as_str() != String::from_utf8_lossy(&mount_device_text(m)) {
            return false;
        }
    }
    true
}

impl Tab {
    /// The filesystems: the same ones get their sizes updated in place, the
    /// rows are built again only when the list changes
    fn show_mounts(&self, mounts: &[SysMount]) {
        let grid = &self.mounts;
        if mounts_shown(grid, mounts) {
            for (i, m) in mounts.iter().enumerate() {
                let i = i as i32;
                let percent = mount_percent(m);
                if let Some(bar) = grid.child_at(2, i).and_downcast::<gtk::LevelBar>() {
                    level_set(&bar, percent);
                }
                if let Some(size) = label_at(grid, 3, i) {
                    let t = mount_size_text(m, percent);
                    let t = String::from_utf8_lossy(&t);
                    if size.text().as_str() != t {
                        size.set_text(&t);
                    }
                }
            }
            return;
        }
        if mounts.is_empty() && grid.child_at(0, 0).is_some() && grid.child_at(1, 0).is_none() {
            return; // "(empty)" already
        }
        while let Some(child) = grid.first_child() {
            grid.remove(&child);
        }
        for (i, m) in mounts.iter().enumerate() {
            let row = i as i32;
            let percent = mount_percent(m);

            let dir = small_label("sysmon-mount");
            let point = String::from_utf8_lossy(m.mount_point.to_bytes());
            dir.set_text(&point);
            dir.set_tooltip_text(Some(&point));
            dir.set_max_width_chars(28);
            grid.attach(&dir, 0, row, 1, 1);

            let dev = small_label("sysmon-detail");
            set_label(&dev, &mount_device_text(m));
            dev.set_max_width_chars(30);
            grid.attach(&dev, 1, row, 1, 1);

            let bar = level_new();
            bar.set_hexpand(true);
            bar.set_size_request(80, -1);
            level_set(&bar, percent);
            grid.attach(&bar, 2, row, 1, 1);

            let size = small_label("sysmon-detail");
            size.add_css_class("sysmon-num");
            size.set_xalign(1.0);
            label_fix_width(&size, MOUNT_SIZE_CHARS);
            set_label(&size, &mount_size_text(m, percent));
            grid.attach(&size, 3, row, 1, 1);
        }
        if mounts.is_empty() {
            let none = small_label("sysmon-detail");
            none.set_text(tr_static("(empty)"));
            grid.attach(&none, 0, 0, 1, 1);
        }
    }

    /// Title of the process list: how many, and how many match the filter
    fn show_procs_count(&self) {
        let (shown, total) = sysmon_procs_counts(&self.procs);
        let t = if sysmon_procs_filtered(&self.procs) {
            // TRANSLATORS: processes matching the filter, of all the processes
            printf(tr_static("Processes (%u of %u)"), &[Arg::U(shown), Arg::U(total)])
        } else {
            printf(tr_static("Processes (%u)"), &[Arg::U(total)])
        };
        set_label(&self.procs_title, &t);
    }
}

impl State {
    fn host_name(&self) -> Vec<u8> {
        match (&self.source, &self.remote_host) {
            (None, _) => glib::host_name().as_bytes().to_vec(),
            (Some(_), Some(host)) => host.clone(),
            (Some(source), None) => source.clone(),
        }
    }
}

impl Tab {
    /// A new sample (rates filled): every card, and what was read with it
    fn show_sample(&self, s: &SysSample) {
        let cpu_len = s.cpu.len() as u32;
        let ncpu: u32 = if cpu_len > 1 { cpu_len - 1 } else { 1 };

        sparkline::push(&self.cpu.chart, 0, s.cpu_percent);
        set_label(&self.cpu.value, &printf("%.0f%%", &[Arg::F(s.cpu_percent)]));
        let busiest = {
            let mut st = self.state.borrow_mut();
            st.core_values.clear();
            st.core_values.extend_from_slice(&s.core_percent);
            st.core_values.iter().fold(0.0f64, |m, v| if *v > m { *v } else { m })
        };
        self.cores.queue_draw();
        let format = ntr("%u core, busiest at %.0f%%", "%u cores, busiest at %.0f%%", ncpu as u64);
        set_detail(&self.cpu.detail, &printf(&format, &[Arg::U(ncpu), Arg::F(busiest)]));

        let used = s.mem.used();
        let mem_percent = if s.mem.total > 0 { 100.0 * used as f64 / s.mem.total as f64 } else { 0.0 };
        sparkline::push(&self.mem.chart, 0, mem_percent);
        set_label(&self.mem.value, &printf("%.0f%%", &[Arg::F(mem_percent)]));
        let u = format_size(used);
        let t = format_size(s.mem.total);
        let c = format_size(s.mem.cached.wrapping_add(s.mem.buffers));
        let swap_used = s.mem.swap_total.saturating_sub(s.mem.swap_free);
        // used of total, cache; swap used of total
        let detail = if s.mem.swap_total > 0 {
            printf_5s(
                tr_static("%s of %s used, %s cache\nSwap: %s of %s"),
                [&u, &t, &c, &format_size(swap_used), &format_size(s.mem.swap_total)],
            )
        } else {
            printf(tr_static("%s of %s used, %s cache\nNo swap"), &[Arg::S(&u), Arg::S(&t), Arg::S(&c)])
        };
        set_detail(&self.mem.detail, &detail);
        let swap_percent = if s.mem.swap_total > 0 { 100.0 * swap_used as f64 / s.mem.swap_total as f64 } else { 0.0 };
        level_set(&self.swap_bar, swap_percent);
        self.swap_bar.set_visible(s.mem.swap_total > 0);

        // Scale of the load: the number of CPUs, or more when the load goes over
        if let Some(load) = &self.load {
            let peak = {
                let mut st = self.state.borrow_mut();
                st.load_peak = st.load_peak.max(s.load[0]);
                st.load_peak
            };
            sparkline::set_max(&load.chart, (ncpu as f64).max(peak * 1.1));
            sparkline::push(&load.chart, 0, s.load[0]);
            set_label(&load.value, &printf("%.2f", &[Arg::F(s.load[0])]));
            set_detail(
                &load.detail,
                &printf_3f2u(
                    tr_static("1, 5, 15 minutes: %.2f  %.2f  %.2f\n%u running of %u tasks"),
                    s.load,
                    [s.tasks_running, s.tasks_total],
                ),
            );
        }

        sparkline::push(&self.net.chart, self.net_rx, s.net_rx_rate);
        sparkline::push(&self.net.chart, self.net_tx, s.net_tx_rate);
        let rx = format_rate(s.net_rx_rate);
        let tx = format_rate(s.net_tx_rate);
        set_label(&self.net.value, &printf("↓ %s", &[Arg::S(&rx)]));
        set_detail(
            &self.net.detail,
            &printf(
                tr_static("Received %s, sent %s (%u interfaces)"),
                &[Arg::S(&rx), Arg::S(&tx), Arg::U(s.net.len() as u32)],
            ),
        );

        sparkline::push(&self.disk.chart, self.disk_read, s.disk_read_rate);
        sparkline::push(&self.disk.chart, self.disk_write, s.disk_write_rate);
        set_label(&self.disk.value, &printf("%.0f%%", &[Arg::F(s.disk_busy)]));
        set_detail(
            &self.disk.detail,
            &printf(
                tr_static("Read %s, written %s; busiest disk at %.0f%%"),
                &[Arg::S(&format_rate(s.disk_read_rate)), Arg::S(&format_rate(s.disk_write_rate)), Arg::F(s.disk_busy)],
            ),
        );

        let up = format_uptime(s.uptime);
        let (host, os) = {
            let st = self.state.borrow();
            let os = if st.source.is_none() { self.os.clone() } else { st.remote_os.clone().unwrap_or_default() };
            (st.host_name(), os)
        };
        // host · system and version · uptime · CPUs
        set_label(
            &self.info,
            &printf(tr_static("%s · %s · up %s · %u CPUs"), &[Arg::S(&host), Arg::S(&os), Arg::S(&up), Arg::U(ncpu)]),
        );

        if let Some(mounts) = &s.mounts {
            self.show_mounts(mounts);
        }
        if let Some(procs) = &s.procs {
            sysmon_procs_update(&self.procs, Some(procs));
            self.show_procs_count();
        }
    }

    /// A sample read (rates filled): show it, keep it for the next rates
    fn take_sample(&self, s: SysSample) {
        let had_prev = self.state.borrow().prev.is_some();
        if had_prev {
            self.show_sample(&s);
        } else {
            set_label(&self.procs_title, tr_static("Processes").as_bytes());
            if let Some(mounts) = &s.mounts {
                self.show_mounts(mounts);
            }
        }
        let mut st = self.state.borrow_mut();
        if s.mounts.is_some() {
            st.mounts_at = glib::monotonic_time();
        }
        st.prev = Some(Arc::new(s));
    }

    /// A local reading is done
    fn on_read(&self, s: SysSample, generation: u32) {
        {
            let mut st = self.state.borrow_mut();
            st.busy = false;
            st.in_thread = false;
            if self.cancel.is_cancelled() || generation != st.generation {
                return; // the tab now shows another machine
            }
        }
        self.take_sample(s);
    }
}

struct RemoteRead {
    tab: Weak<Tab>,
    cancel: gio::Cancellable, // the tab's: once cancelled, the tab is gone
    flags: SysParts,
    generation: u32,
}

/// g_strchug() then g_strchomp(): no ASCII space at either end
fn strip(b: &[u8]) -> &[u8] {
    let space = |c: &u8| matches!(c, b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r');
    let start = b.iter().position(|c| !space(c)).unwrap_or(b.len());
    let end = b.iter().rposition(|c| !space(c)).map_or(start, |e| e + 1);
    &b[start..end.max(start)]
}

impl RemoteRead {
    fn on_remote_read(self, reply: SshReply) {
        if self.cancel.is_cancelled() {
            return;
        }
        let Some(tab) = self.tab.upgrade() else { return };
        let current = {
            let mut st = tab.state.borrow_mut();
            st.busy = false;
            self.generation == st.generation
        };
        if !current {
            return;
        }
        let (s, info) =
            if reply.status == 0 { sysstat_remote_parse(&reply.out, self.flags) } else { (None, Default::default()) };
        if let Some(mut s) = s {
            {
                let mut st = tab.state.borrow_mut();
                st.remote_host = info.host.map(|t| t.into_bytes());
                st.remote_os = info.os.map(|t| t.into_bytes());
                s.set_rates(st.prev.as_deref());
            }
            sysmon_procs_set_page_size(&tab.procs, info.page_size);
            tab.take_sample(s);
        } else {
            let reason: Vec<u8> = if !reply.err.is_empty() {
                reply.err
            } else if let Some(e) = &reply.error {
                e.message().as_bytes().to_vec()
            } else {
                tr_static("no Linux /proc there").as_bytes().to_vec()
            };
            let source = tab.state.borrow().source.clone().unwrap_or_default();
            set_label(
                &tab.info,
                &printf(tr_static("Cannot read the statistics of %s: %s"), &[Arg::S(&source), Arg::S(strip(&reason))]),
            );
        }
    }
}

impl Tab {
    /// The machine to read changed (the workspace connected to another one, or
    /// went back to this machine): start again from nothing
    fn switch_source(&self, machine: Option<Vec<u8>>) {
        {
            let mut st = self.state.borrow_mut();
            st.source = machine.clone();
            st.remote_host = None;
            st.remote_os = None;
            st.generation = st.generation.wrapping_add(1);
            st.busy = false; // a reading still running is dropped when it ends
            st.prev = None;
            st.mounts_at = 0;
            st.load_peak = 0.0;
        }
        sysmon_procs_update(&self.procs, Some(&[]));
        sysmon_procs_set_page_size(&self.procs, sysstat_page_size());
        if let Some(machine) = machine {
            set_label(&self.info, &printf(tr_static("Reading the statistics of %s…"), &[Arg::S(&machine)]));
        } else if sysstat_host_available() {
            self.info.set_text("");
        } else {
            self.info.set_text(tr_static("System statistics are only available on Linux and Windows"));
        }
    }

    /// Every second: read the statistics in a worker (the processes and the
    /// filesystems only while the page is on screen)
    fn on_tick(self: &Rc<Self>) {
        if self.state.borrow().in_thread {
            return; // switching now would drop the readings of the worker
        }
        let Some(page) = self.page.upgrade() else { return };
        let mut active = None;
        let mut remote = false;
        if page.parent().is_some() {
            // The machine of the workspace shown (the tab is in its notebook)
            let found = remote_path::active(self.app);
            remote = found.is_some();
            let machine = found.as_ref().and_then(|(_, name)| name.clone());
            active = found.map(|(m, _)| m);
            if machine != self.state.borrow().source {
                self.switch_source(machine);
            }
        } else if self.state.borrow().source.is_some() {
            return; // in a hidden workspace: no remote reading
        }
        let (prev, generation, flags) = {
            let mut st = self.state.borrow_mut();
            if st.busy || (!remote && !sysstat_host_available()) {
                return;
            }
            let mut flags = SysParts::empty();
            if page.is_mapped() {
                flags |= SysParts::PROCS;
                if st.mounts_at == 0 || glib::monotonic_time() - st.mounts_at >= MOUNTS_EVERY * 1_000_000 {
                    flags |= SysParts::MOUNTS;
                }
            }
            st.busy = true;
            st.in_thread = !remote;
            (st.prev.clone(), st.generation, flags)
        };
        if remote {
            // One shell command over the machine's master connection, never on
            // this thread: the reading is parsed when it comes back
            let r = RemoteRead { tab: Rc::downgrade(self), cancel: self.cancel.clone(), flags, generation };
            let cmd = sysstat_remote_command(flags);
            let Some(m) = active else { return };
            m.target().exec_async(cmd.as_bytes(), b"", Some(&self.cancel), move |reply| r.on_remote_read(reply));
            return;
        }
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let read = gio::spawn_blocking(move || {
                let mut s = sysstat_host_sample(flags);
                s.set_rates(prev.as_deref());
                s
            })
            .await;
            if let (Some(tab), Ok(s)) = (weak.upgrade(), read) {
                tab.on_read(s, generation);
            }
        });
    }

    fn stop(&self) {
        if let Some(id) = self.state.borrow_mut().timer.take() {
            id.remove();
        }
        self.cancel.cancel();
    }
}

fn close_page(app: App) {
    let (Some(closed), Some(nb)) = (app.pages.sysmon.get(), app.frame.notebook.get()) else { return };
    if let Some(tab) = tab_of(&closed) {
        tab.stop();
    }
    let focus_back = focus_route::return_target(app, &closed);
    let num = nb.page_num(&closed);
    set_sysmon_page(app, None);
    if num.is_some() {
        nb.remove_page(num);
    }
    focus_route::return_focus(app, focus_back, &closed);
    drop(closed); // frees the state (a reading still running is then dropped)
    app_emit(app, AppEvent::ChromeChanged); // the top bar chart
}

/// Put the page in the notebook: after the Git tab and the result pages
fn insert_page(app: App, tab: &Tab) {
    let (Some(nb), Some(page)) = (app.frame.notebook.get(), tab.page.upgrade()) else { return };
    let num = |p: gtk::Widget| nb.page_num(&p).map_or(-1, |n| n as i32);
    let mut after = git_tab_page(app).map_or(0, num);
    for p in [&app.pages.refs, &app.pages.search, &app.pages.help].into_iter().filter_map(|p| p.get()) {
        after = after.max(num(p));
    }
    nb.insert_page(&page, Some(&tab.label), u32::try_from(after + 1).ok());
    set_sysmon_page(app, Some(page.upcast_ref()));
    app_emit(app, AppEvent::ChromeChanged);
}

/// Take the page out of the notebook with its tab
fn detach_page(app: App) -> Option<gtk::Widget> {
    let (page, nb) = (app.pages.sysmon.get()?, app.frame.notebook.get()?);
    if let Some(root) = page.root() {
        if root.focus().is_some_and(|f| f.is_ancestor(&page)) {
            root.set_focus(None::<&gtk::Widget>);
        }
    }
    let n = nb.page_num(&page);
    set_sysmon_page(app, None);
    if n.is_some() {
        nb.remove_page(n);
    }
    app_emit(app, AppEvent::ChromeChanged);
    Some(page)
}

fn section_title(text: &str) -> gtk::Label {
    let l = small_label("sysmon-section");
    l.set_text(text);
    l
}

impl Tab {
    fn on_filter_changed(&self, entry: &gtk::SearchEntry) {
        sysmon_procs_set_filter(&self.procs, Some(entry.text().as_bytes()));
        if self.state.borrow().prev.is_some() {
            self.show_procs_count();
        }
    }
}

/// The field that filters the processes
fn filter_new() -> gtk::SearchEntry {
    let filter = gtk::SearchEntry::new();
    filter.set_search_delay(150);
    filter.set_placeholder_text(Some(tr_static("Filter the processes")));
    filter.set_tooltip_text(Some(tr_static("Only the processes whose name, user or PID hold every word, and whose values meet every condition: cpu>10, mem>100M (no unit: MB), threads>=50; also < and <=")));
    filter.set_width_chars(24);
    filter.set_valign(gtk::Align::End);
    filter.set_margin_top(6);
    filter.set_margin_end(12);
    filter.set_margin_bottom(4);
    filter
}

impl Tab {
    /// Its chart of the cores, its close button, the clicks on its label and its
    /// filter
    fn connect_widgets(
        self: &Rc<Self>,
        page: &gtk::Box,
        close: &gtk::Button,
        mclick: &gtk::GestureClick,
        filter: &gtk::SearchEntry,
    ) {
        let weak = Rc::downgrade(self);
        self.cores.set_draw_func(glib::clone!(
            #[strong]
            weak,
            move |_, cr, width, height| {
                if let Some(tab) = weak.upgrade() {
                    draw_cores(&tab.state.borrow().core_values, cr, width, height);
                }
            }
        ));
        close.connect_clicked(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(tab) = weak.upgrade() {
                    close_page(tab.app);
                }
            }
        ));
        mclick.connect_released(glib::clone!(
            #[strong]
            weak,
            move |gesture, _, _, _| {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                if let Some(tab) = weak.upgrade() {
                    close_page(tab.app);
                }
            }
        ));
        filter.connect_search_changed(glib::clone!(
            #[strong]
            weak,
            move |entry| {
                if let Some(tab) = weak.upgrade() {
                    tab.on_filter_changed(entry);
                }
            }
        ));
        // The page is shown again: read now rather than at the next tick
        page.connect_map(glib::clone!(
            #[strong]
            weak,
            move |_| {
                if let Some(tab) = weak.upgrade() {
                    tab.state.borrow_mut().mounts_at = 0;
                    tab.on_tick();
                }
            }
        ));
    }
}

fn ensure_page(app: App) -> Option<Rc<Tab>> {
    if let Some(tab) = tab_state(app) {
        return Some(tab);
    }
    app.frame.notebook.get()?;
    ensure_css();

    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page.add_css_class("sysmon");
    page.set_hexpand(true);
    page.set_vexpand(true);

    // Header: title, machine, close button
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    bar.add_css_class("sysmon-header");
    bar.append(&icon_label("utilities-system-monitor", Some(tr_static("System Monitor"))));
    let info = small_label("sysmon-info");
    info.set_hexpand(true);
    bar.append(&info);
    let close = icon_button("window-close", Some(tr_static("Close System Monitor")));
    bar.append(&close);
    page.append(&bar);

    // Top: the cards and the filesystems
    let flow = gtk::FlowBox::new();
    flow.set_selection_mode(gtk::SelectionMode::None);
    flow.set_homogeneous(true);
    flow.set_min_children_per_line(1);
    flow.set_max_children_per_line(5);
    flow.set_row_spacing(8);
    flow.set_column_spacing(8);
    flow.set_margin_start(10);
    flow.set_margin_end(10);
    flow.set_margin_top(6);
    flow.set_focusable(false);

    let cpu = card_new(&flow, tr_static("CPU"), PAL_ACCENT_FG, 100.0);
    let cores = gtk::DrawingArea::new();
    cores.set_size_request(-1, 18);
    cpu.bx.insert_child_after(&cores, Some(&cpu.chart));
    let mem = card_new(&flow, tr_static("Memory"), PAL_SYN_CONTROL, 100.0);
    let swap_bar = level_new();
    swap_bar.set_tooltip_text(Some(tr_static("Swap in use")));
    mem.bx.append(&swap_bar);
    let load = sysstat_host_has_load().then(|| card_new(&flow, tr_static("Load Average"), PAL_WARNING, 0.0));
    let net = card_new(&flow, tr_static("Network"), PAL_SUCCESS, 0.0);
    let net_tx = sparkline::add_series(&net.chart, PAL_LINK as i32);
    net.chart.set_tooltip_text(Some(tr_static("Received and sent per second")));
    let disk = card_new(&flow, tr_static("Disk I/O"), PAL_DIFF_HUNK_FG, 0.0);
    let disk_write = sparkline::add_series(&disk.chart, PAL_GIT_MODIFIED as i32);
    disk.chart.set_tooltip_text(Some(tr_static("Read and written per second")));

    let mounts = gtk::Grid::new();
    mounts.set_row_spacing(4);
    mounts.set_column_spacing(12);
    mounts.set_margin_start(12);
    mounts.set_margin_end(12);
    mounts.set_margin_bottom(10);

    let top = gtk::Box::new(gtk::Orientation::Vertical, 0);
    top.append(&flow);
    top.append(&section_title(tr_static("Filesystems")));
    top.append(&mounts);
    let top_scroll = gtk::ScrolledWindow::new();
    top_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    top_scroll.set_child(Some(&top));
    top_scroll.set_vexpand(true);

    // Bottom: the processes
    let bottom = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let procs_head = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let procs_title = section_title(tr_static("Processes"));
    procs_title.set_hexpand(true);
    procs_head.append(&procs_title);
    let procs = sysmon_procs_new(app);
    let filter = filter_new();

    if let Some(view) = sysmon_procs_view(&procs) {
        focus_route::list_search(app, &view, Some(filter.upcast_ref()));
    }
    procs_head.append(&filter);
    bottom.append(&procs_head);
    bottom.append(&procs);

    let paned = gtk::Paned::new(gtk::Orientation::Vertical);
    use_thin_handle(&paned);
    paned.set_vexpand(true);
    paned.set_start_child(Some(&top_scroll));
    paned.set_resize_start_child(true);
    paned.set_shrink_start_child(false);
    paned.set_end_child(Some(&bottom));
    paned.set_resize_end_child(true);
    paned.set_shrink_end_child(false);
    paned.set_position(330);
    page.append(&paned);

    if !sysstat_host_available() {
        info.set_text(tr_static("System statistics are only available on Linux and Windows"));
    }

    let label: gtk::Widget = icon_label("utilities-system-monitor", Some(tr_static("System Monitor"))).upcast();
    let mclick = gtk::GestureClick::new();
    mclick.set_button(2); // GDK_BUTTON_MIDDLE
    label.add_controller(mclick.clone());

    let tab = Rc::new(Tab {
        app,
        page: page.downgrade(),
        label,
        info,
        cpu,
        mem,
        load,
        net,
        disk,
        cores,
        swap_bar,
        mounts,
        procs,
        procs_title,
        os: sysstat_host_os().into_bytes(),
        net_rx: 0,
        net_tx,
        disk_read: 0,
        disk_write,
        cancel: gio::Cancellable::new(),
        state: RefCell::new(State::default()),
    });
    let weak = Rc::downgrade(&tab);
    tab.connect_widgets(&page, &close, &mclick, &filter);
    set_rust_data(&page, PAGE_KEY, tab.clone());

    // a remote machine may be read anyway
    let timer = glib::timeout_add_seconds_local(1, move || match weak.upgrade() {
        Some(tab) => {
            tab.on_tick();
            glib::ControlFlow::Continue
        }
        None => glib::ControlFlow::Break,
    });
    tab.state.borrow_mut().timer = Some(timer);
    insert_page(app, &tab);
    Some(tab)
}

/// Open the tab when needed and show it; the focus goes into it
pub fn sysmon_tab_show(app: App) {
    let Some(tab) = ensure_page(app) else { return };
    // The preview panel holds the tab: show it when hidden
    if let Some(viewer) = app.preview.panel.get().filter(|v| !v.get_visible()) {
        app_layout_begin(app);
        viewer.set_visible(true);
        app_emit(app, AppEvent::ChromeChanged);
        app_emit(app, AppEvent::LayoutRebuilt);
    }
    if let (Some(nb), Some(page)) = (app.frame.notebook.get(), tab.page.upgrade()) {
        nb.set_current_page(nb.page_num(&page));
    }
    if let Some(view) = sysmon_procs_view(&tab.procs) {
        view.grab_focus();
    }
}

/// true when the tab is open in the shown workspace
pub fn sysmon_tab_is_open(app: App) -> bool {
    tab_state(app).is_some()
}

/// Close the tab if it is the current page of the preview notebook (Ctrl+W,
/// the top bar chart). Returns true if it was closed.
///
pub fn sysmon_tab_close_shown(app: App) -> bool {
    let (Some(page), Some(nb)) = (app.pages.sysmon.get(), app.frame.notebook.get()) else { return false };
    if nb.current_page() != nb.page_num(&page) || !page.is_mapped() {
        return false;
    }
    close_page(app);
    true
}

/// Workspace switch: the tab of the workspace left is put aside
pub fn sysmon_tab_workspace_hidden(app: App, ws: &VirtualLayout) {
    let Some(page) = detach_page(app) else { return };
    ws.sysmon_page.set(Some(page)); // an owned reference
}

/// Workspace switch: the tab of the workspace shown comes back
pub fn sysmon_tab_workspace_shown(app: App, ws: &VirtualLayout) {
    if !ws.sysmon_page.is_set() {
        return;
    }
    let page = ws.sysmon_page.take().expect("a page held");
    if let Some(tab) = tab_of(&page) {
        if app.frame.notebook.get().is_some() && !app.pages.sysmon.is_set() {
            insert_page(app, &tab);
        }
    }
}

/// A workspace is removed: its tab goes
pub fn sysmon_tab_workspace_removed(app: App, ws: &VirtualLayout) {
    if app.workspaces.current.get() >= 0
        && app.workspaces.current.get() < app.workspaces.count.get()
        && std::ptr::eq(ws, &app.workspaces.layouts[app.workspaces.current.get() as usize])
    {
        if let Some(tab) = detach_page(app).and_then(|p| tab_of(&p)) {
            tab.stop();
        }
    }
    if ws.sysmon_page.is_set() {
        let page = ws.sysmon_page.take().expect("a page held");
        if let Some(tab) = tab_of(&page) {
            tab.stop();
        }
    }
}
