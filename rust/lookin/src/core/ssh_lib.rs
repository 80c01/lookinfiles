//! libssh (core/ssh_lib.rs): the only module that calls it. A session, its
//! channels and keys are Rust values that cannot leave their thread (a
//! libssh session is not thread-safe): the thread of the link
//! (ssh_link.rs) makes, uses and frees them. The session is non-blocking.

use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_long, c_uint, c_void, CStr};
use std::ptr::{null, null_mut, NonNull};
use std::rc::Rc;

const SSH_OK: c_int = 0;
const SSH_ERROR: c_int = -1;
const SSH_AGAIN: c_int = -2;
const SSH_EOF: c_int = -127;
const SSH_CLOSED: c_int = 0x01;
const SSH_CLOSED_ERROR: c_int = 0x04;
const SSH_WRITE_PENDING: c_int = 0x08;
const SSH_LOG_DEBUG: c_int = 3;
const SSH_PUBLICKEY_HASH_SHA256: c_int = 2;

const SSH_OPTIONS_HOST: c_int = 0;
const SSH_OPTIONS_PORT: c_int = 1;
const SSH_OPTIONS_USER: c_int = 4;
const SSH_OPTIONS_IDENTITY: c_int = 6;
const SSH_OPTIONS_KNOWNHOSTS: c_int = 8;
const SSH_OPTIONS_TIMEOUT: c_int = 9;
const SSH_OPTIONS_PROXYCOMMAND: c_int = 19;
const SSH_OPTIONS_GLOBAL_KNOWNHOSTS: c_int = 35;
const SSH_OPTIONS_NODELAY: c_int = 36;
const SSH_OPTIONS_PROCESS_CONFIG: c_int = 38;

pub const AUTH_METHOD_PASSWORD: c_int = 0x0002;
pub const AUTH_METHOD_PUBLICKEY: c_int = 0x0004;
pub const AUTH_METHOD_INTERACTIVE: c_int = 0x0010;

/// The most one read takes
const READ_MAX: usize = 128 * 1024;

/// socket_t of libssh
#[cfg(windows)]
type Socket = usize;
#[cfg(windows)]
const INVALID_SOCKET: Socket = !0;
#[cfg(not(windows))]
type Socket = c_int;
#[cfg(not(windows))]
const INVALID_SOCKET: Socket = -1;

type Raw = *mut c_void; // ssh_session, ssh_channel, ssh_key, ssh_event
type OnChannel = unsafe extern "C" fn(Raw, Raw, *mut c_void);
type OnExitSignal = unsafe extern "C" fn(Raw, Raw, *const c_char, c_int, *const c_char, *const c_char, *mut c_void);
type LogCallback = unsafe extern "C" fn(c_int, *const c_char, *const c_char, *mut c_void);

/// struct ssh_counter_struct, written by libssh
#[repr(C)]
#[derive(Default)]
struct Counter {
    in_bytes: Cell<u64>,
    out_bytes: Cell<u64>,
    in_packets: Cell<u64>,
    out_packets: Cell<u64>,
}

/// struct ssh_channel_callbacks_struct (libssh/callbacks.h): its size says
/// which members there are, so a newer libssh reads this one too
#[repr(C)]
struct ChannelCallbacks {
    size: usize,
    userdata: *mut c_void,
    data: *const c_void,
    eof: Option<OnChannel>,
    close: Option<OnChannel>,
    signal: *const c_void,
    exit_status: Option<unsafe extern "C" fn(Raw, Raw, c_int, *mut c_void)>,
    exit_signal: Option<OnExitSignal>,
    pty_request: *const c_void,
    shell_request: *const c_void,
    auth_agent_req: *const c_void,
    x11_req: *const c_void,
    pty_window_change: *const c_void,
    exec_request: *const c_void,
    env_request: *const c_void,
    subsystem_request: *const c_void,
    write_wontblock: Option<unsafe extern "C" fn(Raw, Raw, u32, *mut c_void) -> c_int>,
    open_response: *const c_void,
    request_response: *const c_void,
}

extern "C" {
    fn ssh_threads_get_default() -> *mut c_void;
    fn ssh_threads_set_callbacks(cb: *mut c_void) -> c_int;
    fn ssh_init() -> c_int;
    fn ssh_version(req: c_int) -> *const c_char;
    fn ssh_set_log_callback(cb: LogCallback) -> c_int;
    fn ssh_set_log_level(level: c_int) -> c_int;
    fn ssh_get_random(dest: *mut c_void, len: c_int, strong: c_int) -> c_int;
    fn ssh_string_free_char(s: *mut c_char);

    fn ssh_new() -> Raw;
    fn ssh_free(session: Raw);
    fn ssh_connect(session: Raw) -> c_int;
    fn ssh_disconnect(session: Raw);
    fn ssh_is_connected(session: Raw) -> c_int;
    fn ssh_get_status(session: Raw) -> c_int;
    fn ssh_get_error(session: Raw) -> *const c_char;
    fn ssh_get_fd(session: Raw) -> Socket;
    fn ssh_get_poll_flags(session: Raw) -> c_int;
    fn ssh_set_blocking(session: Raw, blocking: c_int);
    fn ssh_set_counters(session: Raw, socket: *mut Counter, raw: *mut Counter);
    fn ssh_send_keepalive(session: Raw) -> c_int;
    fn ssh_options_set(session: Raw, kind: c_int, value: *const c_void) -> c_int;
    fn ssh_options_get(session: Raw, kind: c_int, value: *mut *mut c_char) -> c_int;
    fn ssh_options_get_port(session: Raw, port: *mut c_uint) -> c_int;
    fn ssh_options_parse_config(session: Raw, filename: *const c_char) -> c_int;

    fn ssh_event_new() -> Raw;
    fn ssh_event_free(event: Raw);
    fn ssh_event_add_session(event: Raw, session: Raw) -> c_int;
    fn ssh_event_remove_session(event: Raw, session: Raw) -> c_int;
    fn ssh_event_dopoll(event: Raw, timeout: c_int) -> c_int;

    fn ssh_get_issue_banner(session: Raw) -> *mut c_char;
    fn ssh_userauth_none(session: Raw, username: *const c_char) -> c_int;
    fn ssh_userauth_list(session: Raw, username: *const c_char) -> c_int;
    fn ssh_userauth_agent(session: Raw, username: *const c_char) -> c_int;
    fn ssh_userauth_try_publickey(session: Raw, username: *const c_char, pubkey: Raw) -> c_int;
    fn ssh_userauth_publickey(session: Raw, username: *const c_char, privkey: Raw) -> c_int;
    fn ssh_userauth_password(session: Raw, username: *const c_char, password: *const c_char) -> c_int;
    fn ssh_userauth_kbdint(session: Raw, user: *const c_char, submethods: *const c_char) -> c_int;
    fn ssh_userauth_kbdint_getnprompts(session: Raw) -> c_int;
    fn ssh_userauth_kbdint_getinstruction(session: Raw) -> *const c_char;
    fn ssh_userauth_kbdint_getprompt(session: Raw, i: c_uint, echo: *mut c_char) -> *const c_char;
    fn ssh_userauth_kbdint_setanswer(session: Raw, i: c_uint, answer: *const c_char) -> c_int;

    fn ssh_session_is_known_server(session: Raw) -> c_int;
    fn ssh_session_update_known_hosts(session: Raw) -> c_int;
    fn ssh_get_server_publickey(session: Raw, key: *mut Raw) -> c_int;
    fn ssh_get_publickey_hash(key: Raw, kind: c_int, hash: *mut *mut u8, hlen: *mut usize) -> c_int;
    fn ssh_get_fingerprint_hash(kind: c_int, hash: *mut u8, len: usize) -> *mut c_char;
    fn ssh_clean_pubkey_hash(hash: *mut *mut u8);
    fn ssh_key_type(key: Raw) -> c_int;
    fn ssh_key_type_to_char(kind: c_int) -> *const c_char;
    fn ssh_key_free(key: Raw);
    fn ssh_pki_import_pubkey_file(filename: *const c_char, pkey: *mut Raw) -> c_int;
    fn ssh_pki_import_privkey_file(
        filename: *const c_char,
        passphrase: *const c_char,
        auth_fn: *const c_void,
        auth_data: *mut c_void,
        pkey: *mut Raw,
    ) -> c_int;
    fn ssh_pki_export_privkey_to_pubkey(privkey: Raw, pkey: *mut Raw) -> c_int;

    fn ssh_channel_new(session: Raw) -> Raw;
    fn ssh_channel_free(channel: Raw);
    fn ssh_set_channel_callbacks(channel: Raw, cb: *mut ChannelCallbacks) -> c_int;
    fn ssh_remove_channel_callbacks(channel: Raw, cb: *mut ChannelCallbacks) -> c_int;
    fn ssh_channel_open_session(channel: Raw) -> c_int;
    fn ssh_channel_request_pty_size(channel: Raw, term: *const c_char, cols: c_int, rows: c_int) -> c_int;
    fn ssh_channel_request_exec(channel: Raw, cmd: *const c_char) -> c_int;
    fn ssh_channel_request_subsystem(channel: Raw, subsystem: *const c_char) -> c_int;
    fn ssh_channel_request_shell(channel: Raw) -> c_int;
    fn ssh_channel_change_pty_size(channel: Raw, cols: c_int, rows: c_int) -> c_int;
    fn ssh_channel_is_open(channel: Raw) -> c_int;
    fn ssh_channel_is_closed(channel: Raw) -> c_int;
    fn ssh_channel_is_eof(channel: Raw) -> c_int;
    fn ssh_channel_read_nonblocking(channel: Raw, dest: *mut c_void, count: u32, is_stderr: c_int) -> c_int;
    fn ssh_channel_window_size(channel: Raw) -> u32;
    fn ssh_channel_write(channel: Raw, data: *const c_void, len: u32) -> c_int;
    fn ssh_channel_send_eof(channel: Raw) -> c_int;
    fn ssh_channel_close(channel: Raw) -> c_int;
    fn ssh_channel_get_exit_state(
        channel: Raw,
        code: *mut u32,
        signal: *mut *mut c_char,
        core_dumped: *mut c_int,
    ) -> c_int;
}

// ---------------------------------------------------------------------------
// The library
// ---------------------------------------------------------------------------

/// Start libssh, once
pub fn init() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: plain calls, before any session
        unsafe {
            ssh_threads_set_callbacks(ssh_threads_get_default());
            ssh_init();
        }
    });
}

/// The version of libssh
pub fn version() -> Vec<u8> {
    // SAFETY: a static string or NULL
    unsafe { text(ssh_version(0)) }.unwrap_or_else(|| b"(null)".to_vec())
}

/// Fill `dest` with random bytes; false when libssh has none
pub fn random(dest: &mut [u8]) -> bool {
    // SAFETY: dest's bytes
    unsafe { ssh_get_random(dest.as_mut_ptr().cast(), dest.len() as c_int, 1) == 1 }
}

thread_local! {
    static LOGGER: Cell<Option<fn(c_int, &[u8], &[u8])>> = const { Cell::new(None) };
}

unsafe extern "C" fn on_log(priority: c_int, function: *const c_char, message: *const c_char, _data: *mut c_void) {
    if let Some(f) = LOGGER.get() {
        f(priority, &text(function).unwrap_or_default(), &text(message).unwrap_or_default());
    }
}

/// Send libssh's messages of the calling thread to `f` (priority, function,
/// message)
pub fn log_to(f: fn(c_int, &[u8], &[u8])) {
    LOGGER.set(Some(f));
    // SAFETY: libssh keeps the callback and level per thread
    unsafe {
        ssh_set_log_callback(on_log);
        ssh_set_log_level(SSH_LOG_DEBUG);
    }
}

/// The bytes of a C string, None for NULL
///
/// # Safety
/// `p` NULL or a C string.
unsafe fn text(p: *const c_char) -> Option<Vec<u8>> {
    (!p.is_null()).then(|| CStr::from_ptr(p).to_bytes().to_vec())
}

/// text() of a string libssh gives away
///
/// # Safety
/// `p` NULL or a string to free with ssh_string_free_char().
unsafe fn take_text(p: *mut c_char) -> Option<Vec<u8>> {
    let t = text(p);
    if !p.is_null() {
        ssh_string_free_char(p);
    }
    t
}

/// Zero bytes, a write the optimizer may not drop
pub fn wipe(bytes: &mut [u8]) {
    for b in bytes.iter_mut() {
        // SAFETY: a byte of the slice
        unsafe { std::ptr::write_volatile(b, 0) };
    }
}

/// A password, passphrase, answer or ticket: zeroed when dropped
pub struct Secret(Vec<u8>); // with its NUL

impl Secret {
    /// The bytes before the first NUL
    pub fn new(s: &[u8]) -> Secret {
        let s = crate::glib::until_nul(s);
        let mut v = Vec::with_capacity(s.len() + 1); // never moved: no copy left behind
        v.extend_from_slice(s);
        v.push(0);
        Secret(v)
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0[..self.0.len() - 1]
    }

    fn as_c_str(&self) -> &CStr {
        CStr::from_bytes_with_nul(&self.0).unwrap_or_default()
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

/// A key of a file or of the server
pub struct Key(NonNull<c_void>);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: our key, freed once
        unsafe { ssh_key_free(self.0.as_ptr()) };
    }
}

impl Key {
    /// The key `f` gives through its out parameter, None when it fails
    fn from_out(f: impl FnOnce(*mut Raw) -> c_int) -> Option<Key> {
        let mut raw = null_mut();
        let rc = f(&mut raw);
        let key = NonNull::new(raw).map(Key);
        key.filter(|_| rc == SSH_OK)
    }

    pub fn read_public(path: &CStr) -> Option<Key> {
        // SAFETY: a C string and a location
        Key::from_out(|out| unsafe { ssh_pki_import_pubkey_file(path.as_ptr(), out) })
    }

    /// The private key of a file; None too when the passphrase is wrong
    pub fn read_private(path: &CStr, passphrase: Option<&Secret>) -> Option<Key> {
        let pass = passphrase.map_or(c"", Secret::as_c_str);
        // SAFETY: C strings, no callback, a location
        Key::from_out(|out| unsafe {
            ssh_pki_import_privkey_file(path.as_ptr(), pass.as_ptr(), null(), null_mut(), out)
        })
    }

    /// The public part of a private key
    pub fn to_public(&self) -> Option<Key> {
        // SAFETY: a live key and a location
        Key::from_out(|out| unsafe { ssh_pki_export_privkey_to_pubkey(self.0.as_ptr(), out) })
    }

    /// "ED25519"
    fn type_name(&self) -> Option<Vec<u8>> {
        // SAFETY: a live key; a static string
        unsafe { text(ssh_key_type_to_char(ssh_key_type(self.0.as_ptr()))) }
    }

    /// "SHA256:...", None when it cannot be computed
    fn fingerprint(&self) -> Option<Vec<u8>> {
        let mut hash: *mut u8 = null_mut();
        let mut len = 0usize;
        // SAFETY: a live key; the hash libssh gives, freed here
        unsafe {
            if ssh_get_publickey_hash(self.0.as_ptr(), SSH_PUBLICKEY_HASH_SHA256, &mut hash, &mut len) != 0 {
                return None;
            }
            let fp = take_text(ssh_get_fingerprint_hash(SSH_PUBLICKEY_HASH_SHA256, hash, len));
            ssh_clean_pubkey_hash(&mut hash);
            Some(fp.unwrap_or_default())
        }
    }
}

// ---------------------------------------------------------------------------
// Sessions
// ---------------------------------------------------------------------------

/// Where a call that does not block stands
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Step {
    Done,
    /// Call again once the socket is ready
    Again,
    Failed,
}

fn step(rc: c_int) -> Step {
    match rc {
        SSH_OK => Step::Done,
        SSH_AGAIN => Step::Again,
        _ => Step::Failed,
    }
}

/// The answer of an authentication call
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Auth {
    Success,
    Denied,
    /// Accepted, another method is needed too
    Partial,
    /// Keyboard-interactive: the server asks something
    Info,
    Again,
    Error,
}

fn auth(rc: c_int) -> Auth {
    match rc {
        0 => Auth::Success,
        2 => Auth::Partial,
        3 => Auth::Info,
        4 => Auth::Again,
        -1 => Auth::Error,
        _ => Auth::Denied, // 1
    }
}

/// What known_hosts says of the server's key
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum KnownHost {
    Known,
    /// Not in the file, or no file
    Unknown,
    Changed,
    Error,
}

/// The options of a session once ~/.ssh/config is read (for the log)
#[derive(Default)]
pub struct Resolved {
    pub host: Option<Vec<u8>>,
    pub user: Option<Vec<u8>>,
    pub proxy_command: Option<Vec<u8>>,
    pub port: c_uint,
}

struct RawSession {
    raw: NonNull<c_void>,
    socket: Box<Counter>, // libssh writes there while the session lives
    packets: Box<Counter>,
}

impl Drop for RawSession {
    fn drop(&mut self) {
        // SAFETY: our session, freed once; its channels and event, which
        // hold this value, are gone
        unsafe { ssh_free(self.raw.as_ptr()) };
    }
}

/// A connection to a server (its handles share it: freed after the last)
pub struct Session(Rc<RawSession>);

// Every call below takes the live session of its value, on the one thread
// that has it: that is the SAFETY of each block without a line of its own.
impl Session {
    /// A new session, non-blocking; None without memory
    pub fn new() -> Option<Session> {
        init();
        // SAFETY: a plain call
        let raw = NonNull::new(unsafe { ssh_new() })?;
        let s = RawSession { raw, socket: Box::default(), packets: Box::default() };
        // SAFETY: the counters stay in their boxes until ssh_free(); their
        // fields are cells
        unsafe {
            ssh_set_counters(
                raw.as_ptr(),
                (&*s.socket as *const Counter).cast_mut(),
                (&*s.packets as *const Counter).cast_mut(),
            );
            ssh_set_blocking(raw.as_ptr(), 0);
        }
        Some(Session(Rc::new(s)))
    }

    fn raw(&self) -> Raw {
        self.0.raw.as_ptr()
    }

    fn set_text(&self, option: c_int, value: &CStr) {
        // SAFETY: an option that takes a C string, copied
        unsafe { ssh_options_set(self.raw(), option, value.as_ptr().cast()) };
    }

    fn set_int(&self, option: c_int, value: c_int) {
        // SAFETY: an option that takes an int, copied
        unsafe { ssh_options_set(self.raw(), option, (&value as *const c_int).cast()) };
    }

    /// The host; ~/.ssh/config is read by read_config() only
    pub fn set_host(&self, host: &CStr) {
        self.set_text(SSH_OPTIONS_HOST, host);
        self.set_int(SSH_OPTIONS_PROCESS_CONFIG, 0);
    }

    /// Read a configuration file (None: the user's and the system's)
    pub fn read_config(&self, file: Option<&CStr>) {
        // SAFETY: NULL or a C string
        unsafe { ssh_options_parse_config(self.raw(), file.map_or(null(), CStr::as_ptr)) };
    }

    pub fn set_user(&self, user: &CStr) {
        self.set_text(SSH_OPTIONS_USER, user);
    }

    pub fn set_port(&self, port: c_uint) {
        // SAFETY: the option takes an unsigned int, copied
        unsafe { ssh_options_set(self.raw(), SSH_OPTIONS_PORT, (&port as *const c_uint).cast()) };
    }

    pub fn set_identity(&self, file: &CStr) {
        self.set_text(SSH_OPTIONS_IDENTITY, file);
    }

    /// The known_hosts file, instead of the user's and the system's
    pub fn set_known_hosts(&self, file: &CStr) {
        self.set_text(SSH_OPTIONS_KNOWNHOSTS, file);
        self.set_text(SSH_OPTIONS_GLOBAL_KNOWNHOSTS, c"/dev/null");
    }

    pub fn set_timeout(&self, seconds: u32) {
        let seconds = seconds as c_long;
        // SAFETY: the option takes a long, copied
        unsafe { ssh_options_set(self.raw(), SSH_OPTIONS_TIMEOUT, (&seconds as *const c_long).cast()) };
    }

    pub fn set_nodelay(&self) {
        self.set_int(SSH_OPTIONS_NODELAY, 1);
    }

    fn option(&self, option: c_int) -> Option<Vec<u8>> {
        let mut value = null_mut();
        // SAFETY: a location; the string is ours
        unsafe {
            let rc = ssh_options_get(self.raw(), option, &mut value);
            take_text(value).filter(|_| rc == SSH_OK)
        }
    }

    /// The user (of ~/.ssh/config when set_user() was not called)
    pub fn user(&self) -> Option<Vec<u8>> {
        self.option(SSH_OPTIONS_USER)
    }

    pub fn resolved(&self) -> Resolved {
        let mut port = 0;
        // SAFETY: a location
        unsafe { ssh_options_get_port(self.raw(), &mut port) };
        Resolved {
            host: self.option(SSH_OPTIONS_HOST),
            user: self.user(),
            proxy_command: self.option(SSH_OPTIONS_PROXYCOMMAND),
            port,
        }
    }

    pub fn connect(&self) -> Step {
        step(unsafe { ssh_connect(self.raw()) })
    }

    pub fn disconnect(&self) {
        if self.is_connected() {
            unsafe { ssh_disconnect(self.raw()) };
        }
    }

    pub fn is_connected(&self) -> bool {
        unsafe { ssh_is_connected(self.raw()) != 0 }
    }

    /// Whether the connection is gone
    pub fn is_lost(&self) -> bool {
        !self.is_connected() || unsafe { ssh_get_status(self.raw()) } & (SSH_CLOSED | SSH_CLOSED_ERROR) != 0
    }

    /// libssh's last error, None when it has nothing to say
    pub fn error(&self) -> Option<Vec<u8>> {
        // SAFETY: a string of the session, copied
        unsafe { text(ssh_get_error(self.raw())) }.filter(|t| !t.is_empty()).map(|t| crate::glib::make_valid(&t))
    }

    /// Its socket, None before there is one
    pub fn socket(&self) -> Option<i64> {
        let fd = unsafe { ssh_get_fd(self.raw()) };
        (fd != INVALID_SOCKET).then_some(fd as i64)
    }

    /// ssh_get_poll_flags()
    pub fn poll_flags(&self) -> c_int {
        unsafe { ssh_get_poll_flags(self.raw()) }
    }

    /// Whether libssh has bytes to send
    pub fn has_output(&self) -> bool {
        self.poll_flags() & SSH_WRITE_PENDING != 0
    }

    /// The bytes the socket received
    pub fn bytes_received(&self) -> u64 {
        self.0.socket.in_bytes.get()
    }

    pub fn packets_received(&self) -> u64 {
        self.0.packets.in_packets.get()
    }

    /// Send a keep-alive request
    pub fn send_keepalive(&self) {
        // In non-blocking mode libssh keeps the state of the last request
        // after its reply: the first call then only clears it, and the
        // second one sends (it does nothing when the first one sent)
        unsafe { ssh_send_keepalive(self.raw()) };
        if self.is_connected() {
            unsafe { ssh_send_keepalive(self.raw()) };
        }
    }

    // --- The server's key

    pub fn known_host(&self) -> KnownHost {
        match unsafe { ssh_session_is_known_server(self.raw()) } {
            1 => KnownHost::Known,
            0 | -1 => KnownHost::Unknown,
            2 | 3 => KnownHost::Changed,
            _ => KnownHost::Error,
        }
    }

    /// Add the server's key to known_hosts; false when it cannot
    pub fn save_host_key(&self) -> bool {
        unsafe { ssh_session_update_known_hosts(self.raw()) == SSH_OK }
    }

    /// The type and fingerprint of the server's key
    pub fn host_key(&self) -> Option<(Vec<u8>, Vec<u8>)> {
        // SAFETY: a location
        let key = Key::from_out(|out| unsafe { ssh_get_server_publickey(self.raw(), out) })?;
        let fingerprint = key.fingerprint()?;
        Some((key.type_name().unwrap_or_else(|| b"SSH".to_vec()), fingerprint))
    }

    // --- Authentication (a NULL user: the session's)

    pub fn auth_none(&self) -> Auth {
        auth(unsafe { ssh_userauth_none(self.raw(), null()) })
    }

    /// The methods the server accepts (AUTH_METHOD_...)
    pub fn auth_methods(&self) -> c_int {
        unsafe { ssh_userauth_list(self.raw(), null()) }
    }

    pub fn auth_agent(&self) -> Auth {
        auth(unsafe { ssh_userauth_agent(self.raw(), null()) })
    }

    /// Whether the server would take this public key
    pub fn auth_offer_key(&self, public: &Key) -> Auth {
        auth(unsafe { ssh_userauth_try_publickey(self.raw(), null(), public.0.as_ptr()) })
    }

    pub fn auth_key(&self, private: &Key) -> Auth {
        auth(unsafe { ssh_userauth_publickey(self.raw(), null(), private.0.as_ptr()) })
    }

    pub fn auth_password(&self, password: &Secret) -> Auth {
        auth(unsafe { ssh_userauth_password(self.raw(), null(), password.as_c_str().as_ptr()) })
    }

    pub fn auth_interactive(&self) -> Auth {
        auth(unsafe { ssh_userauth_kbdint(self.raw(), null(), null()) })
    }

    /// How many questions Auth::Info brought
    pub fn question_count(&self) -> c_int {
        unsafe { ssh_userauth_kbdint_getnprompts(self.raw()) }
    }

    pub fn question(&self, i: c_int) -> Option<Vec<u8>> {
        let mut echo: c_char = 0;
        // SAFETY: a location; a string of the session, copied
        unsafe { text(ssh_userauth_kbdint_getprompt(self.raw(), i as c_uint, &mut echo)) }
    }

    /// The text above the questions, None when there is none
    pub fn instruction(&self) -> Option<Vec<u8>> {
        // SAFETY: a string of the session, copied
        unsafe { text(ssh_userauth_kbdint_getinstruction(self.raw())) }.filter(|t| !t.is_empty())
    }

    pub fn answer_question(&self, i: c_int, answer: &Secret) {
        // SAFETY: a C string, copied
        unsafe { ssh_userauth_kbdint_setanswer(self.raw(), i as c_uint, answer.as_c_str().as_ptr()) };
    }

    /// What the server shows before the login
    pub fn banner(&self) -> Option<Vec<u8>> {
        // SAFETY: a string that is ours
        unsafe { take_text(ssh_get_issue_banner(self.raw())) }
    }

    // --- Once authenticated

    /// Its poller, None without memory
    pub fn poller(&self) -> Option<Poller> {
        // SAFETY: a new event, given the live session
        unsafe {
            let event = NonNull::new(ssh_event_new())?;
            ssh_event_add_session(event.as_ptr(), self.raw());
            Some(Poller { event, session: Rc::clone(&self.0) })
        }
    }

    /// A channel, not open yet; None without memory
    pub fn channel(&self) -> Option<Channel> {
        let raw = NonNull::new(unsafe { ssh_channel_new(self.raw()) })?;
        let news = Box::into_raw(Box::<ChannelNews>::default());
        let callbacks = Box::into_raw(Box::new(ChannelCallbacks {
            size: std::mem::size_of::<ChannelCallbacks>(), // ssh_callbacks_init()
            userdata: news.cast(),
            // no data callback: libssh then buffers per channel and holds
            // back the window of a channel nobody reads
            data: null(),
            eof: Some(on_eof),
            close: Some(on_close),
            signal: null(),
            exit_status: Some(on_exit_status),
            exit_signal: Some(on_exit_signal),
            pty_request: null(),
            shell_request: null(),
            auth_agent_req: null(),
            x11_req: null(),
            pty_window_change: null(),
            exec_request: null(),
            env_request: null(),
            subsystem_request: null(),
            write_wontblock: Some(on_write_wontblock),
            open_response: null(),
            request_response: null(),
        }));
        // SAFETY: the callbacks and their data live until the channel's drop
        let hooked = unsafe { ssh_set_channel_callbacks(raw.as_ptr(), callbacks) } == SSH_OK;
        Some(Channel { raw, callbacks, hooked, news, session: Session(Rc::clone(&self.0)) })
    }
}

/// Reads and writes the socket of an authenticated session
pub struct Poller {
    event: NonNull<c_void>,
    session: Rc<RawSession>,
}

impl Poller {
    /// Read and write what the socket takes now, without waiting; false on
    /// an error
    pub fn poll(&self) -> bool {
        // SAFETY: the live event and its session
        unsafe { ssh_event_dopoll(self.event.as_ptr(), 0) != SSH_ERROR }
    }
}

impl Drop for Poller {
    fn drop(&mut self) {
        // SAFETY: our event, freed once, before its session
        unsafe {
            ssh_event_remove_session(self.event.as_ptr(), self.session.raw.as_ptr());
            ssh_event_free(self.event.as_ptr());
        }
    }
}

// ---------------------------------------------------------------------------
// Channels
// ---------------------------------------------------------------------------

/// What the callbacks heard
#[derive(Default)]
struct ChannelNews {
    eof: Cell<bool>,
    closed: Cell<bool>,
    exit: Cell<Option<c_int>>,
}

impl ChannelNews {
    /// The first status told counts
    fn set_exit(&self, status: c_int) {
        if self.exit.get().is_none() {
            self.exit.set(Some(status));
        }
    }
}

// The callbacks: libssh hands them the ChannelNews of a live channel, on the
// thread of the session

unsafe extern "C" fn on_eof(_s: Raw, _ch: Raw, news: *mut c_void) {
    (*news.cast::<ChannelNews>()).eof.set(true);
}

unsafe extern "C" fn on_close(_s: Raw, _ch: Raw, news: *mut c_void) {
    (*news.cast::<ChannelNews>()).closed.set(true);
}

unsafe extern "C" fn on_exit_status(_s: Raw, _ch: Raw, status: c_int, news: *mut c_void) {
    (*news.cast::<ChannelNews>()).set_exit(status);
}

unsafe extern "C" fn on_exit_signal(
    _s: Raw,
    _ch: Raw,
    _signal: *const c_char,
    _core: c_int,
    _msg: *const c_char,
    _lang: *const c_char,
    news: *mut c_void,
) {
    (*news.cast::<ChannelNews>()).set_exit(128);
}

unsafe extern "C" fn on_write_wontblock(_s: Raw, _ch: Raw, _bytes: u32, _news: *mut c_void) -> c_int {
    0
}

/// What a read gave
pub enum Read {
    Data(Vec<u8>),
    Nothing,
    End,
    Failed,
}

/// What a write did
pub enum Write {
    Wrote(usize),
    /// The window is full
    Later,
    Failed,
}

pub struct Channel {
    raw: NonNull<c_void>,
    callbacks: *mut ChannelCallbacks, // ours, as news: libssh has both
    hooked: bool,
    news: *mut ChannelNews,
    session: Session,
}

// As for Session: every block takes the live channel of its value
impl Channel {
    fn raw(&self) -> Raw {
        self.raw.as_ptr()
    }

    fn news(&self) -> &ChannelNews {
        // SAFETY: allocated with the channel, freed with it; its fields are cells
        unsafe { &*self.news }
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn open(&self) -> Step {
        step(unsafe { ssh_channel_open_session(self.raw()) })
    }

    pub fn request_pty(&self, term: &CStr, cols: c_int, rows: c_int) -> Step {
        step(unsafe { ssh_channel_request_pty_size(self.raw(), term.as_ptr(), cols, rows) })
    }

    pub fn request_exec(&self, command: &CStr) -> Step {
        step(unsafe { ssh_channel_request_exec(self.raw(), command.as_ptr()) })
    }

    pub fn request_subsystem(&self, name: &CStr) -> Step {
        step(unsafe { ssh_channel_request_subsystem(self.raw(), name.as_ptr()) })
    }

    pub fn request_shell(&self) -> Step {
        step(unsafe { ssh_channel_request_shell(self.raw()) })
    }

    pub fn resize_pty(&self, cols: c_int, rows: c_int) -> Step {
        step(unsafe { ssh_channel_change_pty_size(self.raw(), cols, rows) })
    }

    pub fn is_closed(&self) -> bool {
        self.news().closed.get() || unsafe { ssh_channel_is_closed(self.raw()) != 0 }
    }

    /// Whether the server sends nothing more (what it sent may be unread)
    pub fn is_eof(&self) -> bool {
        self.news().eof.get() || self.is_closed() || unsafe { ssh_channel_is_eof(self.raw()) != 0 }
    }

    /// Read at most `max` bytes of stdout, or of stderr
    pub fn read(&self, max: usize, stderr: bool) -> Read {
        thread_local! {
            static BUFFER: RefCell<Vec<u8>> = RefCell::new(vec![0; READ_MAX]);
        }
        BUFFER.with_borrow_mut(|buf| {
            let max = max.min(buf.len());
            // SAFETY: max bytes of the buffer
            let n = unsafe {
                ssh_channel_read_nonblocking(self.raw(), buf.as_mut_ptr().cast(), max as u32, stderr as c_int)
            };
            match n {
                SSH_EOF => Read::End,
                SSH_ERROR => Read::Failed,
                n if n > 0 => Read::Data(buf[..(n as usize).min(max)].to_vec()),
                _ => Read::Nothing,
            }
        })
    }

    /// Write what the window takes of `data`: it never blocks
    pub fn write(&self, data: &[u8]) -> Write {
        // SAFETY: at most the bytes of data
        unsafe {
            let n = data.len().min(ssh_channel_window_size(self.raw()) as usize);
            if n == 0 {
                return Write::Later;
            }
            match ssh_channel_write(self.raw(), data.as_ptr().cast(), n as u32) {
                SSH_ERROR => Write::Failed,
                n if n > 0 => Write::Wrote(n as usize),
                _ => Write::Later,
            }
        }
    }

    pub fn send_eof(&self) -> Step {
        step(unsafe { ssh_channel_send_eof(self.raw()) })
    }

    /// The exit status the server told (128 for a signal)
    pub fn exit(&self) -> Option<c_int> {
        self.news().exit.get()
    }

    /// exit(), asking libssh too: at the end of the channel
    pub fn final_exit(&self) -> Option<c_int> {
        if self.exit().is_none() {
            let (mut code, mut signal, mut core) = (0u32, null_mut(), 0);
            // SAFETY: locations; the signal's name is ours
            unsafe {
                if ssh_channel_get_exit_state(self.raw(), &mut code, &mut signal, &mut core) == SSH_OK {
                    if take_text(signal).is_some() {
                        self.news().set_exit(128);
                    } else if code != u32::MAX {
                        self.news().set_exit(code as c_int);
                    }
                }
            }
        }
        self.exit()
    }

    fn unhook(&mut self) {
        if std::mem::take(&mut self.hooked) {
            // SAFETY: the callbacks set in Session::channel()
            unsafe { ssh_remove_channel_callbacks(self.raw(), self.callbacks) };
        }
    }

    /// Close it on the server too, then free it
    pub fn close(mut self) {
        self.unhook();
        unsafe {
            if ssh_channel_is_open(self.raw()) != 0 && ssh_channel_is_closed(self.raw()) == 0 {
                ssh_channel_close(self.raw());
            }
        }
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        self.unhook();
        // SAFETY: our channel, freed once, then what its callbacks used
        unsafe {
            ssh_channel_free(self.raw());
            drop(Box::from_raw(self.callbacks));
            drop(Box::from_raw(self.news));
        }
    }
}
