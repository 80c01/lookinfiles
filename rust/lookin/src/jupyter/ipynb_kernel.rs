//! A Jupyter kernel through the bridge script (src/jupyter/ipynb_kernel.h):
//! the bridge's stdout read line by line (GDataInputStream), its stdin
//! written with GIO, its stderr's end kept to say why it stopped; the
//! installed kernels listed by another run of the bridge.

use crate::formats::json_view::{self as jv, JsonValue};
use crate::glib::{self, c_int_of, cstr, strdup, Gboolean, GPtrArray};
use std::collections::VecDeque;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

const ERR_TAIL_BYTES: usize = 2048; // the end of the bridge's stderr kept: why it stopped
const ERR_WAIT_MS: u32 = 500; // after the end of its stdout, for the rest of its stderr

// G_SUBPROCESS_FLAGS_STDIN_PIPE | STDOUT_PIPE | STDERR_PIPE
const SUBPROCESS_PIPES: c_int = 1 | (1 << 2) | (1 << 4);
/// G_IO_ERROR_CANCELLED
const IO_ERROR_CANCELLED: c_int = 19;
/// G_DATA_STREAM_NEWLINE_TYPE_LF
const NEWLINE_LF: c_int = 0;

// IpynbKernelState
const OFF: c_int = 0;
const STARTING: c_int = 1;
const IDLE: c_int = 2;
const BUSY: c_int = 3;
const DEAD: c_int = 4;

type AsyncReady = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);

/// IpynbKernelCallbacks
#[repr(C)]
#[derive(Clone, Copy)]
pub struct IpynbKernelCallbacks {
    pub state_changed: Option<unsafe extern "C" fn(c_int, *mut c_void)>,
    pub started: Option<unsafe extern "C" fn(*const c_char, *const c_char, *const c_char, *const c_char, *const c_char, *mut c_void)>,
    pub failed: Option<unsafe extern "C" fn(*const c_char, *const c_char, *mut c_void)>,
    pub execute_input: Option<unsafe extern "C" fn(c_uint, c_int, *mut c_void)>,
    pub output: Option<unsafe extern "C" fn(c_uint, *const c_char, *mut c_void)>,
    pub clear_output: Option<unsafe extern "C" fn(c_uint, Gboolean, *mut c_void)>,
    pub done: Option<unsafe extern "C" fn(c_uint, *const c_char, *mut c_void)>,
    pub input_request: Option<unsafe extern "C" fn(*const c_char, Gboolean, *mut c_void)>,
    pub complete: Option<unsafe extern "C" fn(c_uint, *const *const c_char, *const *const c_char, c_int, c_int, *mut c_void)>,
}

/// IpynbKernelSpec
#[repr(C)]
pub struct IpynbKernelSpec {
    pub name: *mut c_char,
    pub display_name: *mut c_char,
    pub language: *mut c_char,
}

/// IpynbKernelListFunc
pub type IpynbKernelListFunc = unsafe extern "C" fn(*mut GPtrArray, *const c_char, *const c_char, *mut c_void);

extern "C" {
    fn g_subprocess_launcher_new(flags: c_int) -> *mut c_void;
    fn g_subprocess_launcher_set_environ(launcher: *mut c_void, env: *const *const c_char);
    fn g_subprocess_launcher_spawnv(launcher: *mut c_void, argv: *const *const c_char, error: *mut *mut c_void) -> *mut c_void;
    fn g_subprocess_get_stdin_pipe(proc_: *mut c_void) -> *mut c_void;
    fn g_subprocess_get_stdout_pipe(proc_: *mut c_void) -> *mut c_void;
    fn g_subprocess_get_stderr_pipe(proc_: *mut c_void) -> *mut c_void;
    fn g_subprocess_communicate_async(proc_: *mut c_void, stdin_buf: *mut c_void, cancellable: *mut c_void, callback: AsyncReady, data: *mut c_void);
    fn g_subprocess_communicate_finish(proc_: *mut c_void, res: *mut c_void, stdout_buf: *mut *mut c_void, stderr_buf: *mut *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_data_input_stream_new(base: *mut c_void) -> *mut c_void;
    fn g_data_input_stream_set_newline_type(stream: *mut c_void, kind: c_int);
    fn g_data_input_stream_read_line_async(stream: *mut c_void, priority: c_int, cancellable: *mut c_void, callback: AsyncReady, data: *mut c_void);
    fn g_data_input_stream_read_line_finish_utf8(stream: *mut c_void, res: *mut c_void, length: *mut usize, error: *mut *mut c_void) -> *mut c_char;
    fn g_input_stream_read_async(stream: *mut c_void, buffer: *mut c_void, count: usize, priority: c_int, cancellable: *mut c_void, callback: AsyncReady, data: *mut c_void);
    fn g_input_stream_read_finish(stream: *mut c_void, res: *mut c_void, error: *mut *mut c_void) -> isize;
    fn g_output_stream_write_all_async(stream: *mut c_void, buffer: *const c_void, count: usize, priority: c_int, cancellable: *mut c_void, callback: AsyncReady, data: *mut c_void);
    fn g_output_stream_write_all_finish(stream: *mut c_void, res: *mut c_void, written: *mut usize, error: *mut *mut c_void) -> Gboolean;
    fn g_cancellable_new() -> *mut c_void;
    fn g_cancellable_cancel(cancellable: *mut c_void);
    fn g_cancellable_is_cancelled(cancellable: *mut c_void) -> Gboolean;
    fn g_object_ref(object: *mut c_void) -> *mut c_void;
    fn g_object_unref(object: *mut c_void);
    fn g_timeout_add(interval: u32, function: unsafe extern "C" fn(*mut c_void) -> Gboolean, data: *mut c_void) -> u32;
    fn g_idle_add(function: unsafe extern "C" fn(*mut c_void) -> Gboolean, data: *mut c_void) -> u32;
    fn g_source_remove(tag: u32) -> Gboolean;
    fn g_bytes_new_static(data: *const c_void, size: usize) -> *mut c_void;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_get_size(bytes: *mut c_void) -> usize;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_io_error_quark() -> u32;
    fn g_error_matches(error: *const c_void, domain: u32, code: c_int) -> Gboolean;
    fn g_clear_error(error: *mut *mut c_void);
    fn g_strv_length(v: *mut *mut c_char) -> c_uint;
}

/// IpynbKernel (opaque to C)
pub struct IpynbKernel {
    refs: c_int,  // the owner, and each operation in flight
    freed: bool,  // the owner let go: no more callbacks
    cb: IpynbKernelCallbacks,
    data: *mut c_void,
    proc_: *mut c_void,
    out: *mut c_void, // the bridge's events (GDataInputStream)
    input: *mut c_void, // its commands
    err: *mut c_void, // its stderr (Python tracebacks, ssh errors)
    err_tail: Vec<u8>, // the end of it
    err_buf: [u8; 1024],
    err_ended: bool,
    out_ended: bool, // the bridge exited: told once its stderr is read
    err_wait: u32,   // source: stderr not ended in time
    cancel: *mut c_void,
    writes: VecDeque<*mut c_char>, // command lines waiting (GLib strings)
    writing: *mut c_char,          // the line being written, or NULL
    state: c_int,
}

unsafe fn kernel_ref(k: *mut IpynbKernel) -> *mut IpynbKernel {
    (*k).refs += 1;
    k
}

unsafe fn clear_object(p: &mut *mut c_void) {
    if !p.is_null() {
        g_object_unref(*p);
        *p = null_mut();
    }
}

unsafe fn kernel_unref(k: *mut IpynbKernel) {
    (*k).refs -= 1;
    if (*k).refs > 0 {
        return;
    }
    let mut k = Box::from_raw(k);
    for line in k.writes.drain(..) {
        glib::g_free(line.cast());
    }
    glib::g_free(k.writing.cast());
    // The pipes close with their streams: the bridge sees the end of its
    // stdin and stops the kernel
    clear_object(&mut k.out);
    clear_object(&mut k.input);
    clear_object(&mut k.err);
    clear_object(&mut k.proc_);
    clear_object(&mut k.cancel);
}

/// # Safety
/// `callbacks` is NULL or callbacks.
#[no_mangle]
pub unsafe extern "C" fn ipynb_kernel_new(callbacks: *const IpynbKernelCallbacks, data: *mut c_void) -> *mut IpynbKernel {
    Box::into_raw(Box::new(IpynbKernel {
        refs: 1,
        freed: false,
        cb: if callbacks.is_null() { std::mem::zeroed() } else { *callbacks },
        data,
        proc_: null_mut(),
        out: null_mut(),
        input: null_mut(),
        err: null_mut(),
        err_tail: Vec::new(),
        err_buf: [0; 1024],
        err_ended: false,
        out_ended: false,
        err_wait: 0,
        cancel: g_cancellable_new(),
        writes: VecDeque::new(),
        writing: null_mut(),
        state: OFF,
    }))
}

/// # Safety
/// `k` is NULL or a kernel, not used afterwards.
#[no_mangle]
pub unsafe extern "C" fn ipynb_kernel_free(k: *mut IpynbKernel) {
    if k.is_null() {
        return;
    }
    (*k).freed = true;
    g_cancellable_cancel((*k).cancel);
    kernel_unref(k);
}

/// # Safety
/// `k` is a kernel.
#[no_mangle]
pub unsafe extern "C" fn ipynb_kernel_get_state(k: *const IpynbKernel) -> c_int {
    (*k).state
}

unsafe fn set_state(k: *mut IpynbKernel, state: c_int) {
    if (*k).state == state {
        return;
    }
    (*k).state = state;
    if let (false, Some(f)) = ((*k).freed, (*k).cb.state_changed) {
        f(state, (*k).data);
    }
}

unsafe fn failed(k: *mut IpynbKernel, code: &[u8], message: Option<&[u8]>) {
    if let (false, Some(f)) = ((*k).freed, (*k).cb.failed) {
        let code = glib::cstring(code);
        let message = glib::cstring(message.unwrap_or_default());
        f(code.as_ptr(), message.as_ptr(), (*k).data);
    }
}

// --- Commands ---

/// s as a JSON string (the bridge's reading of it)
fn append_string(out: &mut Vec<u8>, s: &[u8]) {
    out.push(b'"');
    for &c in s {
        match c {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            c if c < 0x20 => out.extend_from_slice(format!("\\u{c:04x}").as_bytes()),
            c => out.push(c),
        }
    }
    out.push(b'"');
}

unsafe extern "C" fn on_written(source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let k = data.cast::<IpynbKernel>();
    let mut error = null_mut();
    let ok = g_output_stream_write_all_finish(source, res, null_mut(), &mut error) != 0;
    glib::g_free((*k).writing.cast());
    (*k).writing = null_mut();
    if !ok {
        // The bridge is gone (its end of stdout says so) or we are freed
        for line in (*k).writes.drain(..) {
            glib::g_free(line.cast());
        }
        g_clear_error(&mut error);
    } else if !(*k).freed {
        write_next(k);
    }
    kernel_unref(k);
}

unsafe fn write_next(k: *mut IpynbKernel) {
    if !(*k).writing.is_null() || (*k).input.is_null() {
        return;
    }
    let Some(line) = (*k).writes.pop_front() else { return };
    (*k).writing = line;
    let len = CStr::from_ptr(line).to_bytes().len();
    g_output_stream_write_all_async((*k).input, line.cast(), len, 0, (*k).cancel, on_written, kernel_ref(k).cast());
}

/// A value of a command: a number ("id", "pos") or a string
enum Arg<'a> {
    Num(c_uint),
    Str(&'a [u8]),
}

/// Send {"op": op, then the key / value pairs}
unsafe fn send(k: *mut IpynbKernel, op: &[u8], args: &[(&[u8], Arg)]) {
    if (*k).input.is_null() {
        return;
    }
    let mut line = b"{\"op\": ".to_vec();
    append_string(&mut line, op);
    for (key, value) in args {
        line.extend_from_slice(b", ");
        append_string(&mut line, key);
        line.extend_from_slice(b": ");
        match value {
            Arg::Num(n) => line.extend_from_slice(n.to_string().as_bytes()),
            Arg::Str(s) => append_string(&mut line, s),
        }
    }
    line.extend_from_slice(b"}\n");
    (*k).writes.push_back(strdup(&line));
    write_next(k);
}

/// # Safety
/// `k` is a kernel, `code` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn ipynb_kernel_execute(k: *mut IpynbKernel, cell: c_uint, code: *const c_char) {
    send(k, b"execute", &[(b"id", Arg::Num(cell)), (b"code", Arg::Str(cstr(code).unwrap_or_default()))]);
}

/// # Safety
/// `k` is a kernel, `value` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn ipynb_kernel_input(k: *mut IpynbKernel, value: *const c_char) {
    send(k, b"input", &[(b"value", Arg::Str(cstr(value).unwrap_or_default()))]);
}

/// # Safety
/// `k` is a kernel, `code` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn ipynb_kernel_complete(k: *mut IpynbKernel, request: c_uint, code: *const c_char, cursor: c_int) {
    send(
        k,
        b"complete",
        &[(b"id", Arg::Num(request)), (b"code", Arg::Str(cstr(code).unwrap_or_default())), (b"pos", Arg::Num(cursor.max(0) as c_uint))],
    );
}

/// # Safety
/// `k` is a kernel.
#[no_mangle]
pub unsafe extern "C" fn ipynb_kernel_interrupt(k: *mut IpynbKernel) {
    send(k, b"interrupt", &[]);
}

/// # Safety
/// `k` is a kernel.
#[no_mangle]
pub unsafe extern "C" fn ipynb_kernel_restart(k: *mut IpynbKernel) {
    send(k, b"restart", &[]);
}

// --- Events ---

/// json_value_dup_string(json_value_get(v, key)) as bytes
unsafe fn member_string(v: *const JsonValue, key: &CStr) -> Option<Vec<u8>> {
    glib::take(jv::json_value_dup_string(jv::json_value_get(v, key.as_ptr())))
}

unsafe fn member_number(v: *const JsonValue, key: &CStr) -> f64 {
    jv::json_value_get_number(jv::json_value_get(v, key.as_ptr()))
}

unsafe fn member_uint(v: *const JsonValue, key: &CStr) -> c_uint {
    let n = member_number(v, key);
    if n > 0.0 && n < c_uint::MAX as f64 {
        n as c_uint
    } else {
        0
    }
}

unsafe fn member_int(v: *const JsonValue, key: &CStr) -> c_int {
    let n = member_number(v, key);
    if n > 0.0 && n < c_int::MAX as f64 {
        n as c_int
    } else {
        0
    }
}

unsafe fn member_true(v: *const JsonValue, key: &CStr) -> bool {
    member_string(v, key).as_deref() == Some(b"true")
}

/// The strings of an array member, as a NULL-terminated GLib vector of n
/// (or of its length, n 0); items that are not strings are ""
unsafe fn member_strv(v: *const JsonValue, key: &CStr, n: c_uint) -> *mut *mut c_char {
    let array = jv::json_value_get(v, key.as_ptr());
    let len = if jv::json_value_get_type(array) == jv::ARRAY { jv::json_value_get_length(array) } else { 0 };
    let n = if n == 0 { len } else { n };
    let strv = glib::g_malloc0((n as usize + 1) * std::mem::size_of::<*mut c_char>()).cast::<*mut c_char>();
    for i in 0..n {
        let s = if i < len { jv::json_value_dup_string(jv::json_value_get_item(array, i)) } else { null_mut() };
        *strv.add(i as usize) = if s.is_null() { strdup(b"") } else { s };
    }
    strv
}

/// The bytes of an optional string as a C string for a callback
fn c_of(s: &Option<Vec<u8>>) -> Option<std::ffi::CString> {
    s.as_deref().map(glib::cstring)
}

fn ptr_of(s: &Option<std::ffi::CString>) -> *const c_char {
    s.as_ref().map_or(null(), |c| c.as_ptr())
}

unsafe fn handle_event(k: *mut IpynbKernel, line: *const c_char, len: usize) {
    let v = jv::json_value_parse(line, len, null_mut());
    if v.is_null() {
        return;
    }
    if jv::json_value_get_type(v) != jv::OBJECT {
        jv::json_value_free(v);
        return;
    }
    let ev = member_string(v, c"ev");
    let cell = member_uint(v, c"id");
    let live = !(*k).freed;
    match ev.as_deref() {
        Some(b"status") => {
            let s = member_string(v, c"state");
            match s.as_deref() {
                Some(b"starting") => set_state(k, STARTING),
                Some(b"idle") => set_state(k, IDLE),
                Some(b"busy") => set_state(k, BUSY),
                Some(b"dead") => set_state(k, DEAD),
                _ => {}
            }
        }
        Some(b"started") => {
            let spec = c_of(&member_string(v, c"kernelspec"));
            let info = c_of(&member_string(v, c"language_info"));
            let display = c_of(&member_string(v, c"display"));
            let python = glib::cstring(&member_string(v, c"python").unwrap_or_default());
            let env = glib::cstring(&member_string(v, c"env").unwrap_or_default());
            if let (true, Some(f)) = (live, (*k).cb.started) {
                f(ptr_of(&spec), ptr_of(&info), ptr_of(&display), python.as_ptr(), env.as_ptr(), (*k).data);
            }
        }
        Some(b"error") => {
            let code = member_string(v, c"code");
            let message = member_string(v, c"message");
            if code.as_deref() != Some(b"command") {
                set_state(k, OFF);
            }
            failed(k, code.as_deref().unwrap_or(b"start"), message.as_deref());
        }
        Some(b"execute_input") => {
            let count = jv::json_value_get(v, c"count".as_ptr());
            let n = if jv::json_value_get_type(count) == jv::NUMBER { c_int_of(jv::json_value_get_number(count)) } else { -1 };
            if let (true, Some(f)) = (live, (*k).cb.execute_input) {
                f(cell, n, (*k).data);
            }
        }
        Some(b"output") => {
            if let (Some(json), true, Some(f)) = (member_string(v, c"json"), live, (*k).cb.output) {
                let json = glib::cstring(&json);
                f(cell, json.as_ptr(), (*k).data);
            }
        }
        Some(b"clear_output") => {
            if let (true, Some(f)) = (live, (*k).cb.clear_output) {
                f(cell, member_true(v, c"wait") as Gboolean, (*k).data);
            }
        }
        Some(b"done") => {
            let status = glib::cstring(&member_string(v, c"status").unwrap_or_else(|| b"ok".to_vec()));
            if let (true, Some(f)) = (live, (*k).cb.done) {
                f(cell, status.as_ptr(), (*k).data);
            }
        }
        Some(b"complete") => {
            let matches = member_strv(v, c"matches", 0);
            let kinds = member_strv(v, c"kinds", g_strv_length(matches));
            if let (true, Some(f)) = (live, (*k).cb.complete) {
                f(cell, matches as *const *const c_char, kinds as *const *const c_char, member_int(v, c"start"), member_int(v, c"end"), (*k).data);
            }
            glib::g_strfreev_notify(matches.cast());
            glib::g_strfreev_notify(kinds.cast());
        }
        Some(b"input_request") => {
            let prompt = glib::cstring(&member_string(v, c"prompt").unwrap_or_default());
            if let (true, Some(f)) = (live, (*k).cb.input_request) {
                f(prompt.as_ptr(), member_true(v, c"password") as Gboolean, (*k).data);
            }
        }
        _ => {}
    }
    jv::json_value_free(v);
}

/// What the bridge wrote to stderr last (whole lines, valid UTF-8, trimmed),
/// or None
fn err_message(text: &[u8]) -> Option<Vec<u8>> {
    let mut text = text;
    if text.len() > ERR_TAIL_BYTES {
        let start = text.len() - ERR_TAIL_BYTES;
        let from = text[start..].iter().position(|&c| c == b'\n').map_or(start, |nl| start + nl + 1);
        text = &text[from..];
    }
    let s = glib::make_valid(text);
    let s = glib::strip(&s);
    if s.is_empty() {
        None
    } else {
        Some(s.to_vec())
    }
}

/// The bridge exited, and its stderr is read (or took too long)
unsafe fn exited(k: *mut IpynbKernel) {
    if (*k).err_wait != 0 {
        g_source_remove((*k).err_wait);
        (*k).err_wait = 0;
        kernel_unref(k); // its ref (the caller holds one)
    }
    let was_on = (*k).state != OFF;
    set_state(k, OFF);
    clear_object(&mut (*k).input);
    if !was_on {
        return;
    }
    let why = err_message(&(*k).err_tail);
    failed(k, b"exited", why.as_deref());
}

unsafe extern "C" fn on_err_wait(data: *mut c_void) -> Gboolean {
    let k = data.cast::<IpynbKernel>();
    (*k).err_wait = 0;
    if !(*k).freed {
        exited(k);
    }
    kernel_unref(k);
    0 // G_SOURCE_REMOVE
}

unsafe fn read_err(k: *mut IpynbKernel) {
    let buf = (*k).err_buf.as_mut_ptr();
    let len = (*k).err_buf.len();
    g_input_stream_read_async((*k).err, buf.cast(), len, 0, (*k).cancel, on_err, k.cast());
}

unsafe extern "C" fn on_err(source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let k = data.cast::<IpynbKernel>();
    let n = g_input_stream_read_finish(source, res, null_mut());
    if (*k).freed {
        kernel_unref(k);
        return;
    }
    if n > 0 {
        let kr = &mut *k;
        kr.err_tail.extend_from_slice(&kr.err_buf[..n as usize]);
        // Keep the end only
        if kr.err_tail.len() > 2 * ERR_TAIL_BYTES {
            let cut = kr.err_tail.len() - ERR_TAIL_BYTES;
            kr.err_tail.drain(..cut);
        }
        read_err(k);
        return;
    }
    (*k).err_ended = true;
    if (*k).out_ended {
        exited(k);
    }
    kernel_unref(k);
}

unsafe fn read_line(k: *mut IpynbKernel) {
    g_data_input_stream_read_line_async((*k).out, 0, (*k).cancel, on_line, k.cast());
}

unsafe extern "C" fn on_line(source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let k = data.cast::<IpynbKernel>();
    let mut len = 0usize;
    let mut error = null_mut();
    let line = g_data_input_stream_read_line_finish_utf8(source, res, &mut len, &mut error);
    if (*k).freed {
        glib::g_free(line.cast());
        g_clear_error(&mut error);
        kernel_unref(k);
        return;
    }
    if line.is_null() {
        // End of its stdout: the bridge exited (or crashed)
        if !error.is_null() && (*k).err_tail.is_empty() {
            let e = &*error.cast::<glib::GErrorHead>();
            (*k).err_tail.extend_from_slice(cstr(e.message).unwrap_or_default());
        }
        g_clear_error(&mut error);
        (*k).out_ended = true;
        if (*k).err_ended {
            exited(k);
        } else {
            (*k).err_wait = g_timeout_add(ERR_WAIT_MS, on_err_wait, kernel_ref(k).cast());
        }
        kernel_unref(k);
        return;
    }
    handle_event(k, line, len);
    glib::g_free(line.cast());
    if (*k).freed || (*k).out.is_null() {
        kernel_unref(k);
        return;
    }
    // The next line, with the same reference
    read_line(k);
}

/// The bridge run with its pipes, in environment envp (NULL: this one)
unsafe fn spawn_bridge(argv: *const *const c_char, envp: *const *const c_char, error: *mut *mut c_void) -> *mut c_void {
    let launcher = g_subprocess_launcher_new(SUBPROCESS_PIPES);
    if !envp.is_null() {
        g_subprocess_launcher_set_environ(launcher, envp);
    }
    let proc_ = g_subprocess_launcher_spawnv(launcher, argv, error);
    g_object_unref(launcher);
    proc_
}

/// # Safety
/// `k` is a kernel; `argv` a NULL-terminated vector of C strings, `envp`
/// NULL or one; `kernel_name` and `cwd` NULL or C strings; `error` NULL or
/// a GError location.
#[no_mangle]
pub unsafe extern "C" fn ipynb_kernel_start(
    k: *mut IpynbKernel,
    argv: *const *const c_char,
    envp: *const *const c_char,
    kernel_name: *const c_char,
    cwd: *const c_char,
    error: *mut *mut c_void,
) -> Gboolean {
    if !(*k).proc_.is_null() {
        return 1;
    }
    (*k).proc_ = spawn_bridge(argv, envp, error);
    if (*k).proc_.is_null() {
        return 0;
    }
    (*k).input = g_object_ref(g_subprocess_get_stdin_pipe((*k).proc_));
    (*k).out = g_data_input_stream_new(g_subprocess_get_stdout_pipe((*k).proc_));
    g_data_input_stream_set_newline_type((*k).out, NEWLINE_LF);
    set_state(k, STARTING);
    send(
        k,
        b"start",
        &[(b"kernel", Arg::Str(cstr(kernel_name).unwrap_or_default())), (b"cwd", Arg::Str(cstr(cwd).unwrap_or_default()))],
    );
    g_data_input_stream_read_line_async((*k).out, 0, (*k).cancel, on_line, kernel_ref(k).cast());
    (*k).err = g_object_ref(g_subprocess_get_stderr_pipe((*k).proc_));
    kernel_ref(k);
    read_err(k);
    1
}

// --- The installed kernels ---

/// # Safety
/// `spec` is NULL or a spec, not used afterwards.
#[no_mangle]
pub unsafe extern "C" fn ipynb_kernel_spec_free(spec: *mut IpynbKernelSpec) {
    if spec.is_null() {
        return;
    }
    glib::g_free((*spec).name.cast());
    glib::g_free((*spec).display_name.cast());
    glib::g_free((*spec).language.cast());
    glib::g_free(spec.cast());
}

/// # Safety
/// `spec` is a spec.
#[no_mangle]
pub unsafe extern "C" fn ipynb_kernel_spec_to_json(spec: *const IpynbKernelSpec) -> *mut c_char {
    let s = &*spec;
    let mut out = b"{\"display_name\": ".to_vec();
    append_string(&mut out, cstr(s.display_name).unwrap_or_default());
    out.extend_from_slice(b", \"language\": ");
    append_string(&mut out, cstr(s.language).unwrap_or_default());
    out.extend_from_slice(b", \"name\": ");
    append_string(&mut out, cstr(s.name).unwrap_or_default());
    out.push(b'}');
    strdup(&out)
}

/// # Safety
/// `spec` is a spec.
#[no_mangle]
pub unsafe extern "C" fn ipynb_kernel_spec_language_info(spec: *const IpynbKernelSpec) -> *mut c_char {
    let Some(language) = cstr((*spec).language).filter(|l| !l.is_empty()) else { return null_mut() };
    let mut out = b"{\"name\": ".to_vec();
    append_string(&mut out, language);
    out.push(b'}');
    strdup(&out)
}

struct ListCall {
    done: IpynbKernelListFunc,
    data: *mut c_void,
    cancel: *mut c_void, // owned ref, or NULL
    error: *mut c_void,  // the bridge could not run
}

unsafe fn list_call_free(call: *mut ListCall) {
    let mut call = Box::from_raw(call);
    clear_object(&mut call.cancel);
    g_clear_error(&mut call.error);
}

unsafe extern "C" fn spec_free(p: *mut c_void) {
    ipynb_kernel_spec_free(p.cast());
}

/// The kernels of the bridge's events (out), or NULL with a code; the
/// message of an error event (one without a code does not stop the reading)
unsafe fn parse_list(out: &[u8], err: Option<&[u8]>) -> (*mut GPtrArray, Option<Vec<u8>>, Option<Vec<u8>>) {
    let mut specs: *mut GPtrArray = null_mut();
    let (mut code, mut message) = (None, None);
    for line in out.split(|&c| c == b'\n') {
        if !specs.is_null() || code.is_some() {
            break;
        }
        let l = glib::cstring(line);
        let v = jv::json_value_parse(l.as_ptr(), line.len(), null_mut());
        if v.is_null() {
            continue;
        }
        if jv::json_value_get_type(v) != jv::OBJECT {
            jv::json_value_free(v);
            continue;
        }
        match member_string(v, c"ev").as_deref() {
            Some(b"error") => {
                code = member_string(v, c"code");
                message = member_string(v, c"message");
            }
            Some(b"kernels") => {
                let list = jv::json_value_get(v, c"kernels".as_ptr());
                specs = glib::g_ptr_array_new_with_free_func(Some(spec_free));
                let n = if jv::json_value_get_type(list) == jv::ARRAY { jv::json_value_get_length(list) } else { 0 };
                for i in 0..n {
                    let item = jv::json_value_get_item(list, i);
                    let Some(name) = member_string(item, c"name").filter(|n| !n.is_empty()) else { continue };
                    let spec = glib::g_malloc0(std::mem::size_of::<IpynbKernelSpec>()).cast::<IpynbKernelSpec>();
                    (*spec).name = strdup(&name);
                    (*spec).display_name = strdup(&member_string(item, c"display_name").unwrap_or(name));
                    (*spec).language = strdup(&member_string(item, c"language").unwrap_or_default());
                    glib::g_ptr_array_add(specs, spec.cast());
                }
            }
            _ => {}
        }
        jv::json_value_free(v);
    }
    if specs.is_null() && code.is_none() {
        code = Some(b"exited".to_vec());
        message = err.and_then(err_message);
    }
    (specs, code, message)
}

/// g_strndup() of a GBytes: up to its first NUL
unsafe fn bytes_text(b: *mut c_void) -> Option<Vec<u8>> {
    if b.is_null() {
        return None;
    }
    let size = g_bytes_get_size(b);
    let p = g_bytes_get_data(b, null_mut()).cast::<u8>();
    let s = if size == 0 || p.is_null() { &[][..] } else { std::slice::from_raw_parts(p, size) };
    Some(s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())].to_vec())
}

unsafe extern "C" fn on_listed(source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let call = data.cast::<ListCall>();
    let (mut out_bytes, mut err_bytes, mut error) = (null_mut(), null_mut(), null_mut());
    // Bytes: stderr may be in the local code page (Windows)
    let ok = g_subprocess_communicate_finish(source, res, &mut out_bytes, &mut err_bytes, &mut error) != 0;
    let out = bytes_text(out_bytes);
    let err = bytes_text(err_bytes);
    if !out_bytes.is_null() {
        g_bytes_unref(out_bytes);
    }
    if !err_bytes.is_null() {
        g_bytes_unref(err_bytes);
    }
    if !ok && g_error_matches(error, g_io_error_quark(), IO_ERROR_CANCELLED) != 0 {
        g_clear_error(&mut error);
        list_call_free(call);
        return;
    }
    let (specs, code, message) = if ok {
        parse_list(out.as_deref().unwrap_or_default(), err.as_deref())
    } else {
        let e = &*error.cast::<glib::GErrorHead>();
        (null_mut(), Some(b"start".to_vec()), Some(cstr(e.message).unwrap_or_default().to_vec()))
    };
    let code = c_of(&code);
    let message = glib::cstring(message.as_deref().unwrap_or_default());
    ((*call).done)(specs, ptr_of(&code), message.as_ptr(), (*call).data);
    g_clear_error(&mut error);
    list_call_free(call);
}

unsafe extern "C" fn on_list_failed(data: *mut c_void) -> Gboolean {
    let call = data.cast::<ListCall>();
    if (*call).cancel.is_null() || g_cancellable_is_cancelled((*call).cancel) == 0 {
        let e = &*(*call).error.cast::<glib::GErrorHead>();
        ((*call).done)(null_mut(), c"start".as_ptr(), e.message, (*call).data);
    }
    list_call_free(call);
    0 // G_SOURCE_REMOVE
}

/// # Safety
/// `argv` is a NULL-terminated vector of C strings, `envp` NULL or one,
/// `cancel` NULL or a GCancellable.
#[no_mangle]
pub unsafe extern "C" fn ipynb_kernel_list(
    argv: *const *const c_char,
    envp: *const *const c_char,
    cancel: *mut c_void,
    done: IpynbKernelListFunc,
    data: *mut c_void,
) {
    let call = Box::into_raw(Box::new(ListCall { done, data, cancel: if cancel.is_null() { null_mut() } else { g_object_ref(cancel) }, error: null_mut() }));
    let mut args: Vec<*const c_char> = Vec::new();
    let mut a = argv;
    while !(*a).is_null() {
        args.push(*a);
        a = a.add(1);
    }
    args.push(c"--list".as_ptr());
    args.push(null());
    let proc_ = spawn_bridge(args.as_ptr(), envp, &mut (*call).error);
    if proc_.is_null() {
        g_idle_add(on_list_failed, call.cast()); // in the main loop, as when it runs
        return;
    }
    let none = g_bytes_new_static(c"".as_ptr().cast(), 0); // its stdin ends at once
    g_subprocess_communicate_async(proc_, none, cancel, on_listed, call.cast());
    g_bytes_unref(none);
    g_object_unref(proc_);
}
