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

use crate::support::display::no_display;
use crate::support::fake_volumes::{self as fake, FakeVolume};
use crate::support::{borrowed, cstr, iterate, setenv, terminal_spy, tmp_dir, Suite};
use gtk4::ffi as g;
use lookin::core::app_events::{app_events_subscribe, app_notice, app_notice_get, APP_EVENT_CHROME_CHANGED, APP_EVENT_FILES_CHANGED};
use lookin::core::app_types::AppData;
use lookin::explorer::explorer_row::{explorer_row_child, explorer_row_is, explorer_row_n_children, explorer_row_remove_children, ExplorerRow};
use lookin::explorer::explorer_tree::{
    explorer_tree_get_root, explorer_tree_get_widget, explorer_tree_is_expanded, explorer_tree_new, explorer_tree_select,
    explorer_tree_unselect_all, Tree,
};
use lookin::explorer::file_list_nav::cancel_listing_scans;
use lookin::explorer::local_machine::*;
use lookin::explorer::remote_store::{remote_machine_add, RemoteMachine};
use lookin::preview::preview_state::{preview_state_path, preview_state_set_file};
use std::cell::{Cell, RefCell};
use std::ffi::c_char;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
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
const LOCAL_DISK_ROW: &std::ffi::CStr = c"disk";
use lookin::core::app_types::{SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_REMOTE};

/// The file put in the preview: its loss tells a reload
const MARK: &std::ffi::CStr = c"/lmtest-mark";

thread_local! {
    static HOME: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static TREE: Cell<Tree> = const { Cell::new(null_mut()) };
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

fn app() -> *mut AppData {
    APP.get()
}

fn tree() -> Tree {
    TREE.get()
}

fn calls() -> String {
    CALLS.with_borrow(String::clone)
}

fn push(s: &str) {
    CALLS.with_borrow_mut(|c| c.push_str(s));
}

fn home_dir() -> String {
    // SAFETY: GLib's home folder, a static string
    unsafe { borrowed(glib::ffi::g_get_home_dir()) }.unwrap().to_string()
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
fn note_reload(app: *mut AppData) {
    // SAFETY: the suite's AppData
    unsafe {
        if preview_state_path(app).is_null() {
            let base = borrowed((*app).base_dir).map(rel).unwrap_or_else(|| "(null)".into());
            push(&format!("[reload {base}]"));
            preview_state_set_file(app, MARK.as_ptr(), c"mark".as_ptr());
        }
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

unsafe extern "C" fn on_chrome(app: *mut AppData) {
    note_reload(app);
    push("[chrome]");
}

unsafe extern "C" fn on_files(app: *mut AppData) {
    note_reload(app);
    push("[files]");
}

fn disk_path(name: &str) -> String {
    format!("{}/media/{name}", home_dir())
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// Spin until cond holds, up to 10 s: the fake disk operations and the
/// redraw timer run late on a loaded machine
fn wait_for(mut cond: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !cond() && Instant::now() < end {
        spin(10);
    }
}

fn notice() -> Option<String> {
    // SAFETY: the suite's AppData; the notice is kept by app_events
    unsafe { borrowed(app_notice_get(app(), null_mut(), null_mut())).map(str::to_string) }
}

fn notice_clear() {
    // SAFETY: the suite's AppData
    unsafe { app_notice(app(), null(), 0) };
}

fn set_str(field: &mut *mut c_char, value: Option<&str>) {
    // SAFETY: the field holds NULL or a g_malloc'd string
    unsafe {
        glib::ffi::g_free((*field).cast());
        *field = value.map_or(null_mut(), |v| glib::ffi::g_strdup(cstr(v).as_ptr()));
    }
}

fn setup() {
    // SAFETY: the suite's objects, made once, on the main thread
    unsafe {
        if app().is_null() {
            let app = glib::ffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
            APP.set(app);
            app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(on_chrome));
            app_events_subscribe(app, APP_EVENT_FILES_CHANGED, Some(on_files));
            let rm = glib::ffi::g_malloc0(std::mem::size_of::<RemoteMachine>()) as *mut RemoteMachine;
            set_str(&mut (*rm).id, Some("rem_1"));
            set_str(&mut (*rm).name, Some("m1"));
            set_str(&mut (*rm).host, Some("h1"));
            set_str(&mut (*rm).remote_path, Some("/home/u"));
            set_str(&mut (*rm).mount_point, Some("/virtual/m1"));
            (*rm).is_connected = 1;
            remote_machine_add(app, rm);
            let tree = explorer_tree_new();
            TREE.set(tree);
            let scroll = g::gtk_scrolled_window_new();
            g::gtk_scrolled_window_set_child(scroll.cast(), explorer_tree_get_widget(tree).cast());
            let win = g::gtk_window_new();
            g::gtk_window_set_child(win.cast(), scroll);
            g::gtk_window_present(win.cast());
            (*app).tree = tree;
            (*app).text_view = glib::gobject_ffi::g_object_ref_sink(g::gtk_text_view_new().cast()).cast();
            (*app).buffer = g::gtk_text_view_get_buffer((*app).text_view.cast()).cast();
            (*app).expanded_paths =
                glib::ffi::g_hash_table_new_full(Some(glib::ffi::g_str_hash), Some(glib::ffi::g_str_equal), Some(glib::ffi::g_free), None);
            (*app).num_workspaces = 1;
            terminal_spy::setup(app);
        }
        let app = app();
        fake::disk_clear();
        explorer_row_remove_children(explorer_tree_get_root(tree()));
        set_str(&mut (*app).base_dir, None);
        set_str(&mut (*app).current_remote_id, None);
        (*app).sidebar_view = SIDEBAR_VIEW_REMOTE;
        (*app).num_workspaces = 1;
        (*app).current_ws = 0;
        set_str(&mut (*app).workspaces[0].remote_id, None);
        notice_clear();
        local_machine_set_expanded(1);
        clear_calls();
    }
}

/// The rows below row: "type name [badge] {" children "}"
unsafe fn rows_text(s: &mut String, row: *mut ExplorerRow) {
    unsafe {
        let host = borrowed(glib::ffi::g_get_host_name()).unwrap();
        let user = borrowed(glib::ffi::g_get_user_name()).unwrap();
        for i in 0..explorer_row_n_children(row) {
            let c = explorer_row_child(row, i);
            let name = borrowed((*c).name).unwrap_or("(null)");
            let shown = if name == host { "<host>".to_string() } else { rel(name) };
            s.push_str(&format!(" {} {}", borrowed((*c).type_).unwrap(), shown));
            if let Some(badge) = borrowed((*c).badge).filter(|b| !b.is_empty()) {
                let mut plain: *mut c_char = null_mut();
                let b = cstr(badge);
                gtk4::pango::ffi::pango_parse_markup(b.as_ptr(), -1, 0, null_mut(), &mut plain, null_mut(), null_mut());
                let plain = crate::support::owned(plain).unwrap();
                s.push_str(&format!(" [{}]", rel(&plain.replace(user, "<user>"))));
            }
            if explorer_row_n_children(c) > 0 {
                s.push_str(if explorer_tree_is_expanded(tree(), c) != 0 { " +{" } else { " -{" });
                rows_text(s, c);
                s.push_str(" }");
            }
        }
    }
}

fn rebuild() -> String {
    // SAFETY: the suite's tree and AppData
    unsafe {
        let root = explorer_tree_get_root(tree());
        explorer_row_remove_children(root);
        let row = local_machine_append_row(root, app());
        assert!(!row.is_null());
        local_machine_restore_expanded(app(), root);
        let mut s = String::new();
        rows_text(&mut s, root);
        s
    }
}

fn find(kind: &std::ffi::CStr, name: Option<&str>) -> *mut ExplorerRow {
    // SAFETY: the rows of the suite's tree
    unsafe {
        let mut stack = vec![explorer_tree_get_root(tree())];
        while let Some(r) = stack.pop() {
            for i in 0..explorer_row_n_children(r) {
                let c = explorer_row_child(r, i);
                if explorer_row_is(c, kind.as_ptr()) != 0 && (name.is_none() || borrowed((*c).name) == name) {
                    return c;
                }
                stack.push(c);
            }
        }
    }
    panic!("no row {kind:?} {name:?}");
}

fn select_row_of(kind: &std::ffi::CStr, name: Option<&str>) {
    // SAFETY: a row of the suite's tree
    assert!(unsafe { explorer_tree_select(tree(), find(kind, name)) } != 0);
}

fn disk_name(v: *const lookin::core::disk_volumes::DiskVolume) -> Option<String> {
    // SAFETY: NULL or a DiskVolume of local_machine
    unsafe { v.as_ref() }.map(|v| v.name.to_str().unwrap().to_string())
}

fn disk(id: Option<&str>) -> Option<String> {
    let c = id.map(cstr);
    // SAFETY: NULL or a C string
    disk_name(unsafe { local_machine_disk(c.as_ref().map_or(null(), |c| c.as_ptr())) })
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
    // SAFETY: the suite's AppData
    unsafe {
        set_str(&mut (*app()).current_remote_id, Some("rem_1"));
        assert_eq!(local_machine_is_current(app()), 0);
    }
    assert!(rebuild().starts_with(" local_machine <host> [This computer (<user>)] +{"));
    // SAFETY: NULL is allowed
    unsafe {
        assert!(local_machine_is_current(null_mut()) != 0);
        assert!(local_machine_append_row(null_mut(), app()).is_null());
    }
    // The disks found by id
    assert_eq!(disk(Some(&data)).as_deref(), Some("Data"));
    assert_eq!(disk(Some("volume:12-34")).as_deref(), Some("KEY"));
    assert_eq!(disk(Some("volume:nope")), None);
    assert_eq!(disk(None), None);
}

fn toggled(kind: &std::ffi::CStr, expanded: bool) -> bool {
    // SAFETY: a row of the suite's tree
    unsafe { local_machine_row_toggled(find(kind, None), expanded.into()) != 0 }
}

fn expanded() {
    if no_display() {
        return;
    }
    setup();
    assert!(rebuild().contains("local_machine <host> [● This computer  (<user>)] +{ machine_disks Disks [1] +{"));
    assert!(local_machine_any_expanded() != 0);
    // Disks collapsed: kept at the next redraw
    assert!(toggled(LOCAL_DISKS_ROW as &std::ffi::CStr, false));
    assert!(rebuild().contains("+{ machine_disks Disks [1] -{"));
    assert!(local_machine_any_expanded() != 0);
    // The machine collapsed
    assert!(toggled(LOCAL_MACHINE_ROW as &std::ffi::CStr, false));
    assert_eq!(local_machine_any_expanded(), 0);
    assert!(rebuild().contains("(<user>)] -{"));
    // Another row: not the module's
    assert!(!toggled(LOCAL_DISK_ROW, true));
    // SAFETY: NULL is allowed
    assert_eq!(unsafe { local_machine_row_toggled(null_mut(), 1) }, 0);
    local_machine_set_expanded(1);
    assert!(rebuild().contains("+{ machine_disks Disks [1] +{"));
    local_machine_set_expanded(0);
    assert!(rebuild().contains("(<user>)] -{ machine_disks Disks [1] -{"));
    // Then the machine expanded alone: its Disks row stays collapsed
    assert!(toggled(LOCAL_MACHINE_ROW as &std::ffi::CStr, true));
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
    // SAFETY: the suite's AppData and tree; NULL is allowed
    unsafe {
        select_row_of(LOCAL_MACHINE_ROW as &std::ffi::CStr, None);
        assert!(local_machine_selected(app()) != 0);
        assert!(local_machine_owns_selected(app()) != 0);
        assert!(local_machine_selected_disk(app()).is_null());
        select_row_of(LOCAL_DISKS_ROW as &std::ffi::CStr, None);
        assert_eq!(local_machine_selected(app()), 0);
        assert!(local_machine_owns_selected(app()) != 0);
        select_row_of(LOCAL_DISK_ROW, Some("Data"));
        assert!(local_machine_owns_selected(app()) != 0);
        assert_eq!((*local_machine_selected_disk(app())).path.as_deref().and_then(|p| p.to_str().ok()), Some(data.as_str()));
        explorer_tree_unselect_all(tree());
        assert_eq!(local_machine_owns_selected(app()), 0);
        assert_eq!(local_machine_selected(null_mut()), 0);
        assert_eq!(local_machine_owns_selected(null_mut()), 0);
        assert!(local_machine_selected_disk(null_mut()).is_null());
    }
}

fn open() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    // SAFETY: the suite's AppData and tree; NULL is allowed
    unsafe {
        // A remote folder shown: the home folder opened, the workspace made local
        set_str(&mut (*app).base_dir, Some("/virtual/m1/src"));
        set_str(&mut (*app).current_remote_id, Some("rem_1"));
        set_str(&mut (*app).workspaces[0].remote_id, Some("rem_1"));
        (*app).sidebar_view = SIDEBAR_VIEW_REMOTE;
        local_machine_open(app);
        cancel_listing_scans(app);
        assert_eq!(calls(), "[chrome][reload ][chrome]"); // the reload's, then the view's
        assert!((*app).current_remote_id.is_null());
        assert!((*app).workspaces[0].remote_id.is_null());
        assert_eq!((*app).sidebar_view, SIDEBAR_VIEW_FILES);
        // A local folder shown: kept
        clear_calls();
        set_str(&mut (*app).base_dir, Some(&format!("{}/work", home_dir())));
        local_machine_open_terminal(app);
        took_terminal();
        assert_eq!(calls(), "[chrome][chrome][terminal /work]"); // the module's, the terminal's
        clear_calls();
        local_machine_open_dir(app, null());
        local_machine_open(null_mut());
        local_machine_open_terminal(null_mut());
        local_machine_make_current(null_mut());
        assert_eq!(calls(), "");
        // A workspace index out of range is left alone
        (*app).current_ws = 3;
        set_str(&mut (*app).current_remote_id, Some("rem_1"));
        local_machine_make_current(app);
        assert!((*app).current_remote_id.is_null());
        // The keys on the machine row: its files, its terminal
        rebuild();
        select_row_of(LOCAL_MACHINE_ROW as &std::ffi::CStr, None);
        local_machine_activate_selected(app);
        (*app).current_ws = 0; // (a terminal goes to the workspace shown)
        local_machine_terminal_selected(app);
        (*app).current_ws = 3;
        local_machine_toggle_selected(app); // not a disk: as Enter
        cancel_listing_scans(app);
        took_terminal();
        assert_eq!(calls(), "[chrome][reload /work][chrome][chrome][chrome][chrome][reload /work][chrome][terminal /work]");
        // Enter on Disks expands or collapses it
        let disks = find(LOCAL_DISKS_ROW as &std::ffi::CStr, None);
        assert!(explorer_tree_is_expanded(tree(), disks) != 0);
        select_row_of(LOCAL_DISKS_ROW as &std::ffi::CStr, None);
        local_machine_activate_selected(app);
        assert_eq!(explorer_tree_is_expanded(tree(), disks), 0);
    }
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
    // SAFETY: the suite's AppData and tree
    unsafe {
        // A mounted disk opens; its terminal opens in it
        select_row_of(LOCAL_DISK_ROW, Some("Data"));
        local_machine_activate_selected(app);
        cancel_listing_scans(app);
        local_machine_terminal_selected(app);
        took_terminal();
        assert_eq!(calls(), "[chrome][reload /media/data][chrome][chrome][chrome][terminal /media/data]");
        // Unmounted: the explorer leaves it first
        clear_calls();
        set_str(&mut (*app).base_dir, Some(&format!("{data}/sub")));
        (*app).sidebar_view = SIDEBAR_VIEW_REMOTE; // the Machines view: redrawn once it is gone
        local_machine_toggle_selected(app);
        cancel_listing_scans(app);
        wait_for(|| calls() == "[chrome][reload ][files]" && fake::log_text() == "[unmount Data op 1]");
        assert_eq!(calls(), "[chrome][reload ][files]");
        assert_eq!(fake::log_text(), "[unmount Data op 1]");
        assert_eq!(notice(), None);
        // A volume mounts, then opens; no terminal while not mounted
        rebuild();
        clear_calls();
        fake::log_clear();
        select_row_of(LOCAL_DISK_ROW, Some("KEY"));
        local_machine_terminal_selected(app);
        assert_eq!(calls(), "");
        local_machine_activate_selected(app);
        wait_for(|| calls() == "[chrome][reload /media/key][chrome][chrome]" && fake::log_text() == "[mount KEY op 1]");
        cancel_listing_scans(app);
        assert_eq!(fake::log_text(), "[mount KEY op 1]");
        assert_eq!(calls(), "[chrome][reload /media/key][chrome][chrome]"); // the files view then: no redraw; the folder read
        // The eject: the notice
        rebuild();
        clear_calls();
        fake::log_clear();
        select_row_of(LOCAL_DISK_ROW, Some("CD"));
        set_str(&mut (*app).base_dir, Some(&format!("{cd}x"))); // a sibling: not left
        local_machine_toggle_selected(app);
        wait_for(|| notice().as_deref() == Some("CD can be removed safely") && fake::log_text() == "[eject CD op 1]");
        assert_eq!(fake::log_text(), "[eject CD op 1]");
        assert!(!calls().contains("[reload"));
        assert_eq!(notice().as_deref(), Some("CD can be removed safely"));
        // Errors as notices, a handled one not
        rebuild();
        notice_clear();
        fake::set_fail(1);
        select_row_of(LOCAL_DISK_ROW, Some("KEY"));
        local_machine_toggle_selected(app); // mounted now: eject
        wait_for(|| notice().as_deref() == Some("Could not eject KEY: eject: target is busy"));
        assert_eq!(notice().as_deref(), Some("Could not eject KEY: eject: target is busy"));
        notice_clear();
        fake::set_fail(2);
        local_machine_toggle_selected(app);
        spin(300);
        assert_eq!(notice(), None);
        // A disk that cannot be unmounted: its notice; the file system too
        fake::set_fail(0);
        rebuild();
        select_row_of(LOCAL_DISK_ROW, Some("File System"));
        local_machine_toggle_selected(app);
        assert_eq!(notice().as_deref(), Some("File System cannot be unmounted"));
    }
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
    // SAFETY: the suite's AppData and tree
    unsafe {
        select_row_of(LOCAL_DISK_ROW, Some("KEY"));
        local_machine_toggle_selected(app);
        wait_for(|| notice().as_deref() == Some("Could not mount KEY: mount: target is busy"));
        assert_eq!(notice().as_deref(), Some("Could not mount KEY: mount: target is busy"));
        select_row_of(LOCAL_DISK_ROW, Some("Data"));
        local_machine_toggle_selected(app);
        wait_for(|| notice().as_deref() == Some("Could not unmount Data: unmount: target is busy"));
        assert_eq!(notice().as_deref(), Some("Could not unmount Data: unmount: target is busy"));
    }
}

fn monitor() {
    if no_display() {
        return;
    }
    setup();
    let v: *mut FakeVolume = fake::disk_add_volume("KEY", None, None, "drive-removable-media-usb", Some("/x"), true, false);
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
    // SAFETY: the suite's AppData
    unsafe { (*app()).sidebar_view = SIDEBAR_VIEW_FILES };
    fake::emit(c"volume-removed", v.cast());
    spin(400);
    assert_eq!(calls(), "");
}
