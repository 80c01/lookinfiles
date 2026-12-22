//! remote_store (rust/lookin/src/explorer/remote_store.rs): ~/.ssh/config
//! discovery, remotes.xml persistence, folders, disk mounts. HOME and the
//! XDG directories point to a temporary directory.

use lookin::core::app_types::app_static;
use crate::support::Suite;
use lookin::core::app_types::AppData;
use lookin::explorer::remote_store::*;
use std::cell::RefCell;
use std::ffi::CStr;
use std::path::{Path, PathBuf};
use std::rc::Rc;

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
    let app = crate::support::app::app_new();
    remote_init(app_static(app));
    app
}

fn free_app(app: App) {
    remote_free(app_static(app));
    // SAFETY: an app of new_app()
    unsafe {
        (*app).current_remote_id.clear();
    }
}

fn s(v: Option<Vec<u8>>) -> Option<String> {
    v.map(|v| String::from_utf8(v).unwrap())
}

fn n_machines(app: App) -> usize {
    remote_machines(app_static(app)).len()
}

fn n_folders(app: App) -> usize {
    remote_folders(app_static(app)).len()
}

fn find(app: App, id: &str) -> Option<MachineRef> {
    find_machine(app_static(app), id.as_bytes())
}

fn m(app: App, id: &str) -> RemoteMachine {
    machine_copy(app_static(app), id.as_bytes()).expect("machine")
}

/// A machine with these fields (None: not set)
fn new_machine(id: &str, name: Option<&str>, host: &str) -> RemoteMachine {
    let mut rm = RemoteMachine::new();
    rm.set_id(Some(id.as_bytes()));
    rm.set_name(name.map(str::as_bytes));
    rm.set_host(Some(host.as_bytes()));
    rm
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

    let web = m(app, "ssh_web");
    assert_eq!(s(web.name_bytes()).as_deref(), Some("web"));
    assert_eq!(s(web.host_bytes()).as_deref(), Some("web.example.com"));
    assert_eq!(s(web.user_bytes()).as_deref(), Some("deploy"));
    assert_eq!(web.port, 2222);
    assert_eq!(s(web.identity_file_bytes()).as_deref(), Some("~/.ssh/id_web"));
    assert!(web.from_ssh_config);

    let plain = m(app, "ssh_plain");
    assert_eq!(s(plain.host_bytes()).as_deref(), Some("plain"));
    assert_eq!(plain.port, 22);
    assert_eq!(s(plain.remote_path_bytes()).as_deref(), Some("~"));
    free_app(app);
}

fn save_and_reload() {
    reset_files();
    write_ssh_config("Host fromssh\n    HostName ssh.example.com\n");
    let app = new_app();
    assert_eq!(n_machines(app), 1);

    let mut rm = new_machine("rem_1", Some("R&D <lab> \"main\""), "10.0.0.5");
    rm.set_user(Some(b"me"));
    rm.port = 2200;
    rm.set_remote_path(Some(b"/srv/data"));
    rm.set_identity_file(Some(b""));
    add_machine(app_static(app), rm);
    remote_save(app_static(app));
    free_app(app);

    let app = new_app();
    // Saved machine reloaded first, ssh config host merged after it
    assert_eq!(n_machines(app), 2);
    assert!(remote_machines(app_static(app))[0].borrow().id_bytes().as_deref() == Some(&b"rem_1"[..]));
    let back = m(app, "rem_1");
    assert_eq!(s(back.name_bytes()).as_deref(), Some("R&D <lab> \"main\""));
    assert_eq!(s(back.host_bytes()).as_deref(), Some("10.0.0.5"));
    assert_eq!(s(back.user_bytes()).as_deref(), Some("me"));
    assert_eq!(back.port, 2200);
    assert_eq!(s(back.remote_path_bytes()).as_deref(), Some("/srv/data"));
    assert!(!back.from_ssh_config);
    assert!(find(app, "ssh_fromssh").is_some());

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
    assert!(find(app, "rem_9").is_some());
    free_app(app);
}

fn active_machine() {
    reset_files();
    write_ssh_config("Host a\nHost b\n");
    let app = new_app();
    assert!(lookin::explorer::remote_store::active_machine(app_static(app)).is_none());
    set_current_remote(app_static(app), Some(b"ssh_b"));
    let a = lookin::explorer::remote_store::active_machine(app_static(app)).expect("active");
    assert_eq!(s(a.borrow().name_bytes()).as_deref(), Some("b"));
    assert!(find(app, "missing").is_none());
    set_current_remote(app_static(app), None);
    assert!(lookin::explorer::remote_store::active_machine(app_static(app)).is_none());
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
    find(app, "ssh_busy").unwrap().borrow_mut().is_connected = true;

    write_ssh_config("Host new\n");
    remote_reload_ssh_config(app_static(app));
    assert!(find(app, "rem_1").is_some()); // manual machine untouched
    assert!(find(app, "ssh_new").is_some()); // added to config
    assert!(find(app, "ssh_old").is_none()); // removed from config
    assert!(find(app, "ssh_busy").is_some()); // connected: kept
    assert_eq!(n_machines(app), 3);
    find(app, "ssh_busy").unwrap().borrow_mut().is_connected = false; // no unmount in free
    free_app(app);
}

fn folder_find(app: App, id: &[u8]) -> Option<FolderRef> {
    find_folder(app_static(app), id)
}

fn folders() {
    reset_files();
    write_ssh_config("Host fromssh\n");
    let app = new_app();
    let prod = add_folder(app_static(app), Some(b"Prod & <test>"), Some(b"starred")).unwrap();
    let empty = add_folder(app_static(app), Some(b""), Some(b"not-an-icon")).unwrap();
    assert_eq!(empty.borrow().name, b"Folder");
    assert_eq!(empty.borrow().icon, c"folder");
    let prod_id = prod.borrow().id.clone();
    assert!(prod_id.starts_with(b"rfold_"));
    assert!(prod_id != empty.borrow().id);

    let mut rm = new_machine("rem_f", Some("box"), "box.example.com");
    rm.set_user(Some(b""));
    rm.port = 22;
    rm.set_remote_path(Some(b"~"));
    rm.set_identity_file(Some(b""));
    rm.set_folder(Some(&prod.borrow()));
    add_machine(app_static(app), rm);
    prod.borrow_mut().expanded = false;
    assert_eq!(folder_count(app_static(app), &prod_id), 1);
    assert!(machine_folder(app_static(app), &m(app, "ssh_fromssh")).is_none());
    remote_save(app_static(app));
    free_app(app);

    let app = new_app();
    assert_eq!(n_folders(app), 2);
    let back = folder_find(app, &prod_id).expect("folder back");
    assert_eq!(back.borrow().name, b"Prod & <test>");
    assert_eq!(back.borrow().icon, c"starred");
    assert!(!back.borrow().expanded);
    assert!(machine_folder(app_static(app), &m(app, "rem_f")).is_some_and(|f| Rc::ptr_eq(&f, &back)));

    // Removing a folder moves its machines to the top level
    remove_folder(app_static(app), &back);
    assert!(folder_find(app, &prod_id).is_none());
    assert!(m(app, "rem_f").folder_id_bytes().is_none());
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
    assert!(find(app, "ssh_commented").is_none());
    assert!(find(app, "ssh_db?").is_none());
    assert!(find(app, "rem_e").is_none());
    let low = m(app, "ssh_lower");
    assert_eq!(s(low.host_bytes()).as_deref(), Some("low.example.com"));
    assert_eq!(low.port, 22);
    assert_eq!(m(app, "ssh_neg").port, 22);
    assert!(find(app, "ssh_last").is_some()); // the last host, no line after it
    let p = m(app, "rem_p");
    assert_eq!(p.port, 22);
    assert_eq!(s(p.name_bytes()).as_deref(), Some("p.example.com"));
    assert_eq!(s(p.user_bytes()).as_deref(), Some(""));
    assert_eq!(s(p.remote_path_bytes()).as_deref(), Some("~"));
    assert!(p.folder_id_bytes().is_none());
    assert_eq!(n_folders(app), 1);
    let first = remote_folders(app_static(app))[0].clone();
    assert_eq!(first.borrow().name, b"Folder");
    assert!(first.borrow().expanded); // only "false" folds
    // A folder added goes last
    let added = add_folder(app_static(app), None, None).unwrap();
    assert!(Rc::ptr_eq(remote_folders(app_static(app)).last().unwrap(), &added));
    let icon: &CStr = added.borrow().icon;
    assert_eq!(icon, c"folder");
    // A machine whose folder is gone is saved at the top level
    find(app, "rem_p").unwrap().borrow_mut().set_folder_id(Some(b"rfold_gone"));
    remote_save(app_static(app));
    free_app(app);
    let app = new_app();
    assert!(m(app, "rem_p").folder_id_bytes().is_none());
    free_app(app);
}

fn disk_local(rm: &mut RemoteMachine, root: &str) -> Option<String> {
    s(rm.disk_local(root.as_bytes()))
}

/// The mounts of rm as strings: (local, root)
fn mounts(rm: &RemoteMachine) -> Vec<(String, Option<String>)> {
    rm.mounts().into_iter().map(|(l, r)| (s(Some(l)).unwrap(), s(r))).collect()
}

/// RemoteMachine::disk_local() and mounts()
fn disks() {
    reset_files();
    let app = new_app();
    let mut rm = new_machine("rem_d", None, "d");
    rm.set_remote_path(Some(b"/home/u/"));
    assert_eq!(disk_local(&mut rm, "/mnt"), None); // no mount point
    assert!(rm.mounts().is_empty());
    let mount_point = tmp_home().join("mnt").to_str().unwrap().to_owned();
    rm.set_mount_point(Some(mount_point.as_bytes()));
    assert_eq!(disk_local(&mut rm, "rel"), None);
    assert_eq!(disk_local(&mut rm, ""), None);
    // Inside remote_path: below the mount point
    assert_eq!(disk_local(&mut rm, "/home/u"), Some(mount_point.clone()));
    let want = Path::new(&mount_point).join("src").to_str().unwrap().to_owned();
    assert_eq!(disk_local(&mut rm, "/home/u//src/"), Some(want));
    assert_eq!(rm.disk_mount_count(), 0);
    // Outside ("/home/uu" is not inside "/home/u"): a folder of its own
    let a = disk_local(&mut rm, "/home/uu//").unwrap();
    assert!(Path::new(&a).is_dir());
    let base = Path::new(&a).file_name().unwrap().to_str().unwrap().to_owned();
    assert_eq!(base, "disk-5cfb0247ac63-rem_d"); // sha1("/home/uu"), 12 digits
    assert_eq!(disk_local(&mut rm, "/home/uu").as_deref(), Some(a.as_str()));
    assert_eq!(rm.disk_mount_count(), 1);
    let b = disk_local(&mut rm, "/").unwrap();
    assert_eq!(rm.disk_mount_count(), 2);
    assert_eq!(disk_local(&mut rm, "//").as_deref(), Some(b.as_str())); // "/" again
    assert_eq!(rm.disk_mount_count(), 2);
    let ms = mounts(&rm);
    assert_eq!(ms.len(), 3);
    assert_eq!(ms[0], (mount_point.clone(), Some("/home/u/".to_owned())));
    assert_eq!(ms[1], (a.clone(), Some("/home/uu".to_owned())));
    assert_eq!(ms[2].1.as_deref(), Some("/"));
    // A copy keeps the mounts; clearing one leaves the other
    let copy = rm.clone();
    // Cleared: the folders removed
    rm.clear_disk_mounts();
    assert_eq!(rm.disk_mount_count(), 0);
    assert!(!Path::new(&a).exists());
    assert!(!Path::new(&b).exists());
    assert_eq!(mounts(&rm).len(), 1);
    assert_eq!(copy.disk_mount_count(), 2);
    // remote_path "/": everything is inside
    rm.set_remote_path(Some(b"/"));
    let want = Path::new(&mount_point).join("etc").to_str().unwrap().to_owned();
    assert_eq!(disk_local(&mut rm, "/etc/"), Some(want));
    assert_eq!(disk_local(&mut rm, "/"), Some(mount_point.clone()));
    // The target borrows the machine's strings
    rm.set_identity_file(Some(b"~/.ssh/k"));
    rm.port = 2222;
    let t = rm.target();
    // SAFETY: C strings of rm, alive while it is
    unsafe {
        assert_eq!(CStr::from_ptr(t.host).to_bytes(), b"d");
        assert_eq!(CStr::from_ptr(t.identity_file).to_bytes(), b"~/.ssh/k");
    }
    assert!(t.user.is_null());
    assert_eq!(t.port, 2222);
    // A machine deleted from the store loses its disk folders
    rm.set_remote_path(Some(b"/home/u"));
    let stored = add_machine(app_static(app), rm);
    let c = s(stored.borrow_mut().disk_local(b"/data")).unwrap();
    assert!(Path::new(&c).is_dir());
    delete_machine(app_static(app), &stored);
    assert!(find(app, "rem_d").is_none());
    assert!(!Path::new(&c).exists());
    free_app(app);
}
