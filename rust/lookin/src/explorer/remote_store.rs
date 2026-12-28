//! Remote machine data (explorer/remote_store.rs): the machines and folders
//! of the Machines view, remotes.xml persistence, ~/.ssh/config discovery
//! and lookups. No widgets (unit-tested in tests/).
//!
//! The machines and folders are Rust values held as `Rc<RefCell<..>>` in a
//! list owned by Rust; AppData keeps only an opaque pointer to it.
//! Borrow a machine briefly: never across a call that can run the main
//! loop (a dialog, a connection) or change the store; take a copy
//! (`Explorer::machine_copy()`) for such calls.

#![forbid(unsafe_code)]

use crate::core::app_types::{App, Explorer};
use crate::core::ssh_session::SshTarget;
use crate::explorer::remote_mounts::{remote_mounts_dir, remote_mounts_unmount};
use crate::glib as g;
use crate::notes::notebook_icons::bookmark_folder_icon_normalize;
use std::cell::RefCell;
use std::rc::Rc;

/// A machine of the store, shared
pub type MachineRef = Rc<RefCell<RemoteMachine>>;
/// A folder of the store, shared
pub type FolderRef = Rc<RefCell<RemoteFolder>>;

/// A disk of a connected machine opened outside its remote_path
#[derive(Clone, Debug)]
struct RemoteDiskMount {
    local: Vec<u8>,
    root: Vec<u8>,
}

/// Remote SSH Machine definition (RemoteMachine). The strings are C
/// strings so that an SshTarget can borrow them (`target()`).
#[derive(Clone, Debug, Default)]
pub struct RemoteMachine {
    id: Option<Vec<u8>>,
    name: Option<Vec<u8>>,
    host: Option<Vec<u8>>,
    user: Option<Vec<u8>>,
    pub port: i32,
    remote_path: Option<Vec<u8>>,
    identity_file: Option<Vec<u8>>,
    mount_point: Option<Vec<u8>>,
    pub is_connected: bool,
    pub from_ssh_config: bool,
    folder_id: Option<Vec<u8>>,
    disk_mounts: Vec<RemoteDiskMount>,
}

/// Folder grouping machines in the remote view (one level, no nesting)
#[derive(Clone, Debug)]
pub struct RemoteFolder {
    pub id: Vec<u8>,
    pub name: Vec<u8>,
    pub icon: &'static str, // one of NOTEBOOK_ICONS
    pub expanded: bool,
}

/// Machines and folders of the remote view, private to this file
#[derive(Default)]
struct RemoteStore {
    machines: RefCell<Vec<MachineRef>>, // in display order
    folders: RefCell<Vec<FolderRef>>,   // in display order
}

const REMOTES_XML_FILE: &str = "remotes.xml";

impl Explorer {
    /// The store, None before the first machine or folder
    fn remote_store(&self) -> Option<Rc<RemoteStore>> {
        self.ext.get::<RemoteStore>()
    }

    /// The store, made if needed
    fn remote_store_made(&self) -> Rc<RemoteStore> {
        self.ext.get_or_init::<RemoteStore>()
    }

    /// The machines of the store, in display order
    pub fn remote_machines(&self) -> Vec<MachineRef> {
        self.remote_store().map_or_else(Vec::new, |s| s.machines.borrow().clone())
    }

    /// The folders of the store, in display order
    pub fn remote_folders(&self) -> Vec<FolderRef> {
        self.remote_store().map_or_else(Vec::new, |s| s.folders.borrow().clone())
    }

    /// Append a new machine (the store takes it); the machine shared back
    pub fn add_machine(&self, m: RemoteMachine) -> MachineRef {
        let rm = Rc::new(RefCell::new(m));
        self.remote_store_made().machines.borrow_mut().push(rm.clone());
        rm
    }

    /// Remove a machine from the list (its disk folders removed)
    pub fn delete_machine(&self, rm: &MachineRef) {
        if let Some(s) = self.remote_store() {
            s.machines.borrow_mut().retain(|m| !Rc::ptr_eq(m, rm));
        }
        rm.borrow_mut().clear_disk_mounts();
    }

    /// The machine of this id, None if none
    pub fn find_machine(&self, id: &[u8]) -> Option<MachineRef> {
        let s = self.remote_store()?;
        let found = s.machines.borrow().iter().find(|m| m.borrow().id_is(id)).cloned();
        found
    }

    /// A copy of the machine of this id, None if none: for a call that may run
    /// the main loop or change the store
    pub fn machine_copy(&self, id: &[u8]) -> Option<RemoteMachine> {
        self.find_machine(id).map(|m| m.borrow().clone())
    }

    /// The folder of this id, None if none
    pub fn find_folder(&self, id: &[u8]) -> Option<FolderRef> {
        let s = self.remote_store()?;
        let found = s.folders.borrow().iter().find(|f| f.borrow().id == id).cloned();
        found
    }

    /// Folder of a machine, None at the top level (or when its folder is gone)
    pub fn machine_folder(&self, m: &RemoteMachine) -> Option<FolderRef> {
        self.find_folder(&m.folder_id_bytes()?)
    }
}

/// The name of a folder: name, or "Folder" when None or empty
fn folder_name(name: Option<&[u8]>) -> Vec<u8> {
    g::until_nul(name.filter(|n| !n.is_empty()).unwrap_or(b"Folder")).to_vec()
}

impl Explorer {
    /// New folder appended to the folder list (icon None: the default); None
    /// without an application
    pub fn add_folder(&self, name: Option<&[u8]>, icon: Option<&[u8]>) -> Option<FolderRef> {
        let id = loop {
            let id = format!("rfold_{}", glib::random_int()).into_bytes();
            if self.find_folder(&id).is_none() {
                break id;
            }
        };
        let f = Rc::new(RefCell::new(RemoteFolder {
            id,
            name: folder_name(name),
            icon: bookmark_folder_icon_normalize(icon),
            expanded: true,
        }));
        self.remote_store_made().folders.borrow_mut().push(f.clone());
        Some(f)
    }

    /// Remove a folder; its machines move to the top level
    pub fn remove_folder(&self, folder: &FolderRef) {
        let Some(s) = self.remote_store() else { return };
        let id = folder.borrow().id.clone();
        for rm in self.remote_machines() {
            let mut m = rm.borrow_mut();
            if m.folder_id_bytes().as_deref() == Some(&id[..]) {
                m.set_folder_id(None);
            }
        }
        s.folders.borrow_mut().retain(|f| !Rc::ptr_eq(f, folder));
    }

    /// Number of machines in the folder of this id
    pub fn folder_count(&self, folder_id: &[u8]) -> u32 {
        self.remote_machines().iter().filter(|m| m.borrow().folder_id_bytes().as_deref() == Some(folder_id)).count()
            as u32
    }

    /// Machine of the current workspace connection (remote_id),
    /// None if local
    pub fn active_machine(&self) -> Option<MachineRef> {
        let id = self.remote_id.get()?;
        self.find_machine(&id)
    }
}

/// The workspace shown and the application on machine id (None: local)
pub fn set_current_remote(app: App, id: Option<&[u8]>) {
    app.explorer.remote_id.set(id);
    if app.workspaces.current.get() >= 0 && app.workspaces.current.get() < app.workspaces.count.get() {
        let cur = &app.workspaces.layouts[app.workspaces.current.get() as usize];
        cur.remote_id.set(id);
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

fn bytes(f: &Option<Vec<u8>>) -> Option<Vec<u8>> {
    f.clone()
}

fn set(f: &mut Option<Vec<u8>>, v: Option<&[u8]>) {
    *f = v.map(<[u8]>::to_vec);
}

impl RemoteMachine {
    /// A new machine, every field None or 0
    pub fn new() -> RemoteMachine {
        RemoteMachine::default()
    }
    fn id_is(&self, id: &[u8]) -> bool {
        self.id.as_ref().is_some_and(|c| c == id)
    }
    pub fn id_bytes(&self) -> Option<Vec<u8>> {
        bytes(&self.id)
    }
    pub fn name_bytes(&self) -> Option<Vec<u8>> {
        bytes(&self.name)
    }
    pub fn host_bytes(&self) -> Option<Vec<u8>> {
        bytes(&self.host)
    }
    pub fn user_bytes(&self) -> Option<Vec<u8>> {
        bytes(&self.user)
    }
    pub fn remote_path_bytes(&self) -> Option<Vec<u8>> {
        bytes(&self.remote_path)
    }
    pub fn identity_file_bytes(&self) -> Option<Vec<u8>> {
        bytes(&self.identity_file)
    }
    pub fn mount_point_bytes(&self) -> Option<Vec<u8>> {
        bytes(&self.mount_point)
    }
    pub fn folder_id_bytes(&self) -> Option<Vec<u8>> {
        bytes(&self.folder_id)
    }
    /// Its name, else its host
    pub fn display_name(&self) -> Vec<u8> {
        self.name_bytes().or_else(|| self.host_bytes()).unwrap_or_default()
    }
    /// Its name when not empty, else its host (None without either)
    pub fn label(&self) -> Option<Vec<u8>> {
        self.name_bytes().filter(|n| !n.is_empty()).or_else(|| self.host_bytes())
    }
    pub fn set_id(&mut self, v: Option<&[u8]>) {
        set(&mut self.id, v)
    }
    pub fn set_name(&mut self, v: Option<&[u8]>) {
        set(&mut self.name, v)
    }
    pub fn set_host(&mut self, v: Option<&[u8]>) {
        set(&mut self.host, v)
    }
    pub fn set_user(&mut self, v: Option<&[u8]>) {
        set(&mut self.user, v)
    }
    pub fn set_remote_path(&mut self, v: Option<&[u8]>) {
        set(&mut self.remote_path, v)
    }
    pub fn set_identity_file(&mut self, v: Option<&[u8]>) {
        set(&mut self.identity_file, v)
    }
    pub fn set_mount_point(&mut self, v: Option<&[u8]>) {
        set(&mut self.mount_point, v)
    }
    pub fn set_folder_id(&mut self, v: Option<&[u8]>) {
        set(&mut self.folder_id, v)
    }
    /// Put the machine in a folder (None: top level)
    pub fn set_folder(&mut self, folder: Option<&RemoteFolder>) {
        self.set_folder_id(folder.map(|f| &f.id[..]))
    }

    /// Where ssh connects for the machine
    pub fn target(&self) -> SshTarget {
        let text = |s: &Option<Vec<u8>>| s.as_ref().map(|c| c.to_vec());
        SshTarget::new(
            &text(&self.host).unwrap_or_default(),
            text(&self.user).as_deref(),
            self.port,
            text(&self.identity_file).as_deref(),
        )
    }

    /// The mounts of the machine: (local folder, remote root), its
    /// mount_point and remote_path first, then its disk mounts; none
    /// without a mount point
    pub fn mounts(&self) -> Vec<(Vec<u8>, Option<Vec<u8>>)> {
        let Some(mount_point) = self.mount_point_bytes() else { return Vec::new() };
        let mut out = vec![(mount_point, self.remote_path_bytes())];
        out.extend(self.disk_mounts.iter().map(|d| (d.local.clone(), Some(d.root.clone()))));
        out
    }

    /// The local folder where the remote folder root is seen, None without
    /// a mount point or for a root not absolute
    pub fn disk_local(&mut self, root: &[u8]) -> Option<Vec<u8>> {
        let root = g::until_nul(root);
        let mount_point = self.mount_point_bytes()?;
        if root.first() != Some(&b'/') {
            return None;
        }
        let r = strip_root(root);
        // Inside the folder already mounted: no new mount
        if let Some(base) = self.remote_path_bytes().filter(|b| b.first() == Some(&b'/')) {
            let b = strip_root(&base);
            let n = b.len();
            let inside = b == b"/" || (r.starts_with(&b) && (r.len() == n || r[n] == b'/'));
            if inside {
                let mut rest: &[u8] = if b == b"/" { &r } else { &r[n..] };
                while rest.first() == Some(&b'/') {
                    rest = &rest[1..];
                }
                return Some(if rest.is_empty() { mount_point } else { g::build_filename(&mount_point, rest) });
            }
        }
        if let Some(d) = self.disk_mounts.iter().find(|d| d.root == r) {
            return Some(d.local.clone());
        }
        // A folder of its own, named after the machine and the disk (the same
        // each time), never below nor a prefix of mount_point
        let hash = glib::compute_checksum_for_data(glib::ChecksumType::Sha1, &r)
            .map(|h| h.as_bytes().to_vec())
            .unwrap_or_default();
        let mut name = b"disk-".to_vec();
        name.extend_from_slice(&hash[..hash.len().min(12)]);
        name.push(b'-');
        name.extend(self.id_bytes().unwrap_or_else(|| b"(null)".to_vec()));
        let local = remote_mounts_dir(&name)?;
        self.disk_mounts.push(RemoteDiskMount { local: local.clone(), root: r });
        Some(local)
    }

    /// Forget the disk mounts (at disconnect; their folders removed: empty,
    /// their files were only read over SFTP)
    pub fn clear_disk_mounts(&mut self) {
        for d in self.disk_mounts.drain(..) {
            let _ = std::fs::remove_dir(g::path_from_bytes(&d.local));
        }
    }

    /// Number of disk mounts
    pub fn disk_mount_count(&self) -> usize {
        self.disk_mounts.len()
    }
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
    dir.join(REMOTES_XML_FILE)
}

// --- XML and SSH config persistence ----------------------------------------

/// The remotes.xml reader: folders and machines appended to the store
struct RemotesXml {
    app: App,
}

impl g::MarkupHandler for RemotesXml {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> g::MarkupFlow {
        let attr = |k: &[u8]| attrs.iter().find(|(n, _)| *n == k).map(|&(_, v)| v);
        if name == b"folder" {
            // <folder id="" name="" icon="" expanded=""/>
            let Some(id) = attr(b"id").filter(|i| !i.is_empty() && self.app.explorer.find_folder(i).is_none()) else {
                return g::MarkupFlow::Go;
            };
            let f = RemoteFolder {
                id: g::until_nul(id).to_vec(),
                name: folder_name(attr(b"name")),
                icon: bookmark_folder_icon_normalize(attr(b"icon")),
                expanded: attr(b"expanded") != Some(b"false"),
            };
            self.app.explorer.remote_store_made().folders.borrow_mut().push(Rc::new(RefCell::new(f)));
        } else if name == b"machine" {
            // <machine id="" name="" host="" user="" port="" path="" key="" folder=""/>
            let Some(host) = attr(b"host").filter(|h| !h.is_empty()) else { return g::MarkupFlow::Go };
            let mut m = RemoteMachine::new();
            let id = attr(b"id").map_or_else(|| format!("rem_{}", glib::random_int()).into_bytes(), <[u8]>::to_vec);
            m.set_id(Some(&id));
            m.set_name(Some(attr(b"name").unwrap_or(host)));
            m.set_host(Some(host));
            m.set_user(Some(attr(b"user").unwrap_or(b"")));
            let port = attr(b"port").map_or(0, g::atoi);
            m.port = if port > 0 { port } else { 22 };
            m.set_remote_path(Some(attr(b"path").unwrap_or(b"~")));
            m.set_identity_file(Some(attr(b"key").unwrap_or(b"")));
            m.from_ssh_config = false;
            m.is_connected = false;
            m.set_folder_id(attr(b"folder").filter(|f| !f.is_empty()));
            self.app.explorer.add_machine(m);
        }
        g::MarkupFlow::Go
    }
}

/// Append the machines saved in remotes.xml to the machine list (entities decoded)
fn parse_remotes_xml(app: App, path: &std::path::Path) {
    let Ok(contents) = std::fs::read(path) else { return };
    if let Err(e) = g::markup_parse(&contents, 0, &mut RemotesXml { app }) {
        eprintln!("[ remotes.xml: {} ]", e.message());
    }
}

impl Explorer {
    /// The machine read so far added if it has a host and no machine has its
    /// name or its host (that of HostName)
    fn end_host(&self, cur: Option<(RemoteMachine, Vec<u8>)>) {
        let Some((c, host)) = cur else { return };
        let (name, host) = (c.name_bytes(), Some(host));
        let exists = self.remote_machines().iter().any(|e| {
            let e = e.borrow();
            e.name_bytes() == name || e.host_bytes() == host
        });
        if !exists {
            self.add_machine(c);
        }
    }

    fn parse_ssh_config(&self) {
        let Some(home) = glib::home_dir().into_os_string().into_string().ok().filter(|h| !h.is_empty()) else { return };
        let Ok(text) = std::fs::read(std::path::Path::new(&home).join(".ssh").join("config")) else { return };

        // With the address of its HostName. The machine keeps its name in the file
        // as host: ssh then applies all that the file says about it (ProxyJump,
        // StrictHostKeyChecking, HostKeyAlias...)
        let mut cur: Option<(RemoteMachine, Vec<u8>)> = None;
        for raw in text.split(|&c| c == b'\n') {
            let line = g::strip(raw);
            if line.first() == Some(&b'#') || line.is_empty() {
                continue;
            }
            // Filter non-empty tokens
            let clean: Vec<&[u8]> =
                line.split(|&c| c == b' ' || c == b'\t' || c == b'=').filter(|t| !t.is_empty()).collect();
            if clean.len() < 2 {
                continue;
            }
            let key = clean[0];
            let val = clean[1];
            if g::ascii_casecmp(key, b"Host").is_eq() {
                self.end_host(cur.take());
                // Ignore wildcard host patterns
                if !val.contains(&b'*') && !val.contains(&b'?') {
                    let mut c = RemoteMachine::new();
                    let mut id = b"ssh_".to_vec();
                    id.extend_from_slice(val);
                    c.set_id(Some(&id));
                    c.set_name(Some(val));
                    c.set_host(Some(val));
                    c.set_user(Some(b""));
                    c.port = 22;
                    c.set_remote_path(Some(b"~"));
                    c.set_identity_file(Some(b""));
                    c.from_ssh_config = true;
                    cur = Some((c, val.to_vec()));
                }
            } else if let Some((c, address)) = cur.as_mut() {
                if g::ascii_casecmp(key, b"HostName").is_eq() {
                    *address = val.to_vec();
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
        self.end_host(cur);
    }

    /// Drop the ~/.ssh/config machines that are not connected, then parse the file
    /// again: new hosts appear, removed ones disappear, connected ones are kept.
    pub fn remote_reload_ssh_config(&self) {
        if let Some(s) = self.remote_store() {
            let dropped: Vec<MachineRef> = {
                let mut machines = s.machines.borrow_mut();
                let (dropped, kept) = machines.drain(..).partition(|m| {
                    let m = m.borrow();
                    m.from_ssh_config && !m.is_connected
                });
                *machines = kept;
                dropped
            };
            for rm in dropped {
                rm.borrow_mut().clear_disk_mounts();
            }
        }
        self.parse_ssh_config();
    }
}

/// Load remotes.xml then merge ~/.ssh/config hosts into the machine list
pub fn remote_init(app: App) {
    app.explorer.remote_id.clear();
    parse_remotes_xml(app, &remote_config_path());
    app.explorer.parse_ssh_config();
}

impl Explorer {
    /// Unmount the connected machines and free the store
    pub fn remote_free(&self) {
        for rm in self.remote_machines() {
            let mut m = rm.borrow_mut();
            if let Some(mp) = m.mount_point_bytes().filter(|_| m.is_connected) {
                remote_mounts_unmount(&mp);
            }
            m.clear_disk_mounts();
        }
        // No borrow of the store left
        drop(self.ext.take::<RemoteStore>());
        self.remote_id.clear();
        self.remote_id.clear();
    }
}

fn escape(s: &[u8]) -> Vec<u8> {
    g::markup_escape(s)
}

impl Explorer {
    /// Write manually managed machines to remotes.xml
    pub fn remote_save(&self) {
        let mut xml = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<remotes>\n".to_vec();
        for f in self.remote_folders() {
            let f = f.borrow();
            let expanded: &[u8] = if f.expanded { b"true" } else { b"false" };
            xml.extend_from_slice(b"  <folder id=\"");
            xml.extend(escape(&f.id));
            xml.extend_from_slice(b"\" name=\"");
            xml.extend(escape(&f.name));
            xml.extend_from_slice(b"\" icon=\"");
            xml.extend(escape(f.icon.as_bytes()));
            xml.extend_from_slice(b"\" expanded=\"");
            xml.extend_from_slice(expanded);
            xml.extend_from_slice(b"\"/>\n");
        }
        for rm in self.remote_machines() {
            let m = rm.borrow();
            if m.from_ssh_config {
                continue; // Keep ~/.ssh/config hosts separate from custom saved machines
            }
            let folder_id = self.machine_folder(&m).map(|f| f.borrow().id.clone());
            let e = |v: Option<Vec<u8>>| escape(&v.unwrap_or_default());
            let parts: [(&[u8], Vec<u8>); 8] = [
                (b"  <machine id=\"", m.id_bytes().unwrap_or_default()),
                (b"\" name=\"", e(m.name_bytes())),
                (b"\" host=\"", e(m.host_bytes())),
                (b"\" user=\"", e(m.user_bytes())),
                (b"\" port=\"", m.port.to_string().into_bytes()),
                (b"\" path=\"", e(m.remote_path_bytes())),
                (b"\" key=\"", e(m.identity_file_bytes())),
                (b"\" folder=\"", e(folder_id)),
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
}
