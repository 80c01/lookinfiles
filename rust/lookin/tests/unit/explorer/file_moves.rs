//! Unit tests of file_moves (rust/lookin/src/explorer/file_moves.rs) on a
//! folder of the test: a rename with the editor tabs on the path or below it
//! following (their name and tab label too, not a tab on a longer name), the
//! expanded folders following; renames that fail (name taken, missing);
//! undo of a rename and of a trash (the restored entry's folder expanded
//! unless it is the top one), a failed undo forgotten, nothing to undo; the
//! notices; a tab's file watch following its file; on a remote machine
//! (this program is the ssh it runs, through a small script that adds the
//! suite's -p; SFTP served from a folder of the test,
//! support/sftp_test_server.rs): exists, a rename there and from here to
//! there (refused), a delete. Needs a display (tab labels): skipped without
//! one.

use crate::support::app::{app_new, gstr};
use crate::support::display::no_display;
use crate::support::sftp_test_server::{server_main, Server};
use crate::support::{borrowed, cstr, owned, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::{app_notice, app_notice_get};
use lookin::core::app_types::{AppData, EditorTab};
use lookin::core::ssh_session::{ssh_session_control_path, ssh_session_set_program, SshTarget};
use lookin::core::vfs::{vfs_mount, vfs_unmount};
use lookin::editor::editor_watch::{editor_watch_disk_changed, editor_watch_record};
use lookin::explorer::file_moves::*;
use std::ffi::c_char;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

pub const SUITE: Suite = Suite {
    name: "file_moves",
    display: true,
    cases: &[("rename", rename), ("trash", trash), ("watch", watch), ("remote", remote)],
    init: Some(init),
    fini: Some(fini),
};

// GIOErrorEnum (gio/gioenums.h)
use gtk4::gio::ffi::G_IO_ERROR_NOT_FOUND;
use gtk4::gio::ffi::G_IO_ERROR_EXISTS;
use gtk4::gio::ffi::G_IO_ERROR_NOT_SUPPORTED;

const HOST: &str = "file-moves-test-host";
const REMOTE: &str = "/virtual/fm";

static ROOT: OnceLock<PathBuf> = OnceLock::new();

fn root() -> &'static PathBuf {
    ROOT.get().unwrap()
}

/// Called as ssh: an argument names the test's host
fn is_ssh_call(args: &[String]) -> bool {
    let n = args.len();
    (1..n.saturating_sub(1)).any(|i| args[i].contains(HOST))
}

fn init() {
    let args: Vec<String> = std::env::args().collect();
    if is_ssh_call(&args) {
        let n = args.len();
        if args[n - 1] == "sftp" && args[n - 3] == "-s" {
            server_main(Server { fd: 0, out_fd: 1, ..Server::default() });
            std::process::exit(0);
        }
        let e = std::process::Command::new("/bin/sh").arg("-c").arg(&args[n - 1]).exec();
        eprintln!("{e}");
        std::process::exit(127);
    }
    let root = tmp_dir("test-file-moves-XXXXXX");
    // The trash of the test's own (the folder is on the same disk)
    setenv("HOME", root.to_str().unwrap());
    setenv("XDG_DATA_HOME", root.join(".data").to_str().unwrap());
    // This program again, for this suite (its init then serves)
    let program = root.join("ssh-as-test");
    let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
    std::fs::write(&program, format!("#!/bin/sh\nexec '{}' -p /file_moves \"$@\"\n", exe.display())).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let p = cstr(program.to_str().unwrap());
    // SAFETY: a C string, copied
    unsafe { ssh_session_set_program(p.as_ptr()) };
    ROOT.set(root).unwrap();
}

fn fini() {
    if std::fs::remove_dir_all(root()).is_err() {
        eprintln!("cannot remove {}", root().display());
    }
}

fn at(rel: &str) -> String {
    root().join(rel).to_str().unwrap().to_string()
}

fn touch(rel: &str) {
    std::fs::write(at(rel), "x").unwrap();
}

fn there(rel: &str) -> bool {
    // g_file_test(EXISTS): links followed, as Path::exists()
    std::path::Path::new(&at(rel)).exists()
}

fn tab_on(app: *mut AppData, path: &str) -> *mut EditorTab {
    // SAFETY: a zeroed EditorTab as g_new0(); GTK is started
    unsafe {
        let tab = gffi::g_malloc0(std::mem::size_of::<EditorTab>()) as *mut EditorTab;
        (*tab).path = gstr(path);
        let p = cstr(path);
        (*tab).name = gffi::g_path_get_basename(p.as_ptr());
        (*tab).is_buffer = 1;
        (*tab).tab_label = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        gobject::g_object_ref_sink((*tab).tab_label.cast());
        g::gtk_box_append((*tab).tab_label.cast(), g::gtk_image_new());
        g::gtk_box_append((*tab).tab_label.cast(), g::gtk_label_new((*tab).name));
        (*app).editors = gffi::g_list_append((*app).editors, tab.cast());
        tab
    }
}

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a live C string
    unsafe { borrowed(p) }
}

fn label_of(tab: *mut EditorTab) -> Option<&'static str> {
    // SAFETY: a tab of tab_on()
    s(unsafe { g::gtk_label_get_text(g::gtk_widget_get_last_child((*tab).tab_label).cast()) })
}

fn path(tab: *mut EditorTab) -> Option<&'static str> {
    // SAFETY: a live tab
    s(unsafe { (*tab).path })
}

fn assert_notice(app: *mut AppData, text: Option<&str>, undo: bool) {
    let mut u = (!undo) as i32;
    // SAFETY: a live AppData
    let got = s(unsafe { app_notice_get(app, &mut u, null_mut()) });
    assert_eq!(got, text);
    assert_eq!(u, undo as i32);
}

/// The GError of a call: (domain, code, message); None when unset
struct Err(*mut gffi::GError);

impl Err {
    fn new() -> Err {
        Err(null_mut())
    }
    fn ptr(&mut self) -> *mut *mut gffi::GError {
        &mut self.0
    }
    fn is_set(&self) -> bool {
        !self.0.is_null()
    }
    fn assert_io(&self, code: i32) {
        assert!(self.is_set());
        // SAFETY: a set GError
        unsafe {
            assert_eq!((*self.0).domain, gtk4::gio::ffi::g_io_error_quark());
            assert_eq!((*self.0).code, code);
        }
    }
    fn message(&self) -> &str {
        // SAFETY: a set GError
        s(unsafe { (*self.0).message }).unwrap_or("")
    }
    fn clear(&mut self) {
        // SAFETY: NULL or a GError of ours
        unsafe { gffi::g_clear_error(&mut self.0) };
    }
}

impl Drop for Err {
    fn drop(&mut self) {
        self.clear();
    }
}

fn rename_p(app: *mut AppData, from: &str, to: &str, err: *mut *mut gffi::GError) -> bool {
    let (f, t) = (cstr(from), cstr(to));
    // SAFETY: NULL or a live AppData, C strings
    unsafe { file_moves_rename(app, f.as_ptr(), t.as_ptr(), err) != 0 }
}

fn exists(p: &str) -> bool {
    let c = cstr(p);
    // SAFETY: a C string
    unsafe { file_moves_exists(c.as_ptr()) != 0 }
}

fn undo(app: *mut AppData) -> Option<String> {
    // SAFETY: NULL or a live AppData; the path is g_malloc'd
    unsafe { owned(file_moves_undo(app)) }
}

fn can_undo(app: *mut AppData) -> bool {
    // SAFETY: NULL or a live AppData
    unsafe { file_moves_can_undo(app) != 0 }
}

fn expanded_has(app: *mut AppData, p: &str) -> bool {
    let c = cstr(p);
    // SAFETY: the app's table
    unsafe { gffi::g_hash_table_contains((*app).expanded_paths.cast(), c.as_ptr().cast()) != 0 }
}

fn expanded_size(app: *mut AppData) -> u32 {
    // SAFETY: the app's table
    unsafe { gffi::g_hash_table_size((*app).expanded_paths.cast()) }
}

fn free_app(app: *mut AppData) {
    // SAFETY: an AppData of this suite, its tabs of tab_on()
    unsafe {
        let mut l = (*app).editors;
        while !l.is_null() {
            let tab = (*l).data as *mut EditorTab;
            l = (*l).next;
            if tab.is_null() {
                continue;
            }
            gffi::g_free((*tab).path.cast());
            gffi::g_free((*tab).name.cast());
            gobject::g_object_unref((*tab).tab_label.cast());
            if !(*tab).buffer.is_null() {
                gobject::g_object_unref((*tab).buffer.cast());
            }
            gffi::g_free(tab.cast());
        }
        gffi::g_list_free((*app).editors);
        if !(*app).expanded_paths.is_null() {
            gffi::g_hash_table_unref((*app).expanded_paths.cast());
        }
        gffi::g_free((*app).base_dir.cast());
        gffi::g_free(app.cast());
    }
}

fn rename() {
    if no_display() {
        return;
    }
    let app = app_new();
    // SAFETY: a fresh AppData
    unsafe {
        (*app).base_dir = gstr(root().to_str().unwrap());
        (*app).expanded_paths = gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free), None).cast();
    }
    let dir = at("dir");
    let moved = at("moved");
    let inner = at("dir/sub/f.c");
    let longer = at("dirx");
    let back = format!("{dir}\\w.c");
    std::fs::create_dir(&dir).unwrap();
    let sub = at("dir/sub");
    std::fs::create_dir(&sub).unwrap();
    // SAFETY: the app's table owns the copy
    unsafe { gffi::g_hash_table_add((*app).expanded_paths.cast(), gstr(&dir).cast()) };
    let on_dir = tab_on(app, &dir);
    let below = tab_on(app, &inner);
    let other = tab_on(app, &longer);
    let bs = tab_on(app, &back);
    // SAFETY: a live AppData
    unsafe { (*app).editors = gffi::g_list_append((*app).editors, null_mut()) };
    let nopath = tab_on(app, "x");
    // SAFETY: a tab of tab_on()
    unsafe {
        gffi::g_free((*nopath).path.cast());
        (*nopath).path = null_mut();
    }
    assert!(!can_undo(app));
    assert!(!can_undo(null_mut()));

    let mut err = Err::new();
    assert!(rename_p(app, &dir, &moved, err.ptr()));
    assert!(!err.is_set());
    assert!(!there("dir"));
    assert!(there("moved/sub"));
    assert_eq!(path(on_dir), Some(moved.as_str()));
    // SAFETY: live tabs
    unsafe {
        assert_eq!(s((*on_dir).name), Some("moved"));
    }
    assert_eq!(label_of(on_dir), Some("moved"));
    let inner_moved = at("moved/sub/f.c");
    assert_eq!(path(below), Some(inner_moved.as_str()));
    // SAFETY: a live tab
    assert_eq!(s(unsafe { (*below).name }), Some("f.c"));
    assert_eq!(label_of(below), Some("f.c"));
    assert_eq!(path(other), Some(longer.as_str()));
    assert_eq!(label_of(other), Some("dirx"));
    let back_moved = format!("{moved}\\w.c");
    assert_eq!(path(bs), Some(back_moved.as_str()));
    assert_eq!(path(nopath), None);
    assert!(expanded_has(app, &moved));
    assert_notice(app, Some("Renamed “dir” to “moved”"), true);
    assert!(can_undo(app));

    // A name taken, a missing source: nothing moved, nothing remembered
    touch("taken");
    let taken = at("taken");
    assert!(!rename_p(app, &moved, &taken, err.ptr()));
    err.assert_io(G_IO_ERROR_EXISTS);
    assert_eq!(err.message(), "“taken” already exists");
    err.clear();
    let nothing = at("nothing");
    let nothing2 = at("nothing2");
    assert!(!rename_p(app, &nothing, &nothing2, err.ptr()));
    err.assert_io(G_IO_ERROR_NOT_FOUND);
    err.clear();
    assert!(!rename_p(app, &nothing, &nothing2, null_mut()));
    assert!(exists(&moved));
    assert!(!exists(&nothing));
    let link = at("link");
    std::os::unix::fs::symlink("nowhere", &link).unwrap();
    assert!(exists(&link)); // a broken link exists

    // Undo: back, the tabs too, the top folder not added to the expanded
    // SAFETY: the app's table
    unsafe { gffi::g_hash_table_remove_all((*app).expanded_paths.cast()) };
    assert_eq!(undo(app).as_deref(), Some(dir.as_str()));
    assert!(there("dir/sub"));
    assert_eq!(path(on_dir), Some(dir.as_str()));
    assert_eq!(path(below), Some(inner.as_str()));
    assert_notice(app, Some("Renamed back to “dir”"), false);
    assert_eq!(expanded_size(app), 0);
    assert!(!can_undo(app));
    assert_eq!(undo(app), None);
    assert_notice(app, Some("Nothing to undo"), false);
    assert_eq!(undo(null_mut()), None);

    // Undo below the top: its folder expanded
    let f1 = at("dir/sub/one");
    let f2 = at("dir/sub/two");
    std::fs::write(&f1, "1").unwrap();
    assert!(rename_p(app, &f1, &f2, null_mut()));
    assert_eq!(undo(app).as_deref(), Some(f1.as_str()));
    assert!(expanded_has(app, &sub));
    assert_eq!(expanded_size(app), 1);

    // A failed undo is forgotten
    assert!(rename_p(app, &f1, &f2, null_mut()));
    std::fs::write(&f1, "again").unwrap();
    assert_eq!(undo(app), None);
    assert_notice(app, Some("Cannot undo: “one” already exists"), false);
    assert!(!can_undo(app));

    free_app(app);
    for p in [&f1, &f2, &link, &taken] {
        let _ = std::fs::remove_file(p);
    }
    let _ = std::fs::remove_dir(&sub);
    let _ = std::fs::remove_dir(&dir);
}

/// The file watch of a tab follows the file renamed: a change made before
/// the rename is not seen as a change on disk
fn watch() {
    if no_display() {
        return;
    }
    let app = app_new();
    // SAFETY: a fresh AppData
    unsafe { (*app).base_dir = gstr(root().to_str().unwrap()) };
    touch("w1.txt");
    let w1 = at("w1.txt");
    let w2 = at("w2.txt");
    let tab = tab_on(app, &w1);
    // SAFETY: a tab of tab_on(), GTK started
    unsafe {
        (*tab).app = app;
        (*tab).buffer = g::gtk_text_buffer_new(null_mut());
        editor_watch_record(tab);
    }
    std::fs::write(&w1, "longer text").unwrap();
    // SAFETY: a live tab
    assert!(unsafe { editor_watch_disk_changed(tab, null_mut()) } != 0);
    assert!(rename_p(app, &w1, &w2, null_mut()));
    assert_eq!(path(tab), Some(w2.as_str()));
    // SAFETY: a live tab
    assert!(unsafe { editor_watch_disk_changed(tab, null_mut()) } == 0); // read again at the rename
    let _ = std::fs::remove_file(&w2);
}

fn remote() {
    if no_display() {
        return;
    }
    setenv("LOOKINFILES_SSH_LIBSSH", "0"); // the ssh program
    let host = cstr(HOST);
    let target = SshTarget { host: host.as_ptr(), user: null(), port: 0, identity_file: null() };
    // SAFETY: a valid target; the path is g_malloc'd
    let sock = unsafe { owned(ssh_session_control_path(&target)) }.expect("control path");
    std::fs::write(&sock, "").unwrap(); // the master is "up"
    let real = at("rmt");
    std::fs::create_dir(&real).unwrap();
    touch("rmt/a");
    touch("rmt/b");
    let (local, remote_root) = (cstr(REMOTE), cstr(&real));
    // SAFETY: valid strings and target (copied by vfs_mount)
    unsafe { vfs_mount(local.as_ptr(), &target, remote_root.as_ptr()) };
    let app = app_new();
    // SAFETY: a fresh AppData
    unsafe { (*app).base_dir = gstr(REMOTE) };
    let r = |n: &str| format!("{REMOTE}/{n}");
    assert!(exists(&r("a")));
    assert!(!exists(&r("none")));
    // A rename there, over SFTP, and its undo
    let mut err = Err::new();
    assert!(rename_p(app, &r("a"), &r("c"), err.ptr()));
    assert!(!err.is_set());
    assert!(!there("rmt/a"));
    assert!(there("rmt/c"));
    assert_eq!(undo(app).as_deref(), Some(r("a").as_str()));
    assert!(there("rmt/a"));
    // From here to there: refused, nothing moved
    touch("here.txt");
    let here = at("here.txt");
    assert!(!rename_p(app, &here, &r("fresh"), err.ptr()));
    err.assert_io(G_IO_ERROR_NOT_SUPPORTED);
    err.clear();
    assert!(there("here.txt"));
    assert!(!there("rmt/fresh"));
    // A delete, for good: a notice without undo
    let b = cstr(&r("b"));
    // SAFETY: a live AppData, a C string
    assert!(unsafe { file_moves_delete_remote(app, b.as_ptr(), err.ptr()) } != 0);
    assert!(!err.is_set());
    assert!(!there("rmt/b"));
    assert_notice(app, Some("Deleted “b”"), false);
    assert!(!can_undo(app));
    // SAFETY: the mount of this case
    unsafe { vfs_unmount(local.as_ptr()) };
    let _ = std::fs::remove_file(&sock);
    free_app(app);
}

fn trash() {
    if no_display() {
        return;
    }
    let app = app_new();
    // SAFETY: a fresh AppData
    unsafe { (*app).base_dir = gstr(root().to_str().unwrap()) };
    touch("bin.txt");
    let p = at("bin.txt");
    let pc = cstr(&p);
    let mut err = Err::new();
    // SAFETY: a live AppData, a C string
    assert!(unsafe { file_moves_trash(app, pc.as_ptr(), err.ptr()) } != 0);
    assert!(!err.is_set());
    assert!(!there("bin.txt"));
    assert_notice(app, Some("Moved “bin.txt” to the trash"), true);
    assert!(can_undo(app));
    assert_eq!(undo(app).as_deref(), Some(p.as_str()));
    assert!(there("bin.txt"));
    assert_notice(app, Some("Restored “bin.txt” from the trash"), false);
    // A missing file: not trashed, the undo kept as it was (none)
    let missing = cstr(&at("missing"));
    // SAFETY: as above
    assert!(unsafe { file_moves_trash(app, missing.as_ptr(), err.ptr()) } == 0);
    assert!(err.is_set());
    err.clear();
    assert!(!can_undo(app));
    // A remote delete of a local path fails, with no notice
    // SAFETY: as above
    unsafe {
        app_notice(app, null(), 0);
        assert!(file_moves_delete_remote(app, pc.as_ptr(), err.ptr()) == 0);
    }
    assert!(err.is_set());
    err.clear();
    assert_notice_none(app);
    let _ = std::fs::remove_file(&p);
    free_app(app);
}

fn assert_notice_none(app: *mut AppData) {
    // SAFETY: a live AppData
    assert!(unsafe { app_notice_get(app, null_mut(), null_mut()) }.is_null());
}

