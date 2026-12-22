//! Running the cells of a Jupyter notebook tab (see ipynb_tab.rs and
//! ipynb_tab_private.rs)

use crate::core::app_types::app_static;
use crate::core::remote_path::remote_path_locate;
use crate::core::ssh_session::{ssh_session_argv, SshTarget};
use crate::gettext::tr_static_cstr;
use crate::jupyter::ipynb_complete::ipynb_complete_reply;
use crate::jupyter::ipynb_doc::*;
use crate::jupyter::ipynb_kernel::*;
use crate::jupyter::ipynb_python;
use crate::jupyter::ipynb_save::{dialog_body, dialog_label, path_display};
use crate::jupyter::ipynb_select::{ipynb_select_clear, ipynb_select_range};
use crate::jupyter::ipynb_tab_private::*;
use crate::theme::icons::{icon_button, icon_button_content};
use crate::widgets::dialog::{AppDialog, APP_RESPONSE_CANCEL, APP_RESPONSE_OK};
use crate::widgets::path_suggest::{self, PATH_SUGGEST_PROGRAMS};
use gtk4::glib;
use gtk4::prelude::*;
use std::ffi::{c_char, c_int, c_uint, CStr};
use std::rc::Rc;
use std::time::Duration;

const BRIDGE_RESOURCE: &str = "/org/lookin/jupyter/ipynb_bridge.py";
/// The time of a cell running: tenths of a second
const TIMING_TICK_MS: u64 = 100;

// IpynbKernelState
const KERNEL_OFF: c_int = 0;
const KERNEL_STARTING: c_int = 1;
const KERNEL_IDLE: c_int = 2;
const KERNEL_BUSY: c_int = 3;
const KERNEL_DEAD: c_int = 4;

/// The tab's kernel (set by ensure_kernel())
fn kernel(t: &IpynbTab) -> Option<Rc<IpynbKernel>> {
    t.kernel.borrow().clone()
}

/// The state of the tab's kernel (KERNEL_OFF without one)
fn kernel_state(t: &IpynbTab) -> c_int {
    kernel(t).map_or(KERNEL_OFF, |k| k.state())
}

/// A kernel that runs (or starts)
fn kernel_on(t: &IpynbTab) -> bool {
    kernel_state(t) != KERNEL_OFF
}

/// The kernel goes (stopped once nothing uses it)
fn clear_kernel(t: &IpynbTab) {
    let k = t.kernel.take();
    drop(k); // not borrowed any more
}

fn tr_text(msgid: &'static str) -> String {
    tr_static_cstr(msgid).to_string_lossy().into_owned()
}

/// A format taking strings (translated), filled
fn fmt(format: &CStr, args: &[&str]) -> String {
    let args: Vec<&[u8]> = args.iter().map(|a| a.as_bytes()).collect();
    String::from_utf8_lossy(&crate::glib::printf_strs(format, &args)).into_owned()
}

fn lossy(s: &[u8]) -> String {
    String::from_utf8_lossy(s).into_owned()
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
/// and the text shown in its head (None for IPYNB_RUN_NONE)
pub fn ipynb_run_state(t: &IpynbTab, index: c_uint) -> (IpynbRunState, Option<String>) {
    let key = t.doc.borrow().cell_key(index);
    let Some(timing) = timing_of(t, key) else {
        if !t.running.contains(key) {
            return (IPYNB_RUN_NONE, None);
        }
        return (IPYNB_RUN_WAITING, Some(tr_text("waiting")));
    };
    let took = crate::core::run_time::format(if timing.took >= 0 {
        timing.took
    } else {
        glib::monotonic_time() - timing.start
    });
    let state = if timing.took < 0 {
        IPYNB_RUN_RUNNING
    } else if timing.failed {
        IPYNB_RUN_ERROR
    } else {
        IPYNB_RUN_OK
    };
    let mark = if state == IPYNB_RUN_RUNNING {
        "●"
    } else if state == IPYNB_RUN_OK {
        "✓"
    } else {
        "✗"
    };
    (state, Some(format!("{mark} {took}")))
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
    let text = match state {
        KERNEL_STARTING => tr_text("Kernel starting…"),
        KERNEL_IDLE => tr_text("Kernel idle"),
        KERNEL_BUSY => tr_text("Kernel busy"),
        KERNEL_DEAD => tr_text("Kernel died"),
        _ if has_kernel => tr_text("Kernel not started"),
        _ => tr_text("No kernel"),
    };
    let on = state != KERNEL_OFF;
    let where_ = match t.kernel_host.string() {
        Some(host) if on => fmt(tr_static_cstr("%1$s on %2$s"), &[&text, &host]),
        _ => text,
    };
    // The Python that runs it: its environment, else its path
    let python = t.kernel_python.string().filter(|_| on).unwrap_or_default();
    let which = t.kernel_env.string().filter(|e| on && !e.is_empty()).unwrap_or_else(|| python.clone());
    if !which.is_empty() {
        // TRANSLATORS: the kernel state and its Python, e.g. "Kernel idle (project/.venv)"
        label.set_text(&fmt(tr_static_cstr("%1$s (%2$s)"), &[&where_, &which]));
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
    let changed = t.doc.borrow_mut().set_kernel_info(kernelspec, language_info);
    if changed {
        ipynb_tab_mark_changed(t);
        ipynb_tab_update_info(t);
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
        (Some(venv), Some(host)) => fmt(tr_static_cstr("Running cells needs Jupyter in the virtual environment %1$s on %2$s: pip install ipykernel"),
            &[venv, &host],
        ),
        (Some(venv), None) => {
            fmt(tr_static_cstr("Running cells needs Jupyter in the virtual environment %s: pip install ipykernel"), &[venv])
        }
        (None, Some(host)) => fmt(tr_static_cstr("Running cells needs Jupyter on %s: pip install jupyter_client ipykernel"), &[&host]),
        (None, None) => tr_text("Running cells needs Jupyter: pip install jupyter_client ipykernel"),
    }
}

/// What a failure of the bridge (ipynb_kernel.rs) means
fn failure_text(t: &IpynbTab, code: &[u8], message: &[u8]) -> String {
    let message = String::from_utf8_lossy(crate::glib::until_nul(message)).into_owned();
    match crate::glib::until_nul(code) {
        b"no-jupyter" => no_jupyter_text(t, None),
        b"no-jupyter-venv" => no_jupyter_text(t, Some(&message)),
        b"no-python" => match t.kernel_host.string() {
            Some(host) => fmt(tr_static_cstr("Running cells needs Python 3 on %s"), &[&host]),
            None => tr_text("Running cells needs Python 3"),
        },
        b"no-kernel" => fmt(tr_static_cstr("Kernel not installed: %s"), &[&message]),
        // message: what the bridge (Python, ssh) wrote last on its error output
        // (a traceback ends with the error)
        b"exited" if !message.is_empty() => {
            fmt(tr_static_cstr("The kernel stopped: %s"), &[message.rsplit('\n').next().unwrap_or_default()])
        }
        b"exited" => tr_text("The kernel stopped (no error message)"),
        _ => fmt(tr_static_cstr("Kernel error: %s"), &[&message]),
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
    let added = t.doc.borrow_mut().append_output(index as c_uint, crate::glib::until_nul(json)).is_ok();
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
        label.set_text(&if prompt.is_empty() { tr_text("Input:") } else { prompt });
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

/// The file of the Pythons chosen for folders (ipynb_python.rs)
fn choices_file() -> Vec<u8> {
    crate::glib::path_bytes(&crate::core::app_paths::app_config_path().join("jupyter.ini")).into_owned()
}

/// The Python chosen for the notebook's folder, if any
fn chosen_python(t: &IpynbTab) -> Option<Vec<u8>> {
    chosen_in(&choices_file(), t.dir.bytes().as_deref())
}

/// ipynb_python::chosen() in file for dir (None: none)
fn chosen_in(file: &[u8], dir: Option<&[u8]>) -> Option<Vec<u8>> {
    ipynb_python::chosen(file, dir?)
}

/// Where the folder dir is when it is under the mount of a connected
/// machine: the ssh command reaching it (through its master connection:
/// pipes only, no tty), the folder there and the machine's name
fn locate_remote(t: &IpynbTab, dir: &[u8]) -> Option<(Vec<Vec<u8>>, Vec<u8>, Vec<u8>)> {
    let dir = crate::glib::cstring(dir);
    // SAFETY: the application (step 6: still raw), a C string; the target
    // filled with strings of the application, the outputs and the argv
    // taken (freed here)
    unsafe {
        let mut target = std::mem::MaybeUninit::<SshTarget>::zeroed();
        let mut remote: *mut c_char = std::ptr::null_mut();
        let mut machine: *mut c_char = std::ptr::null_mut();
        if remote_path_locate(app_static(t.app().as_raw()), dir.as_ptr(), target.as_mut_ptr(), &mut remote, &mut machine) == 0 {
            return None;
        }
        let args = ssh_session_argv(target.as_ptr(), 0) as *mut glib::ffi::GPtrArray;
        glib::ffi::g_ptr_array_add(args, std::ptr::null_mut());
        let argv = glib::ffi::g_ptr_array_free(args, 0).cast::<*mut c_char>();
        let items = crate::glib::strv_items(argv);
        glib::ffi::g_strfreev(argv);
        let remote = crate::glib::take(remote).unwrap_or_default();
        let machine = crate::glib::take(machine).unwrap_or_default();
        Some((items, remote, machine))
    }
}

/// The bridge on the machine of a notebook in a mounted remote folder: ssh
/// running it there with the Python of the notebook's virtual environment
/// or python3 (ipynb_python::remote_command()), with the notebook's folder
/// on the machine; t->kernel_host set to its name. None for a local
/// notebook.
fn remote_bridge_argv(t: &IpynbTab, script: &[u8]) -> Option<(Vec<Vec<u8>>, Vec<u8>)> {
    let (mut args, remote, machine) = locate_remote(t, &t.dir.bytes()?)?;
    let chosen = chosen_python(t);
    args.push(ipynb_python::remote_command(crate::glib::until_nul(script), &remote, chosen.as_deref()));
    t.kernel_host.put_bytes(Some(&machine));
    Some((args, remote))
}

/// How the bridge starts: its argv, its folder (None: the notebook's) and
/// its environment (None: the program's)
struct Bridge {
    argv: Vec<Vec<u8>>,
    cwd: Option<Vec<u8>>,
    env: Option<Vec<Vec<u8>>>,
}

/// python -c <the bridge script> here (the Python of the notebook's virtual
/// environment, with its environment, else python3), or ssh running it on
/// the remote machine of the notebook (in its folder there); Err: why not
fn bridge_argv(t: &IpynbTab) -> Result<Bridge, String> {
    let bridge = gtk4::gio::resources_lookup_data(BRIDGE_RESOURCE, gtk4::gio::ResourceLookupFlags::NONE)
        .map_err(|e| e.message().to_string())?;
    if let Some((argv, cwd)) = remote_bridge_argv(t, &bridge) {
        return Ok(Bridge { argv, cwd: Some(cwd), env: None });
    }
    t.kernel_host.put(None);
    let chosen = chosen_python(t);
    let (python, env) = ipynb_python::local(t.dir.bytes().as_deref(), chosen.as_deref());
    let Some(python) = python else {
        return Err(tr_text("Running cells needs Python 3"));
    };
    let script = crate::glib::until_nul(&bridge).to_vec();
    Ok(Bridge { argv: vec![python, b"-c".to_vec(), script], cwd: None, env })
}

fn slices(v: &[Vec<u8>]) -> Vec<&[u8]> {
    v.iter().map(Vec::as_slice).collect()
}

/// A running (or starting) kernel; false when it cannot start
fn ensure_kernel(t: &IpynbTab) -> bool {
    if kernel_on(t) {
        return true;
    }
    clear_kernel(t);
    // Its Python: told when it runs
    t.kernel_python.put(None);
    t.kernel_env.put(None);
    set_kernel_error(t, None, None);
    let mut error = None;
    match bridge_argv(t) {
        Ok(bridge) => {
            let k = Rc::new(IpynbKernel::new(callbacks(t)));
            t.kernel.replace(Some(k.clone()));
            let cwd = bridge.cwd.or_else(|| t.dir.bytes()).unwrap_or_default();
            let name = t.doc.borrow().kernel_name().map(<[u8]>::to_vec).unwrap_or_default();
            let env = bridge.env.as_deref().map(slices);
            if let Err(e) = k.start(&slices(&bridge.argv), env.as_deref(), &name, &cwd) {
                error = Some(e.message().to_string());
                clear_kernel(t);
            }
        }
        Err(e) => error = Some(e),
    }
    if kernel(t).is_none() {
        let text = error.unwrap_or_else(|| tr_text("No kernel"));
        set_kernel_error(t, Some(&text), None);
    }
    update_kernel_label(t);
    kernel(t).is_some()
}

// --- Choosing the kernel ---

fn menu_clear(t: &IpynbTab) {
    let Some(menu) = t.kernel_menu.opt() else { return };
    while let Some(child) = menu.first_child() {
        menu.remove(&child);
    }
}

fn menu_message(t: &IpynbTab, text: &str) {
    menu_clear(t);
    let Some(menu) = t.kernel_menu.opt() else { return };
    let label = gtk4::Label::new(Some(text));
    label.set_wrap(true);
    label.set_max_width_chars(40);
    label.set_xalign(0.0);
    label.add_css_class("dim-label");
    label.set_margin_start(6);
    label.set_margin_end(6);
    menu.append(&label);
}

fn popdown_menu(t: &IpynbTab) {
    if let Some(button) = t.kernel_button.opt() {
        button.popdown();
    }
}

fn on_kernel_chosen(t: &IpynbTab, spec: &IpynbKernelSpec) {
    popdown_menu(t);
    let on = kernel_on(t);
    let same = t.doc.borrow().kernel_name() == Some(crate::glib::until_nul(&spec.name));
    if on && same {
        return; // already that one
    }
    // The kernel running goes: its variables with it
    clear_kernel(t);
    forget_running(t);
    let kernelspec = spec.to_json();
    let language_info = spec.language_info();
    let changed = t.doc.borrow_mut().set_kernel_info(Some(&kernelspec), language_info.as_deref());
    if changed {
        ipynb_tab_mark_changed(t);
        ipynb_tab_update_info(t);
        ipynb_tab_rebuild_cells(t); // highlighted with its language
    }
    ensure_kernel(t);
}

// --- Choosing the Python ---

/// The kernel stops and starts again (if it ran) with another Python
fn python_changed(t: &IpynbTab, python: &str) {
    let on = kernel_on(t);
    clear_kernel(t);
    forget_running(t);
    if on {
        ensure_kernel(t);
    }
    update_kernel_label(t);
    let text = if !python.is_empty() {
        fmt(tr_static_cstr("Python: %s"), &[python])
    } else {
        tr_text("Python: automatic")
    };
    t.set_status(&text, false);
}

/// A problem with the Python typed (local notebooks only: no wait for the
/// network here), if any
fn python_problem(t: &IpynbTab, python: &str) -> Option<String> {
    if !t.kernel_host.is_none() || python.is_empty() {
        return None;
    }
    let path = match python.strip_prefix("~/") {
        Some(rest) => glib::home_dir().join(rest),
        None => std::path::PathBuf::from(python),
    };
    if !path.is_absolute() {
        Some(tr_text("Type the full path of the Python program."))
    } else if !ipynb_python::file_test(&crate::glib::path_bytes(&path), glib::ffi::G_FILE_TEST_IS_EXECUTABLE as c_int)
        || ipynb_python::file_test(&crate::glib::path_bytes(&path), glib::ffi::G_FILE_TEST_IS_DIR as c_int)
    {
        Some(fmt(tr_static_cstr("%s is not a program."), &[python]))
    } else {
        None
    }
}

/// The Pythons found (ipynb_python::found(), '~' for home): all of them for
/// no text, those going on from a path typed, else those holding the text
fn found_pythons(found: &[Vec<u8>], text: &[u8], is_path: bool) -> Vec<Vec<u8>> {
    let needle = glib::casefold(&String::from_utf8_lossy(text));
    found
        .iter()
        .filter(|python| {
            if text.is_empty() {
                true
            } else if is_path {
                python.starts_with(text) && python.as_slice() != text
            } else {
                glib::casefold(&String::from_utf8_lossy(python)).contains(needle.as_str())
            }
        })
        .cloned()
        .collect()
}

/// Suggestions under the Python field of a local notebook: the folders and
/// programs of the path typed, the Pythons found
fn suggest_pythons(t: &IpynbTab, entry: &gtk4::Entry) {
    let home = crate::glib::path_bytes(&glib::home_dir()).into_owned();
    let path = std::env::var_os("PATH").map(|p| crate::glib::path_bytes(std::path::Path::new(&p)).into_owned());
    let found: Vec<Vec<u8>> = ipynb_python::found(t.dir.bytes().as_deref(), Some(&home), path.as_deref())
        .iter()
        .map(|python| crate::core::folder_complete::tilde(python, Some(&home)))
        .collect();
    path_suggest::attach(entry, PATH_SUGGEST_PROGRAMS);
    path_suggest::set_extra(entry, Some(Rc::new(move |text: &[u8], is_path: bool| found_pythons(&found, text, is_path))));
}

/// Ask for the Python of the notebooks of the folder
fn choose_python(t: &IpynbTab) {
    let file = choices_file();
    let current = chosen_in(&file, t.dir.bytes().as_deref()).map(|c| lossy(&c)).unwrap_or_default();
    let folder = path_display(app_static(t.app().as_raw()), &t.dir.string().unwrap_or_default());
    let mut text = current.clone();
    let mut problem: Option<String> = None;
    loop {
        let dlg = AppDialog::new(Some(&tr_text("Python Interpreter")), t.window().as_ref());
        dlg.add_button(&tr_text("_Cancel"), APP_RESPONSE_CANCEL);
        dlg.add_button(&tr_text("_Use"), APP_RESPONSE_OK);
        dlg.set_default_response(APP_RESPONSE_OK);
        let bx = dialog_body(&dlg);
        dialog_label(&bx, &fmt(tr_static_cstr("The Python that runs the notebooks of %s and of its subfolders:"), &[&folder]));
        let entry = gtk4::Entry::new();
        entry.set_text(&text);
        entry.set_placeholder_text(Some(&tr_text("Automatic")));
        entry.set_activates_default(true);
        entry.set_size_request(420, -1);
        bx.append(&entry);
        let host = t.kernel_host.string();
        if host.is_none() {
            suggest_pythons(t, &entry); // local paths only
        }
        let hint = match &host {
            Some(host) => fmt(
                tr_static_cstr("A path on %s (~/ for the home folder there). Empty: the virtual environment of the project (.venv, venv or env), else python3."),
                &[host],
            ),
            None => tr_text("Empty: the virtual environment of the project (.venv, venv or env), else python3."),
        };
        dialog_label(&bx, &hint).add_css_class("dim-label");
        if let Some(p) = problem.take() {
            dialog_label(&bx, &p).add_css_class("error");
        }
        let response = dlg.run(Some(&entry));
        // As g_strstrip()
        text = entry.text().trim_matches(|c: char| c.is_ascii_whitespace()).to_string();
        dlg.destroy();
        if response != APP_RESPONSE_OK || t.closed.get() != 0 {
            break;
        }
        if text == current {
            break; // unchanged
        }
        problem = python_problem(t, &text);
        if problem.is_some() {
            continue;
        }
        let dir = t.dir.bytes().unwrap_or_default();
        if let Err(error) = ipynb_python::choose(&file, &dir, Some(text.as_bytes())) {
            let message = error.as_ref().map_or(String::new(), |e| e.message().to_string());
            problem = Some(fmt(tr_static_cstr("Not saved: %s"), &[&message]));
            continue;
        }
        python_changed(t, &text);
        break;
    }
}

/// A flat item of the kernel menu, its text on the left
fn menu_item(text: &str) -> gtk4::Button {
    let item = gtk4::Button::with_label(text);
    item.add_css_class("flat");
    if let Some(label) = item.child().and_downcast::<gtk4::Label>() {
        label.set_xalign(0.0);
    }
    item
}

/// The last entry of the kernel menu: the Python that runs the kernels
fn menu_add_python(t: &IpynbTab) {
    let Some(menu) = t.kernel_menu.opt() else { return };
    menu.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    let item = menu_item(&tr_text("Python Interpreter…"));
    let python = chosen_python(t).map_or_else(|| tr_text("Automatic"), |p| lossy(&p));
    item.set_tooltip_text(Some(&python));
    let weak = t.weak();
    item.connect_clicked(move |_| {
        let Some(t) = weak.upgrade() else { return };
        popdown_menu(&t);
        choose_python(&t);
    });
    menu.append(&item);
}

/// The kernels listed (or why not) fill the menu
fn fill_kernel_menu(t: &IpynbTab, listed: Result<Vec<IpynbKernelSpec>, IpynbKernelListError>) {
    let specs = match listed {
        Ok(specs) => specs,
        Err((code, message)) => {
            let mut text = failure_text(t, &code, &message);
            // The whole error output: the menu has room for it
            let message = crate::glib::until_nul(&message);
            if crate::glib::until_nul(&code) == b"exited" && message.contains(&b'\n') {
                text = format!("{text}\n\n{}", String::from_utf8_lossy(message));
            }
            menu_message(t, &text);
            return;
        }
    };
    if specs.is_empty() {
        menu_message(t, &tr_text("No kernel installed (e.g. pip install ipykernel)"));
        return;
    }
    menu_clear(t);
    let Some(menu) = t.kernel_menu.opt() else { return };
    let current = t.doc.borrow().kernel_name().map(<[u8]>::to_vec);
    for spec in specs {
        let item = menu_item(&lossy(crate::glib::until_nul(&spec.display_name)));
        if current.as_deref() == Some(crate::glib::until_nul(&spec.name)) {
            item.add_css_class("menu-item-current");
        }
        item.set_tooltip_text(Some(&lossy(crate::glib::until_nul(&spec.name))));
        // The item keeps its spec
        let weak = t.weak();
        item.connect_clicked(move |_| {
            if let Some(t) = weak.upgrade() {
                on_kernel_chosen(&t, &spec);
            }
        });
        menu.append(&item);
    }
}

fn on_kernels_listed(t: &IpynbTab, listed: Result<Vec<IpynbKernelSpec>, IpynbKernelListError>) {
    t.list_cancel.take();
    fill_kernel_menu(t, listed);
    menu_add_python(t);
}

/// The menu opens: list the kernels installed now
fn on_kernel_menu_show(t: &IpynbTab) {
    if t.list_cancel.borrow().is_some() {
        return; // listing
    }
    let bridge = match bridge_argv(t) {
        Ok(bridge) => bridge,
        Err(message) => {
            menu_message(t, &message);
            menu_add_python(t);
            return;
        }
    };
    menu_message(t, &tr_text("Looking for kernels…"));
    let cancel = gtk4::gio::Cancellable::new();
    t.list_cancel.replace(Some(cancel.clone()));
    let env = bridge.env.as_deref().map(slices);
    // Cancelled when the tab closes (ipynb_run_stop()): no call after
    let weak = t.weak();
    let done = Box::new(move |listed| {
        if let Some(t) = weak.upgrade() {
            on_kernels_listed(&t, listed);
        }
    });
    ipynb_kernel_list(&slices(&bridge.argv), env.as_deref(), Some(&cancel), done);
}

// --- Running ---

/// Run the cell at index: a code cell in the kernel (started first if
/// needed); a Markdown cell is rendered
pub fn ipynb_run_cell(t: &IpynbTab, index: c_uint) {
    if index >= t.doc.borrow().n_cells() as c_uint {
        return;
    }
    let kind = t.doc.borrow().cell_type(index);
    if kind == IPYNB_CELL_MARKDOWN {
        ipynb_tab_render_cell(t, index); // running a Markdown cell renders it
        return;
    }
    if kind != IPYNB_CELL_CODE {
        return;
    }
    let key = t.doc.borrow().cell_key(index);
    if t.running.contains(key) || !ensure_kernel(t) {
        return;
    }
    t.doc.borrow_mut().clear_outputs(index);
    t.timings.borrow_mut().remove(&key); // until it starts
    t.running.add(key);
    ipynb_tab_refresh_cell(t, index);
    ipynb_tab_mark_changed(t);
    let source = t.doc.borrow().source(index);
    if let Some(k) = kernel(t) {
        k.execute(key, crate::glib::until_nul(&source));
    }
}

/// Run the cells of index's range (ipynb_select_range())
pub fn ipynb_run_range(t: &IpynbTab, index: c_uint) {
    let (first, last) = ipynb_select_range(t, index);
    let mut i = first;
    while i <= last {
        ipynb_run_cell(t, i);
        i += 1;
    }
}

/// Run the current cell (the selected run) and go to the next one (a new
/// code cell after the last)
pub fn ipynb_run_advance(t: &IpynbTab) {
    let (first, last) = ipynb_select_range(t, t.current.get());
    let mut i = first;
    while i <= last {
        ipynb_run_cell(t, i);
        i += 1;
    }
    ipynb_select_clear(t);
    // The next cell shown: past a folded section
    let next = ipynb_fold_step(t, last, 1);
    if next == last {
        let n = t.doc.borrow().n_cells() as c_uint;
        ipynb_tab_insert_cell(t, n, IPYNB_CELL_CODE);
    } else {
        ipynb_tab_focus_cell(t, next);
    }
}

/// Run the cell at index and every cell after it, in order (folded ones too)
pub fn ipynb_run_from(t: &IpynbTab, index: c_uint) {
    let mut i = index;
    while i < t.doc.borrow().n_cells() as c_uint {
        ipynb_run_cell(t, i);
        i += 1;
    }
}

fn on_interrupt(t: &IpynbTab) {
    if let Some(k) = kernel(t) {
        k.interrupt();
    }
}

fn on_restart(t: &IpynbTab) {
    if kernel(t).is_none() {
        return;
    }
    forget_running(t);
    if let Some(k) = kernel(t) {
        k.restart();
    }
    t.set_status(&tr_text("Kernel restarted"), false);
}

fn on_input_activate(t: &IpynbTab, text: &str) {
    if let Some(k) = kernel(t) {
        k.input(text.as_bytes());
    }
    if let Some(row) = t.input_row.opt() {
        row.set_visible(false);
    }
    ipynb_tab_focus_cell(t, t.current.get());
}

fn run_button(t: &IpynbTab, icon: &CStr, text: Option<&CStr>, tooltip: &CStr, cb: fn(&IpynbTab)) -> gtk4::Button {
    let b = icon_button(icon, Some(tooltip));
    icon_button_content(&b, icon, text);
    let weak = t.weak();
    b.connect_clicked(move |_| {
        if let Some(t) = weak.upgrade() {
            cb(&t);
        }
    });
    b
}

/// Add the run buttons to the tab's bar; returns the kernel button, placed
/// by the caller; also creates t->kernel_state, the state label of the
/// status bar
pub fn ipynb_run_bar(t: &IpynbTab, bar: &gtk4::Box) -> gtk4::MenuButton {
    bar.append(&run_button(t, c"go-next", Some(tr_static_cstr("Run All")), tr_static_cstr("Run Every Code Cell"),
                           |t| ipynb_run_from(t, 0)));
    let interrupt = run_button(t, c"process-stop", None, tr_static_cstr("Interrupt the Kernel"), on_interrupt);
    t.interrupt_button.put(&interrupt);
    bar.append(&interrupt);
    let restart = run_button(t, c"view-refresh", None, tr_static_cstr("Restart the Kernel (Outputs Kept)"), on_restart);
    t.restart_button.put(&restart);
    bar.append(&restart);
    let button = gtk4::MenuButton::new();
    t.kernel_button.put(&button);
    button.set_has_frame(false);
    button.set_always_show_arrow(true);
    button.set_tooltip_text(Some(&tr_text("Choose the Kernel")));
    button.set_margin_start(8);
    let popover = gtk4::Popover::new();
    popover.set_has_arrow(false);
    let menu = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
    t.kernel_menu.put(&menu);
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_max_content_height(320);
    scroll.set_propagate_natural_height(true);
    scroll.set_propagate_natural_width(true);
    scroll.set_child(Some(&menu));
    popover.set_child(Some(&scroll));
    let weak = t.weak();
    popover.connect_show(move |_| {
        if let Some(t) = weak.upgrade() {
            on_kernel_menu_show(&t);
        }
    });
    button.set_popover(Some(&popover));
    let state = gtk4::Label::new(None);
    state.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    state.set_max_width_chars(80);
    t.kernel_state.put(&state);
    update_kernel_label(t);
    button
}

/// The row that asks for a line (input()), hidden
pub fn ipynb_run_input_row_new(t: &IpynbTab) -> gtk4::Box {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    row.add_css_class("ipynb-input");
    t.input_row.put(&row);
    let prompt = gtk4::Label::new(None);
    row.append(&prompt);
    t.input_prompt.put(&prompt);
    let entry = gtk4::Entry::new();
    entry.set_hexpand(true);
    let weak = t.weak();
    entry.connect_activate(move |e| {
        if let Some(t) = weak.upgrade() {
            on_input_activate(&t, &e.text());
        }
    });
    row.append(&entry);
    t.input_entry.put(&entry);
    let password = gtk4::PasswordEntry::new();
    password.set_hexpand(true);
    let weak = t.weak();
    password.connect_activate(move |e| {
        if let Some(t) = weak.upgrade() {
            on_input_activate(&t, &e.text());
        }
    });
    row.append(&password);
    t.input_password.put(&password);
    row.set_visible(false);
    row
}

/// Stop the kernel (tab closed)
pub fn ipynb_run_stop(t: &IpynbTab) {
    clear_kernel(t);
    let cancel = t.list_cancel.take();
    if let Some(cancel) = cancel {
        cancel.cancel(); // no callback after
    }
    t.refresh_source.remove();
    t.timing_source.remove();
    t.running.clear();
    t.stale.clear();
    t.timings.borrow_mut().clear();
}
