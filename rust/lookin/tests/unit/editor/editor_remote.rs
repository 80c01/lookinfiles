//! editor_remote: the "ssh" run is this test program again (through a small
//! script that adds the suite's -p), serving SFTP on its standard input and
//! output (support/sftp_test_server.rs) over a temporary folder; its master
//! socket is a plain file. editor_remote_get_contents() of remote and local
//! files (their bytes, errors), editor_remote_open() opening
//! a real editor tab with the text, the messages in the preview buffer for
//! a missing file, a dead machine and a file over the editing cap, and the
//! tab already open shown again. Needs a display: skipped without one.

use crate::support::app::{app_new, label_page, new_notebook, spin};
use crate::support::display::no_display;
use crate::support::editor::list_tabs;
use crate::support::gui::{buffer_text, window};
use crate::support::sftp_test_server::{server_main, Server};
use crate::support::{setenv, tmp_dir, wait_for, Suite};
use gtk4::prelude::*;
use gtk4::TextBuffer;
use lookin::core::app_types::App;
use lookin::core::ssh_session::{ssh_session_set_program, SshTarget};
use lookin::core::vfs::{vfs_mount, vfs_shutdown};
use lookin::editor::editor::editor_tab_of_path;
use lookin::editor::editor_defs::EDIT_MAX_BYTES;
use lookin::editor::editor_remote::{editor_remote_get_contents, editor_remote_open};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "editor_remote",
    display: true,
    init: Some(init),
    fini: Some(fini),
    cases: &[("get_contents", get_contents), ("open", open)],
};

// GFileError (glib/gfileutils.h)

static ROOT: OnceLock<PathBuf> = OnceLock::new();
static RUNTIME: OnceLock<PathBuf> = OnceLock::new();

fn root() -> &'static Path {
    ROOT.get().unwrap()
}

fn target() -> SshTarget {
    SshTarget::new(b"editor-remote-test-host", None, 0, None)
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
    ssh_session_set_program(program.to_str().map(str::as_bytes));
    let root = tmp_dir("editor-remote-XXXXXX");
    let t = target();
    let sock = t.control_path().expect("control path");
    std::fs::write(&sock, "").unwrap();
    vfs_mount(b"/virtual/er", &t, root.to_str().map(str::as_bytes));
    let dead = SshTarget::new(b"editor-remote-dead-host", None, 0, None);
    vfs_mount(b"/virtual/dead", &dead, Some(b"/srv"));
    ROOT.set(root).unwrap();
    RUNTIME.set(runtime).unwrap();
}

fn fini() {
    vfs_shutdown();
    let _ = std::process::Command::new("rm").arg("-rf").arg(root()).arg(RUNTIME.get().unwrap()).status();
}

/// Until the preview's text is not before any more, or a tab opened
fn spin_until(buffer: &TextBuffer, before: &str, app: App, tabs: usize) {
    wait_for(Duration::from_secs(10), || text(buffer) != before || app.editors.tabs.borrow().len() != tabs);
    spin(50);
}

fn text(buffer: &TextBuffer) -> String {
    buffer_text(buffer, false)
}

fn put(name: &str, data: &[u8]) {
    std::fs::write(root().join(name), data).unwrap();
}

fn get_contents() {
    put("a.txt", b"hello\nworld");
    put("bin.dat", b"a\0b");
    let get = |p: &str| editor_remote_get_contents(p.as_bytes());
    assert_eq!(get("/virtual/er/a.txt").unwrap(), b"hello\nworld");
    assert_eq!(get("/virtual/er/bin.dat").unwrap(), b"a\0b");
    let error = get("/virtual/er/none.txt").unwrap_err();
    assert!(error.is::<gio::IOErrorEnum>());
    assert!(get("/virtual/dead/x").is_err());
    // Local: g_file_get_contents()
    assert_eq!(get(root().join("a.txt").to_str().unwrap()).unwrap().len(), 11);
    let error = get("/no/such/file").unwrap_err();
    assert!(error.matches(glib::FileError::Noent));
}

fn remote_open(app: App, name: &str) {
    let folder = if name == "x.txt" { "dead" } else { "er" };
    editor_remote_open(app, name.as_bytes(), format!("/virtual/{folder}/{name}").as_bytes());
}

fn open() {
    if no_display() {
        return;
    }
    let app = app_new();
    let buf = &TextBuffer::new(None);
    app.preview.buffer.set(Some(buf));
    let nb = new_notebook(app);
    label_page(&nb, "preview", "Preview");
    let win = window(&nb);
    app.frame.window.set(Some(&win));
    put("open.txt", b"line one\nline two\n");
    // Missing, dead machine: the message in the preview buffer
    buf.set_text("before");
    remote_open(app, "none.txt");
    spin_until(buf, "before", app, 0);
    assert_eq!(text(buf), "[ Cannot read: none.txt ]");
    buf.set_text("before");
    remote_open(app, "x.txt");
    spin_until(buf, "before", app, 0);
    assert_eq!(text(buf), "[ Cannot read: x.txt ]");
    // Over the cap: too large; at the cap: opened
    let big = vec![b'x'; EDIT_MAX_BYTES as usize + 1];
    put("over.txt", &big);
    buf.set_text("before");
    remote_open(app, "over.txt");
    spin_until(buf, "before", app, 0);
    let want = format!("[ over.txt is too large to edit ({} bytes, limit {}) ]", EDIT_MAX_BYTES + 1, EDIT_MAX_BYTES);
    assert_eq!(text(buf), want);
    assert!(app.editors.tabs.borrow().is_empty());
    put("cap.txt", &big[..EDIT_MAX_BYTES as usize]);
    remote_open(app, "cap.txt");
    spin_until(buf, "before", app, 0);
    assert_eq!(app.editors.tabs.borrow().len(), 1);
    let cap = list_tabs(&app.editors.tabs).remove(0);
    assert_eq!(cap.buffer.get().unwrap().char_count() as i64, EDIT_MAX_BYTES);
    // A text file: a tab with its text, named and with the remote path
    buf.set_text("before");
    remote_open(app, "open.txt");
    spin_until(buf, "before", app, 1);
    assert_eq!(app.editors.tabs.borrow().len(), 2);
    let tab = editor_tab_of_path(app, b"/virtual/er/open.txt").expect("a tab");
    assert_eq!(tab.name.get().as_deref(), Some(&b"open.txt"[..]));
    assert_eq!(text(&tab.buffer.get().unwrap()), "line one\nline two"); // the final newline kept aside
    assert_eq!(text(buf), "before");
    // Opened again: that tab shown, no second one
    nb.set_current_page(Some(0));
    remote_open(app, "open.txt");
    wait_for(Duration::from_secs(5), || nb.current_page() != Some(0));
    assert_eq!(app.editors.tabs.borrow().len(), 2);
    assert_eq!(nb.nth_page(nb.current_page()), tab.container.get());
    win.destroy();
    spin(20);
}
