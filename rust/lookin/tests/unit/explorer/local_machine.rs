//! local_machine on fake disks (support::fake_volumes): the rows (the
//! machine with its badge, current or not, the Disks row with its count, a
//! disk per volume with "not mounted" or its folder as badge), the expanded
//! state kept and restored, the selection queries, making the workspace
//! local, opening the files (the folder shown when local, else home), a disk
//! (open, mount then open, unmount leaving the disk first, eject and its
//! notice, the errors as notices but a handled one, a disk that cannot be
//! unmounted), the terminals, and the view redrawn once after a burst of
//! monitor signals. The explorer's reload_directory() is real (HOME is a
//! folder of the test), the file shown it forgets (preview_state) logged
//! with the folder shown; the terminals are real, their shell a fake that
//! logs its folder (support::terminal_spy).

use crate::support::app::{keep, new_tree, notice, notice_clear, spin, text_view};
use crate::support::display::no_display;
use crate::support::fake_volumes::{self as fake, FakeVolume};
use crate::support::gui::markup_text;
use crate::support::{setenv, terminal_spy, text, tmp_dir, Suite};
use gtk4::glib;
use gtk4::prelude::*;
use lookin::core::app_events::app_events_subscribe;
use lookin::core::app_events::AppEvent;
use lookin::core::app_types::App;
use lookin::core::view_modes::SidebarView;
use lookin::explorer::explorer_row::RowObj;
use lookin::explorer::explorer_tree::ExplorerTreeObj;
use lookin::explorer::local_machine::*;
use lookin::explorer::remote_store::RemoteMachine;
use lookin::preview::preview_state;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "local_machine",
    display: true,
    cases: &[
        ("rows", rows),
        ("expanded", expanded),
        ("selection", selection),
        ("open", open),
        ("disks", disks),
        ("mount_errors", mount_errors),
        ("monitor", monitor),
    ],
    init: Some(init),
    fini: Some(fini),
};

// explorer/local_machine.rs, core/app_types.rs
use lookin::explorer::local_machine::{LOCAL_DISKS_ROW, LOCAL_MACHINE_ROW};
const LOCAL_DISK_ROW: &str = "disk";

/// The file put in the preview: its loss tells a reload
const MARK: &[u8] = b"/lmtest-mark";

thread_local! {
    static HOME: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    static APP: Cell<Option<App>> = const { Cell::new(None) };
}

fn init() {
    setenv("LANGUAGE", "C");
    // The folders opened: in a home of the test
    let home = tmp_dir("local-machine-XXXXXX");
    setenv("HOME", home.to_str().unwrap());
    for d in ["work", "media/data", "media/key"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    HOME.set(Some(home));
    fake::install();
}

fn fini() {
    if let Some(home) = HOME.take() {
        let _ = std::fs::remove_dir_all(home);
    }
}

fn app() -> App {
    APP.get().expect("the application")
}

fn tree() -> ExplorerTreeObj {
    app().explorer.tree().expect("a tree")
}

fn calls() -> String {
    CALLS.with_borrow(String::clone)
}

fn push(s: &str) {
    CALLS.with_borrow_mut(|c| c.push_str(s));
}

fn home_dir() -> String {
    glib::home_dir().to_str().unwrap().to_string()
}

/// path without the home folder in front
fn rel(path: &str) -> String {
    let home = home_dir();
    path.strip_prefix(home.as_str()).unwrap_or(path).to_string()
}

/// The rest of the right pane, not there. reload_directory() forgets the
/// file shown (the real preview_state): a marker file is put in the
/// preview, and the next event (or the calls cleared) logs its loss with
/// the folder shown then
fn note_reload(app: App) {
    if preview_state::path(app).is_none() {
        let base = text(&app.explorer.base_dir).as_deref().map(rel).unwrap_or_else(|| "(null)".into());
        push(&format!("[reload {base}]"));
        preview_state::set_file(app, Some(MARK), Some(b"mark"));
    }
}

fn clear_calls() {
    note_reload(app());
    CALLS.with_borrow_mut(String::clear);
}

/// The folder of the terminal just opened (its shell's), recorded
fn took_terminal() {
    let dir = terminal_spy::next();
    push(&format!("[terminal {}]", dir.as_deref().map(rel).unwrap_or_else(|| "-".into())));
}

fn on_chrome(app: App) {
    note_reload(app);
    push("[chrome]");
}

fn on_files(app: App) {
    note_reload(app);
    push("[files]");
}

fn disk_path(name: &str) -> String {
    format!("{}/media/{name}", home_dir())
}

/// Spin until cond holds, up to 10 s: the fake disk operations and the
/// redraw timer run late on a loaded machine
fn wait_for(mut cond: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !cond() && Instant::now() < end {
        spin(10);
    }
}

fn setup() {
    if APP.get().is_none() {
        let app = crate::support::app::app_new();
        APP.set(Some(app));
        app_events_subscribe(app, AppEvent::ChromeChanged, Some(on_chrome));
        app_events_subscribe(app, AppEvent::FilesChanged, Some(on_files));
        let mut rm = RemoteMachine::new();
        rm.set_id(Some(b"rem_1"));
        rm.set_name(Some(b"m1"));
        rm.set_host(Some(b"h1"));
        rm.set_remote_path(Some(b"/home/u"));
        rm.set_mount_point(Some(b"/virtual/m1"));
        rm.is_connected = true;
        app.explorer.add_machine(rm);
        let scroll = gtk4::ScrolledWindow::builder().child(&new_tree(app).widget()).build();
        keep(gtk4::Window::builder().child(&scroll).build()).present();
        keep(text_view(app));
        app.workspaces.count.set(1);
        terminal_spy::setup(app);
    }
    let app = app();
    fake::disk_clear();
    tree().root().remove_children();
    app.explorer.base_dir.set(None);
    app.explorer.remote_id.set(None);
    app.explorer.view.set(SidebarView::Remote);
    app.workspaces.count.set(1);
    app.workspaces.current.set(0);
    app.workspaces.layouts[0].remote_id.set(None);
    notice_clear(app);
    local_machine_set_expanded(true);
    clear_calls();
}

/// The rows below row: "type name [badge] {" children "}"
fn rows_text(s: &mut String, row: &RowObj) {
    let (host, user) = (glib::host_name(), glib::user_name());
    let user = user.to_str().unwrap();
    for c in row.children() {
        let name = c.name();
        let shown = if host == name { "<host>".to_string() } else { rel(&name) };
        s.push_str(&format!(" {} {}", c.type_name(), shown));
        if !c.badge().is_empty() {
            s.push_str(&format!(" [{}]", rel(&markup_text(&c.badge()).replace(user, "<user>"))));
        }
        if c.n_children() > 0 {
            s.push_str(if tree().is_expanded(&c) { " +{" } else { " -{" });
            rows_text(s, &c);
            s.push_str(" }");
        }
    }
}

fn rebuild() -> String {
    let root = tree().root();
    root.remove_children();
    assert!(root.append_local_machine(app()).is_some());
    app().explorer.local_machine_restore_expanded(&root);
    let mut s = String::new();
    rows_text(&mut s, &root);
    s
}

fn find(kind: &str, name: Option<&str>) -> RowObj {
    let mut stack = vec![tree().root()];
    while let Some(r) = stack.pop() {
        for c in r.children() {
            if c.is(kind) && name.is_none_or(|n| c.name() == n) {
                return c;
            }
            stack.push(c);
        }
    }
    panic!("no row {kind:?} {name:?}");
}

fn select_row_of(kind: &str, name: Option<&str>) {
    assert!(tree().select(&find(kind, name)));
}

fn disk(id: Option<&str>) -> Option<String> {
    local_machine_disk(id?.as_bytes()).map(|v| v.name.to_string())
}

fn rows() {
    if no_display() {
        return;
    }
    setup();
    let data = disk_path("data");
    fake::disk_add_mount("Data", Some(&data), "drive-harddisk", true, false, Some("/dev/sdb1"));
    fake::disk_add_mount("USB", None, "drive-removable-media", true, true, None); // no local path: left out
    let key = disk_path("key");
    fake::disk_add_volume("KEY", Some("12-34"), None, "drive-removable-media-usb", Some(&key), true, true);
    fake::disk_add_volume("Nope", None, None, "drive-harddisk", Some(&key), false, false); // cannot be mounted
    assert_eq!(
        rebuild(),
        " local_machine <host> [● This computer  (<user>)] +{ machine_disks Disks [3] +{ disk File System [/] disk Data [/media/data] disk KEY [not mounted] } }"
    );
    // A remote workspace: the badge without the dot
    app().explorer.remote_id.set(Some(b"rem_1"));
    assert!(!app().explorer.local_machine_is_current());
    assert!(rebuild().starts_with(" local_machine <host> [This computer (<user>)] +{"));
    // The disks found by id
    assert_eq!(disk(Some(&data)).as_deref(), Some("Data"));
    assert_eq!(disk(Some("volume:12-34")).as_deref(), Some("KEY"));
    assert_eq!(disk(Some("volume:nope")), None);
    assert_eq!(disk(None), None);
}

fn toggled(kind: &str, expanded: bool) -> bool {
    find(kind, None).local_machine_row_toggled(expanded)
}

fn expanded() {
    if no_display() {
        return;
    }
    setup();
    assert!(rebuild().contains("local_machine <host> [● This computer  (<user>)] +{ machine_disks Disks [1] +{"));
    assert!(local_machine_any_expanded());
    // Disks collapsed: kept at the next redraw
    assert!(toggled(LOCAL_DISKS_ROW, false));
    assert!(rebuild().contains("+{ machine_disks Disks [1] -{"));
    assert!(local_machine_any_expanded());
    // The machine collapsed
    assert!(toggled(LOCAL_MACHINE_ROW, false));
    assert!(!local_machine_any_expanded());
    assert!(rebuild().contains("(<user>)] -{"));
    // Another row: not the module's
    assert!(!toggled(LOCAL_DISK_ROW, true));
    local_machine_set_expanded(true);
    assert!(rebuild().contains("+{ machine_disks Disks [1] +{"));
    local_machine_set_expanded(false);
    assert!(rebuild().contains("(<user>)] -{ machine_disks Disks [1] -{"));
    // Then the machine expanded alone: its Disks row stays collapsed
    assert!(toggled(LOCAL_MACHINE_ROW, true));
    assert!(rebuild().contains("(<user>)] +{ machine_disks Disks [1] -{"));
}

fn selection() {
    if no_display() {
        return;
    }
    setup();
    let data = disk_path("data");
    fake::disk_add_mount("Data", Some(&data), "drive-harddisk", true, false, None);
    rebuild();
    select_row_of(LOCAL_MACHINE_ROW, None);
    assert!(app().explorer.local_machine_selected());
    assert!(app().explorer.local_machine_owns_selected());
    assert!(app().explorer.local_machine_selected_disk().is_none());
    select_row_of(LOCAL_DISKS_ROW, None);
    assert!(!app().explorer.local_machine_selected());
    assert!(app().explorer.local_machine_owns_selected());
    select_row_of(LOCAL_DISK_ROW, Some("Data"));
    assert!(app().explorer.local_machine_owns_selected());
    assert_eq!(
        app().explorer.local_machine_selected_disk().unwrap().path.as_deref().and_then(|p| std::str::from_utf8(p).ok()),
        Some(data.as_str())
    );
    tree().unselect_all();
    assert!(!app().explorer.local_machine_owns_selected());
}

fn open() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    // A remote folder shown: the home folder opened, the workspace made local
    app.explorer.base_dir.set(Some(b"/virtual/m1/src"));
    app.explorer.remote_id.set(Some(b"rem_1"));
    app.workspaces.layouts[0].remote_id.set(Some(b"rem_1"));
    app.explorer.view.set(SidebarView::Remote);
    local_machine_open(app);
    app.explorer.cancel_listing_scans();
    assert_eq!(calls(), "[chrome][reload ][chrome]"); // the reload's, then the view's
    assert!(!app.explorer.remote_id.is_set());
    assert!(!app.workspaces.layouts[0].remote_id.is_set());
    assert_eq!(app.explorer.view.get(), SidebarView::Files);
    // A local folder shown: kept
    clear_calls();
    app.explorer.base_dir.set(Some(format!("{}/work", home_dir()).as_bytes()));
    local_machine_open_terminal(app);
    took_terminal();
    assert_eq!(calls(), "[chrome][chrome][terminal /work]"); // the module's, the terminal's
    clear_calls();
    assert_eq!(calls(), "");
    // A workspace index out of range is left alone
    app.workspaces.current.set(3);
    app.explorer.remote_id.set(Some(b"rem_1"));
    local_machine_make_current(app);
    assert!(!app.explorer.remote_id.is_set());
    // The keys on the machine row: its files, its terminal
    rebuild();
    select_row_of(LOCAL_MACHINE_ROW, None);
    local_machine_activate_selected(app);
    app.workspaces.current.set(0); // (a terminal goes to the workspace shown)
    local_machine_terminal_selected(app);
    app.workspaces.current.set(3);
    local_machine_toggle_selected(app); // not a disk: as Enter
    app.explorer.cancel_listing_scans();
    took_terminal();
    assert_eq!(calls(), "[chrome][reload /work][chrome][chrome][chrome][chrome][reload /work][chrome][terminal /work]");
    // Enter on Disks expands or collapses it
    let disks = find(LOCAL_DISKS_ROW, None);
    assert!(tree().is_expanded(&disks));
    select_row_of(LOCAL_DISKS_ROW, None);
    local_machine_activate_selected(app);
    assert!(!tree().is_expanded(&disks));
}

fn disks() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    let (data, key, cd) = (disk_path("data"), disk_path("key"), disk_path("cd"));
    fake::disk_add_mount("Data", Some(&data), "drive-harddisk", true, false, None);
    fake::disk_add_volume("KEY", Some("12-34"), None, "drive-removable-media-usb", Some(&key), true, true);
    fake::disk_add_mount("CD", Some(&cd), "media-optical", false, true, None);
    rebuild();
    // A mounted disk opens; its terminal opens in it
    select_row_of(LOCAL_DISK_ROW, Some("Data"));
    local_machine_activate_selected(app);
    app.explorer.cancel_listing_scans();
    local_machine_terminal_selected(app);
    took_terminal();
    assert_eq!(calls(), "[chrome][reload /media/data][chrome][chrome][chrome][terminal /media/data]");
    // Unmounted: the explorer leaves it first
    clear_calls();
    app.explorer.base_dir.set(Some(format!("{data}/sub").as_bytes()));
    app.explorer.view.set(SidebarView::Remote); // the Machines view: redrawn once it is gone
    local_machine_toggle_selected(app);
    app.explorer.cancel_listing_scans();
    wait_for(|| calls() == "[chrome][reload ][files]" && fake::log_text() == "[unmount Data op 1]");
    assert_eq!(calls(), "[chrome][reload ][files]");
    assert_eq!(fake::log_text(), "[unmount Data op 1]");
    assert_eq!(notice(app), None);
    // A volume mounts, then opens; no terminal while not mounted
    rebuild();
    clear_calls();
    fake::log_clear();
    select_row_of(LOCAL_DISK_ROW, Some("KEY"));
    local_machine_terminal_selected(app);
    assert_eq!(calls(), "");
    local_machine_activate_selected(app);
    wait_for(|| calls() == "[chrome][reload /media/key][chrome][chrome]" && fake::log_text() == "[mount KEY op 1]");
    app.explorer.cancel_listing_scans();
    assert_eq!(fake::log_text(), "[mount KEY op 1]");
    assert_eq!(calls(), "[chrome][reload /media/key][chrome][chrome]"); // the files view then: no redraw; the folder read
                                                                        // The eject: the notice
    rebuild();
    clear_calls();
    fake::log_clear();
    select_row_of(LOCAL_DISK_ROW, Some("CD"));
    app.explorer.base_dir.set(Some(format!("{cd}x").as_bytes())); // a sibling: not left
    local_machine_toggle_selected(app);
    wait_for(|| notice(app).as_deref() == Some("CD can be removed safely") && fake::log_text() == "[eject CD op 1]");
    assert_eq!(fake::log_text(), "[eject CD op 1]");
    assert!(!calls().contains("[reload"));
    assert_eq!(notice(app).as_deref(), Some("CD can be removed safely"));
    // Errors as notices, a handled one not
    rebuild();
    notice_clear(app);
    fake::set_fail(1);
    select_row_of(LOCAL_DISK_ROW, Some("KEY"));
    local_machine_toggle_selected(app); // mounted now: eject
    wait_for(|| notice(app).as_deref() == Some("Could not eject KEY: eject: target is busy"));
    assert_eq!(notice(app).as_deref(), Some("Could not eject KEY: eject: target is busy"));
    notice_clear(app);
    fake::set_fail(2);
    local_machine_toggle_selected(app);
    spin(300);
    assert_eq!(notice(app), None);
    // A disk that cannot be unmounted: its notice; the file system too
    fake::set_fail(0);
    rebuild();
    select_row_of(LOCAL_DISK_ROW, Some("File System"));
    local_machine_toggle_selected(app);
    assert_eq!(notice(app).as_deref(), Some("File System cannot be unmounted"));
}

fn mount_errors() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    let key = disk_path("key");
    fake::disk_add_volume("KEY", None, Some("/dev/sdc1"), "drive-removable-media-usb", Some(&key), true, false);
    let data = disk_path("data");
    fake::disk_add_mount("Data", Some(&data), "drive-harddisk", true, false, None);
    rebuild();
    fake::set_fail(1);
    select_row_of(LOCAL_DISK_ROW, Some("KEY"));
    local_machine_toggle_selected(app);
    wait_for(|| notice(app).as_deref() == Some("Could not mount KEY: mount: target is busy"));
    assert_eq!(notice(app).as_deref(), Some("Could not mount KEY: mount: target is busy"));
    select_row_of(LOCAL_DISK_ROW, Some("Data"));
    local_machine_toggle_selected(app);
    wait_for(|| notice(app).as_deref() == Some("Could not unmount Data: unmount: target is busy"));
    assert_eq!(notice(app).as_deref(), Some("Could not unmount Data: unmount: target is busy"));
}

fn monitor() {
    if no_display() {
        return;
    }
    setup();
    let v: *mut FakeVolume =
        fake::disk_add_volume("KEY", None, None, "drive-removable-media-usb", Some("/x"), true, false);
    rebuild();
    clear_calls();
    // A burst of signals: one redraw, 200 ms later
    for _ in 0..3 {
        fake::emit(c"volume-changed", v.cast());
    }
    spin(100);
    assert_eq!(calls(), "");
    wait_for(|| calls() == "[files]");
    assert_eq!(calls(), "[files]");
    // Not shown: no redraw
    clear_calls();
    app().explorer.view.set(SidebarView::Files);
    fake::emit(c"volume-removed", v.cast());
    spin(400);
    assert_eq!(calls(), "");
}
