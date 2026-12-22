//! The local machine in the Machines view (explorer/local_machine.rs):
//! its row, always first and outside the folders, with its disks below
//! (disk_volumes); opening its files or a disk in the explorer, mounting,
//! unmounting and ejecting a disk, a terminal on it. The view is redrawn
//! (APP_EVENT_FILES_CHANGED) when a disk comes or goes.

use crate::core::app_events::{APP_EVENT_CHROME_CHANGED, APP_EVENT_FILES_CHANGED};
use crate::core::app_types::{AppData, app_static, App};
use crate::core::disk_volumes::{disk_volume_glyph, disk_volumes_find, disk_volumes_list, DiskVolume};
use crate::core::remote_path;
use crate::explorer::explorer_row::RowObj;
use crate::explorer::file_list_nav::reload_directory;
use crate::explorer::remote_store::set_current_remote;
use crate::explorer::tree_nav::{explorer_view, tree_nav_selected_row, tree_nav_set_view, tree_nav_tree};
use crate::gettext::tr;
use crate::glib as g;
use crate::terminal::terminal::terminal_open;
use crate::theme::palette::{palette_color, PAL_FG_FAINT, PAL_FG_SUBTLE, PAL_SUCCESS};
use gtk4::gio;
use gtk4::gio::prelude::*;
use gtk4::glib;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, CStr};
use std::ptr::null_mut;
use std::rc::Rc;

pub const LOCAL_MACHINE_ROW: &CStr = c"local_machine";
pub const LOCAL_DISKS_ROW: &CStr = c"machine_disks";
const MACHINE: &str = "local_machine";
const DISKS_ROW: &str = "machine_disks";
const DISK_ROW: &str = "disk";
use crate::core::app_types::{SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_REMOTE};

thread_local! {
    /// The disks listed by the last local_machine_append_row(), the volume
    /// monitor whose changes redraw the view, and what is collapsed (for the
    /// session: both start expanded)
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static MONITOR: RefCell<Option<gio::VolumeMonitor>> = const { RefCell::new(None) };
    /// the disks listed last: the rows' (replaced at the next redraw)
    static DISKS: RefCell<Rc<Vec<DiskVolume>>> = RefCell::new(Rc::new(Vec::new()));
    static MACHINE_COLLAPSED: Cell<bool> = const { Cell::new(false) };
    static DISKS_COLLAPSED: Cell<bool> = const { Cell::new(false) };
    static CHANGED_IDLE: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
}

fn emit(app: App, event: c_int) {
    crate::core::app_events::emit(app.as_raw(), event);
}

fn notice(app: App, msg: &[u8]) {
    crate::core::app_events::notice(app.as_raw(), Some(msg), false);
}

/// A disk came, went or changed: redraw once the burst of signals is over
fn on_monitor_changed() {
    if CHANGED_IDLE.with_borrow(Option::is_some) {
        return;
    }
    let id = glib::timeout_add_local_once(std::time::Duration::from_millis(200), || {
        CHANGED_IDLE.set(None);
        let app = APP.get();
        if explorer_view(app) == Some(SIDEBAR_VIEW_REMOTE) {
            emit(app_static(app), APP_EVENT_FILES_CHANGED); // rebuilds the Machines view
        }
    });
    CHANGED_IDLE.set(Some(id));
}

fn ensure_monitor(app: App) -> gio::VolumeMonitor {
    APP.set(app.as_raw());
    if let Some(m) = MONITOR.with_borrow(Clone::clone) {
        return m;
    }
    // SAFETY: the volume monitor of GIO (or the test's), a new reference
    let monitor: gio::VolumeMonitor =
        unsafe { glib::translate::from_glib_full(crate::test_hooks::g_volume_monitor_get().cast::<gio::ffi::GVolumeMonitor>()) };
    monitor.connect_mount_added(|_, _| on_monitor_changed());
    monitor.connect_mount_removed(|_, _| on_monitor_changed());
    monitor.connect_mount_changed(|_, _| on_monitor_changed());
    monitor.connect_volume_added(|_, _| on_monitor_changed());
    monitor.connect_volume_removed(|_, _| on_monitor_changed());
    monitor.connect_volume_changed(|_, _| on_monitor_changed());
    MONITOR.set(Some(monitor.clone()));
    monitor
}

fn span(color: c_int, text: &[u8]) -> Vec<u8> {
    let mut b = format!("<span foreground=\"{}\">", palette_color(color).as_str()).into_bytes();
    b.extend_from_slice(&g::markup_escape(text));
    b.extend_from_slice(b"</span>");
    b
}

fn append_disk_row(parent: &RowObj, v: &DiskVolume) {
    let Some(row) = parent.append(DISK_ROW, v.name.to_bytes(), v.name.to_bytes(), v.id.to_bytes()) else { return };
    row.set_glyph(disk_volume_glyph(v.kind).to_bytes());
    let badge = match &v.path {
        Some(path) if *path != v.name => Some(span(PAL_FG_SUBTLE as c_int, path.to_bytes())),
        Some(_) => None,
        None => Some(span(PAL_FG_FAINT as c_int, tr("not mounted").as_bytes())),
    };
    if let Some(badge) = badge {
        row.set_badge(badge);
    }
}

/// Append the local machine row, its disks below, to parent; returns it
pub fn local_machine_append_row(parent: &RowObj, app: *mut AppData) -> Option<RowObj> {
    let app = app_static(app);
    let monitor = ensure_monitor(app);
    let disks = Rc::new(disk_volumes_list(Some(&monitor)));
    // the old list dropped here, out of the borrow
    let _old = DISKS.replace(Rc::clone(&disks));

    let host = glib::host_name();
    let row = parent.append_container(MACHINE, host.as_bytes(), host.as_bytes(), b"")?;
    row.set_glyph(b"computer");
    let this = glib::markup_escape_text(&tr("This computer").to_string_lossy());
    let user = glib::markup_escape_text(&glib::user_name().to_string_lossy());
    let subtle = palette_color(PAL_FG_SUBTLE as c_int);
    let badge = if local_machine_is_current(app.as_raw()) {
        format!("<span foreground=\"{}\" weight=\"bold\">\u{25cf} {this}</span>  <span foreground=\"{}\">({user})</span>",
                palette_color(PAL_SUCCESS as c_int).as_str(), subtle.as_str())
    } else {
        format!("<span foreground=\"{}\">{this} ({user})</span>", subtle.as_str())
    };
    row.set_badge(badge);

    let label = tr("Disks");
    if let Some(disks_row) = row.append_container(DISKS_ROW, label.as_bytes(), label.as_bytes(), b"") {
        disks_row.set_glyph(b"root");
        disks_row.set_badge(format!("<span foreground=\"{}\">{}</span>", palette_color(PAL_FG_FAINT as c_int).as_str(),
                                    disks.len()));
        for v in disks.iter() {
            append_disk_row(&disks_row, v);
        }
    }
    Some(row)
}

/// Expand the rows of the local machine below root left expanded
pub fn local_machine_restore_expanded(app: *mut AppData, root: &RowObj) {
    let Some(tree) = tree_nav_tree(app) else { return };
    let mut i = 0;
    while let Some(machine) = root.child(i) {
        i += 1;
        if !machine.is(MACHINE) || MACHINE_COLLAPSED.get() {
            continue;
        }
        tree.set_expanded(&machine, true);
        let mut j = 0;
        while let Some(group) = machine.child(j) {
            if group.is(DISKS_ROW) && !DISKS_COLLAPSED.get() {
                tree.set_expanded(&group, true);
            }
            j += 1;
        }
    }
}

/// Remember that a row of the local machine was expanded or collapsed;
/// false for other rows
pub fn local_machine_row_toggled(row: &RowObj, expanded: bool) -> bool {
    if row.is(MACHINE) {
        MACHINE_COLLAPSED.set(!expanded);
        return true;
    }
    if row.is(DISKS_ROW) {
        DISKS_COLLAPSED.set(!expanded);
        return true;
    }
    false
}

/// The local machine row is expanded
pub fn local_machine_any_expanded() -> bool {
    !MACHINE_COLLAPSED.get()
}

/// Expand or collapse all its rows (at the next redraw)
pub fn local_machine_set_expanded(expanded: bool) {
    MACHINE_COLLAPSED.set(!expanded);
    DISKS_COLLAPSED.set(!expanded);
}

/// The selected row is the local machine
pub fn local_machine_selected(app: *mut AppData) -> bool {
    tree_nav_selected_row(app).is_some_and(|r| r.is(MACHINE))
}

/// The selected row is the local machine or one of its rows
pub fn local_machine_owns_selected(app: *mut AppData) -> bool {
    tree_nav_selected_row(app).is_some_and(|r| r.is(MACHINE) || r.is(DISKS_ROW) || r.is(DISK_ROW))
}

/// The listed disk whose id is id, None when none
pub fn local_machine_disk(id: &[u8]) -> Option<DiskVolume> {
    DISKS.with_borrow(|disks| disk_volumes_find(disks, id).cloned())
}

/// The disk of the selected row, None for another row
pub fn local_machine_selected_disk(app: *mut AppData) -> Option<DiskVolume> {
    let row = tree_nav_selected_row(app).filter(|r| r.is(DISK_ROW))?;
    local_machine_disk(&row.path_bytes())
}

/// The current workspace browses the local machine (no remote machine)
pub fn local_machine_is_current(app: *mut AppData) -> bool {
    // SAFETY: NULL or the application (step 6)
    unsafe { app.as_ref().is_none_or(|a| !a.current_remote_id.is_set()) }
}

/// Make the current workspace local (no remote machine)
pub fn local_machine_make_current(app: *mut AppData) {
    if !app.is_null() {
        set_current_remote(app, None);
    }
}

/// The folder shown when it is local, else the home folder
fn local_folder(app: App) -> Vec<u8> {
    if let Some(base) = app.base_dir.get().as_deref() {
        if remote_path::locate(app.as_raw(), base).is_none() {
            return base.to_vec();
        }
    }
    g::path_bytes(&glib::home_dir()).into_owned()
}

/// Make the current workspace local and show dir in the files view
pub fn local_machine_open_dir(app: *mut AppData, dir: &[u8]) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    local_machine_make_current(app.as_raw());
    tree_nav_set_view(app.as_raw(), SIDEBAR_VIEW_FILES);
    let c = g::cstring(dir);
    // SAFETY: the application (step 6), a C string
    unsafe { reload_directory(app.as_raw(), c.as_ptr()) };
    emit(app, APP_EVENT_CHROME_CHANGED);
}

/// Make the current workspace local and show its files: the folder already
/// shown when it is local, else the home folder
pub fn local_machine_open(app: *mut AppData) {
    if !app.is_null() {
        let app = app_static(app);
        local_machine_open_dir(app.as_raw(), &local_folder(app));
    }
}

fn open_terminal_in(app: App, dir: &[u8]) {
    local_machine_make_current(app.as_raw());
    emit(app, APP_EVENT_CHROME_CHANGED);
    terminal_open(app.as_raw(), false, Some(dir));
}

/// Make the current workspace local and open a terminal there
pub fn local_machine_open_terminal(app: *mut AppData) {
    if !app.is_null() {
        let app = app_static(app);
        open_terminal_in(app, &local_folder(app));
    }
}

// ---- Disks: open, mount, unmount, eject --------------------------------

fn notice_error(format: &CStr, name: &[u8], error: &glib::Error) {
    let app = APP.get();
    if app.is_null() || error.matches(gio::IOErrorEnum::FailedHandled) {
        return;
    }
    notice(app_static(app), &g::printf_strs(format, &[name, error.message().as_bytes()]));
}

fn mount_disk(v: &DiskVolume) {
    let Some(volume) = v.volume.as_ref().filter(|_| v.can_mount) else { return };
    let op = gio::MountOperation::new();
    let name = v.name.to_bytes().to_vec();
    volume.mount(gio::MountMountFlags::NONE, Some(&op), None::<&gio::Cancellable>, glib::clone!(#[strong] volume,
                                                                                                  move |res| {
        if let Err(error) = res {
            notice_error(&tr("Could not mount %1$s: %2$s"), &name, &error);
            return;
        }
        let path = volume.get_mount().and_then(|m| m.root().path());
        let app = APP.get();
        if let (Some(path), false) = (path, app.is_null()) {
            local_machine_open_dir(app, &g::path_bytes(&path));
        }
    }));
}

/// path is dir or below it
fn path_under(path: Option<&[u8]>, dir: &[u8]) -> bool {
    let Some(p) = path else { return false };
    let sep = |c: u8| c == b'/'; // G_IS_DIR_SEPARATOR on Unix
    p.starts_with(dir) && (p.len() == dir.len() || sep(p[dir.len()]) || (!dir.is_empty() && sep(dir[dir.len() - 1])))
}

fn unmount_disk(app: App, v: &DiskVolume) {
    let Some(mount) = v.mount.as_ref().filter(|_| v.can_eject || v.can_unmount) else {
        if v.path.is_some() {
            notice(app, &g::printf_s(&tr("%s cannot be unmounted"), v.name.to_bytes()));
        }
        return;
    };
    // The explorer would keep the disk busy: leave it first
    let base = app.base_dir.get();
    let base = base.as_deref();
    if path_under(base, v.path.as_deref().map(CStr::to_bytes).unwrap_or_default()) {
        let home = g::cstring(&g::path_bytes(&glib::home_dir()));
        // SAFETY: the application (step 6), a C string
        unsafe { reload_directory(app.as_raw(), home.as_ptr()) };
    }
    let op = gio::MountOperation::new();
    let name = v.name.to_bytes().to_vec();
    if v.can_eject {
        mount.eject_with_operation(gio::MountUnmountFlags::NONE, Some(&op), None::<&gio::Cancellable>, move |res| {
            match res {
                Err(error) => notice_error(&tr("Could not eject %1$s: %2$s"), &name, &error),
                Ok(()) => {
                    let app = APP.get();
                    if !app.is_null() {
                        notice(app_static(app), &g::printf_s(&tr("%s can be removed safely"), &name));
                    }
                }
            }
        });
    } else {
        mount.unmount_with_operation(gio::MountUnmountFlags::NONE, Some(&op), None::<&gio::Cancellable>, move |res| {
            if let Err(error) = res {
                notice_error(&tr("Could not unmount %1$s: %2$s"), &name, &error);
            }
        });
    }
}

fn open_disk(app: App, v: &DiskVolume) {
    match &v.path {
        Some(path) => local_machine_open_dir(app.as_raw(), path.to_bytes()),
        None => mount_disk(v),
    }
}

/// Enter: open the files, the disk (mounted first); expand the Disks row
pub fn local_machine_activate_selected(app: *mut AppData) {
    let app = app_static(app);
    let Some(row) = tree_nav_selected_row(app.as_raw()) else { return };
    if row.is(MACHINE) {
        local_machine_open(app.as_raw());
    } else if row.is(DISKS_ROW) {
        if let Some(tree) = tree_nav_tree(app.as_raw()) {
            tree.toggle_expanded(&row);
        }
    } else if let Some(v) = local_machine_selected_disk(app.as_raw()) {
        open_disk(app, &v);
    }
}

/// c: also mount, unmount or eject a disk
pub fn local_machine_toggle_selected(app: *mut AppData) {
    let app = app_static(app);
    match local_machine_selected_disk(app.as_raw()) {
        None => local_machine_activate_selected(app.as_raw()),
        Some(v) if v.path.is_some() => unmount_disk(app, &v),
        Some(v) => mount_disk(&v),
    }
}

/// t: a terminal, in the disk for a disk
pub fn local_machine_terminal_selected(app: *mut AppData) {
    let app = app_static(app);
    match local_machine_selected_disk(app.as_raw()) {
        Some(v) => {
            if let Some(path) = &v.path {
                open_terminal_in(app, path.to_bytes());
            }
        }
        None => local_machine_open_terminal(app.as_raw()),
    }
}
