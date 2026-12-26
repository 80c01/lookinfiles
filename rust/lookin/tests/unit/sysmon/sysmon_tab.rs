//! sysmon_tab: the tab opened after the help and search pages, shown and
//! focused, the preview panel shown with it; the cards filled after the
//! first reading; closed by sysmon_tab_close_shown() only when shown, by its
//! close button and by a middle click on its label; a workspace switch
//! putting it aside and back, a workspace removed dropping it. Needs a
//! display: skipped without one.

use crate::support::app::{new_notebook, notebook, spin};
use crate::support::display::no_display;
use crate::support::gui::{
    all, all_of, click, click_of, first, is, label_text, last, next, parent, release, tooltip, window,
};
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::app_types::App;
use lookin::core::app_types::VirtualLayout;
use lookin::core::sysstat_host::sysstat_host_available;
use lookin::sysmon::sysmon_tab::{
    sysmon_tab_close_shown, sysmon_tab_is_open, sysmon_tab_show, sysmon_tab_workspace_hidden,
    sysmon_tab_workspace_removed, sysmon_tab_workspace_shown,
};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "sysmon_tab",
    display: true,
    cases: &[("open", open), ("close", close), ("workspaces", workspaces)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

struct World {
    app: App,
    win: gtk4::Window,
}

fn page(app: App) -> Widget {
    app.pages.sysmon.get().expect("the tab")
}

/// Workspace k of the AppData
fn ws(app: App, k: usize) -> &'static VirtualLayout {
    &app.workspaces.layouts[k]
}

fn ws_page(app: App, k: usize) -> Option<Widget> {
    ws(app, k).sysmon_page.get()
}

fn world_new() -> World {
    let app = crate::support::app::app_new();
    let viewer = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    app.preview.panel.set(Some(viewer.upcast_ref()));
    let nb = new_notebook(app);
    nb.set_vexpand(true);
    viewer.append(&nb);
    let label = |text| gtk4::Label::new(Some(text)).upcast::<Widget>();
    let help = label("help");
    app.pages.help.set(Some(&help));
    for (page, title) in [(label("preview"), "Preview"), (help, "Help"), (label("other"), "Other")] {
        nb.append_page(&page, Some(&label(title)));
    }
    app.workspaces.count.set(2);
    app.workspaces.current.set(0);
    let win = window(&viewer);
    win.set_default_size(1100, 800);
    app.frame.window.set(Some(&win));
    World { app, win }
}

fn world_free(w: &World) {
    for k in 0..2 {
        sysmon_tab_workspace_removed(w.app, ws(w.app, k));
    }
    w.win.destroy();
    spin(50);
}

fn has_text(w: &Widget, text: &str) -> bool {
    all_of::<gtk4::Label>(w).iter().any(|l| l.text().contains(text))
}

fn find_class(w: &Widget, cls: &str) -> Widget {
    all(w).into_iter().find(|w| w.has_css_class(cls)).expect(cls)
}

fn find_tooltip(w: &Widget, tip: &str) -> Widget {
    all(w).into_iter().find(|w| tooltip(w).as_deref() == Some(tip)).expect(tip)
}

fn is_open(app: App) -> bool {
    sysmon_tab_is_open(app)
}

fn close_shown(app: App) -> bool {
    sysmon_tab_close_shown(app)
}

fn show(app: App) {
    sysmon_tab_show(app);
}

fn open() {
    if no_display() {
        return;
    }
    if !sysstat_host_available() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let n = &notebook(app);
    let viewer = app.preview.panel.get().unwrap();
    viewer.set_visible(false);
    assert!(!is_open(app));
    assert!(!close_shown(app)); // nothing to close
    show(app);
    spin(50);
    assert!(is_open(app));
    assert!(viewer.get_visible());
    // After the help page, before the others
    assert_eq!(n.page_num(&page(app)), Some(2));
    assert_eq!(n.current_page(), Some(2));
    assert!(page(app).has_css_class("sysmon"));
    assert!(has_text(&page(app), "System Monitor"));
    // Shown again: the same page
    let p = &page(app);
    n.set_current_page(Some(0));
    show(app);
    assert!(&page(app) == p);
    assert_eq!(n.n_pages(), 4);
    assert_eq!(n.current_page(), Some(2));
    // The cards after the first reading
    let end = Instant::now() + Duration::from_secs(6);
    while !has_text(&page(app), "cores") && Instant::now() < end {
        spin(50);
    }
    let title = &find_class(&page(app), "sysmon-card-title");
    assert_eq!(label_text(title), "CPU");
    let card = &parent(parent(parent(title)));
    let next = &next(card); // the memory card's flow box child
    assert_eq!(label_text(find_class(next, "sysmon-card-title")), "Memory");
    assert!(has_text(&page(app), " cores, busiest at ") || has_text(&page(app), " core, busiest at "));
    // The swap bar: its colour class depends on the machine's swap use
    let swap = find_tooltip(&page(app), "Swap in use");
    assert!(is::<gtk4::LevelBar>(swap));
    let value = find_class(&page(app), "sysmon-card-value");
    assert!(label_text(value).ends_with('%'));
    world_free(&w);
}

fn middle_click(label: Option<Widget>) {
    release(&click_of(label.expect("a label"), gtk4::gdk::ffi::GDK_BUTTON_MIDDLE), 1, 2.0, 2.0);
}

fn close() {
    if no_display() {
        return;
    }
    if !sysstat_host_available() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let n = &notebook(app);
    // Not shown: close_shown leaves it
    show(app);
    n.set_current_page(Some(0));
    assert!(!close_shown(app));
    assert!(is_open(app));
    // Shown: closed
    n.set_current_page(Some(2));
    assert!(close_shown(app));
    assert!(!is_open(app));
    assert!(app.pages.sysmon.get().is_none());
    assert_eq!(n.n_pages(), 3);
    // The close button: the header's last child
    show(app);
    let header = &first(page(app));
    assert!(header.has_css_class("sysmon-header"));
    let button = &last(header);
    assert_eq!(tooltip(button).as_deref(), Some("Close System Monitor"));
    click(button);
    spin(30);
    assert!(!is_open(app));
    // A middle click on the tab's label
    show(app);
    middle_click(n.tab_label(&page(app)));
    spin(30);
    assert!(!is_open(app));
    world_free(&w);
}

fn workspaces() {
    if no_display() {
        return;
    }
    if !sysstat_host_available() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let n = &notebook(app);
    show(app);
    let p = &page(app);
    // Workspace 0 left: the tab put aside
    sysmon_tab_workspace_hidden(app, ws(app, 0));
    assert!(!is_open(app));
    assert!(ws_page(app, 0).as_ref() == Some(p));
    assert_eq!(n.n_pages(), 3);
    // Workspace 1 shown: no tab; its own one opened, then put aside
    sysmon_tab_workspace_shown(app, ws(app, 1));
    assert!(!is_open(app));
    show(app);
    let other = &page(app);
    assert!(other != p);
    sysmon_tab_workspace_hidden(app, ws(app, 1));
    assert!(ws_page(app, 1).as_ref() == Some(other));
    // Workspace 0 back: its tab back, in its place
    sysmon_tab_workspace_shown(app, ws(app, 0));
    assert!(&page(app) == p);
    assert!(ws_page(app, 0).is_none());
    assert_eq!(n.page_num(p), Some(2));
    // Workspace 1 removed: its tab goes
    sysmon_tab_workspace_removed(app, ws(app, 1));
    assert!(ws_page(app, 1).is_none());
    assert!(is_open(app));
    world_free(&w);
}
