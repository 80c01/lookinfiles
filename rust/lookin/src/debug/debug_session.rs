//! The debugger (src/debug/debug_session.h, docs/debugger.md): one debug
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
use crate::core::app_paths::app_config_dir;
use crate::core::app_types::{AppData, EditorTab};
use crate::core::vfs::vfs_is_remote;
use crate::debug::dap_client::{dap_client_free, dap_client_new, dap_client_request, DapClient, DapResponseFunc};
use crate::debug::dap_protocol::{dap_args_disconnect, dap_args_evaluate, dap_args_initialize, dap_args_scopes,
                                 dap_args_set_breakpoints, dap_args_stack_trace, dap_args_thread, dap_args_variables,
                                 dap_parse_breakpoint_event, dap_parse_breakpoints, dap_parse_capabilities,
                                 dap_parse_evaluate, dap_parse_exited, dap_parse_output, dap_parse_scopes,
                                 dap_parse_stack, dap_parse_stopped, dap_parse_threads, dap_parse_variables,
                                 dap_stopped_clear, DapCapabilities, DapFrame, DapMessage, DapScope, DapStopped,
                                 DapThread, DapVariable};
use crate::debug::debug_config::{debug_config_merge_env, debug_config_path, debug_config_split_args,
                                 debug_config_split_env, debug_config_store_free, debug_config_store_get,
                                 debug_config_store_new, debug_config_store_save, DebugConfig, DebugConfigStore};
use crate::debug::debug_config_view::debug_config_view_set_store;
use crate::debug::debug_launch::{debug_launch_adapter, debug_launch_arguments, debug_launch_kind,
                                 debug_launch_programs, debug_launch_python, debug_launch_python_adapter,
                                 DebugLaunch};
use crate::debug::debug_tab::{debug_tab_append, debug_tab_clear, debug_tab_reopen_closed, debug_tab_set_actions,
                              debug_tab_set_frames, debug_tab_set_scopes, debug_tab_set_state, debug_tab_show,
                              debug_var_get_type, debug_var_new, debug_var_set_unfold, DebugTabActions,
                              DEBUG_ACT_CONTINUE, DEBUG_ACT_PAUSE, DEBUG_ACT_RESTART, DEBUG_ACT_STEP_INTO,
                              DEBUG_ACT_STEP_OUT, DEBUG_ACT_STEP_OVER, DEBUG_ACT_STOP, DEBUG_OUT_ERROR,
                              DEBUG_OUT_INFO, DEBUG_OUT_PROGRAM, DEBUG_OUT_RESULT, DEBUG_STATE_IDLE,
                              DEBUG_STATE_RUNNING, DEBUG_STATE_STARTING, DEBUG_STATE_STOPPED};
use crate::gettext::{tr, tr_static};
use crate::glib::{array_items, ptr_array_items, GArray, GPtrArray};
use crate::jupyter::ipynb_python::{ipynb_python_venv_environ, ipynb_python_venv_of};
use crate::theme::text_tags::text_tag_make;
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

/// DebugKind, DebugAdapter (debug_launch.h)
const DEBUG_KIND_NONE: c_int = 0;
const DEBUG_KIND_PYTHON: c_int = 2;
const DEBUG_ADAPTER_NONE: c_int = 0;
const DEBUG_ADAPTER_GDB: c_int = 2;
const DEBUG_ADAPTER_DEBUGPY: c_int = 3;

/// AppDialog responses
const APP_RESPONSE_OK: c_int = -5;
const APP_RESPONSE_CANCEL: c_int = -6;

const FILE_TEST_IS_REGULAR: gffi::GFileTest = gffi::G_FILE_TEST_IS_REGULAR;
const FILE_TEST_IS_DIR: gffi::GFileTest = gffi::G_FILE_TEST_IS_DIR;
const FILE_TEST_IS_EXECUTABLE: gffi::GFileTest = gffi::G_FILE_TEST_IS_EXECUTABLE;
const FILE_TEST_EXISTS: gffi::GFileTest = gffi::G_FILE_TEST_EXISTS;

#[path = "debug_session_start.rs"]
mod start;
use start::*;

extern "C" {
    fn g_find_program_in_path(program: *const c_char) -> *mut c_char;
}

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
    configs: *mut DebugConfigStore, // the projects' configurations, kept in debug.ini
    // The build before debugging a compiled program (pending_root set)
    pending_argv: *mut *mut c_char,
    pending_name: *mut c_char,
    pending_root: *mut c_char,
    pending_adapter: c_int,
    pending_ask: bool,
    // The session
    client: *mut DapClient,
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
    frames: *mut GPtrArray, // DapFrame* of the last stop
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
            verified: (*s).client.is_null(),
        }));
        if !buffer.is_null() {
            place_mark(bp, buffer);
        }
        (*s).breakpoints.push(bp);
    }
    if !(*s).client.is_null() {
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
#[no_mangle]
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
    let mut v: gobject::GValue = std::mem::zeroed();
    gobject::g_value_init(&mut v, gobject::G_TYPE_STRING);
    gobject::g_value_set_static_string(&mut v, value.as_ptr());
    let names = [property.as_ptr()];
    text_tag_make(buf, name.as_ptr(), FALSE, 1, names.as_ptr(), &v, null(), null());
    gobject::g_value_unset(&mut v);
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
    !(*(*r).s).client.is_null() && (*r).generation == (*(*r).s).generation
}

unsafe fn request(s: S, command: &CStr, args: *mut c_char, func: DapResponseFunc, data: *mut c_void,
                  destroy: Option<unsafe extern "C" fn(*mut c_void)>) {
    let r = Box::into_raw(Box::new(Req { s, generation: (*s).generation, data, destroy }));
    dap_client_request((*s).client, command.as_ptr(), args, Some(func), r.cast(), Some(req_free));
    gffi::g_free(args.cast());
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

unsafe fn report_failure(s: S, msg: *const DapMessage, what: *const c_char) {
    let why = if msg.is_null() {
        tr_static("the debug adapter ended")
    } else if !(*msg).message.is_null() && *(*msg).message != 0 {
        (*msg).message as *const c_char
    } else {
        tr_static("failed")
    };
    let text = gffi::g_strdup_printf(c"%s: %s\n".as_ptr(), what, why);
    debug_tab_append((*s).app, text, DEBUG_OUT_ERROR);
    gffi::g_free(text.cast());
}

// --- Ending ---

unsafe extern "C" fn free_client_idle(data: *mut c_void) -> Gboolean {
    dap_client_free(data.cast());
    gffi::G_SOURCE_REMOVE
}

unsafe fn end_session(s: S, why: *const c_char) {
    if (*s).client.is_null() {
        return;
    }
    (*s).generation = (*s).generation.wrapping_add(1);
    gffi::g_idle_add(Some(free_client_idle), (*s).client.cast()); // never from its own callback
    (*s).client = null_mut();
    if (*s).stop_timeout != 0 {
        gffi::g_source_remove((*s).stop_timeout);
        (*s).stop_timeout = 0;
    }
    clear_current(s);
    if !(*s).frames.is_null() {
        gffi::g_ptr_array_unref((*s).frames.cast());
        (*s).frames = null_mut();
    }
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

unsafe extern "C" fn on_disconnected(_c: *mut DapClient, _msg: *const DapMessage, data: *mut c_void) {
    let r = data as *mut Req;
    if req_current(r) {
        end_session((*r).s, tr_static("The debug session ended"));
    }
}

/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn debug_stop(app: *mut AppData) {
    let s = session_of(app);
    if s.is_null() || (*s).client.is_null() {
        return;
    }
    request(s, c"disconnect", dap_args_disconnect(TRUE), on_disconnected, null_mut(), None);
    if (*s).stop_timeout == 0 {
        (*s).stop_timeout = gffi::g_timeout_add(STOP_WAIT_MS, Some(on_stop_timeout), s.cast());
    }
}

// --- Stops: frames, scopes, variables ---

unsafe extern "C" fn on_variables(_c: *mut DapClient, msg: *const DapMessage, data: *mut c_void) {
    let r = data as *mut Req;
    if !req_current(r) {
        return;
    }
    let store = (*r).data as *mut gio::GListStore;
    let ok = !msg.is_null() && (*msg).success != FALSE;
    let vars = if ok { dap_parse_variables((*msg).body) } else { null_mut() };
    for &v in ptr_array_items::<DapVariable>(vars) {
        let item = debug_var_new((*v).name, (*v).value, (*v).kind, (*v).reference);
        gio::g_list_store_append(store, item.cast());
        gobject::g_object_unref(item.cast());
    }
    if vars.is_null() || (*vars).len == 0 {
        let text = if !msg.is_null() && (*msg).success == FALSE { tr_static("(not available)") } else { tr_static("(empty)") };
        let none = debug_var_new(text, null(), null(), 0);
        gio::g_list_store_append(store, none.cast());
        gobject::g_object_unref(none.cast());
    }
    if !vars.is_null() {
        gffi::g_ptr_array_unref(vars.cast());
    }
}

unsafe extern "C" fn fetch(app: *mut AppData, reference: i64, store: *mut gio::GListStore) {
    let s = session_of(app);
    if s.is_null() || (*s).client.is_null() || (*s).state != DEBUG_STATE_STOPPED {
        return;
    }
    let data = gobject::g_object_ref(store.cast());
    request(s, c"variables", dap_args_variables(reference), on_variables, data.cast(), Some(unref_object));
}

unsafe extern "C" fn on_scopes(_c: *mut DapClient, msg: *const DapMessage, data: *mut c_void) {
    let r = data as *mut Req;
    if !req_current(r) {
        return;
    }
    let scopes = if !msg.is_null() && (*msg).success != FALSE { dap_parse_scopes((*msg).body) } else { null_mut() };
    let store = gio::g_list_store_new(debug_var_get_type());
    for &sc in ptr_array_items::<DapScope>(scopes) {
        let item = debug_var_new((*sc).name, null(), null(), (*sc).reference);
        debug_var_set_unfold(item,
                             ((*sc).expensive == FALSE && gffi::g_ascii_strcasecmp((*sc).name, c"registers".as_ptr()) != 0)
                                 as Gboolean);
        gio::g_list_store_append(store, item.cast());
        gobject::g_object_unref(item.cast());
    }
    if !scopes.is_null() {
        gffi::g_ptr_array_unref(scopes.cast());
    }
    debug_tab_set_scopes((*(*r).s).app, store);
}

unsafe fn frame_at(s: S, index: c_uint) -> *mut DapFrame {
    *(*(*s).frames).pdata.add(index as usize) as *mut DapFrame
}

unsafe fn show_frame(s: S, index: c_uint) {
    if (*s).frames.is_null() || index >= (*(*s).frames).len {
        return;
    }
    (*s).frame = index;
    let f = frame_at(s, index);
    if !(*f).path.is_null() && (*f).line > 0 && gffi::g_file_test((*f).path, FILE_TEST_EXISTS) != FALSE {
        let tab = editor_open_at((*s).app, (*f).path, (*f).line - 1, 0);
        show_current(s, tab, (*f).line);
    } else {
        clear_current(s);
    }
    request(s, c"scopes", dap_args_scopes((*f).id), on_scopes, null_mut(), None);
}

unsafe extern "C" fn select_frame(app: *mut AppData, index: c_uint) {
    let s = session_of(app);
    if !s.is_null() && (*s).state == DEBUG_STATE_STOPPED {
        show_frame(s, index);
    }
}

/// "name  file:line", or the name for a frame without a source (caller frees)
unsafe fn frame_text(f: *const DapFrame) -> *mut c_char {
    let base = if (*f).path.is_null() { null_mut() } else { gffi::g_path_get_basename((*f).path) };
    let text = if base.is_null() {
        gffi::g_strdup((*f).name)
    } else {
        gffi::g_strdup_printf(c"%s  %s:%d".as_ptr(), (*f).name, base, (*f).line)
    };
    gffi::g_free(base.cast());
    text
}

unsafe extern "C" fn on_stack(_c: *mut DapClient, msg: *const DapMessage, data: *mut c_void) {
    let r = data as *mut Req;
    if !req_current(r) {
        return;
    }
    let s = (*r).s;
    if !(*s).frames.is_null() {
        gffi::g_ptr_array_unref((*s).frames.cast());
    }
    (*s).frames = if !msg.is_null() && (*msg).success != FALSE { dap_parse_stack((*msg).body) } else { null_mut() };
    if (*s).frames.is_null() || (*(*s).frames).len == 0 {
        report_failure(s, msg, tr_static("The call stack could not be read"));
        debug_tab_set_frames((*s).app, null(), 0);
        return;
    }
    let mut rows: Vec<*mut c_char> = Vec::new();
    let mut first_source = c_uint::MAX; // the first frame with a source shown (not a library)
    for (i, &f) in ptr_array_items::<DapFrame>((*s).frames).iter().enumerate() {
        rows.push(frame_text(f));
        if first_source == c_uint::MAX && !(*f).path.is_null() && gffi::g_file_test((*f).path, FILE_TEST_EXISTS) != FALSE {
            first_source = i as c_uint;
        }
    }
    rows.push(null_mut());
    let shown = if first_source != c_uint::MAX { first_source } else { 0 };
    debug_tab_set_frames((*s).app, rows.as_ptr() as *const *const c_char, shown);
    for &row in &rows {
        gffi::g_free(row.cast());
    }
    show_frame(s, shown);
    let f = frame_at(s, shown);
    let where_ = frame_text(f);
    let reason = if (*r).data.is_null() {
        gffi::g_strdup(where_)
    } else {
        gffi::g_strdup_printf(c"%s (%s)".as_ptr(), where_, (*r).data as *const c_char)
    };
    set_state(s, DEBUG_STATE_STOPPED, reason);
    gffi::g_free(reason.cast());
    gffi::g_free(where_.cast());
}

unsafe fn ask_stack(s: S, reason: *const c_char) {
    request(s, c"stackTrace", dap_args_stack_trace((*s).thread_id, 64), on_stack, gffi::g_strdup(reason).cast(),
            Some(free_g));
}

unsafe extern "C" fn on_threads(_c: *mut DapClient, msg: *const DapMessage, data: *mut c_void) {
    let r = data as *mut Req;
    if !req_current(r) {
        return;
    }
    let threads = if !msg.is_null() && (*msg).success != FALSE { dap_parse_threads((*msg).body) } else { null_mut() };
    if let Some(&first) = ptr_array_items::<DapThread>(threads).first() {
        (*(*r).s).thread_id = (*first).id;
        ask_stack((*r).s, (*r).data as *const c_char);
    }
    if !threads.is_null() {
        gffi::g_ptr_array_unref(threads.cast());
    }
}

unsafe fn on_stopped(s: S, body: *const JsonValue) {
    let mut st: DapStopped = std::mem::zeroed();
    if dap_parse_stopped(body, &mut st) == FALSE {
        return;
    }
    (*s).state = DEBUG_STATE_STOPPED;
    debug_tab_reopen_closed((*s).app); // its tab back when it was closed
    let reason = if st.text.is_null() { st.reason } else { st.text };
    if st.thread_id > 0 {
        (*s).thread_id = st.thread_id;
        ask_stack(s, reason);
    } else {
        request(s, c"threads", null_mut(), on_threads, gffi::g_strdup(reason).cast(), Some(free_g));
    }
    dap_stopped_clear(&mut st);
}

// --- Running ---

unsafe extern "C" fn on_resumed(_c: *mut DapClient, msg: *const DapMessage, data: *mut c_void) {
    let r = data as *mut Req;
    if !req_current(r) {
        return;
    }
    if msg.is_null() || (*msg).success == FALSE {
        report_failure((*r).s, msg, tr_static("The program could not go on"));
    }
}

unsafe fn resume(s: S, command: &CStr) {
    if (*s).client.is_null() || (*s).state != DEBUG_STATE_STOPPED {
        return;
    }
    request(s, command, dap_args_thread((*s).thread_id), on_resumed, null_mut(), None);
    set_state(s, DEBUG_STATE_RUNNING, (*s).program);
    clear_current(s);
    debug_tab_set_scopes((*s).app, null_mut());
}

unsafe extern "C" fn on_paused(c: *mut DapClient, msg: *const DapMessage, data: *mut c_void) {
    on_resumed(c, msg, data);
}

unsafe fn pause_program(s: S) {
    if (*s).client.is_null() || (*s).state != DEBUG_STATE_RUNNING {
        return;
    }
    let thread = if (*s).thread_id > 0 { (*s).thread_id } else { 1 };
    request(s, c"pause", dap_args_thread(thread), on_paused, null_mut(), None);
}

unsafe extern "C" fn on_evaluated(_c: *mut DapClient, msg: *const DapMessage, data: *mut c_void) {
    let r = data as *mut Req;
    if !req_current(r) {
        return;
    }
    if msg.is_null() || (*msg).success == FALSE {
        report_failure((*r).s, msg, tr_static("Not evaluated"));
        return;
    }
    let result = dap_parse_evaluate((*msg).body, null_mut());
    let line = gffi::g_strdup_printf(c"%s\n".as_ptr(), if result.is_null() { c"".as_ptr() } else { result });
    debug_tab_append((*(*r).s).app, line, DEBUG_OUT_RESULT);
    gffi::g_free(line.cast());
    gffi::g_free(result.cast());
}

unsafe extern "C" fn evaluate(app: *mut AppData, expression: *const c_char) {
    let s = session_of(app);
    if s.is_null() || (*s).client.is_null() {
        return;
    }
    let mut frame: i64 = -1;
    if !(*s).frames.is_null() && (*s).frame < (*(*s).frames).len {
        frame = (*frame_at(s, (*s).frame)).id;
    }
    // GDB runs a "repl" expression as one of its commands, lldb-dap tries it
    // as one first: an expression is asked for ("watch"); debugpy's "repl"
    // also runs statements
    let context = if (*s).adapter == DEBUG_ADAPTER_DEBUGPY { c"repl" } else { c"watch" };
    request(s, c"evaluate", dap_args_evaluate(expression, frame, context.as_ptr()), on_evaluated, null_mut(), None);
}

/// Start debugging the program of tab's file; ask: choose its program again
unsafe fn start(app: *mut AppData, tab: *mut EditorTab, ask: bool) {
    let s = session_of(app);
    if s.is_null() {
        return;
    }
    if !(*s).client.is_null() {
        debug_tab_show(app, TRUE); // reopened when it was closed
        if (*s).state == DEBUG_STATE_STOPPED && !ask {
            resume(s, c"continue");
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
    if vfs_is_remote((*tab).path) != FALSE {
        msg_tab(app, tab, tr_static("Debugging on a remote machine is not supported yet"));
        return;
    }
    let kind = debug_launch_kind((*tab).path);
    if kind == DEBUG_KIND_NONE {
        msg_tab(app, tab, tr_static("No debugger for this kind of file"));
        return;
    }
    let root = code_index_project_root((*tab).path);
    if kind == DEBUG_KIND_PYTHON {
        start_python(s, tab, root);
        return;
    }
    let mut argv: *mut *mut c_char = null_mut();
    let mut name: *mut c_char = null_mut();
    let adapter = debug_launch_adapter(kind, Some(g_find_program_in_path), &mut argv, &mut name);
    if adapter == DEBUG_ADAPTER_NONE {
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
    if (*debug_config_store_get((*s).configs, root)).build_first == FALSE {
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
#[no_mangle]
pub unsafe extern "C" fn debug_start_or_continue(app: *mut AppData, tab: *mut EditorTab) {
    start(app, tab, false);
}

/// The same, the program of a compiled project asked again (Ctrl+F5)
///
/// # Safety
/// As debug_start_or_continue().
#[no_mangle]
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
        DEBUG_ACT_STEP_OVER => resume(s, c"next"),
        DEBUG_ACT_STEP_INTO => resume(s, c"stepIn"),
        DEBUG_ACT_STEP_OUT => resume(s, c"stepOut"),
        DEBUG_ACT_RESTART => {
            if !(*s).client.is_null() {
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
#[no_mangle]
pub unsafe extern "C" fn debug_active(app: *mut AppData) -> Gboolean {
    let s = session_of(app);
    (!s.is_null() && !(*s).client.is_null()) as Gboolean
}

const KEY_F5: c_uint = 0xffc2;
const KEY_F6: c_uint = 0xffc3;
const KEY_F9: c_uint = 0xffc6;
const KEY_F10: c_uint = 0xffc7;
const KEY_F11: c_uint = 0xffc8;
const SHIFT_MASK: c_uint = 1 << 0;
const CONTROL_MASK: c_uint = 1 << 2;
const ALT_MASK: c_uint = 1 << 3;

/// The keys of debug_session.h; TRUE when taken
///
/// # Safety
/// `app` and `tab` are NULL or the application's data and one of its tabs.
#[no_mangle]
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
            if mods != 0 || (*s).client.is_null() {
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
            if mods != 0 || (*s).client.is_null() {
                return FALSE;
            }
            resume(s, c"next");
            TRUE
        }
        KEY_F11 => {
            if (*s).client.is_null() {
                return FALSE;
            }
            if mods == 0 {
                resume(s, c"stepIn");
            } else if mods == SHIFT_MASK {
                resume(s, c"stepOut");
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
#[no_mangle]
pub unsafe extern "C" fn debug_init(app: *mut AppData) {
    if app.is_null() || !(*app).debug.is_null() {
        return;
    }
    let file = config_file(c"debug.ini");
    let configs = debug_config_store_new(file);
    gffi::g_free(file.cast());
    let s = Box::into_raw(Box::new(DebugSession {
        app,
        breakpoints: Vec::new(),
        configs,
        pending_argv: null_mut(),
        pending_name: null_mut(),
        pending_root: null_mut(),
        pending_adapter: DEBUG_ADAPTER_NONE,
        pending_ask: false,
        client: null_mut(),
        generation: 0,
        state: DEBUG_STATE_IDLE,
        adapter: DEBUG_ADAPTER_NONE,
        adapter_name: null_mut(),
        adapter_argv: null_mut(),
        cwd: null_mut(),
        launch_args: null_mut(),
        program: null_mut(),
        caps: std::mem::zeroed(),
        restart: false,
        stop_timeout: 0,
        thread_id: 0,
        frames: null_mut(),
        frame: 0,
        cur_buffer: null_mut(),
        cur_line: 0,
    }));
    debug_config_view_set_store(configs);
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
#[no_mangle]
pub unsafe extern "C" fn debug_free(app: *mut AppData) {
    let s = session_of(app);
    if s.is_null() {
        return;
    }
    diff_gutter_set_mark_funcs(None, None, null_mut());
    if !(*s).client.is_null() {
        dap_client_free((*s).client); // closes its input: the adapter ends
        (*s).client = null_mut();
    }
    if (*s).stop_timeout != 0 {
        gffi::g_source_remove((*s).stop_timeout);
    }
    if !(*s).cur_buffer.is_null() {
        remove_weak((*s).cur_buffer, &mut (*s).cur_buffer);
    }
    if !(*s).frames.is_null() {
        gffi::g_ptr_array_unref((*s).frames.cast());
    }
    for bp in std::mem::take(&mut (*s).breakpoints) {
        breakpoint_free(bp);
    }
    debug_config_view_set_store(null_mut()); // its changes written
    debug_config_store_free((*s).configs);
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
