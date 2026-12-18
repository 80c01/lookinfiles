//! editor_remote: the "ssh" run is this test program again (through a small
//! script that adds the suite's -p), serving SFTP on its standard input and
//! output (support/sftp_test_server.rs) over a temporary folder; its master
//! socket is a plain file. editor_remote_get_contents() of remote and local
//! files (NUL ended, length optional, errors), editor_remote_open() opening
//! a real editor tab with the text, the messages in the preview buffer for
//! a missing file, a dead machine and a file over the editing cap, and the
//! tab already open shown again. Needs a display: skipped without one.

use crate::support::display::{no_display, window};
use crate::support::sftp_test_server::{server_main, Server};
use crate::support::{cstr, iterate, owned, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkTextBuffer;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::core::ssh_session::{ssh_session_control_path, ssh_session_set_program, SshTarget};
use lookin::core::vfs::{vfs_mount, vfs_shutdown};
use lookin::editor::editor::editor_find_tab;
use lookin::editor::editor_defs::EDIT_MAX_BYTES;
use lookin::editor::editor_remote::{editor_remote_get_contents, editor_remote_open};
use std::ffi::{c_char, CStr};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "editor_remote",
    display: true,
    init: Some(init),
    fini: Some(fini),
    cases: &[("get_contents", get_contents), ("open", open)],
};

// GFileError (glib/gfileutils.h)
use gtk4::glib::ffi::G_FILE_ERROR_NOENT;

static ROOT: OnceLock<PathBuf> = OnceLock::new();
static RUNTIME: OnceLock<PathBuf> = OnceLock::new();

fn root() -> &'static Path {
    ROOT.get().unwrap()
}

fn target() -> SshTarget {
    SshTarget { host: c"editor-remote-test-host".as_ptr(), user: null(), port: 0, identity_file: null() }
}

/// Called as ssh: "... -s <destination> sftp"
fn is_ssh_call(args: &[String]) -> bool {
    let n = args.len();
    n >= 3 && args[n - 1] == "sftp" && args[n - 3] == "-s"
}

fn init() {
    let args: Vec<String> = std::env::args().collect();
    if is_ssh_call(&args) {
        server_main(Server { fd: 0, out_fd: 1, ..Server::default() });
        std::process::exit(0);
    }
    setenv("LANGUAGE", "C");
    let runtime = tmp_dir("editor-remote-run-XXXXXX");
    setenv("XDG_RUNTIME_DIR", runtime.to_str().unwrap());
    // This program again, for this suite (its init then serves)
    let program = runtime.join("ssh-as-test");
    let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
    std::fs::write(&program, format!("#!/bin/sh\nexec '{}' -p /editor_remote \"$@\"\n", exe.display())).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let p = cstr(program.to_str().unwrap());
    // SAFETY: a C string, copied
    unsafe { ssh_session_set_program(p.as_ptr()) };
    let root = tmp_dir("editor-remote-XXXXXX");
    let t = target();
    // SAFETY: a valid target; the path is g_malloc'd
    let sock = unsafe { owned(ssh_session_control_path(&t)) };
    let sock = sock.expect("control path");
    std::fs::write(&sock, "").unwrap();
    let (local, remote) = (cstr("/virtual/er"), cstr(root.to_str().unwrap()));
    // SAFETY: valid strings and target (copied by vfs_mount)
    unsafe { vfs_mount(local.as_ptr(), &t, remote.as_ptr()) };
    let dead = SshTarget { host: c"editor-remote-dead-host".as_ptr(), user: null(), port: 0, identity_file: null() };
    // SAFETY: as above
    unsafe { vfs_mount(c"/virtual/dead".as_ptr(), &dead, c"/srv".as_ptr()) };
    ROOT.set(root).unwrap();
    RUNTIME.set(runtime).unwrap();
}

fn fini() {
    // SAFETY: no session in use any more
    unsafe { vfs_shutdown() };
    let _ = std::process::Command::new("rm").arg("-rf").arg(root()).arg(RUNTIME.get().unwrap()).status();
}

fn spin_until(buffer: *mut GtkTextBuffer, before: &str, app: *mut AppData, tabs: u32) {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        let changed = buffer_text(buffer) != before;
        // SAFETY: a live AppData
        if changed || unsafe { glib::ffi::g_list_length((*app).editors) } != tabs {
            break;
        }
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    for _ in 0..50 {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn buffer_text(buffer: *mut GtkTextBuffer) -> String {
    // SAFETY: a live buffer; the text is g_malloc'd
    unsafe {
        let mut a = std::mem::zeroed();
        let mut b = std::mem::zeroed();
        g::gtk_text_buffer_get_bounds(buffer, &mut a, &mut b);
        owned(g::gtk_text_buffer_get_text(buffer, &a, &b, 0)).unwrap()
    }
}

fn put(name: &str, data: &[u8]) {
    std::fs::write(root().join(name), data).unwrap();
}

/// The bytes of a g_malloc'd result, freed (len bytes, plus the NUL end)
unsafe fn take(p: *mut c_char, len: usize) -> Vec<u8> {
    // SAFETY: p holds len + 1 bytes
    let v = unsafe { std::slice::from_raw_parts(p as *const u8, len + 1) }.to_vec();
    unsafe { glib::ffi::g_free(p.cast()) };
    v
}

fn get_contents() {
    put("a.txt", b"hello\nworld");
    put("bin.dat", b"a\0b");
    let mut contents: *mut c_char = null_mut();
    let mut len: usize = 0;
    let mut error: *mut glib::ffi::GError = null_mut();
    // SAFETY: valid paths and out-pointers; results g_malloc'd
    unsafe {
        assert!(editor_remote_get_contents(c"/virtual/er/a.txt".as_ptr(), &mut contents, &mut len, (&mut error as *mut *mut glib::ffi::GError).cast()) != 0);
        assert!(error.is_null());
        assert_eq!(len, 11);
        assert_eq!(CStr::from_ptr(contents).to_bytes(), b"hello\nworld");
        glib::ffi::g_free(contents.cast());
        assert!(editor_remote_get_contents(c"/virtual/er/bin.dat".as_ptr(), &mut contents, &mut len, null_mut()) != 0);
        assert_eq!(len, 3);
        assert_eq!(take(contents, 3), b"a\0b\0");
        contents = null_mut();
        assert!(editor_remote_get_contents(c"/virtual/er/a.txt".as_ptr(), &mut contents, null_mut(), null_mut()) != 0);
        assert_eq!(CStr::from_ptr(contents).to_bytes(), b"hello\nworld");
        glib::ffi::g_free(contents.cast());
        contents = null_mut();
        assert!(editor_remote_get_contents(c"/virtual/er/none.txt".as_ptr(), &mut contents, &mut len, (&mut error as *mut *mut glib::ffi::GError).cast()) == 0);
        assert!(!error.is_null());
        assert_eq!((*error).domain, gio::ffi::g_io_error_quark());
        glib::ffi::g_clear_error(&mut error);
        assert!(contents.is_null());
        assert!(editor_remote_get_contents(c"/virtual/er/none.txt".as_ptr(), &mut contents, null_mut(), null_mut()) == 0);
        assert!(editor_remote_get_contents(c"/virtual/dead/x".as_ptr(), &mut contents, null_mut(), (&mut error as *mut *mut glib::ffi::GError).cast()) == 0);
        assert!(!error.is_null());
        glib::ffi::g_clear_error(&mut error);
        // Local: g_file_get_contents()
        let local = cstr(root().join("a.txt").to_str().unwrap());
        assert!(editor_remote_get_contents(local.as_ptr(), &mut contents, &mut len, null_mut()) != 0);
        assert_eq!(len, 11);
        glib::ffi::g_free(contents.cast());
        assert!(editor_remote_get_contents(c"/no/such/file".as_ptr(), &mut contents, &mut len, (&mut error as *mut *mut glib::ffi::GError).cast()) == 0);
        assert!(!error.is_null());
        assert_eq!((*error).domain, glib::ffi::g_file_error_quark());
        assert_eq!((*error).code, G_FILE_ERROR_NOENT);
        glib::ffi::g_clear_error(&mut error);
    }
}

fn set_text(buffer: *mut GtkTextBuffer, text: &str) {
    let t = cstr(text);
    // SAFETY: a live buffer, a C string
    unsafe { g::gtk_text_buffer_set_text(buffer, t.as_ptr(), -1) };
}

fn remote_open(app: *mut AppData, name: &CStr, full: &CStr) {
    // SAFETY: a live AppData, C strings
    unsafe { editor_remote_open(app, name.as_ptr(), full.as_ptr()) };
}

fn open() {
    if no_display() {
        return;
    }
    // SAFETY: GTK initialized; a zeroed AppData given its buffer, notebook
    // and window; the tabs it opens are live until the window goes
    unsafe {
        let app = glib::ffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        (*app).buffer = g::gtk_text_buffer_new(null_mut());
        (*app).notebook = g::gtk_notebook_new();
        g::gtk_notebook_append_page((*app).notebook.cast(), g::gtk_label_new(c"preview".as_ptr()), g::gtk_label_new(c"Preview".as_ptr()));
        let win = window((*app).notebook);
        (*app).window = win.cast();
        let buf = (*app).buffer;
        put("open.txt", b"line one\nline two\n");
        // Missing, dead machine: the message in the preview buffer
        set_text(buf, "before");
        remote_open(app, c"none.txt", c"/virtual/er/none.txt");
        spin_until(buf, "before", app, 0);
        assert_eq!(buffer_text(buf), "[ Cannot read: none.txt ]");
        set_text(buf, "before");
        remote_open(app, c"x.txt", c"/virtual/dead/x.txt");
        spin_until(buf, "before", app, 0);
        assert_eq!(buffer_text(buf), "[ Cannot read: x.txt ]");
        // Over the cap: too large; at the cap: opened
        let big = vec![b'x'; EDIT_MAX_BYTES as usize + 1];
        put("over.txt", &big);
        set_text(buf, "before");
        remote_open(app, c"over.txt", c"/virtual/er/over.txt");
        spin_until(buf, "before", app, 0);
        let want = format!("[ over.txt is too large to edit ({} bytes, limit {}) ]", EDIT_MAX_BYTES + 1, EDIT_MAX_BYTES);
        assert_eq!(buffer_text(buf), want);
        assert!((*app).editors.is_null());
        put("cap.txt", &big[..EDIT_MAX_BYTES as usize]);
        remote_open(app, c"cap.txt", c"/virtual/er/cap.txt");
        spin_until(buf, "before", app, 0);
        assert_eq!(glib::ffi::g_list_length((*app).editors), 1);
        let cap = (*(*app).editors).data as *mut EditorTab;
        assert_eq!(g::gtk_text_buffer_get_char_count((*cap).buffer) as i64, EDIT_MAX_BYTES);
        // A text file: a tab with its text, named and with the remote path
        set_text(buf, "before");
        remote_open(app, c"open.txt", c"/virtual/er/open.txt");
        spin_until(buf, "before", app, 1);
        assert_eq!(glib::ffi::g_list_length((*app).editors), 2);
        let tab = editor_find_tab(app, c"/virtual/er/open.txt".as_ptr());
        assert!(!tab.is_null());
        assert_eq!(CStr::from_ptr((*tab).name).to_str().unwrap(), "open.txt");
        assert_eq!(buffer_text((*tab).buffer), "line one\nline two"); // the final newline kept aside
        assert_eq!(buffer_text(buf), "before");
        // Opened again: that tab shown, no second one
        let nb: *mut g::GtkNotebook = (*app).notebook.cast();
        g::gtk_notebook_set_current_page(nb, 0);
        remote_open(app, c"open.txt", c"/virtual/er/open.txt");
        let end = Instant::now() + Duration::from_secs(5);
        while g::gtk_notebook_get_current_page(nb) == 0 && Instant::now() < end {
            if !iterate(false) {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        assert_eq!(glib::ffi::g_list_length((*app).editors), 2);
        assert!(g::gtk_notebook_get_nth_page(nb, g::gtk_notebook_get_current_page(nb)) == (*tab).container);
        g::gtk_window_destroy(win.cast());
        for _ in 0..20 {
            iterate(false);
        }
    }
}
