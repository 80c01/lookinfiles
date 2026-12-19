//! Build and test tasks run from the keyboard (tasks/task_run.rs): F7
//! runs the task chosen last in the project of the focused editor tab, else
//! of the explorer's folder (at first its default one), Shift+F7 chooses one
//! in a list, Ctrl+F7 stops it. The output is read as it comes, its messages
//! listed in the Build page (task_page); F8 / Shift+F8 go to the next /
//! previous one. One task runs at a time: a new one stops the one running.
//! On a remote machine the task runs there (task_remote). From a .tex file,
//! the LaTeX tasks of its document come first (task_latex): its messages are
//! read from its .log, its PDF shown in the preview.

use crate::code::code_diag::{code_diag_set_task, CodeDiagEntry};
use crate::code::lsp_protocol::LspDiagnostic;
use crate::core::app_events::{app_emit, app_notice, APP_EVENT_FILES_CHANGED};
use crate::core::app_types::{AppData, EditorTab};
use crate::core::vfs::{vfs_exec_bytes, vfs_file_contents, vfs_file_test, vfs_is_remote};
use crate::editor::editor::editor_tab_write;
use crate::editor::editor_modes::editor_tab_label_update;
use crate::editor::editor_watch::{editor_watch_before_save, EDITOR_WATCH_SAVE_OK};
use crate::gettext::{ntr, tr};
use crate::glib::{basename, canonicalize_filename, cstr, cstring, dirname, make_valid, path_from_bytes,
                  path_is_absolute, printf_s, printf_strs, printf_su};
use crate::latex::latex_build::latex_build_show_built;
use crate::latex::latex_log;
use crate::tasks::task_choice::{task_choice_load, task_choice_path, task_choice_save};
use crate::tasks::task_def::{task_def_equal, TaskDef};
use crate::tasks::task_detect::{task_detect, task_detect_project_dir};
use crate::tasks::task_latex::{task_latex_output, task_latex_root, task_latex_tasks};
use crate::tasks::task_page::{task_page_add_message, task_page_append_output, task_page_begin, task_page_finish,
                              task_page_present, task_page_set_actions};
use crate::tasks::task_parse::{clean_line, Message, TaskParser, MSG_ERROR, MSG_NOTE, MSG_WARNING};
use crate::tasks::task_picker::task_picker_show;
use crate::tasks::task_remote::{task_remote_free, task_remote_local_path, task_remote_start, task_remote_stop,
                                TaskRemote, TaskRemoteFuncs};
use crate::widgets::focus_route::{focus_route_get, FocusInfo, FOCUS_AREA_EDITOR};
use gtk4::glib::translate::from_glib_full;
use gtk4::prelude::*;
use gtk4::{gio, glib, Widget};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::time::Duration;

#[path = "task_run_find.rs"]
mod find;
pub use find::{task_run_again, task_run_build_then, task_run_choose, task_run_free, task_run_latex_saved};

type Gboolean = glib::ffi::gboolean;

/// Output read at a time
const READ_BYTES: usize = 65536;
/// A line longer than this is cut (minified output)
const MAX_LINE_BYTES: usize = 65536;
/// A stopped task that is still there after this is killed
const STOP_GRACE_MS: u64 = 3000;
/// Log of a LaTeX document read at most
const LOG_MAX_BYTES: u64 = 16 * 1024 * 1024;

use crate::code::lsp_protocol::{LSP_SEVERITY_ERROR, LSP_SEVERITY_INFO, LSP_SEVERITY_WARNING};
use crate::latex::latex_log::{LATEX_MSG_BADBOX, LATEX_MSG_ERROR, LATEX_MSG_WARNING};

/// TaskRunResult
pub const TASK_RUN_NO_TASK: c_int = 0;
pub const TASK_RUN_OK: c_int = 1;
pub const TASK_RUN_FAILED: c_int = 2;

/// TaskRunDoneFunc: how a build asked by task_run_build_then() went
pub type TaskRunDoneFunc = Option<unsafe extern "C" fn(app: *mut AppData, result: c_int, data: *mut c_void)>;

/// A task run, held by the state while it is the current one and by the
/// calls under way (reads, the wait for its end, the remote machine's calls)
struct Run {
    app: *mut AppData,
    def: TaskDef,
    /// here, or None
    proc_: RefCell<Option<gio::Subprocess>>,
    input: RefCell<Option<gio::InputStream>>,
    /// on a remote machine, or NULL
    remote: Cell<*const TaskRemote>,
    /// the run, held for the calls of remote (until done, or remote freed)
    remote_hold: RefCell<Option<Rc<Run>>>,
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
    exit_status: Cell<c_int>,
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
    then: Cell<TaskRunDoneFunc>,
    then_data: Cell<*mut c_void>,
}

impl Drop for Run {
    fn drop(&mut self) {
        if let Some(id) = self.kill_id.take() {
            id.remove();
        }
        let remote = self.remote.replace(null());
        if !remote.is_null() {
            // SAFETY: the remote task of this run, freed once
            unsafe { task_remote_free(remote) };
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
    then: TaskRunDoneFunc,
    then_data: *mut c_void,
    /// the search for the project's tasks, or None
    finding: Option<gio::Cancellable>,
}

/// The state of the application (app->task_run, made at the first call)
fn run_state<'a>(app: *mut AppData) -> &'a RefCell<TaskRun> {
    // SAFETY: the application's data (step 6); task_run NULL or the Box of
    // a RefCell<TaskRun>, freed by task_run_free() only
    unsafe {
        if (*app).task_run.is_null() {
            // the choices of the last sessions
            let st = TaskRun { chosen: task_choice_load(&task_choice_path()), last: None, told_no_tex: false,
                               last_project: None, current: None, then: None, then_data: null_mut(), finding: None };
            (*app).task_run = Box::into_raw(Box::new(RefCell::new(st))).cast();
        }
        &*(*app).task_run.cast::<RefCell<TaskRun>>()
    }
}

/// The state exists (task_run_free() not called since)
fn has_state(app: *mut AppData) -> bool {
    // SAFETY: NULL or the application's data
    !app.is_null() && unsafe { !(*app).task_run.is_null() }
}

fn notice(app: *mut AppData, text: &[u8]) {
    let text = cstring(text);
    // SAFETY: the application's data, a C string
    unsafe { app_notice(app, text.as_ptr(), 0) };
}

/// Call the one waiting for a build
fn call_then(app: *mut AppData, then: TaskRunDoneFunc, data: *mut c_void, result: c_int) {
    if let Some(then) = then {
        // SAFETY: the function and data task_run_build_then() was given
        unsafe { then(app, result, data) };
    }
}

/// Tell the one waiting for r (task_run_build_then()), once
fn tell_then(r: &Run, result: c_int) {
    call_then(r.app, r.then.take(), r.then_data.get(), result);
}

/// Tell the one waiting for a run that did not start
fn tell_pending(app: *mut AppData, result: c_int) {
    if !has_state(app) {
        return;
    }
    let (then, data) = {
        let mut st = run_state(app).borrow_mut();
        (st.then.take(), st.then_data)
    };
    call_then(app, then, data, result);
}

// ---------------------------------------------------------------------------
// The Build page
// ---------------------------------------------------------------------------

fn page_ptr(page: Option<&Widget>) -> *mut gtk4::ffi::GtkWidget {
    page.map_or(null_mut(), |p| p.as_ptr())
}

fn page_add_message(page: Option<&Widget>, m: &Message) {
    // SAFETY: NULL or the Build page
    unsafe { task_page_add_message(page_ptr(page), Some(m)) };
}

fn page_output(page: Option<&Widget>, text: &[u8]) {
    let text = cstring(text);
    // SAFETY: NULL or the Build page, a C string
    unsafe { task_page_append_output(page_ptr(page), text.as_ptr()) };
}

#[allow(clippy::too_many_arguments)]
fn page_finish(page: Option<&Widget>, success: bool, status: c_int, stopped: bool, usec: i64, errors: c_uint,
               warnings: c_uint) {
    // SAFETY: NULL or the Build page
    unsafe { task_page_finish(page_ptr(page), success as Gboolean, status, stopped as Gboolean, usec, errors, warnings) };
}

fn page_present(page: Option<&Widget>) {
    // SAFETY: NULL or the Build page
    unsafe { task_page_present(page_ptr(page)) };
}

/// The Build page emptied for def, shown in front when front
fn page_begin(app: *mut AppData, def: &TaskDef, front: bool) -> Option<Widget> {
    // SAFETY: the application's data, C strings; the page returned is a new
    // reference (NULL: none)
    unsafe {
        let page = task_page_begin(app, def.label.as_ptr(), def.dir.as_ptr(), front as Gboolean);
        (!page.is_null()).then(|| from_glib_full(page))
    }
}

// ---------------------------------------------------------------------------
// A run
// ---------------------------------------------------------------------------

/// Send a signal to the task and what it started (its process group)
fn signal_run(r: &Run, kill_now: bool) {
    if r.exited.get() {
        return;
    }
    let remote = r.remote.get();
    if !remote.is_null() {
        // SAFETY: the remote task of the run
        unsafe { task_remote_stop(remote, kill_now as Gboolean) };
        return;
    }
    let Some(proc_) = r.proc_.borrow().clone() else { return };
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

/// The local path of a file of the remote machine of remote, None when the
/// machine is not seen there
fn remote_local_path(remote: *const TaskRemote, path: &[u8]) -> Option<Vec<u8>> {
    let path = cstring(path);
    // SAFETY: a live remote task, a C string; the result taken
    unsafe { crate::glib::take(task_remote_local_path(remote, path.as_ptr())) }
}

/// m as seen here: on a remote machine, its file (a folder of the machine)
/// where the machine is seen, or in the text when it is outside
fn message_here(r: &Run, m: &Message) -> Message {
    let remote = r.remote.get();
    let Some(file) = m.file.as_deref().filter(|_| !remote.is_null()) else { return m.clone() };
    let mut out = Message { file: remote_local_path(remote, file), ..m.clone() };
    if out.file.is_none() {
        let mut text = cstring(file).into_bytes();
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
fn message_count(r: &Run) -> usize {
    r.parser.borrow().messages().len()
}

/// The page shows the messages the parser added since it had shown
/// `before` of them
fn show_new_messages(r: &Run, before: usize) {
    let new = r.parser.borrow().messages()[before..].to_vec();
    for m in &new {
        page_add_message(r.page.as_ref(), &message_here(r, m));
    }
}

/// g_strstrip(): without the ASCII spaces around
fn strip(b: &[u8]) -> &[u8] {
    let space = |c: &u8| matches!(*c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r');
    let start = b.iter().position(|c| !space(c)).unwrap_or(b.len());
    let end = b.iter().rposition(|c| !space(c)).map_or(start, |e| e + 1);
    &b[start..end.max(start)]
}

/// A complete line of output (without its newline) into the parser and the
/// page's text
fn take_line(r: &Run, line: &[u8], shown: &mut Vec<u8>) {
    // The line ends at a NUL
    let raw = line.split(|&c| c == 0).next().unwrap_or_default();
    let before = message_count(r);
    r.parser.borrow_mut().feed(raw);
    // LaTeX: the messages come from its .log, at the end
    if r.def.tex_root.is_none() {
        show_new_messages(r, before);
    }
    let clean = clean_line(raw);
    shown.extend_from_slice(&clean);
    shown.push(b'\n');
    if !clean.is_empty() {
        *r.last_line.borrow_mut() = Some(strip(&clean).to_vec());
    }
}

/// The messages of r with a file go to the diagnostics: underlined in the
/// editor tabs, listed in the Problems tab, until the next task
fn publish_diagnostics(r: &Run, msgs: &[Message], local: bool) {
    let mut entries = Vec::new();
    let def = &r.def;
    let program = if def.shell { &b"sh"[..] } else { def.argv.first().map_or(&b""[..], |a| a.to_bytes()) };
    let source = cstring(basename(program));
    for msg in msgs {
        let here = if local { None } else { Some(message_here(r, msg)) };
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
                MSG_ERROR => LSP_SEVERITY_ERROR,
                MSG_WARNING => LSP_SEVERITY_WARNING,
                _ => LSP_SEVERITY_INFO,
            },
            message: cstring(&m.text),
            source: Some(source.clone()),
        };
        entries.push(CodeDiagEntry { path: cstring(file), diag });
    }
    // SAFETY: the application's data
    unsafe { code_diag_set_task(r.app, &entries) };
}

fn count_kind(msgs: &[Message], kind: c_int) -> c_uint {
    msgs.iter().filter(|m| m.kind == kind).count() as c_uint
}

fn finish_run(r: &Rc<Run>) {
    let app = r.app;
    let before = message_count(r);
    r.parser.borrow_mut().finish();
    let latex = r.latex_msgs.borrow().clone();
    let msgs: Vec<Message> = if let Some(msgs) = latex {
        for m in &msgs {
            page_add_message(r.page.as_ref(), m);
        }
        msgs
    } else {
        show_new_messages(r, before);
        r.parser.borrow().messages().to_vec()
    };

    let stopped = r.stopped.get();
    let success = !stopped && r.success.get();
    let status = if !stopped { r.exit_status.get() } else { -1 };
    let mut errors = count_kind(&msgs, MSG_ERROR);
    let warnings = count_kind(&msgs, MSG_WARNING);
    // A failure with no message: its last line says why
    let last_line = r.last_line.borrow().clone();
    if let Some(last) = last_line.filter(|_| !success && !stopped && errors == 0) {
        page_add_message(r.page.as_ref(), &Message { text: last, ..Message::default() });
        errors = 1;
    }
    let usec = glib::monotonic_time() - r.started;
    page_finish(r.page.as_ref(), success, status, stopped, usec, errors, warnings);
    publish_diagnostics(r, &msgs, r.latex_msgs.borrow().is_some());
    let def = &r.def;
    // LaTeX: its PDF in the preview, else the Build tab says why
    if def.tex_root.is_some() && !stopped {
        let pdf = r.pdf.borrow().clone();
        if let Some(pdf) = pdf {
            let pdf = cstring(&pdf);
            // SAFETY: the application's data, a C string
            unsafe { latex_build_show_built(app, pdf.as_ptr()) };
        } else {
            page_present(r.page.as_ref());
        }
    }

    let label = def.label.to_bytes();
    let msg = if stopped {
        printf_s(&tr("%s stopped"), label)
    } else if errors > 0 && !success {
        printf_su(&ntr("%1$s: %2$u error (Build tab)", "%1$s: %2$u errors (Build tab)", errors as u64), label, &[errors])
    } else if !success {
        printf_s(&tr("%s failed (Build tab)"), label)
    } else if warnings > 0 {
        printf_su(&ntr("%1$s done: %2$u warning (Build tab)", "%1$s done: %2$u warnings (Build tab)", warnings as u64),
                  label, &[warnings])
    } else {
        printf_s(&tr("%s done"), label)
    };
    notice(app, &msg);
    let result = if success { TASK_RUN_OK } else { TASK_RUN_FAILED };
    let current = {
        let mut st = run_state(app).borrow_mut();
        if st.current.as_ref().is_some_and(|c| Rc::ptr_eq(c, r)) { st.current.take() } else { None }
    };
    tell_then(r, result);
    drop(current);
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
    let regular = vfs_file_test(&pdf, glib::ffi::G_FILE_TEST_IS_REGULAR as c_int);
    (msgs, regular.then_some(pdf))
}

/// The .log of the LaTeX document root was read: its messages, then the end
fn on_log_read(r: &Rc<Run>, root: &[u8], log: Vec<latex_log::Message>, pdf: Option<Vec<u8>>) {
    if r.dead.get() {
        return;
    }
    let dir = dirname(root);
    let mut latex_msgs = Vec::new();
    // Errors first, then warnings and bad boxes, each in log order
    for k in LATEX_MSG_ERROR..=LATEX_MSG_BADBOX {
        for lm in log.iter().filter(|m| m.kind == k) {
            let lm_file = lm.file.as_deref().map(|f| cstring(f).into_bytes());
            let mut text = cstring(&lm.text).into_bytes();
            if let Some(context) = lm.context.as_deref().map(|c| cstring(c).into_bytes()).filter(|c| !c.is_empty()) {
                text.extend_from_slice(" — ".as_bytes());
                text.extend_from_slice(&context);
            }
            let file = match &lm_file {
                None => None,
                Some(f) if !path_is_absolute(f) => Some(canonicalize_filename(f, Some(&dir))),
                Some(f) if !r.remote.get().is_null() => remote_local_path(r.remote.get(), f),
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
                    LATEX_MSG_ERROR => MSG_ERROR,
                    LATEX_MSG_WARNING => MSG_WARNING,
                    _ => MSG_NOTE,
                },
                line: lm.line,
                text,
                file,
                ..Message::default()
            });
        }
    }
    *r.latex_msgs.borrow_mut() = Some(latex_msgs);
    *r.pdf.borrow_mut() = pdf;
    r.log_read.set(true);
    finish_run(r);
}

fn maybe_finish(r: &Rc<Run>) {
    if r.dead.get() || !r.output_done.get() || !r.exited.get() {
        return;
    }
    if let Some(root) = r.def.tex_root.as_ref().filter(|_| !r.stopped.get() && !r.log_read.get()) {
        // Its messages are in the .log (warnings, bad boxes too), read in a worker
        let root = root.to_bytes().to_vec();
        let worker_root = root.clone();
        let handle = gio::spawn_blocking(move || read_log(&worker_root));
        let r = r.clone();
        glib::MainContext::default().spawn_local(async move {
            if let Ok((log, pdf)) = handle.await {
                on_log_read(&r, &root, log, pdf);
            }
        });
        return;
    }
    finish_run(r);
}

/// The end of the output: the last line without a newline
fn end_output(r: &Run) {
    let mut shown = Vec::new();
    let partial = std::mem::take(&mut *r.partial.borrow_mut());
    if !partial.is_empty() {
        take_line(r, &partial, &mut shown);
    }
    page_output(r.page.as_ref(), &shown);
    r.output_done.set(true);
}

/// Output read (any cut): its complete lines taken, the rest kept
fn take_chunk(r: &Run, bytes: &[u8]) {
    let mut shown = Vec::new();
    let mut start = 0;
    while start < bytes.len() {
        let Some(nl) = bytes[start..].iter().position(|&c| c == b'\n').map(|i| start + i) else {
            let long = {
                let mut partial = r.partial.borrow_mut();
                partial.extend_from_slice(&bytes[start..]);
                (partial.len() > MAX_LINE_BYTES).then(|| std::mem::take(&mut *partial))
            };
            if let Some(partial) = long {
                take_line(r, &partial, &mut shown);
            }
            break;
        };
        let partial = std::mem::take(&mut *r.partial.borrow_mut());
        if !partial.is_empty() {
            let mut line = partial;
            line.extend_from_slice(&bytes[start..nl]);
            take_line(r, &line, &mut shown);
        } else {
            take_line(r, &bytes[start..nl], &mut shown);
        }
        start = nl + 1;
    }
    page_output(r.page.as_ref(), &shown);
}

fn on_read(r: Rc<Run>, result: Result<glib::Bytes, glib::Error>) {
    if r.dead.get() {
        return;
    }
    let bytes = result.ok();
    let data: &[u8] = bytes.as_deref().unwrap_or_default();
    if data.is_empty() {
        // The end, or a read error
        end_output(&r);
        maybe_finish(&r);
        return;
    }
    take_chunk(&r, data);
    read_next(r);
}

fn read_next(r: Rc<Run>) {
    let Some(input) = r.input.borrow().clone() else { return };
    let cancellable = r.cancellable.clone();
    input.read_bytes_async(READ_BYTES, glib::Priority::DEFAULT, Some(&cancellable), move |result| on_read(r, result));
}

fn on_exited(r: Rc<Run>) {
    let Some(proc_) = r.proc_.borrow().clone() else { return };
    r.exited.set(true);
    r.success.set(proc_.is_successful());
    r.exit_status.set(if proc_.has_exited() { proc_.exit_status() } else { -1 });
    if let Some(id) = r.kill_id.take() {
        id.remove();
    }
    maybe_finish(&r);
}

/// The editor tabs of the application
fn editor_tabs(app: *mut AppData) -> Vec<*mut EditorTab> {
    let mut out = Vec::new();
    // SAFETY: the application's list of editor tabs
    unsafe {
        let mut l = (*app).editors;
        while !l.is_null() {
            out.push((*l).data.cast());
            l = (*l).next;
        }
    }
    out
}

/// tab edits a file under dir and is not saved
fn unsaved_tab_under(tab: *const EditorTab, dir: &[u8]) -> bool {
    // SAFETY: NULL or a tab of the application, its buffer a live one
    unsafe {
        let Some(t) = tab.as_ref() else { return false };
        if t.path.is_null() || t.buffer.is_null() || t.is_buffer != 0 {
            return false;
        }
        if gtk4::ffi::gtk_text_buffer_get_modified(t.buffer) == 0 {
            return false;
        }
        let p = CStr::from_ptr(t.path).to_bytes();
        p.len() > dir.len() && p.starts_with(dir) && p[dir.len()] == b'/'
    }
}

/// Unsaved editor tabs of files under dir
fn unsaved_under(app: *mut AppData, dir: &[u8]) -> c_uint {
    editor_tabs(app).into_iter().filter(|&t| unsaved_tab_under(t, dir)).count() as c_uint
}

/// Save the edited tabs of files under dir, as Ctrl+S does (a file changed
/// on disk meanwhile asks first) without moving the focus; returns how many
/// were saved
fn save_under(app: *mut AppData, dir: &[u8]) -> c_uint {
    let mut saved = 0;
    // a reload may change the list
    for tab in editor_tabs(app) {
        // The views of a file share its buffer: saved once
        if !editor_tabs(app).contains(&tab) || !unsaved_tab_under(tab, dir) {
            continue;
        }
        // SAFETY: the application's data, one of its tabs (checked above);
        // the error set on failure, freed here
        unsafe {
            if editor_watch_before_save(app, tab) != EDITOR_WATCH_SAVE_OK {
                continue;
            }
            let mut error: *mut glib::ffi::GError = null_mut();
            if editor_tab_write(tab, (*tab).path, &mut error) != 0 {
                gtk4::ffi::gtk_text_buffer_set_modified((*tab).buffer, 0);
                editor_tab_label_update(tab);
                saved += 1;
            } else {
                let error: glib::Error = from_glib_full(error);
                let name = cstr((*tab).name).unwrap_or_default();
                notice(app, &printf_strs(&tr("Cannot save %s: %s"), &[name, error.message().as_bytes()]));
            }
        }
    }
    if saved > 0 {
        // SAFETY: the application's data
        unsafe { app_emit(app, APP_EVENT_FILES_CHANGED) };
    }
    saved
}

/// Stop the running task and leave it: its page says it was stopped
fn drop_current(app: *mut AppData, quiet: bool) {
    let Some(r) = run_state(app).borrow_mut().current.take() else { return };
    r.dead.set(true);
    tell_then(&r, TASK_RUN_FAILED);
    signal_run(&r, true);
    r.cancellable.cancel();
    let remote = r.remote.replace(null());
    if !remote.is_null() {
        // Its calls stop: the reference they held goes
        // SAFETY: the remote task of the run, freed once
        unsafe { task_remote_free(remote) };
        drop(r.remote_hold.take());
    }
    if !quiet {
        page_finish(r.page.as_ref(), false, -1, true, glib::monotonic_time() - r.started, 0, 0);
    }
}

/// The parser of def's output, the tools in dir
fn new_parser(def: &TaskDef, dir: Option<&[u8]>) -> TaskParser {
    let mut parser = TaskParser::new(dir);
    if let Some(matcher) = &def.matcher {
        parser.add_matcher(matcher.to_bytes()); // checked when read
    }
    parser
}

/// A run that did not start: its page says why
fn not_started(page: Option<Widget>, why: &[u8]) {
    let m = Message { text: cstring(why).into_bytes(), ..Message::default() };
    page_add_message(page.as_ref(), &m);
    page_finish(page.as_ref(), false, -1, false, 0, 1, 0);
}

fn new_run(app: *mut AppData, def: &TaskDef, page: Option<Widget>) -> Rc<Run> {
    Rc::new(Run {
        app,
        def: def.clone(),
        proc_: RefCell::new(None),
        input: RefCell::new(None),
        remote: Cell::new(null()),
        remote_hold: RefCell::new(None),
        cancellable: gio::Cancellable::new(),
        parser: RefCell::new(new_parser(def, Some(def.dir.to_bytes()))),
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
        then: Cell::new(None),
        then_data: Cell::new(null_mut()),
    })
}

/// def run here (page: its Build page), or None when it did not start
fn start_local(app: *mut AppData, def: &TaskDef, page: Option<Widget>) -> Option<Rc<Run>> {
    let argv0 = def.argv.first().map_or(&b""[..], |a| a.to_bytes());
    let Some(program) = (!argv0.is_empty()).then(|| glib::find_program_in_path(path_from_bytes(argv0))).flatten() else {
        let msg = printf_s(&tr("%s: program not found (install it or add it to PATH)"), argv0);
        not_started(page, &msg);
        notice(app, &msg);
        return None;
    };

    let mut argv: Vec<std::ffi::OsString> = vec![program.into_os_string()];
    argv.extend(def.argv.iter().skip(1).map(|a| path_from_bytes(a.to_bytes()).into_os_string()));
    let argv: Vec<&std::ffi::OsStr> = argv.iter().map(|a| a.as_os_str()).collect();
    let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::STDIN_PIPE | gio::SubprocessFlags::STDOUT_PIPE
                                                | gio::SubprocessFlags::STDERR_MERGE);
    launcher.set_cwd(path_from_bytes(def.dir.to_bytes()));
    for e in &def.env {
        let e = e.to_bytes();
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
            notice(app, &printf_strs(&tr("%1$s did not start: %2$s"), &[def.label.to_bytes(), error.message().as_bytes()]));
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
    proc_.wait_async(None::<&gio::Cancellable>, move |_| on_exited(waiting));
    read_next(r.clone());
    Some(r)
}

/// The run of the remote machine's calls (data: the run, held by remote_hold)
///
/// # Safety
/// `data` is the run given to task_remote_start(), alive while its calls come.
unsafe fn remote_run<'a>(data: *mut c_void) -> &'a Run {
    &*(data as *const Run)
}

unsafe extern "C" fn on_remote_ready(data: *mut c_void, remote_dir: *const c_char) {
    let r = remote_run(data);
    // The tools write the folders of the machine
    *r.parser.borrow_mut() = new_parser(&r.def, cstr(remote_dir));
}

unsafe extern "C" fn on_remote_output(data: *mut c_void, bytes: *const c_char, len: usize) {
    let chunk: &[u8] = if len == 0 { &[] } else { std::slice::from_raw_parts(bytes.cast(), len) };
    take_chunk(remote_run(data), chunk);
}

unsafe extern "C" fn on_remote_done(data: *mut c_void, status: c_int, error: *const c_char) {
    // Its calls end: the reference they held goes at the end
    let Some(r) = remote_run(data).remote_hold.take() else { return };
    end_output(&r);
    let error = cstr(error);
    if let Some(error) = error {
        // Why it did not run, as the failure's message
        *r.last_line.borrow_mut() = Some(error.to_vec());
    }
    r.exited.set(true);
    r.success.set(error.is_none() && status == 0);
    r.exit_status.set(if error.is_none() { status } else { -1 });
    if let Some(id) = r.kill_id.take() {
        id.remove();
    }
    maybe_finish(&r);
}

static REMOTE_FUNCS: TaskRemoteFuncs =
    TaskRemoteFuncs { ready: Some(on_remote_ready), output: Some(on_remote_output), done: Some(on_remote_done) };

/// def run on the remote machine its folder is on
fn start_remote(app: *mut AppData, def: &TaskDef, page: Option<Widget>) -> Rc<Run> {
    let r = new_run(app, def, page);
    *r.remote_hold.borrow_mut() = Some(r.clone());
    // SAFETY: the run lives while remote_hold holds it, until done or
    // task_remote_free()
    let remote = unsafe { task_remote_start(def, &REMOTE_FUNCS, Rc::as_ptr(&r) as *mut c_void) };
    r.remote.set(remote);
    r
}

/// Run def, a task of the project in folder project; quiet: a LaTeX
/// document saved (nothing else saved first, the Build tab stays behind)
fn start_run(app: *mut AppData, def: &TaskDef, project: &[u8], quiet: bool) {
    drop_current(app, false);
    {
        let mut st = run_state(app).borrow_mut();
        st.last = Some(def.clone());
        st.last_project = Some(project.to_vec());
    }
    // SAFETY: the application's data
    let save_first = unsafe { (*app).settings.task_save_first != 0 };
    let saved = if !quiet && save_first { save_under(app, project) } else { 0 };
    // SAFETY: the application's data
    unsafe { code_diag_set_task(app, &[]) }; // the last task's messages are old now

    // A LaTeX document: its PDF in the preview comes first
    let page = page_begin(app, def, !quiet && def.tex_root.is_none());
    let r = if vfs_is_remote(def.dir.to_bytes()) { Some(start_remote(app, def, page)) } else { start_local(app, def, page) };
    let Some(r) = r else {
        tell_pending(app, TASK_RUN_FAILED);
        return;
    };
    r.quiet.set(quiet);
    {
        let mut st = run_state(app).borrow_mut();
        if !quiet {
            r.then.set(st.then.take());
            r.then_data.set(st.then_data);
        }
        st.current = Some(r);
    }

    let unsaved = unsaved_under(app, project);
    let label = def.label.to_bytes();
    let msg = if unsaved > 0 {
        printf_su(&ntr("Running %1$s… (%2$u unsaved file)", "Running %1$s… (%2$u unsaved files)", unsaved as u64),
                  label, &[unsaved])
    } else if saved > 0 {
        printf_su(&ntr("Running %1$s… (%2$u file saved)", "Running %1$s… (%2$u files saved)", saved as u64), label,
                  &[saved])
    } else {
        printf_s(&tr("Running %s…"), label)
    };
    notice(app, &msg);
}

/// Ctrl+F7: stop the running task (and what it started); FALSE when none runs
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn task_run_stop(app: *mut AppData) -> Gboolean {
    if !has_state(app) {
        return 0;
    }
    let Some(r) = run_state(app).borrow().current.clone() else { return 0 };
    if r.stopped.get() {
        signal_run(&r, true);
        return 1;
    }
    r.stopped.set(true);
    signal_run(&r, false);
    if r.kill_id.borrow().is_none() {
        let weak = Rc::downgrade(&r);
        let id = glib::timeout_add_local_once(Duration::from_millis(STOP_GRACE_MS), move || {
            if let Some(r) = weak.upgrade() {
                r.kill_id.take(); // removed when this returns
                signal_run(&r, true);
            }
        });
        *r.kill_id.borrow_mut() = Some(id);
    }
    1
}

/// Shift+F7 chose def among the tasks of project: kept as its choice (also
/// for the next sessions), then run
fn run_chosen(app: *mut AppData, def: &TaskDef, project: &[u8]) {
    let saved = {
        let mut st = run_state(app).borrow_mut();
        st.chosen.insert(project.to_vec(), def.clone());
        task_choice_save(&task_choice_path(), &st.chosen)
    };
    if let Err(error) = saved {
        eprintln!("[ Task choice not saved: {} ]", error.message());
    }
    start_run(app, def, project, false);
}
