//! remote_store (rust/lookin/src/explorer/remote_store.rs): ~/.ssh/config
//! discovery, remotes.xml persistence, folders, disk mounts. HOME and the
//! XDG directories point to a temporary directory.

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::core::app_types::AppData;
use lookin::explorer::remote_store::*;
use std::cell::RefCell;
use std::ffi::{c_char, CString};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "remote_store",
    display: false,
    cases: &[
        ("ssh_config", ssh_config),
        ("save_and_reload", save_and_reload),
        ("ssh_host_already_saved", ssh_host_already_saved),
        ("active_machine", active_machine),
        ("reload_ssh_config", reload_ssh_config),
        ("folders", folders),
        ("parse_edges", parse_edges),
        ("disks", disks),
    ],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static TMP_HOME: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

fn tmp_home() -> PathBuf {
    TMP_HOME.with_borrow(PathBuf::clone)
}

/// Must happen before any GLib call caches the user directories
fn init() {
    let home = crate::support::tmp_dir("remote_store_test_XXXXXX");
    crate::support::setenv("HOME", home.to_str().unwrap());
    crate::support::setenv("XDG_CONFIG_HOME", home.join("config").to_str().unwrap());
    crate::support::setenv("XDG_CACHE_HOME", home.join("cache").to_str().unwrap());
    TMP_HOME.set(home);
}

fn fini() {
    let _ = std::fs::remove_dir_all(tmp_home());
}

fn config_dir() -> PathBuf {
    tmp_home().join("config").join("lookinfiles")
}

fn write_file(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

fn write_ssh_config(contents: &str) {
    write_file(&tmp_home().join(".ssh").join("config"), contents);
}

fn write_remotes_xml(contents: &str) {
    write_file(&config_dir().join("remotes.xml"), contents);
}

fn reset_files() {
    let _ = std::fs::remove_file(tmp_home().join(".ssh").join("config"));
    let _ = std::fs::remove_file(config_dir().join("remotes.xml"));
}

type App = *mut AppData;

fn new_app() -> App {
    // SAFETY: AppData is plain data, all zero being g_new0()'s; freed by free_app()
    let app = Box::into_raw(Box::new(unsafe { std::mem::zeroed::<AppData>() }));
    // SAFETY: a new app
    unsafe { remote_init(app) };
    app
}

fn free_app(app: App) {
    // SAFETY: an app of new_app()
    unsafe {
        remote_free(app);
        glib::ffi::g_free((*app).current_remote_id.cast());
        drop(Box::from_raw(app));
    }
}

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a C string alive while compared
    unsafe { borrowed(p) }
}

fn dup(v: &str) -> *mut c_char {
    let c = cstr(v);
    // SAFETY: a g_malloc'd copy, owned by the machine
    unsafe { glib::ffi::g_strdup(c.as_ptr()) }
}

fn n_machines(app: App) -> u32 {
    // SAFETY: a live app; the list is the store's
    unsafe { glib::ffi::g_list_length(remote_machine_list(app).cast()) }
}

fn n_folders(app: App) -> u32 {
    // SAFETY: a live app; the list is the store's
    unsafe { glib::ffi::g_list_length(remote_folder_list(app).cast()) }
}

fn find(app: App, id: &str) -> *mut RemoteMachine {
    let i = cstr(id);
    // SAFETY: an app or NULL, a C string
    unsafe { remote_find_by_id(app, i.as_ptr()) }
}

fn m(rm: *mut RemoteMachine) -> &'static mut RemoteMachine {
    assert!(!rm.is_null());
    // SAFETY: a live machine of the store (or of the case)
    unsafe { &mut *rm }
}

fn new_machine() -> *mut RemoteMachine {
    // SAFETY: a zeroed RemoteMachine (g_new0), freed by the store or the case
    unsafe { glib::ffi::g_malloc0(std::mem::size_of::<RemoteMachine>()).cast() }
}

fn add_machine(app: App, rm: *mut RemoteMachine) {
    // SAFETY: the store takes the machine
    unsafe { remote_machine_add(app, rm) };
}

fn save(app: App) {
    // SAFETY: a live app
    unsafe { remote_save(app) };
}

fn ssh_config() {
    reset_files();
    write_ssh_config(concat!(
        "# comment\n",
        "Host web\n",
        "    HostName web.example.com\n",
        "    User deploy\n",
        "    Port=2222\n",
        "    IdentityFile ~/.ssh/id_web\n",
        "\n",
        "Host *.internal\n",
        "    User ignored\n",
        "Host plain\n"
    ));
    let app = new_app();
    assert_eq!(n_machines(app), 2);

    let web = m(find(app, "ssh_web"));
    assert_eq!(s(web.name), Some("web"));
    assert_eq!(s(web.host), Some("web.example.com"));
    assert_eq!(s(web.user), Some("deploy"));
    assert_eq!(web.port, 2222);
    assert_eq!(s(web.identity_file), Some("~/.ssh/id_web"));
    assert!(web.from_ssh_config != 0);

    let plain = m(find(app, "ssh_plain"));
    assert_eq!(s(plain.host), Some("plain"));
    assert_eq!(plain.port, 22);
    assert_eq!(s(plain.remote_path), Some("~"));
    free_app(app);
}

fn save_and_reload() {
    reset_files();
    write_ssh_config("Host fromssh\n    HostName ssh.example.com\n");
    let app = new_app();
    assert_eq!(n_machines(app), 1);

    let rm = m(new_machine());
    rm.id = dup("rem_1");
    rm.name = dup("R&D <lab> \"main\"");
    rm.host = dup("10.0.0.5");
    rm.user = dup("me");
    rm.port = 2200;
    rm.remote_path = dup("/srv/data");
    rm.identity_file = dup("");
    add_machine(app, rm);
    save(app);
    free_app(app);

    let app = new_app();
    // Saved machine reloaded first, ssh config host merged after it
    assert_eq!(n_machines(app), 2);
    let back = m(find(app, "rem_1"));
    assert_eq!(s(back.name), Some("R&D <lab> \"main\""));
    assert_eq!(s(back.host), Some("10.0.0.5"));
    assert_eq!(s(back.user), Some("me"));
    assert_eq!(back.port, 2200);
    assert_eq!(s(back.remote_path), Some("/srv/data"));
    assert!(back.from_ssh_config == 0);
    assert!(!find(app, "ssh_fromssh").is_null());

    // ~/.ssh/config hosts are never written to remotes.xml
    let xml = std::fs::read_to_string(config_dir().join("remotes.xml")).unwrap();
    assert!(!xml.contains("fromssh"));
    free_app(app);
}

fn ssh_host_already_saved() {
    reset_files();
    write_remotes_xml(concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<remotes>\n",
        "  <machine id=\"rem_9\" name=\"box\" host=\"box.example.com\" user=\"\" ",
        "port=\"22\" path=\"~\" key=\"\"/>\n</remotes>\n"
    ));
    write_ssh_config("Host other\n    HostName box.example.com\n");
    let app = new_app();
    // Same host as a saved machine: the ssh config entry is skipped
    assert_eq!(n_machines(app), 1);
    assert!(!find(app, "rem_9").is_null());
    free_app(app);
}

fn active(app: App) -> *mut RemoteMachine {
    // SAFETY: a live app
    unsafe { remote_get_active_machine(app) }
}

fn active_machine() {
    reset_files();
    write_ssh_config("Host a\nHost b\n");
    let app = new_app();
    assert!(active(app).is_null());
    // SAFETY: the app's field, freed by free_app()
    unsafe { (*app).current_remote_id = dup("ssh_b") };
    let a = m(active(app));
    assert_eq!(s(a.name), Some("b"));
    assert!(find(app, "missing").is_null());
    assert!(find(null_mut(), "ssh_a").is_null());
    free_app(app);
}

fn reload_ssh_config() {
    reset_files();
    write_remotes_xml(concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<remotes>\n",
        "  <machine id=\"rem_1\" name=\"manual\" host=\"10.0.0.1\" user=\"\" ",
        "port=\"22\" path=\"~\" key=\"\"/>\n</remotes>\n"
    ));
    write_ssh_config("Host old\nHost busy\n");
    let app = new_app();
    assert_eq!(n_machines(app), 3);
    m(find(app, "ssh_busy")).is_connected = 1;

    write_ssh_config("Host new\n");
    // SAFETY: a live app
    unsafe { remote_reload_ssh_config(app) };
    assert!(!find(app, "rem_1").is_null()); // manual machine untouched
    assert!(!find(app, "ssh_new").is_null()); // added to config
    assert!(find(app, "ssh_old").is_null()); // removed from config
    assert!(!find(app, "ssh_busy").is_null()); // connected: kept
    assert_eq!(n_machines(app), 3);
    m(find(app, "ssh_busy")).is_connected = 0; // no unmount in free
    free_app(app);
}

fn folder_add(app: App, name: Option<&str>, icon: Option<&str>) -> *mut RemoteFolder {
    let (n, i) = (name.map(cstr), icon.map(cstr));
    let p = |c: &Option<CString>| c.as_ref().map_or(null(), |c| c.as_ptr());
    // SAFETY: an app or NULL, C strings or NULL
    unsafe { remote_folder_add(app, p(&n), p(&i)) }
}

fn f(folder: *mut RemoteFolder) -> &'static mut RemoteFolder {
    assert!(!folder.is_null());
    // SAFETY: a live folder of the store
    unsafe { &mut *folder }
}

fn folder_find(app: App, id: &str) -> *mut RemoteFolder {
    let i = cstr(id);
    // SAFETY: a live app, a C string
    unsafe { remote_folder_find(app, i.as_ptr()) }
}

fn machine_folder(app: App, rm: *mut RemoteMachine) -> *mut RemoteFolder {
    // SAFETY: a live app and machine
    unsafe { remote_machine_folder(app, rm) }
}

fn folders() {
    reset_files();
    write_ssh_config("Host fromssh\n");
    let app = new_app();
    let prod = folder_add(app, Some("Prod & <test>"), Some("starred"));
    let empty = f(folder_add(app, Some(""), Some("not-an-icon")));
    assert_eq!(s(empty.name), Some("Folder"));
    assert_eq!(s(empty.icon), Some("folder"));
    let prod_id = s(f(prod).id).unwrap().to_owned();

    let rm = m(new_machine());
    rm.id = dup("rem_f");
    rm.name = dup("box");
    rm.host = dup("box.example.com");
    rm.user = dup("");
    rm.port = 22;
    rm.remote_path = dup("~");
    rm.identity_file = dup("");
    // SAFETY: a machine and a folder
    unsafe { remote_machine_set_folder(rm, prod) };
    add_machine(app, rm);
    f(prod).expanded = 0;
    // SAFETY: a live app and folder
    assert_eq!(unsafe { remote_folder_count(app, prod) }, 1);
    assert!(machine_folder(app, find(app, "ssh_fromssh")).is_null());
    save(app);
    free_app(app);

    let app = new_app();
    assert_eq!(n_folders(app), 2);
    let back = folder_find(app, &prod_id);
    assert!(!back.is_null());
    assert_eq!(s(f(back).name), Some("Prod & <test>"));
    assert_eq!(s(f(back).icon), Some("starred"));
    assert!(f(back).expanded == 0);
    let bx = find(app, "rem_f");
    assert!(machine_folder(app, bx) == back);

    // Removing a folder moves its machines to the top level
    // SAFETY: a live app and folder
    unsafe { remote_folder_remove(app, back) };
    assert!(folder_find(app, &prod_id).is_null());
    assert!(m(bx).folder_id.is_null());
    assert_eq!(n_folders(app), 1);
    free_app(app);
}

/// ssh config and remotes.xml edge cases: comments, '?' patterns, keys in
/// any case with "=" or tabs, bad ports, an empty host, a folder repeated
fn parse_edges() {
    reset_files();
    write_ssh_config(concat!(
        "#Host commented\n",
        "Host db?\n",
        "Host\tlower\n",
        "\tHOSTNAME=low.example.com\n",
        "\tport 0\n",
        "Host neg\n",
        "  Port -3\n",
        "Host last\n"
    ));
    write_remotes_xml(concat!(
        "<?xml version=\"1.0\"?>\n<remotes>\n",
        "  <folder id=\"rfold_1\" name=\"\" icon=\"\" expanded=\"no\"/>\n",
        "  <folder id=\"rfold_1\" name=\"again\"/>\n",
        "  <machine id=\"rem_e\" host=\"\"/>\n",
        "  <machine id=\"rem_p\" host=\"p.example.com\" port=\"0\" folder=\"\"/>\n",
        "</remotes>\n"
    ));
    let app = new_app();
    assert!(find(app, "ssh_commented").is_null());
    assert!(find(app, "ssh_db?").is_null());
    assert!(find(app, "rem_e").is_null());
    let low = m(find(app, "ssh_lower"));
    assert_eq!(s(low.host), Some("low.example.com"));
    assert_eq!(low.port, 22);
    assert_eq!(m(find(app, "ssh_neg")).port, 22);
    assert!(!find(app, "ssh_last").is_null()); // the last host, no line after it
    let p = m(find(app, "rem_p"));
    assert_eq!(p.port, 22);
    assert_eq!(s(p.name), Some("p.example.com"));
    assert_eq!(s(p.user), Some(""));
    assert_eq!(s(p.remote_path), Some("~"));
    assert!(p.folder_id.is_null());
    assert_eq!(n_folders(app), 1);
    // SAFETY: the store's folder list, not empty
    let first = unsafe { (*remote_folder_list(app)).data } as *mut RemoteFolder;
    assert_eq!(s(f(first).name), Some("Folder"));
    assert!(f(first).expanded != 0); // only "false" folds
    // A folder added goes last
    let added = folder_add(app, None, None);
    // SAFETY: the store's folder list
    assert!(unsafe { (*glib::ffi::g_list_last(remote_folder_list(app).cast())).data } == added.cast());
    assert!(folder_add(null_mut(), Some("x"), None).is_null());
    // A machine whose folder is gone is saved at the top level
    // SAFETY: the machine's g_malloc'd field
    unsafe { glib::ffi::g_free(p.folder_id.cast()) };
    p.folder_id = dup("rfold_gone");
    save(app);
    free_app(app);
    let app = new_app();
    assert!(m(find(app, "rem_p")).folder_id.is_null());
    free_app(app);
}

fn disk_local(rm: *mut RemoteMachine, root: Option<&str>) -> Option<String> {
    let r = root.map(cstr);
    // SAFETY: a machine, NULL or a C string; the path is g_malloc'd
    unsafe { owned(remote_machine_disk_local(rm, r.as_ref().map_or(null(), |r| r.as_ptr()))) }
}

fn mount_nth(rm: *mut RemoteMachine, i: u32, out: Option<(&mut *const c_char, &mut *const c_char)>) -> bool {
    let (l, r) = match out {
        Some((l, r)) => (l as *mut *const c_char, r as *mut *const c_char),
        None => (null_mut(), null_mut()),
    };
    // SAFETY: a machine, NULL or out locations
    unsafe { remote_machine_mount_nth(rm, i, l, r) != 0 }
}

fn n_disk_mounts(rm: &RemoteMachine) -> u32 {
    // SAFETY: the machine's GPtrArray
    unsafe { (*rm.disk_mounts).len }
}

/// remote_machine_disk_local() and remote_machine_mount_nth()
fn disks() {
    reset_files();
    let app = new_app();
    let rmp = new_machine();
    let rm = m(rmp);
    rm.id = dup("rem_d");
    rm.host = dup("d");
    rm.remote_path = dup("/home/u/");
    assert_eq!(disk_local(rmp, Some("/mnt")), None); // no mount point
    assert!(!mount_nth(rmp, 0, None));
    let mount_point = tmp_home().join("mnt").to_str().unwrap().to_owned();
    rm.mount_point = dup(&mount_point);
    assert_eq!(disk_local(rmp, Some("rel")), None);
    assert_eq!(disk_local(rmp, None), None);
    // Inside remote_path: below the mount point
    assert_eq!(disk_local(rmp, Some("/home/u")), Some(mount_point.clone()));
    let want = Path::new(&mount_point).join("src").to_str().unwrap().to_owned();
    assert_eq!(disk_local(rmp, Some("/home/u//src/")), Some(want));
    assert!(rm.disk_mounts.is_null());
    // Outside ("/home/uu" is not inside "/home/u"): a folder of its own
    let a = disk_local(rmp, Some("/home/uu//")).unwrap();
    assert!(Path::new(&a).is_dir());
    let base = Path::new(&a).file_name().unwrap().to_str().unwrap().to_owned();
    assert_eq!(base, "disk-5cfb0247ac63-rem_d"); // sha1("/home/uu"), 12 digits
    assert_eq!(disk_local(rmp, Some("/home/uu")).as_deref(), Some(a.as_str()));
    assert_eq!(n_disk_mounts(rm), 1);
    let b = disk_local(rmp, Some("/")).unwrap();
    assert_eq!(n_disk_mounts(rm), 2);
    assert_eq!(disk_local(rmp, Some("//")).as_deref(), Some(b.as_str())); // "/" again
    assert_eq!(n_disk_mounts(rm), 2);
    let (mut local, mut root): (*const c_char, *const c_char) = (null(), null());
    assert!(mount_nth(rmp, 0, Some((&mut local, &mut root))));
    assert_eq!(s(local), Some(mount_point.as_str()));
    assert_eq!(s(root), Some("/home/u/"));
    assert!(mount_nth(rmp, 1, Some((&mut local, &mut root))));
    assert_eq!(s(local), Some(a.as_str()));
    assert_eq!(s(root), Some("/home/uu"));
    assert!(mount_nth(rmp, 2, Some((&mut local, &mut root))));
    assert_eq!(s(root), Some("/"));
    assert!(!mount_nth(rmp, 3, Some((&mut local, &mut root))));
    assert!(mount_nth(rmp, 2, None));
    // Cleared: the folders removed
    // SAFETY: a machine
    unsafe { remote_machine_clear_disk_mounts(rmp) };
    assert!(rm.disk_mounts.is_null());
    assert!(!Path::new(&a).exists());
    assert!(!Path::new(&b).exists());
    assert!(!mount_nth(rmp, 1, Some((&mut local, &mut root))));
    // remote_path "/": everything is inside
    // SAFETY: the machine's g_malloc'd field
    unsafe { glib::ffi::g_free(rm.remote_path.cast()) };
    rm.remote_path = dup("/");
    let want = Path::new(&mount_point).join("etc").to_str().unwrap().to_owned();
    assert_eq!(disk_local(rmp, Some("/etc/")), Some(want));
    assert_eq!(disk_local(rmp, Some("/")), Some(mount_point.clone()));
    // SAFETY: a machine
    let t = unsafe { remote_machine_target(rmp) };
    assert!(t.host == rm.host.cast_const() && t.identity_file == rm.identity_file.cast_const());
    // SAFETY: the machine made by the case
    unsafe { remote_machine_free(rmp) };
    free_app(app);
}
