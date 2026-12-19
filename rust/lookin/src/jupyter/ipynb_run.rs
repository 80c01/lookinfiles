//! Running the cells of a Jupyter notebook tab (see ipynb_tab.rs and
//! ipynb_tab_private.rs)
//!
//! Written on the C API of GTK, as the C was.

use crate::core::remote_path::{remote_path_display, remote_path_locate};
use crate::core::ssh_session::{ssh_session_argv, SshTarget};
use crate::gettext::tr_static;
use crate::glib::{g_strdup_printf, Gboolean};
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
const TIMING_TICK_MS: c_uint = 100;

// IpynbKernelState
const KERNEL_OFF: c_int = 0;
const KERNEL_STARTING: c_int = 1;
const KERNEL_IDLE: c_int = 2;
const KERNEL_BUSY: c_int = 3;
const KERNEL_DEAD: c_int = 4;

// AppResponse (dialog.h)
use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK};
use crate::widgets::path_suggest::PATH_SUGGEST_PROGRAMS;

/// The last run of a cell (t->timings)
#[repr(C)]
struct IpynbTiming {
    start: i64,        // monotonic, microseconds
    took: i64,         // microseconds, or -1 while it runs
    failed: Gboolean,  // ended with an error (or the kernel stopped)
}

unsafe fn doc(t: *mut IpynbTab) -> *mut IpynbDoc {
    (*t).doc.get().cast()
}

/// The tab's kernel (a Box of ensure_kernel())
unsafe fn kernel<'a>(t: *mut IpynbTab) -> Option<&'a IpynbKernel> {
    (*t).kernel.get().cast::<IpynbKernel>().as_ref()
}

/// A kernel that runs (or starts)
unsafe fn kernel_on(t: *mut IpynbTab) -> bool {
    kernel(t).is_some_and(|k| k.state() != KERNEL_OFF)
}

fn key_ptr(key: c_uint) -> *const c_void {
    key as usize as *const c_void
}

/// g_strcmp0(s, literal) == 0
unsafe fn is(s: *const c_char, literal: &CStr) -> bool {
    !s.is_null() && CStr::from_ptr(s) == literal
}

/// g_clear_pointer(&t->kernel, ipynb_kernel_free)
unsafe fn clear_kernel(t: *mut IpynbTab) {
    let k = (*t).kernel.get().cast::<IpynbKernel>();
    (*t).kernel.set(null_mut());
    if !k.is_null() {
        drop(Box::from_raw(k));
    }
}

unsafe fn clear_string(s: &std::cell::Cell<*mut c_char>) {
    gl::g_free(s.replace(null_mut()).cast());
}

// --- Run times ---

unsafe fn timing_of(t: *mut IpynbTab, key: c_uint) -> *mut IpynbTiming {
    if (*t).timings.get().is_null() {
        (*t).timings.set(gl::g_hash_table_new_full(None, None, None, Some(gl::g_free)));
    }
    gl::g_hash_table_lookup((*t).timings.get(), key_ptr(key)).cast()
}

unsafe extern "C" fn on_timing_tick(data: *mut c_void) -> Gboolean {
    let t = data as *mut IpynbTab;
    let mut any = false;
    let mut it = MaybeUninit::<gl::GHashTableIter>::zeroed();
    gl::g_hash_table_iter_init(it.as_mut_ptr(), (*t).timings.get());
    let mut key: *mut c_void = null_mut();
    let mut value: *mut c_void = null_mut();
    while gl::g_hash_table_iter_next(it.as_mut_ptr(), &mut key, &mut value) != 0 {
        if (*(value as *mut IpynbTiming)).took >= 0 {
            continue;
        }
        let index = ipynb_doc_find_cell(doc(t), key as usize as c_uint);
        if index >= 0 {
            ipynb_tab_refresh_time(t, index as c_uint);
        }
        any = true;
    }
    if !any {
        (*t).timing_source.set(0);
    }
    any as Gboolean
}

/// The kernel starts running the cell with key (not when it is queued)
unsafe fn timing_start(t: *mut IpynbTab, key: c_uint) {
    let mut timing = timing_of(t, key);
    if timing.is_null() {
        timing = gl::g_malloc0(std::mem::size_of::<IpynbTiming>()).cast();
        gl::g_hash_table_insert((*t).timings.get(), key_ptr(key) as *mut c_void, timing.cast());
    }
    (*timing).start = gl::g_get_monotonic_time();
    (*timing).took = -1;
    (*timing).failed = 0;
    if (*t).timing_source.get() == 0 {
        (*t).timing_source.set(gl::g_timeout_add(TIMING_TICK_MS, Some(on_timing_tick), t.cast()));
    }
}

/// The cell with key ended, with status "ok", "error" or "aborted" (skipped
/// after an error: shown as not run), or NULL when the kernel stopped (an
/// error): keeps the time it took
unsafe fn timing_stop(t: *mut IpynbTab, key: c_uint, status: *const c_char) {
    let timing = timing_of(t, key);
    if timing.is_null() || (*timing).took >= 0 {
        return;
    }
    if is(status, c"aborted") {
        gl::g_hash_table_remove((*t).timings.get(), key_ptr(key));
        return;
    }
    (*timing).took = gl::g_get_monotonic_time() - (*timing).start;
    (*timing).failed = (!is(status, c"ok")) as Gboolean;
}

/// Where the code cell at index is in its last run since the tab opened,
/// and the text shown in its head (NULL for IPYNB_RUN_NONE, caller frees)
///
/// # Safety
/// `t` is a notebook tab, `text` a string location.
pub unsafe extern "C" fn ipynb_run_state(t: *mut IpynbTab, index: c_uint, text: *mut *mut c_char) -> IpynbRunState {
    let key = ipynb_doc_cell_key(doc(t), index);
    let timing = timing_of(t, key);
    *text = null_mut();
    if timing.is_null() {
        if gl::g_hash_table_contains((*t).running.get(), key_ptr(key)) == 0 {
            return IPYNB_RUN_NONE;
        }
        *text = gl::g_strdup(tr_static("waiting"));
        return IPYNB_RUN_WAITING;
    }
    let took = crate::glib::strdup(crate::core::run_time::format(if (*timing).took >= 0 {
        (*timing).took
    } else {
        gl::g_get_monotonic_time() - (*timing).start
    }).as_bytes());
    let state = if (*timing).took < 0 {
        IPYNB_RUN_RUNNING
    } else if (*timing).failed != 0 {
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
/// text, details: the bridge's error output or NULL)
unsafe fn set_kernel_error(t: *mut IpynbTab, error: *const c_char, details: *const c_char) {
    gl::g_free((*t).kernel_error.get().cast());
    (*t).kernel_error.set(gl::g_strdup(error));
    gl::g_free((*t).kernel_details.get().cast());
    (*t).kernel_details.set(if !details.is_null() && *details != 0 { gl::g_strdup(details) } else { null_mut() });
}

unsafe fn update_kernel_label(t: *mut IpynbTab) {
    let state = kernel(t).map_or(KERNEL_OFF, IpynbKernel::state);
    let label = (*t).kernel_state.get();
    if state == KERNEL_OFF && !(*t).kernel_error.get().is_null() {
        gtk::gtk_label_set_text(label.cast(), (*t).kernel_error.get());
        gtk::gtk_widget_add_css_class(label, c"ipynb-error".as_ptr());
        gtk::gtk_widget_set_tooltip_text(
            label,
            if !(*t).kernel_details.get().is_null() { (*t).kernel_details.get() } else { (*t).kernel_error.get() },
        );
        gtk::gtk_widget_set_sensitive((*t).interrupt_button.get(), 0);
        gtk::gtk_widget_set_sensitive((*t).restart_button.get(), 0);
        return;
    }
    gtk::gtk_widget_remove_css_class(label, c"ipynb-error".as_ptr());
    let text = match state {
        KERNEL_STARTING => tr_static("Kernel starting…"),
        KERNEL_IDLE => tr_static("Kernel idle"),
        KERNEL_BUSY => tr_static("Kernel busy"),
        KERNEL_DEAD => tr_static("Kernel died"),
        _ if !ipynb_doc_kernel(doc(t)).is_null() => tr_static("Kernel not started"),
        _ => tr_static("No kernel"),
    };
    let on = state != KERNEL_OFF;
    let where_ = if !(*t).kernel_host.get().is_null() && on {
        g_strdup_printf(tr_static("%1$s on %2$s"), text, (*t).kernel_host.get())
    } else {
        gl::g_strdup(text)
    };
    // The Python that runs it: its environment, else its path
    let python = if on && !(*t).kernel_python.get().is_null() { (*t).kernel_python.get() as *const c_char } else { c"".as_ptr() };
    let which = if on && !(*t).kernel_env.get().is_null() && *(*t).kernel_env.get() != 0 { (*t).kernel_env.get() as *const c_char } else { python };
    if *which != 0 {
        // TRANSLATORS: the kernel state and its Python, e.g. "Kernel idle (project/.venv)"
        let shown = g_strdup_printf(tr_static("%1$s (%2$s)"), where_, which);
        gtk::gtk_label_set_text(label.cast(), shown);
        gl::g_free(shown.cast());
    } else {
        gtk::gtk_label_set_text(label.cast(), where_);
    }
    gtk::gtk_widget_set_tooltip_text(label, if *python != 0 { python } else { null() });
    gl::g_free(where_.cast());
    gtk::gtk_widget_set_sensitive((*t).interrupt_button.get(), (on && state != KERNEL_DEAD) as Gboolean);
    gtk::gtk_widget_set_sensitive((*t).restart_button.get(), on as Gboolean);
}

unsafe extern "C" fn on_refresh_idle(data: *mut c_void) -> Gboolean {
    let t = data as *mut IpynbTab;
    (*t).refresh_source.set(0);
    let mut it = MaybeUninit::<gl::GHashTableIter>::zeroed();
    gl::g_hash_table_iter_init(it.as_mut_ptr(), (*t).stale.get());
    let mut key: *mut c_void = null_mut();
    while gl::g_hash_table_iter_next(it.as_mut_ptr(), &mut key, null_mut()) != 0 {
        let index = ipynb_doc_find_cell(doc(t), key as usize as c_uint);
        if index >= 0 {
            ipynb_tab_refresh_cell(t, index as c_uint);
        }
    }
    gl::g_hash_table_remove_all((*t).stale.get());
    0
}

/// Show the cell with key again soon: outputs written in many pieces are
/// drawn once per main loop turn
unsafe fn queue_refresh(t: *mut IpynbTab, key: c_uint) {
    gl::g_hash_table_add((*t).stale.get(), key_ptr(key) as *mut c_void);
    if (*t).refresh_source.get() == 0 {
        (*t).refresh_source.set(gl::g_idle_add(Some(on_refresh_idle), t.cast()));
    }
}

/// No cell runs any more (the kernel stopped or restarted)
unsafe fn forget_running(t: *mut IpynbTab) {
    let mut it = MaybeUninit::<gl::GHashTableIter>::zeroed();
    gl::g_hash_table_iter_init(it.as_mut_ptr(), (*t).running.get());
    let mut key: *mut c_void = null_mut();
    while gl::g_hash_table_iter_next(it.as_mut_ptr(), &mut key, null_mut()) != 0 {
        timing_stop(t, key as usize as c_uint, null());
        queue_refresh(t, key as usize as c_uint);
    }
    gl::g_hash_table_remove_all((*t).running.get());
    (*t).clear_wait.set(0);
    gtk::gtk_widget_set_visible((*t).input_row.get(), 0);
}

// --- Kernel events ---

fn on_state(state: c_int, data: *mut c_void) {
    // SAFETY: data is the tab of the kernel (callbacks()), alive while it is
    unsafe {
        let t = data as *mut IpynbTab;
        update_kernel_label(t);
        if state == KERNEL_DEAD || state == KERNEL_OFF {
            forget_running(t);
        }
    }
}

fn on_started(kernelspec: *const c_char, language_info: *const c_char, _display: *const c_char,
                                python: *const c_char, env: *const c_char, data: *mut c_void) {
    // SAFETY: data is the tab of the kernel (callbacks()), alive while it is
    unsafe {
        let t = data as *mut IpynbTab;
        set_kernel_error(t, null(), null());
        gl::g_free((*t).kernel_python.get().cast());
        (*t).kernel_python.set(gl::g_strdup(python));
        gl::g_free((*t).kernel_env.get().cast());
        (*t).kernel_env.set(gl::g_strdup(env));
        update_kernel_label(t);
        if ipynb_doc_set_kernel_info(doc(t), kernelspec, language_info) != 0 {
            ipynb_tab_mark_changed(t);
            ipynb_tab_update_info(t);
        }
    }
}

/// Jupyter missing: where to install it (venv: the virtual environment
/// found without it, or NULL)
unsafe fn no_jupyter_text(t: *mut IpynbTab, venv: *const c_char) -> *mut c_char {
    let host = (*t).kernel_host.get();
    if !venv.is_null() && *venv != 0 {
        return if !host.is_null() {
            g_strdup_printf(
                tr_static("Running cells needs Jupyter in the virtual environment %1$s on %2$s: pip install ipykernel"),
                venv,
                host,
            )
        } else {
            g_strdup_printf(tr_static("Running cells needs Jupyter in the virtual environment %s: pip install ipykernel"), venv)
        };
    }
    if !host.is_null() {
        g_strdup_printf(tr_static("Running cells needs Jupyter on %s: pip install jupyter_client ipykernel"), host)
    } else {
        gl::g_strdup(tr_static("Running cells needs Jupyter: pip install jupyter_client ipykernel"))
    }
}

/// The last line of text (a traceback ends with the error)
unsafe fn last_line(text: *const c_char) -> *const c_char {
    let nl = libc::strrchr(text, b'\n' as c_int);
    if nl.is_null() {
        text
    } else {
        nl.add(1)
    }
}

/// What a failure of the bridge (ipynb_kernel.rs) means. Caller frees.
unsafe fn failure_text(t: *mut IpynbTab, code: *const c_char, message: *const c_char) -> *mut c_char {
    let message = if message.is_null() { c"".as_ptr() } else { message };
    if is(code, c"no-jupyter") {
        return no_jupyter_text(t, null());
    }
    if is(code, c"no-jupyter-venv") {
        return no_jupyter_text(t, message);
    }
    if is(code, c"no-python") {
        return if !(*t).kernel_host.get().is_null() {
            g_strdup_printf(tr_static("Running cells needs Python 3 on %s"), (*t).kernel_host.get())
        } else {
            gl::g_strdup(tr_static("Running cells needs Python 3"))
        };
    }
    if is(code, c"no-kernel") {
        return g_strdup_printf(tr_static("Kernel not installed: %s"), message);
    }
    if is(code, c"exited") {
        // message: what the bridge (Python, ssh) wrote last on its error output
        return if *message != 0 {
            g_strdup_printf(tr_static("The kernel stopped: %s"), last_line(message))
        } else {
            gl::g_strdup(tr_static("The kernel stopped (no error message)"))
        };
    }
    g_strdup_printf(tr_static("Kernel error: %s"), message)
}

fn on_failed(code: *const c_char, message: *const c_char, data: *mut c_void) {
    // SAFETY: data is the tab of the kernel (callbacks()), alive while it is
    unsafe {
        let t = data as *mut IpynbTab;
        let text = failure_text(t, code, message);
        if is(code, c"command") {
            ipynb_tab_set_status(t, text, 1); // the kernel still runs
        } else {
            // Kept in the kernel's label: a later "Saved" does not hide it
            set_kernel_error(t, text, if is(code, c"exited") { message } else { null() });
            forget_running(t);
        }
        gl::g_free(text.cast());
        update_kernel_label(t);
    }
}

fn on_execute_input(key: c_uint, count: c_int, data: *mut c_void) {
    // SAFETY: data is the tab of the kernel (callbacks()), alive while it is
    unsafe {
        let t = data as *mut IpynbTab;
        let index = ipynb_doc_find_cell(doc(t), key);
        if index < 0 {
            return;
        }
        ipynb_doc_set_execution_count(doc(t), index as c_uint, count);
        ipynb_tab_mark_changed(t);
        timing_start(t, key);
        queue_refresh(t, key);
    }
}

/// Remove the outputs of a cell, keeping its execution count
unsafe fn clear_outputs(t: *mut IpynbTab, index: c_uint) {
    let count = ipynb_doc_cell_execution_count(doc(t), index);
    ipynb_doc_clear_outputs(doc(t), index);
    ipynb_doc_set_execution_count(doc(t), index, count);
}

fn on_output(key: c_uint, json: *const c_char, data: *mut c_void) {
    // SAFETY: data is the tab of the kernel (callbacks()), alive while it is
    unsafe {
        let t = data as *mut IpynbTab;
        let index = ipynb_doc_find_cell(doc(t), key);
        if index < 0 {
            return; // deleted while it runs
        }
        if (*t).clear_wait.get() == key {
            (*t).clear_wait.set(0);
            clear_outputs(t, index as c_uint);
        }
        if ipynb_doc_append_output(doc(t), index as c_uint, json, libc::strlen(json), null_mut()) == 0 {
            return;
        }
        ipynb_tab_mark_changed(t);
        queue_refresh(t, key);
    }
}

fn on_clear_output(key: c_uint, wait: Gboolean, data: *mut c_void) {
    // SAFETY: data is the tab of the kernel (callbacks()), alive while it is
    unsafe {
        let t = data as *mut IpynbTab;
        let index = ipynb_doc_find_cell(doc(t), key);
        if index < 0 {
            return;
        }
        if wait != 0 {
            (*t).clear_wait.set(key); // at its next output: no flicker
            return;
        }
        clear_outputs(t, index as c_uint);
        ipynb_tab_mark_changed(t);
        queue_refresh(t, key);
    }
}

fn on_done(key: c_uint, status: *const c_char, data: *mut c_void) {
    // SAFETY: data is the tab of the kernel (callbacks()), alive while it is
    unsafe {
        let t = data as *mut IpynbTab;
        gl::g_hash_table_remove((*t).running.get(), key_ptr(key));
        timing_stop(t, key, status);
        if (*t).clear_wait.get() == key {
            (*t).clear_wait.set(0);
        }
        queue_refresh(t, key);
    }
}

fn on_input_request(prompt: *const c_char, password: Gboolean, data: *mut c_void) {
    // SAFETY: data is the tab of the kernel (callbacks()), alive while it is
    unsafe {
        let t = data as *mut IpynbTab;
        gtk::gtk_label_set_text((*t).input_prompt.get().cast(), if *prompt != 0 { prompt } else { tr_static("Input:") });
        gtk::gtk_widget_set_visible((*t).input_entry.get(), (password == 0) as Gboolean);
        gtk::gtk_widget_set_visible((*t).input_password.get(), password);
        gtk::gtk_editable_set_text((*t).input_entry.get().cast(), c"".as_ptr());
        gtk::gtk_editable_set_text((*t).input_password.get().cast(), c"".as_ptr());
        gtk::gtk_widget_set_visible((*t).input_row.get(), 1);
        gtk::gtk_widget_grab_focus(if password != 0 { (*t).input_password.get() } else { (*t).input_entry.get() });
    }
}

fn on_complete(request: c_uint, matches: *const *const c_char, kinds: *const *const c_char,
                                 start: c_int, end: c_int, data: *mut c_void) {
    // SAFETY: data is the tab of the kernel (callbacks()), alive while it is
    unsafe {
        ipynb_complete_reply(data.cast(), request, matches, kinds, start, end);
    }
}

/// A C string of a callback's text
fn c_of(s: &[u8]) -> CString {
    crate::glib::cstring(s)
}

fn ptr_of(s: &Option<CString>) -> *const c_char {
    s.as_ref().map_or(null(), |c| c.as_ptr())
}

/// The kernel's callbacks, for the tab t
fn callbacks(t: *mut IpynbTab) -> IpynbKernelCallbacks {
    let d = t.cast::<c_void>();
    // t outlives its kernel, which calls none of them once dropped
    // (ipynb_run_stop())
    IpynbKernelCallbacks {
        state_changed: Some(Box::new(move |state| on_state(state, d))),
        started: Some(Box::new(move |spec, info, display, python, env| {
            let (spec, info, display) = (spec.map(c_of), info.map(c_of), display.map(c_of));
            let (python, env) = (c_of(python), c_of(env));
            on_started(ptr_of(&spec), ptr_of(&info), ptr_of(&display), python.as_ptr(), env.as_ptr(), d)
        })),
        failed: Some(Box::new(move |code, message| on_failed(c_of(code).as_ptr(), c_of(message).as_ptr(), d))),
        execute_input: Some(Box::new(move |cell, count| on_execute_input(cell, count, d))),
        output: Some(Box::new(move |cell, json| on_output(cell, c_of(json).as_ptr(), d))),
        clear_output: Some(Box::new(move |cell, wait| on_clear_output(cell, wait as Gboolean, d))),
        done: Some(Box::new(move |cell, status| on_done(cell, c_of(status).as_ptr(), d))),
        input_request: Some(Box::new(move |prompt, password| {
            on_input_request(c_of(prompt).as_ptr(), password as Gboolean, d)
        })),
        complete: Some(Box::new(move |request, matches, kinds, start, end| {
            let matches: Vec<CString> = matches.iter().map(|m| c_of(m)).collect();
            let kinds: Vec<CString> = kinds.iter().map(|k| c_of(k)).collect();
            let m: Vec<*const c_char> = matches.iter().map(|c| c.as_ptr()).chain([null()]).collect();
            let k: Vec<*const c_char> = kinds.iter().map(|c| c.as_ptr()).chain([null()]).collect();
            on_complete(request, m.as_ptr(), k.as_ptr(), start, end, d)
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
unsafe fn chosen_python(t: *mut IpynbTab) -> *mut c_char {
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
unsafe fn remote_bridge_argv(t: *mut IpynbTab, script: *mut gl::GBytes, cwd: *mut *mut c_char) -> *mut *mut c_char {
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
    let chosen = chosen_python(t);
    let command = ipynb_python::remote_command(crate::glib::cstr(text).unwrap_or_default(),
                                               crate::glib::cstr(remote).unwrap_or_default(), crate::glib::cstr(chosen));
    gl::g_ptr_array_add(args, crate::glib::strdup(&command).cast());
    gl::g_free(chosen.cast());
    gl::g_free(text.cast());
    gl::g_ptr_array_add(args, null_mut());
    gl::g_free((*t).kernel_host.get().cast());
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
unsafe fn bridge_argv(t: *mut IpynbTab, cwd: *mut *mut c_char, envp: *mut *mut *mut c_char,
                      error: *mut *mut gl::GError) -> *mut *mut c_char {
    if !cwd.is_null() {
        *cwd = null_mut();
    }
    *envp = null_mut();
    let bridge = gio::g_resources_lookup_data(BRIDGE_RESOURCE.as_ptr(), gio::G_RESOURCE_LOOKUP_FLAGS_NONE, error);
    if bridge.is_null() {
        return null_mut();
    }
    let remote = remote_bridge_argv(t, bridge, cwd);
    if !remote.is_null() {
        gl::g_bytes_unref(bridge);
        return remote;
    }
    clear_string(&(*t).kernel_host);
    let chosen = chosen_python(t);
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
unsafe fn ensure_kernel(t: *mut IpynbTab) -> bool {
    if kernel_on(t) {
        return true;
    }
    clear_kernel(t);
    // Its Python: told when it runs
    clear_string(&(*t).kernel_python);
    clear_string(&(*t).kernel_env);
    let mut error: *mut gl::GError = null_mut();
    let mut cwd: *mut c_char = null_mut();
    let mut envp: *mut *mut c_char = null_mut();
    set_kernel_error(t, null(), null());
    let argv = bridge_argv(t, &mut cwd, &mut envp, &mut error);
    let mut message = None;
    if !argv.is_null() {
        (*t).kernel.set(Box::into_raw(Box::new(IpynbKernel::new(callbacks(t)))).cast());
        if cwd.is_null() {
            cwd = gl::g_strdup((*t).dir.get());
        }
        let args = crate::glib::strv_items(argv);
        let env = (!envp.is_null()).then(|| crate::glib::strv_items(envp));
        let env: Option<Vec<&[u8]>> = env.as_ref().map(|e| e.iter().map(Vec::as_slice).collect());
        let started = kernel(t).map(|k| {
            k.start(&args.iter().map(Vec::as_slice).collect::<Vec<_>>(), env.as_deref(),
                    crate::glib::cstr(ipynb_doc_kernel_name(doc(t))).unwrap_or_default(),
                    crate::glib::cstr(cwd).unwrap_or_default())
        });
        if let Some(Err(e)) = started {
            message = Some(c_of(e.message().as_bytes()));
            clear_kernel(t);
        }
        gl::g_strfreev(argv);
    }
    gl::g_strfreev(envp);
    gl::g_free(cwd.cast());
    if kernel(t).is_none() {
        let text = if let Some(m) = &message {
            m.as_ptr()
        } else if !error.is_null() {
            (*error).message
        } else {
            tr_static("No kernel")
        };
        set_kernel_error(t, text, null());
        if !error.is_null() {
            gl::g_error_free(error);
        }
    }
    update_kernel_label(t);
    kernel(t).is_some()
}

// --- Choosing the kernel ---

unsafe fn menu_clear(t: *mut IpynbTab) {
    loop {
        let child = gtk::gtk_widget_get_first_child((*t).kernel_menu.get());
        if child.is_null() {
            break;
        }
        gtk::gtk_box_remove((*t).kernel_menu.get().cast(), child);
    }
}

unsafe fn menu_message(t: *mut IpynbTab, text: *const c_char) {
    menu_clear(t);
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
    let on = kernel_on(t);
    if on && crate::glib::cstr(ipynb_doc_kernel_name(doc(t))) == Some(crate::glib::until_nul(&spec.name)) {
        return; // already that one
    }
    // The kernel running goes: its variables with it
    clear_kernel(t);
    forget_running(t);
    let kernelspec = c_of(&spec.to_json());
    let language_info = spec.language_info().map(|l| c_of(&l));
    if ipynb_doc_set_kernel_info(doc(t), kernelspec.as_ptr(), ptr_of(&language_info)) != 0 {
        ipynb_tab_mark_changed(t);
        ipynb_tab_update_info(t);
        ipynb_tab_rebuild_cells(t); // highlighted with its language
    }
    ensure_kernel(t);
}

// --- Choosing the Python ---

/// The kernel stops and starts again (if it ran) with another Python
unsafe fn python_changed(t: *mut IpynbTab, python: *const c_char) {
    let on = kernel_on(t);
    clear_kernel(t);
    forget_running(t);
    if on {
        ensure_kernel(t);
    }
    update_kernel_label(t);
    let text = if !python.is_null() && *python != 0 {
        g_strdup_printf(tr_static("Python: %s"), python)
    } else {
        gl::g_strdup(tr_static("Python: automatic"))
    };
    ipynb_tab_set_status(t, text, 0);
    gl::g_free(text.cast());
}

/// A problem with the Python typed (local notebooks only: no wait for the
/// network here), or NULL. Caller frees.
unsafe fn python_problem(t: *mut IpynbTab, python: *const c_char) -> *mut c_char {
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
unsafe fn suggest_pythons(t: *mut IpynbTab, entry: *mut Widget) {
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
unsafe fn choose_python(t: *mut IpynbTab) {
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
            suggest_pythons(t, entry); // local paths only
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
        problem = python_problem(t, text);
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
        python_changed(t, text);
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
    choose_python(t);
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
unsafe fn menu_add_python(t: *mut IpynbTab) {
    gtk::gtk_box_append((*t).kernel_menu.get().cast(), gtk::gtk_separator_new(gtk::GTK_ORIENTATION_HORIZONTAL));
    let item = menu_item(tr_static("Python Interpreter…"));
    let python = chosen_python(t);
    gtk::gtk_widget_set_tooltip_text(item, if !python.is_null() { python as *const c_char } else { tr_static("Automatic") });
    gl::g_free(python.cast());
    connect(item.cast(), c"clicked", on_python_item as Clicked, t.cast());
    gtk::gtk_box_append((*t).kernel_menu.get().cast(), item);
}

/// The kernels listed (or why not) fill the menu
unsafe fn fill_kernel_menu(t: *mut IpynbTab, listed: Result<Vec<IpynbKernelSpec>, IpynbKernelListError>) {
    let specs = match listed {
        Ok(specs) => specs,
        Err((code, message)) => {
            let (code, message) = (c_of(&code), c_of(&message));
            let (code, message) = (code.as_ptr(), message.as_ptr());
            let mut text = failure_text(t, code, message);
            // The whole error output: the menu has room for it
            if is(code, c"exited") && !libc::strchr(message, b'\n' as c_int).is_null() {
                let full = g_strdup_printf(c"%s\n\n%s".as_ptr(), text, message);
                gl::g_free(text.cast());
                text = full;
            }
            menu_message(t, text);
            gl::g_free(text.cast());
            return;
        }
    };
    if specs.is_empty() {
        menu_message(t, tr_static("No kernel installed (e.g. pip install ipykernel)"));
        return;
    }
    menu_clear(t);
    let current = crate::glib::cstr(ipynb_doc_kernel_name(doc(t)));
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

unsafe fn on_kernels_listed(t: *mut IpynbTab, listed: Result<Vec<IpynbKernelSpec>, IpynbKernelListError>) {
    if !(*t).list_cancel.get().is_null() {
        gobject::g_object_unref((*t).list_cancel.get().cast());
        (*t).list_cancel.set(null_mut());
    }
    fill_kernel_menu(t, listed);
    menu_add_python(t);
}

/// The menu opens: list the kernels installed now
unsafe extern "C" fn on_kernel_menu_show(_popover: *mut Widget, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    if !(*t).list_cancel.get().is_null() {
        return; // listing
    }
    let mut error: *mut gl::GError = null_mut();
    let mut envp: *mut *mut c_char = null_mut();
    let argv = bridge_argv(t, null_mut(), &mut envp, &mut error);
    if argv.is_null() {
        menu_message(t, (*error).message);
        menu_add_python(t);
        gl::g_error_free(error);
        return;
    }
    menu_message(t, tr_static("Looking for kernels…"));
    (*t).list_cancel.set(gio::g_cancellable_new().cast());
    let cancel: gtk4::gio::Cancellable = from_glib_none((*t).list_cancel.get().cast::<gio::GCancellable>());
    let args = crate::glib::strv_items(argv);
    let env = (!envp.is_null()).then(|| crate::glib::strv_items(envp));
    let env: Option<Vec<&[u8]>> = env.as_ref().map(|e| e.iter().map(Vec::as_slice).collect());
    // SAFETY: t outlives the listing, cancelled when the tab closes (ipynb_run_stop())
    let done = Box::new(move |listed| unsafe { on_kernels_listed(t, listed) });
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
pub unsafe extern "C" fn ipynb_run_cell(t: *mut IpynbTab, index: c_uint) {
    if index >= ipynb_doc_n_cells(doc(t)) {
        return;
    }
    if ipynb_doc_cell_type(doc(t), index) == IPYNB_CELL_MARKDOWN {
        ipynb_tab_render_cell(t, index); // running a Markdown cell renders it
        return;
    }
    if ipynb_doc_cell_type(doc(t), index) != IPYNB_CELL_CODE {
        return;
    }
    let key = ipynb_doc_cell_key(doc(t), index);
    if gl::g_hash_table_contains((*t).running.get(), key_ptr(key)) != 0 || !ensure_kernel(t) {
        return;
    }
    ipynb_doc_clear_outputs(doc(t), index);
    if !timing_of(t, key).is_null() {
        gl::g_hash_table_remove((*t).timings.get(), key_ptr(key)); // until it starts
    }
    gl::g_hash_table_add((*t).running.get(), key_ptr(key) as *mut c_void);
    ipynb_tab_refresh_cell(t, index);
    ipynb_tab_mark_changed(t);
    let source = ipynb_doc_cell_source(doc(t), index);
    if let Some(k) = kernel(t) {
        k.execute(key, crate::glib::cstr(source).unwrap_or_default());
    }
    gl::g_free(source.cast());
}

/// Run the cells of index's range (ipynb_select_range())
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe extern "C" fn ipynb_run_range(t: *mut IpynbTab, index: c_uint) {
    let (mut first, mut last) = (0, 0);
    ipynb_select_range(t, index, &mut first, &mut last);
    let mut i = first;
    while i <= last {
        ipynb_run_cell(t, i);
        i += 1;
    }
}

/// Run the current cell (the selected run) and go to the next one (a new
/// code cell after the last)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe extern "C" fn ipynb_run_advance(t: *mut IpynbTab) {
    let (mut first, mut last) = (0, 0);
    ipynb_select_range(t, (*t).current.get(), &mut first, &mut last);
    let mut i = first;
    while i <= last {
        ipynb_run_cell(t, i);
        i += 1;
    }
    ipynb_select_clear(t);
    // The next cell shown: past a folded section
    let next = ipynb_fold_step(t, last, 1);
    if next == last {
        ipynb_tab_insert_cell(t, ipynb_doc_n_cells(doc(t)), IPYNB_CELL_CODE);
    } else {
        ipynb_tab_focus_cell(t, next);
    }
}

/// Run the cell at index and every cell after it, in order (folded ones too)
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe extern "C" fn ipynb_run_from(t: *mut IpynbTab, index: c_uint) {
    let mut i = index;
    while i < ipynb_doc_n_cells(doc(t)) {
        ipynb_run_cell(t, i);
        i += 1;
    }
}

unsafe extern "C" fn on_run_all(_button: *mut gtk::GtkButton, data: *mut c_void) {
    ipynb_run_from(data.cast(), 0);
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
    forget_running(t);
    if let Some(k) = kernel(t) {
        k.restart();
    }
    ipynb_tab_set_status(t, tr_static("Kernel restarted"), 0);
}

unsafe extern "C" fn on_input_activate(entry: *mut Widget, data: *mut c_void) {
    let t = data as *mut IpynbTab;
    if let Some(k) = kernel(t) {
        k.input(crate::glib::cstr(gtk::gtk_editable_get_text(entry.cast())).unwrap_or_default());
    }
    gtk::gtk_widget_set_visible((*t).input_row.get(), 0);
    ipynb_tab_focus_cell(t, (*t).current.get());
}

unsafe fn run_button(t: *mut IpynbTab, icon: &CStr, text: *const c_char, tooltip: *const c_char, cb: Clicked) -> *mut Widget {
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
pub unsafe extern "C" fn ipynb_run_bar(t: *mut IpynbTab, bar: *mut Widget) -> *mut Widget {
    (*t).stale.set(gl::g_hash_table_new(None, None));
    gtk::gtk_box_append(
        bar.cast(),
        run_button(t, c"go-next", tr_static("Run All"), tr_static("Run Every Code Cell"), on_run_all),
    );
    (*t).interrupt_button.set(run_button(t, c"process-stop", null(), tr_static("Interrupt the Kernel"), on_interrupt));
    gtk::gtk_box_append(bar.cast(), (*t).interrupt_button.get());
    (*t).restart_button.set(run_button(t, c"view-refresh", null(), tr_static("Restart the Kernel (Outputs Kept)"), on_restart));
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
    update_kernel_label(t);
    button
}

/// The row that asks for a line (input()), hidden
///
/// # Safety
/// `t` is a notebook tab.
pub unsafe extern "C" fn ipynb_run_input_row_new(t: *mut IpynbTab) -> *mut Widget {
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
pub unsafe extern "C" fn ipynb_run_stop(t: *mut IpynbTab) {
    clear_kernel(t);
    if !(*t).list_cancel.get().is_null() {
        gio::g_cancellable_cancel((*t).list_cancel.get().cast()); // no callback after
        gobject::g_object_unref((*t).list_cancel.get().cast());
        (*t).list_cancel.set(null_mut());
    }
    if (*t).refresh_source.get() != 0 {
        gl::g_source_remove((*t).refresh_source.get());
        (*t).refresh_source.set(0);
    }
    if (*t).timing_source.get() != 0 {
        gl::g_source_remove((*t).timing_source.get());
        (*t).timing_source.set(0);
    }
    gl::g_hash_table_remove_all((*t).running.get());
    if !(*t).stale.get().is_null() {
        gl::g_hash_table_remove_all((*t).stale.get());
    }
    if !(*t).timings.get().is_null() {
        gl::g_hash_table_unref((*t).timings.get());
        (*t).timings.set(null_mut());
    }
}
