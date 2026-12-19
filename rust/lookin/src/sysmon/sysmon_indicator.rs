//! The CPU chart of the top bar (sysmon/sysmon_indicator.rs): the use of
//! all CPUs over the last minute (a sparkline read every 2 seconds from
//! /proc/stat) and its last value; the tooltip adds the load average and
//! the memory in use. A click opens the System Monitor tab, or closes it
//! when shown. Hidden where /proc is missing (not Linux). With
//! LOOKIN_SYSMON_FROZEN set (UI tests), nothing is read, so screenshots
//! stay the same.

use crate::core::app_types::AppData;
use crate::core::sysstat::{sysstat_cpu_percent, sysstat_mem_used, SysCpuTimes, SysMemInfo};
use crate::core::sysstat_host::{sysstat_host_available, sysstat_host_cpu, sysstat_host_load, sysstat_host_mem};
use crate::gettext::tr;
use crate::glib::{cstring, format_size, printf_f};
use crate::gtk_glue::set_rust_data;
use crate::sysmon::sysmon_tab::{sysmon_tab_close_shown, sysmon_tab_is_open, sysmon_tab_show};
use crate::theme::palette::PAL_ACCENT_FG;
use crate::theme::theme::theme_add_css_str;
use crate::widgets::sparkline;
use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_double, c_uint};
use std::rc::Rc;

const INDICATOR_KEY: &str = "lookin-sysmon-indicator";
const PERIOD_SECONDS: u32 = 2;
const HISTORY: u32 = 30; // one minute

struct Indicator {
    chart: gtk::DrawingArea,
    value: gtk::Label,
    button: glib::WeakRef<gtk::Button>,
    prev: Cell<Option<SysCpuTimes>>,
    timer: RefCell<Option<glib::SourceId>>,
}

impl Drop for Indicator {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
    }
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css_str(c".sysmon-indicator .sysmon-indicator-value { font-size: @size_small;  font-feature-settings: \"tnum\"; }");
}

/// The tooltip: a translated format of doubles, a guint and strings
fn tooltip_text(percent: f64, ncpu: c_uint, load: Option<[c_double; 3]>, used: &[u8], total: &[u8]) -> Vec<u8> {
    extern "C" {
        fn g_strdup_printf(format: *const c_char, ...) -> *mut c_char;
    }
    let (used, total) = (cstring(used), cstring(total));
    // SAFETY: each format takes the arguments passed with it, in type and
    // number; the result is copied then freed
    unsafe {
        let p = if let Some(load) = load {
            let format = tr("CPU %.0f%% (%u CPUs) · Load %.2f %.2f %.2f · Memory %s of %s\nClick: System Monitor");
            g_strdup_printf(format.as_ptr(), percent, ncpu, load[0], load[1], load[2], used.as_ptr(), total.as_ptr())
        } else {
            let format = tr("CPU %.0f%% (%u CPUs) · Memory %s of %s\nClick: System Monitor");
            g_strdup_printf(format.as_ptr(), percent, ncpu, used.as_ptr(), total.as_ptr())
        };
        crate::glib::take(p).unwrap_or_default()
    }
}

/// Quick readings (tiny procfs files on Linux): on the main loop
fn on_tick(ind: &Indicator) {
    let Some((cur, ncpu)) = sysstat_host_cpu() else { return };
    let Some(prev) = ind.prev.replace(Some(cur)) else { return };
    let percent = sysstat_cpu_percent(&prev, &cur);
    sparkline::push(&ind.chart, 0, percent);
    ind.value.set_text(&String::from_utf8_lossy(&printf_f(c"%.0f%%", &[percent])));

    let mut mem = SysMemInfo::default();
    let have_mem = sysstat_host_mem(&mut mem);
    let used = format_size(if have_mem { sysstat_mem_used(&mem) } else { 0 });
    let total = format_size(if have_mem { mem.total } else { 0 });
    let mut load = [0.0f64; 3];
    let load = sysstat_host_load(&mut load).then_some(load);
    let tip = tooltip_text(percent, ncpu, load, &used, &total);
    if let Some(button) = ind.button.upgrade() {
        button.set_tooltip_text(Some(&String::from_utf8_lossy(&tip)));
    }
}

/// The CPU chart of the top bar; `app` is the application's data, alive as
/// long as the button
pub fn sysmon_indicator_new(app: *mut AppData) -> gtk::Widget {
    ensure_css();
    let chart = sparkline::new(HISTORY);
    sparkline::add_series(&chart, PAL_ACCENT_FG as i32);
    sparkline::set_max(&chart, 100.0);
    chart.set_size_request(56, 16);
    chart.set_valign(gtk::Align::Center);
    let value = gtk::Label::new(Some("–"));
    value.add_css_class("sysmon-indicator-value");
    value.set_xalign(1.0);
    value.set_width_chars(4); // "100%": the bar does not move

    let bx = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    bx.append(&chart);
    bx.append(&value);
    let btn = gtk::Button::new();
    btn.set_child(Some(&bx));
    btn.set_has_frame(false);
    btn.set_focusable(false);
    btn.add_css_class("status-pill");
    btn.add_css_class("sysmon-indicator");
    btn.set_tooltip_text(Some(&String::from_utf8_lossy(tr("System Monitor: CPU, memory, disks, network and processes").to_bytes())));
    btn.connect_clicked(move |_| {
        // SAFETY: the application, alive as long as the button
        unsafe {
            if sysmon_tab_close_shown(app) == 0 {
                sysmon_tab_show(app);
            }
        }
    });
    let ind = Rc::new(Indicator { chart, value, button: btn.downgrade(), prev: Cell::new(None), timer: RefCell::new(None) });
    set_rust_data(&btn, INDICATOR_KEY, ind.clone());

    btn.set_visible(sysstat_host_available());
    if sysstat_host_available() && std::env::var_os("LOOKIN_SYSMON_FROZEN").is_none() {
        on_tick(&ind);
        let weak = Rc::downgrade(&ind);
        // Removed with the indicator (its Drop): the callback never stops it
        let timer = glib::timeout_add_seconds_local(PERIOD_SECONDS, move || {
            if let Some(ind) = weak.upgrade() {
                on_tick(&ind);
            }
            glib::ControlFlow::Continue
        });
        ind.timer.replace(Some(timer));
    }
    btn.upcast()
}

/// Lit while the System Monitor tab is open (the top bar's pill-active)
pub fn sysmon_indicator_sync(indicator: Option<&gtk::Widget>, app: *mut AppData) {
    let Some(indicator) = indicator else { return };
    // SAFETY: the application
    if unsafe { sysmon_tab_is_open(app) } != 0 {
        indicator.add_css_class("pill-active");
    } else {
        indicator.remove_css_class("pill-active");
    }
}
