//! ssh password prompts relayed to the running instance (src/core/ssh_askpass.h).
//! The helper sends three lines, the token, the kind (0, 1, 2) and the
//! prompt (g_strescape()d); the instance answers "OK <answer escaped>" or
//! "NO".

use crate::glib::{self, cstr, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::io::Write;
use std::ptr::null_mut;
use std::sync::Mutex;
use crate::core::ssh_session::ssh_session_set_env;

const ASKPASS_ENV: &CStr = c"LOOKINFILES_ASKPASS";

pub const SSH_ASKPASS_SECRET: c_int = 0;
pub const SSH_ASKPASS_CONFIRM: c_int = 1;
pub const SSH_ASKPASS_NOTICE: c_int = 2;

use gtk4::gio::ffi::G_IO_ERROR_INVALID_ARGUMENT as IO_ERROR_INVALID_ARGUMENT;
use gtk4::gio::ffi::G_IO_ERROR_CLOSED as IO_ERROR_CLOSED;
use gtk4::gio::ffi::G_IO_ERROR_CANCELLED as IO_ERROR_CANCELLED;
const NEWLINE_LF: c_int = 0;
const SOCKET_FAMILY_IPV4: c_int = 2;
use gtk4::gio::ffi::G_SOCKET_TYPE_STREAM as SOCKET_TYPE_STREAM;
use gtk4::gio::ffi::G_SOCKET_PROTOCOL_TCP as SOCKET_PROTOCOL_TCP;

/// SshAskpassFunc
pub type AskFunc = unsafe extern "C" fn(request: *mut Request, kind: c_int, prompt: *const c_char, data: *mut c_void);
type AsyncReady = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);
type IncomingFunc = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void) -> Gboolean;

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_clear_error(error: *mut *mut c_void);
    fn g_error_matches(error: *const c_void, domain: u32, code: c_int) -> Gboolean;
    fn g_object_ref(object: *mut c_void) -> *mut c_void;
    fn g_strescape(source: *const c_char, exceptions: *const c_char) -> *mut c_char;
    fn g_strcompress(source: *const c_char) -> *mut c_char;
    fn g_ascii_strtoll(nptr: *const c_char, endptr: *mut *mut c_char, base: c_uint) -> i64;
    fn g_getenv(name: *const c_char) -> *const c_char;
    fn g_random_int_range(begin: i32, end: i32) -> i32;
    fn g_signal_connect_data(instance: *mut c_void, signal: *const c_char, handler: IncomingFunc, data: *mut c_void, destroy: *mut c_void, flags: c_int) -> std::ffi::c_ulong;
    fn g_io_stream_get_input_stream(stream: *mut c_void) -> *mut c_void;
    fn g_io_stream_get_output_stream(stream: *mut c_void) -> *mut c_void;
    fn g_io_stream_close(stream: *mut c_void, cancellable: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_output_stream_write_all(stream: *mut c_void, buffer: *const c_void, count: usize, written: *mut usize, cancellable: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_data_input_stream_new(base: *mut c_void) -> *mut c_void;
    fn g_data_input_stream_set_newline_type(stream: *mut c_void, kind: c_int);
    fn g_data_input_stream_read_line_async(stream: *mut c_void, priority: c_int, cancellable: *mut c_void, callback: AsyncReady, data: *mut c_void);
    fn g_data_input_stream_read_line_finish_utf8(stream: *mut c_void, res: *mut c_void, length: *mut usize, error: *mut *mut c_void) -> *mut c_char;
    fn g_data_input_stream_read_line(stream: *mut c_void, length: *mut usize, cancellable: *mut c_void, error: *mut *mut c_void) -> *mut c_char;
    fn g_socket_service_new() -> *mut c_void;
    fn g_socket_service_start(service: *mut c_void);
    fn g_socket_service_stop(service: *mut c_void);
    fn g_socket_listener_add_address(listener: *mut c_void, address: *mut c_void, kind: c_int, protocol: c_int, source: *mut c_void, effective: *mut *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_socket_listener_close(listener: *mut c_void);
    fn g_inet_address_new_loopback(family: c_int) -> *mut c_void;
    fn g_inet_socket_address_new(address: *mut c_void, port: u16) -> *mut c_void;
    fn g_inet_socket_address_get_port(address: *mut c_void) -> u16;
    fn g_socket_client_new() -> *mut c_void;
    fn g_socket_client_set_enable_proxy(client: *mut c_void, enable: Gboolean);
    fn g_socket_client_connect_to_host(client: *mut c_void, host: *const c_char, port: u16, cancellable: *mut c_void, error: *mut *mut c_void) -> *mut c_void;
}

/// What the instance serves with
struct State {
    service: *mut c_void,
    token: Option<CString>,
    address: Option<CString>, // "<port>:<token>"
    display_set: bool,        // DISPLAY given to ssh by ssh_askpass_serve()
    ask: Option<AskFunc>,
    ask_data: *mut c_void,
}

// SAFETY: used on the main thread; the lock only orders the accesses
unsafe impl Send for State {}

static STATE: Mutex<State> = Mutex::new(State { service: null_mut(), token: None, address: None, display_set: false, ask: None, ask_data: null_mut() });

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// SshAskpassRequest
pub struct Request {
    conn: *mut c_void,
}

// ---------------------------------------------------------------------------
// The instance: listening
// ---------------------------------------------------------------------------

struct Incoming {
    conn: *mut c_void,
    input: *mut c_void,
    line: u32, // lines read
    kind: c_int,
}

unsafe fn incoming_free(c: *mut Incoming) {
    let c = Box::from_raw(c);
    glib::g_object_unref(c.input);
    glib::g_object_unref(c.conn);
}

/// Same strings, in a time that does not tell how much of them matched
fn same_secret(a: &[u8], b: &[u8]) -> bool {
    let mut diff = (a.len() != b.len()) as u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

unsafe fn write_line(conn: *mut c_void, line: &[u8]) {
    let out = g_io_stream_get_output_stream(conn);
    // A few bytes to a local socket: never blocks for long
    g_output_stream_write_all(out, line.as_ptr().cast(), line.len(), null_mut(), null_mut(), null_mut());
    g_output_stream_write_all(out, c"\n".as_ptr().cast(), 1, null_mut(), null_mut(), null_mut());
    g_io_stream_close(conn, null_mut(), null_mut());
}

/// A C string wiped before it is freed
unsafe fn wipe_free(p: *mut c_char) {
    if !p.is_null() {
        let n = CStr::from_ptr(p).to_bytes().len();
        std::ptr::write_bytes(p, 0, n);
    }
    glib::g_free(p.cast());
}

/// # Safety
/// `req` is NULL or a request not answered yet; `answer` NULL or a C string.
pub unsafe extern "C" fn ssh_askpass_reply(req: *mut Request, answer: *const c_char) {
    if req.is_null() {
        return;
    }
    let req = Box::from_raw(req);
    if answer.is_null() {
        write_line(req.conn, b"NO");
    } else {
        let esc = g_strescape(answer, std::ptr::null());
        let mut line = b"OK ".to_vec();
        line.extend_from_slice(CStr::from_ptr(esc).to_bytes());
        write_line(req.conn, &line);
        line.iter_mut().for_each(|b| *b = 0);
        std::hint::black_box(&line);
        wipe_free(esc);
    }
    glib::g_object_unref(req.conn);
}

unsafe extern "C" fn on_line(source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let c = data.cast::<Incoming>();
    let line = g_data_input_stream_read_line_finish_utf8(source, res, null_mut(), null_mut());
    let token = state().token.clone();
    let Some(token) = token.filter(|_| !line.is_null()) else {
        // closed, not UTF-8, or no longer serving
        glib::g_free(line.cast());
        incoming_free(c);
        return;
    };
    (*c).line += 1;
    let text = CStr::from_ptr(line).to_bytes();
    if (*c).line == 1 && !same_secret(text, token.as_bytes()) {
        glib::g_free(line.cast());
        incoming_free(c);
        return;
    }
    if (*c).line == 2 {
        (*c).kind = match text {
            b"1" => SSH_ASKPASS_CONFIRM,
            b"2" => SSH_ASKPASS_NOTICE,
            _ => SSH_ASKPASS_SECRET,
        };
    }
    if (*c).line < 3 {
        glib::g_free(line.cast());
        g_data_input_stream_read_line_async((*c).input, 0, null_mut(), on_line, c.cast());
        return;
    }
    let prompt = g_strcompress(line);
    glib::g_free(line.cast());
    let req = Box::into_raw(Box::new(Request { conn: g_object_ref((*c).conn) }));
    let kind = (*c).kind;
    incoming_free(c);
    let (ask, ask_data) = {
        let st = state();
        (st.ask, st.ask_data)
    };
    if kind == SSH_ASKPASS_NOTICE {
        if let Some(f) = ask {
            f(null_mut(), kind, prompt, ask_data);
        }
        ssh_askpass_reply(req, c"".as_ptr());
    } else if let Some(f) = ask {
        f(req, kind, prompt, ask_data);
    } else {
        ssh_askpass_reply(req, std::ptr::null());
    }
    glib::g_free(prompt.cast());
}

unsafe extern "C" fn on_incoming(_svc: *mut c_void, conn: *mut c_void, _source: *mut c_void, _data: *mut c_void) -> Gboolean {
    let input = g_data_input_stream_new(g_io_stream_get_input_stream(conn));
    g_data_input_stream_set_newline_type(input, NEWLINE_LF);
    let c = Box::into_raw(Box::new(Incoming { conn: g_object_ref(conn), input, line: 0, kind: SSH_ASKPASS_SECRET }));
    g_data_input_stream_read_line_async(input, 0, null_mut(), on_line, c.cast());
    1
}

/// 128 random bits in hex, from the system's generator when there is one
fn new_token() -> CString {
    let mut bytes = [0u8; 16];
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut ok = false;
    #[cfg(unix)]
    {
        use std::io::Read;
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            ok = f.read_exact(&mut bytes).is_ok();
        }
    }
    if !ok {
        for b in bytes.iter_mut() {
            // SAFETY: plain GLib call
            *b = unsafe { g_random_int_range(0, 256) } as u8;
        }
    }
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    glib::cstring(hex.as_bytes())
}

/// # Safety
/// `program` is a C string; `ask` NULL or a function; `error` NULL or a
/// GError location. Main thread.
pub unsafe extern "C" fn ssh_askpass_serve(program: *const c_char, ask: Option<AskFunc>, data: *mut c_void, error: *mut *mut c_void) -> Gboolean {
    ssh_askpass_stop();
    let svc = g_socket_service_new();
    let lo = g_inet_address_new_loopback(SOCKET_FAMILY_IPV4);
    let addr = g_inet_socket_address_new(lo, 0);
    let mut bound = null_mut();
    let ok = g_socket_listener_add_address(svc, addr, SOCKET_TYPE_STREAM, SOCKET_PROTOCOL_TCP, null_mut(), &mut bound, error);
    glib::g_object_unref(addr);
    glib::g_object_unref(lo);
    if ok == 0 {
        glib::g_object_unref(svc);
        return 0;
    }
    let port = g_inet_socket_address_get_port(bound);
    glib::g_object_unref(bound);
    let token = new_token();
    let address = glib::cstring(format!("{}:", port).as_bytes());
    let address = glib::cstring(&[address.as_bytes(), token.as_bytes()].concat());
    g_signal_connect_data(svc, c"incoming".as_ptr(), on_incoming, null_mut(), null_mut(), 0);
    g_socket_service_start(svc);
    let display_set = cfg!(not(windows)) && g_getenv(c"DISPLAY".as_ptr()).is_null();
    {
        let mut st = state();
        st.service = svc;
        st.token = Some(token);
        st.ask = ask;
        st.ask_data = data;
        st.display_set = display_set;
        ssh_session_set_env(ASKPASS_ENV.as_ptr(), address.as_ptr());
        st.address = Some(address);
    }
    ssh_session_set_env(c"SSH_ASKPASS".as_ptr(), program);
    ssh_session_set_env(c"SSH_ASKPASS_REQUIRE".as_ptr(), c"force".as_ptr()); // OpenSSH 8.4+
    if display_set {
        // Older OpenSSH runs SSH_ASKPASS only with a DISPLAY (and no terminal)
        ssh_session_set_env(c"DISPLAY".as_ptr(), c":0".as_ptr());
    }
    1
}

/// # Safety
/// The string lives until the next serve or stop.
pub unsafe extern "C" fn ssh_askpass_address() -> *const c_char {
    state().address.as_ref().map_or(std::ptr::null(), |a| a.as_ptr())
}

/// # Safety
/// Main thread.
pub unsafe extern "C" fn ssh_askpass_stop() {
    let (service, display_set) = {
        let mut st = state();
        let s = std::mem::replace(&mut st.service, null_mut());
        st.token = None;
        st.address = None;
        st.ask = None;
        st.ask_data = null_mut();
        let d = std::mem::replace(&mut st.display_set, false);
        (s, d)
    };
    if !service.is_null() {
        g_socket_service_stop(service);
        g_socket_listener_close(service);
        glib::g_object_unref(service);
    }
    ssh_session_set_env(ASKPASS_ENV.as_ptr(), std::ptr::null());
    ssh_session_set_env(c"SSH_ASKPASS".as_ptr(), std::ptr::null());
    ssh_session_set_env(c"SSH_ASKPASS_REQUIRE".as_ptr(), std::ptr::null());
    if display_set {
        ssh_session_set_env(c"DISPLAY".as_ptr(), std::ptr::null());
    }
}

// ---------------------------------------------------------------------------
// The helper
// ---------------------------------------------------------------------------

unsafe fn set_error(error: *mut *mut c_void, code: c_int, message: &CStr) {
    g_set_error_literal(error, g_io_error_quark(), code, message.as_ptr());
}

/// # Safety
/// `where_` and `prompt` are NULL or C strings; `answer` a location;
/// `error` NULL or a GError location. Blocks.
pub unsafe extern "C" fn ssh_askpass_request(where_: *const c_char, kind: c_int, prompt: *const c_char, answer: *mut *mut c_char, error: *mut *mut c_void) -> Gboolean {
    *answer = null_mut();
    let w = cstr(where_).unwrap_or_default();
    let colon = w.iter().position(|&c| c == b':');
    let port = if colon.is_some() { g_ascii_strtoll(where_, null_mut(), 10) } else { 0 };
    let Some(colon) = colon.filter(|_| port > 0 && port <= 65535) else {
        set_error(error, IO_ERROR_INVALID_ARGUMENT, c"bad LOOKINFILES_ASKPASS");
        return 0;
    };
    let client = g_socket_client_new();
    g_socket_client_set_enable_proxy(client, 0); // the instance is on this machine
    let conn = g_socket_client_connect_to_host(client, c"127.0.0.1".as_ptr(), port as u16, null_mut(), error);
    glib::g_object_unref(client);
    if conn.is_null() {
        return 0;
    }
    let esc = glib::take(g_strescape(if prompt.is_null() { c"".as_ptr() } else { prompt }, std::ptr::null())).unwrap_or_default();
    let msg = [&w[colon + 1..], b"\n", kind.to_string().as_bytes(), b"\n", &esc, b"\n"].concat();
    let out = g_io_stream_get_output_stream(conn);
    let ok = g_output_stream_write_all(out, msg.as_ptr().cast(), msg.len(), null_mut(), null_mut(), error) != 0;
    let mut line = null_mut();
    if ok {
        let input = g_data_input_stream_new(g_io_stream_get_input_stream(conn));
        g_data_input_stream_set_newline_type(input, NEWLINE_LF);
        line = g_data_input_stream_read_line(input, null_mut(), null_mut(), error);
        glib::g_object_unref(input);
    }
    g_io_stream_close(conn, null_mut(), null_mut());
    glib::g_object_unref(conn);
    if line.is_null() {
        if ok && !error.is_null() && (*error).is_null() {
            set_error(error, IO_ERROR_CLOSED, c"no answer");
        }
        return 0;
    }
    let ok = CStr::from_ptr(line).to_bytes().starts_with(b"OK ");
    if ok {
        *answer = g_strcompress(line.add(3));
    }
    wipe_free(line);
    if !ok {
        set_error(error, IO_ERROR_CANCELLED, c"cancelled");
    }
    ok as Gboolean
}

/// # Safety
/// Plain environment lookup.
pub unsafe extern "C" fn ssh_askpass_is_helper(argc: c_int, _argv: *mut *mut c_char) -> Gboolean {
    let w = g_getenv(ASKPASS_ENV.as_ptr());
    (argc == 2 && !w.is_null() && *w != 0) as Gboolean
}

/// # Safety
/// `argv` holds `argc` C strings.
pub unsafe extern "C" fn ssh_askpass_helper_main(argc: c_int, argv: *mut *mut c_char) -> c_int {
    let kind = match cstr(g_getenv(c"SSH_ASKPASS_PROMPT".as_ptr())) {
        Some(b"confirm") => SSH_ASKPASS_CONFIRM,
        Some(b"none") => SSH_ASKPASS_NOTICE,
        _ => SSH_ASKPASS_SECRET,
    };
    let prompt = if argc > 1 { *argv.add(1) as *const c_char } else { c"".as_ptr() };
    let mut answer = null_mut();
    let mut error = null_mut();
    if ssh_askpass_request(g_getenv(ASKPASS_ENV.as_ptr()), kind, prompt, &mut answer, &mut error) == 0 {
        if !error.is_null() && g_error_matches(error, g_io_error_quark(), IO_ERROR_CANCELLED) == 0 {
            let e = &*error.cast::<glib::GErrorHead>();
            let msg = cstr(e.message).unwrap_or_default();
            let mut err = std::io::stderr();
            let _ = err.write_all(&[b"lookinfiles askpass: ", msg, b"\n"].concat());
        }
        g_clear_error(&mut error);
        return 1;
    }
    let mut out = std::io::stdout();
    let _ = out.write_all(CStr::from_ptr(answer).to_bytes());
    let _ = out.write_all(b"\n");
    let _ = out.flush();
    wipe_free(answer);
    0
}
