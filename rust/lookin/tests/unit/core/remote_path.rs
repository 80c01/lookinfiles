//! remote_path (rust/lookin/src/core/remote_path.rs): paths of a mounted
//! remote machine shown as "<machine>:<remote path>" and read back.

use crate::support::{borrowed, cstr, owned, setenv, tmp_dir, Suite};
use glib::ffi::{g_free, g_malloc0, g_strdup};
use lookin::core::app_events::{app_events_free, app_notice_get};
use lookin::core::app_types::AppData;
use lookin::core::remote_path::{
    remote_path_active, remote_path_display, remote_path_display_name, remote_path_display_parent, remote_path_locate,
    remote_path_map_from_display, remote_path_map_to_display, remote_path_parse, remote_path_refuse,
};
use lookin::core::ssh_session::SshTarget;
use lookin::core::vfs::{vfs_mount, vfs_unmount};
use lookin::explorer::remote_store::{add_machine, remote_free, MachineRef, RemoteMachine};
use std::ffi::{c_char, CString};
use std::path::Path;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "remote_path",
    display: false,
    cases: &[
        ("disk_mounts", disk_mounts),
        ("to_display", to_display),
        ("from_display", from_display),
        ("connected_machines", connected_machines),
        ("edges", edges),
    ],
    ..Suite::BASE
};

const MOUNT: &str = "/run/user/1000/lookinfiles/remotes/rem_1";

fn m(rest: &str) -> String {
    format!("{MOUNT}{rest}")
}

fn c(s: Option<&str>) -> Option<CString> {
    s.map(cstr)
}

fn p(s: &Option<CString>) -> *const c_char {
    s.as_ref().map_or(null(), |c| c.as_ptr())
}

/// g_strdup() of s (NULL for None)
fn dup(s: Option<&str>) -> *mut c_char {
    let cs = c(s);
    // SAFETY: a C string or NULL
    unsafe { g_strdup(p(&cs)) }
}

/// Replace a g_malloc'd string field
fn set(field: &mut *mut c_char, s: Option<&str>) {
    // SAFETY: the field holds NULL or a g_malloc'd string
    unsafe { g_free((*field).cast()) };
    *field = dup(s);
}

fn new_app() -> *mut AppData {
    // SAFETY: a zeroed AppData as g_new0() gives
    unsafe { g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData }
}

/// A machine with these fields (None: not set), added to app
fn add(app: *mut AppData, id: &str, name: Option<&str>, host: Option<&str>, remote_path: Option<&str>, mount: Option<&str>,
       connected: bool) -> MachineRef {
    let mut rm = RemoteMachine::new();
    rm.set_id(Some(id.as_bytes()));
    rm.set_name(name.map(str::as_bytes));
    rm.set_host(host.map(str::as_bytes));
    rm.set_remote_path(remote_path.map(str::as_bytes));
    rm.set_mount_point(mount.map(str::as_bytes));
    rm.is_connected = connected;
    add_machine(app, rm)
}

fn map_to(path: &str, mount: &str, name: &str, root: Option<&str>) -> Option<String> {
    let (a, b, n, r) = (cstr(path), cstr(mount), cstr(name), c(root));
    // SAFETY: C strings or NULL; the text handed over
    unsafe { owned(remote_path_map_to_display(a.as_ptr(), b.as_ptr(), n.as_ptr(), p(&r))) }
}

/// remote_path_map_from_display(); out starts as a non-NULL marker as in the C
fn map_from(text: &str, mount: &str, name: &str, root: Option<&str>) -> (bool, Option<String>) {
    let (t, mo, n, r) = (cstr(text), cstr(mount), cstr(name), c(root));
    let mut out: *mut c_char = c"unset".as_ptr() as *mut c_char;
    // SAFETY: C strings or NULL; out set by the callee (NULL or handed over)
    unsafe {
        let named = remote_path_map_from_display(t.as_ptr(), mo.as_ptr(), n.as_ptr(), p(&r), &mut out) != 0;
        (named, owned(out))
    }
}

fn display(app: *mut AppData, path: &str) -> Option<String> {
    let a = cstr(path);
    // SAFETY: an app of ours; a C string; the text handed over
    unsafe { owned(remote_path_display(app, a.as_ptr())) }
}

fn display_name(app: *mut AppData, path: &str) -> Option<String> {
    let a = cstr(path);
    // SAFETY: as display()
    unsafe { owned(remote_path_display_name(app, a.as_ptr())) }
}

fn display_parent(app: *mut AppData, path: &str) -> Option<String> {
    let a = cstr(path);
    // SAFETY: as display()
    unsafe { owned(remote_path_display_parent(app, a.as_ptr())) }
}

fn parse(app: *mut AppData, text: &str, local: &mut Option<String>) -> bool {
    let t = cstr(text);
    let mut out: *mut c_char = null_mut();
    // SAFETY: an app of ours; a C string; out handed over
    let r = unsafe { remote_path_parse(app, t.as_ptr(), &mut out) } != 0;
    // SAFETY: NULL or a string handed over
    *local = unsafe { owned(out) };
    r
}

fn disk_local(rm: &MachineRef, root: &str) -> Option<String> {
    rm.borrow_mut().disk_local(root.as_bytes()).map(|v| String::from_utf8(v).unwrap())
}

fn check_display(path: &str, root: Option<&str>, expected: Option<&str>) {
    assert_eq!(map_to(path, MOUNT, "srv", root).as_deref(), expected);
}

fn to_display() {
    check_display(MOUNT, None, Some("srv:~"));
    check_display(&m("/"), Some("~"), Some("srv:~"));
    check_display(&m("/projects/a.txt"), None, Some("srv:~/projects/a.txt"));
    check_display(&m("/projects"), Some("/srv/data/"), Some("srv:/srv/data/projects"));
    check_display(&m("/etc/hosts"), Some("/"), Some("srv:/etc/hosts"));
    check_display(MOUNT, Some("/"), Some("srv:/"));
    // Outside the mount, or a sibling folder sharing its prefix
    check_display("/home/me/a.txt", None, None);
    check_display(&m("2/a.txt"), None, None);
    assert_eq!(map_to(&m("/x"), &m("/"), "srv", None).as_deref(), Some("srv:~/x"));
}

/// local: expected local path, None when outside the mount; named: whether
/// the text names the machine
fn check_parse(text: &str, root: Option<&str>, named: bool, local: Option<&str>) {
    let (n, out) = map_from(text, MOUNT, "srv", root);
    assert_eq!(n, named);
    assert_eq!(out.as_deref(), local);
}

fn from_display() {
    check_parse("srv:~", None, true, Some(MOUNT));
    check_parse("srv:", None, true, Some(MOUNT));
    check_parse("  srv:~/projects/a.txt ", None, true, Some(&m("/projects/a.txt")));
    check_parse("srv:projects", None, true, Some(&m("/projects")));
    check_parse("srv:/srv/data/x", Some("/srv/data"), true, Some(&m("/x")));
    check_parse("srv:/srv/data", Some("/srv/data/"), true, Some(MOUNT));
    check_parse("srv:/etc/hosts", Some("/"), true, Some(&m("/etc/hosts")));
    check_parse("srv:~/a/../b", None, true, Some(&m("/b")));
    // Named, but out of the mounted folder
    check_parse("srv:/etc", None, true, None);
    check_parse("srv:/srv/database", Some("/srv/data"), true, None);
    check_parse("srv:~/../other", None, true, None);
    // Not this machine
    check_parse("/home/me", None, false, None);
    check_parse("srv2:~", None, false, None);
    check_parse("sr:~", None, false, None);
}

fn empty_target() -> SshTarget {
    SshTarget { host: null(), user: null(), port: 0, identity_file: null() }
}

fn connected_machines() {
    let app = new_app();
    add(app, "rem_0", Some("srv"), Some("off.example"), None, Some("/mnt/off"), false);
    let on = add(app, "rem_1", None, Some("srv.example"), Some("/data"), Some(MOUNT), true);

    assert_eq!(display(app, &m("/a")).as_deref(), Some("srv.example:/data/a")); // no name: the host
    assert_eq!(display(app, "/mnt/off/a").as_deref(), Some("/mnt/off/a")); // not connected

    let mut local = None;
    assert!(parse(app, "srv.example:/data/b", &mut local));
    assert_eq!(local.as_deref(), Some(m("/b").as_str()));
    assert!(!parse(app, "srv:~/b", &mut local));
    assert!(local.is_none());
    assert!(!parse(app, "/tmp", &mut local));

    let mut t = empty_target();
    let mut remote: *mut c_char = null_mut();
    let mut machine: *mut c_char = null_mut();
    let nb = cstr(&m("/nb/a.ipynb"));
    // SAFETY: an app of ours; C strings; outputs handed over
    unsafe {
        assert!(remote_path_locate(app, nb.as_ptr(), &mut t, &mut remote, &mut machine) != 0);
        assert_eq!(borrowed(t.host), Some("srv.example"));
        assert_eq!(owned(remote).as_deref(), Some("/data/nb/a.ipynb"));
        assert_eq!(owned(machine).as_deref(), Some("srv.example"));
        assert!(remote_path_locate(app, c"/mnt/off/a".as_ptr(), &mut t, &mut remote, &mut machine) == 0); // not connected
        assert!(remote.is_null());
    }

    // Names and parents, as the previews and menus show them
    let names: &[(String, &str, Option<&str>)] = &[
        (MOUNT.to_string(), "srv.example", Some("")), // the machine's folder: the machine
        (m("/"), "srv.example", Some("")),
        (m("/a"), "a", Some("srv.example:/data")),
        (m("/a/b.txt"), "b.txt", Some("srv.example:/data/a")),
        ("/mnt/off/a".to_string(), "a", None), // not connected
        ("/tmp/x".to_string(), "x", None),
    ];
    for (path, name, parent) in names {
        assert_eq!(display_name(app, path).as_deref(), Some(*name));
        assert_eq!(display_parent(app, path).as_deref(), *parent);
    }
    on.borrow_mut().set_remote_path(Some(b"/"));
    assert_eq!(display_parent(app, &m("/etc")).as_deref(), Some("srv.example:/"));
    on.borrow_mut().set_remote_path(Some(b"~"));
    assert_eq!(display_parent(app, &m("/a")).as_deref(), Some("srv.example:~"));

    // SAFETY: an app of ours; outputs handed over
    unsafe {
        assert!(remote_path_active(app, &mut t, &mut machine) == 0); // no workspace machine
        (*app).current_remote_id = dup(Some("rem_1"));
        assert!(remote_path_active(app, &mut t, &mut machine) != 0);
        assert_eq!(owned(machine).as_deref(), Some("srv.example"));
        set(&mut (*app).current_remote_id, Some("rem_0")); // not connected
        assert!(remote_path_active(app, &mut t, &mut machine) == 0);
        set(&mut (*app).current_remote_id, None);
    }
    on.borrow_mut().is_connected = false; // remote_free() would unmount it
    remote_free(app);
    // SAFETY: the app of ours
    unsafe { g_free(app.cast()) };
}

/// The empty folders of a runtime directory of the test, then itself
fn remove_runtime(runtime: &Path) {
    let _ = std::fs::remove_dir(runtime.join("lookinfiles").join("remotes"));
    let _ = std::fs::remove_dir(runtime.join("lookinfiles"));
    let _ = std::fs::remove_dir(runtime);
}

/// A disk outside the remote directory gets a mount of its own, seen as
/// "machine:/mnt/data/..." everywhere
fn disk_mounts() {
    let runtime = tmp_dir("lookin-rp-XXXXXX");
    setenv("XDG_RUNTIME_DIR", runtime.to_str().unwrap());
    let app = new_app();
    let rm = add(app, "rem_9", Some("box"), Some("box.example"), Some("~"), Some(MOUNT), true);

    let disk = disk_local(&rm, "/mnt/data/").expect("a disk mount");
    assert!(Path::new(&disk).is_dir());
    assert!(!disk.starts_with(MOUNT));
    let again = disk_local(&rm, "/mnt/data"); // the same one
    assert_eq!(again.as_deref(), Some(disk.as_str()));
    let mounts = rm.borrow().mounts();
    assert_eq!(mounts.len(), 2);
    assert_eq!(mounts[1], (disk.as_bytes().to_vec(), Some(b"/mnt/data".to_vec())));

    let inside = Path::new(&disk).join("a").join("b.txt").to_str().unwrap().to_string();
    assert_eq!(display(app, &inside).as_deref(), Some("box:/mnt/data/a/b.txt"));
    assert_eq!(display_name(app, &disk).as_deref(), Some("data"));
    assert_eq!(display_parent(app, &inside).as_deref(), Some("box:/mnt/data/a"));
    let mut remote: *mut c_char = null_mut();
    let ic = cstr(&inside);
    // SAFETY: an app of ours; a C string; remote handed over
    unsafe {
        assert!(remote_path_locate(app, ic.as_ptr(), null_mut(), &mut remote, null_mut()) != 0);
        assert_eq!(owned(remote).as_deref(), Some("/mnt/data/a/b.txt"));
    }
    let mut parsed = None;
    assert!(parse(app, "box:/mnt/data/a/b.txt", &mut parsed));
    assert_eq!(parsed.as_deref(), Some(inside.as_str()));
    assert!(parse(app, "box:~/x", &mut parsed)); // the home folder still
    assert_eq!(parsed.as_deref(), Some(m("/x").as_str()));
    assert!(parse(app, "box:/etc/x", &mut parsed)); // named, outside every mount
    assert!(parsed.is_none());

    // A disk inside an absolute remote directory: below the mount point
    rm.borrow_mut().set_remote_path(Some(b"/srv"));
    assert_eq!(disk_local(&rm, "/srv/www").as_deref(), Some(m("/www").as_str()));
    rm.borrow_mut().set_remote_path(Some(b"/"));
    assert_eq!(disk_local(&rm, "/").as_deref(), Some(MOUNT));

    rm.borrow_mut().clear_disk_mounts();
    assert!(!Path::new(&disk).exists()); // its empty folder removed
    rm.borrow_mut().is_connected = false;
    remote_free(app);
    // SAFETY: the app of ours
    unsafe { g_free(app.cast()) };
    remove_runtime(&runtime);
}

/// Edge cases: roots and mounts written in other ways, empty names, a
/// machine named "" or without host, a disk's folder, remote_path_refuse()
fn edges() {
    check_display(&m("/x"), Some("~/"), Some("srv:~/x"));
    check_display(&m("//x"), None, Some("srv:~/x"));
    assert!(map_to("/x", "", "srv", None).is_none());
    // A mount at "/" holds only "/" itself (as the C did: what follows the
    // mount's one byte must be '/')
    assert_eq!(map_to("//", "/", "srv", Some("/srv")).as_deref(), Some("srv:/srv"));
    assert!(map_to("/x/y", "/", "srv", Some("/srv")).is_none());
    assert_eq!(map_from("srv:/srv", "/", "srv", Some("/srv")), (true, Some("/".to_string())));
    assert_eq!(map_from("srv:x", "/", "srv", Some("/srv")), (true, None));
    assert_eq!(map_from("srv:x", MOUNT, "", None), (false, None));
    assert!(!map_from(":x", MOUNT, "", None).0);
    check_parse("srv:~/x", Some("/srv/data"), true, None); // "~" is not the mounted /srv/data

    let runtime = tmp_dir("lookin-rp-XXXXXX");
    setenv("XDG_RUNTIME_DIR", runtime.to_str().unwrap());
    let app = new_app();
    // named "": its host
    let blank = add(app, "rem_b", Some(""), Some("h.example"), Some("~"), Some(MOUNT), true);
    // no host: never located
    let nohost = add(app, "rem_n", Some("nh"), None, None, Some("/mnt/nh"), true);
    assert_eq!(display(app, &m("/a")).as_deref(), Some("h.example:~/a"));
    assert_eq!(display_name(app, MOUNT).as_deref(), Some("h.example"));
    let mut remote: *mut c_char = null_mut();
    let mut machine: *mut c_char = null_mut();
    // SAFETY: an app of ours; outputs NULL or handed over
    unsafe {
        assert!(remote_path_locate(app, c"/mnt/nh/a".as_ptr(), null_mut(), &mut remote, &mut machine) == 0);
        assert!(remote.is_null());
        assert!(machine.is_null());
    }
    // A disk's own folder: its parent is where the disk is
    let disk = disk_local(&blank, "/mnt/data").unwrap();
    assert_eq!(display_parent(app, &disk).as_deref(), Some("h.example:/mnt"));
    // The workspace machine needs a host
    // SAFETY: the app and machine of ours; machine NULL or handed over
    unsafe {
        (*app).current_remote_id = dup(Some("rem_b"));
        blank.borrow_mut().set_host(Some(b""));
        assert!(remote_path_active(app, null_mut(), &mut machine) == 0);
        assert!(machine.is_null());
    }

    // Refused on a vfs mount (a remote path), with the message shown
    let fake = SshTarget { host: c"fakehost".as_ptr(), user: c"u".as_ptr(), port: 22, identity_file: c"".as_ptr() };
    // SAFETY: C strings; a target of ours (copied by vfs_mount); the notice
    // kept by app_events
    unsafe {
        vfs_mount(c"/vfs-rp".as_ptr(), &fake, c"/srv".as_ptr());
        assert!(remote_path_refuse(app, c"/tmp/x".as_ptr(), c"No".as_ptr()) == 0);
        assert!(remote_path_refuse(app, null(), c"No".as_ptr()) == 0);
        assert!(app_notice_get(app, null_mut(), null_mut()).is_null());
        assert!(remote_path_refuse(app, c"/vfs-rp/a".as_ptr(), c"Not on remote machines".as_ptr()) != 0);
        assert_eq!(borrowed(app_notice_get(app, null_mut(), null_mut())), Some("Not on remote machines"));
        vfs_unmount(b"/vfs-rp");
    }

    // A machine without name nor host holds the path first: written by
    // the next one, at its own folder ("s:~" has no '/': its parent "s:")
    let app2 = new_app();
    let anon = add(app2, "rem_a", None, None, None, Some("/run"), true);
    let named = add(app2, "rem_s", Some("s"), Some("h"), None, Some(MOUNT), true);
    assert_eq!(display_parent(app2, MOUNT).as_deref(), Some("s:"));
    anon.borrow_mut().is_connected = false;
    named.borrow_mut().is_connected = false;
    remote_free(app2);
    blank.borrow_mut().clear_disk_mounts();
    blank.borrow_mut().is_connected = false;
    nohost.borrow_mut().is_connected = false;
    remote_free(app);
    // SAFETY: the apps of ours, freed once
    unsafe {
        g_free(app2.cast());
        app_events_free(app);
        g_free(app.cast());
    }
    remove_runtime(&runtime);
}
