//! debug_session, against tests/fixtures/fake_dap.py standing for debugpy
//! (a python3 of a folder of its own, the only one in PATH): the keys
//! refused without a session or a tab, a file without a debugger, a
//! compiled program without lldb-dap nor GDB, F9 toggling a breakpoint; a
//! Python file debugged: started (the tab's console, the adapter's
//! stderr), stopped on its breakpoint (the call stack, the status), an
//! expression evaluated, F5 continuing to the program's output, its exit
//! code and the end, then debugged again and stopped with Shift+F5. Needs
//! a display: skipped without one.

use crate::support::app::{new_notebook, notice, spin};
use crate::support::display::no_display;
use crate::support::gui::{all_of, buffer_text, emit, nth, strings, tags_at, window};
use crate::support::{gdk_key, gdk_mods};
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::app_types::App;
use lookin::core::app_types::Tab;
use lookin::debug::debug_session::*;
use std::cell::RefCell;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "debug_session",
    display: true,
    cases: &[("keys", keys), ("session", session)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn init() {
    setenv("LANGUAGE", "C");
    let dir = tmp_dir("test-debug-session-XXXXXX");
    DIR.with(|d| *d.borrow_mut() = Some(dir.clone()));
    // The configuration (debug.ini) of the test, debugpy the fake adapter
    setenv("XDG_CONFIG_HOME", dir.join("config").to_str().unwrap());
    let script = std::env::current_dir().unwrap().join("tests").join("fixtures").join("fake_dap.py");
    let python = format!("#!/bin/sh\nexec /usr/bin/python3 '{}'\n", script.display());
    let fake = put("bin/python3", &python);
    let _ = std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755));
    setenv("PATH", fake.parent().unwrap().to_str().unwrap());
}

fn fini() {
    // (removed here, not by rm from the PATH of the start: the test's PATH
    // holds the fake only)
    if let Some(dir) = DIR.with(|d| d.borrow_mut().take()) {
        if std::fs::remove_dir_all(&dir).is_err() {
            eprintln!("{} not removed", dir.display());
        }
    }
}

fn put(rel: &str, text: &str) -> PathBuf {
    let path = DIR.with(|d| d.borrow().clone()).unwrap().join(rel);
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    let _ = std::fs::write(&path, text);
    path
}

fn console_text(app: App) -> String {
    app.pages.debug.get().map_or(String::new(), |page| buffer_text(&nth::<gtk4::TextView>(page, 0).buffer(), false))
}

/// Spin until the console holds text (5 s at most)
fn wait_console(app: App, text: &str) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if console_text(app).contains(text) {
            return true;
        }
        spin(20);
    }
    eprintln!("console: {}", console_text(app));
    false
}

fn status_text(app: App) -> String {
    nth::<gtk4::Label>(app.pages.debug.get().unwrap(), 0).text().into()
}

fn has_page(app: App) -> bool {
    app.pages.debug.is_set()
}

fn wait_status(app: App, prefix: &str) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if has_page(app) && status_text(app).starts_with(prefix) {
            return true;
        }
        spin(20);
    }
    eprintln!("status: {}", if has_page(app) { status_text(app) } else { "(no tab)".into() });
    false
}

struct Fixture {
    app: App,
    win: gtk4::Window,
    py: Tab,
    c: Tab,
    txt: Tab,
}

fn tab_init(app: App, rel: &str, text: &str) -> Tab {
    let tab = crate::support::editor::tab_new(app, put(rel, text).to_str());
    let buffer = gtk4::TextBuffer::new(None);
    buffer.set_text(text);
    buffer.set_modified(false);
    tab.view.set(Some(&crate::support::app::keep(gtk4::TextView::with_buffer(&buffer).upcast())));
    tab.buffer.set(Some(&buffer));
    crate::support::editor::list_push(&app.editors.tabs, &tab);
    tab
}

fn setup() -> Fixture {
    let app = crate::support::app::app_new();
    app.workspaces.count.set(1);
    let nb = new_notebook(app);
    nb.append_page(&gtk4::Label::new(Some("preview")), None::<&Widget>);
    let win = window(&nb);
    win.set_default_size(900, 700);
    app.frame.window.set(Some(win.upcast_ref()));
    put("proj/.git/HEAD", "ref: refs/heads/main\n");
    let py = tab_init(app, "proj/app.py", "a = 1\nb = 2\nc = 3\n");
    let c = tab_init(app, "proj/main.c", "int main(void) {\n    return 0;\n}\n");
    let txt = tab_init(app, "proj/readme.txt", "read me\n");
    debug_init(app);
    let session = debug_session_key(app);
    assert!(session != 0);
    debug_init(app); // once
    assert!(debug_session_key(app) == session);
    Fixture { app, win, py, c, txt }
}

fn teardown(f: &Fixture) {
    debug_free(f.app);
    assert!(debug_session_key(f.app) == 0);
    debug_free(f.app);
    spin(100);
    f.win.destroy();
    spin(20);
    f.app.pages.debug_parked.clear();
    f.app.editors.tabs.borrow_mut().clear();
}

fn key(app: App, tab: Option<&Tab>, keyval: u32, state: u32) -> bool {
    debug_handle_key(app, tab, gdk_key(keyval), gdk_mods(state))
}

fn active(app: App) -> bool {
    debug_active(app)
}

fn keys() {
    if no_display() {
        return;
    }
    let f = setup();
    let app = f.app;
    // Without a session: the stepping keys are not taken
    assert!(!key(app, Some(&f.py), gdk::GDK_KEY_F6 as u32, 0));
    assert!(!key(app, Some(&f.py), gdk::GDK_KEY_F10 as u32, 0));
    assert!(!key(app, Some(&f.py), gdk::GDK_KEY_F11 as u32, 0));
    assert!(!key(app, Some(&f.py), gdk::GDK_KEY_F11 as u32, gdk::GDK_SHIFT_MASK));
    assert!(!key(app, Some(&f.py), gdk::GDK_KEY_F4 as u32, 0));
    assert!(!key(app, Some(&f.py), gdk::GDK_KEY_F5 as u32, gdk::GDK_ALT_MASK));
    assert!(!key(app, None, gdk::GDK_KEY_F9 as u32, 0));
    assert!(!key(app, Some(&f.py), gdk::GDK_KEY_F9 as u32, gdk::GDK_CONTROL_MASK));
    assert!(!active(app));
    // F5 without a tab, on a file without a debugger, on C without one
    assert!(key(app, None, gdk::GDK_KEY_F5 as u32, 0));
    assert_eq!(notice(app).as_deref(), Some("Open a file of the program to debug, then F5"));
    assert!(key(app, Some(&f.txt), gdk::GDK_KEY_F5 as u32, 0));
    assert_eq!(notice(app).as_deref(), Some("No debugger for this kind of file"));
    debug_start_or_continue(app, Some(&f.c));
    assert_eq!(notice(app).as_deref(), Some("Debugging needs lldb-dap, or GDB 14 or later (gdb -i dap)"));
    assert!(!active(app));
    // F9 toggles a breakpoint (the line of the cursor)
    let buffer = f.py.buffer.get().unwrap();
    buffer.place_cursor(&buffer.iter_at_line(1).unwrap());
    assert!(key(app, Some(&f.py), gdk::GDK_KEY_F9 as u32, 0));
    assert!(key(app, Some(&f.py), gdk::GDK_KEY_F9 as u32, 0));
    teardown(&f);
}

fn session() {
    if no_display() {
        return;
    }
    let f = setup();
    let app = f.app;
    debug_toggle_breakpoint(app, Some(&f.py));
    assert!(key(app, Some(&f.py), gdk::GDK_KEY_F5 as u32, 0));
    assert!(active(app));
    assert!(has_page(app));
    assert!(wait_console(app, "Debugging app.py with debugpy\n"));
    assert!(wait_console(app, "fake-dap ready\n"));
    // Stopped on the breakpoint: the call stack, the status
    assert!(wait_status(app, "Paused  main  main.c:7"));
    assert_eq!(status_text(app), "Paused  main  main.c:7 (breakpoint)");
    let page = &app.pages.debug.get().unwrap();
    assert_eq!(strings(&nth::<gtk4::ListView>(page, 0).model().unwrap()), ["main  main.c:7", "_start"]);
    // The scopes: Locals unfolded and read
    let vars = nth::<gtk4::ListView>(page, 1).model().unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    while vars.n_items() < 3 && Instant::now() < end {
        spin(20);
    }
    assert_eq!(vars.n_items(), 3); // Locals, x, p
                                   // An expression: the fake reverses it
    let entry = all_of::<gtk4::Entry>(page).into_iter().find(|e| e.has_css_class("debug-eval")).unwrap();
    entry.set_text("abc");
    emit(&entry, "activate");
    assert!(wait_console(app, "> abc\ncba\n"));
    // F5 goes on: the program's output, its end
    assert!(key(app, Some(&f.py), gdk::GDK_KEY_F5 as u32, 0));
    assert!(wait_console(app, "The debug session ended\n"));
    let text = console_text(app);
    let at = text.find("hello\nThe program exited with code 3\nThe debug session ended\n");
    assert!(at.is_some());
    let offset = text[..at.unwrap()].chars().count() as i32;
    // The program's output without a tag, the session's messages dimmed
    let console = nth::<gtk4::TextView>(page, 0).buffer();
    assert!(tags_at(&console, offset).is_empty());
    assert_eq!(tags_at(&console, offset + 6), ["debug-info"]);
    assert!(!active(app));
    assert!(wait_status(app, "Not debugging"));
    // Again, stopped by Shift+F5
    assert!(key(app, Some(&f.py), gdk::GDK_KEY_F5 as u32, 0));
    assert!(wait_status(app, "Paused"));
    let text = console_text(app);
    assert!(text.starts_with("Debugging app.py with debugpy\n")); // cleared
    assert!(key(app, Some(&f.py), gdk::GDK_KEY_F5 as u32, gdk::GDK_SHIFT_MASK));
    assert!(wait_console(app, "The debug session ended\n"));
    assert!(!active(app));
    teardown(&f);
}
