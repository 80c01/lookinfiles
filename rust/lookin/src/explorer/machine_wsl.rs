//! The WSL distributions of this computer in the Machines view
//! (explorer/machine_wsl.rs, Windows): a WSL row below the local
//! machine (none when no distribution is installed, and on other systems),
//! listed with wsl.exe on a worker thread the first time and again on F5;
//! opening a distribution's files, a terminal in it, stopping it.

#![forbid(unsafe_code)]

use crate::core::app_events::{emit, notice, APP_EVENT_CHROME_CHANGED, APP_EVENT_FILES_CHANGED};
use crate::core::app_types::{AppData, app_static, App};
use crate::core::wsl_distros;
use crate::explorer::explorer_row::RowObj;
use crate::explorer::local_machine::{local_machine_make_current, local_machine_open_dir};
use crate::explorer::tree_nav::{explorer_view, tree_nav_selected_row, tree_nav_tree};
use crate::gettext::tr;
use crate::glib as g;
use crate::terminal::terminal::terminal_open_command;
use crate::theme::palette::{palette_color, PAL_FG_FAINT, PAL_FG_SUBTLE, PAL_SUCCESS};
use gtk4::gio;
use gtk4::glib;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, CStr};
use std::ptr::null_mut;

pub const MACHINE_WSL_ROW: &CStr = c"machine_wsl";
const WSL: &str = "machine_wsl";
const WSL_DISTRO: &str = "wsl_distro";
const LOCAL_MACHINE: &str = "local_machine";
use crate::core::app_types::SIDEBAR_VIEW_REMOTE;

pub use crate::core::wsl_distros::Distro;

// No borrow of DISTROS is held across a call out of this module
thread_local! {
    /// The distributions listed (None until then), whether a listing runs or
    /// is done, whether the WSL row is collapsed (session only)
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static DISTROS: RefCell<Option<Vec<Distro>>> = const { RefCell::new(None) };
    static LISTED: Cell<bool> = const { Cell::new(false) };
    // listings run on Windows only
    #[cfg(windows)]
    static LOADING: Cell<bool> = const { Cell::new(false) };
    static COLLAPSED: Cell<bool> = const { Cell::new(false) };
}

fn redraw() {
    let app = APP.get();
    if explorer_view(app) == Some(SIDEBAR_VIEW_REMOTE) {
        emit(app_static(app), APP_EVENT_FILES_CHANGED); // rebuilds the Machines view
    }
}

// ---- Listing with wsl.exe on a worker thread ----------------------------

#[cfg(windows)]
mod listing {
    use super::*;

    /// What wsl.exe writes for argv, as UTF-8, None when it cannot run
    fn run_wsl(argv: &[&str]) -> Option<Vec<u8>> {
        let launcher =
            gio::SubprocessLauncher::new(gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE);
        launcher.setenv("WSL_UTF8", "1", true);
        let args: Vec<&std::ffi::OsStr> = argv.iter().map(std::ffi::OsStr::new).collect();
        let proc_ = launcher.spawn(&args).ok()?;
        let (out, _) = proc_.communicate(None, None::<&gio::Cancellable>).ok()?;
        Some(out.map(|b| wsl_distros::output_to_utf8(&b)).unwrap_or_default())
    }

    /// The distributions, the running ones marked (worker thread)
    fn list() -> Vec<Distro> {
        let verbose = run_wsl(&["wsl.exe", "-l", "-v"]).unwrap_or_default();
        let mut distros: Vec<Distro> = wsl_distros::parse(&verbose)
            .into_iter()
            .map(|(name, version, is_default)| Distro { name, version, is_default, running: false })
            .collect();
        if !distros.is_empty() {
            if let Some(running) = run_wsl(&["wsl.exe", "-l", "--running", "-q"]) {
                for line in running.split(|&c| c == b'\n') {
                    let name = g::strip(line);
                    if let Some(d) = distros.iter_mut().find(|d| d.name == name) {
                        d.running = true;
                    }
                }
            }
        }
        distros
    }

    fn on_listed(distros: Vec<Distro>) {
        LOADING.set(false);
        LISTED.set(true);
        let had = DISTROS.with_borrow(|d| d.as_ref().is_some_and(|d| !d.is_empty()));
        let has = !distros.is_empty();
        DISTROS.set(Some(distros));
        if had || has {
            redraw();
        }
    }

    pub fn maybe_list() {
        if LISTED.get() || LOADING.get() {
            return;
        }
        LOADING.set(true);
        let worker = gio::spawn_blocking(list);
        glib::MainContext::default().spawn_local(async move {
            on_listed(worker.await.unwrap_or_default());
        });
    }
}

#[cfg(windows)]
use listing::maybe_list;

/// Listed with wsl.exe: Windows only
#[cfg(not(windows))]
fn maybe_list() {}

/// List the distributions again at the next redraw (F5)
pub fn machine_wsl_forget() {
    LISTED.set(false);
}

// ---- Rows ---------------------------------------------------------------

fn append_distro_row(parent: &RowObj, d: &Distro) {
    let Some(row) = parent.append(WSL_DISTRO, &d.name, &d.name, &d.name) else { return };
    row.set_glyph(if d.running { "computer-running" } else { "computer" });
    let state = if d.running { tr("running") } else { tr("stopped") };
    let mut text = if d.version > 0 {
        [format!("WSL {} \u{b7} ", d.version).as_bytes(), state.to_bytes()].concat()
    } else {
        state.to_bytes().to_vec()
    };
    if d.is_default {
        text = g::printf_s(&tr("%s · default"), &text);
    }
    let color = palette_color(if d.running { PAL_SUCCESS } else { PAL_FG_SUBTLE } as c_int);
    let text = glib::markup_escape_text(&String::from_utf8_lossy(&text));
    row.set_badge(format!("<span foreground=\"{}\">{}</span>", glib::markup_escape_text(color.as_str()), text));
}

/// Append the WSL row and its distributions below local_row (the local
/// machine), once they are listed; the first call lists them
pub fn machine_wsl_append(local_row: Option<&RowObj>, app: *mut AppData) {
    APP.set(app);
    maybe_list();
    let Some(local_row) = local_row else { return };
    let distros = DISTROS.with_borrow(|d| d.clone().unwrap_or_default());
    if distros.is_empty() {
        return;
    }
    let Some(group) = local_row.append_container(WSL, "WSL", "WSL", "") else { return };
    group.set_glyph("computer");
    group.set_badge(format!("<span foreground=\"{}\">{}</span>", palette_color(PAL_FG_FAINT as c_int).as_str(),
                            distros.len()));
    for d in &distros {
        append_distro_row(&group, d);
    }
}

/// Expand the WSL row below root unless it was collapsed
pub fn machine_wsl_restore_expanded(app: *mut AppData, root: &RowObj) {
    let Some(tree) = tree_nav_tree(app) else { return };
    if COLLAPSED.get() {
        return;
    }
    for machine in root.children() {
        if !machine.is(LOCAL_MACHINE) || !tree.is_expanded(&machine) {
            continue;
        }
        for group in machine.children() {
            if group.is(WSL) {
                tree.set_expanded(&group, true);
            }
        }
    }
}

/// Remember that the WSL row was expanded or collapsed; false for other rows
pub fn machine_wsl_row_toggled(row: &RowObj, expanded: bool) -> bool {
    if !row.is(WSL) {
        return false;
    }
    COLLAPSED.set(!expanded);
    true
}

/// Expand or collapse it (next redraw)
pub fn machine_wsl_set_expanded(expanded: bool) {
    COLLAPSED.set(!expanded);
}

// ---- Selection and keys -------------------------------------------------

/// The selected row is the WSL row or a distribution
pub fn machine_wsl_owns_selected(app: *mut AppData) -> bool {
    tree_nav_selected_row(app).is_some_and(|r| r.is(WSL) || r.is(WSL_DISTRO))
}

/// The listed distribution named name, None when none
pub fn machine_wsl_find(name: &[u8]) -> Option<Distro> {
    DISTROS.with_borrow(|d| d.as_ref()?.iter().find(|d| d.name == name).cloned())
}

/// The distribution of the selected row, None for another row
pub fn machine_wsl_selected(app: *mut AppData) -> Option<Distro> {
    let row = tree_nav_selected_row(app).filter(|r| r.is(WSL_DISTRO))?;
    machine_wsl_find(&row.path_bytes())
}

/// Mark the distribution named name running
fn set_running(name: &[u8]) {
    DISTROS.with_borrow_mut(|d| {
        if let Some(d) = d.as_mut().and_then(|d| d.iter_mut().find(|d| d.name == name)) {
            d.running = true;
        }
    });
}

/// Enter / c: browse the distribution's files, expand the WSL row
pub fn machine_wsl_activate_selected(app: *mut AppData) {
    if let Some(row) = tree_nav_selected_row(app).filter(|r| r.is(WSL)) {
        if let Some(tree) = tree_nav_tree(app) {
            tree.toggle_expanded(&row);
        }
        return;
    }
    let Some(d) = machine_wsl_selected(app) else { return };
    // Reading its folder starts the distribution
    let path = wsl_distros::distro_path(&d.name);
    set_running(&d.name);
    local_machine_open_dir(app, &path);
}

/// t: a terminal in it
pub fn machine_wsl_terminal_selected(app: *mut AppData) {
    let Some(d) = machine_wsl_selected(app) else { return };
    let argv = [b"wsl.exe".as_slice(), b"-d", &d.name, b"--cd", b"~"].map(<[u8]>::to_vec);
    set_running(&d.name);
    local_machine_make_current(app);
    emit(app_static(app), APP_EVENT_CHROME_CHANGED);
    terminal_open_command(app, &argv, None);
}

fn stop_failed(app: App, name: &[u8], e: &glib::Error) {
    let msg = g::printf_strs(&tr("Could not stop %1$s: %2$s"), &[name, e.message().as_bytes()]);
    notice(app, Some(&msg), false);
}

/// Stop (menu): wsl --terminate
pub fn machine_wsl_stop_selected(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let app = app_static(app);
    let Some(d) = machine_wsl_selected(app.as_raw()).filter(|d| d.running) else { return };
    let name = g::path_from_bytes(&d.name);
    let args = [std::ffi::OsStr::new("wsl.exe"), std::ffi::OsStr::new("--terminate"), name.as_os_str()];
    let flags = gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE;
    let proc_ = match gio::Subprocess::newv(&args, flags) {
        Ok(p) => p,
        Err(e) => {
            stop_failed(app, &d.name, &e);
            return;
        }
    };
    proc_.wait_check_async(None::<&gio::Cancellable>, move |res| {
        let app = APP.get();
        match res {
            Ok(()) => notice(app_static(app), Some(&g::printf_s(&tr("%s stopped"), &d.name)), false),
            Err(e) => stop_failed(app_static(app), &d.name, &e),
        }
        machine_wsl_forget();
        redraw();
    });
}
