//! Running the cells of a Jupyter notebook tab (see ipynb_tab.rs and
//! ipynb_tab_private.rs)
//!
//! Written on the C API of GTK, as the C was.

use crate::core::remote_path::{remote_path_display, remote_path_locate};
use crate::core::ssh_session::{ssh_session_argv, SshTarget};
use crate::gettext::{tr_static, tr_static_cstr};
use crate::glib::g_strdup_printf;
use gtk4::glib;
use gtk4::prelude::*;
use std::time::Duration;
use crate::jupyter::ipynb_complete::ipynb_complete_reply;
use crate::jupyter::ipynb_doc::*;
use crate::jupyter::ipynb_kernel::*;
use crate::jupyter::ipynb_python;
use crate::jupyter::ipynb_save::{ipynb_dialog_body, ipynb_dialog_label};
use crate::jupyter::ipynb_select::{ipynb_select_clear, ipynb_select_range};
use crate::jupyter::ipynb_tab_private::*;
use crate::theme::icons::{icon_button_new, icon_button_set_content};
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_new_empty, app_dialog_run,
                             app_dialog_set_default_response};
use crate::widgets::path_suggest::{path_suggest_attach, path_suggest_set_extra};
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::translate::from_glib_none;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::mem::MaybeUninit;
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Clicked = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);

const BRIDGE_RESOURCE: &CStr = c"/org/lookin/jupyter/ipynb_bridge.py";
const SPEC_KEY: &CStr = c"lookin-ipynb-kernel-spec";
/// The time of a cell running: tenths of a second
const TIMING_TICK_MS: u64 = 100;

// IpynbKernelState
const KERNEL_OFF: c_int = 0;
const KERNEL_STARTING: c_int = 1;
const KERNEL_IDLE: c_int = 2;
const KERNEL_BUSY: c_int = 3;
const KERNEL_DEAD: c_int = 4;

// AppResponse (dialog.h)
use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK};
use crate::widgets::path_suggest::PATH_SUGGEST_PROGRAMS;


unsafe fn doc(t: &IpynbTab) -> *mut IpynbDoc {
    let t = std::ptr::from_ref(t).cast_mut();
    (*t).doc.get().cast()
}

/// The tab's kernel (a Box of ensure_kernel())
unsafe fn kernel<'a>(t: *mut IpynbTab) -> Option<&'a IpynbKernel> {
    (*t).kernel.get().cast::<IpynbKernel>().as_ref()
}

/// The state of the tab's kernel (KERNEL_OFF without one)
fn kernel_state(t: &IpynbTab) -> c_int {
    // SAFETY: t->kernel is NULL or the tab's live IpynbKernel
    unsafe { t.kernel.get().cast::<IpynbKernel>().as_ref() }.map_or(KERNEL_OFF, IpynbKernel::state)
}

/// A kernel that runs (or starts)
fn kernel_on(t: &IpynbTab) -> bool {
    kernel_state(t) != KERNEL_OFF
}

/// g_clear_pointer(&t->kernel, ipynb_kernel_free)
fn clear_kernel(t: &IpynbTab) {
    let k = t.kernel.replace(null_mut()).cast::<IpynbKernel>();
    if !k.is_null() {
        // SAFETY: a Box of ensure_kernel(), let go of above
        drop(unsafe { Box::from_raw(k) });
    }
}

fn clear_string(s: &Str) {
    s.put(None);
}

fn tr_s(msgid: &'static str) -> String {
    tr_static_cstr(msgid).to_string_lossy().into_owned()
}

/// A translated format taking strings, filled
fn tr_fmt(msgid: &'static str, args: &[&str]) -> String {
    let args: Vec<&[u8]> = args.iter().map(|a| a.as_bytes()).collect();
    String::from_utf8_lossy(&crate::glib::printf_strs(tr_static_cstr(msgid), &args)).into_owned()
}

// --- Run times ---

fn timing_of(t: &IpynbTab, key: c_uint) -> Option<IpynbTiming> {
    t.timings.borrow().get(&key).copied()
}

/// The times of the cells running shown again, while some run
fn on_timing_tick(t: &IpynbTab) -> glib::ControlFlow {
    let running: Vec<c_uint> = t.timings.borrow().iter().filter(|(_, v)| v.took < 0).map(|(k, _)| *k).collect();
    for &key in &running {
        let index = t.doc.borrow().find_cell(key);
        if index >= 0 {
            ipynb_tab_refresh_time(t, index as c_uint);
        }
    }
    if running.is_empty() {
        t.timing_source.forget();
        return glib::ControlFlow::Break;
    }
    glib::ControlFlow::Continue
}

/// The kernel starts running the cell with key (not when it is queued)
fn timing_start(t: &IpynbTab, key: c_uint) {
    t.timings.borrow_mut().insert(key, IpynbTiming { start: glib::monotonic_time(), took: -1, failed: false });
    if !t.timing_source.is_set() {
        let weak = t.weak();
        t.timing_source.set(glib::timeout_add_local(Duration::from_millis(TIMING_TICK_MS), move || {
            weak.upgrade().map_or(glib::ControlFlow::Break, |t| on_timing_tick(&t))
        }));
    }
}

/// The cell with key ended, with status "ok", "error" or "aborted" (skipped
/// after an error: shown as not run), or None when the kernel stopped (an
/// error): keeps the time it took
fn timing_stop(t: &IpynbTab, key: c_uint, status: Option<&[u8]>) {
    let mut timings = t.timings.borrow_mut();
    let Some(timing) = timings.get_mut(&key) else { return };
    if timing.took >= 0 {
        return;
    }
    if status == Some(b"aborted") {
        timings.remove(&key);
        return;
    }
    timing.took = glib::monotonic_time() - timing.start;
    timing.failed = status != Some(b"ok");
}

/// Where the code cell at index is in its last run since the tab opened,
/// and the text shown in its head (NULL for IPYNB_RUN_NONE, caller frees)
///
/// # Safety
/// `t` is a notebook tab, `text` a string location.
pub unsafe fn ipynb_run_state(t: &IpynbTab, index: c_uint, text: *mut *mut c_char) -> IpynbRunState {
    let t = std::ptr::from_ref(t).cast_mut();
    let key = (*t).doc.borrow().cell_key(index);
    let timing = timing_of(&*t, key);
    *text = null_mut();
    let Some(timing) = timing else {
        if !(*t).running.contains(key) {
            return IPYNB_RUN_NONE;
        }
        *text = gl::g_strdup(tr_static("waiting"));
        return IPYNB_RUN_WAITING;
    };
    let took = crate::glib::strdup(crate::core::run_time::format(if timing.took >= 0 {
        timing.took
    } else {
        gtk4::glib::monotonic_time() - timing.start
    }).as_bytes());
    let state = if timing.took < 0 {
        IPYNB_RUN_RUNNING
    } else if timing.failed {
        IPYNB_RUN_ERROR
    } else {
        IPYNB_RUN_OK
    };
    let mark: &CStr = if state == IPYNB_RUN_RUNNING {
        c"●"
    } else if state == IPYNB_RUN_OK {
        c"✓"
    } else {
        c"✗"
    };
    *text = g_strdup_printf(c"%s %s".as_ptr(), mark.as_ptr(), took);
    gl::g_free(took.cast());
    state
}

// --- Showing what the kernel does ---

/// Why the kernel is not running, shown until it runs again (error: the
/// text, details: the bridge's error output)
fn set_kernel_error(t: &IpynbTab, error: Option<&str>, details: Option<&str>) {
    t.kernel_error.put(error);
    t.kernel_details.put(details.filter(|d| !d.is_empty()));
}

fn set_sensitive(button: &W<gtk4::Button>, on: bool) {
    if let Some(b) = button.opt() {
        b.set_sensitive(on);
    }
}

fn update_kernel_label(t: &IpynbTab) {
    let state = kernel_state(t);
    let Some(label) = t.kernel_state.opt() else { return };
    if let (KERNEL_OFF, Some(error)) = (state, t.kernel_error.string()) {
        label.set_text(&error);
        label.add_css_class("ipynb-error");
        label.set_tooltip_text(Some(&t.kernel_details.string().unwrap_or(error)));
        set_sensitive(&t.interrupt_button, false);
        set_sensitive(&t.restart_button, false);
        return;
    }
    label.remove_css_class("ipynb-error");
    let has_kernel = t.doc.borrow().kernel().is_some();
    let text = tr_s(match state {
        KERNEL_STARTING => "Kernel starting…",
        KERNEL_IDLE => "Kernel idle",
        KERNEL_BUSY => "Kernel busy",
        KERNEL_DEAD => "Kernel died",
        _ if has_kernel => "Kernel not started",
        _ => "No kernel",
    });
    let on = state != KERNEL_OFF;
    let where_ = match t.kernel_host.string() {
        Some(host) if on => tr_fmt("%1$s on %2$s", &[&text, &host]),
        _ => text,
    };
    // The Python that runs it: its environment, else its path
    let python = t.kernel_python.string().filter(|_| on).unwrap_or_default();
    let which = t.kernel_env.string().filter(|e| on && !e.is_empty()).unwrap_or_else(|| python.clone());
    if !which.is_empty() {
        // TRANSLATORS: the kernel state and its Python, e.g. "Kernel idle (project/.venv)"
        label.set_text(&tr_fmt("%1$s (%2$s)", &[&where_, &which]));
    } else {
        label.set_text(&where_);
    }
    label.set_tooltip_text(Some(python.as_str()).filter(|p| !p.is_empty()));
    set_sensitive(&t.interrupt_button, on && state != KERNEL_DEAD);
    set_sensitive(&t.restart_button, on);
}

/// Show the cell with key again soon: outputs written in many pieces are
/// drawn once per main loop turn
fn queue_refresh(t: &IpynbTab, key: c_uint) {
    t.stale.add(key);
    if t.refresh_source.is_set() {
        return;
    }
    let weak = t.weak();
    t.refresh_source.set(glib::idle_add_local_once(move || {
        let Some(t) = weak.upgrade() else { return };
        t.refresh_source.forget();
        for key in t.stale.take() {
            let index = t.doc.borrow().find_cell(key);
            if index >= 0 {
                ipynb_tab_refresh_cell(&t, index as c_uint);
            }
        }
    }));
}

/// No cell runs any more (the kernel stopped or restarted)
fn forget_running(t: &IpynbTab) {
    for key in t.running.take() {
        timing_stop(t, key, None);
        queue_refresh(t, key);
    }
    t.clear_wait.set(0);
    if let Some(row) = t.input_row.opt() {
        row.set_visible(false);
    }
}

// --- Kernel events ---

fn on_state(t: &IpynbTab, state: c_int) {
    update_kernel_label(t);
    if state == KERNEL_DEAD || state == KERNEL_OFF {
        forget_running(t);
    }
}

/// The kernel's info told the notebook: marked changed when it changed
fn set_kernel_info(t: &IpynbTab, kernelspec: Option<&[u8]>, language_info: Option<&[u8]>) -> bool {
    let (spec, info) = (kernelspec.map(c_of), language_info.map(c_of));
    let changed = {
        let mut doc = t.doc.borrow_mut();
        // SAFETY: the tab's doc, borrowed; NULL or C strings
        unsafe { ipynb_doc_set_kernel_info(&mut *doc, ptr_of(&spec), ptr_of(&info)) != 0 }
    };
    if changed {
        ipynb_tab_mark_changed(t);
        // SAFETY: the tab, alive (borrowed)
        unsafe { ipynb_tab_update_info(t) };
    }
    changed
}

fn on_started(t: &IpynbTab, kernelspec: Option<&[u8]>, language_info: Option<&[u8]>, python: &[u8], env: &[u8]) {
    set_kernel_error(t, None, None);
    t.kernel_python.put(Some(&String::from_utf8_lossy(crate::glib::until_nul(python))));
    t.kernel_env.put(Some(&String::from_utf8_lossy(crate::glib::until_nul(env))));
    update_kernel_label(t);
    set_kernel_info(t, kernelspec, language_info);
}

/// Jupyter missing: where to install it (venv: the virtual environment
/// found without it)
fn no_jupyter_text(t: &IpynbTab, venv: Option<&str>) -> String {
    let host = t.kernel_host.string();
    match (venv.filter(|v| !v.is_empty()), host) {
        (Some(venv), Some(host)) => tr_fmt(
            "Running cells needs Jupyter in the virtual environment %1$s on %2$s: pip install ipykernel",
            &[venv, &host],
        ),
        (Some(venv), None) => {
            tr_fmt("Running cells needs Jupyter in the virtual environment %s: pip install ipykernel", &[venv])
        }
        (None, Some(host)) => tr_fmt("Running cells needs Jupyter on %s: pip install jupyter_client ipykernel", &[&host]),
        (None, None) => tr_s("Running cells needs Jupyter: pip install jupyter_client ipykernel"),
    }
}

/// What a failure of the bridge (ipynb_kernel.rs) means
fn failure_text(t: &IpynbTab, code: &[u8], message: &[u8]) -> String {
    let message = String::from_utf8_lossy(crate::glib::until_nul(message)).into_owned();
    match crate::glib::until_nul(code) {
        b"no-jupyter" => no_jupyter_text(t, None),
        b"no-jupyter-venv" => no_jupyter_text(t, Some(&message)),
        b"no-python" => match t.kernel_host.string() {
            Some(host) => tr_fmt("Running cells needs Python 3 on %s", &[&host]),
            None => tr_s("Running cells needs Python 3"),
        },
        b"no-kernel" => tr_fmt("Kernel not installed: %s", &[&message]),
        // message: what the bridge (Python, ssh) wrote last on its error output
        // (a traceback ends with the error)
        b"exited" if !message.is_empty() => {
            tr_fmt("The kernel stopped: %s", &[message.rsplit('\n').next().unwrap_or_default()])
        }
        b"exited" => tr_s("The kernel stopped (no error message)"),
        _ => tr_fmt("Kernel error: %s", &[&message]),
    }
}

fn on_failed(t: &IpynbTab, code: &[u8], message: &[u8]) {
    let text = failure_text(t, code, message);
    let code = crate::glib::until_nul(code);
    if code == b"command" {
        t.set_status(&text, true); // the kernel still runs
    } else {
        // Kept in the kernel's label: a later "Saved" does not hide it
        let details = (code == b"exited").then(|| String::from_utf8_lossy(crate::glib::until_nul(message)).into_owned());
        set_kernel_error(t, Some(&text), details.as_deref());
        forget_running(t);
    }
    update_kernel_label(t);
}

fn on_execute_input(t: &IpynbTab, key: c_uint, count: c_int) {
    let index = t.doc.borrow().find_cell(key);
    if index < 0 {
        return;
    }
    t.doc.borrow_mut().set_execution_count(index as c_uint, count);
    ipynb_tab_mark_changed(t);
    timing_start(t, key);
    queue_refresh(t, key);
}

/// Remove the outputs of a cell, keeping its execution count
fn clear_outputs(t: &IpynbTab, index: c_uint) {
    let mut doc = t.doc.borrow_mut();
    let count = doc.execution_count(index);
    doc.clear_outputs(index);
    doc.set_execution_count(index, count);
}

fn on_output(t: &IpynbTab, key: c_uint, json: &[u8]) {
    let index = t.doc.borrow().find_cell(key);
    if index < 0 {
        return; // deleted while it runs
    }
    if t.clear_wait.get() == key {
        t.clear_wait.set(0);
        clear_outputs(t, index as c_uint);
    }
    let json = c_of(json);
    let added = {
        let mut doc = t.doc.borrow_mut();
        // SAFETY: the tab's doc, borrowed; a C string of its length
        unsafe {
            ipynb_doc_append_output(&mut *doc, index as c_uint, json.as_ptr(), json.as_bytes().len(), null_mut()) != 0
        }
    };
    if added {
        ipynb_tab_mark_changed(t);
        queue_refresh(t, key);
    }
}

fn on_clear_output(t: &IpynbTab, key: c_uint, wait: bool) {
    let index = t.doc.borrow().find_cell(key);
    if index < 0 {
        return;
    }
    if wait {
        t.clear_wait.set(key); // at its next output: no flicker
        return;
    }
    clear_outputs(t, index as c_uint);
    ipynb_tab_mark_changed(t);
    queue_refresh(t, key);
}

fn on_done(t: &IpynbTab, key: c_uint, status: &[u8]) {
    t.running.remove(key);
    timing_stop(t, key, Some(crate::glib::until_nul(status)));
    if t.clear_wait.get() == key {
        t.clear_wait.set(0);
    }
    queue_refresh(t, key);
}

fn on_input_request(t: &IpynbTab, prompt: &[u8], password: bool) {
    let prompt = String::from_utf8_lossy(crate::glib::until_nul(prompt)).into_owned();
    if let Some(label) = t.input_prompt.opt() {
        label.set_text(&if prompt.is_empty() { tr_s("Input:") } else { prompt });
    }
    let (Some(entry), Some(secret), Some(row)) = (t.input_entry.opt(), t.input_password.opt(), t.input_row.opt())
    else {
        return;
    };
    entry.set_visible(!password);
    secret.set_visible(password);
    entry.set_text("");
    secret.set_text("");
    row.set_visible(true);
    if password {
        secret.grab_focus();
    } else {
        entry.grab_focus();
    }
}

/// A C string of a callback's text
fn c_of(s: &[u8]) -> CString {
    crate::glib::cstring(s)
}

fn ptr_of(s: &Option<CString>) -> *const c_char {
    s.as_ref().map_or(null(), |c| c.as_ptr())
}

/// The kernel's callbacks, for the tab t (held weakly)
fn callbacks(t: &IpynbTab) -> IpynbKernelCallbacks {
    let w = || t.weak();
    let (w1, w2, w3, w4, w5, w6, w7, w8, w9) = (w(), w(), w(), w(), w(), w(), w(), w(), w());
    IpynbKernelCallbacks {
        state_changed: Some(Box::new(move |state| {
            if let Some(t) = w1.upgrade() {
                on_state(&t, state);
            }
        })),
        started: Some(Box::new(move |spec, info, _display, python, env| {
            if let Some(t) = w2.upgrade() {
                on_started(&t, spec, info, python, env);
            }
        })),
        failed: Some(Box::new(move |code, message| {
            if let Some(t) = w3.upgrade() {
                on_failed(&t, code, message);
            }
        })),
        execute_input: Some(Box::new(move |cell, count| {
            if let Some(t) = w4.upgrade() {
                on_execute_input(&t, cell, count);
            }
        })),
        output: Some(Box::new(move |cell, json| {
            if let Some(t) = w5.upgrade() {
                on_output(&t, cell, json);
            }
        })),
        clear_output: Some(Box::new(move |cell, wait| {
            if let Some(t) = w6.upgrade() {
                on_clear_output(&t, cell, wait);
            }
        })),
        done: Some(Box::new(move |cell, status| {
            if let Some(t) = w7.upgrade() {
                on_done(&t, cell, status);
            }
        })),
        input_request: Some(Box::new(move |prompt, password| {
            if let Some(t) = w8.upgrade() {
                on_input_request(&t, prompt, password);
            }
        })),
        complete: Some(Box::new(move |request, matches, kinds, start, end| {
            if let Some(t) = w9.upgrade() {
                ipynb_complete_reply(&t, request, matches, kinds, start, end);
            }
        })),
    }
}

// --- Starting the kernel ---

/// The file of the Pythons chosen for folders (ipynb_python.rs). Caller frees.
unsafe fn choices_file() -> *mut c_char {
    let config = crate::glib::strdup(&crate::glib::path_bytes(&crate::core::app_paths::app_config_path()));
    let file = gl::g_build_filename(config, c"jupyter.ini".as_ptr(), null::<c_char>());
    gl::g_free(config.cast());
    file
}

/// The Python chosen for the notebook's folder, or NULL. Caller frees.
unsafe fn chosen_python(t: &IpynbTab) -> *mut c_char {
    let t = std::ptr::from_ref(t).cast_mut();
    let file = choices_file();
    let python = chosen_in(file, (*t).dir.get());
    gl::g_free(file.cast());
    python
}

/// ipynb_python::chosen() in file for dir (NULL: none), or NULL. Caller
/// frees.
unsafe fn chosen_in(file: *const c_char, dir: *const c_char) -> *mut c_char {
    match (crate::glib::cstr(file), crate::glib::cstr(dir)) {
        (Some(file), Some(dir)) => ipynb_python::chosen(file, dir).map_or(null_mut(), |p| crate::glib::strdup(&p)),
        _ => null_mut(),
    }
}

/// The bridge on the machine of a notebook in a mounted remote folder: ssh
/// running it there with the Python of the notebook's virtual environment
/// or python3 (ipynb_python_remote_command()), *cwd the notebook's folder on
/// the machine and t->kernel_host its name. NULL for a local notebook.
unsafe fn remote_bridge_argv(t: &IpynbTab, script: *mut gl::GBytes, cwd: *mut *mut c_char) -> *mut *mut c_char {
    let t = std::ptr::from_ref(t).cast_mut();
    let mut target = MaybeUninit::<SshTarget>::zeroed();
    let mut remote: *mut c_char = null_mut();
    let mut machine: *mut c_char = null_mut();
    if remote_path_locate((*t).app.get(), (*t).dir.get(), target.as_mut_ptr(), &mut remote, &mut machine) == 0 {
        return null_mut();
    }
    // Through the master connection of the machine: pipes only, no tty
    let args = ssh_session_argv(target.as_ptr(), 0) as *mut gl::GPtrArray;
    let mut size = 0usize;
    let data = gl::g_bytes_get_data(script, &mut size);
    let text = gl::g_strndup(data.cast(), size);
    let chosen = chosen_python(&*t);
    let command = ipynb_python::remote_command(crate::glib::cstr(text).unwrap_or_default(),
                                               crate::glib::cstr(remote).unwrap_or_default(), crate::glib::cstr(chosen));
    gl::g_ptr_array_add(args, crate::glib::strdup(&command).cast());
    gl::g_free(chosen.cast());
    gl::g_free(text.cast());
    gl::g_ptr_array_add(args, null_mut());
    (*t).kernel_host.set(machine);
    if !cwd.is_null() {
        *cwd = remote;
    } else {
        gl::g_free(remote.cast());
    }
    gl::g_ptr_array_free(args, 0).cast()
}

/// python -c <the bridge script> here (the Python of the notebook's virtual
/// environment, *envp then its environment, else python3), or ssh running
/// it on the remote machine of the notebook (*cwd then set to its folder
/// there); NULL with error set. Free *envp with g_strfreev().
unsafe fn bridge_argv(t: &IpynbTab, cwd: *mut *mut c_char, envp: *mut *mut *mut c_char,
                      error: *mut *mut gl::GError) -> *mut *mut c_char {
    let t = std::ptr::from_ref(t).cast_mut();
    if !cwd.is_null() {
        *cwd = null_mut();
    }
    *envp = null_mut();
    let bridge = gio::g_resources_lookup_data(BRIDGE_RESOURCE.as_ptr(), gio::G_RESOURCE_LOOKUP_FLAGS_NONE, error);
    if bridge.is_null() {
        return null_mut();
    }
    let remote = remote_bridge_argv(&*t, bridge, cwd);
    if !remote.is_null() {
        gl::g_bytes_unref(bridge);
        return remote;
    }
    clear_string(&(*t).kernel_host);
    let chosen = chosen_python(&*t);
    let (python, env) = ipynb_python::local(crate::glib::cstr((*t).dir.get()), crate::glib::cstr(chosen));
    gl::g_free(chosen.cast());
    let Some(python) = python else {
        gl::g_set_error_literal(error, gl::g_spawn_error_quark(), gl::G_SPAWN_ERROR_NOENT,
                                tr_static("Running cells needs Python 3"));
        gl::g_bytes_unref(bridge);
        return null_mut();
    };
    if let Some(env) = env {
        *envp = crate::glib::strv(&env.iter().map(Vec::as_slice).collect::<Vec<_>>());
    }
    let argv = gl::g_malloc0(4 * std::mem::size_of::<*mut c_char>()) as *mut *mut c_char;
    *argv = crate::glib::strdup(&python);
    *argv.add(1) = gl::g_strdup(c"-c".as_ptr());
    let mut size = 0usize;
    let data = gl::g_bytes_get_data(bridge, &mut size);
    *argv.add(2) = gl::g_strndup(data.cast(), size);
    gl::g_bytes_unref(bridge);
    argv
}

/// A running (or starting) kernel; FALSE when it cannot start
unsafe fn ensure_kernel(t: &IpynbTab) -> bool {
    let t = std::ptr::from_ref(t).cast_mut();
    if kernel_on(&*t) {
        return true;
    }
    clear_kernel(&*t);
    // Its Python: told when it runs
    clear_string(&(*t).kernel_python);
    clear_string(&(*t).kernel_env);
    let mut error: *mut gl::GError = null_mut();
    let mut cwd: *mut c_char = null_mut();
    let mut envp: *mut *mut c_char = null_mut();
    set_kernel_error(&*t, None, None);
    let argv = bridge_argv(&*t, &mut cwd, &mut envp, &mut error);
    let mut message = None;
    if !argv.is_null() {
        (*t).kernel.set(Box::into_raw(Box::new(IpynbKernel::new(callbacks(&*t)))).cast());
        if cwd.is_null() {
            cwd = gl::g_strdup((*t).dir.get());
        }
        let args = crate::glib::strv_items(argv);
        let env = (!envp.is_null()).then(|| crate::glib::strv_items(envp));
        let env: Option<Vec<&[u8]>> = env.as_ref().map(|e| e.iter().map(Vec::as_slice).collect());
        let started = kernel(t).map(|k| {
            k.start(&args.iter().map(Vec::as_slice).collect::<Vec<_>>(), env.as_deref(),
                    crate::glib::cstr(ipynb_doc_kernel_name(doc(&*t))).unwrap_or_default(),
                    crate::glib::cstr(cwd).unwrap_or_default())
        });
        if let Some(Err(e)) = started {
            message = Some(c_of(e.message().as_bytes()));
            clear_kernel(&*t);
        }
        gl::g_strfreev(argv);
    }
    gl::g_strfreev(envp);
    gl::g_free(cwd.cast());
    if kernel(t).is_none() {
        let text = if let Some(m) = &message {
            m.to_string_lossy().into_owned()
        } else if !error.is_null() {
            CStr::from_ptr((*error).message).to_string_lossy().into_owned()
        } else {
            tr_s("No kernel")
        };
        set_kernel_error(&*t, Some(&text), None);
        if !error.is_null() {
            gl::g_error_free(error);
        }
    }
    update_kernel_label(&*t);
    kernel(t).is_some()
}

// --- Choosing the kernel ---

unsafe fn menu_clear(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    loop {
        let child = gtk::gtk_widget_get_first_child((*t).kernel_menu.get());
        if child.is_null() {
            break;
        }
        gtk::gtk_box_remove((*t).kernel_menu.get().cast(), child);
    }
}

unsafe fn menu_message(t: &IpynbTab, text: *const c_char) {
    let t = std::ptr::from_ref(t).cast_mut();
    menu_clear(&*t);
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_wrap(label.cast(), 1);
    gtk::gtk_label_set_max_width_chars(label.cast(), 40);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_add_css_class(label, c"dim-label".as_ptr());
    gtk::gtk_widget_set_margin_start(label, 6);
    gtk::gtk_widget_set_margin_end(label, 6);
    gtk::gtk_box_append((*t).kernel_menu.get().cast(), label);
}

unsafe extern "C" fn on_kernel_chosen(item: *mut gtk::GtkButton, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    let spec = &*(get_data(item.cast(), SPEC_KEY) as *const IpynbKernelSpec);
    gtk::gtk_menu_button_popdown((*t).kernel_button.get().cast());
    let on = kernel_on(&*t);
    if on && crate::glib::cstr(ipynb_doc_kernel_name(doc(&*t))) == Some(crate::glib::until_nul(&spec.name)) {
        return; // already that one
    }
    // The kernel running goes: its variables with it
    clear_kernel(&*t);
    forget_running(&*t);
    let kernelspec = c_of(&spec.to_json());
    let language_info = spec.language_info().map(|l| c_of(&l));
    if ipynb_doc_set_kernel_info(doc(&*t), kernelspec.as_ptr(), ptr_of(&language_info)) != 0 {
        ipynb_tab_mark_changed(&*t);
        ipynb_tab_update_info(&*t);
        ipynb_tab_rebuild_cells(&*t); // highlighted with its language
    }
    ensure_kernel(&*t);
}

// --- Choosing the Python ---

/// The kernel stops and starts again (if it ran) with another Python
unsafe fn python_changed(t: &IpynbTab, python: *const c_char) {
    let t = std::ptr::from_ref(t).cast_mut();
    let on = kernel_on(&*t);
    clear_kernel(&*t);
    forget_running(&*t);
    if on {
        ensure_kernel(&*t);
    }
    update_kernel_label(&*t);
    let text = if !python.is_null() && *python != 0 {
        g_strdup_printf(tr_static("Python: %s"), python)
    } else {
        gl::g_strdup(tr_static("Python: automatic"))
    };
    ipynb_tab_set_status(&*t, text, 0);
    gl::g_free(text.cast());
}

/// A problem with the Python typed (local notebooks only: no wait for the
/// network here), or NULL. Caller frees.
unsafe fn python_problem(t: &IpynbTab, python: *const c_char) -> *mut c_char {
    let t = std::ptr::from_ref(t).cast_mut();
    if !(*t).kernel_host.get().is_null() || *python == 0 {
        return null_mut();
    }
    let path = if gl::g_str_has_prefix(python, c"~/".as_ptr()) != 0 {
        gl::g_build_filename(gl::g_get_home_dir(), python.add(2), null::<c_char>())
    } else {
        gl::g_strdup(python)
    };
    let mut problem = null_mut();
    if gl::g_path_is_absolute(path) == 0 {
        problem = gl::g_strdup(tr_static("Type the full path of the Python program."));
    } else if gl::g_file_test(path, gl::G_FILE_TEST_IS_EXECUTABLE) == 0 || gl::g_file_test(path, gl::G_FILE_TEST_IS_DIR) != 0 {
        problem = g_strdup_printf(tr_static("%s is not a program."), python);
    }
    gl::g_free(path.cast());
    problem
}

/// The Pythons found (ipynb_python_found(), '~' for home): all of them for
/// no text, those going on from a path typed, else those holding the text
unsafe extern "C" fn add_found_pythons(text: *const c_char, is_path: c_int, out: *mut gl::GPtrArray, data: *mut c_void) {
    let found = data as *mut gl::GPtrArray;
    let needle = gl::g_utf8_casefold(text, -1);
    for i in 0..(*found).len as usize {
        let python = *(*found).pdata.add(i) as *const c_char;
        let show = if *text == 0 {
            true
        } else if is_path != 0 {
            gl::g_str_has_prefix(python, text) != 0 && libc::strcmp(python, text) != 0
        } else {
            let hay = gl::g_utf8_casefold(python, -1);
            let found = !libc::strstr(hay, needle).is_null();
            gl::g_free(hay.cast());
            found
        };
        if show {
            gl::g_ptr_array_add(out, gl::g_strdup(python).cast());
        }
    }
    gl::g_free(needle.cast());
}

unsafe extern "C" fn ptr_array_unref(data: *mut c_void) {
    gl::g_ptr_array_unref(data.cast());
}

/// Suggestions under the Python field of a local notebook: the folders and
/// programs of the path typed, the Pythons found
unsafe fn suggest_pythons(t: &IpynbTab, entry: *mut Widget) {
    let t = std::ptr::from_ref(t).cast_mut();
    let home = gl::g_get_home_dir();
    let pythons = ipynb_python::found(crate::glib::cstr((*t).dir.get()), crate::glib::cstr(home),
                                      crate::glib::cstr(gl::g_getenv(c"PATH".as_ptr())));
    let found = gl::g_ptr_array_new_with_free_func(Some(gl::g_free));
    for python in pythons {
        let shown = crate::core::folder_complete::tilde(&python, crate::glib::cstr(home));
        gl::g_ptr_array_add(found, crate::glib::strdup(&shown).cast());
    }
    gobject::g_object_set_data_full(entry.cast(), c"lookin-pythons-found".as_ptr(), found.cast(), Some(ptr_array_unref));
    path_suggest_attach(entry, PATH_SUGGEST_PROGRAMS);
    path_suggest_set_extra(entry, Some(add_found_pythons), found.cast());
}

/// Ask for the Python of the notebooks of the folder
unsafe fn choose_python(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    let file = choices_file();
    let current = chosen_in(file, (*t).dir.get());
    let folder = remote_path_display((*t).app.get(), (*t).dir.get());
    let mut text = gl::g_strdup(if !current.is_null() { current as *const c_char } else { c"".as_ptr() });
    let mut problem: *mut c_char = null_mut();
    loop {
        let dlg = app_dialog_new_empty(tr_static("Python Interpreter"), (*(*t).app.get()).window);
        app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
        app_dialog_add_button(dlg.cast(), tr_static("_Use"), APP_RESPONSE_OK);
        app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_OK);
        let bx = ipynb_dialog_body(dlg);
        let intro = g_strdup_printf(tr_static("The Python that runs the notebooks of %s and of its subfolders:"), folder);
        ipynb_dialog_label(bx, intro);
        gl::g_free(intro.cast());
        let entry = gtk::gtk_entry_new();
        gtk::gtk_editable_set_text(entry.cast(), text);
        gtk::gtk_entry_set_placeholder_text(entry.cast(), tr_static("Automatic"));
        gtk::gtk_entry_set_activates_default(entry.cast(), 1);
        gtk::gtk_widget_set_size_request(entry, 420, -1);
        gtk::gtk_box_append(bx.cast(), entry);
        if (*t).kernel_host.get().is_null() {
            suggest_pythons(&*t, entry); // local paths only
        }
        let hint = if !(*t).kernel_host.get().is_null() {
            g_strdup_printf(
                tr_static("A path on %s (~/ for the home folder there). Empty: the virtual environment of the project (.venv, venv or env), else python3."),
                (*t).kernel_host.get(),
            )
        } else {
            gl::g_strdup(tr_static("Empty: the virtual environment of the project (.venv, venv or env), else python3."))
        };
        gtk::gtk_widget_add_css_class(ipynb_dialog_label(bx, hint), c"dim-label".as_ptr());
        gl::g_free(hint.cast());
        if !problem.is_null() {
            gtk::gtk_widget_add_css_class(ipynb_dialog_label(bx, problem), c"error".as_ptr());
        }
        let response = app_dialog_run(dlg.cast(), entry);
        gl::g_free(text.cast());
        text = gl::g_strchomp(gl::g_strchug(gl::g_strdup(gtk::gtk_editable_get_text(entry.cast()))));
        app_dialog_destroy(dlg.cast());
        gl::g_free(std::mem::replace(&mut problem, null_mut()).cast());
        if response != APP_RESPONSE_OK || (*t).closed.get() != 0 {
            break;
        }
        if gl::g_strcmp0(text, if !current.is_null() { current as *const c_char } else { c"".as_ptr() }) == 0 {
            break; // unchanged
        }
        problem = python_problem(&*t, text);
        if !problem.is_null() {
            continue;
        }
        let saved = ipynb_python::choose(crate::glib::cstr(file).unwrap_or_default(),
                                         crate::glib::cstr((*t).dir.get()).unwrap_or_default(), crate::glib::cstr(text));
        if let Err(error) = saved {
            let message = crate::glib::cstring(error.as_ref().map_or("", |e| e.message()).as_bytes());
            problem = g_strdup_printf(tr_static("Not saved: %s"), message.as_ptr());
            continue;
        }
        python_changed(&*t, text);
        break;
    }
    gl::g_free(text.cast());
    gl::g_free(folder.cast());
    gl::g_free(current.cast());
    gl::g_free(file.cast());
}

unsafe extern "C" fn on_python_item(_item: *mut gtk::GtkButton, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    gtk::gtk_menu_button_popdown((*t).kernel_button.get().cast());
    choose_python(&*t);
}

/// A flat item of the kernel menu, its text on the left
unsafe fn menu_item(text: *const c_char) -> *mut Widget {
    let item = gtk::gtk_button_new_with_label(text);
    gtk::gtk_widget_add_css_class(item, c"flat".as_ptr());
    let label = gtk::gtk_button_get_child(item.cast());
    if is_a(label.cast(), gtk::gtk_label_get_type()) {
        gtk::gtk_label_set_xalign(label.cast(), 0.0);
    }
    item
}

/// The last entry of the kernel menu: the Python that runs the kernels
unsafe fn menu_add_python(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    gtk::gtk_box_append((*t).kernel_menu.get().cast(), gtk::gtk_separator_new(gtk::GTK_ORIENTATION_HORIZONTAL));
    let item = menu_item(tr_static("Python Interpreter…"));
    let python = chosen_python(&*t);
    gtk::gtk_widget_set_tooltip_text(item, if !python.is_null() { python as *const c_char } else { tr_static("Automatic") });
    gl::g_free(python.cast());
    connect(item.cast(), c"clicked", on_python_item as Clicked, t.cast());
    gtk::gtk_box_append((*t).kernel_menu.get().cast(), item);
}

/// The kernels listed (or why not) fill the menu
unsafe fn fill_kernel_menu(t: &IpynbTab, listed: Result<Vec<IpynbKernelSpec>, IpynbKernelListError>) {
    let t = std::ptr::from_ref(t).cast_mut();
    let specs = match listed {
        Ok(specs) => specs,
        Err((code, message)) => {
            let mut text = failure_text(&*t, &code, &message);
            // The whole error output: the menu has room for it
            let message = crate::glib::until_nul(&message);
            if crate::glib::until_nul(&code) == b"exited" && message.contains(&b'\n') {
                text = format!("{text}\n\n{}", String::from_utf8_lossy(message));
            }
            let text = c_of(text.as_bytes());
            menu_message(&*t, text.as_ptr());
            return;
        }
    };
    if specs.is_empty() {
        menu_message(&*t, tr_static("No kernel installed (e.g. pip install ipykernel)"));
        return;
    }
    menu_clear(&*t);
    let current = crate::glib::cstr(ipynb_doc_kernel_name(doc(&*t)));
    for spec in specs {
        let item = menu_item(c_of(&spec.display_name).as_ptr());
        if current == Some(crate::glib::until_nul(&spec.name)) {
            gtk::gtk_widget_add_css_class(item, c"menu-item-current".as_ptr());
        }
        gtk::gtk_widget_set_tooltip_text(item, c_of(&spec.name).as_ptr());
        // The item keeps its spec
        unsafe extern "C" fn spec_free(data: *mut c_void) {
            drop(Box::from_raw(data.cast::<IpynbKernelSpec>()));
        }
        gobject::g_object_set_data_full(item.cast(), SPEC_KEY.as_ptr(), Box::into_raw(Box::new(spec)).cast(), Some(spec_free));
        connect(item.cast(), c"clicked", on_kernel_chosen as Clicked, t.cast());
        gtk::gtk_box_append((*t).kernel_menu.get().cast(), item);
    }
}

unsafe fn on_kernels_listed(t: &IpynbTab, listed: Result<Vec<IpynbKernelSpec>, IpynbKernelListError>) {
    let t = std::ptr::from_ref(t).cast_mut();
    if !(*t).list_cancel.get().is_null() {
        gobject::g_object_unref((*t).list_cancel.get().cast());
        (*t).list_cancel.set(null_mut());
    }
    fill_kernel_menu(&*t, listed);
    menu_add_python(&*t);
}

/// The menu opens: list the kernels installed now
unsafe extern "C" fn on_kernel_menu_show(_popover: *mut Widget, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    if !(*t).list_cancel.get().is_null() {
        return; // listing
    }
    let mut error: *mut gl::GError = null_mut();
    let mut envp: *mut *mut c_char = null_mut();
    let argv = bridge_argv(&*t, null_mut(), &mut envp, &mut error);
    if argv.is_null() {
        menu_message(&*t, (*error).message);
        menu_add_python(&*t);
        gl::g_error_free(error);
        return;
    }
    menu_message(&*t, tr_static("Looking for kernels…"));
    (*t).list_cancel.set(gio::g_cancellable_new().cast());
    let cancel: gtk4::gio::Cancellable = from_glib_none((*t).list_cancel.get().cast::<gio::GCancellable>());
    let args = crate::glib::strv_items(argv);
    let env = (!envp.is_null()).then(|| crate::glib::strv_items(envp));
    let env: Option<Vec<&[u8]>> = env.as_ref().map(|e| e.iter().map(Vec::as_slice).collect());
    // SAFETY: t outlives the listing, cancelled when the tab closes (ipynb_run_stop())
    let done = Box::new(move |listed| unsafe { on_kernels_listed(&*t, listed) });
    ipynb_kernel_list(&args.iter().map(Vec::as_slice).collect::<Vec<_>>(), env.as_deref(), Some(&cancel), done);
    gl::g_strfreev(argv);
    gl::g_strfreev(envp);
}

// --- Running ---

/// Run the cell at index: a code cell in the kernel (started first if
/// needed); a Markdown cell is rendered
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_run_cell(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    if index >= ((*t).doc.borrow().n_cells() as c_uint) {
        return;
    }
    if (*t).doc.borrow().cell_type(index) == IPYNB_CELL_MARKDOWN {
        ipynb_tab_render_cell(&*t, index); // running a Markdown cell renders it
        return;
    }
    if (*t).doc.borrow().cell_type(index) != IPYNB_CELL_CODE {
        return;
    }
    let key = (*t).doc.borrow().cell_key(index);
    if (*t).running.contains(key) || !ensure_kernel(&*t) {
        return;
    }
    (*t).doc.borrow_mut().clear_outputs(index);
    (*t).timings.borrow_mut().remove(&key); // until it starts
    (*t).running.add(key);
    ipynb_tab_refresh_cell(&*t, index);
    ipynb_tab_mark_changed(&*t);
    let source = ipynb_doc_cell_source(doc(&*t), index);
    if let Some(k) = kernel(t) {
        k.execute(key, crate::glib::cstr(source).unwrap_or_default());
    }
    gl::g_free(source.cast());
}

/// Run the cells of index's range (ipynb_select_range())
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_run_range(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    let (first, last) = ipynb_select_range(&*t, index);
    let mut i = first;
    while i <= last {
        ipynb_run_cell(&*t, i);
        i += 1;
    }
}

/// Run the current cell (the selected run) and go to the next one (a new
/// code cell after the last)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_run_advance(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    let (first, last) = ipynb_select_range(&*t, (*t).current.get());
    let mut i = first;
    while i <= last {
        ipynb_run_cell(&*t, i);
        i += 1;
    }
    ipynb_select_clear(&*t);
    // The next cell shown: past a folded section
    let next = ipynb_fold_step(&*t, last, 1);
    if next == last {
        let n = (*t).doc.borrow().n_cells() as c_uint;
        ipynb_tab_insert_cell(&*t, n, IPYNB_CELL_CODE);
    } else {
        ipynb_tab_focus_cell(&*t, next);
    }
}

/// Run the cell at index and every cell after it, in order (folded ones too)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_run_from(t: &IpynbTab, index: c_uint) {
    let t = std::ptr::from_ref(t).cast_mut();
    let mut i = index;
    while i < ((*t).doc.borrow().n_cells() as c_uint) {
        ipynb_run_cell(&*t, i);
        i += 1;
    }
}

unsafe extern "C" fn on_run_all(_button: *mut gtk::GtkButton, data: *mut c_void) {
    ipynb_run_from(&*(data.cast()), 0);
}

unsafe extern "C" fn on_interrupt(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    if let Some(k) = kernel(t) {
        k.interrupt();
    }
}

unsafe extern "C" fn on_restart(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    if kernel(t).is_none() {
        return;
    }
    forget_running(&*t);
    if let Some(k) = kernel(t) {
        k.restart();
    }
    ipynb_tab_set_status(&*t, tr_static("Kernel restarted"), 0);
}

unsafe extern "C" fn on_input_activate(entry: *mut Widget, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    if let Some(k) = kernel(t) {
        k.input(crate::glib::cstr(gtk::gtk_editable_get_text(entry.cast())).unwrap_or_default());
    }
    gtk::gtk_widget_set_visible((*t).input_row.get(), 0);
    ipynb_tab_focus_cell(&*t, (*t).current.get());
}

unsafe fn run_button(t: &IpynbTab, icon: &CStr, text: *const c_char, tooltip: *const c_char, cb: Clicked) -> *mut Widget {
    let t = std::ptr::from_ref(t).cast_mut();
    let b = icon_button_new(icon.as_ptr(), tooltip);
    icon_button_set_content(b, icon.as_ptr(), text);
    connect(b.cast(), c"clicked", cb, t.cast());
    b
}

/// Add the run buttons to the tab's bar; returns the kernel button, placed
/// by the caller; also creates t->kernel_state, the state label of the
/// status bar
///
/// # Safety
/// `t` is a notebook tab, `bar` a GtkBox.
pub unsafe fn ipynb_run_bar(t: &IpynbTab, bar: *mut Widget) -> *mut Widget {
    let t = std::ptr::from_ref(t).cast_mut();
    gtk::gtk_box_append(
        bar.cast(),
        run_button(&*t, c"go-next", tr_static("Run All"), tr_static("Run Every Code Cell"), on_run_all),
    );
    (*t).interrupt_button.set(run_button(&*t, c"process-stop", null(), tr_static("Interrupt the Kernel"), on_interrupt));
    gtk::gtk_box_append(bar.cast(), (*t).interrupt_button.get());
    (*t).restart_button.set(run_button(&*t, c"view-refresh", null(), tr_static("Restart the Kernel (Outputs Kept)"), on_restart));
    gtk::gtk_box_append(bar.cast(), (*t).restart_button.get());
    let button = gtk::gtk_menu_button_new();
    (*t).kernel_button.set(button);
    gtk::gtk_menu_button_set_has_frame(button.cast(), 0);
    gtk::gtk_menu_button_set_always_show_arrow(button.cast(), 1);
    gtk::gtk_widget_set_tooltip_text(button, tr_static("Choose the Kernel"));
    gtk::gtk_widget_set_margin_start(button, 8);
    let popover = gtk::gtk_popover_new();
    gtk::gtk_popover_set_has_arrow(popover.cast(), 0);
    (*t).kernel_menu.set(gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 1));
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_max_content_height(scroll.cast(), 320);
    gtk::gtk_scrolled_window_set_propagate_natural_height(scroll.cast(), 1);
    gtk::gtk_scrolled_window_set_propagate_natural_width(scroll.cast(), 1);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), (*t).kernel_menu.get());
    gtk::gtk_popover_set_child(popover.cast(), scroll);
    type Show = unsafe extern "C" fn(*mut Widget, *mut c_void);
    connect(popover.cast(), c"show", on_kernel_menu_show as Show, t.cast());
    gtk::gtk_menu_button_set_popover(button.cast(), popover.cast());
    (*t).kernel_state.set(gtk::gtk_label_new(null()));
    gtk::gtk_label_set_ellipsize((*t).kernel_state.get().cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    gtk::gtk_label_set_max_width_chars((*t).kernel_state.get().cast(), 80);
    update_kernel_label(&*t);
    button
}

/// The row that asks for a line (input()), hidden
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_run_input_row_new(t: &IpynbTab) -> *mut Widget {
    let t = std::ptr::from_ref(t).cast_mut();
    (*t).input_row.set(gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8));
    gtk::gtk_widget_add_css_class((*t).input_row.get(), c"ipynb-input".as_ptr());
    (*t).input_prompt.set(gtk::gtk_label_new(null()));
    gtk::gtk_box_append((*t).input_row.get().cast(), (*t).input_prompt.get());
    type Activate = unsafe extern "C" fn(*mut Widget, *mut c_void);
    (*t).input_entry.set(gtk::gtk_entry_new());
    gtk::gtk_widget_set_hexpand((*t).input_entry.get(), 1);
    connect((*t).input_entry.get().cast(), c"activate", on_input_activate as Activate, t.cast());
    gtk::gtk_box_append((*t).input_row.get().cast(), (*t).input_entry.get());
    (*t).input_password.set(gtk::gtk_password_entry_new());
    gtk::gtk_widget_set_hexpand((*t).input_password.get(), 1);
    connect((*t).input_password.get().cast(), c"activate", on_input_activate as Activate, t.cast());
    gtk::gtk_box_append((*t).input_row.get().cast(), (*t).input_password.get());
    gtk::gtk_widget_set_visible((*t).input_row.get(), 0);
    (*t).input_row.get()
}

/// Stop the kernel (tab closed)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe fn ipynb_run_stop(t: &IpynbTab) {
    let t = std::ptr::from_ref(t).cast_mut();
    clear_kernel(&*t);
    if !(*t).list_cancel.get().is_null() {
        gio::g_cancellable_cancel((*t).list_cancel.get().cast()); // no callback after
        gobject::g_object_unref((*t).list_cancel.get().cast());
        (*t).list_cancel.set(null_mut());
    }
    (*t).refresh_source.remove();
    (*t).timing_source.remove();
    (*t).running.clear();
    (*t).stale.clear();
    (*t).timings.borrow_mut().clear();
}
