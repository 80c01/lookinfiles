//! The real terminal panel for the suites of modules that open terminals
//! (tests/terminal_spy.h before): setup() gives the app the panel (one of
//! its own when it has none) and SHELL a fake that logs its folder then
//! waits; next() gives the folder of the next shell opened.

#[cfg(have_vte)]
use lookin::core::app_types::app_static;
use super::{setenv, tmp_dir};
use lookin::core::app_types::AppData;
#[cfg(have_vte)]
use lookin::terminal::terminal::{terminal_free, terminal_init, terminal_workspace_init, terminal_workspace_shown};
use std::cell::RefCell;
use std::path::PathBuf;

#[derive(Default)]
struct Spy {
    dir: Option<PathBuf>,
    log: Option<PathBuf>,
    own_panel: bool,
}

thread_local! {
    static SPY: RefCell<Spy> = RefCell::default();
}

fn script(dir: &std::path::Path, name: &str, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// # Safety
/// app is a live AppData, GTK initialized
pub unsafe fn setup(app: *mut AppData) {
    let dir = tmp_dir("term-spy-XXXXXX");
    let log = dir.join("log");
    setenv("TERM_SPY_LOG", log.to_str().unwrap());
    script(&dir, "shell", "#!/bin/sh\nprintf '%s\\n' \"$PWD\" >> \"$TERM_SPY_LOG\"\nexec cat > /dev/null\n");
    setenv("SHELL", dir.join("shell").to_str().unwrap());
    unsafe {
        let a = &mut *app;
        let own = a.term_scroll.ptr().is_null();
        if own {
            a.term_scroll.set_ptr(glib::gobject_ffi::g_object_ref_sink(gtk4::ffi::gtk_scrolled_window_new().cast()).cast());
        }
        if a.num_workspaces.get() < 1 {
            a.num_workspaces.set(1);
        }
        // The panel exists with VTE only (terminal/terminal.rs)
        #[cfg(have_vte)]
        {
            terminal_init(app_static(app), a.term_scroll.ptr().cast());
            for i in 0..a.num_workspaces.get() as usize {
                terminal_workspace_init(app_static(app), &mut a.workspaces[i]);
            }
            if a.current_ws.get() >= 0 && a.current_ws.get() < a.num_workspaces.get() {
                terminal_workspace_shown(app_static(app), &mut a.workspaces[a.current_ws.get() as usize]);
            }
        }
        SPY.with_borrow_mut(|s| *s = Spy { dir: Some(dir), log: Some(log), own_panel: own });
    }
}

/// The folder of the next shell opened (waits for its log, at most 10 s;
/// None if none came, and always without VTE)
pub fn next() -> Option<String> {
    if !cfg!(have_vte) {
        return None;
    }
    let log = SPY.with_borrow(|s| s.log.clone()).expect("terminal_spy::setup()");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut text = String::new();
    while std::time::Instant::now() < end {
        text = std::fs::read_to_string(&log).unwrap_or_default();
        if text.contains('\n') {
            break;
        }
        if !super::iterate(false) {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
    let nl = text.find('\n')?;
    std::fs::write(&log, &text[nl + 1..]).unwrap();
    Some(text[..nl].to_string())
}

/// # Safety
/// app is the AppData of setup()
pub unsafe fn teardown(app: *mut AppData) {
    let spy = SPY.take();
    unsafe {
        if spy.own_panel && !(*app).term_scroll.ptr().is_null() {
            glib::gobject_ffi::g_object_unref((*app).term_scroll.ptr().cast());
            (*app).term_scroll.clear();
        }
        #[cfg(have_vte)]
        terminal_free(app_static(app));
    }
    if let Some(dir) = spy.dir {
        std::fs::remove_dir_all(dir).unwrap();
    }
}
