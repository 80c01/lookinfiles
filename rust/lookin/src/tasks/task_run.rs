//! Build and test tasks run from the keyboard (src/tasks/task_run.h): F7
//! runs the task chosen last in the project of the focused editor tab, else
//! of the explorer's folder (at first its default one), Shift+F7 chooses one
//! in a list, Ctrl+F7 stops it. The output is read as it comes, its messages
//! listed in the Build page (task_page); F8 / Shift+F8 go to the next /
//! previous one. One task runs at a time: a new one stops the one running.
//! On a remote machine the task runs there (task_remote). From a .tex file,
//! the LaTeX tasks of its document come first (task_latex): its messages are
//! read from its .log, its PDF shown in the preview.
//!
//! Written on the C API of GLib and GIO, as the C was.

use crate::editor::editor::editor_tab_write;
use crate::editor::editor_modes::editor_tab_label_update;
use crate::latex::latex_build::latex_build_show_built;
use crate::editor::editor_watch::{editor_watch_before_save, EDITOR_WATCH_SAVE_OK};
use crate::code::code_diag::{code_diag_entry_free, code_diag_set_task, CodeDiagEntry};
use crate::code::lsp_protocol::LspDiagnostic;
use crate::core::app_events::{app_emit, app_notice};
use crate::core::app_types::{AppData, EditorTab};
use crate::core::vfs::{vfs_exec, vfs_file_get_contents, vfs_file_test, vfs_is_remote};
use crate::gettext::{ntr, tr};
use crate::latex::latex_log::{latex_log_parse, LatexMessage};
use crate::tasks::task_choice::{task_choice_load, task_choice_path, task_choice_save};
use crate::tasks::task_def::{task_def_copy, task_def_equal, task_def_free, TaskDef};
use crate::tasks::task_detect::{task_detect, task_detect_project_dir};
use crate::tasks::task_latex::{task_latex_output, task_latex_root, task_latex_tasks};
use crate::tasks::task_page::{task_page_add_message, task_page_append_output, task_page_begin, task_page_finish,
                              task_page_present, task_page_set_actions};
use crate::tasks::task_parse::{task_parse_clean_line, task_parser_add_matcher, task_parser_feed, task_parser_finish,
                               task_parser_free, task_parser_messages, task_parser_new, TaskMessage, TaskParser,
                               MSG_ERROR, MSG_NOTE, MSG_WARNING};
use crate::tasks::task_picker::task_picker_show;
use crate::tasks::task_remote::{task_remote_free, task_remote_local_path, task_remote_start, task_remote_stop,
                                TaskRemote, TaskRemoteFuncs};
use crate::widgets::focus_route::{focus_route_get, FocusInfo, FOCUS_AREA_EDITOR};
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};
use crate::core::app_events::APP_EVENT_FILES_CHANGED;

#[path = "task_run_find.rs"]
mod find;
pub use find::{task_run_again, task_run_build_then, task_run_choose, task_run_free, task_run_latex_saved};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
type CPtrArray = crate::glib::GPtrArray;

/// Output read at a time
const READ_BYTES: usize = 65536;
/// A line longer than this is cut (minified output)
const MAX_LINE_BYTES: usize = 65536;
/// A stopped task that is still there after this is killed
const STOP_GRACE_MS: c_uint = 3000;
/// Log of a LaTeX document read at most
const LOG_MAX_BYTES: u64 = 16 * 1024 * 1024;

// AppEvent
// LspSeverity
const LSP_SEVERITY_ERROR: c_int = 1;
const LSP_SEVERITY_WARNING: c_int = 2;
const LSP_SEVERITY_INFO: c_int = 3;
// LatexMsgKind
const LATEX_MSG_ERROR: c_int = 0;
const LATEX_MSG_WARNING: c_int = 1;
const LATEX_MSG_BADBOX: c_int = 2;

/// TaskRunResult
pub const TASK_RUN_NO_TASK: c_int = 0;
pub const TASK_RUN_OK: c_int = 1;
pub const TASK_RUN_FAILED: c_int = 2;

/// TaskRunDoneFunc: how a build asked by task_run_build_then() went
pub type TaskRunDoneFunc = Option<unsafe extern "C" fn(app: *mut AppData, result: c_int, data: *mut c_void)>;

struct Run {
    refs: c_int,
    app: *mut AppData,
    def: *mut TaskDef,
    /// here, or NULL
    proc_: *mut gio::GSubprocess,
    /// on a remote machine, or NULL
    remote: *const TaskRemote,
    in_: *mut gio::GInputStream,
    cancellable: *mut gio::GCancellable,
    parser: *mut TaskParser,
    /// the Build page written to (owned ref), or NULL
    page: *mut Widget,
    /// the line being read
    partial: Vec<u8>,
    /// the last line of output that was not empty
    last_line: *mut c_char,
    started: i64,
    kill_id: c_uint,
    output_done: bool,
    exited: bool,
    /// once exited
    success: bool,
    /// once exited: -1 when unknown
    exit_status: c_int,
    /// by the user
    stopped: bool,
    /// a LaTeX document saved: the Build tab stays behind
    quiet: bool,
    /// LaTeX: its .log was read
    log_read: bool,
    /// LaTeX: the messages of its .log (TaskMessage*, files here), or NULL
    latex_msgs: *mut gffi::GPtrArray,
    /// LaTeX: its PDF, when there is one
    pdf: *mut c_char,
    /// replaced by another run, or the application quits
    dead: bool,
    /// told how it ended (task_run_build_then()), or NULL
    then: TaskRunDoneFunc,
    then_data: *mut c_void,
}

struct TaskRun {
    /// project folder -> TaskDef* chosen last there
    chosen: *mut gffi::GHashTable,
    /// the task run last (Run Again)
    last: *mut TaskDef,
    /// "no LaTeX compiler" said once
    told_no_tex: bool,
    /// its project's folder
    last_project: *mut c_char,
    /// the task running, or NULL
    current: *mut Run,
    /// task_run_build_then(): for the next run started
    then: TaskRunDoneFunc,
    then_data: *mut c_void,
    /// the search for the project's tasks, or NULL
    finding: *mut gio::GCancellable,
}

unsafe fn run_state(app: *mut AppData) -> *mut TaskRun {
    if (*app).task_run.is_null() {
        let path = task_choice_path();
        // the choices of the last sessions
        let st = Box::new(TaskRun { chosen: task_choice_load(path).cast(), last: null_mut(), told_no_tex: false,
                                    last_project: null_mut(), current: null_mut(), then: None,
                                    then_data: null_mut(), finding: null_mut() });
        gffi::g_free(path.cast());
        (*app).task_run = Box::into_raw(st).cast();
    }
    (*app).task_run.cast()
}

unsafe fn notice(app: *mut AppData, text: *const c_char) {
    app_notice(app, text, 0);
}

/// Tell the one waiting for r (task_run_build_then()), once
unsafe fn tell_then(r: *mut Run, result: c_int) {
    let Some(then) = (*r).then.take() else { return };
    then((*r).app, result, (*r).then_data);
}

/// Tell the one waiting for a run that did not start
unsafe fn tell_pending(app: *mut AppData, result: c_int) {
    let st: *mut TaskRun = (*app).task_run.cast();
    if st.is_null() {
        return;
    }
    let Some(then) = (*st).then.take() else { return };
    then(app, result, (*st).then_data);
}

// ---------------------------------------------------------------------------
// A run
// ---------------------------------------------------------------------------

unsafe fn run_ref(r: *mut Run) -> *mut Run {
    (*r).refs += 1;
    r
}

unsafe fn clear_object<T>(p: &mut *mut T) {
    if !p.is_null() {
        gobject::g_object_unref((*p).cast());
        *p = null_mut();
    }
}

unsafe fn run_unref(r: *mut Run) {
    (*r).refs -= 1;
    if (*r).refs > 0 {
        return;
    }
    let mut r = Box::from_raw(r);
    if r.kill_id != 0 {
        gffi::g_source_remove(r.kill_id);
    }
    task_def_free(r.def);
    clear_object(&mut r.proc_);
    if !r.remote.is_null() {
        task_remote_free(r.remote);
    }
    clear_object(&mut r.in_);
    clear_object(&mut r.cancellable);
    task_parser_free(r.parser);
    clear_object(&mut r.page);
    gffi::g_free(r.last_line.cast());
    if !r.latex_msgs.is_null() {
        gffi::g_ptr_array_unref(r.latex_msgs);
    }
    gffi::g_free(r.pdf.cast());
}

/// Send a signal to the task and what it started (its process group)
unsafe fn signal_run(r: *mut Run, kill_now: bool) {
    if (*r).exited {
        return;
    }
    if !(*r).remote.is_null() {
        task_remote_stop((*r).remote, kill_now as Gboolean);
        return;
    }
    if (*r).proc_.is_null() {
        return;
    }
    #[cfg(unix)]
    {
        let id = gio::g_subprocess_get_identifier((*r).proc_);
        let pid = if id.is_null() { 0 } else { gffi::g_ascii_strtoll(id, null_mut(), 10) as libc::pid_t };
        if pid > 0 && libc::kill(-pid, if kill_now { libc::SIGKILL } else { libc::SIGTERM }) == 0 {
            return;
        }
        if kill_now {
            gio::g_subprocess_force_exit((*r).proc_);
        } else {
            gio::g_subprocess_send_signal((*r).proc_, libc::SIGTERM);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = kill_now;
        gio::g_subprocess_force_exit((*r).proc_);
    }
}

unsafe extern "C" fn on_kill_timeout(data: *mut c_void) -> Gboolean {
    let r = data as *mut Run;
    (*r).kill_id = 0;
    signal_run(r, true);
    gffi::G_SOURCE_REMOVE
}

const NO_MESSAGE: TaskMessage =
    TaskMessage { kind: MSG_ERROR, file: null_mut(), line: 0, column: 0, text: null_mut(), output_line: 0 };

/// m as seen here: on a remote machine, its file (a folder of the machine)
/// where the machine is seen, or in the text when it is outside; *out holds
/// the strings to free (task_message_clear())
unsafe fn message_here(r: *mut Run, m: *const TaskMessage, out: &mut TaskMessage) -> *const TaskMessage {
    *out = NO_MESSAGE;
    if (*r).remote.is_null() || (*m).file.is_null() {
        return m;
    }
    let m = &*m;
    *out = TaskMessage { kind: m.kind, file: null_mut(), line: m.line, column: m.column, text: null_mut(),
                         output_line: m.output_line };
    out.file = task_remote_local_path((*r).remote, m.file);
    out.text = if !out.file.is_null() {
        gffi::g_strdup(m.text)
    } else if m.line > 0 {
        gffi::g_strdup_printf(c"%s:%d: %s".as_ptr(), m.file, m.line, m.text)
    } else {
        gffi::g_strdup_printf(c"%s: %s".as_ptr(), m.file, m.text)
    };
    out
}

unsafe fn task_message_clear(m: &mut TaskMessage) {
    gffi::g_free(m.file.cast());
    gffi::g_free(m.text.cast());
}

unsafe extern "C" fn task_message_free(p: *mut c_void) {
    task_message_clear(&mut *(p as *mut TaskMessage));
    gffi::g_free(p);
}

unsafe fn messages(p: *const TaskParser) -> &'static [*mut TaskMessage] {
    crate::glib::ptr_array_items::<TaskMessage>(task_parser_messages(p))
}

unsafe fn g_items<'a, T>(a: *const gffi::GPtrArray) -> &'a [*mut T] {
    crate::glib::ptr_array_items::<T>(a as *const CPtrArray)
}

/// The page shows the messages the parser added since it had shown
/// `before` of them
unsafe fn show_new_messages(r: *mut Run, before: usize) {
    for &m in messages((*r).parser).iter().skip(before) {
        let mut here = NO_MESSAGE;
        task_page_add_message((*r).page, message_here(r, m, &mut here));
        task_message_clear(&mut here);
    }
}

/// A complete line of output (without its newline) into the parser and the
/// page's text
unsafe fn take_line(r: *mut Run, line: &[u8], shown: &mut Vec<u8>) {
    let raw = gffi::g_strndup(line.as_ptr().cast(), line.len());
    let before = messages((*r).parser).len();
    task_parser_feed((*r).parser, raw);
    // LaTeX: the messages come from its .log, at the end
    if (*(*r).def).tex_root.is_null() {
        show_new_messages(r, before);
    }
    let clean = task_parse_clean_line(raw);
    shown.extend_from_slice(CStr::from_ptr(clean).to_bytes());
    shown.push(b'\n');
    if *clean != 0 {
        gffi::g_free((*r).last_line.cast());
        (*r).last_line = gffi::g_strchomp(gffi::g_strchug(gffi::g_strdup(clean)));
    }
    gffi::g_free(clean.cast());
    gffi::g_free(raw.cast());
}

/// The messages of r with a file go to the diagnostics: underlined in the
/// editor tabs, listed in the Problems tab, until the next task
unsafe fn publish_diagnostics(r: *mut Run, msgs: &[*mut TaskMessage], local: bool) {
    let entries = gffi::g_ptr_array_new_with_free_func(Some(entry_free));
    let def = &*(*r).def;
    let source = gffi::g_path_get_basename(if def.shell != 0 { c"sh".as_ptr() } else { *def.argv });
    for &msg in msgs {
        let mut here = NO_MESSAGE;
        let m = if local { msg as *const TaskMessage } else { message_here(r, msg, &mut here) };
        let m = &*m;
        if m.file.is_null() || m.line <= 0 {
            task_message_clear(&mut here);
            continue;
        }
        let e = gffi::g_malloc0(std::mem::size_of::<CodeDiagEntry>()) as *mut CodeDiagEntry;
        (*e).path = gffi::g_strdup(m.file);
        let line = m.line - 1;
        let column = (m.column - 1).max(0);
        (*e).diag = LspDiagnostic {
            line,
            column,
            end_line: line,
            end_column: column,
            severity: match m.kind {
                MSG_ERROR => LSP_SEVERITY_ERROR,
                MSG_WARNING => LSP_SEVERITY_WARNING,
                _ => LSP_SEVERITY_INFO,
            },
            message: gffi::g_strdup(m.text),
            source: gffi::g_strdup(source),
        };
        gffi::g_ptr_array_add(entries, e.cast());
        task_message_clear(&mut here);
    }
    code_diag_set_task((*r).app, entries);
    gffi::g_ptr_array_unref(entries);
    gffi::g_free(source.cast());
}

unsafe extern "C" fn entry_free(p: *mut c_void) {
    code_diag_entry_free(p.cast());
}

unsafe fn count_kind(msgs: &[*mut TaskMessage], kind: c_int) -> c_uint {
    msgs.iter().filter(|&&m| (*m).kind == kind).count() as c_uint
}

unsafe fn finish_run(r: *mut Run) {
    let app = (*r).app;
    let st = run_state(app);
    let before = messages((*r).parser).len();
    task_parser_finish((*r).parser);
    let msgs: &[*mut TaskMessage] = if !(*r).latex_msgs.is_null() {
        let msgs = g_items::<TaskMessage>((*r).latex_msgs);
        for &m in msgs {
            task_page_add_message((*r).page, m);
        }
        msgs
    } else {
        show_new_messages(r, before);
        messages((*r).parser)
    };

    let success = !(*r).stopped && (*r).success;
    let status = if !(*r).stopped { (*r).exit_status } else { -1 };
    let mut errors = count_kind(msgs, MSG_ERROR);
    let warnings = count_kind(msgs, MSG_WARNING);
    // A failure with no message: its last line says why
    if !success && !(*r).stopped && errors == 0 && !(*r).last_line.is_null() {
        let m = TaskMessage { text: (*r).last_line, ..NO_MESSAGE };
        task_page_add_message((*r).page, &m);
        errors = 1;
    }
    let usec = gffi::g_get_monotonic_time() - (*r).started;
    task_page_finish((*r).page, success as Gboolean, status, (*r).stopped as Gboolean, usec, errors, warnings);
    publish_diagnostics(r, msgs, !(*r).latex_msgs.is_null());
    let def = &*(*r).def;
    // LaTeX: its PDF in the preview, else the Build tab says why
    if !def.tex_root.is_null() && !(*r).stopped {
        if !(*r).pdf.is_null() {
            latex_build_show_built(app, (*r).pdf);
        } else {
            task_page_present((*r).page);
        }
    }

    let msg = if (*r).stopped {
        gffi::g_strdup_printf(tr("%s stopped").as_ptr(), def.label)
    } else if errors > 0 && !success {
        gffi::g_strdup_printf(ntr("%1$s: %2$u error (Build tab)", "%1$s: %2$u errors (Build tab)", errors as u64)
                                  .as_ptr(),
                              def.label, errors)
    } else if !success {
        gffi::g_strdup_printf(tr("%s failed (Build tab)").as_ptr(), def.label)
    } else if warnings > 0 {
        gffi::g_strdup_printf(ntr("%1$s done: %2$u warning (Build tab)", "%1$s done: %2$u warnings (Build tab)",
                                  warnings as u64)
                                  .as_ptr(),
                              def.label, warnings)
    } else {
        gffi::g_strdup_printf(tr("%s done").as_ptr(), def.label)
    };
    notice(app, msg);
    gffi::g_free(msg.cast());
    let result = if success { TASK_RUN_OK } else { TASK_RUN_FAILED };
    if (*st).current == r {
        (*st).current = null_mut();
        tell_then(r, result);
        run_unref(r);
    } else {
        tell_then(r, result);
    }
}

struct LogJob {
    /// a reference
    r: *mut Run,
    root: *mut c_char,
    /// LatexMessage* of the log
    msgs: *mut CPtrArray,
    /// when it exists
    pdf: *mut c_char,
}

unsafe extern "C" fn log_job_free(data: *mut c_void) {
    let job = Box::from_raw(data as *mut LogJob);
    gffi::g_free(job.root.cast());
    if !job.msgs.is_null() {
        gffi::g_ptr_array_unref(job.msgs.cast());
    }
    gffi::g_free(job.pdf.cast());
}

unsafe extern "C" fn log_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                _cancellable: *mut gio::GCancellable) {
    let job = &mut *(data as *mut LogJob);
    let log_path = task_latex_output(job.root, c".log".as_ptr());
    let mut log: *mut c_char = null_mut();
    let mut len: usize = 0;
    if vfs_file_get_contents(log_path, LOG_MAX_BYTES, &mut log, &mut len, null_mut()) != 0 {
        // Logs of 8-bit input files are not UTF-8
        let valid = gffi::g_utf8_make_valid(log, len as isize);
        job.msgs = latex_log_parse(valid, -1);
        gffi::g_free(valid.cast());
        gffi::g_free(log.cast());
    }
    gffi::g_free(log_path.cast());
    job.pdf = task_latex_output(job.root, c".pdf".as_ptr());
    if vfs_file_test(job.pdf, gffi::G_FILE_TEST_IS_REGULAR as c_int) == 0 {
        gffi::g_free(job.pdf.cast());
        job.pdf = null_mut();
    }
    gio::g_task_return_boolean(task, 1);
}

unsafe extern "C" fn on_log_read(_source: *mut gobject::GObject, result: *mut gio::GAsyncResult, _data: *mut c_void) {
    let job = &mut *(gio::g_task_get_task_data(result.cast()) as *mut LogJob);
    let r = job.r;
    if !(*r).dead {
        let dir = gffi::g_path_get_dirname(job.root);
        (*r).latex_msgs = gffi::g_ptr_array_new_with_free_func(Some(task_message_free));
        // Errors first, then warnings and bad boxes, each in log order
        let lms = crate::glib::ptr_array_items::<LatexMessage>(job.msgs);
        for k in LATEX_MSG_ERROR..=LATEX_MSG_BADBOX {
            if job.msgs.is_null() {
                break;
            }
            for &lm in lms {
                let lm = &*lm;
                if lm.kind != k {
                    continue;
                }
                let m = gffi::g_malloc0(std::mem::size_of::<TaskMessage>()) as *mut TaskMessage;
                (*m).kind = match lm.kind {
                    LATEX_MSG_ERROR => MSG_ERROR,
                    LATEX_MSG_WARNING => MSG_WARNING,
                    _ => MSG_NOTE,
                };
                (*m).line = lm.line;
                let file = if lm.file.is_null() {
                    null_mut()
                } else if gffi::g_path_is_absolute(lm.file) == 0 {
                    gffi::g_canonicalize_filename(lm.file, dir)
                } else if !(*r).remote.is_null() {
                    task_remote_local_path((*r).remote, lm.file)
                } else {
                    gffi::g_strdup(lm.file)
                };
                let text = if !lm.context.is_null() && *lm.context != 0 {
                    gffi::g_strdup_printf(c"%s — %s".as_ptr(), lm.text, lm.context)
                } else {
                    gffi::g_strdup(lm.text)
                };
                if file.is_null() && !lm.file.is_null() {
                    // A file of the machine not seen here: named in the text
                    (*m).text = gffi::g_strdup_printf(c"%s:%d: %s".as_ptr(), lm.file, lm.line, text);
                    gffi::g_free(text.cast());
                } else {
                    (*m).text = text;
                }
                (*m).file = file;
                gffi::g_ptr_array_add((*r).latex_msgs, m.cast());
            }
        }
        gffi::g_free(dir.cast());
        (*r).pdf = std::mem::replace(&mut job.pdf, null_mut());
        (*r).log_read = true;
        finish_run(r);
    }
    run_unref(r);
}

unsafe fn maybe_finish(r: *mut Run) {
    if (*r).dead || !(*r).output_done || !(*r).exited {
        return;
    }
    if !(*(*r).def).tex_root.is_null() && !(*r).stopped && !(*r).log_read {
        // Its messages are in the .log (warnings, bad boxes too), read in a worker
        let job = Box::into_raw(Box::new(LogJob { r: run_ref(r), root: gffi::g_strdup((*(*r).def).tex_root),
                                                  msgs: null_mut(), pdf: null_mut() }));
        let task = gio::g_task_new(null_mut(), null_mut(), Some(on_log_read), null_mut());
        gio::g_task_set_task_data(task, job.cast(), Some(log_job_free));
        gio::g_task_run_in_thread(task, Some(log_thread));
        gobject::g_object_unref(task.cast());
        return;
    }
    finish_run(r);
}

/// The page's output: shown as a C string
unsafe fn append_output(r: *mut Run, shown: Vec<u8>) {
    let text = crate::glib::cstring(&shown);
    task_page_append_output((*r).page, text.as_ptr());
}

/// The end of the output: the last line without a newline
unsafe fn end_output(r: *mut Run) {
    let mut shown = Vec::new();
    if !(*r).partial.is_empty() {
        let partial = std::mem::take(&mut (*r).partial);
        take_line(r, &partial, &mut shown);
    }
    (*r).partial.clear();
    append_output(r, shown);
    (*r).output_done = true;
}

/// Output read (any cut): its complete lines taken, the rest kept
unsafe fn take_chunk(r: *mut Run, bytes: &[u8]) {
    let mut shown = Vec::new();
    let mut start = 0;
    while start < bytes.len() {
        let Some(nl) = bytes[start..].iter().position(|&c| c == b'\n').map(|i| start + i) else {
            (*r).partial.extend_from_slice(&bytes[start..]);
            if (*r).partial.len() > MAX_LINE_BYTES {
                let partial = std::mem::take(&mut (*r).partial);
                take_line(r, &partial, &mut shown);
            }
            break;
        };
        if !(*r).partial.is_empty() {
            (*r).partial.extend_from_slice(&bytes[start..nl]);
            let partial = std::mem::take(&mut (*r).partial);
            take_line(r, &partial, &mut shown);
        } else {
            take_line(r, &bytes[start..nl], &mut shown);
        }
        start = nl + 1;
    }
    append_output(r, shown);
}

unsafe extern "C" fn on_read(source: *mut gobject::GObject, result: *mut gio::GAsyncResult, data: *mut c_void) {
    let r = data as *mut Run;
    let bytes = gio::g_input_stream_read_bytes_finish(source.cast(), result, null_mut());
    if (*r).dead {
        if !bytes.is_null() {
            gffi::g_bytes_unref(bytes);
        }
        run_unref(r);
        return;
    }
    let mut len: usize = 0;
    let data_bytes = if bytes.is_null() { null() } else { gffi::g_bytes_get_data(bytes, &mut len) };
    if len == 0 {
        // The end, or a read error
        if !bytes.is_null() {
            gffi::g_bytes_unref(bytes);
        }
        end_output(r);
        maybe_finish(r);
        run_unref(r);
        return;
    }
    take_chunk(r, std::slice::from_raw_parts(data_bytes.cast(), len));
    gffi::g_bytes_unref(bytes);
    read_next(r);
}

unsafe fn read_next(r: *mut Run) {
    gio::g_input_stream_read_bytes_async((*r).in_, READ_BYTES, gffi::G_PRIORITY_DEFAULT, (*r).cancellable,
                                         Some(on_read), r.cast());
}

unsafe extern "C" fn on_exited(source: *mut gobject::GObject, result: *mut gio::GAsyncResult, data: *mut c_void) {
    let r = data as *mut Run;
    gio::g_subprocess_wait_finish(source.cast(), result, null_mut());
    (*r).exited = true;
    (*r).success = gio::g_subprocess_get_successful((*r).proc_) != 0;
    (*r).exit_status = if gio::g_subprocess_get_if_exited((*r).proc_) != 0 {
        gio::g_subprocess_get_exit_status((*r).proc_)
    } else {
        -1
    };
    if (*r).kill_id != 0 {
        gffi::g_source_remove((*r).kill_id);
        (*r).kill_id = 0;
    }
    maybe_finish(r);
    run_unref(r);
}

/// The task leads a process group of its own, so that Stop reaches the
/// compilers and tests it started
#[cfg(unix)]
unsafe extern "C" fn child_setup(_data: *mut c_void) {
    libc::setpgid(0, 0);
}

/// tab edits a file under dir and is not saved
unsafe fn unsaved_tab_under(tab: *const EditorTab, dir: *const c_char) -> bool {
    let Some(t) = tab.as_ref() else { return false };
    if t.path.is_null() || t.buffer.is_null() || t.is_buffer != 0 {
        return false;
    }
    if gtk::gtk_text_buffer_get_modified(t.buffer) == 0 {
        return false;
    }
    let d = CStr::from_ptr(dir).to_bytes();
    let p = CStr::from_ptr(t.path).to_bytes();
    p.len() > d.len() && p.starts_with(d) && p[d.len()] == b'/'
}

unsafe fn glist_items(mut l: *mut gffi::GList) -> Vec<*mut c_void> {
    let mut out = Vec::new();
    while !l.is_null() {
        out.push((*l).data);
        l = (*l).next;
    }
    out
}

/// Unsaved editor tabs of files under dir
unsafe fn unsaved_under(app: *mut AppData, dir: *const c_char) -> c_uint {
    glist_items((*app).editors).into_iter().filter(|&t| unsaved_tab_under(t.cast(), dir)).count() as c_uint
}

/// Save the edited tabs of files under dir, as Ctrl+S does (a file changed
/// on disk meanwhile asks first) without moving the focus; returns how many
/// were saved
unsafe fn save_under(app: *mut AppData, dir: *const c_char) -> c_uint {
    let mut saved = 0;
    // a reload may change the list
    for tab in glist_items((*app).editors) {
        let tab = tab as *mut EditorTab;
        // The views of a file share its buffer: saved once
        if gffi::g_list_find((*app).editors, tab.cast()).is_null() || !unsaved_tab_under(tab, dir) {
            continue;
        }
        if editor_watch_before_save(app, tab) != EDITOR_WATCH_SAVE_OK {
            continue;
        }
        let mut error: *mut gffi::GError = null_mut();
        if editor_tab_write(tab, (*tab).path, &mut error) != 0 {
            gtk::gtk_text_buffer_set_modified((*tab).buffer, 0);
            editor_tab_label_update(tab);
            saved += 1;
        } else {
            let msg = gffi::g_strdup_printf(tr("Cannot save %s: %s").as_ptr(), (*tab).name, (*error).message);
            notice(app, msg);
            gffi::g_free(msg.cast());
            gffi::g_error_free(error);
        }
    }
    if saved > 0 {
        app_emit(app, APP_EVENT_FILES_CHANGED);
    }
    saved
}

/// Stop the running task and leave it: its page says it was stopped
unsafe fn drop_current(app: *mut AppData, quiet: bool) {
    let st = run_state(app);
    let r = (*st).current;
    if r.is_null() {
        return;
    }
    (*st).current = null_mut();
    (*r).dead = true;
    tell_then(r, TASK_RUN_FAILED);
    signal_run(r, true);
    gio::g_cancellable_cancel((*r).cancellable);
    if !(*r).remote.is_null() {
        // Its calls stop: the reference they held goes
        task_remote_free((*r).remote);
        (*r).remote = null();
        run_unref(r);
    }
    if !quiet {
        task_page_finish((*r).page, 0, -1, 1, gffi::g_get_monotonic_time() - (*r).started, 0, 0);
    }
    run_unref(r);
}

/// The parser of def's output, the tools in dir
unsafe fn new_parser(def: *const TaskDef, dir: *const c_char) -> *mut TaskParser {
    let parser = task_parser_new(dir);
    if !(*def).matcher.is_null() {
        task_parser_add_matcher(parser, (*def).matcher); // checked when read
    }
    parser
}

/// A run that did not start: its page says why
unsafe fn not_started(page: *mut Widget, why: *mut c_char) {
    if page.is_null() {
        return;
    }
    let m = TaskMessage { text: why, ..NO_MESSAGE };
    task_page_add_message(page, &m);
    task_page_finish(page, 0, -1, 0, 0, 1, 0);
    gobject::g_object_unref(page.cast());
}

unsafe fn new_run(app: *mut AppData, def: *const TaskDef, page: *mut Widget, refs: c_int) -> *mut Run {
    Box::into_raw(Box::new(Run {
        refs,
        app,
        def: task_def_copy(def),
        proc_: null_mut(),
        remote: null(),
        in_: null_mut(),
        cancellable: gio::g_cancellable_new(),
        parser: new_parser(def, (*def).dir),
        page,
        partial: Vec::new(),
        last_line: null_mut(),
        started: gffi::g_get_monotonic_time(),
        kill_id: 0,
        output_done: false,
        exited: false,
        success: false,
        exit_status: 0,
        stopped: false,
        quiet: false,
        log_read: false,
        latex_msgs: null_mut(),
        pdf: null_mut(),
        dead: false,
        then: None,
        then_data: null_mut(),
    }))
}

/// def run here (page: its Build page, taken), or NULL when it did not start
unsafe fn start_local(app: *mut AppData, def: *const TaskDef, page: *mut Widget) -> *mut Run {
    let d = &*def;
    let program = gffi::g_find_program_in_path(*d.argv);
    if program.is_null() {
        let msg = gffi::g_strdup_printf(tr("%s: program not found (install it or add it to PATH)").as_ptr(), *d.argv);
        not_started(page, msg);
        notice(app, msg);
        gffi::g_free(msg.cast());
        return null_mut();
    }

    let mut argv: Vec<*const c_char> = vec![program];
    let mut a = d.argv.add(1);
    while !(*a).is_null() {
        argv.push(*a);
        a = a.add(1);
    }
    argv.push(null());
    let launcher = gio::g_subprocess_launcher_new(gio::G_SUBPROCESS_FLAGS_STDIN_PIPE
                                                  | gio::G_SUBPROCESS_FLAGS_STDOUT_PIPE
                                                  | gio::G_SUBPROCESS_FLAGS_STDERR_MERGE);
    gio::g_subprocess_launcher_set_cwd(launcher, d.dir);
    let mut e = d.env;
    while !e.is_null() && !(*e).is_null() {
        let kv = gffi::g_strsplit(*e, c"=".as_ptr(), 2);
        if !(*kv).is_null() && !(*kv.add(1)).is_null() {
            gio::g_subprocess_launcher_setenv(launcher, *kv, *kv.add(1), 1);
        }
        gffi::g_strfreev(kv);
        e = e.add(1);
    }
    #[cfg(unix)]
    gio::g_subprocess_launcher_set_child_setup(launcher, Some(child_setup), null_mut(), None);
    let mut error: *mut gffi::GError = null_mut();
    let proc_ = gio::g_subprocess_launcher_spawnv(launcher, argv.as_ptr(), &mut error);
    gobject::g_object_unref(launcher.cast());
    gffi::g_free(program.cast());
    if proc_.is_null() {
        not_started(page, (*error).message);
        let msg = gffi::g_strdup_printf(tr("%1$s did not start: %2$s").as_ptr(), d.label, (*error).message);
        notice(app, msg);
        gffi::g_free(msg.cast());
        gffi::g_error_free(error);
        return null_mut();
    }
    // No input: a question asked would wait forever
    gio::g_output_stream_close(gio::g_subprocess_get_stdin_pipe(proc_), null_mut(), null_mut());

    let r = new_run(app, def, page, 1); // st->current
    (*r).proc_ = proc_;
    (*r).in_ = gobject::g_object_ref(gio::g_subprocess_get_stdout_pipe(proc_).cast()).cast();
    gio::g_subprocess_wait_async(proc_, null_mut(), Some(on_exited), run_ref(r).cast());
    run_ref(r);
    read_next(r);
    r
}

unsafe extern "C" fn on_remote_ready(data: *mut c_void, remote_dir: *const c_char) {
    let r = data as *mut Run;
    // The tools write the folders of the machine
    task_parser_free((*r).parser);
    (*r).parser = new_parser((*r).def, remote_dir);
}

unsafe extern "C" fn on_remote_output(data: *mut c_void, bytes: *const c_char, len: usize) {
    let chunk: &[u8] = if len == 0 { &[] } else { std::slice::from_raw_parts(bytes.cast(), len) };
    take_chunk(data.cast(), chunk);
}

unsafe extern "C" fn on_remote_done(data: *mut c_void, status: c_int, error: *const c_char) {
    let r = data as *mut Run;
    end_output(r);
    if !error.is_null() {
        // Why it did not run, as the failure's message
        gffi::g_free((*r).last_line.cast());
        (*r).last_line = gffi::g_strdup(error);
    }
    (*r).exited = true;
    (*r).success = error.is_null() && status == 0;
    (*r).exit_status = if error.is_null() { status } else { -1 };
    if (*r).kill_id != 0 {
        gffi::g_source_remove((*r).kill_id);
        (*r).kill_id = 0;
    }
    maybe_finish(r);
    run_unref(r); // its calls' reference
}

static REMOTE_FUNCS: TaskRemoteFuncs =
    TaskRemoteFuncs { ready: Some(on_remote_ready), output: Some(on_remote_output), done: Some(on_remote_done) };

/// def run on the remote machine its folder is on (page: taken)
unsafe fn start_remote(app: *mut AppData, def: *const TaskDef, page: *mut Widget) -> *mut Run {
    let r = new_run(app, def, page, 2); // st->current and the calls of r->remote
    (*r).remote = task_remote_start(def, &REMOTE_FUNCS, r.cast());
    r
}

/// Run def, a task of the project in folder project; quiet: a LaTeX
/// document saved (nothing else saved first, the Build tab stays behind)
unsafe fn start_run(app: *mut AppData, def: *const TaskDef, project: *const c_char, quiet: bool) {
    let st = run_state(app);
    drop_current(app, false);
    task_def_free((*st).last);
    (*st).last = task_def_copy(def);
    if (*st).last_project.cast_const() != project {
        gffi::g_free((*st).last_project.cast());
        (*st).last_project = gffi::g_strdup(project);
    }
    let saved = if !quiet && (*app).settings.task_save_first != 0 { save_under(app, project) } else { 0 };
    code_diag_set_task(app, null_mut()); // the last task's messages are old now

    let d = &*def;
    // A LaTeX document: its PDF in the preview comes first
    let page = task_page_begin(app, d.label, d.dir, (!quiet && d.tex_root.is_null()) as Gboolean);
    let r = if vfs_is_remote(d.dir) != 0 { start_remote(app, def, page) } else { start_local(app, def, page) };
    if r.is_null() {
        tell_pending(app, TASK_RUN_FAILED);
        return;
    }
    (*r).quiet = quiet;
    if !quiet {
        (*r).then = (*st).then.take();
        (*r).then_data = (*st).then_data;
    }
    (*st).current = r;

    let unsaved = unsaved_under(app, project);
    let msg = if unsaved > 0 {
        gffi::g_strdup_printf(ntr("Running %1$s… (%2$u unsaved file)", "Running %1$s… (%2$u unsaved files)",
                                  unsaved as u64)
                                  .as_ptr(),
                              d.label, unsaved)
    } else if saved > 0 {
        gffi::g_strdup_printf(ntr("Running %1$s… (%2$u file saved)", "Running %1$s… (%2$u files saved)",
                                  saved as u64)
                                  .as_ptr(),
                              d.label, saved)
    } else {
        gffi::g_strdup_printf(tr("Running %s…").as_ptr(), d.label)
    };
    notice(app, msg);
    gffi::g_free(msg.cast());
}

/// Ctrl+F7: stop the running task (and what it started); FALSE when none runs
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn task_run_stop(app: *mut AppData) -> Gboolean {
    if app.is_null() || (*app).task_run.is_null() {
        return 0;
    }
    let st: *mut TaskRun = (*app).task_run.cast();
    let r = (*st).current;
    if r.is_null() {
        return 0;
    }
    if (*r).stopped {
        signal_run(r, true);
        return 1;
    }
    (*r).stopped = true;
    signal_run(r, false);
    if (*r).kill_id == 0 {
        (*r).kill_id = gffi::g_timeout_add(STOP_GRACE_MS, Some(on_kill_timeout), r.cast());
    }
    1
}

/// Shift+F7 chose def among the tasks of project: kept as its choice (also
/// for the next sessions), then run
unsafe extern "C" fn run_chosen(app: *mut AppData, def: *const TaskDef, project: *const c_char) {
    let st = run_state(app);
    gffi::g_hash_table_replace((*st).chosen, gffi::g_strdup(project).cast(), task_def_copy(def).cast());
    let path = task_choice_path();
    let mut error: *mut gffi::GError = null_mut();
    if task_choice_save(path, (*st).chosen.cast(), (&mut error as *mut *mut gffi::GError).cast()) == 0 {
        gffi::g_printerr(c"[ Task choice not saved: %s ]\n".as_ptr(), (*error).message);
        gffi::g_error_free(error);
    }
    gffi::g_free(path.cast());
    start_run(app, def, project, false);
}
