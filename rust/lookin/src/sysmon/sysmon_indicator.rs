//! The CPU chart of the top bar (src/sysmon/sysmon_indicator.h): the use of
//! all CPUs over the last minute (a sparkline read every 2 seconds from
//! /proc/stat) and its last value; the tooltip adds the load average and
//! the memory in use. A click opens the System Monitor tab, or closes it
//! when shown. Hidden where /proc is missing (not Linux). With
//! LOOKIN_SYSMON_FROZEN set (UI tests), nothing is read, so screenshots
//! stay the same.
//!
//! Written on the C API of GTK, as the C was.

use crate::sysmon::sysmon_tab::{sysmon_tab_close_shown, sysmon_tab_is_open, sysmon_tab_show};
use crate::core::app_types::AppData;
use crate::core::sysstat::{sysstat_cpu_percent, sysstat_mem_used, SysCpuTimes, SysMemInfo};
use crate::core::sysstat_host::{sysstat_host_available, sysstat_host_cpu, sysstat_host_load, sysstat_host_mem};
use crate::gettext::{tr, tr_static};
use crate::theme::palette::PAL_ACCENT_FG;
use crate::theme::theme::theme_add_css;
use crate::widgets::sparkline::{sparkline_add_series, sparkline_new, sparkline_push, sparkline_set_max};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::Cell;
use std::ffi::{c_char, c_uint, c_void};

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const FALSE: Gboolean = 0;

const INDICATOR_KEY: &std::ffi::CStr = c"lookin-sysmon-indicator";
const PERIOD_SECONDS: c_uint = 2;
const HISTORY: u32 = 30; // one minute

struct Indicator {
    chart: *mut Widget,
    value: *mut Widget,
    button: *mut Widget,
    prev: SysCpuTimes,
    have_prev: bool,
    timer: c_uint,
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
        theme_add_css(c".sysmon-indicator .sysmon-indicator-value { font-size: @size_small;  font-feature-settings: \"tnum\"; }"
                          .as_ptr());
    }
}

/// Quick readings (tiny procfs files on Linux): on the main loop
unsafe extern "C" fn on_tick(data: *mut c_void) -> Gboolean {
    let ind = &mut *(data as *mut Indicator);
    let mut cur = SysCpuTimes::default();
    let mut ncpu: c_uint = 1;
    if sysstat_host_cpu(&mut cur, &mut ncpu) == FALSE {
        return glib::G_SOURCE_CONTINUE;
    }
    if !ind.have_prev {
        ind.prev = cur;
        ind.have_prev = true;
        return glib::G_SOURCE_CONTINUE;
    }
    let percent = sysstat_cpu_percent(&ind.prev, &cur);
    ind.prev = cur;
    sparkline_push(ind.chart, 0, percent);
    let label = glib::g_strdup_printf(c"%.0f%%".as_ptr(), percent);
    gtk::gtk_label_set_text(ind.value.cast(), label);
    glib::g_free(label.cast());

    let mut mem = SysMemInfo::default();
    let have_mem = sysstat_host_mem(&mut mem) != FALSE;
    let used = glib::g_format_size(if have_mem { sysstat_mem_used(&mem) } else { 0 });
    let total = glib::g_format_size(if have_mem { mem.total } else { 0 });
    let mut load = [0.0f64; 3];
    let tip: *mut c_char = if sysstat_host_load(load.as_mut_ptr()) != FALSE {
        let format = tr("CPU %.0f%% (%u CPUs) · Load %.2f %.2f %.2f · Memory %s of %s\nClick: System Monitor");
        glib::g_strdup_printf(format.as_ptr(), percent, ncpu, load[0], load[1], load[2], used, total)
    } else {
        let format = tr("CPU %.0f%% (%u CPUs) · Memory %s of %s\nClick: System Monitor");
        glib::g_strdup_printf(format.as_ptr(), percent, ncpu, used, total)
    };
    gtk::gtk_widget_set_tooltip_text(ind.button, tip);
    glib::g_free(tip.cast());
    glib::g_free(used.cast());
    glib::g_free(total.cast());
    glib::G_SOURCE_CONTINUE
}

unsafe extern "C" fn indicator_free(data: *mut c_void) {
    let ind = Box::from_raw(data as *mut Indicator);
    if ind.timer != 0 {
        glib::g_source_remove(ind.timer);
    }
}

unsafe extern "C" fn on_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let app = data as *mut AppData;
    if sysmon_tab_close_shown(app) == FALSE {
        sysmon_tab_show(app);
    }
}

/// The CPU chart of the top bar
///
/// # Safety
/// `app` is the application's data, alive as long as the button.
#[no_mangle]
pub unsafe extern "C" fn sysmon_indicator_new(app: *mut AppData) -> *mut Widget {
    ensure_css();
    let chart = sparkline_new(HISTORY);
    sparkline_add_series(chart, PAL_ACCENT_FG as i32);
    sparkline_set_max(chart, 100.0);
    gtk::gtk_widget_set_size_request(chart, 56, 16);
    gtk::gtk_widget_set_valign(chart, gtk::GTK_ALIGN_CENTER);
    let value = gtk::gtk_label_new(c"–".as_ptr());
    gtk::gtk_widget_add_css_class(value, c"sysmon-indicator-value".as_ptr());
    gtk::gtk_label_set_xalign(value.cast(), 1.0);
    gtk::gtk_label_set_width_chars(value.cast(), 4); // "100%": the bar does not move

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 4);
    gtk::gtk_box_append(bx.cast(), chart);
    gtk::gtk_box_append(bx.cast(), value);
    let btn = gtk::gtk_button_new();
    gtk::gtk_button_set_child(btn.cast(), bx);
    gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
    gtk::gtk_widget_set_focusable(btn, FALSE);
    gtk::gtk_widget_add_css_class(btn, c"status-pill".as_ptr());
    gtk::gtk_widget_add_css_class(btn, c"sysmon-indicator".as_ptr());
    gtk::gtk_widget_set_tooltip_text(btn, tr_static("System Monitor: CPU, memory, disks, network and processes"));
    type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
    gobject::g_signal_connect_data(btn.cast(), c"clicked".as_ptr(),
                                   Some(std::mem::transmute::<ClickedHandler, unsafe extern "C" fn()>(on_clicked)),
                                   app.cast(), None, 0);
    let ind = Box::into_raw(Box::new(Indicator { chart, value, button: btn, prev: SysCpuTimes::default(),
                                                 have_prev: false, timer: 0 }));
    gobject::g_object_set_data_full(btn.cast(), INDICATOR_KEY.as_ptr(), ind.cast(), Some(indicator_free));

    gtk::gtk_widget_set_visible(btn, sysstat_host_available());
    if sysstat_host_available() != FALSE && glib::g_getenv(c"LOOKIN_SYSMON_FROZEN".as_ptr()).is_null() {
        on_tick(ind.cast());
        (*ind).timer = glib::g_timeout_add_seconds(PERIOD_SECONDS, Some(on_tick), ind.cast());
    }
    btn
}

/// Lit while the System Monitor tab is open (the top bar's pill-active)
///
/// # Safety
/// `indicator` is NULL or the indicator, `app` the application's data.
#[no_mangle]
pub unsafe extern "C" fn sysmon_indicator_sync(indicator: *mut Widget, app: *mut AppData) {
    if indicator.is_null() {
        return;
    }
    if sysmon_tab_is_open(app) != FALSE {
        gtk::gtk_widget_add_css_class(indicator, c"pill-active".as_ptr());
    } else {
        gtk::gtk_widget_remove_css_class(indicator, c"pill-active".as_ptr());
    }
}
