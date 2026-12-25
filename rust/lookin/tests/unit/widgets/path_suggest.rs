//! path_suggest: the folders of the text typed ('~' too), the keys (Down,
//! Up, Tab, Enter, Escape, Ctrl+Space), the programs (Pythons first,
//! folders with '/'), the extra suggestions without duplicates, and an
//! entry removed with the focus while its folder is read (nothing shown, no
//! crash). Needs a display: skipped without one.

use crate::support::gui::{find, key, next, nth, parent, strings, to, window};
use gtk4::prelude::*;
use crate::support::display::no_display;
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use lookin::widgets::path_suggest as ps;
use std::cell::RefCell;
use std::ffi::c_int;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "path_suggest",
    display: true,
    cases: &[("folders", folders), ("programs", programs), ("removed", removed)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// PathSuggestKind (path_suggest.rs)
use ps::{PATH_SUGGEST_FOLDERS, PATH_SUGGEST_PROGRAMS};

thread_local! {
    static ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn root() -> String {
    ROOT.with(|r| r.borrow().clone()).unwrap().to_str().unwrap().to_string()
}

fn make_tree() -> PathBuf {
    let root = tmp_dir("test-path-suggest-XXXXXX");
    for d in ["alpha", "alphabet", "beta", "bin", "bin/sub", "bin/sub/inner"] {
        let _ = std::fs::create_dir(root.join(d));
    }
    for (i, f) in ["bin/tool", "bin/python3", "bin/notes.txt"].iter().enumerate() {
        let p = root.join(f);
        let _ = std::fs::write(&p, "#!/bin/sh\n");
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(if i < 2 { 0o755 } else { 0o644 }));
    }
    root
}

fn init() {
    let root = make_tree();
    setenv("HOME", root.to_str().unwrap());
    ROOT.with(|r| *r.borrow_mut() = Some(root));
}

fn fini() {
    if let Some(root) = ROOT.with(|r| r.borrow_mut().take()) {
        let _ = std::fs::remove_dir_all(root);
    }
}

fn idle() {
    if !crate::support::iterate(false) {
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The main loop run 150 ms: the folder read
fn run_loop() {
    let end = Instant::now() + Duration::from_millis(150);
    while Instant::now() < end {
        idle();
    }
}

/// The suggestions shown, space separated, "~" for the tree's folder
fn shown(entry: &gtk4::Entry) -> String {
    let root = root();
    let Some(list) = find::<gtk4::Popover>(entry).map(|p| nth::<gtk4::ListView>(p, 0)) else { return String::new() };
    let texts = strings(&list.model().unwrap());
    let short = |t: &String| t.strip_prefix(&root).map_or_else(|| t.clone(), |rest| format!("~{rest}"));
    texts.iter().map(short).collect::<Vec<_>>().join(" ")
}

fn is_open(entry: &gtk4::Entry) -> bool {
    ps::is_open(entry)
}

fn type_text(entry: &gtk4::Entry, text: &str) {
    entry.set_text(text);
    entry.set_position(-1);
    run_loop();
    // folders are listed in the background: later under load
    let end = Instant::now() + Duration::from_secs(10);
    while !is_open(entry) && Instant::now() < end {
        idle();
    }
}

/// What is shown once it is expected, or after 10 s (background listing)
fn shown_when(entry: &gtk4::Entry, expected: &str) -> String {
    let end = Instant::now() + Duration::from_secs(10);
    let mut got = shown(entry);
    while got != expected && Instant::now() < end {
        idle();
        got = shown(entry);
    }
    got
}

fn assert_shown(entry: &gtk4::Entry, expected: &str) {
    assert_eq!(shown_when(entry, expected), expected);
}

fn text(entry: &gtk4::Entry) -> String {
    entry.text().into()
}

fn field(kind: c_int) -> (gtk4::Entry, gtk4::Window) {
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let entry = gtk4::Entry::new();
    bx.append(&entry);
    bx.append(&gtk4::Button::with_label("other"));
    ps::attach(&entry, kind);
    let win = window(&bx);
    entry.grab_focus();
    run_loop();
    (entry, win)
}

fn folders() {
    if no_display() {
        return;
    }
    let (entry, win) = &field(PATH_SUGGEST_FOLDERS);
    assert!(!is_open(entry));
    assert!(!is_open(&gtk4::Entry::new()));
    ps::set_extra(&gtk4::Entry::new(), None); // no suggestions there: ignored
    type_text(entry, "~/al");
    assert!(is_open(entry));
    assert_shown(entry, "~/alpha ~/alphabet");
    // Down, Up past the first (back to the text), Tab: the first, then its entries (none)
    assert!(key(entry, gdk::GDK_KEY_Down, 0));
    assert!(key(entry, gdk::GDK_KEY_Up, 0));
    assert!(key(entry, gdk::GDK_KEY_Down, 0));
    assert!(key(entry, gdk::GDK_KEY_Down, 0));
    assert!(key(entry, gdk::GDK_KEY_Return, 0));
    assert_eq!(text(entry), "~/alphabet");
    assert!(!is_open(entry));
    type_text(entry, "~/");
    assert_shown(entry, "~/alpha ~/alphabet ~/beta ~/bin");
    assert!(key(entry, gdk::GDK_KEY_Tab, 0));
    assert_eq!(text(entry), "~/alpha/");
    run_loop();
    assert!(!is_open(entry));
    // Escape hides; Enter with none chosen is the field's own
    type_text(entry, "~/b");
    assert!(is_open(entry));
    assert!(key(entry, gdk::GDK_KEY_Escape, 0));
    assert!(!is_open(entry));
    assert!(!key(entry, gdk::GDK_KEY_Down, 0));
    // Ctrl+Space shows them for the text as it is
    assert!(key(entry, gdk::GDK_KEY_space, gdk::GDK_CONTROL_MASK));
    run_loop();
    assert!(is_open(entry));
    assert_shown(entry, "~/beta ~/bin ~/alphabet"); // names containing it after
    assert!(!key(entry, gdk::GDK_KEY_Return, 0));
    assert!(!is_open(entry));
    // The focus elsewhere: hidden, typing shows nothing
    type_text(entry, "~/a");
    assert!(is_open(entry));
    next(entry).grab_focus();
    assert!(!is_open(entry));
    type_text(entry, "~/b");
    assert!(!is_open(entry));
    win.destroy();
}

fn programs() {
    if no_display() {
        return;
    }
    let (entry, win) = &field(PATH_SUGGEST_PROGRAMS);
    let text_bin = format!("{}/bin/", root());
    type_text(entry, &text_bin);
    // The Python first, folders with '/', no file that does not run
    assert_shown(entry, "~/bin/python3 ~/bin/sub/ ~/bin/tool");
    // Enter on a folder: no program, its entries listed
    assert!(key(entry, gdk::GDK_KEY_Down, 0));
    assert!(key(entry, gdk::GDK_KEY_Down, 0));
    assert!(key(entry, gdk::GDK_KEY_Return, 0));
    run_loop();
    assert!(text(entry).ends_with("/bin/sub/"));
    assert_shown(entry, "~/bin/sub/inner/");
    assert!(key(entry, gdk::GDK_KEY_Escape, 0));
    let calls = std::rc::Rc::new(RefCell::new(String::new()));
    let seen = calls.clone();
    let extra: ps::ExtraFn = std::rc::Rc::new(move |text: &[u8], is_path: bool| {
        seen.borrow_mut().push_str(&format!("[{} {}]", String::from_utf8_lossy(text), is_path as c_int));
        vec![b"python3.12".to_vec(), b"python3.12".to_vec()]
    });
    ps::set_extra(entry, Some(extra));
    type_text(entry, "py");
    assert_eq!(*calls.borrow(), "[ 0][py 0]"); // set_text() clears first
    assert_shown(entry, "python3.12");
    type_text(entry, &text_bin);
    assert_shown(entry, "~/bin/python3 ~/bin/sub/ ~/bin/tool python3.12");
    win.destroy();
}

fn removed() {
    if no_display() {
        return;
    }
    let (entry, win) = &field(PATH_SUGGEST_FOLDERS);
    let button = &next(entry);
    type_text(entry, "~/");
    assert!(is_open(entry));
    entry.set_text("~/bin/");
    // Removed with the focus and its suggestions shown while a folder is
    // read: it outlives its removal, its listing then shows nothing (no
    // popover out of a window: the old C crashed)
    to::<gtk4::Box>(parent(entry)).remove(entry);
    run_loop();
    assert!(!is_open(entry));
    button.grab_focus();
    run_loop();
    win.destroy();
}

