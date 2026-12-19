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

use crate::editor::editor::{editor_current_tab, editor_open_at, editor_save_current};
use crate::formats::json_view::JsonValue;
use crate::tasks::task_run::{task_run_build_then, TASK_RUN_FAILED, TASK_RUN_NO_TASK};
use crate::code::code_index::code_index_project_root;
use crate::core::app_events::app_notice;
use crate::core::app_types::{AppData, EditorTab};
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
use crate::gettext::{tr, tr_static};
use crate::jupyter::ipynb_python;
use crate::theme::text_tags::{text_tag_create, TagVal};
use crate::glib::{cstr, cstring, printf, printf_strs, Arg};
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area,
                             app_dialog_new_empty, app_dialog_run, app_dialog_set_default_response,
                             app_dialog_set_width};
use crate::widgets::diff_gutter::{diff_gutter_queue_draw_all, diff_gutter_set_mark_funcs,
                                  DIFF_GUTTER_MARK_BREAKPOINT, DIFF_GUTTER_MARK_CURRENT, DIFF_GUTTER_MARK_UNVERIFIED};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use gtk4::{gio, glib};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;
use std::time::Duration;

type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const CURRENT_TAG: &str = "debug-current-line";
const STOP_WAIT_MS: u64 = 2000;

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
    breakpoints: Vec<Breakpoint>,
    configs: DebugConfigShared, // the projects' configurations, kept in debug.ini
    pending: Option<Pending>,   // the build before debugging a compiled program
    // The session
    client: Option<DapClient>,
    generation: c_uint, // bumped at each start and end: older answers dropped
    state: c_int,
    adapter: c_int,
    adapter_name: String,
    adapter_argv: Vec<Vec<u8>>,
    cwd: Option<Vec<u8>>,
    launch_args: Option<String>, // to restart
    program: Option<Vec<u8>>,    // shown in the tab
    caps: DapCapabilities,
    restart: bool, // start again once ended
    stop_timeout: Option<glib::SourceId>,
    thread_id: i64,
    frames: Vec<DapFrame>, // of the last stop
    frame: c_uint,          // the frame shown
    cur_buffer: glib::WeakRef<gtk4::TextBuffer>, // where the current line is shown
    cur_line: c_int,        // 1-based, 0: none
}

type S = *mut DebugSession;

thread_local! {
    /// The buffers whose changes move the breakpoints (connected once)
    static ATTACHED: RefCell<Vec<glib::WeakRef<gtk4::TextBuffer>>> = const { RefCell::new(Vec::new()) };
}

unsafe fn session_of(app: *mut AppData) -> S {
    if app.is_null() {
        null_mut()
    } else {
        (*app).debug as S
    }
}

/// A root as the configurations' key ("" for none)
fn root_text(root: Option<&[u8]>) -> String {
    String::from_utf8_lossy(root.unwrap_or_default()).into_owned()
}

/// g_file_test() of a path
fn file_test(path: &[u8], test: gffi::GFileTest) -> bool {
    let c = cstring(path);
    // SAFETY: a C string
    unsafe { gffi::g_file_test(c.as_ptr(), test) != FALSE }
}

/// A message of the debugger (the window's notice: the editor modes call
/// the debugger, it does not call them back)
unsafe fn msg_tab(app: *mut AppData, _tab: *mut EditorTab, text: *const c_char) {
    app_notice(app, text, FALSE);
}

/// app_notice() of Rust text
unsafe fn notice(app: *mut AppData, text: &[u8]) {
    app_notice(app, cstring(text).as_ptr(), FALSE);
}

/// debug_tab_append() of Rust text
unsafe fn append(s: S, text: &[u8], kind: c_int) {
    debug_tab_append((*s).app, cstring(text).as_ptr(), kind);
}

fn tr_cstr(msgid: &'static str) -> &'static CStr {
    // SAFETY: tr_static() gives a C string kept for the program's life
    unsafe { CStr::from_ptr(tr_static(msgid)) }
}

/// The buffer of a tab
unsafe fn tab_buffer(tab: *mut EditorTab) -> gtk4::TextBuffer {
    from_glib_none((*tab).buffer)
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

fn place_mark(bp: &mut Breakpoint, buffer: &gtk4::TextBuffer) {
    let lines = buffer.line_count();
    let it = buffer.iter_at_line(clamp(bp.line - 1, 0, lines - 1)).unwrap_or_else(|| buffer.end_iter());
    bp.buffer.set(Some(buffer));
    bp.mark = Some(buffer.create_mark(None, &it, true));
}

/// The edits move the lines: keep the last known ones (for a closed tab)
unsafe fn on_buffer_changed(app: *mut AppData, buffer: &gtk4::TextBuffer) {
    let s = session_of(app); // the session may be gone (exit)
    if s.is_null() {
        return;
    }
    for bp in (*s).breakpoints.iter_mut().filter(|bp| bp.in_buffer(buffer)) {
        bp.line = bp.line_now();
    }
}

unsafe fn buffer_path(s: S, buffer: &gtk4::TextBuffer) -> Option<Vec<u8>> {
    let want: *mut gtk::GtkTextBuffer = buffer.to_glib_none().0;
    let mut l = (*(*s).app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && (*t).buffer == want {
            return cstr((*t).path).map(<[u8]>::to_vec);
        }
        l = (*l).next;
    }
    None
}

/// Put the marks of the breakpoints of buffer's file in it (once)
unsafe fn attach_buffer(s: S, buffer: &gtk4::TextBuffer) {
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
    let app = (*s).app;
    // SAFETY: the application outlives its buffers
    buffer.connect_changed(move |b| unsafe { on_buffer_changed(app, b) });
    let canon = crate::glib::canonicalize_filename(&path, None);
    for bp in (*s).breakpoints.iter_mut() {
        if bp.buffer.upgrade().is_none() && bp.path == canon {
            place_mark(bp, buffer);
        }
    }
}

/// The buffer of a gutter's view
unsafe fn view_buffer(view: *mut gtk::GtkTextView) -> gtk4::TextBuffer {
    from_glib_none::<_, gtk4::TextView>(view).buffer()
}

unsafe extern "C" fn gutter_marks(view: *mut gtk::GtkTextView, line: c_int, data: *mut c_void) -> c_uint {
    let s = data as S;
    let buffer = view_buffer(view);
    attach_buffer(s, &buffer);
    let mut marks: c_uint = 0;
    for bp in &(*s).breakpoints {
        if !bp.in_buffer(&buffer) || bp.line_now() != line + 1 {
            continue;
        }
        marks |= DIFF_GUTTER_MARK_BREAKPOINT;
        if !bp.verified {
            marks |= DIFF_GUTTER_MARK_UNVERIFIED;
        }
    }
    if (*s).cur_buffer.upgrade().as_ref() == Some(&buffer) && (*s).cur_line == line + 1 {
        marks |= DIFF_GUTTER_MARK_CURRENT;
    }
    marks
}

unsafe fn toggle_at(s: S, path: &[u8], buffer: Option<&gtk4::TextBuffer>, line: c_int) {
    let canon = crate::glib::canonicalize_filename(path, None);
    if let Some(buffer) = buffer {
        attach_buffer(s, buffer);
    }
    let found = (*s).breakpoints.iter().position(|bp| bp.path == canon && bp.line_now() == line);
    match found {
        Some(i) => drop((*s).breakpoints.remove(i)),
        None => {
            let mut bp = Breakpoint { path: canon.clone(), line, buffer: glib::WeakRef::new(), mark: None,
                                      verified: (*s).client.is_none() };
            if let Some(buffer) = buffer {
                place_mark(&mut bp, buffer);
            }
            (*s).breakpoints.push(bp);
        }
    }
    if (*s).client.is_some() {
        send_breakpoints(s, &canon);
    }
    diff_gutter_queue_draw_all();
}

unsafe extern "C" fn on_gutter_click(view: *mut gtk::GtkTextView, line: c_int, data: *mut c_void) {
    let s = data as S;
    let buffer = view_buffer(view);
    if let Some(path) = buffer_path(s, &buffer) {
        toggle_at(s, &path, Some(&buffer), line + 1);
    }
}

/// Toggle a breakpoint on the cursor's line of tab
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and one of its tabs.
pub unsafe extern "C" fn debug_toggle_breakpoint(app: *mut AppData, tab: *mut EditorTab) {
    let s = session_of(app);
    if s.is_null() || tab.is_null() || (*tab).path.is_null() || (*tab).buffer.is_null() {
        return;
    }
    let buffer = tab_buffer(tab);
    let line = buffer.iter_at_mark(&buffer.get_insert()).line() + 1;
    toggle_at(s, cstr((*tab).path).unwrap_or_default(), Some(&buffer), line);
}

// --- The current line ---

unsafe fn clear_current(s: S) {
    if let Some(buffer) = (*s).cur_buffer.upgrade() {
        let (a, b) = buffer.bounds();
        buffer.remove_tag_by_name(CURRENT_TAG, &a, &b);
    }
    (*s).cur_buffer.set(None);
    (*s).cur_line = 0;
    diff_gutter_queue_draw_all();
}

unsafe fn show_current(s: S, tab: *mut EditorTab, line: c_int) {
    clear_current(s);
    if tab.is_null() || (*tab).buffer.is_null() || line <= 0 {
        return;
    }
    let buf = tab_buffer(tab);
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
    (*s).cur_buffer.set(Some(&buf));
    (*s).cur_line = line;
    diff_gutter_queue_draw_all();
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

unsafe fn req_current(r: &Req) -> bool {
    (*r.s).client.is_some() && r.generation == (*r.s).generation
}

/// A request's answer handler: the answer (None: the adapter went), its Req
type Answer = unsafe fn(Option<&DapMessage>, &Req);

unsafe fn request(s: S, command: &str, args: Option<String>, func: Answer, data: ReqData) {
    let Some(client) = &(*s).client else { return };
    let r = Req { s, generation: (*s).generation, data };
    dap_client_request(client, command, args.as_deref(),
                       Some(Box::new(move |_c: &DapClient, msg: Option<&DapMessage>| {
                           // SAFETY: the session outlives its client's answers
                           unsafe { func(msg, &r) };
                       })));
}

unsafe fn set_state(s: S, state: c_int, text: Option<&[u8]>) {
    (*s).state = state;
    let text = text.map(cstring);
    debug_tab_set_state((*s).app, state, text.as_ref().map_or(std::ptr::null(), |t| t.as_ptr()));
}

/// set_state() with the program as text
unsafe fn set_state_program(s: S, state: c_int) {
    let program = (*s).program.clone();
    set_state(s, state, program.as_deref());
}

unsafe fn report_failure(s: S, msg: Option<&DapMessage>, what: &CStr) {
    let message = msg.and_then(|m| m.message.as_deref()).filter(|m| !m.is_empty());
    let why = match (msg, message) {
        (None, _) => tr("the debug adapter ended").to_string_lossy().into_owned(),
        (_, Some(m)) => m.to_string(),
        _ => tr("failed").to_string_lossy().into_owned(),
    };
    append(s, format!("{}: {why}\n", what.to_string_lossy()).as_bytes(), DEBUG_OUT_ERROR);
}

// --- Ending ---

unsafe fn end_session(s: S, why: Option<&CStr>) {
    let Some(client) = (*s).client.take() else { return };
    (*s).generation = (*s).generation.wrapping_add(1);
    glib::idle_add_local_once(move || drop(client)); // never from its own callback
    if let Some(timeout) = (*s).stop_timeout.take() {
        timeout.remove();
    }
    clear_current(s);
    (*s).frames.clear();
    (*s).thread_id = 0;
    for bp in (*s).breakpoints.iter_mut() {
        bp.verified = true;
    }
    diff_gutter_queue_draw_all();
    if let Some(why) = why {
        append(s, format!("{}\n", why.to_string_lossy()).as_bytes(), DEBUG_OUT_INFO);
    }
    set_state(s, DEBUG_STATE_IDLE, None);
    if (*s).restart {
        (*s).restart = false;
        launch(s);
    }
}

unsafe fn on_disconnected(_msg: Option<&DapMessage>, r: &Req) {
    if req_current(r) {
        end_session(r.s, Some(tr_cstr("The debug session ended")));
    }
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn debug_stop(app: *mut AppData) {
    let s = session_of(app);
    if s.is_null() || (*s).client.is_none() {
        return;
    }
    request(s, "disconnect", Some(dap_args_disconnect(true)), on_disconnected, ReqData::None);
    if (*s).stop_timeout.is_none() {
        let id = glib::timeout_add_local_once(Duration::from_millis(STOP_WAIT_MS), move || {
            // SAFETY: debug_free() removes the timeout with the session
            unsafe {
                (*s).stop_timeout = None;
                end_session(s, Some(tr_cstr("The debug session ended")));
            }
        });
        (*s).stop_timeout = Some(id);
    }
}

// --- Stops: frames, scopes, variables ---

unsafe fn on_variables(msg: Option<&DapMessage>, r: &Req) {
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

unsafe fn fetch(app: *mut AppData, reference: i64, store: &gio::ListStore) {
    let s = session_of(app);
    if s.is_null() || (*s).client.is_none() || (*s).state != DEBUG_STATE_STOPPED {
        return;
    }
    request(s, "variables", Some(dap_args_variables(reference)), on_variables, ReqData::Store(store.clone()));
}

unsafe fn on_scopes(msg: Option<&DapMessage>, r: &Req) {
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
    debug_tab_set_scopes((*r.s).app, Some(&store));
}

/// A frame's file when it has one that exists
fn frame_file(f: &DapFrame) -> Option<&str> {
    f.path.as_deref().filter(|p| std::path::Path::new(p).exists())
}

unsafe fn show_frame(s: S, index: c_uint) {
    let Some(f) = (*s).frames.get(index as usize).cloned() else { return };
    (*s).frame = index;
    match frame_file(&f).filter(|_| f.line > 0) {
        Some(path) => {
            let path = cstring(path.as_bytes());
            let tab = editor_open_at((*s).app, path.as_ptr(), f.line - 1, 0);
            show_current(s, tab, f.line);
        }
        None => clear_current(s),
    }
    request(s, "scopes", Some(dap_args_scopes(f.id)), on_scopes, ReqData::None);
}

unsafe extern "C" fn select_frame(app: *mut AppData, index: c_uint) {
    let s = session_of(app);
    if !s.is_null() && (*s).state == DEBUG_STATE_STOPPED {
        show_frame(s, index);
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

unsafe fn on_stack(msg: Option<&DapMessage>, r: &Req) {
    if !req_current(r) {
        return;
    }
    let s = r.s;
    (*s).frames = msg.filter(|m| m.success).and_then(|m| dap_parse_stack(m.body())).unwrap_or_default();
    if (*s).frames.is_empty() {
        report_failure(s, msg, tr_cstr("The call stack could not be read"));
        debug_tab_set_frames((*s).app, std::ptr::null(), 0);
        return;
    }
    let mut rows: Vec<CString> = Vec::new();
    let mut first_source = c_uint::MAX; // the first frame with a source shown (not a library)
    for (i, f) in (*s).frames.iter().enumerate() {
        rows.push(cstring(frame_text(f).as_bytes()));
        if first_source == c_uint::MAX && frame_file(f).is_some() {
            first_source = i as c_uint;
        }
    }
    let mut ptrs: Vec<*const c_char> = rows.iter().map(|r| r.as_ptr()).collect();
    ptrs.push(std::ptr::null());
    let shown = if first_source != c_uint::MAX { first_source } else { 0 };
    debug_tab_set_frames((*s).app, ptrs.as_ptr(), shown);
    show_frame(s, shown);
    let where_ = (*s).frames.get(shown as usize).map(frame_text).unwrap_or_default();
    let reason = match r.text() {
        None => where_,
        Some(why) => format!("{where_} ({})", String::from_utf8_lossy(why)),
    };
    set_state(s, DEBUG_STATE_STOPPED, Some(reason.as_bytes()));
}

unsafe fn ask_stack(s: S, reason: Option<&[u8]>) {
    let data = reason.map_or(ReqData::None, |r| ReqData::Text(r.to_vec()));
    request(s, "stackTrace", Some(dap_args_stack_trace((*s).thread_id, 64)), on_stack, data);
}

unsafe fn on_threads(msg: Option<&DapMessage>, r: &Req) {
    if !req_current(r) {
        return;
    }
    let threads = msg.filter(|m| m.success).and_then(|m| dap_parse_threads(m.body())).unwrap_or_default();
    if let Some(first) = threads.first() {
        (*r.s).thread_id = first.id;
        ask_stack(r.s, r.text());
    }
}

unsafe fn on_stopped(s: S, body: Option<&JsonValue>) {
    let Some(st) = dap_parse_stopped(body) else { return };
    (*s).state = DEBUG_STATE_STOPPED;
    debug_tab_reopen_closed((*s).app); // its tab back when it was closed
    let reason = cstring(st.text.as_deref().unwrap_or(&st.reason).as_bytes()).into_bytes();
    if st.thread_id > 0 {
        (*s).thread_id = st.thread_id;
        ask_stack(s, Some(&reason));
    } else {
        request(s, "threads", None, on_threads, ReqData::Text(reason));
    }
}

// --- Running ---

unsafe fn on_resumed(msg: Option<&DapMessage>, r: &Req) {
    if !req_current(r) {
        return;
    }
    if !msg.is_some_and(|m| m.success) {
        report_failure(r.s, msg, tr_cstr("The program could not go on"));
    }
}

unsafe fn resume(s: S, command: &str) {
    if (*s).client.is_none() || (*s).state != DEBUG_STATE_STOPPED {
        return;
    }
    request(s, command, Some(dap_args_thread((*s).thread_id)), on_resumed, ReqData::None);
    set_state_program(s, DEBUG_STATE_RUNNING);
    clear_current(s);
    debug_tab_set_scopes((*s).app, None);
}

unsafe fn on_paused(msg: Option<&DapMessage>, r: &Req) {
    on_resumed(msg, r);
}

unsafe fn pause_program(s: S) {
    if (*s).client.is_none() || (*s).state != DEBUG_STATE_RUNNING {
        return;
    }
    let thread = if (*s).thread_id > 0 { (*s).thread_id } else { 1 };
    request(s, "pause", Some(dap_args_thread(thread)), on_paused, ReqData::None);
}

unsafe fn on_evaluated(msg: Option<&DapMessage>, r: &Req) {
    if !req_current(r) {
        return;
    }
    let Some(msg) = msg.filter(|m| m.success) else {
        report_failure(r.s, msg, tr_cstr("Not evaluated"));
        return;
    };
    let (result, _) = dap_parse_evaluate(msg.body());
    append(r.s, format!("{}\n", result.unwrap_or_default()).as_bytes(), DEBUG_OUT_RESULT);
}

unsafe extern "C" fn evaluate(app: *mut AppData, expression: *const c_char) {
    let s = session_of(app);
    if s.is_null() || (*s).client.is_none() {
        return;
    }
    let mut frame: i64 = -1;
    if let Some(f) = (*s).frames.get((*s).frame as usize) {
        frame = f.id;
    }
    // GDB runs a "repl" expression as one of its commands, lldb-dap tries it
    // as one first: an expression is asked for ("watch"); debugpy's "repl"
    // also runs statements
    let context = if (*s).adapter == DEBUG_ADAPTER_DEBUGPY { "repl" } else { "watch" };
    let expression = String::from_utf8_lossy(cstr(expression).unwrap_or_default()).into_owned();
    request(s, "evaluate", Some(dap_args_evaluate(&expression, frame, Some(context))), on_evaluated, ReqData::None);
}

/// Start debugging the program of tab's file; ask: choose its program again
unsafe fn start(app: *mut AppData, tab: *mut EditorTab, ask: bool) {
    let s = session_of(app);
    if s.is_null() {
        return;
    }
    if (*s).client.is_some() {
        debug_tab_show(app, TRUE); // reopened when it was closed
        if (*s).state == DEBUG_STATE_STOPPED && !ask {
            resume(s, "continue");
        }
        return;
    }
    if (*s).pending.is_some() {
        app_notice(app, tr_static("Building before debugging…"), FALSE);
        return;
    }
    let Some(path) = (if tab.is_null() { None } else { cstr((*tab).path) }) else {
        msg_tab(app, tab, tr_static("Open a file of the program to debug, then F5"));
        return;
    };
    if vfs_is_remote(path) {
        msg_tab(app, tab, tr_static("Debugging on a remote machine is not supported yet"));
        return;
    }
    let kind = debug_launch_kind(path);
    if kind == DEBUG_KIND_NONE {
        msg_tab(app, tab, tr_static("No debugger for this kind of file"));
        return;
    }
    let root = code_index_project_root(path);
    if kind == DEBUG_KIND_PYTHON {
        start_python(s, tab, root);
        return;
    }
    let found = debug_launch_adapter(kind, &debug_find_in_path);
    if found.adapter == DEBUG_ADAPTER_NONE {
        msg_tab(app, tab, tr_static("Debugging needs lldb-dap, or GDB 14 or later (gdb -i dap)"));
        return;
    }
    // Compiled: built first (the project's task, as F7), then debugged
    // (without a project root nothing is debugged after the build, as the C)
    let build_first = (*s).configs.borrow_mut().get(&root_text(root.as_deref())).build_first;
    (*s).pending = root.map(|root| Pending { argv: found.argv, name: found.name, root, adapter: found.adapter, ask });
    if !build_first {
        built(app, TASK_RUN_NO_TASK);
        return;
    }
    app_notice(app, tr_static("Building before debugging…"), FALSE);
    task_run_build_then(app, Some(on_built), null_mut());
}

/// Start debugging the program of tab's file, or continue when paused
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and one of its tabs.
pub unsafe extern "C" fn debug_start_or_continue(app: *mut AppData, tab: *mut EditorTab) {
    start(app, tab, false);
}

/// The same, the program of a compiled project asked again (Ctrl+F5)
///
/// # Safety
/// As debug_start_or_continue().
pub unsafe extern "C" fn debug_choose_and_start(app: *mut AppData, tab: *mut EditorTab) {
    start(app, tab, true);
}

unsafe extern "C" fn act(app: *mut AppData, action: c_int) {
    let s = session_of(app);
    if s.is_null() {
        return;
    }
    match action {
        DEBUG_ACT_CONTINUE => debug_start_or_continue(app, editor_current_tab(app)),
        DEBUG_ACT_PAUSE => pause_program(s),
        DEBUG_ACT_STEP_OVER => resume(s, "next"),
        DEBUG_ACT_STEP_INTO => resume(s, "stepIn"),
        DEBUG_ACT_STEP_OUT => resume(s, "stepOut"),
        DEBUG_ACT_RESTART => {
            if !(*s).client.is_none() {
                (*s).restart = true;
                debug_stop(app);
            }
        }
        DEBUG_ACT_STOP => debug_stop(app),
        _ => {}
    }
}

/// Whether a session runs
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn debug_active(app: *mut AppData) -> Gboolean {
    let s = session_of(app);
    (!s.is_null() && !(*s).client.is_none()) as Gboolean
}

const KEY_F5: c_uint = gtk4::gdk::ffi::GDK_KEY_F5 as c_uint;
const KEY_F6: c_uint = gtk4::gdk::ffi::GDK_KEY_F6 as c_uint;
const KEY_F9: c_uint = gtk4::gdk::ffi::GDK_KEY_F9 as c_uint;
const KEY_F10: c_uint = gtk4::gdk::ffi::GDK_KEY_F10 as c_uint;
const KEY_F11: c_uint = gtk4::gdk::ffi::GDK_KEY_F11 as c_uint;
use gtk4::gdk::ffi::GDK_SHIFT_MASK as SHIFT_MASK;
use gtk4::gdk::ffi::GDK_CONTROL_MASK as CONTROL_MASK;
use gtk4::gdk::ffi::GDK_ALT_MASK as ALT_MASK;

/// The keys of debug_session.rs; TRUE when taken
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and one of its tabs.
pub unsafe extern "C" fn debug_handle_key(app: *mut AppData, tab: *mut EditorTab, keyval: c_uint, state: c_uint)
                                          -> Gboolean {
    let s = session_of(app);
    if s.is_null() {
        return FALSE;
    }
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
                act(app, DEBUG_ACT_RESTART);
            } else {
                return FALSE;
            }
            TRUE
        }
        KEY_F6 => {
            if mods != 0 || (*s).client.is_none() {
                return FALSE;
            }
            pause_program(s);
            TRUE
        }
        KEY_F9 => {
            if mods != 0 || tab.is_null() {
                return FALSE;
            }
            debug_toggle_breakpoint(app, tab);
            TRUE
        }
        KEY_F10 => {
            if mods != 0 || (*s).client.is_none() {
                return FALSE;
            }
            resume(s, "next");
            TRUE
        }
        KEY_F11 => {
            if (*s).client.is_none() {
                return FALSE;
            }
            if mods == 0 {
                resume(s, "stepIn");
            } else if mods == SHIFT_MASK {
                resume(s, "stepOut");
            } else {
                return FALSE;
            }
            TRUE
        }
        _ => FALSE,
    }
}

/// Set the gutter's mark functions and the Debug tab's actions (once)
///
/// # Safety
/// `app` is NULL or the application's data, alive until debug_free().
pub unsafe extern "C" fn debug_init(app: *mut AppData) {
    if app.is_null() || !(*app).debug.is_null() {
        return;
    }
    let configs = std::rc::Rc::new(std::cell::RefCell::new(DebugConfigStore::new(Some(config_file("debug.ini")))));
    let s = Box::into_raw(Box::new(DebugSession {
        app,
        breakpoints: Vec::new(),
        configs: configs.clone(),
        pending: None,
        client: None,
        generation: 0,
        state: DEBUG_STATE_IDLE,
        adapter: DEBUG_ADAPTER_NONE,
        adapter_name: String::new(),
        adapter_argv: Vec::new(),
        cwd: None,
        launch_args: None,
        program: None,
        caps: DapCapabilities::default(),
        restart: false,
        stop_timeout: None,
        thread_id: 0,
        frames: Vec::new(),
        frame: 0,
        cur_buffer: glib::WeakRef::new(),
        cur_line: 0,
    }));
    debug_config_view_set_store(Some(configs));
    (*app).debug = s.cast();
    diff_gutter_set_mark_funcs(Some(gutter_marks), Some(on_gutter_click), s.cast());
    let a = DebugTabActions { act: Some(act), select_frame: Some(select_frame), fetch: Some(fetch),
                              evaluate: Some(evaluate) };
    debug_tab_set_actions(Some(&a));
}

/// End the session, free the breakpoints (application exit)
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn debug_free(app: *mut AppData) {
    let s = session_of(app);
    if s.is_null() {
        return;
    }
    diff_gutter_set_mark_funcs(None, None, null_mut());
    drop((*s).client.take()); // closes its input: the adapter ends
    if let Some(timeout) = (*s).stop_timeout.take() {
        timeout.remove();
    }
    (*s).cur_buffer.set(None);
    (*s).frames.clear();
    (*s).breakpoints.clear();
    debug_config_view_set_store(None); // its changes written
    drop(Box::from_raw(s));
    (*app).debug = null_mut();
}
