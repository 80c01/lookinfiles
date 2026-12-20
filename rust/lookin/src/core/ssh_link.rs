//! One shared non-blocking libssh connection per remote machine
//! (src/core/ssh_link.h): a thread of its own with its own GMainContext,
//! libssh in non-blocking mode polled through a level-triggered source on
//! its socket (ssh_watch.rs). This file: the registry, the socket watch, the
//! prompts and ready report, the teardown, keep-alive and channel pumping,
//! the lifecycle; ssh_link_auth.rs: connecting, the host key check and the
//! authentication; ssh_link_open.rs: opening channels.

use super::ssh_channel::{check, ssh_channel_core_unref, ssh_channel_fail, ssh_channel_is_dead, ssh_channel_pump, Core};
pub(crate) use super::ssh_trace::{ssh_trace_sample, ssh_trace_session};
use super::ssh_trace::{ssh_trace_bytes, ssh_trace_setup, ssh_trace_thread};
use super::ssh_watch::{ssh_watch_new, ssh_watch_set_condition, ssh_watch_state};
use crate::gettext::tr;
use crate::glib::{self, Gboolean};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::{null_mut, NonNull};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::Mutex;

pub(crate) const CONNECT_TIMEOUT_MS: u32 = 20000;
const KEEPALIVE_DEFAULT_MS: u32 = 15000;
const KEEPALIVE_MAX_MISSES: u32 = 3;

// libssh
pub(crate) const SSH_OK: c_int = 0;
pub(crate) const SSH_ERROR: c_int = -1;
pub(crate) const SSH_AGAIN: c_int = -2;
const SSH_CLOSED: c_int = 0x01;
const SSH_CLOSED_ERROR: c_int = 0x04;
const SSH_WRITE_PENDING: c_int = 0x08;

// GIOCondition
use gtk4::glib::ffi::G_IO_IN as IO_IN;
use gtk4::glib::ffi::G_IO_OUT as IO_OUT;
use gtk4::glib::ffi::G_IO_ERR as IO_ERR;
use gtk4::glib::ffi::G_IO_HUP as IO_HUP;

// GIOErrorEnum
use gtk4::gio::ffi::G_IO_ERROR_FAILED as IO_ERROR_FAILED;
use gtk4::gio::ffi::G_IO_ERROR_CONNECTION_CLOSED as IO_ERROR_CONNECTION_CLOSED;
use gtk4::gio::ffi::G_IO_ERROR_NOT_CONNECTED as IO_ERROR_NOT_CONNECTED;

use gtk4::glib::ffi::G_PRIORITY_DEFAULT as PRIORITY_DEFAULT;

// SshLinkAskKind
pub(crate) const ASK_SECRET: c_int = 0;
pub(crate) const ASK_CONFIRM: c_int = 1;
const ASK_NOTICE: c_int = 2;

/// socket_t of libssh
#[cfg(windows)]
pub(crate) type Socket = usize;
#[cfg(windows)]
const INVALID_SOCKET: Socket = !0;
#[cfg(not(windows))]
pub(crate) type Socket = c_int;
#[cfg(not(windows))]
const INVALID_SOCKET: Socket = -1;

pub(crate) type GError = c_void;
type SourceFunc = unsafe extern "C" fn(*mut c_void) -> Gboolean;
type Notify = Option<unsafe extern "C" fn(*mut c_void)>;
type AsyncReady = Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void)>;
type AskFunc = Option<unsafe extern "C" fn(*mut SshLinkAsk, c_int, *const c_char, *mut c_void)>;
type ReadyFunc = Option<unsafe extern "C" fn(*mut SshLink, Gboolean, *const c_char, *mut c_void)>;

extern "C" {
    fn g_getenv(name: *const c_char) -> *const c_char;
    fn g_io_error_quark() -> u32;
    fn g_error_new_literal(domain: u32, code: c_int, message: *const c_char) -> *mut GError;
    fn g_error_copy(error: *const GError) -> *mut GError;
    fn g_propagate_error(dest: *mut *mut GError, src: *mut GError);
    fn g_cancellable_set_error_if_cancelled(cancellable: *mut c_void, error: *mut *mut GError) -> Gboolean;
    fn g_main_context_default() -> *mut c_void;
    fn g_main_context_is_owner(context: *mut c_void) -> Gboolean;
    fn g_main_context_iteration(context: *mut c_void, may_block: Gboolean) -> Gboolean;
    fn g_main_context_push_thread_default(context: *mut c_void);
    fn g_main_context_pop_thread_default(context: *mut c_void);
    fn g_main_context_invoke(context: *mut c_void, function: SourceFunc, data: *mut c_void);
    fn g_main_context_invoke_full(context: *mut c_void, priority: c_int, function: SourceFunc, data: *mut c_void, notify: Notify);
    fn g_timeout_source_new(interval: c_uint) -> *mut c_void;
    fn g_source_set_callback(source: *mut c_void, func: SourceFunc, data: *mut c_void, notify: Notify);
    fn g_source_attach(source: *mut c_void, context: *mut c_void) -> c_uint;
    fn g_source_destroy(source: *mut c_void);
    fn g_source_unref(source: *mut c_void);
    fn g_task_new(source: *mut c_void, cancellable: *mut c_void, callback: AsyncReady, data: *mut c_void) -> *mut c_void;
    fn g_task_set_source_tag(task: *mut c_void, tag: *const c_void);
    fn g_task_return_error(task: *mut c_void, error: *mut GError);
    fn g_task_propagate_pointer(task: *mut c_void, error: *mut *mut GError) -> *mut c_void;
    fn g_object_unref(object: *mut c_void);
    pub(crate) fn g_strdup_printf(format: *const c_char, ...) -> *mut c_char;
    // libssh
    fn ssh_threads_get_default() -> *mut c_void;
    fn ssh_threads_set_callbacks(cb: *mut c_void) -> c_int;
    fn ssh_init() -> c_int;
    pub(crate) fn ssh_get_error(error: *mut c_void) -> *const c_char;
    pub(crate) fn ssh_is_connected(session: *mut c_void) -> c_int;
    fn ssh_get_status(session: *mut c_void) -> c_int;
    fn ssh_get_fd(session: *mut c_void) -> Socket;
    fn ssh_get_poll_flags(session: *mut c_void) -> c_int;
    fn ssh_disconnect(session: *mut c_void);
    fn ssh_free(session: *mut c_void);
    fn ssh_event_new() -> *mut c_void;
    fn ssh_event_add_session(event: *mut c_void, session: *mut c_void) -> c_int;
    fn ssh_event_remove_session(event: *mut c_void, session: *mut c_void) -> c_int;
    fn ssh_event_free(event: *mut c_void);
    fn ssh_event_dopoll(event: *mut c_void, timeout: c_int) -> c_int;
    fn ssh_send_keepalive(session: *mut c_void) -> c_int;
    fn ssh_channel_new(session: *mut c_void) -> *mut c_void;
    fn ssh_key_free(key: *mut c_void);
}

/// Write a trace line (ssh_trace.rs) when tracing is on
pub(crate) fn trace(text: &str) {
    ssh_trace_bytes(text.as_bytes());
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum LinkState {
    Connecting,
    Hostkey,
    Auth,
    WaitAsk,
    Ready,
    Closed,
}

/// The authentication steps, in the order they are tried
#[derive(Clone, Copy, PartialEq, PartialOrd)]
pub(crate) enum AuthStep {
    None,
    Agent,
    PubkeyNext,
    PubkeyTry,
    PubkeyLoad,
    PubkeySign,
    Kbdint,
    PasswordAsk,
    PasswordSend,
    Exhausted,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum AskStage {
    None,
    Hostkey,
    Passphrase,
    Kbdint,
    Password,
}

/// struct ssh_counter_struct
#[repr(C)]
#[derive(Default)]
pub(crate) struct Counter {
    pub(crate) in_bytes: u64,
    pub(crate) out_bytes: u64,
    pub(crate) in_packets: u64,
    pub(crate) out_packets: u64,
}

/// A password, passphrase or answer: zeroed when dropped
pub(crate) struct Secret(Vec<u8>); // with its NUL

impl Secret {
    pub(crate) fn new(s: &[u8]) -> Secret {
        let mut v = Vec::with_capacity(s.len() + 1);
        v.extend_from_slice(s);
        v.push(0);
        Secret(v)
    }

    pub(crate) fn as_ptr(&self) -> *const c_char {
        self.0.as_ptr().cast()
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        for b in self.0.iter_mut() {
            // SAFETY: a byte of the vector
            unsafe { std::ptr::write_volatile(b, 0) };
        }
    }
}

/// An owned handle: `$free` runs on it once, when the value is dropped
macro_rules! owned_handle {
    ($(#[$m:meta])* $vis:vis struct $name:ident, |$p:ident| $free:expr) => {
        $(#[$m])*
        $vis struct $name(NonNull<c_void>);

        impl $name {
            /// Own `raw` (NULL: None)
            ///
            /// # Safety
            /// `raw` NULL or a handle of this kind that nothing else frees.
            $vis unsafe fn from_raw(raw: *mut c_void) -> Option<$name> {
                NonNull::new(raw).map($name)
            }

            $vis fn as_ptr(&self) -> *mut c_void {
                self.0.as_ptr()
            }
        }

        impl Drop for $name {
            fn drop(&mut self) {
                let $p = self.0.as_ptr();
                // SAFETY: the handle this value owns, freed once
                unsafe { $free }
            }
        }
    };
}

owned_handle!(
    /// The libssh session of a link: ssh_free() when dropped, which the link
    /// thread does in link_cleanup_on_thread()
    pub(crate) struct Session, |s| ssh_free(s)
);

owned_handle!(
    /// The libssh event polling a ready link's session: ssh_event_free()
    /// when dropped (link thread, link_cleanup_on_thread())
    struct Event, |e| ssh_event_free(e)
);

owned_handle!(
    /// A libssh key (the server's host key, a key being tried):
    /// ssh_key_free() when dropped
    pub(crate) struct Key, |k| ssh_key_free(k)
);

owned_handle!(
    /// An attached GSource the link or the relay keeps: destroyed and
    /// unreferenced when dropped (the C's clear_source())
    pub(crate) struct OwnedSource, |src| {
        g_source_destroy(src);
        g_source_unref(src);
    }
);

impl Key {
    /// Call `f`, a libssh function giving a new key through its out
    /// parameter: its return code and that key, now owned
    ///
    /// # Safety
    /// `f` leaves NULL or a new key that nothing else frees.
    pub(crate) unsafe fn from_out(f: impl FnOnce(&mut *mut c_void) -> c_int) -> (c_int, Option<Key>) {
        let mut raw = null_mut();
        let rc = f(&mut raw);
        (rc, Key::from_raw(raw))
    }
}

/// The pointer of an optional source, NULL for None
fn source_ptr(src: &Option<OwnedSource>) -> *mut c_void {
    src.as_ref().map_or(null_mut(), OwnedSource::as_ptr)
}

pub struct SshLinkAsk {
    link: *mut SshLink,
    seq: u64,
    pub(crate) answer: Option<Secret>,
    replied: bool,
}

pub struct SshLink {
    refs: AtomicI32,
    pub(crate) host: CString,
    pub(crate) user: Option<CString>,
    pub(crate) identity_file: Option<CString>,
    reg_key: Vec<u8>,
    pub(crate) port: c_int,

    pub(crate) ask_func: AskFunc,
    ask_data: *mut c_void,
    ready_func: ReadyFunc,
    ready_data: *mut c_void,

    pub(crate) opt_config_file: Option<CString>,
    pub(crate) opt_known_hosts: Option<CString>,
    pub(crate) opt_try_agent: bool,
    pub(crate) opt_try_default_keys: bool,
    keepalive_ms: u32,

    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    // the loop first: dropped (unreferenced) before the context, as the C did
    pub(crate) main_loop: gtk4::glib::MainLoop,
    pub(crate) ctx: gtk4::glib::MainContext,
    up: AtomicBool,
    closing: AtomicBool,
    ready_reported: AtomicBool,

    // Link-thread-only state
    pub(crate) state: LinkState,
    pub(crate) auth_step: AuthStep,
    pub(crate) auth_methods: c_int,
    pub(crate) session: Option<Session>,
    event: Option<Event>,
    pub(crate) sc: Counter,
    pub(crate) rc: Counter,

    watched_fd: Socket,
    sock_src: Option<OwnedSource>,
    pub(crate) connect_timer: Option<OwnedSource>,
    pub(crate) retry_timer: Option<OwnedSource>,
    keepalive_timer: Option<OwnedSource>,
    sock_cond: c_uint,

    keepalive_sent: bool,
    keepalive_misses: u32,
    keepalive_in_packets: u64,

    pub(crate) ask_seq: u64,
    pub(crate) ask_stage: AskStage,

    pub(crate) key_paths: Option<Vec<CString>>,
    pub(crate) key_idx: usize,
    pub(crate) cur_pubkey: Option<Key>,
    pub(crate) cur_privkey: Option<Key>,
    pub(crate) pass_tries: c_int,
    pub(crate) kbdint_idx: c_int,
    pub(crate) kbdint_n: c_int,
    pub(crate) pw_tries: c_int,
    pub(crate) pending_secret: Option<Secret>,

    channels: Option<Vec<*mut Core>>,
}

// ---------------------------------------------------------------------------
// Global initialisation, registry, and test overrides
// ---------------------------------------------------------------------------

/// reg_key -> SshLink (unowned; removed on close)
static REGISTRY: Mutex<Option<HashMap<Vec<u8>, usize>>> = Mutex::new(None);

struct Options {
    config_file: Option<CString>,
    known_hosts: Option<CString>,
    try_agent: bool,
    try_default_keys: bool,
    keepalive_ms: u32,
}

static OPTIONS: Mutex<Options> = Mutex::new(Options { config_file: None, known_hosts: None, try_agent: true, try_default_keys: true, keepalive_ms: KEEPALIVE_DEFAULT_MS });

fn ensure_libssh_init() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: plain calls
        unsafe {
            ssh_trace_setup();
            ssh_threads_set_callbacks(ssh_threads_get_default());
            ssh_init();
        }
    });
}

/// "user@host:port" of a target
unsafe fn target_key(t: *const SshTarget) -> Vec<u8> {
    let (user, host, port) = if t.is_null() {
        (&b""[..], &b""[..], 22)
    } else {
        (glib::cstr((*t).user).unwrap_or(b""), glib::cstr((*t).host).unwrap_or(b""), if (*t).port > 0 { (*t).port } else { 22 })
    };
    let mut k = user.to_vec();
    k.push(b'@');
    k.extend_from_slice(host);
    k.extend_from_slice(format!(":{port}").as_bytes());
    k
}

fn registry() -> std::sync::MutexGuard<'static, Option<HashMap<Vec<u8>, usize>>> {
    REGISTRY.lock().unwrap_or_else(|e| e.into_inner())
}

unsafe fn registry_insert(l: *mut SshLink) {
    let mut reg = registry();
    if !(*l).closing.load(Ordering::SeqCst) {
        reg.get_or_insert_with(HashMap::new).insert((*l).reg_key.clone(), l as usize);
    }
}

pub(crate) unsafe fn registry_remove(l: *mut SshLink) {
    let mut reg = registry();
    if let Some(map) = reg.as_mut() {
        if map.get(&(*l).reg_key) == Some(&(l as usize)) {
            map.remove(&(*l).reg_key);
        }
    }
}

/// SshTarget
#[repr(C)]
pub struct SshTarget {
    host: *const c_char,
    user: *const c_char,
    port: c_int,
    identity_file: *const c_char,
}

/// # Safety
/// `target` NULL or an SshTarget.
#[no_mangle]
pub unsafe extern "C" fn ssh_link_lookup(target: *const SshTarget) -> *mut SshLink {
    if target.is_null() || none_or_empty(glib::cstr((*target).host)) {
        return null_mut();
    }
    let key = target_key(target);
    let reg = registry();
    let found = reg.as_ref().and_then(|m| m.get(&key)).map(|&p| p as *mut SshLink);
    match found {
        Some(l) if (*l).up.load(Ordering::SeqCst) && !(*l).closing.load(Ordering::SeqCst) => ssh_link_ref(l),
        _ => null_mut(),
    }
}

/// NULL or ""
fn none_or_empty(b: Option<&[u8]>) -> bool {
    b.is_none_or(|b| b.is_empty())
}

static ENABLED_CHOICE: AtomicI32 = AtomicI32::new(-1); // ssh_link_set_enabled(); -1: the default

#[no_mangle]
pub extern "C" fn ssh_link_set_enabled(choice: c_int) {
    ENABLED_CHOICE.store(choice, Ordering::SeqCst);
}

#[no_mangle]
pub extern "C" fn ssh_link_enabled() -> Gboolean {
    // SAFETY: a C string or NULL
    let env = unsafe { glib::cstr(g_getenv(c"LOOKINFILES_SSH_LIBSSH".as_ptr())) }; // wins over the choice
    if let Some(e) = env {
        if !e.is_empty() {
            return (e != b"0") as Gboolean;
        }
    }
    let choice = ENABLED_CHOICE.load(Ordering::SeqCst);
    if cfg!(windows) {
        (choice != 0) as Gboolean
    } else {
        (choice > 0) as Gboolean
    }
}

fn options() -> std::sync::MutexGuard<'static, Options> {
    OPTIONS.lock().unwrap_or_else(|e| e.into_inner())
}

unsafe fn opt_cstring(p: *const c_char) -> Option<CString> {
    glib::cstr(p).map(glib::cstring)
}

/// # Safety
/// `config_file`, `known_hosts` NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn ssh_link_set_test_options(config_file: *const c_char, known_hosts: *const c_char, try_agent: Gboolean, try_default_keys: Gboolean) {
    let mut o = options();
    o.config_file = opt_cstring(config_file);
    o.known_hosts = opt_cstring(known_hosts);
    o.try_agent = try_agent != 0;
    o.try_default_keys = try_default_keys != 0;
}

#[no_mangle]
pub extern "C" fn ssh_link_set_keepalive_ms(interval_ms: c_uint) {
    options().keepalive_ms = if interval_ms > 0 { interval_ms } else { KEEPALIVE_DEFAULT_MS };
}

// ---------------------------------------------------------------------------
// Socket polling (non-blocking, level-triggered: ssh_watch.rs)
// ---------------------------------------------------------------------------

impl SshLink {
    /// The session pointer, NULL when the link has none
    pub(crate) fn session_ptr(&self) -> *mut c_void {
        self.session.as_ref().map_or(null_mut(), Session::as_ptr)
    }
}

unsafe fn drop_socket_watch(l: *mut SshLink) {
    (*l).sock_src = None;
    (*l).watched_fd = INVALID_SOCKET;
    (*l).sock_cond = 0;
}

/// A timeout source on the link's context calling `f` with the link
pub(crate) unsafe fn add_timer(l: *mut SshLink, ms: u32, f: SourceFunc) -> Option<OwnedSource> {
    let src = g_timeout_source_new(ms);
    g_source_set_callback(src, f, l.cast(), None);
    g_source_attach(src, (*l).ctx.as_ptr().cast());
    OwnedSource::from_raw(src)
}

pub(crate) unsafe fn update_socket_watch(l: *mut SshLink) {
    if (*l).state == LinkState::Closed || (*l).session.is_none() {
        drop_socket_watch(l);
        (*l).retry_timer = None;
        return;
    }
    let fd = ssh_get_fd((*l).session_ptr());
    if fd == INVALID_SOCKET {
        drop_socket_watch(l);
        if (*l).state == LinkState::Connecting && (*l).retry_timer.is_none() {
            (*l).retry_timer = add_timer(l, 10, auth::on_retry_timer);
        }
        return;
    }
    (*l).retry_timer = None;
    if fd != (*l).watched_fd {
        drop_socket_watch(l);
        (*l).watched_fd = fd;
    }

    let mut cond = IO_IN | IO_HUP | IO_ERR;
    let flags = ssh_get_poll_flags((*l).session_ptr());
    // Writable is asked for only when libssh has bytes to send, or while the
    // TCP connection is still being made (nothing received yet): a connected
    // socket is always writable, so asking more would spin
    let tcp_pending = (*l).state == LinkState::Connecting && flags == 0 && (*l).sc.in_bytes == 0;
    if (flags & SSH_WRITE_PENDING) != 0 || tcp_pending {
        cond |= IO_OUT;
    }
    if (*l).sock_src.is_some() && (*l).sock_cond == cond {
        return;
    }
    trace(&format!(
        "watch fd={} in={} out={} poll_flags=0x{:x} state={} sock_in={}",
        fd as i64,
        (cond & IO_IN != 0) as i32,
        (cond & IO_OUT != 0) as i32,
        flags as u32,
        (*l).state as i32,
        (*l).sc.in_bytes
    ));
    if let Some(src) = (*l).sock_src.as_ref() {
        // same socket, other condition
        ssh_watch_set_condition(src.as_ptr().cast(), cond);
        (*l).sock_cond = cond;
        return;
    }
    let Some(src) = OwnedSource::from_raw(ssh_watch_new(fd as i64, cond).cast()) else {
        trace(&format!("watch failed on fd={}", fd as i64));
        (*l).sock_cond = 0;
        return;
    };
    g_source_set_callback(src.as_ptr(), on_socket_ready, l.cast(), None);
    g_source_attach(src.as_ptr(), (*l).ctx.as_ptr().cast());
    (*l).sock_src = Some(src);
    (*l).sock_cond = cond;
}

static SOCKET_READY_CALLS: AtomicU32 = AtomicU32::new(0); // spinning shows as a fast count

unsafe extern "C" fn on_socket_ready(data: *mut c_void) -> Gboolean {
    let l = data.cast::<SshLink>();
    if ssh_trace_sample(&SOCKET_READY_CALLS) {
        trace(&format!(
            "socket ready #{} state={} ready=0x{:x} poll_flags=0x{:x} sock_in={}",
            SOCKET_READY_CALLS.load(Ordering::Relaxed),
            (*l).state as i32,
            ssh_watch_state(source_ptr(&(*l).sock_src).cast()),
            ssh_get_poll_flags((*l).session_ptr()) as u32,
            (*l).sc.in_bytes
        ));
    }
    match (*l).state {
        LinkState::Connecting => auth::drive_connect(l),
        LinkState::Auth => auth::drive_auth(l),
        LinkState::Ready => link_pump_ready(l),
        _ => {}
    }
    1
}

// ---------------------------------------------------------------------------
// Ready reporting & prompts (always on the default main context)
// ---------------------------------------------------------------------------

struct ReadyReport {
    link: *mut SshLink,
    ok: bool,
    error_text: Option<CString>,
}

unsafe extern "C" fn on_ready_main(data: *mut c_void) -> Gboolean {
    let rep = Box::from_raw(data.cast::<ReadyReport>());
    let l = rep.link;
    if let Some(f) = (*l).ready_func {
        if !(*l).closing.load(Ordering::SeqCst) {
            f(l, rep.ok as Gboolean, rep.error_text.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()), (*l).ready_data);
        }
    }
    ssh_link_unref(l);
    0
}

pub(crate) unsafe fn report_ready(l: *mut SshLink, ok: bool, error_text: Option<&CStr>) {
    if (*l).ready_reported.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        return;
    }
    if (*l).closing.load(Ordering::SeqCst) || (*l).ready_func.is_none() {
        return;
    }
    let rep = Box::new(ReadyReport { link: ssh_link_ref(l), ok, error_text: if ok { None } else { Some(error_text.map_or_else(CString::default, CStr::to_owned)) } });
    g_main_context_invoke(null_mut(), on_ready_main, Box::into_raw(rep).cast());
}

unsafe extern "C" fn ask_free(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let ask = Box::from_raw(data.cast::<SshLinkAsk>());
    if !ask.link.is_null() {
        ssh_link_unref(ask.link);
    }
    // the answer is wiped when dropped
}

struct AskDispatch {
    ask: *mut SshLinkAsk,
    link: *mut SshLink,
    kind: c_int,
    prompt: *mut c_char,
}

unsafe extern "C" fn on_ask_main(data: *mut c_void) -> Gboolean {
    let mut d = Box::from_raw(data.cast::<AskDispatch>());
    let l = d.link;
    match (*l).ask_func {
        Some(f) if !(*l).closing.load(Ordering::SeqCst) => {
            f(d.ask, d.kind, d.prompt, (*l).ask_data);
            d.ask = null_mut();
        }
        _ => {
            if !d.ask.is_null() {
                ssh_link_reply(std::mem::replace(&mut d.ask, null_mut()), std::ptr::null());
            }
        }
    }
    glib::g_free(d.prompt.cast());
    ssh_link_unref(l);
    0
}

pub(crate) unsafe fn send_notice(l: *mut SshLink, text: *const c_char) {
    if (*l).ask_func.is_none() || none_or_empty(glib::cstr(text)) {
        return;
    }
    let d = Box::new(AskDispatch { ask: null_mut(), link: ssh_link_ref(l), kind: ASK_NOTICE, prompt: glib::g_utf8_make_valid(text, -1) });
    g_main_context_invoke(null_mut(), on_ask_main, Box::into_raw(d).cast());
}

pub(crate) unsafe fn send_ask(l: *mut SshLink, kind: c_int, stage: AskStage, prompt: *const c_char) {
    // Pause socket polling while waiting for user input so a remote HUP
    // cannot busy-spin the link loop
    (*l).sock_src = None;
    (*l).sock_cond = 0;
    (*l).state = LinkState::WaitAsk;
    (*l).ask_stage = stage;
    (*l).ask_seq += 1;

    let ask = Box::into_raw(Box::new(SshLinkAsk { link: ssh_link_ref(l), seq: (*l).ask_seq, answer: None, replied: false }));
    let text = if prompt.is_null() { c"".as_ptr() } else { prompt };
    let d = Box::new(AskDispatch { ask, link: ssh_link_ref(l), kind, prompt: glib::g_utf8_make_valid(text, -1) });
    g_main_context_invoke(null_mut(), on_ask_main, Box::into_raw(d).cast());
}

/// # Safety
/// `ask` NULL or an ask not replied to yet; `answer` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn ssh_link_reply(ask: *mut SshLinkAsk, answer: *const c_char) {
    if ask.is_null() {
        return;
    }
    if !check(!(*ask).replied, c"ssh_link_reply", c"!ask->replied") {
        return;
    }
    (*ask).replied = true;
    (*ask).answer = glib::cstr(answer).map(Secret::new);
    let l = (*ask).link;
    if (*l).closing.load(Ordering::SeqCst) {
        ask_free(ask.cast());
        return;
    }
    g_main_context_invoke_full((*l).ctx.as_ptr().cast(), PRIORITY_DEFAULT, auth::on_ask_replied_on_link, ask.cast(), Some(ask_free));
}

/// The ask's link and sequence number (ssh_link_auth.rs)
pub(crate) unsafe fn ask_parts(ask: *mut SshLinkAsk) -> (*mut SshLink, u64) {
    ((*ask).link, (*ask).seq)
}

// ---------------------------------------------------------------------------
// Teardown & failure (link thread)
// ---------------------------------------------------------------------------

pub(crate) unsafe fn clear_auth_scratch(l: *mut SshLink) {
    (*l).key_paths = None;
    (*l).cur_pubkey = None;
    (*l).cur_privkey = None;
    (*l).pending_secret = None;
}

unsafe fn link_cleanup_on_thread(l: *mut SshLink, channel_err: *const GError) {
    (*l).up.store(false, Ordering::SeqCst);
    registry_remove(l);
    (*l).state = LinkState::Closed;
    (*l).connect_timer = None;
    (*l).retry_timer = None;
    (*l).keepalive_timer = None;
    clear_auth_scratch(l);

    if let Some(channels) = (*l).channels.as_mut() {
        let err = if channel_err.is_null() {
            g_error_new_literal(g_io_error_quark(), IO_ERROR_CONNECTION_CLOSED, tr("the SSH connection to the remote machine was closed").as_ptr())
        } else {
            g_error_copy(channel_err)
        };
        for &core in channels.iter() {
            ssh_channel_fail(core, err);
        }
        glib::g_error_free(err);
        for core in std::mem::take(channels) {
            ssh_channel_core_unref(core);
        }
    }

    drop_socket_watch(l);
    if let Some(event) = (*l).event.take() {
        if let Some(s) = (*l).session.as_ref() {
            ssh_event_remove_session(event.as_ptr(), s.as_ptr());
        }
        drop(event); // freed before the session
    }
    if let Some(s) = (*l).session.take() {
        if ssh_is_connected(s.as_ptr()) != 0 {
            ssh_disconnect(s.as_ptr());
        }
        drop(s);
    }
}

/// Fail the link with `message` (NULL: a generic one)
pub(crate) unsafe fn link_fail(l: *mut SshLink, message: *const c_char) {
    let msg = match glib::cstr(message) {
        Some(m) => glib::cstring(m),
        None => tr("SSH connection failed"),
    };
    trace(&format!("link failed (state={}): {}", (*l).state as i32, String::from_utf8_lossy(msg.as_bytes())));
    let err = g_error_new_literal(g_io_error_quark(), IO_ERROR_CONNECTION_CLOSED, msg.as_ptr());
    link_cleanup_on_thread(l, err);
    glib::g_error_free(err);
    report_ready(l, false, Some(&msg));
    (*l).main_loop.quit();
}

/// Fail with libssh's error, else `fallback`
pub(crate) unsafe fn link_fail_session(l: *mut SshLink, fallback: &CStr) {
    let msg = match (*l).session.as_ref() {
        None => std::ptr::null(),
        Some(s) => ssh_get_error(s.as_ptr()),
    };
    if none_or_empty(glib::cstr(msg)) {
        link_fail(l, fallback.as_ptr());
    } else {
        let text = glib::g_utf8_make_valid(msg, -1);
        link_fail(l, text);
        glib::g_free(text.cast());
    }
}

// ---------------------------------------------------------------------------
// Keep-alive & channel pumping (LINK_READY, link thread)
// ---------------------------------------------------------------------------

unsafe fn prune_dead_channels(l: *mut SshLink) {
    if let Some(channels) = (*l).channels.as_mut() {
        let mut i = channels.len();
        while i > 0 {
            if ssh_channel_is_dead(channels[i - 1]) != 0 {
                ssh_channel_core_unref(channels.remove(i - 1));
            }
            i -= 1;
        }
    }
}

unsafe fn pump_channels(l: *mut SshLink) {
    let mut i = 0;
    // a pump may not change the table (C kept its length live too)
    while let Some(&core) = (*l).channels.as_ref().and_then(|c| c.get(i)) {
        ssh_channel_pump(core);
        i += 1;
    }
    prune_dead_channels(l);
}

unsafe fn session_is_lost(s: *mut c_void, poll_rc: c_int) -> bool {
    poll_rc == SSH_ERROR || ssh_is_connected(s) == 0 || (ssh_get_status(s) & (SSH_CLOSED | SSH_CLOSED_ERROR)) != 0
}

pub(crate) unsafe fn link_pump_ready(l: *mut SshLink) {
    if (*l).state != LinkState::Ready || (*l).session.is_none() {
        return;
    }
    let pkts_before = (*l).rc.in_packets;
    let poll_rc = match (*l).event.as_ref() {
        None => SSH_OK,
        Some(e) => ssh_event_dopoll(e.as_ptr(), 0),
    };
    if (*l).rc.in_packets != pkts_before {
        (*l).keepalive_misses = 0;
    }

    let lost = session_is_lost((*l).session_ptr(), poll_rc);
    if lost {
        // down before the channels hear of it: none may find the link up
        (*l).up.store(false, Ordering::SeqCst);
        registry_remove(l);
    }
    pump_channels(l); // the last bytes received still reach them
    if lost {
        link_fail_session(l, &tr("the connection to the remote machine was closed"));
        return;
    }

    // Flush any outgoing bytes channels just queued without blocking
    let event = (*l).event.as_ref().map_or(null_mut(), Event::as_ptr);
    if (ssh_get_poll_flags((*l).session_ptr()) & SSH_WRITE_PENDING) != 0 && !event.is_null() {
        let pkts2 = (*l).rc.in_packets;
        let rc2 = ssh_event_dopoll(event, 0);
        let lost2 = session_is_lost((*l).session_ptr(), rc2);
        if lost2 {
            (*l).up.store(false, Ordering::SeqCst);
            registry_remove(l);
        }
        if (*l).rc.in_packets != pkts2 {
            (*l).keepalive_misses = 0;
            pump_channels(l);
        }
        if lost2 {
            link_fail_session(l, &tr("the connection to the remote machine was closed"));
            return;
        }
    }
    update_socket_watch(l);
}

unsafe extern "C" fn on_keepalive_tick(data: *mut c_void) -> Gboolean {
    let l = data.cast::<SshLink>();
    if (*l).state != LinkState::Ready || (*l).session.is_none() {
        return 0;
    }
    if (*l).keepalive_sent {
        if (*l).rc.in_packets != (*l).keepalive_in_packets {
            (*l).keepalive_misses = 0;
        } else {
            (*l).keepalive_misses += 1;
            if (*l).keepalive_misses >= KEEPALIVE_MAX_MISSES {
                link_fail(l, tr("the SSH connection timed out").as_ptr());
                return 0;
            }
        }
    }
    (*l).keepalive_in_packets = (*l).rc.in_packets;
    (*l).keepalive_sent = true;

    // In non-blocking mode libssh leaves global_req_state in DENIED/ACCEPTED
    // after the previous keepalive reply arrives; the first ssh_send_keepalive()
    // clears it without sending (out_packets unchanged), so a second call sends
    let out_before = (*l).sc.out_packets;
    ssh_send_keepalive((*l).session_ptr());
    if (*l).sc.out_packets == out_before && ssh_is_connected((*l).session_ptr()) != 0 {
        ssh_send_keepalive((*l).session_ptr());
    }

    link_pump_ready(l);
    ((*l).state == LinkState::Ready) as Gboolean
}

pub(crate) unsafe fn enter_ready(l: *mut SshLink) {
    trace("authenticated");
    clear_auth_scratch(l);
    (*l).state = LinkState::Ready;
    (*l).event = Event::from_raw(ssh_event_new());
    // (libssh refuses a NULL event, as the C passed it)
    if let Some(e) = (*l).event.as_ref() {
        ssh_event_add_session(e.as_ptr(), (*l).session_ptr());
    }

    (*l).keepalive_sent = false;
    (*l).keepalive_misses = 0;
    (*l).keepalive_in_packets = (*l).rc.in_packets;
    (*l).keepalive_timer = add_timer(l, (*l).keepalive_ms, on_keepalive_tick);

    (*l).up.store(true, Ordering::SeqCst);
    registry_insert(l);
    report_ready(l, true, None);
    update_socket_watch(l);
}

// ---------------------------------------------------------------------------
// Thread and public lifecycle
// ---------------------------------------------------------------------------

pub(crate) unsafe fn is_closing(l: *mut SshLink) -> bool {
    (*l).closing.load(Ordering::SeqCst)
}

unsafe extern "C" fn on_close_on_link(data: *mut c_void) -> Gboolean {
    let l = data.cast::<SshLink>();
    link_cleanup_on_thread(l, std::ptr::null());
    (*l).main_loop.quit();
    ssh_link_unref(l);
    0
}

/// The start on the link thread when the link was closed meanwhile
pub(crate) unsafe fn stop_before_start(l: *mut SshLink) {
    link_cleanup_on_thread(l, std::ptr::null());
    (*l).main_loop.quit();
}

struct SendPtr(*mut SshLink);

// SAFETY: the link is shared between threads by design (atomics, a mutex,
// and link-thread-only state)
unsafe impl Send for SendPtr {}

unsafe fn link_thread_main(l: *mut SshLink) {
    let ctx = (*l).ctx.as_ptr().cast::<c_void>();
    g_main_context_push_thread_default(ctx);
    ssh_trace_thread();
    g_main_context_invoke(ctx, auth::on_start_on_link, l.cast());
    (*l).main_loop.run();
    while g_main_context_iteration(ctx, 0) != 0 {}
    link_cleanup_on_thread(l, std::ptr::null());
    g_main_context_pop_thread_default(ctx);
    ssh_link_unref(l);
}

/// # Safety
/// `target` an SshTarget; `ask`, `ready` NULL or functions taking their data.
#[no_mangle]
pub unsafe extern "C" fn ssh_link_connect(target: *const SshTarget, ask: AskFunc, ask_data: *mut c_void, ready: ReadyFunc, ready_data: *mut c_void) -> *mut SshLink {
    if !check(!target.is_null() && !none_or_empty(glib::cstr((*target).host)), c"ssh_link_connect", c"target != NULL && target->host != NULL && target->host[0] != '\\0'") {
        return null_mut();
    }
    ensure_libssh_init();
    let (config_file, known_hosts, try_agent, try_default_keys, keepalive_ms) = {
        let o = options();
        (o.config_file.clone(), o.known_hosts.clone(), o.try_agent, o.try_default_keys, o.keepalive_ms)
    };
    let ctx = gtk4::glib::MainContext::new();
    let l = Box::into_raw(Box::new(SshLink {
        refs: AtomicI32::new(2), // caller + link thread
        host: glib::cstring(glib::cstr((*target).host).unwrap_or(b"")),
        user: opt_cstring((*target).user),
        identity_file: opt_cstring((*target).identity_file),
        reg_key: target_key(target),
        port: (*target).port,
        ask_func: ask,
        ask_data,
        ready_func: ready,
        ready_data,
        opt_config_file: config_file,
        opt_known_hosts: known_hosts,
        opt_try_agent: try_agent,
        opt_try_default_keys: try_default_keys,
        keepalive_ms,
        thread: Mutex::new(None),
        main_loop: gtk4::glib::MainLoop::new(Some(&ctx), false),
        ctx,
        up: AtomicBool::new(false),
        closing: AtomicBool::new(false),
        ready_reported: AtomicBool::new(false),
        state: LinkState::Connecting,
        auth_step: AuthStep::None,
        auth_methods: 0,
        session: None,
        event: None,
        sc: Counter::default(),
        rc: Counter::default(),
        watched_fd: INVALID_SOCKET,
        sock_src: None,
        connect_timer: None,
        retry_timer: None,
        keepalive_timer: None,
        sock_cond: 0,
        keepalive_sent: false,
        keepalive_misses: 0,
        keepalive_in_packets: 0,
        ask_seq: 0,
        ask_stage: AskStage::None,
        key_paths: None,
        key_idx: 0,
        cur_pubkey: None,
        cur_privkey: None,
        pass_tries: 0,
        kbdint_idx: 0,
        kbdint_n: 0,
        pw_tries: 0,
        pending_secret: None,
        channels: Some(Vec::new()),
    }));
    let p = SendPtr(l);
    let handle = std::thread::Builder::new()
        .name("ssh-link".into())
        .spawn(move || {
            let p = p;
            // SAFETY: the thread holds a ref of the link
            unsafe { link_thread_main(p.0) }
        })
        .expect("ssh_link: cannot create the link thread");
    // the thread may have ended (and taken its ref) already: the caller's
    // ref keeps the link
    *(*l).thread.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
    l
}

/// # Safety
/// `link` a link.
#[no_mangle]
pub unsafe extern "C" fn ssh_link_ref(link: *mut SshLink) -> *mut SshLink {
    if !check(!link.is_null(), c"ssh_link_ref", c"link != NULL") {
        return null_mut();
    }
    (*link).refs.fetch_add(1, Ordering::SeqCst);
    link
}

fn take_thread(l: &SshLink) -> Option<std::thread::JoinHandle<()>> {
    l.thread.lock().unwrap_or_else(|e| e.into_inner()).take()
}

fn is_current(h: &std::thread::JoinHandle<()>) -> bool {
    h.thread().id() == std::thread::current().id()
}

/// # Safety
/// `link` NULL or a link.
#[no_mangle]
pub unsafe extern "C" fn ssh_link_close(link: *mut SshLink) {
    if link.is_null() {
        return;
    }
    (*link).up.store(false, Ordering::SeqCst);
    let first = (*link).closing.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_ok();
    registry_remove(link);
    if first {
        g_main_context_invoke((*link).ctx.as_ptr().cast(), on_close_on_link, ssh_link_ref(link).cast());
    }
    let t = {
        let mut slot = (*link).thread.lock().unwrap_or_else(|e| e.into_inner());
        match slot.as_ref() {
            Some(h) if !is_current(h) => slot.take(),
            _ => None,
        }
    };
    if let Some(h) = t {
        let _ = h.join();
    }
}

/// # Safety
/// `link` NULL or a link; the caller's ref goes.
#[no_mangle]
pub unsafe extern "C" fn ssh_link_unref(link: *mut SshLink) {
    if link.is_null() || (*link).refs.fetch_sub(1, Ordering::SeqCst) != 1 {
        return;
    }
    if let Some(h) = take_thread(&*link) {
        if !is_current(&h) {
            let _ = h.join();
        } // else: the link thread's own last ref, the handle detaches it
    }
    let mut l = Box::from_raw(link);
    if let Some(channels) = l.channels.as_ref() {
        for &core in channels {
            ssh_channel_core_unref(core);
        }
    }
    // The link thread freed its libssh handles (link_cleanup_on_thread());
    // were one left, it stays unfreed as in the C: libssh is not called off
    // the link thread
    std::mem::forget(l.event.take());
    std::mem::forget(l.session.take());
    std::mem::forget(l.cur_pubkey.take());
    std::mem::forget(l.cur_privkey.take());
    // the loop, then the context, unreferenced with the box
}

/// # Safety
/// `link` NULL or a link.
#[no_mangle]
pub unsafe extern "C" fn ssh_link_is_up(link: *const SshLink) -> Gboolean {
    (!link.is_null() && (*link).up.load(Ordering::SeqCst) && !(*link).closing.load(Ordering::SeqCst)) as Gboolean
}

#[path = "ssh_link_auth.rs"]
mod auth;
#[path = "ssh_link_open.rs"]
mod open;
pub use open::*;
