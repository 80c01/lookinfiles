//! The WSL distributions of this computer in the Machines view
//! (src/explorer/machine_wsl.h, Windows): a WSL row below the local
//! machine (none when no distribution is installed, and on other systems),
//! listed with wsl.exe on a worker thread the first time and again on F5;
//! opening a distribution's files, a terminal in it, stopping it.

use crate::terminal::terminal::terminal_open_command;
use crate::core::app_events::{app_emit, app_notice, APP_EVENT_CHROME_CHANGED, APP_EVENT_FILES_CHANGED};
use crate::core::app_types::AppData;
use crate::core::wsl_distros::{wsl_distro_path, wsl_distros_find, WslDistro};
use crate::explorer::explorer_row::{
    explorer_row_append, explorer_row_append_container, explorer_row_child, explorer_row_is, explorer_row_n_children,
    explorer_row_set_badge, explorer_row_set_glyph, ExplorerRow,
};
use crate::explorer::explorer_tree::{explorer_tree_is_expanded, explorer_tree_set_expanded, explorer_tree_toggle_expanded};
use crate::explorer::local_machine::{local_machine_make_current, local_machine_open_dir};
use crate::explorer::tree_nav::tree_nav_selected;
use crate::gettext::tr;
use crate::glib::{self as g, Gboolean, GPtrArray, MainThreadCell, FALSE, TRUE};
use crate::theme::palette::{palette_color, PAL_FG_FAINT, PAL_FG_SUBTLE, PAL_SUCCESS};
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{null, null_mut};

type Row = *mut ExplorerRow;

const MACHINE_WSL_ROW: &CStr = c"machine_wsl";
const WSL_DISTRO_ROW: &CStr = c"wsl_distro";
const LOCAL_MACHINE_ROW: &CStr = c"local_machine";
/// SIDEBAR_VIEW_REMOTE (app_types.h)
const SIDEBAR_VIEW_REMOTE: c_int = 3;

/// The distributions listed (NULL until then), whether a listing runs or
/// is done, whether the WSL row is collapsed (session only)
struct Mw {
    app: *mut AppData,
    distros: *mut GPtrArray,
    listed: bool,
    #[cfg_attr(not(windows), allow(dead_code))] // listings run on Windows only
    loading: bool,
    collapsed: bool,
}

static MW: MainThreadCell<Mw> = MainThreadCell(std::cell::UnsafeCell::new(Mw {
    app: null_mut(),
    distros: null_mut(),
    listed: false,
    loading: false,
    collapsed: false,
}));

unsafe fn mw() -> &'static mut Mw {
    &mut *MW.0.get()
}

unsafe fn is(row: Row, kind: &CStr) -> bool {
    explorer_row_is(row, kind.as_ptr()) != FALSE
}

unsafe fn redraw() {
    let app = mw().app;
    if !app.is_null() && (*app).sidebar_view == SIDEBAR_VIEW_REMOTE {
        app_emit(app, APP_EVENT_FILES_CHANGED); // rebuilds the Machines view
    }
}

// ---- Listing with wsl.exe on a worker thread ----------------------------

#[cfg(windows)]
mod listing {
    use super::*;
    use crate::core::wsl_distros::{wsl_distros_mark_running, wsl_distros_parse, wsl_output_to_utf8};

    /// What wsl.exe writes for argv, as UTF-8, NULL when it cannot run
    unsafe fn run_wsl(argv: &[&CStr]) -> *mut c_char {
        let launcher = gio::g_subprocess_launcher_new(gio::G_SUBPROCESS_FLAGS_STDOUT_PIPE | gio::G_SUBPROCESS_FLAGS_STDERR_SILENCE);
        gio::g_subprocess_launcher_setenv(launcher, c"WSL_UTF8".as_ptr(), c"1".as_ptr(), TRUE);
        let mut v: Vec<*const c_char> = argv.iter().map(|a| a.as_ptr()).collect();
        v.push(null());
        let proc_ = gio::g_subprocess_launcher_spawnv(launcher, v.as_ptr(), null_mut());
        gobject::g_object_unref(launcher.cast());
        if proc_.is_null() {
            return null_mut();
        }
        let mut out: *mut gffi::GBytes = null_mut();
        let mut text = null_mut();
        if gio::g_subprocess_communicate(proc_, null_mut(), null_mut(), &mut out, null_mut(), null_mut()) != FALSE
            && !out.is_null()
        {
            let mut len = 0usize;
            let data = gffi::g_bytes_get_data(out, &mut len);
            text = wsl_output_to_utf8(data.cast(), len);
        }
        if !out.is_null() {
            gffi::g_bytes_unref(out);
        }
        gobject::g_object_unref(proc_.cast());
        text
    }

    unsafe extern "C" fn distros_unref(data: *mut c_void) {
        gffi::g_ptr_array_unref(data.cast());
    }

    unsafe extern "C" fn list_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, _data: *mut c_void,
                                     _cancel: *mut gio::GCancellable) {
        let verbose = run_wsl(&[c"wsl.exe", c"-l", c"-v"]);
        let distros = wsl_distros_parse(verbose);
        gffi::g_free(verbose.cast());
        if (*distros).len > 0 {
            let running = run_wsl(&[c"wsl.exe", c"-l", c"--running", c"-q"]);
            wsl_distros_mark_running(distros, running);
            gffi::g_free(running.cast());
        }
        gio::g_task_return_pointer(task, distros.cast(), Some(distros_unref));
    }

    unsafe extern "C" fn on_listed(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
        let mw = mw();
        mw.loading = false;
        mw.listed = true;
        let had = !mw.distros.is_null() && (*mw.distros).len > 0;
        if !mw.distros.is_null() {
            gffi::g_ptr_array_unref(std::mem::replace(&mut mw.distros, null_mut()).cast());
        }
        mw.distros = gio::g_task_propagate_pointer(res.cast(), null_mut()).cast();
        if had || (!mw.distros.is_null() && (*mw.distros).len > 0) {
            redraw();
        }
    }

    pub unsafe fn maybe_list() {
        let mw = mw();
        if mw.listed || mw.loading {
            return;
        }
        mw.loading = true;
        let task = gio::g_task_new(null_mut(), null_mut(), Some(on_listed), null_mut());
        gio::g_task_run_in_thread(task, Some(list_thread));
        gobject::g_object_unref(task.cast());
    }
}

#[cfg(windows)]
use listing::maybe_list;

/// Listed with wsl.exe: Windows only
#[cfg(not(windows))]
fn maybe_list() {}

/// List the distributions again at the next redraw (F5)
#[no_mangle]
pub extern "C" fn machine_wsl_forget() {
    // SAFETY: main thread
    unsafe { mw().listed = false };
}

// ---- Rows ---------------------------------------------------------------

unsafe fn append_distro_row(parent: Row, d: *const WslDistro) {
    let row = explorer_row_append(parent, WSL_DISTRO_ROW.as_ptr(), (*d).name, (*d).name, (*d).name);
    let running = (*d).running != FALSE;
    explorer_row_set_glyph(row, if running { c"computer-running".as_ptr() } else { c"computer".as_ptr() });
    let state = if running { tr("running") } else { tr("stopped") };
    let mut text = if (*d).version > 0 {
        gffi::g_strdup_printf(c"WSL %d \xc2\xb7 %s".as_ptr(), (*d).version, state.as_ptr())
    } else {
        gffi::g_strdup(state.as_ptr())
    };
    if (*d).is_default != FALSE {
        let with = gffi::g_strdup_printf(tr("%s · default").as_ptr(), text);
        gffi::g_free(text.cast());
        text = with;
    }
    let badge = gffi::g_markup_printf_escaped(c"<span foreground=\"%s\">%s</span>".as_ptr(),
                                              palette_color(if running { PAL_SUCCESS } else { PAL_FG_SUBTLE } as c_int), text);
    explorer_row_set_badge(row, badge);
    gffi::g_free(badge.cast());
    gffi::g_free(text.cast());
}

/// Append the WSL row and its distributions below local_row (the local
/// machine), once they are listed; the first call lists them
///
/// # Safety
/// `local_row` NULL or a row, `app` the application.
#[no_mangle]
pub unsafe extern "C" fn machine_wsl_append(local_row: Row, app: *mut AppData) {
    let mw = mw();
    mw.app = app;
    maybe_list();
    if local_row.is_null() || mw.distros.is_null() || (*mw.distros).len == 0 {
        return;
    }
    let group = explorer_row_append_container(local_row, MACHINE_WSL_ROW.as_ptr(), c"WSL".as_ptr(), c"WSL".as_ptr(),
                                              c"".as_ptr());
    explorer_row_set_glyph(group, c"computer".as_ptr());
    let count = gffi::g_strdup_printf(c"<span foreground=\"%s\">%u</span>".as_ptr(), palette_color(PAL_FG_FAINT as c_int),
                                      (*mw.distros).len);
    explorer_row_set_badge(group, count);
    gffi::g_free(count.cast());
    for &d in g::ptr_array_items::<WslDistro>(mw.distros) {
        append_distro_row(group, d);
    }
}

/// Expand the WSL row below root unless it was collapsed
///
/// # Safety
/// `app` NULL or the application, `root` NULL or a row.
#[no_mangle]
pub unsafe extern "C" fn machine_wsl_restore_expanded(app: *mut AppData, root: Row) {
    if app.is_null() || (*app).tree.is_null() || root.is_null() || mw().collapsed {
        return;
    }
    for i in 0..explorer_row_n_children(root) {
        let machine = explorer_row_child(root, i);
        if !is(machine, LOCAL_MACHINE_ROW) || explorer_tree_is_expanded((*app).tree, machine) == FALSE {
            continue;
        }
        for j in 0..explorer_row_n_children(machine) {
            let group = explorer_row_child(machine, j);
            if is(group, MACHINE_WSL_ROW) {
                explorer_tree_set_expanded((*app).tree, group, TRUE);
            }
        }
    }
}

/// Remember that the WSL row was expanded or collapsed; FALSE for other rows
///
/// # Safety
/// `row` NULL or a row.
#[no_mangle]
pub unsafe extern "C" fn machine_wsl_row_toggled(row: Row, expanded: Gboolean) -> Gboolean {
    if !is(row, MACHINE_WSL_ROW) {
        return FALSE;
    }
    mw().collapsed = expanded == FALSE;
    TRUE
}

/// Expand or collapse it (next redraw)
#[no_mangle]
pub extern "C" fn machine_wsl_set_expanded(expanded: Gboolean) {
    // SAFETY: main thread
    unsafe { mw().collapsed = expanded == FALSE };
}

// ---- Selection and keys -------------------------------------------------

unsafe fn selected(app: *mut AppData) -> Row {
    if app.is_null() {
        null_mut()
    } else {
        tree_nav_selected(app)
    }
}

/// The selected row is the WSL row or a distribution
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn machine_wsl_owns_selected(app: *mut AppData) -> Gboolean {
    let row = selected(app);
    (is(row, MACHINE_WSL_ROW) || is(row, WSL_DISTRO_ROW)) as Gboolean
}

/// The listed distribution named name, NULL when none (borrowed)
///
/// # Safety
/// `name` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn machine_wsl_find(name: *const c_char) -> *const WslDistro {
    wsl_distros_find(mw().distros, name)
}

/// The distribution of the selected row, NULL for another row (borrowed)
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn machine_wsl_selected(app: *mut AppData) -> *const WslDistro {
    let row = selected(app);
    if is(row, WSL_DISTRO_ROW) {
        machine_wsl_find((*row).path)
    } else {
        null()
    }
}

/// Enter / c: browse the distribution's files, expand the WSL row
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn machine_wsl_activate_selected(app: *mut AppData) {
    let row = selected(app);
    if is(row, MACHINE_WSL_ROW) {
        explorer_tree_toggle_expanded((*app).tree, row);
        return;
    }
    let d = machine_wsl_selected(app) as *mut WslDistro;
    if d.is_null() {
        return;
    }
    // Reading its folder starts the distribution
    let path = wsl_distro_path((*d).name);
    (*d).running = TRUE;
    local_machine_open_dir(app, path);
    gffi::g_free(path.cast());
}

/// t: a terminal in it
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn machine_wsl_terminal_selected(app: *mut AppData) {
    let d = machine_wsl_selected(app) as *mut WslDistro;
    if d.is_null() {
        return;
    }
    let argv = [c"wsl.exe".as_ptr(), c"-d".as_ptr(), (*d).name as *const c_char, c"--cd".as_ptr(), c"~".as_ptr(), null()];
    (*d).running = TRUE;
    local_machine_make_current(app);
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    terminal_open_command(app, argv.as_ptr(), null());
}

unsafe extern "C" fn on_stopped(source: *mut gobject::GObject, res: *mut gio::GAsyncResult, data: *mut c_void) {
    let name = data as *mut c_char;
    let mut error: *mut gffi::GError = null_mut();
    let app = mw().app;
    if gio::g_subprocess_wait_check_finish(source.cast(), res, &mut error) != FALSE {
        let msg = gffi::g_strdup_printf(tr("%s stopped").as_ptr(), name);
        app_notice(app, msg, FALSE);
        gffi::g_free(msg.cast());
    } else {
        let msg = gffi::g_strdup_printf(tr("Could not stop %1$s: %2$s").as_ptr(), name, (*error).message);
        app_notice(app, msg, FALSE);
        gffi::g_free(msg.cast());
        gffi::g_error_free(error);
    }
    gffi::g_free(name.cast());
    machine_wsl_forget();
    redraw();
}

/// Stop (menu): wsl --terminate
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn machine_wsl_stop_selected(app: *mut AppData) {
    let d = machine_wsl_selected(app);
    if d.is_null() || (*d).running == FALSE {
        return;
    }
    let argv = [c"wsl.exe".as_ptr(), c"--terminate".as_ptr(), (*d).name as *const c_char, null()];
    let mut error: *mut gffi::GError = null_mut();
    let proc_ = gio::g_subprocess_newv(argv.as_ptr(), gio::G_SUBPROCESS_FLAGS_STDOUT_SILENCE | gio::G_SUBPROCESS_FLAGS_STDERR_SILENCE,
                                       &mut error);
    if proc_.is_null() {
        let msg = gffi::g_strdup_printf(tr("Could not stop %1$s: %2$s").as_ptr(), (*d).name, (*error).message);
        app_notice(app, msg, FALSE);
        gffi::g_free(msg.cast());
        gffi::g_error_free(error);
        return;
    }
    gio::g_subprocess_wait_check_async(proc_, null_mut(), Some(on_stopped), gffi::g_strdup((*d).name).cast());
    gobject::g_object_unref(proc_.cast());
}
