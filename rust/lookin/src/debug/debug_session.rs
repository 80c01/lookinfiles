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
//!
//! Written on the C API of GTK, as the C was.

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
                              debug_var_get_type, debug_var_new, debug_var_set_unfold, DebugTabActions,
                              DEBUG_ACT_CONTINUE, DEBUG_ACT_PAUSE, DEBUG_ACT_RESTART, DEBUG_ACT_STEP_INTO,
                              DEBUG_ACT_STEP_OUT, DEBUG_ACT_STEP_OVER, DEBUG_ACT_STOP, DEBUG_OUT_ERROR,
                              DEBUG_OUT_INFO, DEBUG_OUT_PROGRAM, DEBUG_OUT_RESULT, DEBUG_STATE_IDLE,
                              DEBUG_STATE_RUNNING, DEBUG_STATE_STARTING, DEBUG_STATE_STOPPED};
use crate::gettext::{tr, tr_static};
use crate::jupyter::ipynb_python;
use crate::theme::text_tags::{text_tag_create, TagVal};
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area,
                             app_dialog_new_empty, app_dialog_run, app_dialog_set_default_response,
                             app_dialog_set_width};
use crate::widgets::diff_gutter::{diff_gutter_queue_draw_all, diff_gutter_set_mark_funcs,
                                  DIFF_GUTTER_MARK_BREAKPOINT, DIFF_GUTTER_MARK_CURRENT, DIFF_GUTTER_MARK_UNVERIFIED};
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const CURRENT_TAG: &CStr = c"debug-current-line";
const ATTACHED_KEY: &CStr = c"lookin-debug-attached";
const STOP_WAIT_MS: c_uint = 2000;

use crate::debug::debug_launch::{DEBUG_ADAPTER_DEBUGPY, DEBUG_ADAPTER_GDB, DEBUG_ADAPTER_NONE,
                                 DEBUG_KIND_NONE, DEBUG_KIND_PYTHON};

use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK};

const FILE_TEST_IS_REGULAR: gffi::GFileTest = gffi::G_FILE_TEST_IS_REGULAR;
const FILE_TEST_IS_DIR: gffi::GFileTest = gffi::G_FILE_TEST_IS_DIR;
const FILE_TEST_IS_EXECUTABLE: gffi::GFileTest = gffi::G_FILE_TEST_IS_EXECUTABLE;

#[path = "debug_session_start.rs"]
mod start;
use start::*;

struct Breakpoint {
    path: *mut c_char,              // canonical
    line: c_int,                    // 1-based, as last known
    buffer: *mut gtk::GtkTextBuffer, // weak: the open tab's, or NULL
    mark: *mut gtk::GtkTextMark,    // at the line's start in buffer
    verified: bool,                 // the adapter took it (TRUE outside a session)
}

struct DebugSession {
    app: *mut AppData,
    breakpoints: Vec<*mut Breakpoint>,
    configs: DebugConfigShared, // the projects' configurations, kept in debug.ini
    // The build before debugging a compiled program (pending_root set)
    pending_argv: *mut *mut c_char,
    pending_name: *mut c_char,
    pending_root: *mut c_char,
    pending_adapter: c_int,
    pending_ask: bool,
    // The session
    client: Option<DapClient>,
    generation: c_uint, // bumped at each start and end: older answers dropped
    state: c_int,
    adapter: c_int,
    adapter_name: *mut c_char,
    adapter_argv: *mut *mut c_char,
    cwd: *mut c_char,
    launch_args: *mut c_char, // to restart
    program: *mut c_char,     // shown in the tab
    caps: DapCapabilities,
    restart: bool, // start again once ended
    stop_timeout: c_uint,
    thread_id: i64,
    frames: Vec<DapFrame>, // of the last stop
    frame: c_uint,          // the frame shown
    cur_buffer: *mut gtk::GtkTextBuffer, // weak: where the current line is shown
    cur_line: c_int,        // 1-based, 0: none
}

type S = *mut DebugSession;

unsafe fn session_of(app: *mut AppData) -> S {
    if app.is_null() {
        null_mut()
    } else {
        (*app).debug as S
    }
}

/// A C string as text ("" for NULL)
unsafe fn c_text(p: *const c_char) -> String {
    String::from_utf8_lossy(crate::glib::cstr(p).unwrap_or_default()).into_owned()
}

/// A path as a C string (NULL for none)
fn c_path(p: Option<Vec<u8>>) -> *mut c_char {
    p.map_or(null_mut(), |p| crate::glib::strdup(&p))
}

/// Strings as a g_strfreev() vector
fn c_strv<S: AsRef<[u8]>>(v: &[S]) -> *mut *mut c_char {
    crate::glib::strv(&v.iter().map(|a| a.as_ref()).collect::<Vec<&[u8]>>())
}

/// The strings of a NULL-ended vector (none for NULL)
unsafe fn strv_vec(v: *const *mut c_char) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut p = v;
    while !p.is_null() && !(*p).is_null() {
        out.push(CStr::from_ptr(*p).to_bytes().to_vec());
        p = p.add(1);
    }
    out
}

/// A message of the debugger (the window's notice: the editor modes call
/// the debugger, it does not call them back)
unsafe fn msg_tab(app: *mut AppData, _tab: *mut EditorTab, text: *const c_char) {
    app_notice(app, text, FALSE);
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

unsafe fn add_weak(object: *mut gtk::GtkTextBuffer, location: *mut *mut gtk::GtkTextBuffer) {
    gobject::g_object_add_weak_pointer(object.cast(), location.cast());
}

unsafe fn remove_weak(object: *mut gtk::GtkTextBuffer, location: *mut *mut gtk::GtkTextBuffer) {
    gobject::g_object_remove_weak_pointer(object.cast(), location.cast());
}

unsafe fn iter() -> gtk::GtkTextIter {
    std::mem::zeroed()
}

// --- Breakpoints in the buffers ---

unsafe fn breakpoint_free(bp: *mut Breakpoint) {
    let mut bp = Box::from_raw(bp);
    if !bp.buffer.is_null() && !bp.mark.is_null() {
        gtk::gtk_text_buffer_delete_mark(bp.buffer, bp.mark);
    }
    if !bp.buffer.is_null() {
        remove_weak(bp.buffer, &mut bp.buffer);
    }
    gffi::g_free(bp.path.cast());
}

unsafe fn line_of(bp: *const Breakpoint) -> c_int {
    if !(*bp).buffer.is_null() && !(*bp).mark.is_null() {
        let mut it = iter();
        gtk::gtk_text_buffer_get_iter_at_mark((*bp).buffer, &mut it, (*bp).mark);
        return gtk::gtk_text_iter_get_line(&it) + 1;
    }
    (*bp).line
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

unsafe fn place_mark(bp: *mut Breakpoint, buffer: *mut gtk::GtkTextBuffer) {
    let lines = gtk::gtk_text_buffer_get_line_count(buffer);
    let mut it = iter();
    gtk::gtk_text_buffer_get_iter_at_line(buffer, &mut it, clamp((*bp).line - 1, 0, lines - 1));
    (*bp).buffer = buffer;
    add_weak(buffer, &mut (*bp).buffer);
    (*bp).mark = gtk::gtk_text_buffer_create_mark(buffer, null(), &it, TRUE);
}

/// The edits move the lines: keep the last known ones (for a closed tab)
unsafe extern "C" fn on_buffer_changed(buffer: *mut gtk::GtkTextBuffer, data: *mut c_void) {
    let s = session_of(data.cast()); // the app: the session may be gone (exit)
    if s.is_null() {
        return;
    }
    for &bp in &(*s).breakpoints {
        if (*bp).buffer == buffer {
            (*bp).line = line_of(bp);
        }
    }
}

unsafe fn buffer_path(s: S, buffer: *mut gtk::GtkTextBuffer) -> *const c_char {
    let mut l = (*(*s).app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && (*t).buffer == buffer {
            return (*t).path;
        }
        l = (*l).next;
    }
    null()
}

/// Put the marks of the breakpoints of buffer's file in it (once)
unsafe fn attach_buffer(s: S, buffer: *mut gtk::GtkTextBuffer) {
    if !gobject::g_object_get_data(buffer.cast(), ATTACHED_KEY.as_ptr()).is_null() {
        return;
    }
    let path = buffer_path(s, buffer);
    if path.is_null() {
        return;
    }
    gobject::g_object_set_data(buffer.cast(), ATTACHED_KEY.as_ptr(), 1 as *mut c_void);
    type Changed = unsafe extern "C" fn(*mut gtk::GtkTextBuffer, *mut c_void);
    connect(buffer.cast(), c"changed", on_buffer_changed as Changed as *const (), (*s).app.cast());
    let canon = gffi::g_canonicalize_filename(path, null());
    for &bp in &(*s).breakpoints {
        if (*bp).buffer.is_null() && libc::strcmp((*bp).path, canon) == 0 {
            place_mark(bp, buffer);
        }
    }
    gffi::g_free(canon.cast());
}

unsafe extern "C" fn gutter_marks(view: *mut gtk::GtkTextView, line: c_int, data: *mut c_void) -> c_uint {
    let s = data as S;
    let buffer = gtk::gtk_text_view_get_buffer(view);
    attach_buffer(s, buffer);
    let mut marks: c_uint = 0;
    for &bp in &(*s).breakpoints {
        if (*bp).buffer != buffer || line_of(bp) != line + 1 {
            continue;
        }
        marks |= DIFF_GUTTER_MARK_BREAKPOINT;
        if !(*bp).verified {
            marks |= DIFF_GUTTER_MARK_UNVERIFIED;
        }
    }
    if (*s).cur_buffer == buffer && (*s).cur_line == line + 1 {
        marks |= DIFF_GUTTER_MARK_CURRENT;
    }
    marks
}

unsafe fn toggle_at(s: S, path: *const c_char, buffer: *mut gtk::GtkTextBuffer, line: c_int) {
    let canon = gffi::g_canonicalize_filename(path, null());
    if !buffer.is_null() {
        attach_buffer(s, buffer);
    }
    let mut removed = false;
    for i in 0..(*s).breakpoints.len() {
        let bp = (&(*s).breakpoints)[i];
        if libc::strcmp((*bp).path, canon) == 0 && line_of(bp) == line {
            (*s).breakpoints.remove(i);
            breakpoint_free(bp);
            removed = true;
            break;
        }
    }
    if !removed {
        let bp = Box::into_raw(Box::new(Breakpoint {
            path: gffi::g_strdup(canon),
            line,
            buffer: null_mut(),
            mark: null_mut(),
            verified: (*s).client.is_none(),
        }));
        if !buffer.is_null() {
            place_mark(bp, buffer);
        }
        (*s).breakpoints.push(bp);
    }
    if !(*s).client.is_none() {
        send_breakpoints(s, canon);
    }
    diff_gutter_queue_draw_all();
    gffi::g_free(canon.cast());
}

unsafe extern "C" fn on_gutter_click(view: *mut gtk::GtkTextView, line: c_int, data: *mut c_void) {
    let s = data as S;
    let buffer = gtk::gtk_text_view_get_buffer(view);
    let path = buffer_path(s, buffer);
    if !path.is_null() {
        toggle_at(s, path, buffer, line + 1);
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
    let mut cur = iter();
    gtk::gtk_text_buffer_get_iter_at_mark((*tab).buffer, &mut cur, gtk::gtk_text_buffer_get_insert((*tab).buffer));
    toggle_at(s, (*tab).path, (*tab).buffer, gtk::gtk_text_iter_get_line(&cur) + 1);
}

// --- The current line ---

unsafe fn clear_current(s: S) {
    if !(*s).cur_buffer.is_null() {
        let (mut a, mut b) = (iter(), iter());
        gtk::gtk_text_buffer_get_bounds((*s).cur_buffer, &mut a, &mut b);
        gtk::gtk_text_buffer_remove_tag_by_name((*s).cur_buffer, CURRENT_TAG.as_ptr(), &a, &b);
        remove_weak((*s).cur_buffer, &mut (*s).cur_buffer);
        (*s).cur_buffer = null_mut();
    }
    (*s).cur_line = 0;
    diff_gutter_queue_draw_all();
}

/// text_tag_create() with one string property (a role)
unsafe fn tag_create(buf: *mut gtk::GtkTextBuffer, name: &CStr, property: &CStr, value: &CStr) {
    text_tag_create(&gtk4::glib::translate::from_glib_none(buf), Some(name), false, &[(property, TagVal::S(value))]);
}

unsafe fn show_current(s: S, tab: *mut EditorTab, line: c_int) {
    clear_current(s);
    if tab.is_null() || (*tab).buffer.is_null() || line <= 0 {
        return;
    }
    let buf = (*tab).buffer;
    if gtk::gtk_text_tag_table_lookup(gtk::gtk_text_buffer_get_tag_table(buf), CURRENT_TAG.as_ptr()).is_null() {
        tag_create(buf, CURRENT_TAG, c"paragraph-background", c"@highlight");
    }
    let mut a = iter();
    let lines = gtk::gtk_text_buffer_get_line_count(buf);
    gtk::gtk_text_buffer_get_iter_at_line(buf, &mut a, clamp(line - 1, 0, lines - 1));
    let mut b = a;
    if gtk::gtk_text_iter_ends_line(&b) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut b);
    }
    if gtk::gtk_text_iter_is_end(&b) == FALSE {
        gtk::gtk_text_iter_forward_char(&mut b);
    }
    gtk::gtk_text_buffer_apply_tag_by_name(buf, CURRENT_TAG.as_ptr(), &a, &b);
    (*s).cur_buffer = buf;
    add_weak(buf, &mut (*s).cur_buffer);
    (*s).cur_line = line;
    diff_gutter_queue_draw_all();
}

// --- Requests ---

/// Data of a request: dropped when the session it belongs to ended
struct Req {
    s: S,
    generation: c_uint,
    data: *mut c_void, // a GListStore to fill (variables), or a path
    destroy: Option<unsafe extern "C" fn(*mut c_void)>,
}

unsafe extern "C" fn req_free(p: *mut c_void) {
    let r = Box::from_raw(p as *mut Req);
    if let Some(destroy) = r.destroy {
        if !r.data.is_null() {
            destroy(r.data);
        }
    }
}

unsafe fn req_current(r: *const Req) -> bool {
    (*(*r).s).client.is_some() && (*r).generation == (*(*r).s).generation
}

/// A request's answer handler: the answer (None: the adapter went), its Req
type Answer = unsafe fn(Option<&DapMessage>, *mut Req);

unsafe fn request(s: S, command: &str, args: Option<String>, func: Answer, data: *mut c_void,
                  destroy: Option<unsafe extern "C" fn(*mut c_void)>) {
    let Some(client) = &(*s).client else {
        if let Some(destroy) = destroy.filter(|_| !data.is_null()) {
            destroy(data);
        }
        return;
    };
    let r = Box::into_raw(Box::new(Req { s, generation: (*s).generation, data, destroy }));
    struct Owned(*mut Req);
    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: the Req of this request, freed once
            unsafe { req_free(self.0.cast()) };
        }
    }
    let owned = Owned(r);
    dap_client_request(client, command, args.as_deref(),
                       Some(Box::new(move |_c: &DapClient, msg: Option<&DapMessage>| {
                           let owned = owned; // the whole guard, not its field
                           // SAFETY: the Req lives until owned goes (after the call)
                           unsafe { func(msg, owned.0) };
                       })));
}

unsafe extern "C" fn free_g(p: *mut c_void) {
    gffi::g_free(p);
}

unsafe extern "C" fn unref_object(p: *mut c_void) {
    gobject::g_object_unref(p.cast());
}

unsafe fn set_state(s: S, state: c_int, text: *const c_char) {
    (*s).state = state;
    debug_tab_set_state((*s).app, state, text);
}

unsafe fn report_failure(s: S, msg: Option<&DapMessage>, what: *const c_char) {
    let message = msg.and_then(|m| m.message.as_deref()).filter(|m| !m.is_empty()).map(|m| crate::glib::cstring(m.as_bytes()));
    let why = if msg.is_none() {
        tr_static("the debug adapter ended")
    } else if let Some(m) = &message {
        m.as_ptr()
    } else {
        tr_static("failed")
    };
    let text = gffi::g_strdup_printf(c"%s: %s\n".as_ptr(), what, why);
    debug_tab_append((*s).app, text, DEBUG_OUT_ERROR);
    gffi::g_free(text.cast());
}

// --- Ending ---

unsafe fn end_session(s: S, why: *const c_char) {
    let Some(client) = (*s).client.take() else { return };
    (*s).generation = (*s).generation.wrapping_add(1);
    gtk4::glib::idle_add_local_once(move || drop(client)); // never from its own callback
    if (*s).stop_timeout != 0 {
        gffi::g_source_remove((*s).stop_timeout);
        (*s).stop_timeout = 0;
    }
    clear_current(s);
    (*s).frames.clear();
    (*s).thread_id = 0;
    for &bp in &(*s).breakpoints {
        (*bp).verified = true;
    }
    diff_gutter_queue_draw_all();
    if !why.is_null() {
        let text = gffi::g_strdup_printf(c"%s\n".as_ptr(), why);
        debug_tab_append((*s).app, text, DEBUG_OUT_INFO);
        gffi::g_free(text.cast());
    }
    set_state(s, DEBUG_STATE_IDLE, null());
    if (*s).restart {
        (*s).restart = false;
        launch(s);
    }
}

unsafe extern "C" fn on_stop_timeout(data: *mut c_void) -> Gboolean {
    let s = data as S;
    (*s).stop_timeout = 0;
    end_session(s, tr_static("The debug session ended"));
    gffi::G_SOURCE_REMOVE
}

unsafe fn on_disconnected(_msg: Option<&DapMessage>, r: *mut Req) {
    if req_current(r) {
        end_session((*r).s, tr_static("The debug session ended"));
    }
}

/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn debug_stop(app: *mut AppData) {
    let s = session_of(app);
    if s.is_null() || (*s).client.is_none() {
        return;
    }
    request(s, "disconnect", Some(dap_args_disconnect(true)), on_disconnected, null_mut(), None);
    if (*s).stop_timeout == 0 {
        (*s).stop_timeout = gffi::g_timeout_add(STOP_WAIT_MS, Some(on_stop_timeout), s.cast());
    }
}

// --- Stops: frames, scopes, variables ---

unsafe fn on_variables(msg: Option<&DapMessage>, r: *mut Req) {
    if !req_current(r) {
        return;
    }
    let store = (*r).data as *mut gio::GListStore;
    let ok = msg.is_some_and(|m| m.success);
    let vars = if ok { msg.and_then(|m| dap_parse_variables(m.body())).unwrap_or_default() } else { Vec::new() };
    for v in &vars {
        let (name, value) = (crate::glib::cstring(v.name.as_bytes()), crate::glib::cstring(v.value.as_bytes()));
        let kind = v.kind.as_ref().map(|k| crate::glib::cstring(k.as_bytes()));
        let item = debug_var_new(name.as_ptr(), value.as_ptr(), kind.as_ref().map_or(null(), |k| k.as_ptr()), v.reference);
        gio::g_list_store_append(store, item.cast());
        gobject::g_object_unref(item.cast());
    }
    if vars.is_empty() {
        let text = if msg.is_some_and(|m| !m.success) { tr_static("(not available)") } else { tr_static("(empty)") };
        let none = debug_var_new(text, null(), null(), 0);
        gio::g_list_store_append(store, none.cast());
        gobject::g_object_unref(none.cast());
    }
}

unsafe extern "C" fn fetch(app: *mut AppData, reference: i64, store: *mut gio::GListStore) {
    let s = session_of(app);
    if s.is_null() || (*s).client.is_none() || (*s).state != DEBUG_STATE_STOPPED {
        return;
    }
    let data = gobject::g_object_ref(store.cast());
    request(s, "variables", Some(dap_args_variables(reference)), on_variables, data.cast(), Some(unref_object));
}

unsafe fn on_scopes(msg: Option<&DapMessage>, r: *mut Req) {
    if !req_current(r) {
        return;
    }
    let scopes = msg.filter(|m| m.success).and_then(|m| dap_parse_scopes(m.body())).unwrap_or_default();
    let store = gio::g_list_store_new(debug_var_get_type());
    for sc in &scopes {
        let name = crate::glib::cstring(sc.name.as_bytes());
        let item = debug_var_new(name.as_ptr(), null(), null(), sc.reference);
        debug_var_set_unfold(item, (!sc.expensive && !sc.name.eq_ignore_ascii_case("registers")) as Gboolean);
        gio::g_list_store_append(store, item.cast());
        gobject::g_object_unref(item.cast());
    }
    debug_tab_set_scopes((*(*r).s).app, store);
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
            let path = crate::glib::cstring(path.as_bytes());
            let tab = editor_open_at((*s).app, path.as_ptr(), f.line - 1, 0);
            show_current(s, tab, f.line);
        }
        None => clear_current(s),
    }
    request(s, "scopes", Some(dap_args_scopes(f.id)), on_scopes, null_mut(), None);
}

unsafe extern "C" fn select_frame(app: *mut AppData, index: c_uint) {
    let s = session_of(app);
    if !s.is_null() && (*s).state == DEBUG_STATE_STOPPED {
        show_frame(s, index);
    }
}

/// "name  file:line", or the name for a frame without a source (caller frees)
fn frame_text(f: &DapFrame) -> String {
    match &f.path {
        None => f.name.clone(),
        Some(path) => {
            format!("{}  {}:{}", f.name, dap_path_basename(path), f.line)
        }
    }
}

unsafe fn on_stack(msg: Option<&DapMessage>, r: *mut Req) {
    if !req_current(r) {
        return;
    }
    let s = (*r).s;
    (*s).frames = msg.filter(|m| m.success).and_then(|m| dap_parse_stack(m.body())).unwrap_or_default();
    if (*s).frames.is_empty() {
        report_failure(s, msg, tr_static("The call stack could not be read"));
        debug_tab_set_frames((*s).app, null(), 0);
        return;
    }
    let mut rows: Vec<std::ffi::CString> = Vec::new();
    let mut first_source = c_uint::MAX; // the first frame with a source shown (not a library)
    for (i, f) in (*s).frames.iter().enumerate() {
        rows.push(crate::glib::cstring(frame_text(f).as_bytes()));
        if first_source == c_uint::MAX && frame_file(f).is_some() {
            first_source = i as c_uint;
        }
    }
    let mut ptrs: Vec<*const c_char> = rows.iter().map(|r| r.as_ptr()).collect();
    ptrs.push(null());
    let shown = if first_source != c_uint::MAX { first_source } else { 0 };
    debug_tab_set_frames((*s).app, ptrs.as_ptr(), shown);
    show_frame(s, shown);
    let where_ = (*s).frames.get(shown as usize).map(frame_text).unwrap_or_default();
    let reason = match crate::glib::cstr((*r).data as *const c_char) {
        None => where_,
        Some(why) => format!("{where_} ({})", String::from_utf8_lossy(why)),
    };
    let reason = crate::glib::cstring(reason.as_bytes());
    set_state(s, DEBUG_STATE_STOPPED, reason.as_ptr());
}

unsafe fn ask_stack(s: S, reason: *const c_char) {
    request(s, "stackTrace", Some(dap_args_stack_trace((*s).thread_id, 64)), on_stack, gffi::g_strdup(reason).cast(),
            Some(free_g));
}

unsafe fn on_threads(msg: Option<&DapMessage>, r: *mut Req) {
    if !req_current(r) {
        return;
    }
    let threads = msg.filter(|m| m.success).and_then(|m| dap_parse_threads(m.body())).unwrap_or_default();
    if let Some(first) = threads.first() {
        (*(*r).s).thread_id = first.id;
        ask_stack((*r).s, (*r).data as *const c_char);
    }
}

unsafe fn on_stopped(s: S, body: Option<&JsonValue>) {
    let Some(st) = dap_parse_stopped(body) else { return };
    (*s).state = DEBUG_STATE_STOPPED;
    debug_tab_reopen_closed((*s).app); // its tab back when it was closed
    let reason = crate::glib::cstring(st.text.as_deref().unwrap_or(&st.reason).as_bytes());
    if st.thread_id > 0 {
        (*s).thread_id = st.thread_id;
        ask_stack(s, reason.as_ptr());
    } else {
        request(s, "threads", None, on_threads, gffi::g_strdup(reason.as_ptr()).cast(), Some(free_g));
    }
}

// --- Running ---

unsafe fn on_resumed(msg: Option<&DapMessage>, r: *mut Req) {
    if !req_current(r) {
        return;
    }
    if !msg.is_some_and(|m| m.success) {
        report_failure((*r).s, msg, tr_static("The program could not go on"));
    }
}

unsafe fn resume(s: S, command: &str) {
    if (*s).client.is_none() || (*s).state != DEBUG_STATE_STOPPED {
        return;
    }
    request(s, command, Some(dap_args_thread((*s).thread_id)), on_resumed, null_mut(), None);
    set_state(s, DEBUG_STATE_RUNNING, (*s).program);
    clear_current(s);
    debug_tab_set_scopes((*s).app, null_mut());
}

unsafe fn on_paused(msg: Option<&DapMessage>, r: *mut Req) {
    on_resumed(msg, r);
}

unsafe fn pause_program(s: S) {
    if (*s).client.is_none() || (*s).state != DEBUG_STATE_RUNNING {
        return;
    }
    let thread = if (*s).thread_id > 0 { (*s).thread_id } else { 1 };
    request(s, "pause", Some(dap_args_thread(thread)), on_paused, null_mut(), None);
}

unsafe fn on_evaluated(msg: Option<&DapMessage>, r: *mut Req) {
    if !req_current(r) {
        return;
    }
    let Some(msg) = msg.filter(|m| m.success) else {
        report_failure((*r).s, msg, tr_static("Not evaluated"));
        return;
    };
    let (result, _) = dap_parse_evaluate(msg.body());
    let line = crate::glib::cstring(format!("{}\n", result.unwrap_or_default()).as_bytes());
    debug_tab_append((*(*r).s).app, line.as_ptr(), DEBUG_OUT_RESULT);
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
    let expression = String::from_utf8_lossy(crate::glib::cstr(expression).unwrap_or_default()).into_owned();
    request(s, "evaluate", Some(dap_args_evaluate(&expression, frame, Some(context))), on_evaluated, null_mut(), None);
}

/// Start debugging the program of tab's file; ask: choose its program again
unsafe fn start(app: *mut AppData, tab: *mut EditorTab, ask: bool) {
    let s = session_of(app);
    if s.is_null() {
        return;
    }
    if !(*s).client.is_none() {
        debug_tab_show(app, TRUE); // reopened when it was closed
        if (*s).state == DEBUG_STATE_STOPPED && !ask {
            resume(s, "continue");
        }
        return;
    }
    if !(*s).pending_root.is_null() {
        app_notice(app, tr_static("Building before debugging…"), FALSE);
        return;
    }
    if tab.is_null() || (*tab).path.is_null() {
        msg_tab(app, tab, tr_static("Open a file of the program to debug, then F5"));
        return;
    }
    if vfs_is_remote(crate::glib::cstr((*tab).path).unwrap_or_default()) {
        msg_tab(app, tab, tr_static("Debugging on a remote machine is not supported yet"));
        return;
    }
    let kind = debug_launch_kind(crate::glib::cstr((*tab).path).unwrap_or_default());
    if kind == DEBUG_KIND_NONE {
        msg_tab(app, tab, tr_static("No debugger for this kind of file"));
        return;
    }
    let root = code_index_project_root(crate::glib::cstr((*tab).path).unwrap_or_default()).map_or(std::ptr::null_mut(), |r| crate::glib::strdup(&r));
    if kind == DEBUG_KIND_PYTHON {
        start_python(s, tab, root);
        return;
    }
    let found = debug_launch_adapter(kind, &debug_find_in_path);
    let (adapter, argv, name) = (found.adapter, c_strv(&found.argv), crate::glib::strdup(found.name.as_bytes()));
    if adapter == DEBUG_ADAPTER_NONE {
        gffi::g_strfreev(argv);
        gffi::g_free(name.cast());
        msg_tab(app, tab, tr_static("Debugging needs lldb-dap, or GDB 14 or later (gdb -i dap)"));
        gffi::g_free(root.cast());
        return;
    }
    // Compiled: built first (the project's task, as F7), then debugged
    (*s).pending_argv = argv;
    (*s).pending_name = name;
    (*s).pending_root = root;
    (*s).pending_adapter = adapter;
    (*s).pending_ask = ask;
    if !(*s).configs.borrow_mut().get(&c_text(root)).build_first {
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
    let file = config_file(c"debug.ini");
    let configs = std::rc::Rc::new(std::cell::RefCell::new(DebugConfigStore::new(
        crate::glib::cstr(file).map(crate::glib::path_from_bytes))));
    gffi::g_free(file.cast());
    let s = Box::into_raw(Box::new(DebugSession {
        app,
        breakpoints: Vec::new(),
        configs: configs.clone(),
        pending_argv: null_mut(),
        pending_name: null_mut(),
        pending_root: null_mut(),
        pending_adapter: DEBUG_ADAPTER_NONE,
        pending_ask: false,
        client: None,
        generation: 0,
        state: DEBUG_STATE_IDLE,
        adapter: DEBUG_ADAPTER_NONE,
        adapter_name: null_mut(),
        adapter_argv: null_mut(),
        cwd: null_mut(),
        launch_args: null_mut(),
        program: null_mut(),
        caps: DapCapabilities::default(),
        restart: false,
        stop_timeout: 0,
        thread_id: 0,
        frames: Vec::new(),
        frame: 0,
        cur_buffer: null_mut(),
        cur_line: 0,
    }));
    debug_config_view_set_store(Some(configs));
    (*app).debug = s.cast();
    diff_gutter_set_mark_funcs(Some(gutter_marks), Some(on_gutter_click), s.cast());
    let a = DebugTabActions { act: Some(act), select_frame: Some(select_frame), fetch: Some(fetch),
                              evaluate: Some(evaluate) };
    debug_tab_set_actions(&a);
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
    if (*s).stop_timeout != 0 {
        gffi::g_source_remove((*s).stop_timeout);
    }
    if !(*s).cur_buffer.is_null() {
        remove_weak((*s).cur_buffer, &mut (*s).cur_buffer);
    }
    (*s).frames.clear();
    for bp in std::mem::take(&mut (*s).breakpoints) {
        breakpoint_free(bp);
    }
    debug_config_view_set_store(None); // its changes written
    let s = Box::from_raw(s);
    gffi::g_strfreev(s.pending_argv);
    gffi::g_free(s.pending_name.cast());
    gffi::g_free(s.pending_root.cast());
    gffi::g_strfreev(s.adapter_argv);
    gffi::g_free(s.adapter_name.cast());
    gffi::g_free(s.cwd.cast());
    gffi::g_free(s.launch_args.cast());
    gffi::g_free(s.program.cast());
    (*app).debug = null_mut();
}
