//! Remote machine data (explorer/remote_store.rs): the RemoteMachine
//! list in AppData, remotes.xml persistence, ~/.ssh/config discovery and
//! lookups. No widgets (unit-tested in tests/).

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

/// Zeroed memory of g_malloc() for a T whose all-zero value is valid
fn new0<T>() -> *mut T {
    // SAFETY: g_malloc0() aborts rather than return NULL
    unsafe { gffi::g_malloc0(std::mem::size_of::<T>()).cast() }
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


/// Machines in display order, owned by the store; NULL when empty
///
/// # Safety
/// `app` NULL or the application.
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
pub unsafe extern "C" fn remote_machine_add(app: *mut AppData, rm: *mut RemoteMachine) {
    let s = store(app);
    (*s).machines = gffi::g_list_append((*s).machines, rm.cast());
}

/// Remove a machine from the list and free it
///
/// # Safety
/// `app` the application, `rm` a machine.
pub unsafe extern "C" fn remote_machine_delete(app: *mut AppData, rm: *mut RemoteMachine) {
    let s = store(app);
    (*s).machines = gffi::g_list_remove((*s).machines, rm.cast());
    remote_machine_free(rm);
}

/// # Safety
/// `rm` NULL or a machine of g_malloc().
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
    let local = remote_mounts_dir(g::cstr(name).unwrap_or_default()).map_or(null_mut(), |d| g::strdup(&d));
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
    (*d).root = g::strdup(&r);
    gffi::g_ptr_array_add((*rm).disk_mounts.cast(), d.cast());
    local
}

/// Mount i of rm: 0 its mount_point and remote_path, then its disk mounts.
/// FALSE past the last one (or for a machine without a mount point).
///
/// # Safety
/// `rm` NULL or a machine, `local` and `root` NULL or writable.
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

/// remotes.xml, its folder made
fn remote_config_path() -> std::path::PathBuf {
    let dir = crate::core::app_paths::app_config_path();
    // Made private (as g_mkdir_with_parents(dir, 0700)): an existing
    // folder keeps its mode
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    let _ = builder.create(&dir);
    dir.join(REMOTES_XML_FILE.to_str().unwrap_or_default())
}

/// # Safety
/// `app` NULL or the application, `id` NULL or a C string.
pub unsafe extern "C" fn remote_find_by_id(app: *mut AppData, id: *const c_char) -> *mut RemoteMachine {
    match cstr(id) {
        Some(id) if !app.is_null() => find_machine(app, id),
        _ => null_mut(),
    }
}

/// The machine of this id, NULL if none
pub fn find_machine(app: *mut AppData, id: &[u8]) -> *mut RemoteMachine {
    remote_machines(app).into_iter().find(|&rm| machine(rm).is_some_and(|m| m.id_bytes().as_deref() == Some(id))).unwrap_or(null_mut())
}

/// The folder of this id, NULL if none
pub fn find_folder(app: *mut AppData, id: &[u8]) -> *mut RemoteFolder {
    remote_folders(app).into_iter().find(|&f| folder(f).is_some_and(|f| f.id_bytes().as_deref() == Some(id))).unwrap_or(null_mut())
}

/// # Safety
/// `app` NULL or the application, `id` NULL or a C string.
pub unsafe extern "C" fn remote_folder_find(app: *mut AppData, id: *const c_char) -> *mut RemoteFolder {
    match cstr(id) {
        Some(id) if !app.is_null() => find_folder(app, id),
        _ => null_mut(),
    }
}

/// Folder of a machine, NULL at the top level (or when its folder is gone)
///
/// # Safety
/// `app` NULL or the application, `rm` NULL or a machine.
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
        g::strdup(b"Folder")
    }
}

/// New folder appended to the folder list (icon NULL: the default)
///
/// # Safety
/// `app` NULL or the application, `name` and `icon` NULL or C strings.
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
    (*folder).icon = bookmark_folder_icon_normalize(crate::glib::cstr(icon)).as_ptr();
    (*folder).expanded = TRUE;
    let s = store(app);
    (*s).folders = gffi::g_list_append((*s).folders, folder.cast());
    folder
}

/// Remove and free a folder; its machines move to the top level
///
/// # Safety
/// `app` NULL or the application, `folder` NULL or one of its folders.
pub unsafe extern "C" fn remote_folder_remove(app: *mut AppData, folder: *mut RemoteFolder) {
    if app.is_null() || folder.is_null() {
        return;
    }
    for rm in items::<RemoteMachine>((*store(app)).machines) {
        if !rm.is_null() && cstr((*rm).folder_id) == cstr((*folder).id) {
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
pub unsafe extern "C" fn remote_folder_count(app: *mut AppData, folder: *const RemoteFolder) -> c_uint {
    let Some(id) = folder.as_ref().and_then(RemoteFolder::id_bytes).filter(|_| !app.is_null()) else { return 0 };
    remote_machines(app).into_iter().filter_map(machine).filter(|m| m.folder_id_bytes().as_deref() == Some(&id[..])).count() as c_uint
}

/// Put a machine in a folder (NULL: top level)
///
/// # Safety
/// `rm` NULL or a machine, `folder` NULL or a folder.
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
pub unsafe extern "C" fn remote_machine_target(rm: *const RemoteMachine) -> SshTarget {
    SshTarget { host: (*rm).host, user: (*rm).user, port: (*rm).port, identity_file: (*rm).identity_file }
}

/// Machine of the current workspace connection (app->current_remote_id), NULL if local
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_get_active_machine(app: *mut AppData) -> *mut RemoteMachine {
    if app.is_null() || (*app).current_remote_id.is_null() {
        return null_mut();
    }
    remote_find_by_id(app, (*app).current_remote_id)
}

// --- XML and SSH config persistence ----------------------------------------

/// A field of a machine or folder (an owned C string, NULL for none)
fn field(p: *const c_char) -> Option<Vec<u8>> {
    // SAFETY: the fields are NULL or C strings owned by their machine
    unsafe { cstr(p) }.map(<[u8]>::to_vec)
}

/// Replace an owned C string field
fn set_field(f: &mut *mut c_char, v: Option<&[u8]>) {
    // SAFETY: the field is NULL or a string of g_malloc() it owns
    unsafe { gffi::g_free((*f).cast()) };
    *f = v.map_or(null_mut(), g::strdup);
}

impl RemoteMachine {
    /// A new machine of g_malloc() (the C frees it with g_free()), every
    /// field NULL or 0
    pub fn alloc() -> *mut RemoteMachine {
        // zeroed memory is a valid machine (NULL strings, 0)
        new0::<RemoteMachine>()
    }
    pub fn id_bytes(&self) -> Option<Vec<u8>> {
        field(self.id)
    }
    pub fn name_bytes(&self) -> Option<Vec<u8>> {
        field(self.name)
    }
    pub fn host_bytes(&self) -> Option<Vec<u8>> {
        field(self.host)
    }
    pub fn user_bytes(&self) -> Option<Vec<u8>> {
        field(self.user)
    }
    pub fn remote_path_bytes(&self) -> Option<Vec<u8>> {
        field(self.remote_path)
    }
    pub fn identity_file_bytes(&self) -> Option<Vec<u8>> {
        field(self.identity_file)
    }
    pub fn mount_point_bytes(&self) -> Option<Vec<u8>> {
        field(self.mount_point)
    }
    pub fn folder_id_bytes(&self) -> Option<Vec<u8>> {
        field(self.folder_id)
    }
    /// Its name, else its host
    pub fn display_name(&self) -> Vec<u8> {
        self.name_bytes().or_else(|| self.host_bytes()).unwrap_or_default()
    }
    pub fn set_id(&mut self, v: Option<&[u8]>) {
        set_field(&mut self.id, v)
    }
    pub fn set_name(&mut self, v: Option<&[u8]>) {
        set_field(&mut self.name, v)
    }
    pub fn set_host(&mut self, v: Option<&[u8]>) {
        set_field(&mut self.host, v)
    }
    pub fn set_user(&mut self, v: Option<&[u8]>) {
        set_field(&mut self.user, v)
    }
    pub fn set_remote_path(&mut self, v: Option<&[u8]>) {
        set_field(&mut self.remote_path, v)
    }
    pub fn set_identity_file(&mut self, v: Option<&[u8]>) {
        set_field(&mut self.identity_file, v)
    }
    pub fn set_mount_point(&mut self, v: Option<&[u8]>) {
        set_field(&mut self.mount_point, v)
    }
    pub fn set_folder_id(&mut self, v: Option<&[u8]>) {
        set_field(&mut self.folder_id, v)
    }
    /// remote_machine_disk_local(): the local folder where the remote
    /// folder root is seen, None without a mount point
    pub fn disk_local(&mut self, root: &[u8]) -> Option<Vec<u8>> {
        let root = g::cstring(root);
        // SAFETY: a live machine, a C string; a new string back
        unsafe { g::take(remote_machine_disk_local(self, root.as_ptr())) }
    }
}

impl RemoteFolder {
    pub fn id_bytes(&self) -> Option<Vec<u8>> {
        field(self.id)
    }
    pub fn name_bytes(&self) -> Option<Vec<u8>> {
        field(self.name)
    }
    pub fn icon_bytes(&self) -> Option<Vec<u8>> {
        field(self.icon)
    }
    pub fn set_name(&mut self, v: Option<&[u8]>) {
        set_field(&mut self.name, v)
    }
}

/// The machine behind a pointer of the store
fn machine<'a>(rm: *mut RemoteMachine) -> Option<&'a mut RemoteMachine> {
    // SAFETY: NULL or a live machine of the store (main thread)
    unsafe { rm.as_mut() }
}

/// The machine behind a pointer of the store (NULL: None); used at once,
/// never kept across a call that may remove it
pub fn machine_ref<'a>(rm: *mut RemoteMachine) -> Option<&'a mut RemoteMachine> {
    machine(rm)
}

/// The machine of this id, None if none; used at once, as machine_ref()
pub fn find_machine_ref<'a>(app: *mut AppData, id: &[u8]) -> Option<&'a mut RemoteMachine> {
    machine(find_machine(app, id))
}

/// The workspace shown and the application on machine id (None: local)
pub fn set_current_remote(app: *mut AppData, id: Option<&[u8]>) {
    let dup = || id.map_or(null_mut(), g::strdup);
    // SAFETY: the application (step 6), its strings of g_malloc()
    unsafe {
        gffi::g_free((*app).current_remote_id.cast());
        (*app).current_remote_id = dup();
        if (*app).current_ws >= 0 && (*app).current_ws < (*app).num_workspaces {
            let cur = &mut (&mut (*app).workspaces)[(*app).current_ws as usize];
            gffi::g_free(cur.remote_id.cast());
            cur.remote_id = dup();
        }
    }
}

fn folder<'a>(f: *mut RemoteFolder) -> Option<&'a mut RemoteFolder> {
    // SAFETY: NULL or a live folder of the store (main thread)
    unsafe { f.as_mut() }
}

/// The machines of the store, in display order
pub fn remote_machines(app: *mut AppData) -> Vec<*mut RemoteMachine> {
    // SAFETY: NULL or the application; the store's list
    unsafe { items::<RemoteMachine>(remote_machine_list(app)) }.into_iter().filter(|rm| !rm.is_null()).collect()
}

/// The folders of the store, in display order
pub fn remote_folders(app: *mut AppData) -> Vec<*mut RemoteFolder> {
    // SAFETY: NULL or the application; the store's list
    unsafe { items::<RemoteFolder>(remote_folder_list(app)) }.into_iter().filter(|f| !f.is_null()).collect()
}

fn append_machine(app: *mut AppData, rm: *mut RemoteMachine) {
    // SAFETY: the application; the store takes the machine
    unsafe { remote_machine_add(app, rm) };
}

fn append_folder(app: *mut AppData, f: *mut RemoteFolder) {
    // SAFETY: the application; the store takes the folder
    unsafe {
        let s = store(app);
        (*s).folders = gffi::g_list_append((*s).folders, f.cast());
    }
}

fn folder_known(app: *mut AppData, id: &[u8]) -> bool {
    remote_folders(app).into_iter().filter_map(folder).any(|f| f.id_bytes().as_deref() == Some(id))
}

/// The remotes.xml reader: folders and machines appended to the store
struct RemotesXml {
    app: *mut AppData,
}

impl g::MarkupHandler for RemotesXml {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> g::MarkupFlow {
        let attr = |k: &[u8]| attrs.iter().find(|(n, _)| *n == k).map(|&(_, v)| v);
        if name == b"folder" {
            // <folder id="" name="" icon="" expanded=""/>
            let Some(id) = attr(b"id").filter(|i| !i.is_empty() && !folder_known(self.app, i)) else {
                return g::MarkupFlow::Go;
            };
            let name = attr(b"name").filter(|n| !n.is_empty()).unwrap_or(b"Folder");
            // zeroed memory is a valid folder
            let f = new0::<RemoteFolder>();
            if let Some(fo) = folder(f) {
                fo.id = g::strdup(id);
                fo.name = g::strdup(name);
                fo.icon = bookmark_folder_icon_normalize(attr(b"icon")).as_ptr();
                fo.expanded = (attr(b"expanded") != Some(b"false")) as Gboolean;
            }
            append_folder(self.app, f);
        } else if name == b"machine" {
            // <machine id="" name="" host="" user="" port="" path="" key="" folder=""/>
            let Some(host) = attr(b"host").filter(|h| !h.is_empty()) else { return g::MarkupFlow::Go };
            let rm = RemoteMachine::alloc();
            if let Some(m) = machine(rm) {
                let id = attr(b"id").map_or_else(|| format!("rem_{}", glib::random_int()).into_bytes(), <[u8]>::to_vec);
                m.set_id(Some(&id));
                m.set_name(Some(attr(b"name").unwrap_or(host)));
                m.set_host(Some(host));
                m.set_user(Some(attr(b"user").unwrap_or(b"")));
                let port = attr(b"port").map_or(0, g::atoi);
                m.port = if port > 0 { port } else { 22 };
                m.set_remote_path(Some(attr(b"path").unwrap_or(b"~")));
                m.set_identity_file(Some(attr(b"key").unwrap_or(b"")));
                m.from_ssh_config = FALSE;
                m.is_connected = FALSE;
                m.set_folder_id(attr(b"folder").filter(|f| !f.is_empty()));
            }
            append_machine(self.app, rm);
        }
        g::MarkupFlow::Go
    }
}

/// Append the machines saved in remotes.xml to the machine list (entities decoded)
fn parse_remotes_xml(app: *mut AppData, path: &std::path::Path) {
    let Ok(contents) = std::fs::read(path) else { return };
    if let Err(e) = g::markup_parse(&contents, 0, &mut RemotesXml { app }) {
        eprintln!("[ remotes.xml: {} ]", e.message());
    }
}

/// Add cur to the machines unless one has its name or host; else free it
fn add_unless_known(app: *mut AppData, cur: *mut RemoteMachine) {
    let Some(c) = machine(cur) else { return };
    let (name, host) = (c.name_bytes(), c.host_bytes());
    let exists = remote_machines(app).into_iter().filter_map(machine).any(|e| e.name_bytes() == name || e.host_bytes() == host);
    if exists {
        // SAFETY: a machine of g_malloc() no one else holds
        unsafe { remote_machine_free(cur) };
    } else {
        append_machine(app, cur);
    }
}

/// The machine read so far kept if it has a host, else freed
fn end_host(app: *mut AppData, cur: *mut RemoteMachine) {
    if machine(cur).is_some_and(|c| c.host_bytes().is_some_and(|h| !h.is_empty())) {
        add_unless_known(app, cur);
    } else if !cur.is_null() {
        // SAFETY: a machine of g_malloc() no one else holds
        unsafe { remote_machine_free(cur) };
    }
}

fn parse_ssh_config(app: *mut AppData) {
    let Some(home) = glib::home_dir().into_os_string().into_string().ok().filter(|h| !h.is_empty()) else { return };
    let Ok(text) = std::fs::read(std::path::Path::new(&home).join(".ssh").join("config")) else { return };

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
            end_host(app, std::mem::replace(&mut cur, null_mut()));
            // Ignore wildcard host patterns
            if !val.contains(&b'*') && !val.contains(&b'?') {
                cur = RemoteMachine::alloc();
                if let Some(c) = machine(cur) {
                    let mut id = b"ssh_".to_vec();
                    id.extend_from_slice(val);
                    c.set_id(Some(&id));
                    c.set_name(Some(val));
                    c.set_host(Some(val));
                    c.set_user(Some(b""));
                    c.port = 22;
                    c.set_remote_path(Some(b"~"));
                    c.set_identity_file(Some(b""));
                    c.from_ssh_config = TRUE;
                }
            }
        } else if let Some(c) = machine(cur) {
            if g::ascii_casecmp(key, b"HostName").is_eq() {
                c.set_host(Some(val));
            } else if g::ascii_casecmp(key, b"User").is_eq() {
                c.set_user(Some(val));
            } else if g::ascii_casecmp(key, b"Port").is_eq() {
                let p = g::atoi(val);
                if p > 0 {
                    c.port = p;
                }
            } else if g::ascii_casecmp(key, b"IdentityFile").is_eq() {
                c.set_identity_file(Some(val));
            }
        }
    }
    end_host(app, cur);
}

/// Drop the ~/.ssh/config machines that are not connected, then parse the file
/// again: new hosts appear, removed ones disappear, connected ones are kept.
///
/// # Safety
/// `app` NULL or the application.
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
pub unsafe extern "C" fn remote_init(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    (*app).current_remote_id = null_mut();
    parse_remotes_xml(app, &remote_config_path());
    parse_ssh_config(app);
}

/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_free(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    for rm in items::<RemoteMachine>(remote_machine_list(app)) {
        if !rm.is_null() {
            if (*rm).is_connected != FALSE && !(*rm).mount_point.is_null() {
                remote_mounts_unmount(g::cstr((*rm).mount_point).unwrap_or_default());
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

fn escape(s: Option<Vec<u8>>) -> Vec<u8> {
    g::markup_escape(&s.unwrap_or_default())
}

/// Write manually managed machines to remotes.xml
///
/// # Safety
/// `app` NULL or the application.
pub unsafe extern "C" fn remote_save(app: *mut AppData) {
    if !app.is_null() {
        save(app);
    }
}

fn save(app: *mut AppData) {
    let mut xml = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<remotes>\n".to_vec();
    for f in remote_folders(app).into_iter().filter_map(folder) {
        let expanded: &[u8] = if f.expanded != FALSE { b"true" } else { b"false" };
        xml.extend_from_slice(b"  <folder id=\"");
        xml.extend(escape(f.id_bytes()));
        xml.extend_from_slice(b"\" name=\"");
        xml.extend(escape(f.name_bytes()));
        xml.extend_from_slice(b"\" icon=\"");
        xml.extend(escape(f.icon_bytes()));
        xml.extend_from_slice(b"\" expanded=\"");
        xml.extend_from_slice(expanded);
        xml.extend_from_slice(b"\"/>\n");
    }
    for rm in remote_machines(app) {
        let Some(m) = machine(rm).filter(|m| m.from_ssh_config == FALSE) else {
            continue; // Keep ~/.ssh/config hosts separate from custom saved machines
        };
        let folder_id = m.folder_id_bytes().and_then(|id| folder(find_folder(app, &id))).and_then(|f| f.id_bytes());
        let parts: [(&[u8], Vec<u8>); 8] = [
            (b"  <machine id=\"", m.id_bytes().unwrap_or_default()),
            (b"\" name=\"", escape(m.name_bytes())),
            (b"\" host=\"", escape(m.host_bytes())),
            (b"\" user=\"", escape(m.user_bytes())),
            (b"\" port=\"", m.port.to_string().into_bytes()),
            (b"\" path=\"", escape(m.remote_path_bytes())),
            (b"\" key=\"", escape(m.identity_file_bytes())),
            (b"\" folder=\"", escape(folder_id)),
        ];
        for (k, v) in parts {
            xml.extend_from_slice(k);
            xml.extend(v);
        }
        xml.extend_from_slice(b"\"/>\n");
    }
    xml.extend_from_slice(b"</remotes>\n");
    let _ = glib::file_set_contents(remote_config_path(), &xml);
}
