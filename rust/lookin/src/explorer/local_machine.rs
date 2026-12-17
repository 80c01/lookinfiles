//! The local machine in the Machines view (src/explorer/local_machine.h):
//! its row, always first and outside the folders, with its disks below
//! (disk_volumes); opening its files or a disk in the explorer, mounting,
//! unmounting and ejecting a disk, a terminal on it. The view is redrawn
//! (APP_EVENT_FILES_CHANGED) when a disk comes or goes.

use crate::explorer::file_list_nav::reload_directory;
use crate::terminal::terminal::terminal_open;
use crate::core::app_events::{app_emit, app_notice, APP_EVENT_CHROME_CHANGED, APP_EVENT_FILES_CHANGED};
use crate::core::app_types::AppData;
use crate::core::disk_volumes::{disk_volume_glyph, disk_volumes_find, disk_volumes_list, DiskVolume};
use crate::core::remote_path::remote_path_locate;
use crate::explorer::explorer_row::{
    explorer_row_append, explorer_row_append_container, explorer_row_child, explorer_row_is, explorer_row_n_children,
    explorer_row_set_badge, explorer_row_set_glyph, ExplorerRow,
};
use crate::explorer::explorer_tree::{explorer_tree_set_expanded, explorer_tree_toggle_expanded};
use crate::explorer::tree_nav::{explorer_set_view, tree_nav_selected};
use crate::gettext::tr;
use crate::glib::{Gboolean, GPtrArray, MainThreadCell, FALSE, TRUE};
use crate::theme::palette::{palette_color, PAL_FG_FAINT, PAL_FG_SUBTLE, PAL_SUCCESS};
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Row = *mut ExplorerRow;

const LOCAL_MACHINE_ROW: &CStr = c"local_machine";
const LOCAL_DISKS_ROW: &CStr = c"machine_disks";
const LOCAL_DISK_ROW: &CStr = c"disk";
/// SIDEBAR_VIEW_FILES / SIDEBAR_VIEW_REMOTE (app_types.h)
const SIDEBAR_VIEW_FILES: c_int = 0;
const SIDEBAR_VIEW_REMOTE: c_int = 3;

/// The disks listed by the last local_machine_append_row(), the volume
/// monitor whose changes redraw the view, and what is collapsed (for the
/// session: both start expanded)
struct Lm {
    app: *mut AppData,
    monitor: *mut gio::GVolumeMonitor,
    disks: *mut GPtrArray,
    machine_collapsed: bool,
    disks_collapsed: bool,
    changed_idle: c_uint,
}

static LM: MainThreadCell<Lm> = MainThreadCell(std::cell::UnsafeCell::new(Lm {
    app: null_mut(),
    monitor: null_mut(),
    disks: null_mut(),
    machine_collapsed: false,
    disks_collapsed: false,
    changed_idle: 0,
}));

unsafe fn lm() -> &'static mut Lm {
    &mut *LM.0.get()
}

unsafe fn is(row: Row, kind: &CStr) -> bool {
    explorer_row_is(row, kind.as_ptr()) != FALSE
}

unsafe extern "C" fn on_changed_idle(_data: *mut c_void) -> Gboolean {
    let lm = lm();
    lm.changed_idle = 0;
    if !lm.app.is_null() && (*lm.app).sidebar_view == SIDEBAR_VIEW_REMOTE {
        app_emit(lm.app, APP_EVENT_FILES_CHANGED); // rebuilds the Machines view
    }
    gffi::G_SOURCE_REMOVE
}

/// A disk came, went or changed: redraw once the burst of signals is over
unsafe extern "C" fn on_monitor_changed(_monitor: *mut c_void, _object: *mut c_void, _data: *mut c_void) {
    let lm = lm();
    if lm.changed_idle == 0 {
        lm.changed_idle = gffi::g_timeout_add(200, Some(on_changed_idle), null_mut());
    }
}

unsafe fn ensure_monitor(app: *mut AppData) {
    let lm = lm();
    lm.app = app;
    if !lm.monitor.is_null() {
        return;
    }
    lm.monitor = crate::test_hooks::g_volume_monitor_get().cast();
    for signal in [c"mount-added", c"mount-removed", c"mount-changed", c"volume-added", c"volume-removed", c"volume-changed"] {
        let handler = std::mem::transmute::<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void), unsafe extern "C" fn()>(
            on_monitor_changed,
        );
        gobject::g_signal_connect_data(lm.monitor.cast(), signal.as_ptr(), Some(handler), null_mut(), None, 0);
    }
}

unsafe fn append_disk_row(parent: Row, v: *const DiskVolume) {
    let row = explorer_row_append(parent, LOCAL_DISK_ROW.as_ptr(), (*v).name, (*v).name, (*v).id);
    explorer_row_set_glyph(row, disk_volume_glyph((*v).kind));
    let mut badge = null_mut();
    if (*v).path.is_null() {
        badge = gffi::g_markup_printf_escaped(c"<span foreground=\"%s\">%s</span>".as_ptr(),
                                              palette_color(PAL_FG_FAINT as c_int), tr("not mounted").as_ptr());
    } else if gffi::g_strcmp0((*v).path, (*v).name) != 0 {
        badge = gffi::g_markup_printf_escaped(c"<span foreground=\"%s\">%s</span>".as_ptr(),
                                              palette_color(PAL_FG_SUBTLE as c_int), (*v).path);
    }
    if !badge.is_null() {
        explorer_row_set_badge(row, badge);
        gffi::g_free(badge.cast());
    }
}

/// Append the local machine row, its disks below, to parent; returns it
///
/// # Safety
/// `parent` NULL or a row, `app` the application.
#[no_mangle]
pub unsafe extern "C" fn local_machine_append_row(parent: Row, app: *mut AppData) -> Row {
    if parent.is_null() {
        return null_mut();
    }
    ensure_monitor(app);
    let lm = lm();
    if !lm.disks.is_null() {
        crate::glib::g_ptr_array_unref(std::mem::replace(&mut lm.disks, null_mut()));
    }
    lm.disks = disk_volumes_list(lm.monitor.cast());

    let host = gffi::g_get_host_name();
    let row = explorer_row_append_container(parent, LOCAL_MACHINE_ROW.as_ptr(), host, host, c"".as_ptr());
    explorer_row_set_glyph(row, c"computer".as_ptr());
    let this = tr("This computer");
    let badge = if local_machine_is_current(app) != FALSE {
        gffi::g_markup_printf_escaped(
            c"<span foreground=\"%s\" weight=\"bold\">\xe2\x97\x8f %s</span>  <span foreground=\"%s\">(%s)</span>".as_ptr(),
            palette_color(PAL_SUCCESS as c_int), this.as_ptr(), palette_color(PAL_FG_SUBTLE as c_int),
            gffi::g_get_user_name())
    } else {
        gffi::g_markup_printf_escaped(c"<span foreground=\"%s\">%s (%s)</span>".as_ptr(),
                                      palette_color(PAL_FG_SUBTLE as c_int), this.as_ptr(), gffi::g_get_user_name())
    };
    explorer_row_set_badge(row, badge);
    gffi::g_free(badge.cast());

    let label = tr("Disks");
    let disks = explorer_row_append_container(row, LOCAL_DISKS_ROW.as_ptr(), label.as_ptr(), label.as_ptr(), c"".as_ptr());
    explorer_row_set_glyph(disks, c"root".as_ptr());
    let count = gffi::g_strdup_printf(c"<span foreground=\"%s\">%u</span>".as_ptr(), palette_color(PAL_FG_FAINT as c_int),
                                      (*lm.disks).len);
    explorer_row_set_badge(disks, count);
    gffi::g_free(count.cast());
    for &v in crate::glib::ptr_array_items::<DiskVolume>(lm.disks) {
        append_disk_row(disks, v);
    }
    row
}

/// Expand the rows of the local machine below root left expanded
///
/// # Safety
/// `app` NULL or the application, `root` NULL or a row.
#[no_mangle]
pub unsafe extern "C" fn local_machine_restore_expanded(app: *mut AppData, root: Row) {
    if app.is_null() || (*app).tree.is_null() || root.is_null() {
        return;
    }
    let lm = lm();
    for i in 0..explorer_row_n_children(root) {
        let machine = explorer_row_child(root, i);
        if !is(machine, LOCAL_MACHINE_ROW) || lm.machine_collapsed {
            continue;
        }
        explorer_tree_set_expanded((*app).tree, machine, TRUE);
        for j in 0..explorer_row_n_children(machine) {
            let group = explorer_row_child(machine, j);
            if is(group, LOCAL_DISKS_ROW) && !lm.disks_collapsed {
                explorer_tree_set_expanded((*app).tree, group, TRUE);
            }
        }
    }
}

/// Remember that a row of the local machine was expanded or collapsed;
/// FALSE for other rows
///
/// # Safety
/// `row` NULL or a row.
#[no_mangle]
pub unsafe extern "C" fn local_machine_row_toggled(row: Row, expanded: Gboolean) -> Gboolean {
    if is(row, LOCAL_MACHINE_ROW) {
        lm().machine_collapsed = expanded == FALSE;
        return TRUE;
    }
    if is(row, LOCAL_DISKS_ROW) {
        lm().disks_collapsed = expanded == FALSE;
        return TRUE;
    }
    FALSE
}

/// The local machine row is expanded
#[no_mangle]
pub extern "C" fn local_machine_any_expanded() -> Gboolean {
    // SAFETY: main thread
    unsafe { (!lm().machine_collapsed) as Gboolean }
}

/// Expand or collapse all its rows (at the next redraw)
#[no_mangle]
pub extern "C" fn local_machine_set_expanded(expanded: Gboolean) {
    // SAFETY: main thread
    unsafe {
        lm().machine_collapsed = expanded == FALSE;
        lm().disks_collapsed = expanded == FALSE;
    }
}

/// The selected row is the local machine
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn local_machine_selected(app: *mut AppData) -> Gboolean {
    (!app.is_null() && is(tree_nav_selected(app), LOCAL_MACHINE_ROW)) as Gboolean
}

unsafe fn selected(app: *mut AppData) -> Row {
    if app.is_null() {
        null_mut()
    } else {
        tree_nav_selected(app)
    }
}

/// The selected row is the local machine or one of its rows
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn local_machine_owns_selected(app: *mut AppData) -> Gboolean {
    let row = selected(app);
    (is(row, LOCAL_MACHINE_ROW) || is(row, LOCAL_DISKS_ROW) || is(row, LOCAL_DISK_ROW)) as Gboolean
}

/// The listed disk whose id is id, NULL when none (borrowed)
///
/// # Safety
/// `id` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn local_machine_disk(id: *const c_char) -> *const DiskVolume {
    disk_volumes_find(lm().disks, id)
}

/// The disk of the selected row, NULL for another row (borrowed, until the
/// next redraw)
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn local_machine_selected_disk(app: *mut AppData) -> *const DiskVolume {
    let row = selected(app);
    if is(row, LOCAL_DISK_ROW) {
        local_machine_disk((*row).path)
    } else {
        null()
    }
}

/// The current workspace browses the local machine (no remote machine)
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn local_machine_is_current(app: *mut AppData) -> Gboolean {
    (app.is_null() || (*app).current_remote_id.is_null()) as Gboolean
}

/// Make the current workspace local (no remote machine)
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn local_machine_make_current(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    gffi::g_free((*app).current_remote_id.cast());
    (*app).current_remote_id = null_mut();
    if (*app).current_ws >= 0 && (*app).current_ws < (*app).num_workspaces {
        let ws = &mut (*app).workspaces[(*app).current_ws as usize];
        gffi::g_free(ws.remote_id.cast());
        ws.remote_id = null_mut();
    }
}

/// The folder shown when it is local, else the home folder. Caller frees.
unsafe fn local_folder(app: *mut AppData) -> *mut c_char {
    if !(*app).base_dir.is_null() && remote_path_locate(app, (*app).base_dir, null_mut(), null_mut(), null_mut()) == FALSE {
        return gffi::g_strdup((*app).base_dir);
    }
    gffi::g_strdup(gffi::g_get_home_dir())
}

/// Make the current workspace local and show dir in the files view
///
/// # Safety
/// `app` NULL or the application, `dir` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn local_machine_open_dir(app: *mut AppData, dir: *const c_char) {
    if app.is_null() || dir.is_null() {
        return;
    }
    local_machine_make_current(app);
    explorer_set_view(app, SIDEBAR_VIEW_FILES);
    reload_directory(app, dir);
    app_emit(app, APP_EVENT_CHROME_CHANGED);
}

/// Make the current workspace local and show its files: the folder already
/// shown when it is local, else the home folder
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn local_machine_open(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let dir = local_folder(app);
    local_machine_open_dir(app, dir);
    gffi::g_free(dir.cast());
}

unsafe fn open_terminal_in(app: *mut AppData, dir: *const c_char) {
    local_machine_make_current(app);
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    terminal_open(app, FALSE, dir);
}

/// Make the current workspace local and open a terminal there
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn local_machine_open_terminal(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let dir = local_folder(app);
    open_terminal_in(app, dir);
    gffi::g_free(dir.cast());
}

// ---- Disks: open, mount, unmount, eject --------------------------------

unsafe fn notice_error(format: &CStr, name: *const c_char, error: *mut gffi::GError) {
    let app = lm().app;
    if app.is_null() || gffi::g_error_matches(error, gio::g_io_error_quark(), gio::G_IO_ERROR_FAILED_HANDLED) != FALSE {
        return;
    }
    let msg = gffi::g_strdup_printf(format.as_ptr(), name, if error.is_null() { c"".as_ptr() } else { (*error).message });
    app_notice(app, msg, FALSE);
    gffi::g_free(msg.cast());
}

unsafe extern "C" fn on_volume_mounted(source: *mut gobject::GObject, res: *mut gio::GAsyncResult, data: *mut c_void) {
    let name = data as *mut c_char;
    let volume = source as *mut gio::GVolume;
    let mut error: *mut gffi::GError = null_mut();
    if gio::g_volume_mount_finish(volume, res, &mut error) == FALSE {
        notice_error(&tr("Could not mount %1$s: %2$s"), name, error);
        if !error.is_null() {
            gffi::g_error_free(error);
        }
        gffi::g_free(name.cast());
        return;
    }
    let mount = gio::g_volume_get_mount(volume);
    let root = if mount.is_null() { null_mut() } else { gio::g_mount_get_root(mount) };
    let path = if root.is_null() { null_mut() } else { gio::g_file_get_path(root) };
    if !path.is_null() && !lm().app.is_null() {
        local_machine_open_dir(lm().app, path);
    }
    gffi::g_free(path.cast());
    if !root.is_null() {
        gobject::g_object_unref(root.cast());
    }
    if !mount.is_null() {
        gobject::g_object_unref(mount.cast());
    }
    gffi::g_free(name.cast());
}

unsafe fn mount_disk(v: *const DiskVolume) {
    if (*v).volume.is_null() || (*v).can_mount == FALSE {
        return;
    }
    let op = gio::g_mount_operation_new();
    gio::g_volume_mount((*v).volume.cast(), gio::G_MOUNT_MOUNT_NONE, op, null_mut(), Some(on_volume_mounted),
                        gffi::g_strdup((*v).name).cast());
    gobject::g_object_unref(op.cast());
}

unsafe extern "C" fn on_unmounted(source: *mut gobject::GObject, res: *mut gio::GAsyncResult, data: *mut c_void) {
    let name = data as *mut c_char;
    let mut error: *mut gffi::GError = null_mut();
    if gio::g_mount_unmount_with_operation_finish(source.cast(), res, &mut error) == FALSE {
        notice_error(&tr("Could not unmount %1$s: %2$s"), name, error);
        if !error.is_null() {
            gffi::g_error_free(error);
        }
    }
    gffi::g_free(name.cast());
}

unsafe extern "C" fn on_ejected(source: *mut gobject::GObject, res: *mut gio::GAsyncResult, data: *mut c_void) {
    let name = data as *mut c_char;
    let mut error: *mut gffi::GError = null_mut();
    if gio::g_mount_eject_with_operation_finish(source.cast(), res, &mut error) == FALSE {
        notice_error(&tr("Could not eject %1$s: %2$s"), name, error);
        if !error.is_null() {
            gffi::g_error_free(error);
        }
    } else if !lm().app.is_null() {
        let msg = gffi::g_strdup_printf(tr("%s can be removed safely").as_ptr(), name);
        app_notice(lm().app, msg, FALSE);
        gffi::g_free(msg.cast());
    }
    gffi::g_free(name.cast());
}

/// path is dir or below it
unsafe fn path_under(path: *const c_char, dir: *const c_char) -> bool {
    if path.is_null() {
        return false;
    }
    let d = CStr::from_ptr(dir).to_bytes();
    let p = CStr::from_ptr(path).to_bytes();
    let sep = |c: u8| c == b'/'; // G_IS_DIR_SEPARATOR on Unix
    p.starts_with(d) && (p.len() == d.len() || sep(p[d.len()]) || (!d.is_empty() && sep(d[d.len() - 1])))
}

unsafe fn unmount_disk(app: *mut AppData, v: *const DiskVolume) {
    if (*v).mount.is_null() || ((*v).can_eject == FALSE && (*v).can_unmount == FALSE) {
        if !(*v).path.is_null() {
            let msg = gffi::g_strdup_printf(tr("%s cannot be unmounted").as_ptr(), (*v).name);
            app_notice(app, msg, FALSE);
            gffi::g_free(msg.cast());
        }
        return;
    }
    // The explorer would keep the disk busy: leave it first
    if path_under((*app).base_dir, (*v).path) {
        reload_directory(app, gffi::g_get_home_dir());
    }
    let op = gio::g_mount_operation_new();
    if (*v).can_eject != FALSE {
        gio::g_mount_eject_with_operation((*v).mount.cast(), gio::G_MOUNT_UNMOUNT_NONE, op, null_mut(), Some(on_ejected),
                                          gffi::g_strdup((*v).name).cast());
    } else {
        gio::g_mount_unmount_with_operation((*v).mount.cast(), gio::G_MOUNT_UNMOUNT_NONE, op, null_mut(),
                                            Some(on_unmounted), gffi::g_strdup((*v).name).cast());
    }
    gobject::g_object_unref(op.cast());
}

unsafe fn open_disk(app: *mut AppData, v: *const DiskVolume) {
    if !(*v).path.is_null() {
        local_machine_open_dir(app, (*v).path);
    } else {
        mount_disk(v);
    }
}

/// Enter: open the files, the disk (mounted first); expand the Disks row
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn local_machine_activate_selected(app: *mut AppData) {
    let row = selected(app);
    if is(row, LOCAL_MACHINE_ROW) {
        local_machine_open(app);
    } else if is(row, LOCAL_DISKS_ROW) {
        explorer_tree_toggle_expanded((*app).tree, row);
    } else {
        let v = local_machine_selected_disk(app);
        if !v.is_null() {
            open_disk(app, v);
        }
    }
}

/// c: also mount, unmount or eject a disk
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn local_machine_toggle_selected(app: *mut AppData) {
    let v = local_machine_selected_disk(app);
    if v.is_null() {
        local_machine_activate_selected(app);
    } else if !(*v).path.is_null() {
        unmount_disk(app, v);
    } else {
        mount_disk(v);
    }
}

/// t: a terminal, in the disk for a disk
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn local_machine_terminal_selected(app: *mut AppData) {
    let v = local_machine_selected_disk(app);
    if !v.is_null() && !(*v).path.is_null() {
        open_terminal_in(app, (*v).path);
    } else if v.is_null() {
        local_machine_open_terminal(app);
    }
}
