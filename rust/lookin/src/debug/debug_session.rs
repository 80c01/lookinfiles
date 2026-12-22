//! The debugger (debug/debug_session.rs, docs/debugger.md): one debug
//! session at a time, through a Debug Adapter Protocol adapter
//! (debug_launch, dap_client), and the breakpoints of the files (in the
//! mark column of the editor gutters, they follow the edits). The Debug tab
//! (debug_tab) shows the session.
//!
//! Keys, in editor tabs, the Debug tab and the Build tab: F5 start or
//! continue (a Python file runs itself; a compiled program is built first
//! with the project's task, as F7, then the program remembered for the
//! project is debugged, asked the first time), Ctrl+F5 choose the program
//! again and start, Shift+F5 stop, Ctrl+Shift+F5 restart, F6 pause, F9
//! toggle a breakpoint on the cursor's line, F10 step over, F11 step into,
//! Shift+F11 step out.

use crate::core::app_types::tab_ptrs;
use crate::editor::editor::{editor_current_tab, editor_open_at, editor_save_current};
use crate::formats::json_view::JsonValue;
use crate::tasks::task_run::{task_run_build_then, TASK_RUN_FAILED, TASK_RUN_NO_TASK};
use crate::code::code_index::code_index_project_root;
use crate::core::app_events::notice;
use crate::core::app_types::{app_static, App, AppData, EditorTab};
use crate::core::vfs::vfs_is_remote;
use crate::debug::dap_client::{dap_client_new, dap_client_request, DapClient};
use crate::debug::dap_protocol::{dap_args_disconnect, dap_args_evaluate, dap_args_initialize, dap_args_scopes,
                                 dap_args_set_breakpoints, dap_args_stack_trace, dap_args_thread, dap_args_variables,
                                 dap_parse_breakpoint_event, dap_parse_breakpoints, dap_parse_capabilities,
                                 dap_parse_evaluate, dap_parse_exited, dap_parse_output, dap_parse_scopes,
                                 dap_parse_stack, dap_parse_stopped, dap_parse_threads, dap_parse_variables,
                                 dap_path_basename, DapCapabilities, DapFrame, DapMessage};
use crate::debug::debug_config::{debug_config_merge_env, debug_config_path, debug_config_split_args,
                                 debug_config_split_env, DebugConfig, DebugConfigShared, DebugConfigStore};
use crate::debug::debug_config_view::debug_config_view_set_store;
use crate::debug::debug_launch::{debug_launch_adapter, debug_launch_arguments, debug_launch_kind,
                                 debug_launch_programs, debug_launch_python, debug_launch_python_adapter,
                                 debug_find_in_path, DebugLaunch};
use crate::debug::debug_tab::{debug_tab_append, debug_tab_clear, debug_tab_reopen_closed, debug_tab_set_actions,
                              debug_tab_set_frames, debug_tab_set_scopes, debug_tab_set_state, debug_tab_show,
                              DebugTabActions, DebugVar,
                              DEBUG_ACT_CONTINUE, DEBUG_ACT_PAUSE, DEBUG_ACT_RESTART, DEBUG_ACT_STEP_INTO,
                              DEBUG_ACT_STEP_OUT, DEBUG_ACT_STEP_OVER, DEBUG_ACT_STOP, DEBUG_OUT_ERROR,
                              DEBUG_OUT_INFO, DEBUG_OUT_PROGRAM, DEBUG_OUT_RESULT, DEBUG_STATE_IDLE,
                              DEBUG_STATE_RUNNING, DEBUG_STATE_STARTING, DEBUG_STATE_STOPPED};
use crate::gettext::{tr, tr_static_cstr};
use crate::jupyter::ipynb_python;
use crate::theme::text_tags::{text_tag_create, TagVal};
use crate::glib::{cstring, printf, printf_strs, Arg};
use crate::widgets::diff_gutter::{self, DIFF_GUTTER_MARK_BREAKPOINT, DIFF_GUTTER_MARK_CURRENT,
                                  DIFF_GUTTER_MARK_UNVERIFIED};
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;
use std::rc::Rc;
use std::time::Duration;

const CURRENT_TAG: &str = "debug-current-line";
const STOP_WAIT_MS: u64 = 2000;

/// g_file_test()'s tests
const TEST_IS_REGULAR: c_int = 1;
const TEST_IS_DIR: c_int = 4;
const TEST_IS_EXECUTABLE: c_int = 8;

use crate::debug::debug_launch::{DEBUG_ADAPTER_DEBUGPY, DEBUG_ADAPTER_GDB, DEBUG_ADAPTER_NONE,
                                 DEBUG_KIND_NONE, DEBUG_KIND_PYTHON};

use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK};

#[path = "debug_session_start.rs"]
mod start;
use start::*;

struct Breakpoint {
    path: Vec<u8>,                        // canonical
    line: c_int,                          // 1-based, as last known
    buffer: glib::WeakRef<gtk4::TextBuffer>, // the open tab's, or none
    mark: Option<gtk4::TextMark>,         // at the line's start in buffer
    verified: bool,                       // the adapter took it (TRUE outside a session)
}

impl Breakpoint {
    /// Its line: of its mark while its buffer lives, else the last known
    fn line_now(&self) -> c_int {
        match (self.buffer.upgrade(), &self.mark) {
            (Some(buffer), Some(mark)) => buffer.iter_at_mark(mark).line() + 1,
            _ => self.line,
        }
    }

    fn in_buffer(&self, buffer: &gtk4::TextBuffer) -> bool {
        self.buffer.upgrade().as_ref() == Some(buffer)
    }
}

impl Drop for Breakpoint {
    fn drop(&mut self) {
        if let (Some(buffer), Some(mark)) = (self.buffer.upgrade(), &self.mark) {
            buffer.delete_mark(mark);
        }
    }
}

/// A compiled program waiting for its build
struct Pending {
    argv: Vec<Vec<u8>>,
    name: String,
    root: Vec<u8>,
    adapter: c_int,
    ask: bool,
}

struct DebugSession {
    app: *mut AppData,
    breakpoints: RefCell<Vec<Breakpoint>>,
    configs: DebugConfigShared, // the projects' configurations, kept in debug.ini
    pending: RefCell<Option<Pending>>, // the build before debugging a compiled program
    // The session
    client: RefCell<Option<DapClient>>,
    generation: Cell<c_uint>, // bumped at each start and end: older answers dropped
    state: Cell<c_int>,
    adapter: Cell<c_int>,
    adapter_name: RefCell<String>,
    adapter_argv: RefCell<Vec<Vec<u8>>>,
    cwd: RefCell<Option<Vec<u8>>>,
    launch_args: RefCell<Option<String>>, // to restart
    program: RefCell<Option<Vec<u8>>>,    // shown in the tab
    caps: Cell<DapCapabilities>,
    restart: Cell<bool>, // start again once ended
    stop_timeout: RefCell<Option<glib::SourceId>>,
    thread_id: Cell<i64>,
    frames: RefCell<Vec<DapFrame>>, // of the last stop
    frame: Cell<c_uint>,             // the frame shown
    cur_buffer: glib::WeakRef<gtk4::TextBuffer>, // where the current line is shown
    cur_line: Cell<c_int>,           // 1-based, 0: none
}

impl DebugSession {
    fn running(&self) -> bool {
        self.client.borrow().is_some()
    }

    /// Whether c is the session's client
    fn owns(&self, c: &DapClient) -> bool {
        self.client.borrow().as_ref().is_some_and(|own| own.is(c))
    }
}

type S = Rc<DebugSession>;

thread_local! {
    /// The session of the application (debug_init() to debug_free())
    static SESSION: RefCell<Option<S>> = const { RefCell::new(None) };
    /// The buffers whose changes move the breakpoints (connected once)
    static ATTACHED: RefCell<Vec<glib::WeakRef<gtk4::TextBuffer>>> = const { RefCell::new(Vec::new()) };
}

/// The session of an application, in its Ext (debug_init() to debug_free())
#[derive(Default)]
struct AppSession(RefCell<Option<S>>);

fn session_of(app: App) -> Option<S> {
    app.ext.get::<AppSession>().and_then(|a| a.0.borrow().clone())
}

/// The identity of the session of app (0: none), for the tests
pub fn debug_session_key(app: App) -> usize {
    app.ext.get::<AppSession>().and_then(|a| a.0.borrow().as_ref().map(|s| Rc::as_ptr(s) as usize)).unwrap_or(0)
}

/// The session (the Debug tab's actions: one application)
fn current() -> Option<S> {
    SESSION.with(|c| c.borrow().clone())
}

/// A root as the configurations' key ("" for none)
fn root_text(root: Option<&[u8]>) -> String {
    String::from_utf8_lossy(root.unwrap_or_default()).into_owned()
}

/// g_file_test() of a path
fn file_test(path: &[u8], test: c_int) -> bool {
    ipynb_python::file_test(path, test)
}

/// A message of the debugger (the window's notice: the editor modes call
/// the debugger, it does not call them back)
fn msg_tab(app: App, text: &CStr) {
    notice(app.as_raw(), Some(text.to_bytes()), false);
}

/// debug_tab_append() of the session
fn append(s: &DebugSession, text: &[u8], kind: c_int) {
    debug_tab_append(s.app, text, kind);
}

fn tr_cstr(msgid: &'static str) -> &'static CStr {
    tr_static_cstr(msgid)
}

/// The path and the buffer of an editor tab (NULL: none)
fn tab_info(tab: *mut EditorTab) -> (Option<Vec<u8>>, Option<gtk4::TextBuffer>) {
    if tab.is_null() {
        return (None, None);
    }
    // SAFETY: tab is one of the application's tabs (every caller's
    // contract); its buffer NULL or a live GtkTextBuffer
    unsafe {
        let path = (*tab).path.get();
        let buffer = (*tab).buffer.ptr();
        (path, (!buffer.is_null()).then(|| from_glib_none(buffer)))
    }
}

/// The current editor tab
fn current_tab(app: App) -> *mut EditorTab {
    // SAFETY: app is NULL or the application's data
    unsafe { editor_current_tab(app.as_raw()) }
}

fn clamp(v: c_int, low: c_int, high: c_int) -> c_int {
    // CLAMP(): high wins over low
    if v > high {
        high
    } else if v < low {
        low
    } else {
        v
    }
}

// --- Breakpoints in the buffers ---

/// A mark at the start of a 1-based line (made out of every borrow: it
/// emits mark-set)
fn line_mark(buffer: &gtk4::TextBuffer, line: c_int) -> gtk4::TextMark {
    let lines = buffer.line_count();
    let it = buffer.iter_at_line(clamp(line - 1, 0, lines - 1)).unwrap_or_else(|| buffer.end_iter());
    buffer.create_mark(None, &it, true)
}

/// The edits move the lines: keep the last known ones (for a closed tab)
fn on_buffer_changed(app: App, buffer: &gtk4::TextBuffer) {
    let Some(s) = session_of(app) else { return }; // the session may be gone (exit)
    for bp in s.breakpoints.borrow_mut().iter_mut().filter(|bp| bp.in_buffer(buffer)) {
        bp.line = bp.line_now();
    }
}

fn buffer_path(s: &DebugSession, buffer: &gtk4::TextBuffer) -> Option<Vec<u8>> {
    let want: *mut gtk4::ffi::GtkTextBuffer = buffer.to_glib_none().0;
    // SAFETY: the application's list of editor tabs
    unsafe {
        for t in tab_ptrs(&(*s.app).editors) {
            if !t.is_null() && (*t).buffer.ptr() == want {
                return (*t).path.get();
            }
        }
    }
    None
}

/// Put the marks of the breakpoints of buffer's file in it (once)
fn attach_buffer(s: &DebugSession, buffer: &gtk4::TextBuffer) {
    let attached = ATTACHED.with(|a| {
        let mut a = a.borrow_mut();
        a.retain(|w| w.upgrade().is_some());
        a.iter().any(|w| w.upgrade().as_ref() == Some(buffer))
    });
    if attached {
        return;
    }
    let Some(path) = buffer_path(s, buffer) else { return };
    ATTACHED.with(|a| a.borrow_mut().push(buffer.downgrade()));
    let app = s.app;
    buffer.connect_changed(move |b| on_buffer_changed(app_static(app), b));
    let canon = crate::glib::canonicalize_filename(&path, None);
    let lines: Vec<(usize, c_int)> = s.breakpoints.borrow().iter().enumerate()
        .filter(|(_, bp)| bp.buffer.upgrade().is_none() && bp.path == canon).map(|(i, bp)| (i, bp.line)).collect();
    for (i, line) in lines {
        let mark = line_mark(buffer, line);
        if let Some(bp) = s.breakpoints.borrow_mut().get_mut(i) {
            bp.buffer.set(Some(buffer));
            bp.mark = Some(mark);
        }
    }
}

fn gutter_marks(s: &DebugSession, view: &gtk4::TextView, line: c_int) -> c_uint {
    let buffer = view.buffer();
    attach_buffer(s, &buffer);
    let mut marks: c_uint = 0;
    for bp in s.breakpoints.borrow().iter() {
        if !bp.in_buffer(&buffer) || bp.line_now() != line + 1 {
            continue;
        }
        marks |= DIFF_GUTTER_MARK_BREAKPOINT;
        if !bp.verified {
            marks |= DIFF_GUTTER_MARK_UNVERIFIED;
        }
    }
    if s.cur_buffer.upgrade().as_ref() == Some(&buffer) && s.cur_line.get() == line + 1 {
        marks |= DIFF_GUTTER_MARK_CURRENT;
    }
    marks
}

fn toggle_at(s: &S, path: &[u8], buffer: Option<&gtk4::TextBuffer>, line: c_int) {
    let canon = crate::glib::canonicalize_filename(path, None);
    if let Some(buffer) = buffer {
        attach_buffer(s, buffer);
    }
    let found = s.breakpoints.borrow().iter().position(|bp| bp.path == canon && bp.line_now() == line);
    match found {
        Some(i) => {
            let gone = s.breakpoints.borrow_mut().remove(i);
            drop(gone); // its mark deleted, out of the borrow
        }
        None => {
            let mut bp = Breakpoint { path: canon.clone(), line, buffer: glib::WeakRef::new(), mark: None,
                                      verified: !s.running() };
            if let Some(buffer) = buffer {
                bp.buffer.set(Some(buffer));
                bp.mark = Some(line_mark(buffer, line));
            }
            s.breakpoints.borrow_mut().push(bp);
        }
    }
    if s.running() {
        send_breakpoints(s, &canon);
    }
    diff_gutter::queue_draw_all();
}

fn on_gutter_click(s: &S, view: &gtk4::TextView, line: c_int) {
    let buffer = view.buffer();
    if let Some(path) = buffer_path(s, &buffer) {
        toggle_at(s, &path, Some(&buffer), line + 1);
    }
}

/// Toggle a breakpoint on the cursor's line of tab (`app` and `tab` NULL or
/// the application's data and one of its tabs)
pub fn debug_toggle_breakpoint(app: *mut AppData, tab: *mut EditorTab) {
    if app.is_null() {
        return;
    }
    let Some(s) = session_of(app_static(app)) else { return };
    let (Some(path), Some(buffer)) = tab_info(tab) else { return };
    let line = buffer.iter_at_mark(&buffer.get_insert()).line() + 1;
    toggle_at(&s, &path, Some(&buffer), line);
}

// --- The current line ---

fn clear_current(s: &DebugSession) {
    if let Some(buffer) = s.cur_buffer.upgrade() {
        let (a, b) = buffer.bounds();
        buffer.remove_tag_by_name(CURRENT_TAG, &a, &b);
    }
    s.cur_buffer.set(None);
    s.cur_line.set(0);
    diff_gutter::queue_draw_all();
}

fn show_current(s: &DebugSession, tab: *mut EditorTab, line: c_int) {
    clear_current(s);
    let (_, Some(buf)) = tab_info(tab) else { return };
    if line <= 0 {
        return;
    }
    if buf.tag_table().lookup(CURRENT_TAG).is_none() {
        text_tag_create(&buf, Some(c"debug-current-line"), false, &[(c"paragraph-background", TagVal::S(c"@highlight"))]);
    }
    let lines = buf.line_count();
    let a = buf.iter_at_line(clamp(line - 1, 0, lines - 1)).unwrap_or_else(|| buf.end_iter());
    let mut b = a;
    if !b.ends_line() {
        b.forward_to_line_end();
    }
    if !b.is_end() {
        b.forward_char();
    }
    buf.apply_tag_by_name(CURRENT_TAG, &a, &b);
    s.cur_buffer.set(Some(&buf));
    s.cur_line.set(line);
    diff_gutter::queue_draw_all();
}

// --- Requests ---

/// What a request's answer needs
enum ReqData {
    None,
    Store(gio::ListStore), // the variables to fill
    Text(Vec<u8>),         // a path, the reason of a stop
}

/// Data of a request: dropped when the session it belongs to ended
struct Req {
    s: S,
    generation: c_uint,
    data: ReqData,
}

impl Req {
    fn text(&self) -> Option<&[u8]> {
        match &self.data {
            ReqData::Text(t) => Some(t),
            _ => None,
        }
    }
}

fn req_current(r: &Req) -> bool {
    r.s.running() && r.generation == r.s.generation.get()
}

/// A request's answer handler: the answer (None: the adapter went), its Req
type Answer = fn(Option<&DapMessage>, &Req);

fn request(s: &S, command: &str, args: Option<String>, func: Answer, data: ReqData) {
    let Some(client) = s.client.borrow().clone() else { return };
    let weak = Rc::downgrade(s);
    let generation = s.generation.get();
    dap_client_request(&client, command, args.as_deref(),
                       Some(Box::new(move |_c: &DapClient, msg: Option<&DapMessage>| {
                           if let Some(s) = weak.upgrade() {
                               func(msg, &Req { s, generation, data });
                           }
                       })));
}

fn set_state(s: &DebugSession, state: c_int, text: Option<&[u8]>) {
    s.state.set(state);
    debug_tab_set_state(s.app, state, text);
}

/// set_state() with the program as text
fn set_state_program(s: &DebugSession, state: c_int) {
    let program = s.program.borrow().clone();
    set_state(s, state, program.as_deref());
}

fn report_failure(s: &DebugSession, msg: Option<&DapMessage>, what: &CStr) {
    let message = msg.and_then(|m| m.message.as_deref()).filter(|m| !m.is_empty());
    let why = match (msg, message) {
        (None, _) => tr("the debug adapter ended").to_string_lossy().into_owned(),
        (_, Some(m)) => m.to_string(),
        _ => tr("failed").to_string_lossy().into_owned(),
    };
    append(s, format!("{}: {why}\n", what.to_string_lossy()).as_bytes(), DEBUG_OUT_ERROR);
}

// --- Ending ---

fn end_session(s: &S, why: Option<&CStr>) {
    let Some(client) = s.client.borrow_mut().take() else { return };
    s.generation.set(s.generation.get().wrapping_add(1));
    glib::idle_add_local_once(move || drop(client)); // never from its own callback
    if let Some(timeout) = s.stop_timeout.borrow_mut().take() {
        timeout.remove();
    }
    clear_current(s);
    s.frames.borrow_mut().clear();
    s.thread_id.set(0);
    for bp in s.breakpoints.borrow_mut().iter_mut() {
        bp.verified = true;
    }
    diff_gutter::queue_draw_all();
    if let Some(why) = why {
        append(s, format!("{}\n", why.to_string_lossy()).as_bytes(), DEBUG_OUT_INFO);
    }
    set_state(s, DEBUG_STATE_IDLE, None);
    if s.restart.replace(false) {
        launch(s);
    }
}

fn on_disconnected(_msg: Option<&DapMessage>, r: &Req) {
    if req_current(r) {
        end_session(&r.s, Some(tr_cstr("The debug session ended")));
    }
}

/// Stop the session (`app` NULL or the application's data)
pub fn debug_stop(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let Some(s) = session_of(app_static(app)) else { return };
    if !s.running() {
        return;
    }
    request(&s, "disconnect", Some(dap_args_disconnect(true)), on_disconnected, ReqData::None);
    if s.stop_timeout.borrow().is_none() {
        let weak = Rc::downgrade(&s);
        let id = glib::timeout_add_local_once(Duration::from_millis(STOP_WAIT_MS), move || {
            let Some(s) = weak.upgrade() else { return };
            s.stop_timeout.borrow_mut().take(); // this one, done
            end_session(&s, Some(tr_cstr("The debug session ended")));
        });
        s.stop_timeout.replace(Some(id));
    }
}

// --- Stops: frames, scopes, variables ---

fn on_variables(msg: Option<&DapMessage>, r: &Req) {
    if !req_current(r) {
        return;
    }
    let ReqData::Store(store) = &r.data else { return };
    let ok = msg.is_some_and(|m| m.success);
    let vars = if ok { msg.and_then(|m| dap_parse_variables(m.body())).unwrap_or_default() } else { Vec::new() };
    for v in &vars {
        store.append(&DebugVar::new(v.name.as_bytes(), Some(v.value.as_bytes()), v.kind.as_ref().map(|k| k.as_bytes()),
                                    v.reference));
    }
    if vars.is_empty() {
        let text = if msg.is_some_and(|m| !m.success) { tr_cstr("(not available)") } else { tr_cstr("(empty)") };
        store.append(&DebugVar::new(text.to_bytes(), None, None, 0));
    }
}

fn fetch(reference: i64, store: &gio::ListStore) {
    let Some(s) = current() else { return };
    if !s.running() || s.state.get() != DEBUG_STATE_STOPPED {
        return;
    }
    request(&s, "variables", Some(dap_args_variables(reference)), on_variables, ReqData::Store(store.clone()));
}

fn on_scopes(msg: Option<&DapMessage>, r: &Req) {
    if !req_current(r) {
        return;
    }
    let scopes = msg.filter(|m| m.success).and_then(|m| dap_parse_scopes(m.body())).unwrap_or_default();
    let store = gio::ListStore::new::<DebugVar>();
    for sc in &scopes {
        let item = DebugVar::new(sc.name.as_bytes(), None, None, sc.reference);
        item.set_unfold(!sc.expensive && !sc.name.eq_ignore_ascii_case("registers"));
        store.append(&item);
    }
    debug_tab_set_scopes(r.s.app, Some(&store));
}

/// A frame's file when it has one that exists
fn frame_file(f: &DapFrame) -> Option<&str> {
    f.path.as_deref().filter(|p| std::path::Path::new(p).exists())
}

fn show_frame(s: &S, index: c_uint) {
    let Some(f) = s.frames.borrow().get(index as usize).cloned() else { return };
    s.frame.set(index);
    match frame_file(&f).filter(|_| f.line > 0) {
        Some(path) => {
            let path = cstring(path.as_bytes());
            // SAFETY: the session's application; a C string
            let tab = unsafe { editor_open_at(s.app, path.as_ptr(), f.line - 1, 0) };
            show_current(s, tab, f.line);
        }
        None => clear_current(s),
    }
    request(s, "scopes", Some(dap_args_scopes(f.id)), on_scopes, ReqData::None);
}

fn select_frame(index: c_uint) {
    if let Some(s) = current().filter(|s| s.state.get() == DEBUG_STATE_STOPPED) {
        show_frame(&s, index);
    }
}

/// "name  file:line", or the name for a frame without a source
fn frame_text(f: &DapFrame) -> String {
    match &f.path {
        None => f.name.clone(),
        Some(path) => {
            format!("{}  {}:{}", f.name, dap_path_basename(path), f.line)
        }
    }
}

fn on_stack(msg: Option<&DapMessage>, r: &Req) {
    if !req_current(r) {
        return;
    }
    let s = &r.s;
    let frames = msg.filter(|m| m.success).and_then(|m| dap_parse_stack(m.body())).unwrap_or_default();
    s.frames.replace(frames.clone());
    if frames.is_empty() {
        report_failure(s, msg, tr_cstr("The call stack could not be read"));
        debug_tab_set_frames(s.app, &[], 0);
        return;
    }
    let rows: Vec<String> = frames.iter().map(frame_text).collect();
    // the first frame with a source shown (not a library)
    let shown = frames.iter().position(|f| frame_file(f).is_some()).unwrap_or(0) as c_uint;
    let strs: Vec<&str> = rows.iter().map(String::as_str).collect();
    debug_tab_set_frames(s.app, &strs, shown);
    show_frame(s, shown);
    let where_ = s.frames.borrow().get(shown as usize).map(frame_text).unwrap_or_default();
    let reason = match r.text() {
        None => where_,
        Some(why) => format!("{where_} ({})", String::from_utf8_lossy(why)),
    };
    set_state(s, DEBUG_STATE_STOPPED, Some(reason.as_bytes()));
}

fn ask_stack(s: &S, reason: Option<&[u8]>) {
    let data = reason.map_or(ReqData::None, |r| ReqData::Text(r.to_vec()));
    request(s, "stackTrace", Some(dap_args_stack_trace(s.thread_id.get(), 64)), on_stack, data);
}

fn on_threads(msg: Option<&DapMessage>, r: &Req) {
    if !req_current(r) {
        return;
    }
    let threads = msg.filter(|m| m.success).and_then(|m| dap_parse_threads(m.body())).unwrap_or_default();
    if let Some(first) = threads.first() {
        r.s.thread_id.set(first.id);
        ask_stack(&r.s, r.text());
    }
}

fn on_stopped(s: &S, body: Option<&JsonValue>) {
    let Some(st) = dap_parse_stopped(body) else { return };
    s.state.set(DEBUG_STATE_STOPPED);
    debug_tab_reopen_closed(s.app); // its tab back when it was closed
    let reason = cstring(st.text.as_deref().unwrap_or(&st.reason).as_bytes()).into_bytes();
    if st.thread_id > 0 {
        s.thread_id.set(st.thread_id);
        ask_stack(s, Some(&reason));
    } else {
        request(s, "threads", None, on_threads, ReqData::Text(reason));
    }
}

// --- Running ---

fn on_resumed(msg: Option<&DapMessage>, r: &Req) {
    if !req_current(r) {
        return;
    }
    if !msg.is_some_and(|m| m.success) {
        report_failure(&r.s, msg, tr_cstr("The program could not go on"));
    }
}

fn resume(s: &S, command: &str) {
    if !s.running() || s.state.get() != DEBUG_STATE_STOPPED {
        return;
    }
    request(s, command, Some(dap_args_thread(s.thread_id.get())), on_resumed, ReqData::None);
    set_state_program(s, DEBUG_STATE_RUNNING);
    clear_current(s);
    debug_tab_set_scopes(s.app, None);
}

fn on_paused(msg: Option<&DapMessage>, r: &Req) {
    on_resumed(msg, r);
}

fn pause_program(s: &S) {
    if !s.running() || s.state.get() != DEBUG_STATE_RUNNING {
        return;
    }
    let thread = if s.thread_id.get() > 0 { s.thread_id.get() } else { 1 };
    request(s, "pause", Some(dap_args_thread(thread)), on_paused, ReqData::None);
}

fn on_evaluated(msg: Option<&DapMessage>, r: &Req) {
    if !req_current(r) {
        return;
    }
    let Some(msg) = msg.filter(|m| m.success) else {
        report_failure(&r.s, msg, tr_cstr("Not evaluated"));
        return;
    };
    let (result, _) = dap_parse_evaluate(msg.body());
    append(&r.s, format!("{}\n", result.unwrap_or_default()).as_bytes(), DEBUG_OUT_RESULT);
}

fn evaluate(expression: &str) {
    let Some(s) = current() else { return };
    if !s.running() {
        return;
    }
    let frame = s.frames.borrow().get(s.frame.get() as usize).map_or(-1, |f| f.id);
    // GDB runs a "repl" expression as one of its commands, lldb-dap tries it
    // as one first: an expression is asked for ("watch"); debugpy's "repl"
    // also runs statements
    let context = if s.adapter.get() == DEBUG_ADAPTER_DEBUGPY { "repl" } else { "watch" };
    request(&s, "evaluate", Some(dap_args_evaluate(expression, frame, Some(context))), on_evaluated, ReqData::None);
}

/// Start debugging the program of tab's file; ask: choose its program again
fn start(app: App, tab: *mut EditorTab, ask: bool) {
    let Some(s) = session_of(app) else { return };
    if s.running() {
        debug_tab_show(app.as_raw(), true); // reopened when it was closed
        if s.state.get() == DEBUG_STATE_STOPPED && !ask {
            resume(&s, "continue");
        }
        return;
    }
    if s.pending.borrow().is_some() {
        msg_tab(app, tr_cstr("Building before debugging…"));
        return;
    }
    let (Some(path), _) = tab_info(tab) else {
        msg_tab(app, tr_cstr("Open a file of the program to debug, then F5"));
        return;
    };
    if vfs_is_remote(&path) {
        msg_tab(app, tr_cstr("Debugging on a remote machine is not supported yet"));
        return;
    }
    let kind = debug_launch_kind(&path);
    if kind == DEBUG_KIND_NONE {
        msg_tab(app, tr_cstr("No debugger for this kind of file"));
        return;
    }
    let root = code_index_project_root(&path);
    if kind == DEBUG_KIND_PYTHON {
        start_python(&s, tab, &path, root);
        return;
    }
    let found = debug_launch_adapter(kind, &debug_find_in_path);
    if found.adapter == DEBUG_ADAPTER_NONE {
        msg_tab(app, tr_cstr("Debugging needs lldb-dap, or GDB 14 or later (gdb -i dap)"));
        return;
    }
    // Compiled: built first (the project's task, as F7), then debugged
    // (without a project root nothing is debugged after the build, as the C)
    let build_first = s.configs.borrow_mut().get(&root_text(root.as_deref())).build_first;
    s.pending.replace(root.map(|root| Pending { argv: found.argv, name: found.name, root, adapter: found.adapter, ask }));
    if !build_first {
        built(app.as_raw(), TASK_RUN_NO_TASK);
        return;
    }
    msg_tab(app, tr_cstr("Building before debugging…"));
    // SAFETY: the session's application; no data
    unsafe { task_run_build_then(app.as_raw(), Some(on_built), null_mut()) };
}

/// Start debugging the program of tab's file, or continue when paused
/// (`app` and `tab` NULL or the application's data and one of its tabs)
pub fn debug_start_or_continue(app: *mut AppData, tab: *mut EditorTab) {
    if app.is_null() {
        return;
    }
    start(app_static(app), tab, false);
}

/// The same, the program of a compiled project asked again (Ctrl+F5)
pub fn debug_choose_and_start(app: *mut AppData, tab: *mut EditorTab) {
    if app.is_null() {
        return;
    }
    start(app_static(app), tab, true);
}

fn act(action: c_int) {
    let Some(s) = current() else { return };
    let app = s.app;
    match action {
        DEBUG_ACT_CONTINUE => debug_start_or_continue(app, current_tab(app_static(app))),
        DEBUG_ACT_PAUSE => pause_program(&s),
        DEBUG_ACT_STEP_OVER => resume(&s, "next"),
        DEBUG_ACT_STEP_INTO => resume(&s, "stepIn"),
        DEBUG_ACT_STEP_OUT => resume(&s, "stepOut"),
        DEBUG_ACT_RESTART => {
            if s.running() {
                s.restart.set(true);
                debug_stop(app);
            }
        }
        DEBUG_ACT_STOP => debug_stop(app),
        _ => {}
    }
}

/// Whether a session runs (`app` NULL or the application's data)
pub fn debug_active(app: *mut AppData) -> bool {
    !app.is_null() && session_of(app_static(app)).is_some_and(|s| s.running())
}

const KEY_F5: c_uint = gtk4::gdk::ffi::GDK_KEY_F5 as c_uint;
const KEY_F6: c_uint = gtk4::gdk::ffi::GDK_KEY_F6 as c_uint;
const KEY_F9: c_uint = gtk4::gdk::ffi::GDK_KEY_F9 as c_uint;
const KEY_F10: c_uint = gtk4::gdk::ffi::GDK_KEY_F10 as c_uint;
const KEY_F11: c_uint = gtk4::gdk::ffi::GDK_KEY_F11 as c_uint;
use gtk4::gdk::ffi::GDK_SHIFT_MASK as SHIFT_MASK;
use gtk4::gdk::ffi::GDK_CONTROL_MASK as CONTROL_MASK;
use gtk4::gdk::ffi::GDK_ALT_MASK as ALT_MASK;

/// The keys of debug_session.rs; true when taken (`app` and `tab` NULL or
/// the application's data and one of its tabs)
pub fn debug_handle_key(app: *mut AppData, tab: *mut EditorTab, keyval: c_uint, state: c_uint) -> bool {
    if app.is_null() {
        return false;
    }
    let Some(s) = session_of(app_static(app)) else { return false };
    let mods = state & (CONTROL_MASK | SHIFT_MASK | ALT_MASK);
    match keyval {
        KEY_F5 => {
            if mods == 0 {
                debug_start_or_continue(app, tab);
            } else if mods == CONTROL_MASK {
                debug_choose_and_start(app, tab);
            } else if mods == SHIFT_MASK {
                debug_stop(app);
            } else if mods == (CONTROL_MASK | SHIFT_MASK) {
                act(DEBUG_ACT_RESTART);
            } else {
                return false;
            }
            true
        }
        KEY_F6 => {
            if mods != 0 || !s.running() {
                return false;
            }
            pause_program(&s);
            true
        }
        KEY_F9 => {
            if mods != 0 || tab.is_null() {
                return false;
            }
            debug_toggle_breakpoint(app, tab);
            true
        }
        KEY_F10 => {
            if mods != 0 || !s.running() {
                return false;
            }
            resume(&s, "next");
            true
        }
        KEY_F11 => {
            if !s.running() {
                return false;
            }
            if mods == 0 {
                resume(&s, "stepIn");
            } else if mods == SHIFT_MASK {
                resume(&s, "stepOut");
            } else {
                return false;
            }
            true
        }
        _ => false,
    }
}

/// Set the gutter's mark functions and the Debug tab's actions (once;
/// `app` NULL or the application's data, alive until debug_free())
pub fn debug_init(app: *mut AppData) {
    if app.is_null() || session_of(app_static(app)).is_some() {
        return;
    }
    let configs = Rc::new(RefCell::new(DebugConfigStore::new(Some(config_file("debug.ini")))));
    let s = Rc::new(DebugSession {
        app,
        breakpoints: RefCell::new(Vec::new()),
        configs: configs.clone(),
        pending: RefCell::new(None),
        client: RefCell::new(None),
        generation: Cell::new(0),
        state: Cell::new(DEBUG_STATE_IDLE),
        adapter: Cell::new(DEBUG_ADAPTER_NONE),
        adapter_name: RefCell::new(String::new()),
        adapter_argv: RefCell::new(Vec::new()),
        cwd: RefCell::new(None),
        launch_args: RefCell::new(None),
        program: RefCell::new(None),
        caps: Cell::new(DapCapabilities::default()),
        restart: Cell::new(false),
        stop_timeout: RefCell::new(None),
        thread_id: Cell::new(0),
        frames: RefCell::new(Vec::new()),
        frame: Cell::new(0),
        cur_buffer: glib::WeakRef::new(),
        cur_line: Cell::new(0),
    });
    debug_config_view_set_store(Some(configs));
    drop(app_static(app).ext.get_or_init::<AppSession>().0.replace(Some(s.clone())));
    SESSION.with(|c| c.replace(Some(s.clone())));
    let weak = Rc::downgrade(&s);
    let marks: diff_gutter::LineFunc =
        Rc::new(glib::clone!(#[strong] weak, move |view, line| weak.upgrade().map_or(0, |s| gutter_marks(&s, view, line))));
    let click: diff_gutter::ClickFunc = Rc::new(move |view, line| {
        if let Some(s) = weak.upgrade() {
            on_gutter_click(&s, view, line);
        }
    });
    diff_gutter::set_mark_funcs(Some(marks), Some(click));
    let a = DebugTabActions { act: Some(act), select_frame: Some(select_frame), fetch: Some(fetch),
                              evaluate: Some(evaluate) };
    debug_tab_set_actions(Some(&a));
}

/// End the session, free the breakpoints (application exit; `app` NULL or
/// the application's data)
pub fn debug_free(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let Some(s) = session_of(app_static(app)) else { return };
    diff_gutter::set_mark_funcs(None, None);
    let client = s.client.borrow_mut().take();
    drop(client); // closes its input: the adapter ends
    if let Some(timeout) = s.stop_timeout.borrow_mut().take() {
        timeout.remove();
    }
    s.cur_buffer.set(None);
    s.frames.borrow_mut().clear();
    let breakpoints = std::mem::take(&mut *s.breakpoints.borrow_mut());
    drop(breakpoints);
    debug_config_view_set_store(None); // its changes written
    SESSION.with(|c| c.replace(None));
    drop(app_static(app).ext.take::<AppSession>());
}
