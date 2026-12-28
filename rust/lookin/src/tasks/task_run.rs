//! Build and test tasks run from the keyboard (tasks/task_run.rs): F7
//! runs the task chosen last in the project of the focused editor tab, else
//! of the explorer's folder (at first its default one), Shift+F7 chooses one
//! in a list, Ctrl+F7 stops it. The output is read as it comes, its messages
//! listed in the Build page (task_page); F8 / Shift+F8 go to the next /
//! previous one. One task runs at a time: a new one stops the one running.
//! On a remote machine the task runs there (task_remote). From a .tex file,
//! the LaTeX tasks of its document come first (task_latex): its messages are
//! read from its .log, its PDF shown in the preview.

#![forbid(unsafe_code)]

use crate::code::code_diag::{code_diag_set_task, CodeDiagEntry};
use crate::code::lsp_protocol::LspDiagnostic;
use crate::code::lsp_protocol::Severity;
use crate::core::app_events;
use crate::core::app_types::App;
use crate::core::app_types::Tab;
use crate::core::project_trust::Trusted;
use crate::core::vfs::{vfs_exec_bytes, vfs_file_contents, vfs_file_test, vfs_is_remote};
use crate::editor::editor_save::editor_save_files;
use crate::gettext::{ntr, tr};
use crate::glib::{
    basename, canonicalize_filename, dirname, make_valid, path_from_bytes, path_is_absolute, printf_s, printf_strs,
    printf_su,
};
use crate::latex::latex_build::latex_build_show_built;
use crate::latex::latex_log;
use crate::latex::latex_log::LatexMessageKind;
use crate::tasks::task_choice::{task_choice_load, task_choice_path, task_choice_save};
use crate::tasks::task_def::{task_def_equal, TaskDef};
use crate::tasks::task_detect::{task_detect, task_detect_project_dir};
use crate::tasks::task_latex::{task_latex_output, task_latex_root, task_latex_tasks};
use crate::tasks::task_page::{
    task_page_add_message, task_page_append_output, task_page_begin, task_page_finish, task_page_present,
    task_page_set_actions,
};
use crate::tasks::task_parse::MessageKind;
use crate::tasks::task_parse::{clean_line, Message, TaskParser};
use crate::tasks::task_picker::task_picker_show;
use crate::tasks::task_remote::{TaskRemote, TaskRemoteEvent};
use crate::widgets::focus_route::{self};
use crate::widgets::trust_dialog::project_trust_ask;
use gtk4::prelude::*;
use gtk4::{gio, glib, Widget};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

#[path = "task_run_find.rs"]
mod find;
pub use find::{task_run_again, task_run_build_then, task_run_choose, task_run_free, task_run_latex_saved};

/// Output read at a time
const READ_BYTES: usize = 65536;
/// A line longer than this is cut (minified output)
const MAX_LINE_BYTES: usize = 65536;
/// A stopped task that is still there after this is killed
const STOP_GRACE_MS: u64 = 3000;
/// Log of a LaTeX document read at most
const LOG_MAX_BYTES: u64 = 16 * 1024 * 1024;

/// How the run of a task ended
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TaskOutcome {
    NoTask,
    Ok,
    Failed,
}

/// Told how a build asked by task_run_build_then() went
type TaskRunDone = Box<dyn FnOnce(TaskOutcome)>;

/// A task run, held by the state while it is the current one and by the
/// calls under way (reads, the wait for its end, the remote machine's calls)
struct Run {
    app: App,
    def: TaskDef,
    /// here, or None
    proc_: RefCell<Option<gio::Subprocess>>,
    input: RefCell<Option<gio::InputStream>>,
    /// on a remote machine, or None; its handler holds the run until done,
    /// or until this is dropped
    remote: RefCell<Option<TaskRemote>>,
    cancellable: gio::Cancellable,
    parser: RefCell<TaskParser>,
    /// the Build page written to, or None
    page: Option<Widget>,
    /// the line being read
    partial: RefCell<Vec<u8>>,
    /// the last line of output that was not empty
    last_line: RefCell<Option<Vec<u8>>>,
    started: i64,
    kill_id: RefCell<Option<glib::SourceId>>,
    output_done: Cell<bool>,
    exited: Cell<bool>,
    /// once exited
    success: Cell<bool>,
    /// once exited: -1 when unknown
    exit_status: Cell<i32>,
    /// by the user
    stopped: Cell<bool>,
    /// a LaTeX document saved: the Build tab stays behind
    quiet: Cell<bool>,
    /// LaTeX: its .log was read
    log_read: Cell<bool>,
    /// LaTeX: the messages of its .log (files here), once read
    latex_msgs: RefCell<Option<Vec<Message>>>,
    /// LaTeX: its PDF, when there is one
    pdf: RefCell<Option<Vec<u8>>>,
    /// replaced by another run, or the application quits
    dead: Cell<bool>,
    /// told how it ended (task_run_build_then()), or None
    then: RefCell<Option<TaskRunDone>>,
}

impl Drop for Run {
    fn drop(&mut self) {
        if let Some(id) = self.kill_id.take() {
            id.remove();
        }
    }
}

struct TaskRun {
    /// project folder -> the task chosen last there
    chosen: HashMap<Vec<u8>, TaskDef>,
    /// the task run last (Run Again)
    last: Option<TaskDef>,
    /// "no LaTeX compiler" said once
    told_no_tex: bool,
    /// its project's folder
    last_project: Option<Vec<u8>>,
    /// the task running, or None
    current: Option<Rc<Run>>,
    /// task_run_build_then(): for the next run started
    then: Option<TaskRunDone>,
    /// the search for the project's tasks, or None
    finding: Option<gio::Cancellable>,
}

impl Default for TaskRun {
    fn default() -> Self {
        // the choices of the last sessions
        TaskRun {
            chosen: task_choice_load(&task_choice_path()),
            last: None,
            told_no_tex: false,
            last_project: None,
            current: None,
            then: None,
            finding: None,
        }
    }
}

/// The state of the application (in its Ext, made at the first call)
fn run_state(app: App) -> Rc<RefCell<TaskRun>> {
    app.ext.get_or_init()
}

/// The state exists (task_run_free() not called since)
fn has_state(app: App) -> bool {
    app.ext.has::<RefCell<TaskRun>>()
}

/// The state of app exists (made by the first use, until task_run_free())
pub fn task_run_exists(app: App) -> bool {
    app.ext.has::<RefCell<TaskRun>>()
}

fn notice(app: App, text: &[u8]) {
    app_events::notice(app, Some(text), false);
}

impl Run {
    /// Tell the one waiting for r (task_run_build_then()), once
    fn tell_then(&self, result: TaskOutcome) {
        let then = self.then.take();
        if let Some(then) = then {
            then(result);
        }
    }
}

/// Tell the one waiting for a run that did not start
fn tell_pending(app: App, result: TaskOutcome) {
    if !has_state(app) {
        return;
    }
    let then = run_state(app).borrow_mut().then.take();
    if let Some(then) = then {
        then(result);
    }
}

// ---------------------------------------------------------------------------
// The Build page
// ---------------------------------------------------------------------------

fn page_add_message(page: Option<&Widget>, m: &Message) {
    if let Some(page) = page {
        task_page_add_message(page, m);
    }
}

fn page_output(page: Option<&Widget>, text: &[u8]) {
    if let Some(page) = page {
        task_page_append_output(page, text);
    }
}

#[allow(clippy::too_many_arguments)]
fn page_finish(
    page: Option<&Widget>,
    success: bool,
    status: i32,
    stopped: bool,
    usec: i64,
    errors: u32,
    warnings: u32,
) {
    if let Some(page) = page {
        task_page_finish(page, success, status, stopped, usec, errors, warnings);
    }
}

fn page_present(page: Option<&Widget>) {
    if let Some(page) = page {
        task_page_present(page);
    }
}

/// The Build page emptied for def, shown in front when front
fn page_begin(app: App, def: &TaskDef, front: bool) -> Option<Widget> {
    task_page_begin(app, Some(&def.label), &def.dir, front)
}

// ---------------------------------------------------------------------------
// A run
// ---------------------------------------------------------------------------

impl Run {
    /// Send a signal to the task and what it started (its process group)
    fn signal(&self, kill_now: bool) {
        if self.exited.get() {
            return;
        }
        if let Some(remote) = self.remote.borrow().as_ref() {
            remote.stop(kill_now);
            return;
        }
        let Some(proc_) = self.proc_.borrow().clone() else { return };
        #[cfg(unix)]
        {
            use nix::sys::signal::{killpg, Signal};
            let pid = proc_.identifier().and_then(|id| id.parse::<i32>().ok()).unwrap_or(0);
            let signal = if kill_now { Signal::SIGKILL } else { Signal::SIGTERM };
            if pid > 0 && killpg(nix::unistd::Pid::from_raw(pid), signal).is_ok() {
                return;
            }
            if kill_now {
                proc_.force_exit();
            } else {
                proc_.send_signal(libc::SIGTERM);
            }
        }
        #[cfg(not(unix))]
        {
            let _ = kill_now;
            proc_.force_exit();
        }
    }

    /// m as seen here: on a remote machine, its file (a folder of the machine)
    /// where the machine is seen, or in the text when it is outside
    fn message_here(&self, m: &Message) -> Message {
        let remote = self.remote.borrow();
        let (Some(remote), Some(file)) = (remote.as_ref(), m.file.as_deref()) else { return m.clone() };
        let mut out = Message { file: remote.local_path(file), ..m.clone() };
        if out.file.is_none() {
            let mut text = file.to_vec();
            if m.line > 0 {
                text.extend_from_slice(format!(":{}", m.line).as_bytes());
            }
            text.extend_from_slice(b": ");
            text.extend_from_slice(&m.text);
            out.text = text;
        }
        out
    }

    /// The number of messages the parser of r found
    fn message_count(&self) -> usize {
        self.parser.borrow().messages().len()
    }

    /// The page shows the messages the parser added since it had shown
    /// `before` of them
    fn show_new_messages(&self, before: usize) {
        let new = self.parser.borrow().messages()[before..].to_vec();
        for m in &new {
            page_add_message(self.page.as_ref(), &self.message_here(m));
        }
    }
}

/// g_strstrip(): without the ASCII spaces around
fn strip(b: &[u8]) -> &[u8] {
    let space = |c: &u8| matches!(*c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r');
    let start = b.iter().position(|c| !space(c)).unwrap_or(b.len());
    let end = b.iter().rposition(|c| !space(c)).map_or(start, |e| e + 1);
    &b[start..end.max(start)]
}

impl Run {
    /// A complete line of output (without its newline) into the parser and the
    /// page's text
    fn take_line(&self, line: &[u8], shown: &mut Vec<u8>) {
        // The line ends at a NUL
        let raw = line.split(|&c| c == 0).next().unwrap_or_default();
        let before = self.message_count();
        self.parser.borrow_mut().feed(raw);
        // LaTeX: the messages come from its .log, at the end
        if self.def.tex_root.is_none() {
            self.show_new_messages(before);
        }
        let clean = clean_line(raw);
        shown.extend_from_slice(&clean);
        shown.push(b'\n');
        if !clean.is_empty() {
            *self.last_line.borrow_mut() = Some(strip(&clean).to_vec());
        }
    }

    /// The messages of r with a file go to the diagnostics: underlined in the
    /// editor tabs, listed in the Problems tab, until the next task
    fn publish_diagnostics(&self, msgs: &[Message], local: bool) {
        let mut entries = Vec::new();
        let def = &self.def;
        let program = if def.shell { &b"sh"[..] } else { def.argv.first().map_or(&b""[..], |a| a) };
        let source = crate::glib::lossy(basename(program));
        for msg in msgs {
            let here = if local { None } else { Some(self.message_here(msg)) };
            let m = here.as_ref().unwrap_or(msg);
            let Some(file) = m.file.as_deref().filter(|_| m.line > 0) else { continue };
            let line = m.line - 1;
            let column = (m.column - 1).max(0);
            let diag = LspDiagnostic {
                line,
                column,
                end_line: line,
                end_column: column,
                severity: match m.kind {
                    MessageKind::Error => Severity::Error,
                    MessageKind::Warning => Severity::Warning,
                    _ => Severity::Info,
                },
                message: crate::glib::lossy(&m.text),
                source: Some(source.clone()),
            };
            entries.push(CodeDiagEntry { path: file.to_vec(), diag });
        }
        code_diag_set_task(self.app, &entries);
    }
}

fn count_kind(msgs: &[Message], kind: MessageKind) -> u32 {
    msgs.iter().filter(|m| m.kind == kind).count() as u32
}

impl Run {
    fn finish(self: &Rc<Self>) {
        let app = self.app;
        let before = self.message_count();
        self.parser.borrow_mut().finish();
        let latex = self.latex_msgs.borrow().clone();
        let msgs: Vec<Message> = if let Some(msgs) = latex {
            for m in &msgs {
                page_add_message(self.page.as_ref(), m);
            }
            msgs
        } else {
            self.show_new_messages(before);
            self.parser.borrow().messages().to_vec()
        };

        let stopped = self.stopped.get();
        let success = !stopped && self.success.get();
        let status = if !stopped { self.exit_status.get() } else { -1 };
        let mut errors = count_kind(&msgs, MessageKind::Error);
        let warnings = count_kind(&msgs, MessageKind::Warning);
        // A failure with no message: its last line says why
        let last_line = self.last_line.borrow().clone();
        if let Some(last) = last_line.filter(|_| !success && !stopped && errors == 0) {
            page_add_message(self.page.as_ref(), &Message { text: last, ..Message::default() });
            errors = 1;
        }
        let usec = glib::monotonic_time() - self.started;
        page_finish(self.page.as_ref(), success, status, stopped, usec, errors, warnings);
        self.publish_diagnostics(&msgs, self.latex_msgs.borrow().is_some());
        let def = &self.def;
        // LaTeX: its PDF in the preview, else the Build tab says why
        if def.tex_root.is_some() && !stopped {
            let pdf = self.pdf.borrow().clone();
            if let Some(pdf) = pdf {
                latex_build_show_built(app, &pdf);
            } else {
                page_present(self.page.as_ref());
            }
        }

        let label = &def.label;
        let msg = if stopped {
            printf_s(&tr("%s stopped"), label)
        } else if errors > 0 && !success {
            printf_su(
                &ntr("%1$s: %2$u error (Build tab)", "%1$s: %2$u errors (Build tab)", errors as u64),
                label,
                &[errors],
            )
        } else if !success {
            printf_s(&tr("%s failed (Build tab)"), label)
        } else if warnings > 0 {
            printf_su(
                &ntr("%1$s done: %2$u warning (Build tab)", "%1$s done: %2$u warnings (Build tab)", warnings as u64),
                label,
                &[warnings],
            )
        } else {
            printf_s(&tr("%s done"), label)
        };
        notice(app, &msg);
        let result = if success { TaskOutcome::Ok } else { TaskOutcome::Failed };
        let current = {
            let rs = run_state(app);
            let mut st = rs.borrow_mut();
            if st.current.as_ref().is_some_and(|c| Rc::ptr_eq(c, self)) {
                st.current.take()
            } else {
                None
            }
        };
        self.tell_then(result);
        drop(current);
    }
}

/// The messages of the .log of the LaTeX document root and its PDF when it
/// exists (on a worker thread)
fn read_log(root: &[u8]) -> (Vec<latex_log::Message>, Option<Vec<u8>>) {
    let mut msgs = Vec::new();
    if let Ok(log) = vfs_file_contents(&task_latex_output(root, b".log"), LOG_MAX_BYTES) {
        // Logs of 8-bit input files are not UTF-8
        msgs = latex_log::parse(&make_valid(&log));
    }
    let pdf = task_latex_output(root, b".pdf");
    let regular = vfs_file_test(&pdf, glib::ffi::G_FILE_TEST_IS_REGULAR as i32);
    (msgs, regular.then_some(pdf))
}

impl Run {
    /// The .log of the LaTeX document root was read: its messages, then the end
    fn on_log_read(self: &Rc<Self>, root: &[u8], log: Vec<latex_log::Message>, pdf: Option<Vec<u8>>) {
        if self.dead.get() {
            return;
        }
        let dir = dirname(root);
        let remote = self.remote.borrow();
        let mut latex_msgs = Vec::new();
        // Errors first, then warnings and bad boxes, each in log order
        for k in [LatexMessageKind::Error, LatexMessageKind::Warning, LatexMessageKind::Badbox] {
            for lm in log.iter().filter(|m| m.kind == k) {
                let lm_file = lm.file.as_deref().map(|f| f.to_vec());
                let mut text = lm.text.clone();
                if let Some(context) = lm.context.as_deref().map(|c| c.to_vec()).filter(|c| !c.is_empty()) {
                    text.extend_from_slice(" — ".as_bytes());
                    text.extend_from_slice(&context);
                }
                let file = match &lm_file {
                    None => None,
                    Some(f) if !path_is_absolute(f) => Some(canonicalize_filename(f, Some(&dir))),
                    Some(f) if remote.is_some() => remote.as_ref().and_then(|remote| remote.local_path(f)),
                    Some(f) => Some(f.clone()),
                };
                if let (None, Some(f)) = (&file, &lm_file) {
                    // A file of the machine not seen here: named in the text
                    let mut t = f.clone();
                    t.extend_from_slice(format!(":{}: ", lm.line).as_bytes());
                    t.extend_from_slice(&text);
                    text = t;
                }
                latex_msgs.push(Message {
                    kind: match lm.kind {
                        LatexMessageKind::Error => MessageKind::Error,
                        LatexMessageKind::Warning => MessageKind::Warning,
                        _ => MessageKind::Note,
                    },
                    line: lm.line,
                    text,
                    file,
                    ..Message::default()
                });
            }
        }
        drop(remote); // Run::finish() may start another run, which takes it
        *self.latex_msgs.borrow_mut() = Some(latex_msgs);
        *self.pdf.borrow_mut() = pdf;
        self.log_read.set(true);
        self.finish();
    }

    fn maybe_finish(self: &Rc<Self>) {
        if self.dead.get() || !self.output_done.get() || !self.exited.get() {
            return;
        }
        if let Some(root) = self.def.tex_root.as_ref().filter(|_| !self.stopped.get() && !self.log_read.get()) {
            // Its messages are in the .log (warnings, bad boxes too), read in a worker
            let root = root.clone();
            let worker_root = root.clone();
            let handle = gio::spawn_blocking(move || read_log(&worker_root));
            let r = self.clone();
            glib::MainContext::default().spawn_local(async move {
                if let Ok((log, pdf)) = handle.await {
                    r.on_log_read(&root, log, pdf);
                }
            });
            return;
        }
        self.finish();
    }

    /// The end of the output: the last line without a newline
    fn end_output(&self) {
        let mut shown = Vec::new();
        let partial = std::mem::take(&mut *self.partial.borrow_mut());
        if !partial.is_empty() {
            self.take_line(&partial, &mut shown);
        }
        page_output(self.page.as_ref(), &shown);
        self.output_done.set(true);
    }

    /// Output read (any cut): its complete lines taken, the rest kept
    fn take_chunk(&self, bytes: &[u8]) {
        let mut shown = Vec::new();
        let mut start = 0;
        while start < bytes.len() {
            let Some(nl) = bytes[start..].iter().position(|&c| c == b'\n').map(|i| start + i) else {
                let long = {
                    let mut partial = self.partial.borrow_mut();
                    partial.extend_from_slice(&bytes[start..]);
                    (partial.len() > MAX_LINE_BYTES).then(|| std::mem::take(&mut *partial))
                };
                if let Some(partial) = long {
                    self.take_line(&partial, &mut shown);
                }
                break;
            };
            let partial = std::mem::take(&mut *self.partial.borrow_mut());
            if !partial.is_empty() {
                let mut line = partial;
                line.extend_from_slice(&bytes[start..nl]);
                self.take_line(&line, &mut shown);
            } else {
                self.take_line(&bytes[start..nl], &mut shown);
            }
            start = nl + 1;
        }
        page_output(self.page.as_ref(), &shown);
    }

    fn on_read(self: Rc<Self>, result: Result<glib::Bytes, glib::Error>) {
        if self.dead.get() {
            return;
        }
        let bytes = result.ok();
        let data: &[u8] = bytes.as_deref().unwrap_or_default();
        if data.is_empty() {
            // The end, or a read error
            self.end_output();
            self.maybe_finish();
            return;
        }
        self.take_chunk(data);
        self.read_next();
    }

    fn read_next(self: Rc<Self>) {
        let Some(input) = self.input.borrow().clone() else { return };
        let cancellable = self.cancellable.clone();
        input.read_bytes_async(READ_BYTES, glib::Priority::DEFAULT, Some(&cancellable), move |result| {
            self.on_read(result)
        });
    }

    fn on_exited(self: Rc<Self>) {
        let Some(proc_) = self.proc_.borrow().clone() else { return };
        self.exited.set(true);
        self.success.set(proc_.is_successful());
        self.exit_status.set(if proc_.has_exited() { proc_.exit_status() } else { -1 });
        if let Some(id) = self.kill_id.take() {
            id.remove();
        }
        self.maybe_finish();
    }
}

/// tab edits a file under dir and is not saved
fn unsaved_tab_under(tab: &Tab, dir: &[u8]) -> bool {
    if tab.is_buffer.get() || !tab.buffer.get().is_some_and(|b| b.is_modified()) {
        return false;
    }
    let path = tab.path.get();
    path.is_some_and(|p| p.len() > dir.len() && p.starts_with(dir) && p[dir.len()] == b'/')
}

/// Unsaved editor tabs of files under dir
fn unsaved_under(editors: &RefCell<Vec<Tab>>, dir: &[u8]) -> u32 {
    editors.borrow().clone().into_iter().filter(|t| unsaved_tab_under(t, dir)).count() as u32
}

/// Save the edited tabs of files under dir; returns how many were saved
fn save_under(app: App, dir: &[u8]) -> u32 {
    editor_save_files(app, |t| unsaved_tab_under(t, dir))
}

/// Stop the running task and leave it: its page says it was stopped
fn drop_current(app: App, quiet: bool) {
    let Some(r) = run_state(app).borrow_mut().current.take() else { return };
    r.dead.set(true);
    r.tell_then(TaskOutcome::Failed);
    r.signal(true);
    r.cancellable.cancel();
    let remote = r.remote.take();
    drop(remote); // its calls stop: the reference they held goes
    if !quiet {
        page_finish(r.page.as_ref(), false, -1, true, glib::monotonic_time() - r.started, 0, 0);
    }
}

impl TaskDef {
    /// The parser of def's output, the tools in dir
    fn new_parser(&self, dir: Option<&[u8]>) -> TaskParser {
        let mut parser = TaskParser::new(dir);
        if let Some(matcher) = &self.matcher {
            parser.add_matcher(matcher); // checked when read
        }
        parser
    }
}

/// A run that did not start: its page says why
fn not_started(page: Option<Widget>, why: &[u8]) {
    let m = Message { text: why.to_vec(), ..Message::default() };
    page_add_message(page.as_ref(), &m);
    page_finish(page.as_ref(), false, -1, false, 0, 1, 0);
}

fn new_run(app: App, def: &TaskDef, page: Option<Widget>) -> Rc<Run> {
    Rc::new(Run {
        app,
        def: def.clone(),
        proc_: RefCell::new(None),
        input: RefCell::new(None),
        remote: RefCell::new(None),
        cancellable: gio::Cancellable::new(),
        parser: RefCell::new(def.new_parser(Some(&def.dir))),
        page,
        partial: RefCell::new(Vec::new()),
        last_line: RefCell::new(None),
        started: glib::monotonic_time(),
        kill_id: RefCell::new(None),
        output_done: Cell::new(false),
        exited: Cell::new(false),
        success: Cell::new(false),
        exit_status: Cell::new(0),
        stopped: Cell::new(false),
        quiet: Cell::new(false),
        log_read: Cell::new(false),
        latex_msgs: RefCell::new(None),
        pdf: RefCell::new(None),
        dead: Cell::new(false),
        then: RefCell::new(None),
    })
}

/// def run here (page: its Build page), or None when it did not start
fn start_local(app: App, def: &TaskDef, page: Option<Widget>) -> Option<Rc<Run>> {
    let argv0 = def.argv.first().map_or(&b""[..], |a| a);
    let Some(program) = (!argv0.is_empty()).then(|| glib::find_program_in_path(path_from_bytes(argv0))).flatten()
    else {
        let msg = printf_s(&tr("%s: program not found (install it or add it to PATH)"), argv0);
        not_started(page, &msg);
        notice(app, &msg);
        return None;
    };

    let mut argv: Vec<std::ffi::OsString> = vec![program.into_os_string()];
    argv.extend(def.argv.iter().skip(1).map(|a| path_from_bytes(a).into_os_string()));
    let argv: Vec<&std::ffi::OsStr> = argv.iter().map(|a| a.as_os_str()).collect();
    let launcher = gio::SubprocessLauncher::new(
        gio::SubprocessFlags::STDIN_PIPE | gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_MERGE,
    );
    launcher.set_cwd(path_from_bytes(&def.dir));
    for e in &def.env {
        let e = &e;
        if let Some(eq) = e.iter().position(|&c| c == b'=') {
            launcher.setenv(path_from_bytes(&e[..eq]), path_from_bytes(&e[eq + 1..]), true);
        }
    }
    // The task leads a process group of its own, so that Stop reaches the
    // compilers and tests it started
    #[cfg(unix)]
    launcher.set_child_setup(|| {
        let _ = nix::unistd::setpgid(nix::unistd::Pid::from_raw(0), nix::unistd::Pid::from_raw(0));
    });
    let proc_ = match launcher.spawn(&argv) {
        Ok(p) => p,
        Err(error) => {
            not_started(page, error.message().as_bytes());
            notice(app, &printf_strs(&tr("%1$s did not start: %2$s"), &[&def.label, error.message().as_bytes()]));
            return None;
        }
    };
    // No input: a question asked would wait forever
    if let Some(stdin) = proc_.stdin_pipe() {
        let _ = stdin.close(None::<&gio::Cancellable>);
    }

    let r = new_run(app, def, page);
    *r.input.borrow_mut() = proc_.stdout_pipe();
    *r.proc_.borrow_mut() = Some(proc_.clone());
    let waiting = r.clone();
    proc_.wait_async(None::<&gio::Cancellable>, move |_| waiting.on_exited());
    r.clone().read_next();
    Some(r)
}

impl Run {
    /// What the remote machine says of the run r
    fn on_remote(self: &Rc<Self>, event: TaskRemoteEvent<'_>) {
        match event {
            // The tools write the folders of the machine
            TaskRemoteEvent::Ready(dir) => *self.parser.borrow_mut() = self.def.new_parser(Some(dir)),
            TaskRemoteEvent::Output(bytes) => self.take_chunk(bytes),
            TaskRemoteEvent::Done(status, error) => self.on_remote_done(status, error),
        }
    }

    fn on_remote_done(self: &Rc<Self>, status: i32, error: Option<&[u8]>) {
        self.end_output();
        if let Some(error) = error {
            // Why it did not run, as the failure's message
            *self.last_line.borrow_mut() = Some(error.to_vec());
        }
        self.exited.set(true);
        self.success.set(error.is_none() && status == 0);
        self.exit_status.set(if error.is_none() { status } else { -1 });
        if let Some(id) = self.kill_id.take() {
            id.remove();
        }
        self.maybe_finish();
    }
}

/// def run on the remote machine its folder is on
fn start_remote(app: App, def: &TaskDef, page: Option<Widget>) -> Rc<Run> {
    let r = new_run(app, def, page);
    let told = r.clone();
    let remote = TaskRemote::start(def, move |event| told.on_remote(event));
    *r.remote.borrow_mut() = Some(remote);
    r
}

/// Run def, a task of the project in folder project; quiet: a LaTeX
/// document saved (nothing else saved first, the Build tab stays behind)
fn start_run(app: App, def: &TaskDef, project: &[u8], quiet: bool) {
    let mut def = def.clone();
    if let Some(argv) = def.without_rc.take() {
        let question = printf_s(
            &tr("The latexmkrc of %s can run any program. Compile with it? Without it, the document is compiled with your own settings."),
            &def.dir,
        );
        if !project_trust_ask(app, &def.dir, Trusted::Latexmkrc, &tr("Configuration of the Document"), &question) {
            def.argv = argv;
        }
    }
    start_ready(app, &def, project, quiet);
}

fn start_ready(app: App, def: &TaskDef, project: &[u8], quiet: bool) {
    drop_current(app, false);
    {
        let rs = run_state(app);
        let mut st = rs.borrow_mut();
        st.last = Some(def.clone());
        st.last_project = Some(project.to_vec());
    }
    let save_first = { app.settings.get().task_save_first };
    let saved = if !quiet && save_first { save_under(app, project) } else { 0 };
    code_diag_set_task(app, &[]); // the last task's messages are old now

    // A LaTeX document: its PDF in the preview comes first
    let page = page_begin(app, def, !quiet && def.tex_root.is_none());
    let r = if vfs_is_remote(&def.dir) { Some(start_remote(app, def, page)) } else { start_local(app, def, page) };
    let Some(r) = r else {
        tell_pending(app, TaskOutcome::Failed);
        return;
    };
    r.quiet.set(quiet);
    {
        let rs = run_state(app);
        let mut st = rs.borrow_mut();
        if !quiet {
            *r.then.borrow_mut() = st.then.take();
        }
        st.current = Some(r);
    }

    let unsaved = unsaved_under(&app.editors.tabs, project);
    let label = &def.label;
    let msg = if unsaved > 0 {
        printf_su(
            &ntr("Running %1$s… (%2$u unsaved file)", "Running %1$s… (%2$u unsaved files)", unsaved as u64),
            label,
            &[unsaved],
        )
    } else if saved > 0 {
        printf_su(
            &ntr("Running %1$s… (%2$u file saved)", "Running %1$s… (%2$u files saved)", saved as u64),
            label,
            &[saved],
        )
    } else {
        printf_s(&tr("Running %s…"), label)
    };
    notice(app, &msg);
}

/// Ctrl+F7: stop the running task (and what it started); false when none runs
pub fn task_run_stop(app: App) -> bool {
    if !has_state(app) {
        return false;
    }
    let Some(r) = run_state(app).borrow().current.clone() else { return false };
    if r.stopped.get() {
        r.signal(true);
        return true;
    }
    r.stopped.set(true);
    r.signal(false);
    if r.kill_id.borrow().is_none() {
        let weak = Rc::downgrade(&r);
        let id = glib::timeout_add_local_once(Duration::from_millis(STOP_GRACE_MS), move || {
            if let Some(r) = weak.upgrade() {
                r.kill_id.take(); // removed when this returns
                r.signal(true);
            }
        });
        *r.kill_id.borrow_mut() = Some(id);
    }
    true
}

/// Shift+F7 chose def among the tasks of project: kept as its choice (also
/// for the next sessions), then run
fn run_chosen(app: App, def: &TaskDef, project: &[u8]) {
    let saved = {
        let rs = run_state(app);
        let mut st = rs.borrow_mut();
        st.chosen.insert(project.to_vec(), def.clone());
        task_choice_save(&task_choice_path(), &st.chosen)
    };
    if let Err(error) = saved {
        eprintln!("[ Task choice not saved: {} ]", error.message());
    }
    start_run(app, def, project, false);
}
