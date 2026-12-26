//! sysmon_indicator: the pill built (classes, tooltip, "–" before a
//! reading, shown where /proc is), a reading after the 2 s tick (frozen:
//! none), a click opening the System Monitor tab and a second one closing
//! it, sync lighting the pill while the tab is open. Needs a display:
//! skipped without one.

use crate::support::app::{new_notebook, spin};
use crate::support::display::no_display;
use crate::support::gui::{click as click_on, first, has_class, label_text, last, to, tooltip, window};
use crate::support::{setenv, skip, unsetenv, Suite};
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::app_types::App;
use lookin::core::sysstat_host::sysstat_host_available;
use lookin::sysmon::sysmon_indicator::{sysmon_indicator_new, sysmon_indicator_sync};
use lookin::sysmon::sysmon_tab::sysmon_tab_is_open;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "sysmon_indicator",
    display: true,
    cases: &[("built", built), ("reading", reading), ("click", click)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn value_label(ind: &Widget) -> Widget {
    last(first(ind))
}

fn new_app() -> App {
    crate::support::app::app_new()
}

fn built() {
    if no_display() {
        return;
    }
    setenv("LOOKIN_SYSMON_FROZEN", "1");
    let app = new_app();
    let ind = sysmon_indicator_new(app); // ours, dropped at the end
    assert!(has_class(&ind, "status-pill"));
    assert!(has_class(&ind, "sysmon-indicator"));
    assert!(!ind.is_focusable());
    assert_eq!(ind.get_visible(), sysstat_host_available());
    let value = &value_label(&ind);
    assert_eq!(label_text(value), "–");
    assert!(has_class(value, "sysmon-indicator-value"));
    assert_eq!(to::<gtk4::Label>(value).width_chars(), 4);
    assert_eq!(tooltip(&ind).unwrap(), "System Monitor: CPU, memory, disks, network and processes");
    // Frozen: nothing read
    spin(2200);
    assert_eq!(label_text(value), "–");
    sysmon_indicator_sync(None, app);
    drop(ind);
}

fn reading() {
    if no_display() {
        return;
    }
    if !sysstat_host_available() {
        skip("no /proc");
        return;
    }
    unsetenv("LOOKIN_SYSMON_FROZEN");
    let app = new_app();
    let ind = sysmon_indicator_new(app); // ours, dropped at the end
    let value = &value_label(&ind);
    assert_eq!(label_text(value), "–");
    // The first reading, 2 s after it is made (later on a loaded machine)
    let end = Instant::now() + Duration::from_secs(6);
    while !label_text(value).ends_with('%') && Instant::now() < end {
        spin(50);
    }
    assert!(label_text(value).ends_with('%'));
    let tip = tooltip(&ind).unwrap();
    assert!(tip.starts_with("CPU "));
    assert!(tip.ends_with("\nClick: System Monitor"));
    assert!(tip.contains(" CPUs) · "));
    drop(ind); // its timer goes with it
    spin(2100);
}

fn tab_open(app: App) -> bool {
    sysmon_tab_is_open(app)
}

fn click() {
    if no_display() {
        return;
    }
    setenv("LOOKIN_SYSMON_FROZEN", "1");
    let app = new_app();
    let outer = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let ind = sysmon_indicator_new(app);
    outer.append(&ind);
    let nb = new_notebook(app);
    nb.set_vexpand(true);
    nb.append_page(&gtk4::Label::new(Some("preview")), Some(&gtk4::Label::new(Some("Preview"))));
    outer.append(&nb);
    let win = window(&outer);
    app.frame.window.set(Some(&win));
    sysmon_indicator_sync(Some(&ind), app);
    assert!(!has_class(&ind, "pill-active"));
    click_on(&ind);
    spin(100);
    assert!(tab_open(app));
    assert_eq!(nb.n_pages(), 2);
    sysmon_indicator_sync(Some(&ind), app);
    assert!(has_class(&ind, "pill-active"));
    // Shown: a click closes it
    click_on(&ind);
    spin(100);
    assert!(!tab_open(app));
    sysmon_indicator_sync(Some(&ind), app);
    assert!(!has_class(&ind, "pill-active"));
    // Open but not shown: a click shows it
    click_on(&ind);
    spin(100);
    nb.set_current_page(Some(0));
    spin(50);
    click_on(&ind);
    spin(100);
    assert!(tab_open(app));
    assert_eq!(nb.current_page(), Some(1));
    win.destroy();
    spin(50);
}
