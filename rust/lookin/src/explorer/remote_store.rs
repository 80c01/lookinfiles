//! Remote machine data (src/explorer/remote_store.h): the RemoteMachine
//! list in AppData, remotes.xml persistence, ~/.ssh/config discovery and
//! lookups. No widgets (unit-tested in tests/).

use crate::core::app_paths::app_config_dir;
use crate::core::app_types::AppData;
use crate::core::ssh_session::SshTarget;
use crate::explorer::remote_mounts::{remote_mounts_dir, remote_mounts_unmount};
use crate::glib::{self as g, cstr, Gboolean, GPtrArray, FALSE, TRUE};
use crate::notes::notebook_icons::bookmark_folder_icon_normalize;
use gtk4::glib::ffi as gffi;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

/// Remote SSH Machine definition (RemoteMachine)
#[repr(C)]
pub struct RemoteMachine {
    pub id: *mut c_char,
    pub name: *mut c_char,
    pub host: *mut c_char,
    pub user: *mut c_char,
    pub port: c_int,
    pub remote_path: *mut c_char,
    pub identity_file: *mut c_char,
    pub mount_point: *mut c_char,
    pub is_connected: Gboolean,
    pub from_ssh_config: Gboolean,
    pub folder_id: *mut c_char,
    pub disk_mounts: *mut GPtrArray, // RemoteDiskMount*, NULL for none
}

/// A disk of a connected machine opened outside its remote_path
#[repr(C)]
pub struct RemoteDiskMount {
    pub local: *mut c_char,
    pub root: *mut c_char,
}

/// Folder grouping machines in the remote view (one level, no nesting)
#[repr(C)]
pub struct RemoteFolder {
    pub id: *mut c_char,
    pub name: *mut c_char,
    pub icon: *const c_char, // one of NOTEBOOK_ICONS (static)
    pub expanded: Gboolean,
}

/// Machines and folders of the remote view, private to this file
#[repr(C)]
struct RemoteStore {
    machines: *mut gffi::GList, // RemoteMachine*, in display order
    folders: *mut gffi::GList,  // RemoteFolder*, in display order
}

const REMOTES_XML_FILE: &CStr = c"remotes.xml";

unsafe fn store(app: *mut AppData) -> *mut RemoteStore {
    if (*app).remote_store.is_null() {
        (*app).remote_store = gffi::g_malloc0(std::mem::size_of::<RemoteStore>());
    }
    (*app).remote_store.cast()
}

unsafe fn new0<T>() -> *mut T {
    gffi::g_malloc0(std::mem::size_of::<T>()).cast()
}

/// The items of a GList
unsafe fn items<T>(mut l: *mut gffi::GList) -> Vec<*mut T> {
    let mut out = Vec::new();
    while !l.is_null() {
        out.push((*l).data.cast());
        l = (*l).next;
    }
    out
}

unsafe fn dup(s: &[u8]) -> *mut c_char {
    g::strdup(s)
}

unsafe fn eq(a: *const c_char, b: *const c_char) -> bool {
    gffi::g_strcmp0(a, b) == 0
}

/// Machines in display order, owned by the store; NULL when empty
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn remote_machine_list(app: *mut AppData) -> *mut gffi::GList {
    if !app.is_null() && !(*app).remote_store.is_null() {
        (*((*app).remote_store as *mut RemoteStore)).machines
    } else {
        null_mut()
    }
}

/// Folders in display order, owned by the store; NULL when empty
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn remote_folder_list(app: *mut AppData) -> *mut gffi::GList {
    if !app.is_null() && !(*app).remote_store.is_null() {
        (*((*app).remote_store as *mut RemoteStore)).folders
    } else {
        null_mut()
    }
}

/// Append a new machine (the store takes it)
///
/// # Safety
/// `app` the application, `rm` a machine of g_malloc().
#[no_mangle]
pub unsafe extern "C" fn remote_machine_add(app: *mut AppData, rm: *mut RemoteMachine) {
    let s = store(app);
    (*s).machines = gffi::g_list_append((*s).machines, rm.cast());
}

/// Remove a machine from the list and free it
///
/// # Safety
/// `app` the application, `rm` a machine.
#[no_mangle]
pub unsafe extern "C" fn remote_machine_delete(app: *mut AppData, rm: *mut RemoteMachine) {
    let s = store(app);
    (*s).machines = gffi::g_list_remove((*s).machines, rm.cast());
    remote_machine_free(rm);
}

/// # Safety
/// `rm` NULL or a machine of g_malloc().
#[no_mangle]
pub unsafe extern "C" fn remote_machine_free(rm: *mut RemoteMachine) {
    if rm.is_null() {
        return;
    }
    let r = &mut *rm;
    for p in [r.id, r.name, r.host, r.user, r.remote_path, r.identity_file, r.mount_point, r.folder_id] {
        gffi::g_free(p.cast());
    }
    remote_machine_clear_disk_mounts(rm);
    gffi::g_free(rm.cast());
}

unsafe extern "C" fn disk_mount_free(data: *mut c_void) {
    let d = data as *mut RemoteDiskMount;
    if !(*d).local.is_null() {
        gffi::g_rmdir((*d).local); // empty: its files were only read over SFTP
    }
    gffi::g_free((*d).local.cast());
    gffi::g_free((*d).root.cast());
    gffi::g_free(d.cast());
}

/// Forget the disk mounts of rm (at disconnect; their folders removed)
///
/// # Safety
/// `rm` NULL or a machine.
#[no_mangle]
pub unsafe extern "C" fn remote_machine_clear_disk_mounts(rm: *mut RemoteMachine) {
    if !rm.is_null() && !(*rm).disk_mounts.is_null() {
        let a = std::mem::replace(&mut (*rm).disk_mounts, null_mut());
        gffi::g_ptr_array_unref(a.cast());
    }
}

/// root without its trailing '/' (but "/")
fn strip_root(root: &[u8]) -> Vec<u8> {
    let mut n = root.len();
    while n > 1 && root[n - 1] == b'/' {
        n -= 1;
    }
    root[..n].to_vec()
}

/// The local folder where the remote folder root of rm is seen. NULL when
/// rm has no mount point. Caller frees.
///
/// # Safety
/// `rm` NULL or a machine, `root` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn remote_machine_disk_local(rm: *mut RemoteMachine, root: *const c_char) -> *mut c_char {
    if rm.is_null() || (*rm).mount_point.is_null() || root.is_null() || *root as u8 != b'/' {
        return null_mut();
    }
    let r = strip_root(CStr::from_ptr(root).to_bytes());
    // Inside the folder already mounted: no new mount
    if let Some(base) = cstr((*rm).remote_path).filter(|b| b.first() == Some(&b'/')) {
        let b = strip_root(base);
        let n = b.len();
        let inside = b == b"/" || (r.starts_with(&b) && (r.len() == n || r[n] == b'/'));
        if inside {
            let mut rest: &[u8] = if b == b"/" { &r } else { &r[n..] };
            while rest.first() == Some(&b'/') {
                rest = &rest[1..];
            }
            return if rest.is_empty() {
                gffi::g_strdup((*rm).mount_point)
            } else {
                let rest = g::cstring(rest);
                gffi::g_build_filename((*rm).mount_point, rest.as_ptr(), null::<c_char>())
            };
        }
    }
    let disks = (*rm).disk_mounts;
    if !disks.is_null() {
        for &d in g::ptr_array_items::<RemoteDiskMount>(disks) {
            if cstr((*d).root) == Some(&r[..]) {
                return gffi::g_strdup((*d).local);
            }
        }
    }
    // A folder of its own, named after the machine and the disk (the same
    // each time), never below nor a prefix of mount_point
    let rc = g::cstring(&r);
    let hash = gffi::g_compute_checksum_for_string(gffi::G_CHECKSUM_SHA1, rc.as_ptr(), -1);
    *hash.add(12) = 0;
    let name = gffi::g_strdup_printf(c"disk-%s-%s".as_ptr(), hash, (*rm).id);
    let local = remote_mounts_dir(name);
    gffi::g_free(name.cast());
    gffi::g_free(hash.cast());
    if local.is_null() {
        return null_mut();
    }
    if (*rm).disk_mounts.is_null() {
        (*rm).disk_mounts = gffi::g_ptr_array_new_with_free_func(Some(disk_mount_free)).cast();
    }
    let d = new0::<RemoteDiskMount>();
    (*d).local = gffi::g_strdup(local);
    (*d).root = dup(&r);
    gffi::g_ptr_array_add((*rm).disk_mounts.cast(), d.cast());
    local
}

/// Mount i of rm: 0 its mount_point and remote_path, then its disk mounts.
/// FALSE past the last one (or for a machine without a mount point).
///
/// # Safety
/// `rm` NULL or a machine, `local` and `root` NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn remote_machine_mount_nth(rm: *const RemoteMachine, i: c_uint, local: *mut *const c_char,
                                                  root: *mut *const c_char) -> Gboolean {
    if rm.is_null() || (*rm).mount_point.is_null() {
        return FALSE;
    }
    if i == 0 {
        if !local.is_null() {
            *local = (*rm).mount_point;
        }
        if !root.is_null() {
            *root = (*rm).remote_path;
        }
        return TRUE;
    }
    let disks = (*rm).disk_mounts;
    if disks.is_null() || i - 1 >= (*disks).len {
        return FALSE;
    }
    let d = *(*disks).pdata.add((i - 1) as usize) as *mut RemoteDiskMount;
    if !local.is_null() {
        *local = (*d).local;
    }
    if !root.is_null() {
        *root = (*d).root;
    }
    TRUE
}

unsafe fn remote_folder_free(folder: *mut RemoteFolder) {
    if folder.is_null() {
        return;
    }
    gffi::g_free((*folder).id.cast());
    gffi::g_free((*folder).name.cast());
    gffi::g_free(folder.cast());
}

unsafe extern "C" fn remote_folder_free_notify(folder: *mut c_void) {
    remote_folder_free(folder.cast());
}

unsafe fn remote_get_config_path() -> *mut c_char {
    let app_dir = app_config_dir();
    gffi::g_mkdir_with_parents(app_dir, 0o700);
    let file = gffi::g_build_filename(app_dir, REMOTES_XML_FILE.as_ptr(), null::<c_char>());
    gffi::g_free(app_dir.cast());
    file
}

/// # Safety
/// `app` NULL or the application, `id` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn remote_find_by_id(app: *mut AppData, id: *const c_char) -> *mut RemoteMachine {
    if app.is_null() || id.is_null() {
        return null_mut();
    }
    for rm in items::<RemoteMachine>((*store(app)).machines) {
        if !rm.is_null() && eq((*rm).id, id) {
            return rm;
        }
    }
    null_mut()
}

/// # Safety
/// `app` NULL or the application, `id` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn remote_folder_find(app: *mut AppData, id: *const c_char) -> *mut RemoteFolder {
    if app.is_null() || id.is_null() {
        return null_mut();
    }
    for folder in items::<RemoteFolder>((*store(app)).folders) {
        if !folder.is_null() && eq((*folder).id, id) {
            return folder;
        }
    }
    null_mut()
}

/// Folder of a machine, NULL at the top level (or when its folder is gone)
///
/// # Safety
/// `app` NULL or the application, `rm` NULL or a machine.
#[no_mangle]
pub unsafe extern "C" fn remote_machine_folder(app: *mut AppData, rm: *const RemoteMachine) -> *mut RemoteFolder {
    if rm.is_null() {
        null_mut()
    } else {
        remote_folder_find(app, (*rm).folder_id)
    }
}

/// The name of a folder: name, or "Folder" when NULL or empty
unsafe fn folder_name(name: *const c_char) -> *mut c_char {
    if !name.is_null() && *name != 0 {
        gffi::g_strdup(name)
    } else {
        dup(b"Folder")
    }
}

/// New folder appended to the folder list (icon NULL: the default)
///
/// # Safety
/// `app` NULL or the application, `name` and `icon` NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn remote_folder_add(app: *mut AppData, name: *const c_char, icon: *const c_char)
                                           -> *mut RemoteFolder {
    if app.is_null() {
        return null_mut();
    }
    let folder = new0::<RemoteFolder>();
    loop {
        gffi::g_free((*folder).id.cast());
        (*folder).id = gffi::g_strdup_printf(c"rfold_%u".as_ptr(), gffi::g_random_int());
        if remote_folder_find(app, (*folder).id).is_null() {
            break;
        }
    }
    (*folder).name = folder_name(name);
    (*folder).icon = bookmark_folder_icon_normalize(icon);
    (*folder).expanded = TRUE;
    let s = store(app);
    (*s).folders = gffi::g_list_append((*s).folders, folder.cast());
    folder
}

/// Remove and free a folder; its machines move to the top level
///
/// # Safety
/// `app` NULL or the application, `folder` NULL or one of its folders.
#[no_mangle]
pub unsafe extern "C" fn remote_folder_remove(app: *mut AppData, folder: *mut RemoteFolder) {
    if app.is_null() || folder.is_null() {
        return;
    }
    for rm in items::<RemoteMachine>((*store(app)).machines) {
        if !rm.is_null() && eq((*rm).folder_id, (*folder).id) {
            remote_machine_set_folder(rm, null());
        }
    }
    let s = store(app);
    (*s).folders = gffi::g_list_remove((*s).folders, folder.cast());
    remote_folder_free(folder);
}

/// Number of machines in a folder
///
/// # Safety
/// `app` NULL or the application, `folder` NULL or a folder.
#[no_mangle]
pub unsafe extern "C" fn remote_folder_count(app: *mut AppData, folder: *const RemoteFolder) -> c_uint {
    if app.is_null() || folder.is_null() {
        return 0;
    }
    items::<RemoteMachine>((*store(app)).machines)
        .into_iter()
        .filter(|&rm| !rm.is_null() && eq((*rm).folder_id, (*folder).id))
        .count() as c_uint
}

/// Put a machine in a folder (NULL: top level)
///
/// # Safety
/// `rm` NULL or a machine, `folder` NULL or a folder.
#[no_mangle]
pub unsafe extern "C" fn remote_machine_set_folder(rm: *mut RemoteMachine, folder: *const RemoteFolder) {
    if rm.is_null() {
        return;
    }
    gffi::g_free((*rm).folder_id.cast());
    (*rm).folder_id = if folder.is_null() { null_mut() } else { gffi::g_strdup((*folder).id) };
}

/// Where ssh connects for rm (strings owned by rm)
///
/// # Safety
/// `rm` a machine.
#[no_mangle]
pub unsafe extern "C" fn remote_machine_target(rm: *const RemoteMachine) -> SshTarget {
    SshTarget { host: (*rm).host, user: (*rm).user, port: (*rm).port, identity_file: (*rm).identity_file }
}

/// Machine of the current workspace connection (app->current_remote_id), NULL if local
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn remote_get_active_machine(app: *mut AppData) -> *mut RemoteMachine {
    if app.is_null() || (*app).current_remote_id.is_null() {
        return null_mut();
    }
    remote_find_by_id(app, (*app).current_remote_id)
}

// --- XML and SSH config persistence ----------------------------------------

/// The attribute values of names
unsafe fn attributes<const N: usize>(names: *mut *const c_char, values: *mut *const c_char, keys: [&[u8]; N])
                                     -> [*const c_char; N] {
    let mut out = [null::<c_char>(); N];
    let mut i = 0;
    while !(*names.add(i)).is_null() {
        let name = CStr::from_ptr(*names.add(i)).to_bytes();
        if let Some(k) = keys.iter().position(|k| *k == name) {
            out[k] = *values.add(i);
        }
        i += 1;
    }
    out
}

/// <folder id="" name="" icon="" expanded=""/> in remotes.xml
unsafe fn parse_folder_element(app: *mut AppData, names: *mut *const c_char, values: *mut *const c_char) {
    let [id, name, icon, expanded] = attributes(names, values, [b"id", b"name", b"icon", b"expanded"]);
    if id.is_null() || *id == 0 || !remote_folder_find(app, id).is_null() {
        return;
    }
    let folder = new0::<RemoteFolder>();
    (*folder).id = gffi::g_strdup(id);
    (*folder).name = folder_name(name);
    (*folder).icon = bookmark_folder_icon_normalize(icon);
    (*folder).expanded = (gffi::g_strcmp0(expanded, c"false".as_ptr()) != 0) as Gboolean;
    let s = store(app);
    (*s).folders = gffi::g_list_append((*s).folders, folder.cast());
}

/// <machine id="" name="" host="" user="" port="" path="" key="" folder=""/> in remotes.xml
unsafe extern "C" fn on_remotes_xml_start(_ctx: *mut gffi::GMarkupParseContext, element: *const c_char,
                                          names: *mut *const c_char, values: *mut *const c_char, user_data: *mut c_void,
                                          _error: *mut *mut gffi::GError) {
    let app = user_data as *mut AppData;
    if eq(element, c"folder".as_ptr()) {
        parse_folder_element(app, names, values);
        return;
    }
    if !eq(element, c"machine".as_ptr()) {
        return;
    }
    let [id, name, host, user, port_str, remote_path, key, folder_id] =
        attributes(names, values, [b"id", b"name", b"host", b"user", b"port", b"path", b"key", b"folder"]);
    if host.is_null() || *host == 0 {
        return;
    }
    let or = |p: *const c_char, d: *const c_char| if p.is_null() { d } else { p };
    let rm = new0::<RemoteMachine>();
    (*rm).id = if id.is_null() {
        gffi::g_strdup_printf(c"rem_%u".as_ptr(), gffi::g_random_int())
    } else {
        gffi::g_strdup(id)
    };
    (*rm).name = gffi::g_strdup(or(name, host));
    (*rm).host = gffi::g_strdup(host);
    (*rm).user = gffi::g_strdup(or(user, c"".as_ptr()));
    let port = cstr(port_str).map_or(0, g::atoi);
    (*rm).port = if !port_str.is_null() && port > 0 { port } else { 22 };
    (*rm).remote_path = gffi::g_strdup(or(remote_path, c"~".as_ptr()));
    (*rm).identity_file = gffi::g_strdup(or(key, c"".as_ptr()));
    (*rm).from_ssh_config = FALSE;
    (*rm).is_connected = FALSE;
    (*rm).mount_point = null_mut();
    (*rm).folder_id = if !folder_id.is_null() && *folder_id != 0 { gffi::g_strdup(folder_id) } else { null_mut() };
    let s = store(app);
    (*s).machines = gffi::g_list_append((*s).machines, rm.cast());
}

/// Append the machines saved in remotes.xml to the machine list (entities decoded)
unsafe fn parse_remotes_xml(app: *mut AppData, path: *const c_char) {
    let mut contents: *mut c_char = null_mut();
    let mut length: usize = 0;
    if gffi::g_file_get_contents(path, (&mut contents as *mut *mut c_char).cast(), &mut length, null_mut()) == FALSE || contents.is_null() {
        return;
    }
    let parser = gffi::GMarkupParser { start_element: Some(on_remotes_xml_start), end_element: None, text: None,
                                       passthrough: None, error: None };
    let ctx = gffi::g_markup_parse_context_new(&parser, 0, app.cast(), None);
    let mut err: *mut gffi::GError = null_mut();
    if gffi::g_markup_parse_context_parse(ctx, contents, length as isize, &mut err) == FALSE
        || gffi::g_markup_parse_context_end_parse(ctx, &mut err) == FALSE
    {
        let message = if err.is_null() { c"parse error".as_ptr() } else { (*err).message };
        gffi::g_printerr(c"[ remotes.xml: %s ]\n".as_ptr(), message);
        if !err.is_null() {
            gffi::g_error_free(err);
        }
    }
    gffi::g_markup_parse_context_free(ctx);
    gffi::g_free(contents.cast());
}

/// Add cur to the machines unless one has its name or host; else free it
unsafe fn add_unless_known(app: *mut AppData, cur: *mut RemoteMachine) {
    let exists = items::<RemoteMachine>((*store(app)).machines)
        .into_iter()
        .any(|e| !e.is_null() && (eq((*e).name, (*cur).name) || eq((*e).host, (*cur).host)));
    if !exists {
        let s = store(app);
        (*s).machines = gffi::g_list_append((*s).machines, cur.cast());
    } else {
        remote_machine_free(cur);
    }
}

unsafe fn parse_ssh_config(app: *mut AppData) {
    let home = gffi::g_get_home_dir();
    if home.is_null() {
        return;
    }
    let cfg_path = gffi::g_build_filename(home, c".ssh".as_ptr(), c"config".as_ptr(), null::<c_char>());
    let mut contents: *mut c_char = null_mut();
    if gffi::g_file_get_contents(cfg_path, (&mut contents as *mut *mut c_char).cast(), null_mut(), null_mut()) == FALSE || contents.is_null() {
        gffi::g_free(cfg_path.cast());
        return;
    }
    gffi::g_free(cfg_path.cast());
    let text = g::take(contents).unwrap_or_default();

    let mut cur: *mut RemoteMachine = null_mut();
    for raw in text.split(|&c| c == b'\n') {
        let line = g::strip(raw);
        if line.first() == Some(&b'#') || line.is_empty() {
            continue;
        }
        // Filter non-empty tokens
        let clean: Vec<&[u8]> = line.split(|&c| c == b' ' || c == b'\t' || c == b'=').filter(|t| !t.is_empty()).collect();
        if clean.len() < 2 {
            continue;
        }
        let key = clean[0];
        let val = clean[1];
        if g::ascii_casecmp(key, b"Host").is_eq() {
            if !cur.is_null() && !(*cur).host.is_null() && *(*cur).host != 0 {
                add_unless_known(app, cur);
                cur = null_mut();
            } else if !cur.is_null() {
                remote_machine_free(cur);
                cur = null_mut();
            }
            // Ignore wildcard host patterns
            if !val.contains(&b'*') && !val.contains(&b'?') {
                cur = new0::<RemoteMachine>();
                let mut id = b"ssh_".to_vec();
                id.extend_from_slice(val);
                (*cur).id = dup(&id);
                (*cur).name = dup(val);
                (*cur).host = dup(val);
                (*cur).user = dup(b"");
                (*cur).port = 22;
                (*cur).remote_path = dup(b"~");
                (*cur).identity_file = dup(b"");
                (*cur).from_ssh_config = TRUE;
            }
        } else if !cur.is_null() {
            if g::ascii_casecmp(key, b"HostName").is_eq() {
                gffi::g_free((*cur).host.cast());
                (*cur).host = dup(val);
            } else if g::ascii_casecmp(key, b"User").is_eq() {
                gffi::g_free((*cur).user.cast());
                (*cur).user = dup(val);
            } else if g::ascii_casecmp(key, b"Port").is_eq() {
                let p = g::atoi(val);
                if p > 0 {
                    (*cur).port = p;
                }
            } else if g::ascii_casecmp(key, b"IdentityFile").is_eq() {
                gffi::g_free((*cur).identity_file.cast());
                (*cur).identity_file = dup(val);
            }
        }
    }

    if !cur.is_null() && !(*cur).host.is_null() && *(*cur).host != 0 {
        add_unless_known(app, cur);
    } else if !cur.is_null() {
        remote_machine_free(cur);
    }
}

/// Drop the ~/.ssh/config machines that are not connected, then parse the file
/// again: new hosts appear, removed ones disappear, connected ones are kept.
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn remote_reload_ssh_config(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let s = store(app);
    let mut l = (*s).machines;
    while !l.is_null() {
        let next = (*l).next;
        let rm = (*l).data as *mut RemoteMachine;
        if !rm.is_null() && (*rm).from_ssh_config != FALSE && (*rm).is_connected == FALSE {
            remote_machine_free(rm);
            (*s).machines = gffi::g_list_delete_link((*s).machines, l);
        }
        l = next;
    }
    parse_ssh_config(app);
}

/// Load remotes.xml then merge ~/.ssh/config hosts into the machine list
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn remote_init(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    (*app).current_remote_id = null_mut();
    let cfg = remote_get_config_path();
    parse_remotes_xml(app, cfg);
    gffi::g_free(cfg.cast());
    parse_ssh_config(app);
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn remote_free(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    for rm in items::<RemoteMachine>(remote_machine_list(app)) {
        if !rm.is_null() {
            if (*rm).is_connected != FALSE && !(*rm).mount_point.is_null() {
                remote_mounts_unmount((*rm).mount_point);
            }
            remote_machine_free(rm);
        }
    }
    if !(*app).remote_store.is_null() {
        let s = (*app).remote_store as *mut RemoteStore;
        gffi::g_list_free((*s).machines);
        gffi::g_list_free_full((*s).folders, Some(remote_folder_free_notify));
        gffi::g_free(s.cast());
        (*app).remote_store = null_mut();
    }
    gffi::g_free((*app).current_remote_id.cast());
    (*app).current_remote_id = null_mut();
}

unsafe fn escape(s: *const c_char) -> *mut c_char {
    gffi::g_markup_escape_text(if s.is_null() { c"".as_ptr() } else { s }, -1)
}

/// Write manually managed machines to remotes.xml
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn remote_save(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let path = remote_get_config_path();
    let xml = gffi::g_string_new(c"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<remotes>\n".as_ptr());

    for folder in items::<RemoteFolder>((*store(app)).folders) {
        if folder.is_null() {
            continue;
        }
        let expanded = if (*folder).expanded != FALSE { c"true" } else { c"false" };
        let line = gffi::g_markup_printf_escaped(
            c"  <folder id=\"%s\" name=\"%s\" icon=\"%s\" expanded=\"%s\"/>\n".as_ptr(),
            (*folder).id, (*folder).name, (*folder).icon, expanded.as_ptr());
        gffi::g_string_append(xml, line);
        gffi::g_free(line.cast());
    }

    for rm in items::<RemoteMachine>((*store(app)).machines) {
        if rm.is_null() || (*rm).from_ssh_config != FALSE {
            continue; // Keep ~/.ssh/config hosts separate from custom saved machines
        }
        let esc_name = escape((*rm).name);
        let esc_host = escape((*rm).host);
        let esc_user = escape((*rm).user);
        let esc_path = escape((*rm).remote_path);
        let esc_key = escape((*rm).identity_file);
        let folder = remote_machine_folder(app, rm);
        let esc_folder = escape(if folder.is_null() { null() } else { (*folder).id });
        let id = if (*rm).id.is_null() { c"".as_ptr() } else { (*rm).id };
        let line = gffi::g_strdup_printf(
            c"  <machine id=\"%s\" name=\"%s\" host=\"%s\" user=\"%s\" port=\"%d\" path=\"%s\" key=\"%s\" folder=\"%s\"/>\n".as_ptr(),
            id, esc_name, esc_host, esc_user, (*rm).port, esc_path, esc_key, esc_folder);
        gffi::g_string_append(xml, line);
        for p in [line, esc_folder, esc_name, esc_host, esc_user, esc_path, esc_key] {
            gffi::g_free(p.cast());
        }
    }
    gffi::g_string_append(xml, c"</remotes>\n".as_ptr());
    gffi::g_file_set_contents(path, (*xml).str.cast(), (*xml).len as isize, null_mut());
    gffi::g_string_free(xml, TRUE);
    gffi::g_free(path.cast());
}
