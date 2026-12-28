//! ssh password prompts relayed to the running instance (core/ssh_askpass.rs).
//! The helper sends three lines, the token, the kind (0, 1, 2) and the
//! prompt (g_strescape()d); the instance answers "OK <answer escaped>" or
//! "NO".

use crate::core::bounded_line::read_line_bounded;
use crate::core::ssh_session::ssh_session_set_env;
pub use crate::core::ssh_target::AskKind;
use crate::glib;
use gtk4::gio::{self, prelude::*};
use gtk4::glib::translate::from_glib_full;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, CStr, CString};
use std::io::Write;
use std::ptr::null_mut;
use std::rc::Rc;

const ASKPASS_ENV: &CStr = c"LOOKINFILES_ASKPASS";

/// SshAskpassFunc: a prompt of ssh (kind, prompt), its request to answer
/// with ssh_askpass_reply() (None for a notice, answered already)
pub type AskFunc = Rc<dyn Fn(Option<Box<Request>>, AskKind, &CStr)>;

/// Bytes wiped when dropped (a password)
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.iter_mut().for_each(|b| *b = 0);
        std::hint::black_box(&self.0);
    }
}

extern "C" {
    fn g_strescape(source: *const c_char, exceptions: *const c_char) -> *mut c_char;
    fn g_strcompress(source: *const c_char) -> *mut c_char;
}

/// A C string of GLib as a Secret, wiped before it is freed
///
/// # Safety
/// `p` a C string to g_free().
unsafe fn take_secret(p: *mut c_char) -> Secret {
    let n = CStr::from_ptr(p).to_bytes().len();
    let s = Secret(std::slice::from_raw_parts(p.cast::<u8>(), n).to_vec());
    std::ptr::write_bytes(p, 0, n);
    glib::g_free(p.cast());
    s
}

/// g_strescape() of a C string (no exceptions)
fn strescape(s: &CStr) -> Secret {
    // SAFETY: a C string; GLib returns a new string
    unsafe { take_secret(g_strescape(s.as_ptr(), std::ptr::null())) }
}

/// g_strcompress() of a C string (cut at a NUL it makes)
fn strcompress(s: &CStr) -> Secret {
    // SAFETY: a C string; GLib returns a new string
    unsafe { take_secret(g_strcompress(s.as_ptr())) }
}

/// g_data_input_stream_read_line(): the line (wiped when dropped), None at
/// the end of the stream
fn read_line(input: &gio::DataInputStream) -> Result<Option<Secret>, gtk4::glib::Error> {
    let (mut len, mut error) = (0usize, null_mut());
    // SAFETY: a live stream; the line GLib returns is ours, len bytes long
    unsafe {
        let line = gio::ffi::g_data_input_stream_read_line(input.as_ptr(), &mut len, null_mut(), &mut error);
        if !error.is_null() {
            glib::g_free(line.cast());
            return Err(from_glib_full(error));
        }
        if line.is_null() {
            return Ok(None);
        }
        let s = Secret(std::slice::from_raw_parts(line.cast::<u8>(), len).to_vec());
        std::ptr::write_bytes(line, 0, len);
        glib::g_free(line.cast());
        Ok(Some(s))
    }
}

/// ssh_session_set_env(): value None removes name
fn set_env(name: &CStr, value: Option<&CStr>) {
    ssh_session_set_env(name.to_bytes(), value.map(CStr::to_bytes))
}

/// What the instance serves with (main thread)
#[derive(Default)]
struct State {
    service: Option<gio::SocketService>,
    token: Option<CString>,
    address: Option<CString>, // "<port>:<token>"
    display_set: bool,        // DISPLAY given to ssh by ssh_askpass_serve()
    ask: Option<AskFunc>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// SshAskpassRequest
pub struct Request {
    conn: gio::SocketConnection,
}

// ---------------------------------------------------------------------------
// The instance: listening
// ---------------------------------------------------------------------------

/// The most read of a line: a prompt
const LINE_MAX: usize = 64 * 1024;
/// The lines come at once: a connection that says nothing is closed
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// Cancels after TIMEOUT, unless dropped before
struct Timeout(Rc<Cell<Option<gtk4::glib::SourceId>>>);

impl Timeout {
    fn cancelling(cancel: &gio::Cancellable) -> Timeout {
        let id = Rc::new(Cell::new(None));
        let (cancel, id2) = (cancel.clone(), id.clone());
        id.set(Some(gtk4::glib::timeout_add_local_once(TIMEOUT, move || {
            id2.set(None);
            cancel.cancel();
        })));
        Timeout(id)
    }
}

impl Drop for Timeout {
    fn drop(&mut self) {
        if let Some(id) = self.0.take() {
            id.remove();
        }
    }
}

struct Incoming {
    conn: gio::SocketConnection,
    input: gio::DataInputStream,
    line: u32, // lines read
    cancel: gio::Cancellable,
    #[allow(dead_code)] // kept until the lines are read
    timeout: Timeout,
    kind: AskKind,
}

/// Same strings, in a time that does not tell how much of them matched
fn same_secret(a: &[u8], b: &[u8]) -> bool {
    let mut diff = (a.len() != b.len()) as u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

fn write_line(conn: &gio::SocketConnection, line: &[u8]) {
    let out = conn.output_stream();
    // A few bytes to a local socket: never blocks for long
    let _ = out.write_all(line, gio::Cancellable::NONE);
    let _ = out.write_all(b"\n", gio::Cancellable::NONE);
    let _ = conn.close(gio::Cancellable::NONE);
}

/// Answer a request: None says no
#[allow(clippy::boxed_local)] // the request is handed over as it was given
pub fn ssh_askpass_reply(req: Box<Request>, answer: Option<&CStr>) {
    match answer {
        None => write_line(&req.conn, b"NO"),
        Some(answer) => {
            let esc = strescape(answer);
            let mut line = Secret(b"OK ".to_vec());
            line.0.extend_from_slice(esc.as_bytes());
            write_line(&req.conn, line.as_bytes());
        }
    }
}

fn read_next(c: Incoming) {
    let input = c.input.clone();
    let cancel = c.cancel.clone();
    read_line_bounded(&input, LINE_MAX, Some(&cancel), move |res| on_line(c, res));
}

fn on_line(mut c: Incoming, res: Result<Option<Vec<u8>>, gtk4::glib::Error>) {
    let line = res.ok().flatten().filter(|l| std::str::from_utf8(l).is_ok());
    let token = STATE.with_borrow(|st| st.token.clone());
    let (Some(token), Some(line)) = (token, line) else {
        return; // closed, not UTF-8, or no longer serving
    };
    c.line += 1;
    let text = &line[..];
    if c.line == 1 && !same_secret(text, token.as_bytes()) {
        return;
    }
    if c.line == 2 {
        c.kind = match text {
            b"1" => AskKind::Confirm,
            b"2" => AskKind::Notice,
            _ => AskKind::Secret,
        };
    }
    if c.line < 3 {
        read_next(c);
        return;
    }
    let prompt = glib::cstring(strcompress(&glib::cstring(&line)).as_bytes());
    drop(line);
    let req = Box::new(Request { conn: c.conn.clone() });
    let kind = c.kind;
    drop(c);
    let ask = STATE.with_borrow(|st| st.ask.clone());
    if kind == AskKind::Notice {
        if let Some(f) = ask {
            f(None, kind, &prompt);
        }
        ssh_askpass_reply(req, Some(c""));
    } else if let Some(f) = ask {
        f(Some(req), kind, &prompt);
    } else {
        ssh_askpass_reply(req, None);
    }
}

fn on_incoming(conn: &gio::SocketConnection) -> bool {
    let input = gio::DataInputStream::new(&conn.input_stream());
    input.set_newline_type(gio::DataStreamNewlineType::Lf);
    let cancel = gio::Cancellable::new();
    let timeout = Timeout::cancelling(&cancel);
    read_next(Incoming { conn: conn.clone(), input, line: 0, cancel, timeout, kind: AskKind::Secret });
    true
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
            *b = gtk4::glib::random_int_range(0, 256) as u8;
        }
    }
    let hex: String = glib::hex(&bytes);
    glib::cstring(hex.as_bytes())
}

/// Listen on loopback for the prompts of ssh (program: this program, the
/// helper ssh runs); ask shows them. Main thread.
pub fn ssh_askpass_serve(program: &CStr, ask: Option<AskFunc>) -> Result<(), gtk4::glib::Error> {
    ssh_askpass_stop();
    let svc = gio::SocketService::new();
    let lo = gio::InetAddress::new_loopback(gio::SocketFamily::Ipv4);
    let addr = gio::InetSocketAddress::new(&lo, 0);
    let bound =
        svc.add_address(&addr, gio::SocketType::Stream, gio::SocketProtocol::Tcp, None::<&gtk4::glib::Object>)?;
    let port = bound.downcast_ref::<gio::InetSocketAddress>().map_or(0, |a| a.port());
    drop(bound);
    let token = new_token();
    let address = glib::cstring(format!("{}:", port).as_bytes());
    let address = glib::cstring(&[address.as_bytes(), token.as_bytes()].concat());
    svc.connect_incoming(|_svc, conn, _source| on_incoming(conn));
    svc.start();
    let display_set = cfg!(not(windows)) && std::env::var_os("DISPLAY").is_none();
    set_env(ASKPASS_ENV, Some(&address));
    STATE.with_borrow_mut(|st| {
        st.service = Some(svc);
        st.token = Some(token);
        st.ask = ask;
        st.display_set = display_set;
        st.address = Some(address);
    });
    set_env(c"SSH_ASKPASS", Some(program));
    set_env(c"SSH_ASKPASS_REQUIRE", Some(c"force")); // OpenSSH 8.4+
    if display_set {
        // Older OpenSSH runs SSH_ASKPASS only with a DISPLAY (and no terminal)
        set_env(c"DISPLAY", Some(c":0"));
    }
    Ok(())
}

/// "<port>:<token>" while serving
pub fn ssh_askpass_address() -> Option<CString> {
    STATE.with_borrow(|st| st.address.clone())
}

/// Stop listening. Main thread.
pub fn ssh_askpass_stop() {
    let (service, display_set) = STATE.with_borrow_mut(|st| {
        let s = st.service.take();
        st.token = None;
        st.address = None;
        st.ask = None;
        let d = std::mem::replace(&mut st.display_set, false);
        (s, d)
    });
    if let Some(service) = service {
        service.stop();
        service.close();
    }
    set_env(ASKPASS_ENV, None);
    set_env(c"SSH_ASKPASS", None);
    set_env(c"SSH_ASKPASS_REQUIRE", None);
    if display_set {
        set_env(c"DISPLAY", None);
    }
}

// ---------------------------------------------------------------------------
// The helper
// ---------------------------------------------------------------------------

fn io_error(code: gio::IOErrorEnum, message: &str) -> gtk4::glib::Error {
    gtk4::glib::Error::new(code, message)
}

/// Ask the instance at where_ ("<port>:<token>") a prompt of a kind: the
/// answer. Blocks.
pub fn ssh_askpass_request(where_: &[u8], kind: AskKind, prompt: &[u8]) -> Result<Secret, gtk4::glib::Error> {
    let w = glib::until_nul(where_);
    let colon = w.iter().position(|&c| c == b':');
    let port = if colon.is_some() { glib::ascii_strtoll(w).0 } else { 0 };
    let Some(colon) = colon.filter(|_| port > 0 && port <= 65535) else {
        return Err(io_error(gio::IOErrorEnum::InvalidArgument, "bad LOOKINFILES_ASKPASS"));
    };
    let client = gio::SocketClient::new();
    client.set_enable_proxy(false); // the instance is on this machine
    let conn = client.connect_to_host("127.0.0.1", port as u16, gio::Cancellable::NONE)?;
    drop(client);
    let esc = strescape(&glib::cstring(prompt));
    let msg = [&w[colon + 1..], b"\n", (kind as i32).to_string().as_bytes(), b"\n", esc.as_bytes(), b"\n"].concat();
    let written = conn.output_stream().write_all(&msg, gio::Cancellable::NONE).map(|_| ());
    let line = written.and_then(|()| {
        let input = gio::DataInputStream::new(&conn.input_stream());
        input.set_newline_type(gio::DataStreamNewlineType::Lf);
        read_line(&input)
    });
    let _ = conn.close(gio::Cancellable::NONE);
    drop(conn);
    let Some(line) = line? else {
        return Err(io_error(gio::IOErrorEnum::Closed, "no answer"));
    };
    let text = glib::until_nul(line.as_bytes());
    if !text.starts_with(b"OK ") {
        return Err(io_error(gio::IOErrorEnum::Cancelled, "cancelled"));
    }
    let rest = Secret([&text[3..], b"\0"].concat());
    Ok(strcompress(CStr::from_bytes_until_nul(rest.as_bytes()).unwrap_or_default()))
}

/// Whether this process is the helper ssh runs (SSH_ASKPASS): one argument
/// and LOOKINFILES_ASKPASS set
pub fn ssh_askpass_is_helper(argc: c_int) -> bool {
    argc == 2 && std::env::var_os("LOOKINFILES_ASKPASS").is_some_and(|w| !w.is_empty())
}

/// What ssh asks for: its hint (SSH_ASKPASS_PROMPT); it gives none for an
/// unknown host key, told by its "(yes/no" (ssh is not translated)
pub fn ssh_askpass_kind(hint: Option<&[u8]>, prompt: &[u8]) -> AskKind {
    match hint {
        Some(b"confirm") => AskKind::Confirm,
        Some(b"none") => AskKind::Notice,
        _ if prompt.windows(7).any(|w| w == b"(yes/no") => AskKind::Confirm,
        _ => AskKind::Secret,
    }
}

/// The helper: asks the instance and prints the answer; args are the
/// program's (the prompt second)
pub fn ssh_askpass_helper_main(args: &[&[u8]]) -> c_int {
    let env = |name: &str| std::env::var_os(name).map(|v| glib::path_bytes(std::path::Path::new(&v)).into_owned());
    let prompt = args.get(1).copied().unwrap_or_default();
    let kind = ssh_askpass_kind(env("SSH_ASKPASS_PROMPT").as_deref(), prompt);
    let answer = match ssh_askpass_request(&env("LOOKINFILES_ASKPASS").unwrap_or_default(), kind, prompt) {
        Ok(answer) => answer,
        Err(e) => {
            if !e.matches(gio::IOErrorEnum::Cancelled) {
                let mut err = std::io::stderr();
                let _ = err.write_all(&[b"lookinfiles askpass: ", e.message().as_bytes(), b"\n"].concat());
            }
            return 1;
        }
    };
    let mut out = std::io::stdout();
    let _ = out.write_all(answer.as_bytes());
    let _ = out.write_all(b"\n");
    let _ = out.flush();
    0
}
