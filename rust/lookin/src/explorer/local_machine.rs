//! The local machine in the Machines view (explorer/local_machine.rs):
//! its row, always first and outside the folders, with its disks below
//! (disk_volumes); opening its files or a disk in the explorer, mounting,
//! unmounting and ejecting a disk, a terminal on it. The view is redrawn
//! (AppEvent::FilesChanged) when a disk comes or goes.

#![forbid(unsafe_code)]

use crate::core::app_events::AppEvent;
use crate::core::app_types::{App, Explorer};
use crate::core::disk_volumes::{disk_volumes_find, disk_volumes_list, DiskVolume};
use crate::core::view_modes::SidebarView;
use crate::explorer::explorer_row::RowObj;
use crate::explorer::file_list_nav::reload_directory;
use crate::explorer::remote_store::set_current_remote;
use crate::gettext::tr;
use crate::glib as g;
use crate::terminal::terminal::terminal_open;
use crate::theme::palette::{palette_color, PAL_FG_FAINT, PAL_FG_SUBTLE, PAL_SUCCESS};
use gtk4::gio;
use gtk4::gio::prelude::*;
use gtk4::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub const LOCAL_MACHINE_ROW: &str = "local_machine";
pub const LOCAL_DISKS_ROW: &str = "machine_disks";
const MACHINE: &str = "local_machine";
const DISKS_ROW: &str = "machine_disks";
const DISK_ROW: &str = "disk";

thread_local! {
    /// The disks listed by the last RowObj::append_local_machine(), the volume
    /// monitor whose changes redraw the view, and what is collapsed (for the
    /// session: both start expanded)
    static APP: Cell<Option<App>> = const { Cell::new(None) };
    static MONITOR: RefCell<Option<gio::VolumeMonitor>> = const { RefCell::new(None) };
    /// the disks listed last: the rows' (replaced at the next redraw)
    static DISKS: RefCell<Rc<Vec<DiskVolume>>> = RefCell::new(Rc::new(Vec::new()));
    static MACHINE_COLLAPSED: Cell<bool> = const { Cell::new(false) };
    static DISKS_COLLAPSED: Cell<bool> = const { Cell::new(false) };
    static CHANGED_IDLE: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
}

fn emit(app: App, event: AppEvent) {
    crate::core::app_events::emit(app, event);
}

fn notice(app: App, msg: &[u8]) {
    crate::core::app_events::notice(app, Some(msg), false);
}

/// A disk came, went or changed: redraw once the burst of signals is over
fn on_monitor_changed() {
    if CHANGED_IDLE.with_borrow(Option::is_some) {
        return;
    }
    let id = glib::timeout_add_local_once(std::time::Duration::from_millis(200), || {
        CHANGED_IDLE.set(None);
        let Some(app) = APP.get() else { return };
        if app.explorer.view() == SidebarView::Remote {
            emit(app, AppEvent::FilesChanged); // rebuilds the Machines view
        }
    });
    CHANGED_IDLE.set(Some(id));
}

fn ensure_monitor(app: App) -> gio::VolumeMonitor {
    APP.set(Some(app));
    if let Some(m) = MONITOR.with_borrow(Clone::clone) {
        return m;
    }
    let monitor = crate::test_hooks::volume_monitor();
    monitor.connect_mount_added(|_, _| on_monitor_changed());
    monitor.connect_mount_removed(|_, _| on_monitor_changed());
    monitor.connect_mount_changed(|_, _| on_monitor_changed());
    monitor.connect_volume_added(|_, _| on_monitor_changed());
    monitor.connect_volume_removed(|_, _| on_monitor_changed());
    monitor.connect_volume_changed(|_, _| on_monitor_changed());
    MONITOR.set(Some(monitor.clone()));
    monitor
}

fn span(color: i32, text: &[u8]) -> Vec<u8> {
    let mut b = format!("<span foreground=\"{}\">", palette_color(color).as_str()).into_bytes();
    b.extend_from_slice(&g::markup_escape(text));
    b.extend_from_slice(b"</span>");
    b
}

impl RowObj {
    fn append_local_disk(&self, v: &DiskVolume) {
        let Some(row) = self.append(DISK_ROW, v.name.as_bytes(), v.name.as_bytes(), &v.id) else { return };
        row.set_glyph(v.kind.glyph().as_bytes());
        let badge = match &v.path {
            Some(path) if path != v.name.as_bytes() => Some(span(PAL_FG_SUBTLE as i32, path)),
            Some(_) => None,
            None => Some(span(PAL_FG_FAINT as i32, tr("not mounted").as_bytes())),
        };
        if let Some(badge) = badge {
            row.set_badge(badge);
        }
    }

    /// Append the local machine row, its disks below, to parent; returns it
    pub fn append_local_machine(&self, app: App) -> Option<RowObj> {
        let monitor = ensure_monitor(app);
        let disks = Rc::new(disk_volumes_list(Some(&monitor)));
        // the old list dropped here, out of the borrow
        let _old = DISKS.replace(Rc::clone(&disks));

        let host = glib::host_name();
        let row = self.append_container(MACHINE, host.as_bytes(), host.as_bytes(), b"")?;
        row.set_glyph(b"computer");
        let this = glib::markup_escape_text(&tr("This computer"));
        let user = glib::markup_escape_text(&glib::user_name().to_string_lossy());
        let subtle = palette_color(PAL_FG_SUBTLE as i32);
        let badge = if app.explorer.local_machine_is_current() {
            format!(
            "<span foreground=\"{}\" weight=\"bold\">\u{25cf} {this}</span>  <span foreground=\"{}\">({user})</span>",
            palette_color(PAL_SUCCESS as i32).as_str(),
            subtle.as_str()
        )
        } else {
            format!("<span foreground=\"{}\">{this} ({user})</span>", subtle.as_str())
        };
        row.set_badge(badge);

        let label = tr("Disks");
        if let Some(disks_row) = row.append_container(DISKS_ROW, label.as_bytes(), label.as_bytes(), b"") {
            disks_row.set_glyph(b"root");
            disks_row.set_badge(format!(
                "<span foreground=\"{}\">{}</span>",
                palette_color(PAL_FG_FAINT as i32).as_str(),
                disks.len()
            ));
            for v in disks.iter() {
                disks_row.append_local_disk(v);
            }
        }
        Some(row)
    }
}

impl Explorer {
    /// Expand the rows of the local machine below root left expanded
    pub fn local_machine_restore_expanded(&self, root: &RowObj) {
        let Some(tree) = self.tree() else { return };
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
}

impl RowObj {
    /// Remember that a row of the local machine was expanded or collapsed;
    /// false for other rows
    pub fn local_machine_row_toggled(&self, expanded: bool) -> bool {
        if self.is(MACHINE) {
            MACHINE_COLLAPSED.set(!expanded);
            return true;
        }
        if self.is(DISKS_ROW) {
            DISKS_COLLAPSED.set(!expanded);
            return true;
        }
        false
    }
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

impl Explorer {
    /// The selected row is the local machine
    pub fn local_machine_selected(&self) -> bool {
        self.selected_row().is_some_and(|r| r.is(MACHINE))
    }

    /// The selected row is the local machine or one of its rows
    pub fn local_machine_owns_selected(&self) -> bool {
        self.selected_row().is_some_and(|r| r.is(MACHINE) || r.is(DISKS_ROW) || r.is(DISK_ROW))
    }
}

/// The listed disk whose id is id, None when none
pub fn local_machine_disk(id: &[u8]) -> Option<DiskVolume> {
    DISKS.with_borrow(|disks| disk_volumes_find(disks, id).cloned())
}

impl Explorer {
    /// The disk of the selected row, None for another row
    pub fn local_machine_selected_disk(&self) -> Option<DiskVolume> {
        let row = self.selected_row().filter(|r| r.is(DISK_ROW))?;
        local_machine_disk(&row.path_bytes())
    }

    /// The current workspace browses the local machine (no remote machine)
    pub fn local_machine_is_current(&self) -> bool {
        !self.remote_id.is_set()
    }
}

/// Make the current workspace local (no remote machine)
pub fn local_machine_make_current(app: App) {
    set_current_remote(app, None);
}

impl Explorer {
    /// The folder shown when it is local, else the home folder
    fn local_folder(&self) -> Vec<u8> {
        if let Some(base) = self.base_dir.get().as_deref() {
            if self.locate(base).is_none() {
                return base.to_vec();
            }
        }
        g::path_bytes(&glib::home_dir()).into_owned()
    }
}

/// Make the current workspace local and show dir in the files view
pub fn local_machine_open_dir(app: App, dir: &[u8]) {
    local_machine_make_current(app);
    app.explorer.set_view(SidebarView::Files);
    reload_directory(app, dir);
    emit(app, AppEvent::ChromeChanged);
}

/// Make the current workspace local and show its files: the folder already
/// shown when it is local, else the home folder
pub fn local_machine_open(app: App) {
    local_machine_open_dir(app, &app.explorer.local_folder());
}

fn open_terminal_in(app: App, dir: &[u8]) {
    local_machine_make_current(app);
    emit(app, AppEvent::ChromeChanged);
    terminal_open(app, false, Some(dir));
}

/// Make the current workspace local and open a terminal there
pub fn local_machine_open_terminal(app: App) {
    open_terminal_in(app, &app.explorer.local_folder());
}

// ---- Disks: open, mount, unmount, eject --------------------------------

fn notice_error(format: &str, name: &[u8], error: &glib::Error) {
    let Some(app) = APP.get() else { return };
    if error.matches(gio::IOErrorEnum::FailedHandled) {
        return;
    }
    notice(app, &g::printf_strs(format, &[name, error.message().as_bytes()]));
}

impl DiskVolume {
    fn mount(&self) {
        let Some(volume) = self.volume.as_ref().filter(|_| self.can_mount) else { return };
        let op = gio::MountOperation::new();
        let name = self.name.as_bytes().to_vec();
        volume.mount(
            gio::MountMountFlags::NONE,
            Some(&op),
            None::<&gio::Cancellable>,
            glib::clone!(
                #[strong]
                volume,
                move |res| {
                    if let Err(error) = res {
                        notice_error(&tr("Could not mount %1$s: %2$s"), &name, &error);
                        return;
                    }
                    let path = volume.get_mount().and_then(|m| m.root().path());
                    if let (Some(path), Some(app)) = (path, APP.get()) {
                        local_machine_open_dir(app, &g::path_bytes(&path));
                    }
                }
            ),
        );
    }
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
            notice(app, &g::printf_s(&tr("%s cannot be unmounted"), v.name.as_bytes()));
        }
        return;
    };
    // The explorer would keep the disk busy: leave it first
    let base = app.explorer.base_dir.get();
    let base = base.as_deref();
    if path_under(base, v.path.as_deref().unwrap_or_default()) {
        reload_directory(app, &g::path_bytes(&glib::home_dir()));
    }
    let op = gio::MountOperation::new();
    let name = v.name.as_bytes().to_vec();
    if v.can_eject {
        mount.eject_with_operation(gio::MountUnmountFlags::NONE, Some(&op), None::<&gio::Cancellable>, move |res| {
            match res {
                Err(error) => notice_error(&tr("Could not eject %1$s: %2$s"), &name, &error),
                Ok(()) => {
                    if let Some(app) = APP.get() {
                        notice(app, &g::printf_s(&tr("%s can be removed safely"), &name));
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
        Some(path) => local_machine_open_dir(app, path),
        None => v.mount(),
    }
}

/// Enter: open the files, the disk (mounted first); expand the Disks row
pub fn local_machine_activate_selected(app: App) {
    let Some(row) = app.explorer.selected_row() else { return };
    if row.is(MACHINE) {
        local_machine_open(app);
    } else if row.is(DISKS_ROW) {
        if let Some(tree) = app.explorer.tree() {
            tree.toggle_expanded(&row);
        }
    } else if let Some(v) = app.explorer.local_machine_selected_disk() {
        open_disk(app, &v);
    }
}

/// c: also mount, unmount or eject a disk
pub fn local_machine_toggle_selected(app: App) {
    match app.explorer.local_machine_selected_disk() {
        None => local_machine_activate_selected(app),
        Some(v) if v.path.is_some() => unmount_disk(app, &v),
        Some(v) => v.mount(),
    }
}

/// t: a terminal, in the disk for a disk
pub fn local_machine_terminal_selected(app: App) {
    match app.explorer.local_machine_selected_disk() {
        Some(v) => {
            if let Some(path) = &v.path {
                open_terminal_in(app, path);
            }
        }
        None => local_machine_open_terminal(app),
    }
}
