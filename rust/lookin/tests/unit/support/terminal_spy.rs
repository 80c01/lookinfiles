//! The real terminal panel for the suites of modules that open terminals
//! (tests/terminal_spy.h before): setup() gives the app the panel (one of
//! its own when it has none) and SHELL a fake that logs its folder then
//! waits; next() gives the folder of the next shell opened.

use super::{setenv, tmp_dir};
use gtk4::prelude::*;
use lookin::core::app_types::App;
#[cfg(have_vte)]
use lookin::terminal::terminal::{terminal_free, terminal_init, terminal_workspace_init, terminal_workspace_shown};
use std::cell::RefCell;
use std::path::PathBuf;

#[derive(Default)]
struct Spy {
    dir: Option<PathBuf>,
    log: Option<PathBuf>,
    /// The panel made here, held (a Slot of AppData is weak)
    own_panel: Option<gtk4::ScrolledWindow>,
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

pub fn setup(app: App) {
    let dir = tmp_dir("term-spy-XXXXXX");
    let log = dir.join("log");
    setenv("TERM_SPY_LOG", log.to_str().unwrap());
    script(&dir, "shell", "#!/bin/sh\nprintf '%s\\n' \"$PWD\" >> \"$TERM_SPY_LOG\"\nexec cat > /dev/null\n");
    setenv("SHELL", dir.join("shell").to_str().unwrap());
    let own = (!app.frame.terminal.is_set()).then(gtk4::ScrolledWindow::new);
    if let Some(panel) = &own {
        app.frame.terminal.set(Some(panel.upcast_ref()));
    }
    if app.workspaces.count.get() < 1 {
        app.workspaces.count.set(1);
    }
    // The panel exists with VTE only (terminal/terminal.rs)
    #[cfg(have_vte)]
    {
        terminal_init(app, app.frame.terminal.get().and_downcast_ref());
        for ws in &app.workspaces.layouts[..app.workspaces.count.get() as usize] {
            terminal_workspace_init(app, ws);
        }
        if (0..app.workspaces.count.get()).contains(&app.workspaces.current.get()) {
            terminal_workspace_shown(app, &app.workspaces.layouts[app.workspaces.current.get() as usize]);
        }
    }
    SPY.set(Spy { dir: Some(dir), log: Some(log), own_panel: own });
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

/// The panel of setup() gone
pub fn teardown(app: App) {
    let spy = SPY.take();
    if spy.own_panel.is_some() {
        app.frame.terminal.clear();
    }
    #[cfg(have_vte)]
    terminal_free(app);
    if let Some(dir) = spy.dir {
        std::fs::remove_dir_all(dir).unwrap();
    }
}
