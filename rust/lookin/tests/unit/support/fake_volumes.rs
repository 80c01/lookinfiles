//! Fake disks (tests/fake_volumes.h before): a GVolumeMonitor whose mounts
//! and volumes the suite sets (disk_add_mount(), disk_add_volume()), put in
//! place of GIO's by install() (lookin::test_hooks::VOLUME_MONITOR_GET), and
//! GMount / GVolume objects that mount, unmount and eject in the main loop,
//! or fail (set_fail(): 1 an error, 2 G_IO_ERROR_FAILED_HANDLED). What they
//! were asked is appended to log().

use super::cstr;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::RefCell;
use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr::{null, null_mut};

#[repr(C)]
pub struct FakeMount {
    parent: gobject::GObject,
    name: *mut c_char,
    path: *mut c_char, // NULL: a mount without a local folder
    icon: *mut c_char,
    can_unmount: bool,
    can_eject: bool,
    volume: *mut FakeVolume, // not referenced, NULL for none
}

#[repr(C)]
pub struct FakeVolume {
    parent: gobject::GObject,
    name: *mut c_char,
    uuid: *mut c_char,
    device: *mut c_char,
    icon: *mut c_char,
    mount_path: *mut c_char, // where it mounts
    can_mount: bool,
    can_eject: bool,
    mount: *mut FakeMount, // not referenced, NULL when not mounted
}

#[derive(Default)]
struct State {
    log: String,
    fail: i32,
    mounts: Vec<*mut FakeMount>,   // referenced
    volumes: Vec<*mut FakeVolume>, // referenced
    monitor: usize,                // *mut GVolumeMonitor, 0 before the first call
    types: Option<(usize, usize, usize)>,
    mount_parent: usize,
    volume_parent: usize,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn dup(s: Option<&str>) -> *mut c_char {
    s.map_or(null_mut(), |s| {
        let c = cstr(s);
        // SAFETY: a valid string
        unsafe { gffi::g_strdup(c.as_ptr()) }
    })
}

fn text<'a>(p: *const c_char) -> &'a str {
    // SAFETY: the strings of the fakes are valid or NULL
    if p.is_null() {
        ""
    } else {
        unsafe { CStr::from_ptr(p) }.to_str().unwrap()
    }
}

unsafe extern "C" fn mount_finalize(o: *mut gobject::GObject) {
    unsafe {
        let m = o as *mut FakeMount;
        gffi::g_free((*m).name.cast());
        gffi::g_free((*m).path.cast());
        gffi::g_free((*m).icon.cast());
        let parent = STATE.with_borrow(|s| s.mount_parent) as *mut gobject::GObjectClass;
        (*parent).finalize.unwrap()(o);
    }
}

unsafe extern "C" fn volume_finalize(o: *mut gobject::GObject) {
    unsafe {
        let v = o as *mut FakeVolume;
        for p in [(*v).name, (*v).uuid, (*v).device, (*v).icon, (*v).mount_path] {
            gffi::g_free(p.cast());
        }
        let parent = STATE.with_borrow(|s| s.volume_parent) as *mut gobject::GObjectClass;
        (*parent).finalize.unwrap()(o);
    }
}

unsafe extern "C" fn mount_class_init(klass: gffi::gpointer, _data: gffi::gpointer) {
    unsafe {
        STATE.with_borrow_mut(|s| s.mount_parent = gobject::g_type_class_peek_parent(klass) as usize);
        (*(klass as *mut gobject::GObjectClass)).finalize = Some(mount_finalize);
    }
}

unsafe extern "C" fn volume_class_init(klass: gffi::gpointer, _data: gffi::gpointer) {
    unsafe {
        STATE.with_borrow_mut(|s| s.volume_parent = gobject::g_type_class_peek_parent(klass) as usize);
        (*(klass as *mut gobject::GObjectClass)).finalize = Some(volume_finalize);
    }
}

unsafe extern "C" fn mount_get_root(mount: *mut gio::GMount) -> *mut gio::GFile {
    unsafe {
        let m = mount as *mut FakeMount;
        if (*m).path.is_null() {
            gio::g_file_new_for_uri(c"sftp://host/x".as_ptr())
        } else {
            gio::g_file_new_for_path((*m).path)
        }
    }
}

unsafe extern "C" fn mount_get_name(mount: *mut gio::GMount) -> *const c_char {
    unsafe { gffi::g_strdup((*(mount as *mut FakeMount)).name) }
}

unsafe extern "C" fn mount_get_icon(mount: *mut gio::GMount) -> *mut gio::GIcon {
    unsafe { gio::g_themed_icon_new((*(mount as *mut FakeMount)).icon).cast() }
}

unsafe extern "C" fn mount_get_uuid(_mount: *mut gio::GMount) -> *const c_char {
    null()
}

unsafe extern "C" fn mount_get_volume(mount: *mut gio::GMount) -> *mut gio::GVolume {
    unsafe {
        let v = (*(mount as *mut FakeMount)).volume;
        if v.is_null() {
            null_mut()
        } else {
            gobject::g_object_ref(v.cast()).cast()
        }
    }
}

unsafe extern "C" fn mount_get_drive(_mount: *mut gio::GMount) -> *mut gio::GDrive {
    null_mut()
}

unsafe extern "C" fn mount_can_unmount(mount: *mut gio::GMount) -> gffi::gboolean {
    unsafe { (*(mount as *mut FakeMount)).can_unmount.into() }
}

unsafe extern "C" fn mount_can_eject(mount: *mut gio::GMount) -> gffi::gboolean {
    unsafe { (*(mount as *mut FakeMount)).can_eject.into() }
}

/// The monitor's pointer
pub fn monitor() -> *mut gio::GVolumeMonitor {
    STATE.with_borrow(|s| s.monitor) as *mut gio::GVolumeMonitor
}

/// Emit a signal of the monitor with an object
pub fn emit(signal: &CStr, object: *mut c_void) {
    // SAFETY: the monitor exists once a disk was added; a valid signal
    unsafe { gobject::g_signal_emit_by_name(monitor().cast(), signal.as_ptr(), object) };
}

/// The mount gone: out of the list, its volume not mounted
unsafe fn mount_remove(m: *mut FakeMount) {
    let found = STATE.with_borrow_mut(|s| {
        let i = s.mounts.iter().position(|&x| x == m);
        i.map(|i| s.mounts.remove(i)).is_some()
    });
    if !found {
        return;
    }
    unsafe {
        if !(*m).volume.is_null() {
            (*(*m).volume).mount = null_mut();
        }
        emit(c"mount-removed", m.cast());
        gobject::g_object_unref(m.cast());
    }
}

unsafe fn task_finish(task: *mut gio::GTask, what: &str) {
    let fail = STATE.with_borrow(|s| s.fail);
    unsafe {
        if fail == 2 {
            let e =
                gffi::g_error_new_literal(gio::g_io_error_quark(), gio::G_IO_ERROR_FAILED_HANDLED, c"handled".as_ptr());
            gio::g_task_return_error(task, e);
        } else if fail == 1 {
            let msg = cstr(&format!("{what}: target is busy"));
            let e = gffi::g_error_new_literal(gio::g_io_error_quark(), gio::G_IO_ERROR_BUSY, msg.as_ptr());
            gio::g_task_return_error(task, e);
        } else {
            gio::g_task_return_boolean(task, gffi::GTRUE);
        }
        gobject::g_object_unref(task.cast());
    }
}

fn log(s: &str) {
    STATE.with_borrow_mut(|st| st.log.push_str(s));
}

unsafe extern "C" fn mount_unmount_op(
    mount: *mut gio::GMount,
    _flags: gio::GMountUnmountFlags,
    op: *mut gio::GMountOperation,
    cancel: *mut gio::GCancellable,
    callback: gio::GAsyncReadyCallback,
    data: gffi::gpointer,
) {
    unsafe {
        let m = mount as *mut FakeMount;
        log(&format!("[unmount {} op {}]", text((*m).name), !op.is_null() as i32));
        let task = gio::g_task_new(mount.cast(), cancel, callback, data);
        if STATE.with_borrow(|s| s.fail) == 0 {
            mount_remove(m);
        }
        task_finish(task, "unmount");
    }
}

unsafe extern "C" fn mount_eject_op(
    mount: *mut gio::GMount,
    _flags: gio::GMountUnmountFlags,
    op: *mut gio::GMountOperation,
    cancel: *mut gio::GCancellable,
    callback: gio::GAsyncReadyCallback,
    data: gffi::gpointer,
) {
    unsafe {
        let m = mount as *mut FakeMount;
        log(&format!("[eject {} op {}]", text((*m).name), !op.is_null() as i32));
        let task = gio::g_task_new(mount.cast(), cancel, callback, data);
        if STATE.with_borrow(|s| s.fail) == 0 {
            mount_remove(m);
        }
        task_finish(task, "eject");
    }
}

unsafe extern "C" fn mount_finish(
    _m: *mut gio::GMount,
    res: *mut gio::GAsyncResult,
    error: *mut *mut gffi::GError,
) -> gffi::gboolean {
    unsafe { gio::g_task_propagate_boolean(res.cast(), error) }
}

unsafe extern "C" fn mount_iface_init(iface: gffi::gpointer, _data: gffi::gpointer) {
    let i = unsafe { &mut *(iface as *mut gio::GMountIface) };
    i.get_root = Some(mount_get_root);
    i.get_name = Some(mount_get_name);
    i.get_icon = Some(mount_get_icon);
    i.get_uuid = Some(mount_get_uuid);
    i.get_volume = Some(mount_get_volume);
    i.get_drive = Some(mount_get_drive);
    i.can_unmount = Some(mount_can_unmount);
    i.can_eject = Some(mount_can_eject);
    i.unmount_with_operation = Some(mount_unmount_op);
    i.unmount_with_operation_finish = Some(mount_finish);
    i.eject_with_operation = Some(mount_eject_op);
    i.eject_with_operation_finish = Some(mount_finish);
}

unsafe extern "C" fn volume_get_name(volume: *mut gio::GVolume) -> *const c_char {
    unsafe { gffi::g_strdup((*(volume as *mut FakeVolume)).name) }
}

unsafe extern "C" fn volume_get_icon(volume: *mut gio::GVolume) -> *mut gio::GIcon {
    unsafe { gio::g_themed_icon_new((*(volume as *mut FakeVolume)).icon).cast() }
}

unsafe extern "C" fn volume_get_uuid(volume: *mut gio::GVolume) -> *const c_char {
    unsafe { gffi::g_strdup((*(volume as *mut FakeVolume)).uuid) }
}

unsafe extern "C" fn volume_get_drive(_volume: *mut gio::GVolume) -> *mut gio::GDrive {
    null_mut()
}

unsafe extern "C" fn volume_get_mount(volume: *mut gio::GVolume) -> *mut gio::GMount {
    unsafe {
        let m = (*(volume as *mut FakeVolume)).mount;
        if m.is_null() {
            null_mut()
        } else {
            gobject::g_object_ref(m.cast()).cast()
        }
    }
}

unsafe extern "C" fn volume_can_mount(volume: *mut gio::GVolume) -> gffi::gboolean {
    unsafe { (*(volume as *mut FakeVolume)).can_mount.into() }
}

unsafe extern "C" fn volume_can_eject(volume: *mut gio::GVolume) -> gffi::gboolean {
    unsafe { (*(volume as *mut FakeVolume)).can_eject.into() }
}

unsafe extern "C" fn volume_get_identifier(volume: *mut gio::GVolume, kind: *const c_char) -> *mut c_char {
    unsafe {
        let v = volume as *mut FakeVolume;
        if !kind.is_null() && CStr::from_ptr(kind) == c"unix-device" {
            gffi::g_strdup((*v).device)
        } else {
            null_mut()
        }
    }
}

unsafe fn mount_new(
    name: *const c_char,
    path: *const c_char,
    icon: *const c_char,
    can_unmount: bool,
    can_eject: bool,
    volume: *mut FakeVolume,
) -> *mut FakeMount {
    unsafe {
        let m = gobject::g_object_new(types().0, null()) as *mut FakeMount;
        (*m).name = gffi::g_strdup(name);
        (*m).path = gffi::g_strdup(path);
        (*m).icon = gffi::g_strdup(icon);
        (*m).can_unmount = can_unmount;
        (*m).can_eject = can_eject;
        (*m).volume = volume;
        STATE.with_borrow_mut(|s| s.mounts.push(m));
        m
    }
}

unsafe extern "C" fn volume_mount(
    volume: *mut gio::GVolume,
    _flags: gio::GMountMountFlags,
    op: *mut gio::GMountOperation,
    cancel: *mut gio::GCancellable,
    callback: gio::GAsyncReadyCallback,
    data: gffi::gpointer,
) {
    unsafe {
        let v = volume as *mut FakeVolume;
        log(&format!("[mount {} op {}]", text((*v).name), !op.is_null() as i32));
        let task = gio::g_task_new(volume.cast(), cancel, callback, data);
        if STATE.with_borrow(|s| s.fail) == 0 && (*v).mount.is_null() {
            (*v).mount = mount_new((*v).name, (*v).mount_path, (*v).icon, true, (*v).can_eject, v);
            emit(c"mount-added", (*v).mount.cast());
        }
        task_finish(task, "mount");
    }
}

unsafe extern "C" fn volume_mount_finish(
    _v: *mut gio::GVolume,
    res: *mut gio::GAsyncResult,
    error: *mut *mut gffi::GError,
) -> gffi::gboolean {
    unsafe { gio::g_task_propagate_boolean(res.cast(), error) }
}

unsafe extern "C" fn volume_iface_init(iface: gffi::gpointer, _data: gffi::gpointer) {
    let i = unsafe { &mut *(iface as *mut gio::GVolumeIface) };
    i.get_name = Some(volume_get_name);
    i.get_icon = Some(volume_get_icon);
    i.get_uuid = Some(volume_get_uuid);
    i.get_drive = Some(volume_get_drive);
    i.get_mount = Some(volume_get_mount);
    i.can_mount = Some(volume_can_mount);
    i.can_eject = Some(volume_can_eject);
    i.get_identifier = Some(volume_get_identifier);
    i.mount_fn = Some(volume_mount);
    i.mount_finish = Some(volume_mount_finish);
}

unsafe fn list_copy(items: Vec<*mut c_void>) -> *mut gffi::GList {
    let mut list = null_mut();
    for p in items.into_iter().rev() {
        unsafe { list = gffi::g_list_prepend(list, gobject::g_object_ref(p.cast()).cast()) };
    }
    list
}

unsafe extern "C" fn monitor_get_mounts(_m: *mut gio::GVolumeMonitor) -> *mut gffi::GList {
    unsafe { list_copy(STATE.with_borrow(|s| s.mounts.iter().map(|&m| m.cast()).collect())) }
}

unsafe extern "C" fn monitor_get_volumes(_m: *mut gio::GVolumeMonitor) -> *mut gffi::GList {
    unsafe { list_copy(STATE.with_borrow(|s| s.volumes.iter().map(|&v| v.cast()).collect())) }
}

unsafe extern "C" fn monitor_get_drives(_m: *mut gio::GVolumeMonitor) -> *mut gffi::GList {
    null_mut()
}

unsafe extern "C" fn monitor_class_init(klass: gffi::gpointer, _data: gffi::gpointer) {
    let vm = unsafe { &mut *(klass as *mut gio::GVolumeMonitorClass) };
    vm.get_mounts = Some(monitor_get_mounts);
    vm.get_volumes = Some(monitor_get_volumes);
    vm.get_connected_drives = Some(monitor_get_drives);
}

/// The three types (mount, volume, monitor), registered once
fn types() -> (usize, usize, usize) {
    if let Some(t) = STATE.with_borrow(|s| s.types) {
        return t;
    }
    // SAFETY: GType registration with C layouts of the right sizes
    let t = unsafe {
        let mount = gobject::g_type_register_static_simple(
            gobject::g_object_get_type(),
            c"LookinFakeMount".as_ptr(),
            std::mem::size_of::<gobject::GObjectClass>() as u32,
            Some(mount_class_init),
            std::mem::size_of::<FakeMount>() as u32,
            None,
            0,
        );
        let info = gobject::GInterfaceInfo {
            interface_init: Some(mount_iface_init),
            interface_finalize: None,
            interface_data: null_mut(),
        };
        gobject::g_type_add_interface_static(mount, gio::g_mount_get_type(), &info);
        let volume = gobject::g_type_register_static_simple(
            gobject::g_object_get_type(),
            c"LookinFakeVolume".as_ptr(),
            std::mem::size_of::<gobject::GObjectClass>() as u32,
            Some(volume_class_init),
            std::mem::size_of::<FakeVolume>() as u32,
            None,
            0,
        );
        let info = gobject::GInterfaceInfo {
            interface_init: Some(volume_iface_init),
            interface_finalize: None,
            interface_data: null_mut(),
        };
        gobject::g_type_add_interface_static(volume, gio::g_volume_get_type(), &info);
        let monitor = gobject::g_type_register_static_simple(
            gio::g_volume_monitor_get_type(),
            c"LookinFakeMonitor".as_ptr(),
            std::mem::size_of::<gio::GVolumeMonitorClass>() as u32,
            Some(monitor_class_init),
            std::mem::size_of::<gio::GVolumeMonitor>() as u32,
            None,
            0,
        );
        (mount, volume, monitor)
    };
    STATE.with_borrow_mut(|s| s.types = Some(t));
    t
}

/// The fake monitor (made at the first call)
fn fake_monitor_get() -> gtk4::gio::VolumeMonitor {
    if STATE.with_borrow(|s| s.monitor) == 0 {
        // SAFETY: the monitor type, registered
        let m = unsafe { gobject::g_object_new(types().2, null()) };
        STATE.with_borrow_mut(|s| s.monitor = m as usize);
    }
    // SAFETY: the monitor just made, held by STATE
    unsafe { gtk4::glib::translate::from_glib_none(monitor().cast::<gtk4::gio::ffi::GVolumeMonitor>()) }
}

/// The fake monitor in place of GIO's (lookin::test_hooks)
pub fn install() {
    lookin::test_hooks::VOLUME_MONITOR_GET.set(Some(fake_monitor_get));
}

/// A mounted disk (with a volume when volume_device is given)
pub fn disk_add_mount(
    name: &str,
    path: Option<&str>,
    icon: &str,
    can_unmount: bool,
    can_eject: bool,
    volume_device: Option<&str>,
) -> *mut FakeMount {
    unsafe {
        fake_monitor_get();
        let mut v: *mut FakeVolume = null_mut();
        if volume_device.is_some() {
            v = gobject::g_object_new(types().1, null()) as *mut FakeVolume;
            (*v).name = dup(Some(name));
            (*v).device = dup(volume_device);
            (*v).icon = dup(Some(icon));
            (*v).mount_path = dup(path);
            (*v).can_mount = true;
            (*v).can_eject = can_eject;
            STATE.with_borrow_mut(|s| s.volumes.push(v));
        }
        let (n, p, i) = (cstr(name), path.map(cstr), cstr(icon));
        let m = mount_new(
            n.as_ptr(),
            p.as_ref().map_or(null(), |p: &CString| p.as_ptr()),
            i.as_ptr(),
            can_unmount,
            can_eject,
            v,
        );
        if !v.is_null() {
            (*v).mount = m;
        }
        m
    }
}

/// A disk not mounted that mounts at mount_path
pub fn disk_add_volume(
    name: &str,
    uuid: Option<&str>,
    device: Option<&str>,
    icon: &str,
    mount_path: Option<&str>,
    can_mount: bool,
    can_eject: bool,
) -> *mut FakeVolume {
    unsafe {
        fake_monitor_get();
        let v = gobject::g_object_new(types().1, null()) as *mut FakeVolume;
        (*v).name = dup(Some(name));
        (*v).uuid = dup(uuid);
        (*v).device = dup(device);
        (*v).icon = dup(Some(icon));
        (*v).mount_path = dup(mount_path);
        (*v).can_mount = can_mount;
        (*v).can_eject = can_eject;
        STATE.with_borrow_mut(|s| s.volumes.push(v));
        v
    }
}

/// No disk any more, no failure, the log emptied
pub fn disk_clear() {
    let (mounts, volumes) = STATE.with_borrow_mut(|s| {
        s.fail = 0;
        s.log.clear();
        (std::mem::take(&mut s.mounts), std::mem::take(&mut s.volumes))
    });
    // SAFETY: the lists held a reference to each
    unsafe {
        for &v in &volumes {
            (*v).mount = null_mut();
        }
        for &m in &mounts {
            (*m).volume = null_mut();
        }
        for m in mounts {
            gobject::g_object_unref(m.cast());
        }
        for v in volumes {
            gobject::g_object_unref(v.cast());
        }
    }
}

/// How the next operations end: 0 well, 1 an error, 2 a handled error
pub fn set_fail(fail: i32) {
    STATE.with_borrow_mut(|s| s.fail = fail);
}

/// What the disks were asked since the last clear
pub fn log_text() -> String {
    STATE.with_borrow(|s| s.log.clone())
}

pub fn log_clear() {
    STATE.with_borrow_mut(|s| s.log.clear());
}
