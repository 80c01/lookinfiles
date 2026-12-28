//! Running the cells of a Jupyter notebook tab (see ipynb_tab.rs and
//! ipynb_tab_private.rs)

use crate::core::project_trust::Trusted;
use crate::core::ssh_session::SshArgv;
use crate::gettext::tr;
use crate::gettext::tr_static;
use crate::jupyter::ipynb_doc::*;
use crate::jupyter::ipynb_kernel::KernelState;
use crate::jupyter::ipynb_kernel::*;
use crate::jupyter::ipynb_python;
use crate::jupyter::ipynb_python::RemoteTrust;
use crate::jupyter::ipynb_save::{dialog_body, dialog_label, path_display};
use crate::jupyter::ipynb_tab_private::*;
use crate::theme::icons::{icon_button, icon_button_content};
use crate::widgets::dialog::AppDialog;
use crate::widgets::path_suggest::PathSuggest;
use crate::widgets::path_suggest::{self};
use crate::widgets::trust_dialog::{project_trust, project_trust_ask};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::ResponseType;
use std::rc::Rc;
use std::time::Duration;

const BRIDGE_RESOURCE: &str = "/org/lookin/jupyter/ipynb_bridge.py";
/// The time of a cell running: tenths of a second
const TIMING_TICK_MS: u64 = 100;

// IpynbKernelState

impl IpynbTab {
    /// The tab's kernel (set by IpynbTab::ensure_kernel())
    fn kernel(&self) -> Option<Rc<IpynbKernel>> {
        self.kernel.borrow().clone()
    }

    /// The state of the tab's kernel (KernelState::Off without one)
    fn kernel_state(&self) -> KernelState {
        self.kernel().map_or(KernelState::Off, |k| k.state())
    }

    /// A kernel that runs (or starts)
    fn kernel_on(&self) -> bool {
        self.kernel_state() != KernelState::Off
    }

    /// The kernel goes (stopped once nothing uses it)
    fn clear_kernel(&self) {
        let k = self.kernel.take();
        drop(k); // not borrowed any more
    }
}

/// A format taking strings (translated), filled
fn fmt(format: &str, args: &[&str]) -> String {
    let args: Vec<&[u8]> = args.iter().map(|a| a.as_bytes()).collect();
    String::from_utf8_lossy(&crate::glib::printf_strs(format, &args)).into_owned()
}

fn lossy(s: &[u8]) -> String {
    String::from_utf8_lossy(s).into_owned()
}

// --- Run times ---

impl IpynbTab {
    fn timing_of(&self, key: u32) -> Option<IpynbTiming> {
        self.timings.borrow().get(&key).copied()
    }

    /// The times of the cells running shown again, while some run
    fn on_timing_tick(&self) -> glib::ControlFlow {
        let running: Vec<u32> = self.timings.borrow().iter().filter(|(_, v)| v.took < 0).map(|(k, _)| *k).collect();
        for &key in &running {
            let index = self.doc.borrow().find_cell(key);
            if let Some(index) = index {
                self.refresh_time(index);
            }
        }
        if running.is_empty() {
            self.timing_source.forget();
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    }

    /// The kernel starts running the cell with key (not when it is queued)
    fn timing_start(&self, key: u32) {
        self.timings.borrow_mut().insert(key, IpynbTiming { start: glib::monotonic_time(), took: -1, failed: false });
        if !self.timing_source.is_set() {
            let weak = self.weak();
            self.timing_source.set(glib::timeout_add_local(Duration::from_millis(TIMING_TICK_MS), move || {
                weak.upgrade().map_or(glib::ControlFlow::Break, |t| t.on_timing_tick())
            }));
        }
    }

    /// The cell with key ended, with status "ok", "error" or "aborted" (skipped
    /// after an error: shown as not run), or None when the kernel stopped (an
    /// error): keeps the time it took
    fn timing_stop(&self, key: u32, status: Option<&[u8]>) {
        let mut timings = self.timings.borrow_mut();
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
    /// and the text shown in its head (None for IpynbRunState::None)
    pub fn run_state(&self, index: u32) -> (IpynbRunState, Option<String>) {
        let key = self.doc.borrow().cell_key(index);
        let Some(timing) = self.timing_of(key) else {
            if !self.running.contains(key) {
                return (IpynbRunState::None, None);
            }
            return (IpynbRunState::Waiting, Some(tr("waiting")));
        };
        let took = crate::core::run_time::format(if timing.took >= 0 {
            timing.took
        } else {
            glib::monotonic_time() - timing.start
        });
        let state = if timing.took < 0 {
            IpynbRunState::Running
        } else if timing.failed {
            IpynbRunState::Error
        } else {
            IpynbRunState::Ok
        };
        let mark = if state == IpynbRunState::Running {
            "●"
        } else if state == IpynbRunState::Ok {
            "✓"
        } else {
            "✗"
        };
        (state, Some(format!("{mark} {took}")))
    }
}

// --- Showing what the kernel does ---

impl IpynbTab {
    /// Why the kernel is not running, shown until it runs again (error: the
    /// text, details: the bridge's error output)
    fn set_kernel_error(&self, error: Option<&str>, details: Option<&str>) {
        self.kernel_error.put(error);
        self.kernel_details.put(details.filter(|d| !d.is_empty()));
    }
}

fn set_sensitive(button: &W<gtk4::Button>, on: bool) {
    if let Some(b) = button.opt() {
        b.set_sensitive(on);
    }
}

impl IpynbTab {
    fn update_kernel_label(&self) {
        let state = self.kernel_state();
        let Some(label) = self.kernel_state.opt() else { return };
        if let (KernelState::Off, Some(error)) = (state, self.kernel_error.string()) {
            label.set_text(&error);
            label.add_css_class("ipynb-error");
            label.set_tooltip_text(Some(&self.kernel_details.string().unwrap_or(error)));
            set_sensitive(&self.interrupt_button, false);
            set_sensitive(&self.restart_button, false);
            return;
        }
        label.remove_css_class("ipynb-error");
        let has_kernel = self.doc.borrow().kernel().is_some();
        let text = match state {
            KernelState::Starting => tr("Kernel starting…"),
            KernelState::Idle => tr("Kernel idle"),
            KernelState::Busy => tr("Kernel busy"),
            KernelState::Dead => tr("Kernel died"),
            _ if has_kernel => tr("Kernel not started"),
            _ => tr("No kernel"),
        };
        let on = state != KernelState::Off;
        let where_ = match self.kernel_host.string() {
            Some(host) if on => fmt(tr_static("%1$s on %2$s"), &[&text, &host]),
            _ => text,
        };
        // The Python that runs it: its environment, else its path
        let python = self.kernel_python.string().filter(|_| on).unwrap_or_default();
        let which = self.kernel_env.string().filter(|e| on && !e.is_empty()).unwrap_or_else(|| python.clone());
        if !which.is_empty() {
            // TRANSLATORS: the kernel state and its Python, e.g. "Kernel idle (project/.venv)"
            label.set_text(&fmt(tr_static("%1$s (%2$s)"), &[&where_, &which]));
        } else {
            label.set_text(&where_);
        }
        label.set_tooltip_text(Some(python.as_str()).filter(|p| !p.is_empty()));
        set_sensitive(&self.interrupt_button, on && state != KernelState::Dead);
        set_sensitive(&self.restart_button, on);
    }

    /// Show the cell with key again soon: outputs written in many pieces are
    /// drawn once per main loop turn
    fn queue_refresh(&self, key: u32) {
        self.stale.add(key);
        if self.refresh_source.is_set() {
            return;
        }
        let weak = self.weak();
        self.refresh_source.set(glib::idle_add_local_once(move || {
            let Some(t) = weak.upgrade() else { return };
            t.refresh_source.forget();
            for key in t.stale.take() {
                let index = t.doc.borrow().find_cell(key);
                if let Some(index) = index {
                    t.refresh_cell(index);
                }
            }
        }));
    }

    /// No cell runs any more (the kernel stopped or restarted)
    fn forget_running(&self) {
        for key in self.running.take() {
            self.timing_stop(key, None);
            self.queue_refresh(key);
        }
        self.clear_wait.set(0);
        if let Some(row) = self.input_row.opt() {
            row.set_visible(false);
        }
    }
}

// --- Kernel events ---

impl IpynbTab {
    fn on_state(&self, state: KernelState) {
        self.update_kernel_label();
        if state == KernelState::Dead || state == KernelState::Off {
            self.forget_running();
        }
    }

    /// The kernel's info told the notebook: marked changed when it changed
    fn set_kernel_info(&self, kernelspec: Option<&[u8]>, language_info: Option<&[u8]>) -> bool {
        let changed = self.doc.borrow_mut().set_kernel_info(kernelspec, language_info);
        if changed {
            self.mark_changed();
            self.update_info();
        }
        changed
    }

    fn on_started(&self, kernelspec: Option<&[u8]>, language_info: Option<&[u8]>, python: &[u8], env: &[u8]) {
        self.set_kernel_error(None, None);
        self.kernel_python.put(Some(&String::from_utf8_lossy(crate::glib::until_nul(python))));
        self.kernel_env.put(Some(&String::from_utf8_lossy(crate::glib::until_nul(env))));
        self.update_kernel_label();
        self.set_kernel_info(kernelspec, language_info);
    }

    /// Jupyter missing: where to install it (venv: the virtual environment
    /// found without it)
    fn no_jupyter_text(&self, venv: Option<&str>) -> String {
        let host = self.kernel_host.string();
        match (venv.filter(|v| !v.is_empty()), host) {
            (Some(venv), Some(host)) => fmt(
                tr_static("Running cells needs Jupyter in the virtual environment %1$s on %2$s: pip install ipykernel"),
                &[venv, &host],
            ),
            (Some(venv), None) => fmt(
                tr_static("Running cells needs Jupyter in the virtual environment %s: pip install ipykernel"),
                &[venv],
            ),
            (None, Some(host)) => {
                fmt(tr_static("Running cells needs Jupyter on %s: pip install jupyter_client ipykernel"), &[&host])
            }
            (None, None) => tr("Running cells needs Jupyter: pip install jupyter_client ipykernel"),
        }
    }

    /// What a failure of the bridge (ipynb_kernel.rs) means
    fn failure_text(&self, code: &[u8], message: &[u8]) -> String {
        let message = String::from_utf8_lossy(crate::glib::until_nul(message)).into_owned();
        match crate::glib::until_nul(code) {
            b"no-jupyter" => self.no_jupyter_text(None),
            b"no-jupyter-venv" => self.no_jupyter_text(Some(&message)),
            b"no-python" => match self.kernel_host.string() {
                Some(host) => fmt(tr_static("Running cells needs Python 3 on %s"), &[&host]),
                None => tr("Running cells needs Python 3"),
            },
            b"no-kernel" => fmt(tr_static("Kernel not installed: %s"), &[&message]),
            // message: what the bridge (Python, ssh) wrote last on its error output
            // (a traceback ends with the error)
            b"exited" if !message.is_empty() => {
                fmt(tr_static("The kernel stopped: %s"), &[message.rsplit('\n').next().unwrap_or_default()])
            }
            b"exited" => tr("The kernel stopped (no error message)"),
            _ => fmt(tr_static("Kernel error: %s"), &[&message]),
        }
    }

    fn on_failed(&self, code: &[u8], message: &[u8]) {
        if crate::glib::until_nul(code) == b"untrusted-python" {
            self.on_untrusted_python(crate::glib::until_nul(message));
            return;
        }
        let text = self.failure_text(code, message);
        let code = crate::glib::until_nul(code);
        if code == b"command" {
            self.set_status(&text, true); // the kernel still runs
        } else {
            // Kept in the kernel's label: a later "Saved" does not hide it
            let details =
                (code == b"exited").then(|| String::from_utf8_lossy(crate::glib::until_nul(message)).into_owned());
            self.set_kernel_error(Some(&text), details.as_deref());
            self.forget_running();
        }
        self.update_kernel_label();
    }

    /// The machine has a virtual environment nobody was asked about: asked
    /// once the bridge is gone, then the kernel starts with it or without
    fn on_untrusted_python(&self, venv: &[u8]) {
        self.forget_running();
        self.update_kernel_label();
        let (weak, venv) = (self.weak(), venv.to_vec());
        glib::idle_add_local_once(move || {
            let Some(t) = weak.upgrade() else { return };
            let Some(host) = t.kernel_host.string() else { return };
            t.python_trusted(&venv, Some(&host), true);
            t.clear_kernel();
            if project_trust(t.app()).borrow().get(&remote_key(host.as_bytes(), &venv), Trusted::Python).is_some()
                && t.ensure_kernel()
            {
                t.set_status(&tr("The kernel starts: run the cells again"), false);
            }
        });
    }

    fn on_execute_input(&self, key: u32, count: i32) {
        let Some(index) = self.doc.borrow().find_cell(key) else { return };
        self.doc.borrow_mut().set_execution_count(index, Some(count).filter(|&n| n >= 0));
        self.mark_changed();
        self.timing_start(key);
        self.queue_refresh(key);
    }

    /// Remove the outputs of a cell, keeping its execution count
    fn clear_outputs(&self, index: u32) {
        let mut doc = self.doc.borrow_mut();
        let count = doc.execution_count(index);
        doc.clear_outputs(index);
        doc.set_execution_count(index, count);
    }

    fn on_output(&self, key: u32, json: &[u8]) {
        let Some(index) = self.doc.borrow().find_cell(key) else { return }; // deleted while it runs
        if self.clear_wait.get() == key {
            self.clear_wait.set(0);
            self.clear_outputs(index);
        }
        let added = self.doc.borrow_mut().append_output(index, crate::glib::until_nul(json)).is_ok();
        if added {
            self.mark_changed();
            self.queue_refresh(key);
        }
    }

    fn on_clear_output(&self, key: u32, wait: bool) {
        let Some(index) = self.doc.borrow().find_cell(key) else { return };
        if wait {
            self.clear_wait.set(key); // at its next output: no flicker
            return;
        }
        self.clear_outputs(index);
        self.mark_changed();
        self.queue_refresh(key);
    }

    fn on_done(&self, key: u32, status: &[u8]) {
        self.running.remove(key);
        self.timing_stop(key, Some(crate::glib::until_nul(status)));
        if self.clear_wait.get() == key {
            self.clear_wait.set(0);
        }
        self.queue_refresh(key);
    }

    fn on_input_request(&self, prompt: &[u8], password: bool) {
        let prompt = String::from_utf8_lossy(crate::glib::until_nul(prompt)).into_owned();
        if let Some(label) = self.input_prompt.opt() {
            label.set_text(&if prompt.is_empty() { tr("Input:") } else { prompt });
        }
        let (Some(entry), Some(secret), Some(row)) =
            (self.input_entry.opt(), self.input_password.opt(), self.input_row.opt())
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
    fn callbacks(&self) -> IpynbKernelCallbacks {
        let w = || self.weak();
        let (w1, w2, w3, w4, w5, w6, w7, w8, w9) = (w(), w(), w(), w(), w(), w(), w(), w(), w());
        IpynbKernelCallbacks {
            state_changed: Some(Box::new(move |state| {
                if let Some(t) = w1.upgrade() {
                    t.on_state(state);
                }
            })),
            started: Some(Box::new(move |spec, info, _display, python, env| {
                if let Some(t) = w2.upgrade() {
                    t.on_started(spec, info, python, env);
                }
            })),
            failed: Some(Box::new(move |code, message| {
                if let Some(t) = w3.upgrade() {
                    t.on_failed(code, message);
                }
            })),
            execute_input: Some(Box::new(move |cell, count| {
                if let Some(t) = w4.upgrade() {
                    t.on_execute_input(cell, count);
                }
            })),
            output: Some(Box::new(move |cell, json| {
                if let Some(t) = w5.upgrade() {
                    t.on_output(cell, json);
                }
            })),
            clear_output: Some(Box::new(move |cell, wait| {
                if let Some(t) = w6.upgrade() {
                    t.on_clear_output(cell, wait);
                }
            })),
            done: Some(Box::new(move |cell, status| {
                if let Some(t) = w7.upgrade() {
                    t.on_done(cell, status);
                }
            })),
            input_request: Some(Box::new(move |prompt, password| {
                if let Some(t) = w8.upgrade() {
                    t.on_input_request(prompt, password);
                }
            })),
            complete: Some(Box::new(move |request, matches, kinds, start, end| {
                if let Some(t) = w9.upgrade() {
                    t.complete_reply(request, matches, kinds, start, end);
                }
            })),
        }
    }
}

// --- Starting the kernel ---

/// The file of the Pythons chosen for folders (ipynb_python.rs)
fn choices_file() -> Vec<u8> {
    crate::glib::path_bytes(&crate::core::app_paths::app_config_path().join("jupyter.ini")).into_owned()
}

impl IpynbTab {
    /// The Python chosen for the notebook's folder, if any
    fn chosen_python(&self) -> Option<Vec<u8>> {
        chosen_in(&choices_file(), self.dir.bytes().as_deref())
    }
}

/// ipynb_python::chosen() in file for dir (None: none)
fn chosen_in(file: &[u8], dir: Option<&[u8]>) -> Option<Vec<u8>> {
    ipynb_python::chosen(file, dir?)
}

impl IpynbTab {
    /// Where the folder dir is when it is under the mount of a connected
    /// machine: the ssh command reaching it (through its master connection:
    /// pipes only, no tty), the folder there and the machine's name
    fn locate_remote(&self, dir: &[u8]) -> Option<(Vec<Vec<u8>>, Vec<u8>, Vec<u8>)> {
        let at = self.app().explorer.locate(dir)?;
        Some((at.machine.target().argv(SshArgv::empty()), at.remote, at.name))
    }

    /// The bridge on the machine of a notebook in a mounted remote folder: ssh
    /// running it there with the Python of the notebook's virtual environment
    /// or python3 (ipynb_python::remote_command()), with the notebook's folder
    /// on the machine; t->kernel_host set to its name. None for a local
    /// notebook.
    fn remote_bridge_argv(&self, script: &[u8], ask: bool) -> Option<(Vec<Vec<u8>>, Vec<u8>)> {
        let (mut args, remote, machine) = self.locate_remote(&self.dir.bytes()?)?;
        let chosen = self.chosen_python();
        let answers = project_trust(self.app()).borrow().folders(&remote_key(&machine, b""), Trusted::Python);
        let trust = RemoteTrust { answers, ask };
        args.push(ipynb_python::remote_command(crate::glib::until_nul(script), &remote, chosen.as_deref(), &trust));
        self.kernel_host.put_bytes(Some(&machine));
        Some((args, remote))
    }
}

/// The name of a folder of a machine among the answers of the user
fn remote_key(machine: &[u8], folder: &[u8]) -> Vec<u8> {
    [machine, b":", folder].concat()
}

impl IpynbTab {
    /// Whether the Python of the virtual environment venv (on machine) may run
    fn python_trusted(&self, venv: &[u8], machine: Option<&str>, ask: bool) -> bool {
        let key = machine.map_or(venv.to_vec(), |m| remote_key(m.as_bytes(), venv));
        if !ask {
            return project_trust(self.app()).borrow().get(&key, Trusted::Python) == Some(true);
        }
        let question = crate::glib::printf_s(
            &tr("Run the cells with the Python in %s? It is a program of this project. Otherwise, the Python of the system runs them."),
            &key,
        );
        project_trust_ask(self.app(), &key, Trusted::Python, &tr("Python of the Project"), &question)
    }
}

/// How the bridge starts: its argv, its folder (None: the notebook's) and
/// its environment (None: the program's)
struct Bridge {
    argv: Vec<Vec<u8>>,
    cwd: Option<Vec<u8>>,
    env: Option<Vec<Vec<u8>>>,
}

impl IpynbTab {
    /// python -c <the bridge script> here (the Python of the notebook's virtual
    /// environment, with its environment, else python3), or ssh running it on
    /// the remote machine of the notebook (in its folder there); Err: why not
    /// ask: a kernel starts, so the user is asked whether the Python of the
    /// project may run; else the system's lists the kernels until then
    fn bridge_argv(&self, ask: bool) -> Result<Bridge, String> {
        let bridge = gtk4::gio::resources_lookup_data(BRIDGE_RESOURCE, gtk4::gio::ResourceLookupFlags::NONE)
            .map_err(|e| e.message().to_string())?;
        if let Some((argv, cwd)) = self.remote_bridge_argv(&bridge, ask) {
            return Ok(Bridge { argv, cwd: Some(cwd), env: None });
        }
        self.kernel_host.put(None);
        let chosen = self.chosen_python();
        let dir = self.dir.bytes();
        let venv = dir.as_deref().filter(|_| chosen.is_none()).and_then(ipynb_python::project_venv);
        let (python, env) = match venv {
            Some(venv) if !self.python_trusted(&venv, None, ask) => (ipynb_python::system(), None),
            _ => ipynb_python::local(dir.as_deref(), chosen.as_deref()),
        };
        let Some(python) = python else {
            return Err(tr("Running cells needs Python 3"));
        };
        let script = crate::glib::until_nul(&bridge).to_vec();
        Ok(Bridge { argv: vec![python, b"-c".to_vec(), script], cwd: None, env })
    }
}

fn slices(v: &[Vec<u8>]) -> Vec<&[u8]> {
    v.iter().map(Vec::as_slice).collect()
}

impl IpynbTab {
    /// A running (or starting) kernel; false when it cannot start
    fn ensure_kernel(&self) -> bool {
        if self.kernel_on() {
            return true;
        }
        let bridge = self.bridge_argv(true);
        if self.kernel_on() {
            return true; // started while the user was asked
        }
        self.clear_kernel();
        // Its Python: told when it runs
        self.kernel_python.put(None);
        self.kernel_env.put(None);
        self.set_kernel_error(None, None);
        let mut error = None;
        match bridge {
            Ok(bridge) => {
                let k = Rc::new(IpynbKernel::new(self.callbacks()));
                self.kernel.replace(Some(k.clone()));
                let cwd = bridge.cwd.or_else(|| self.dir.bytes()).unwrap_or_default();
                let name = self.doc.borrow().kernel_name().map(<[u8]>::to_vec).unwrap_or_default();
                let env = bridge.env.as_deref().map(slices);
                if let Err(e) = k.start(&slices(&bridge.argv), env.as_deref(), &name, &cwd) {
                    error = Some(e.message().to_string());
                    self.clear_kernel();
                }
            }
            Err(e) => error = Some(e),
        }
        if self.kernel().is_none() {
            let text = error.unwrap_or_else(|| tr("No kernel"));
            self.set_kernel_error(Some(&text), None);
        }
        self.update_kernel_label();
        self.kernel().is_some()
    }
}

// --- Choosing the kernel ---

impl IpynbTab {
    fn menu_clear(&self) {
        let Some(menu) = self.kernel_menu.opt() else { return };
        while let Some(child) = menu.first_child() {
            menu.remove(&child);
        }
    }

    fn menu_message(&self, text: &str) {
        self.menu_clear();
        let Some(menu) = self.kernel_menu.opt() else { return };
        let label = gtk4::Label::new(Some(text));
        label.set_wrap(true);
        label.set_max_width_chars(40);
        label.set_xalign(0.0);
        label.add_css_class("dim-label");
        label.set_margin_start(6);
        label.set_margin_end(6);
        menu.append(&label);
    }

    fn popdown_menu(&self) {
        if let Some(button) = self.kernel_button.opt() {
            button.popdown();
        }
    }

    fn on_kernel_chosen(&self, spec: &IpynbKernelSpec) {
        self.popdown_menu();
        let on = self.kernel_on();
        let same = self.doc.borrow().kernel_name() == Some(crate::glib::until_nul(&spec.name));
        if on && same {
            return; // already that one
        }
        // The kernel running goes: its variables with it
        self.clear_kernel();
        self.forget_running();
        let kernelspec = spec.to_json();
        let language_info = spec.language_info();
        let changed = self.doc.borrow_mut().set_kernel_info(Some(&kernelspec), language_info.as_deref());
        if changed {
            self.mark_changed();
            self.update_info();
            self.rebuild_cells(); // highlighted with its language
        }
        self.ensure_kernel();
    }
}

// --- Choosing the Python ---

impl IpynbTab {
    /// The kernel stops and starts again (if it ran) with another Python
    fn python_changed(&self, python: &str) {
        let on = self.kernel_on();
        self.clear_kernel();
        self.forget_running();
        if on {
            self.ensure_kernel();
        }
        self.update_kernel_label();
        let text = if !python.is_empty() { fmt(tr_static("Python: %s"), &[python]) } else { tr("Python: automatic") };
        self.set_status(&text, false);
    }

    /// A problem with the Python typed (local notebooks only: no wait for the
    /// network here), if any
    fn python_problem(&self, python: &str) -> Option<String> {
        if !self.kernel_host.is_none() || python.is_empty() {
            return None;
        }
        let path = match python.strip_prefix("~/") {
            Some(rest) => glib::home_dir().join(rest),
            None => std::path::PathBuf::from(python),
        };
        if !path.is_absolute() {
            Some(tr("Type the full path of the Python program."))
        } else if !ipynb_python::file_test(&crate::glib::path_bytes(&path), glib::ffi::G_FILE_TEST_IS_EXECUTABLE as i32)
            || ipynb_python::file_test(&crate::glib::path_bytes(&path), glib::ffi::G_FILE_TEST_IS_DIR as i32)
        {
            Some(fmt(tr_static("%s is not a program."), &[python]))
        } else {
            None
        }
    }
}

/// The Pythons found (ipynb_python::found(), '~' for home): all of them for
/// no text, those going on from a path typed, else those holding the text
fn found_pythons(found: &[Vec<u8>], text: &[u8], is_path: bool) -> Vec<Vec<u8>> {
    let needle = glib::casefold(String::from_utf8_lossy(text));
    found
        .iter()
        .filter(|python| {
            if text.is_empty() {
                true
            } else if is_path {
                python.starts_with(text) && python.as_slice() != text
            } else {
                glib::casefold(String::from_utf8_lossy(python)).contains(needle.as_str())
            }
        })
        .cloned()
        .collect()
}

impl IpynbTab {
    /// Suggestions under the Python field of a local notebook: the folders and
    /// programs of the path typed, the Pythons found
    fn suggest_pythons(&self, entry: &gtk4::Entry) {
        let home = crate::glib::path_bytes(&glib::home_dir()).into_owned();
        let path = std::env::var_os("PATH").map(|p| crate::glib::path_bytes(std::path::Path::new(&p)).into_owned());
        let found: Vec<Vec<u8>> = ipynb_python::found(self.dir.bytes().as_deref(), Some(&home), path.as_deref())
            .iter()
            .map(|python| crate::core::folder_complete::tilde(python, Some(&home)))
            .collect();
        path_suggest::attach(entry, PathSuggest::Programs);
        path_suggest::set_extra(
            entry,
            Some(Rc::new(move |text: &[u8], is_path: bool| found_pythons(&found, text, is_path))),
        );
    }

    /// Ask for the Python of the notebooks of the folder
    fn choose_python(&self) {
        let file = choices_file();
        let current = chosen_in(&file, self.dir.bytes().as_deref()).map(|c| lossy(&c)).unwrap_or_default();
        let folder = path_display(self.app(), &self.dir.string().unwrap_or_default());
        let mut text = current.clone();
        let mut problem: Option<String> = None;
        loop {
            let dlg = AppDialog::new(Some(&tr("Python Interpreter")), self.window().as_ref());
            dlg.add_button(&tr("_Cancel"), ResponseType::Cancel);
            dlg.add_button(&tr("_Use"), ResponseType::Ok);
            dlg.set_default_response(ResponseType::Ok);
            let bx = dialog_body(&dlg);
            dialog_label(
                &bx,
                &fmt(tr_static("The Python that runs the notebooks of %s and of its subfolders:"), &[&folder]),
            );
            let entry = gtk4::Entry::new();
            entry.set_text(&text);
            entry.set_placeholder_text(Some(&tr("Automatic")));
            entry.set_activates_default(true);
            entry.set_size_request(420, -1);
            bx.append(&entry);
            let host = self.kernel_host.string();
            if host.is_none() {
                self.suggest_pythons(&entry); // local paths only
            }
            let hint = match &host {
            Some(host) => fmt(
                tr_static("A path on %s (~/ for the home folder there). Empty: the virtual environment of the project (.venv, venv or env), else python3."),
                &[host],
            ),
            None => tr("Empty: the virtual environment of the project (.venv, venv or env), else python3."),
        };
            dialog_label(&bx, &hint).add_css_class("dim-label");
            if let Some(p) = problem.take() {
                dialog_label(&bx, &p).add_css_class("error");
            }
            let response = dlg.run(Some(&entry));
            // As g_strstrip()
            text = entry.text().trim_matches(|c: char| c.is_ascii_whitespace()).to_string();
            dlg.destroy();
            if response != ResponseType::Ok || self.closed.get() {
                break;
            }
            if text == current {
                break; // unchanged
            }
            problem = self.python_problem(&text);
            if problem.is_some() {
                continue;
            }
            let dir = self.dir.bytes().unwrap_or_default();
            if let Err(error) = ipynb_python::choose(&file, &dir, Some(text.as_bytes())) {
                problem = Some(fmt(tr_static("Not saved: %s"), &[error.message()]));
                continue;
            }
            self.python_changed(&text);
            break;
        }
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

impl IpynbTab {
    /// The last entry of the kernel menu: the Python that runs the kernels
    fn menu_add_python(&self) {
        let Some(menu) = self.kernel_menu.opt() else { return };
        menu.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
        let item = menu_item(&tr("Python Interpreter…"));
        let python = self.chosen_python().map_or_else(|| tr("Automatic"), |p| lossy(&p));
        item.set_tooltip_text(Some(&python));
        let weak = self.weak();
        item.connect_clicked(move |_| {
            let Some(t) = weak.upgrade() else { return };
            t.popdown_menu();
            t.choose_python();
        });
        menu.append(&item);
    }

    /// The kernels listed (or why not) fill the menu
    fn fill_kernel_menu(&self, listed: Result<Vec<IpynbKernelSpec>, IpynbKernelListError>) {
        let specs = match listed {
            Ok(specs) => specs,
            Err((code, message)) => {
                let mut text = self.failure_text(&code, &message);
                // The whole error output: the menu has room for it
                let message = crate::glib::until_nul(&message);
                if crate::glib::until_nul(&code) == b"exited" && message.contains(&b'\n') {
                    text = format!("{text}\n\n{}", String::from_utf8_lossy(message));
                }
                self.menu_message(&text);
                return;
            }
        };
        if specs.is_empty() {
            self.menu_message(&tr("No kernel installed (e.g. pip install ipykernel)"));
            return;
        }
        self.menu_clear();
        let Some(menu) = self.kernel_menu.opt() else { return };
        let current = self.doc.borrow().kernel_name().map(<[u8]>::to_vec);
        for spec in specs {
            let item = menu_item(&lossy(crate::glib::until_nul(&spec.display_name)));
            if current.as_deref() == Some(crate::glib::until_nul(&spec.name)) {
                item.add_css_class("menu-item-current");
            }
            item.set_tooltip_text(Some(&lossy(crate::glib::until_nul(&spec.name))));
            // The item keeps its spec
            let weak = self.weak();
            item.connect_clicked(move |_| {
                if let Some(t) = weak.upgrade() {
                    t.on_kernel_chosen(&spec);
                }
            });
            menu.append(&item);
        }
    }

    fn on_kernels_listed(&self, listed: Result<Vec<IpynbKernelSpec>, IpynbKernelListError>) {
        self.list_cancel.take();
        self.fill_kernel_menu(listed);
        self.menu_add_python();
    }

    /// The menu opens: list the kernels installed now
    fn on_kernel_menu_show(&self) {
        if self.list_cancel.borrow().is_some() {
            return; // listing
        }
        let bridge = match self.bridge_argv(false) {
            Ok(bridge) => bridge,
            Err(message) => {
                self.menu_message(&message);
                self.menu_add_python();
                return;
            }
        };
        self.menu_message(&tr("Looking for kernels…"));
        let cancel = gtk4::gio::Cancellable::new();
        self.list_cancel.replace(Some(cancel.clone()));
        let env = bridge.env.as_deref().map(slices);
        // Cancelled when the tab closes (IpynbTab::stop_kernel()): no call after
        let weak = self.weak();
        let done = Box::new(move |listed| {
            if let Some(t) = weak.upgrade() {
                t.on_kernels_listed(listed);
            }
        });
        ipynb_kernel_list(&slices(&bridge.argv), env.as_deref(), Some(&cancel), done);
    }
}

// --- Running ---

impl IpynbTab {
    /// Run the cell at index: a code cell in the kernel (started first if
    /// needed); a Markdown cell is rendered
    pub fn run_cell(&self, index: u32) {
        if index >= self.doc.borrow().n_cells() as u32 {
            return;
        }
        let kind = self.doc.borrow().cell_type(index);
        if kind == CellKind::Markdown {
            self.render_cell(index); // running a Markdown cell renders it
            return;
        }
        if kind != CellKind::Code {
            return;
        }
        let key = self.doc.borrow().cell_key(index);
        if self.running.contains(key) || !self.ensure_kernel() {
            return;
        }
        self.doc.borrow_mut().clear_outputs(index);
        self.timings.borrow_mut().remove(&key); // until it starts
        self.running.add(key);
        self.refresh_cell(index);
        self.mark_changed();
        let source = self.doc.borrow().source(index);
        if let Some(k) = self.kernel() {
            k.execute(key, crate::glib::until_nul(&source));
        }
    }

    /// Run the cells of index's range (IpynbTab::selected_range())
    pub fn run_range(&self, index: u32) {
        let (first, last) = self.selected_range(index);
        let mut i = first;
        while i <= last {
            self.run_cell(i);
            i += 1;
        }
    }

    /// Run the current cell (the selected run) and go to the next one (a new
    /// code cell after the last)
    pub fn run_advance(&self) {
        let (first, last) = self.selected_range(self.current.get());
        let mut i = first;
        while i <= last {
            self.run_cell(i);
            i += 1;
        }
        self.clear_selection();
        // The next cell shown: past a folded section
        let next = self.step_section(last, 1);
        if next == last {
            let n = self.doc.borrow().n_cells() as u32;
            self.insert_cell(n, CellKind::Code);
        } else {
            self.focus_cell(next);
        }
    }

    /// Run the cell at index and every cell after it, in order (folded ones too)
    pub fn run_from(&self, index: u32) {
        let mut i = index;
        while i < self.doc.borrow().n_cells() as u32 {
            self.run_cell(i);
            i += 1;
        }
    }

    fn on_interrupt(&self) {
        if let Some(k) = self.kernel() {
            k.interrupt();
        }
    }

    fn on_restart(&self) {
        if self.kernel().is_none() {
            return;
        }
        self.forget_running();
        if let Some(k) = self.kernel() {
            k.restart();
        }
        self.set_status(&tr("Kernel restarted"), false);
    }

    fn on_input_activate(&self, text: &str) {
        if let Some(k) = self.kernel() {
            k.input(text.as_bytes());
        }
        if let Some(row) = self.input_row.opt() {
            row.set_visible(false);
        }
        self.focus_cell(self.current.get());
    }

    fn run_button(&self, icon: &str, text: Option<&str>, tooltip: &str, cb: fn(&IpynbTab)) -> gtk4::Button {
        let b = icon_button(icon, Some(tooltip));
        icon_button_content(&b, icon, text);
        let weak = self.weak();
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
    pub fn run_bar(&self, bar: &gtk4::Box) -> gtk4::MenuButton {
        bar.append(
            &self
                .run_button("go-next", Some(tr_static("Run All")), tr_static("Run Every Code Cell"), |t| t.run_from(0)),
        );
        let interrupt =
            self.run_button("process-stop", None, tr_static("Interrupt the Kernel"), IpynbTab::on_interrupt);
        self.interrupt_button.put(&interrupt);
        bar.append(&interrupt);
        let restart =
            self.run_button("view-refresh", None, tr_static("Restart the Kernel (Outputs Kept)"), IpynbTab::on_restart);
        self.restart_button.put(&restart);
        bar.append(&restart);
        let button = gtk4::MenuButton::new();
        self.kernel_button.put(&button);
        button.set_has_frame(false);
        button.set_always_show_arrow(true);
        button.set_tooltip_text(Some(&tr("Choose the Kernel")));
        button.set_margin_start(8);
        let popover = gtk4::Popover::new();
        popover.set_has_arrow(false);
        let menu = gtk4::Box::new(gtk4::Orientation::Vertical, 1);
        self.kernel_menu.put(&menu);
        let scroll = gtk4::ScrolledWindow::new();
        scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
        scroll.set_max_content_height(320);
        scroll.set_propagate_natural_height(true);
        scroll.set_propagate_natural_width(true);
        scroll.set_child(Some(&menu));
        popover.set_child(Some(&scroll));
        let weak = self.weak();
        popover.connect_show(move |_| {
            if let Some(t) = weak.upgrade() {
                t.on_kernel_menu_show();
            }
        });
        button.set_popover(Some(&popover));
        let state = gtk4::Label::new(None);
        state.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        state.set_max_width_chars(80);
        self.kernel_state.put(&state);
        self.update_kernel_label();
        button
    }

    /// The row that asks for a line (input()), hidden
    pub fn input_row_new(&self) -> gtk4::Box {
        let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        row.add_css_class("ipynb-input");
        self.input_row.put(&row);
        let prompt = gtk4::Label::new(None);
        row.append(&prompt);
        self.input_prompt.put(&prompt);
        let entry = gtk4::Entry::new();
        entry.set_hexpand(true);
        let weak = self.weak();
        entry.connect_activate(move |e| {
            if let Some(t) = weak.upgrade() {
                t.on_input_activate(&e.text());
            }
        });
        row.append(&entry);
        self.input_entry.put(&entry);
        let password = gtk4::PasswordEntry::new();
        password.set_hexpand(true);
        let weak = self.weak();
        password.connect_activate(move |e| {
            if let Some(t) = weak.upgrade() {
                t.on_input_activate(&e.text());
            }
        });
        row.append(&password);
        self.input_password.put(&password);
        row.set_visible(false);
        row
    }

    /// Stop the kernel (tab closed)
    pub fn stop_kernel(&self) {
        self.clear_kernel();
        let cancel = self.list_cancel.take();
        if let Some(cancel) = cancel {
            cancel.cancel(); // no callback after
        }
        self.refresh_source.remove();
        self.timing_source.remove();
        self.running.clear();
        self.stale.clear();
        self.timings.borrow_mut().clear();
    }
}
