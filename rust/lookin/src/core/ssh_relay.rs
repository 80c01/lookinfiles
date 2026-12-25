//! Loopback TCP relay between a child process (Jupyter kernel, language
//! server, terminal) and an SSH channel on an existing SshLink
//! (src/core/ssh_relay.h): the server side, on a thread of its own with its
//! own GMainContext. This file: the shared helpers, the single-use tickets,
//! the relay command lines and the server's lifecycle; ssh_relay_conn.rs:
//! one connection (handshake, frames, flow control). The helper side is
//! ssh_relay_helper.rs.

use super::ssh_link::{ssh_link_is_up, ssh_link_ref, ssh_link_unref, trace, OwnedSource, SshLink};
use crate::glib::{self, Gboolean};
use gtk4::glib::translate::from_glib_none;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::Mutex;

pub(crate) const RELAY_PROTO_LINE: &[u8] = b"LOOKIN-RELAY 1";
pub(crate) const RELAY_MAX_FRAME: usize = 32768;
pub(crate) const RELAY_OUTQ_HIGH: usize = 256 * 1024;
pub(crate) const RELAY_MAX_HANDSHAKE_LEN: usize = 256 * 1024;
pub(crate) const RELAY_HANDSHAKE_SEC: c_uint = 10;
const TICKET_DEFAULT_TTL_MS: u32 = 60000;
const TICKET_SWEEP_SEC: c_uint = 5;
pub(crate) const STOP_SAFETY_MS: c_uint = 2000;

pub(crate) use gtk4::glib::ffi::G_PRIORITY_DEFAULT as PRIORITY_DEFAULT;
const SOCKET_FAMILY_IPV4: c_int = 2; // AF_INET
use gtk4::gio::ffi::G_SOCKET_PROTOCOL_TCP as SOCKET_PROTOCOL_TCP;
use gtk4::gio::ffi::G_SOCKET_TYPE_STREAM as SOCKET_TYPE_STREAM;
const IPPROTO_TCP: c_int = 6;
const TCP_NODELAY: c_int = 1; // Linux, Windows, macOS

/// GError (its fields read through glib::GErrorHead)
pub type GError = c_void;
type IncomingFunc = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void) -> Gboolean;

pub(crate) type SourceFunc = unsafe extern "C" fn(*mut c_void) -> Gboolean;
pub(crate) type AsyncReady = Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void)>;
type Notify = Option<unsafe extern "C" fn(*mut c_void)>;

extern "C" {
    pub(crate) fn g_object_ref(object: *mut c_void) -> *mut c_void;
    pub(crate) fn g_main_context_new() -> *mut c_void;
    pub(crate) fn g_main_context_unref(context: *mut c_void);
    fn g_main_context_push_thread_default(context: *mut c_void);
    fn g_main_context_pop_thread_default(context: *mut c_void);
    fn g_main_context_invoke(context: *mut c_void, function: SourceFunc, data: *mut c_void);
    fn g_main_loop_new(context: *mut c_void, is_running: Gboolean) -> *mut c_void;
    pub(crate) fn g_main_loop_quit(main_loop: *mut c_void);
    fn g_main_loop_unref(main_loop: *mut c_void);
    pub(crate) fn g_timeout_source_new(interval: c_uint) -> *mut c_void;
    pub(crate) fn g_timeout_source_new_seconds(interval: c_uint) -> *mut c_void;
    pub(crate) fn g_source_set_callback(source: *mut c_void, func: SourceFunc, data: *mut c_void, notify: Notify);
    pub(crate) fn g_source_attach(source: *mut c_void, context: *mut c_void) -> c_uint;
    fn g_propagate_error(dest: *mut *mut GError, src: *mut GError);
    fn g_socket_service_new() -> *mut c_void;
    fn g_socket_service_start(service: *mut c_void);
    fn g_socket_service_stop(service: *mut c_void);
    fn g_socket_listener_close(listener: *mut c_void);
    fn g_socket_listener_add_address(
        listener: *mut c_void,
        address: *mut c_void,
        kind: c_int,
        protocol: c_int,
        source_object: *mut c_void,
        effective_address: *mut *mut c_void,
        error: *mut *mut GError,
    ) -> Gboolean;
    fn g_inet_address_new_loopback(family: c_int) -> *mut c_void;
    fn g_inet_socket_address_new(address: *mut c_void, port: u16) -> *mut c_void;
    fn g_inet_socket_address_get_port(address: *mut c_void) -> u16;
    fn g_signal_connect_data(
        instance: *mut c_void,
        signal: *const c_char,
        handler: IncomingFunc,
        data: *mut c_void,
        destroy: *mut c_void,
        flags: c_int,
    ) -> std::ffi::c_ulong;
    pub(crate) fn g_socket_connection_get_socket(connection: *mut c_void) -> *mut c_void;
    fn g_socket_set_option(
        socket: *mut c_void,
        level: c_int,
        optname: c_int,
        value: c_int,
        error: *mut *mut GError,
    ) -> Gboolean;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_mkdir_with_parents(pathname: *const c_char, mode: c_int) -> c_int;
    fn g_path_get_basename(file_name: *const c_char) -> *mut c_char;
    #[cfg(windows)]
    fn g_path_get_dirname(file_name: *const c_char) -> *mut c_char;
    #[cfg(windows)]
    fn g_file_test(filename: *const c_char, test: c_int) -> Gboolean;
    fn g_random_int_range(begin: i32, end: i32) -> i32;
    fn ssh_get_random(where_: *mut c_void, len: c_int, strong: c_int) -> c_int;
}

// ---------------------------------------------------------------------------
// Shared helpers (framing, secrets, runtime directory)
// ---------------------------------------------------------------------------

/// Zero bytes the optimizer may not drop
pub(crate) fn wipe(b: &mut [u8]) {
    for x in b.iter_mut() {
        // SAFETY: a byte of the slice
        unsafe { std::ptr::write_volatile(x, 0) };
    }
}

/// A secret string, zeroed when dropped
pub(crate) struct Secret(pub(crate) Vec<u8>);

impl Drop for Secret {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}

/// Constant-time comparison (same pattern as ssh_askpass)
fn same_secret(a: &[u8], b: &[u8]) -> bool {
    let mut diff = (a.len() != b.len()) as u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

pub(crate) fn put_be32(v: u32) -> [u8; 4] {
    v.to_be_bytes()
}

pub(crate) unsafe fn enable_nodelay(conn: *mut c_void) {
    let sock = g_socket_connection_get_socket(conn);
    if !sock.is_null() {
        g_socket_set_option(sock, IPPROTO_TCP, TCP_NODELAY, 1, null_mut());
    }
}

unsafe fn take(p: *mut c_char) -> Vec<u8> {
    glib::take(p).unwrap_or_default()
}

/// `<runtime>/relay`, created 0700, or None when no private runtime dir exists
unsafe fn relay_dir() -> Option<CString> {
    let runtime = crate::core::app_paths::app_runtime_path()
        .map_or(std::ptr::null_mut(), |p| crate::glib::strdup(&crate::glib::path_bytes(&p)));
    if runtime.is_null() {
        return None;
    }
    let dir = g_build_filename(runtime, c"relay".as_ptr(), std::ptr::null::<c_char>());
    glib::g_free(runtime.cast());
    let dir_c = glib::cstring(&take(dir));
    if g_mkdir_with_parents(dir_c.as_ptr(), 0o700) != 0 {
        return None;
    }
    Some(dir_c)
}

/// 128 random bits as 32 lowercase hex digits
unsafe fn new_secret() -> Secret {
    let mut bytes = [0u8; 16];
    let ok = ssh_get_random(bytes.as_mut_ptr().cast(), bytes.len() as c_int, 1) == 1;
    #[cfg(unix)]
    let ok = ok || {
        use std::io::Read;
        std::fs::File::open("/dev/urandom").is_ok_and(|mut f| f.read_exact(&mut bytes).is_ok())
    };
    if !ok {
        for b in bytes.iter_mut() {
            *b = g_random_int_range(0, 256) as u8;
        }
    }
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut hex = Vec::with_capacity(32);
    for b in bytes {
        hex.push(HEX[(b >> 4) as usize]);
        hex.push(HEX[(b & 0x0f) as usize]);
    }
    wipe(&mut bytes);
    Secret(hex)
}

// ---------------------------------------------------------------------------
// Ticket registry (shared between caller threads and the relay thread)
// ---------------------------------------------------------------------------

struct Ticket {
    id: Vec<u8>,
    secret: Secret,
    path: Option<std::path::PathBuf>,
    link: *mut SshLink,
    tty: bool,
    expires_us: i64,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if let Some(p) = &self.path {
            let _ = std::fs::remove_file(p);
        }
        if !self.link.is_null() {
            // SAFETY: the ticket's ref
            unsafe { ssh_link_unref(self.link) };
        }
    }
}

struct State {
    program: Option<CString>,
    ticket_ttl_ms: u32, // 0 = TICKET_DEFAULT_TTL_MS
    ticket_seq: u64,
    tickets: Option<HashMap<Vec<u8>, Ticket>>,
    running: bool,
    port: u16,
    thread: Option<std::thread::JoinHandle<()>>,
}

// SAFETY: the links of the tickets are thread-safe refcounted objects
unsafe impl Send for State {}

static STATE: Mutex<State> = Mutex::new(State {
    program: None,
    ticket_ttl_ms: 0,
    ticket_seq: 0,
    tickets: None,
    running: false,
    port: 0,
    thread: None,
});

/// The relay thread's context and loop (read there without the lock)
pub(crate) static SERVER_CTX: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
pub(crate) static SERVER_LOOP: AtomicPtr<c_void> = AtomicPtr::new(null_mut());

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_us() -> i64 {
    extern "C" {
        fn g_get_monotonic_time() -> i64;
    }
    // SAFETY: a plain call
    unsafe { g_get_monotonic_time() }
}

fn sweep_expired_tickets_locked(st: &mut State) {
    let Some(tickets) = st.tickets.as_mut() else { return };
    let now = now_us();
    tickets.retain(|_, t| {
        if now >= t.expires_us {
            trace(&format!("relay: ticket expired id={}", String::from_utf8_lossy(&t.id)));
            false
        } else {
            true
        }
    });
}

/// Constant-time ticket lookup; consumes the ticket and deletes its file:
/// (a new link ref, tty, id) when it is valid
pub(crate) unsafe fn consume_ticket(candidate: &[u8]) -> Option<(*mut SshLink, bool, Vec<u8>)> {
    if candidate.is_empty() {
        return None;
    }
    let mut st = state();
    let now = now_us();
    let mut matched: Option<Vec<u8>> = None;
    if let Some(tickets) = st.tickets.as_ref() {
        // Always compare every ticket so timing does not reveal matches
        for t in tickets.values() {
            if same_secret(candidate, &t.secret.0) {
                matched = Some(t.id.clone());
            }
        }
    }
    let id = matched?;
    let t = st.tickets.as_mut().and_then(|m| m.remove(&id))?; // single-use; deletes the file when dropped
    let expired = now >= t.expires_us;
    if !expired && !t.link.is_null() && ssh_link_is_up(t.link) != 0 {
        Some((ssh_link_ref(t.link), t.tty, t.id.clone()))
    } else {
        trace(&format!("relay: ticket rejected id={} expired={}", String::from_utf8_lossy(&t.id), expired as i32));
        None
    }
}

/// # Safety
/// `program` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn ssh_relay_set_program(program: *const c_char) {
    state().program = glib::cstr(program).filter(|p| !p.is_empty()).map(glib::cstring);
}

#[no_mangle]
pub extern "C" fn ssh_relay_set_ticket_ttl_ms(ttl_ms: c_uint) {
    state().ticket_ttl_ms = ttl_ms;
}

#[no_mangle]
pub extern "C" fn ssh_relay_port() -> u16 {
    let st = state();
    if st.running {
        st.port
    } else {
        0
    }
}

/// Create the ticket file 0600, new (O_EXCL), retrying the id on collision:
/// (id, path)
unsafe fn write_ticket_file(dir: &CStr, secret: &Secret) -> Option<(Vec<u8>, std::path::PathBuf)> {
    let pid = std::process::id();
    for _ in 0..8 {
        let seq = {
            let mut st = state();
            st.ticket_seq += 1;
            st.ticket_seq
        };
        let id = format!("{pid}-{seq}").into_bytes();
        let idc = glib::cstring(&id);
        let path_c = take(g_build_filename(dir.as_ptr(), idc.as_ptr(), std::ptr::null::<c_char>()));
        let path = glib::path_from_bytes(&path_c);
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600).custom_flags(libc::O_NOFOLLOW); // std adds O_CLOEXEC
        }
        let mut f = match opts.open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        };
        let mut content = Secret(secret.0.clone());
        content.0.push(b'\n');
        use std::io::Write;
        let ok = f.write_all(&content.0).is_ok();
        drop(content);
        drop(f);
        if !ok {
            let _ = std::fs::remove_file(&path);
            return None;
        }
        return Some((id, path));
    }
    None
}

/// Program path for a relay invocation: on Windows a TTY needs the
/// console-subsystem helper next to the GUI executable so ConPTY attaches to
/// it; non-TTY keeps the GUI executable so no console window flashes
unsafe fn relay_program_for(main_program: &CStr, tty: bool) -> Option<CString> {
    if main_program.to_bytes().is_empty() {
        return None;
    }
    #[cfg(windows)]
    if tty {
        let dir = g_path_get_dirname(main_program.as_ptr());
        let helper = g_build_filename(dir, c"lookinfiles-relay.exe".as_ptr(), std::ptr::null::<c_char>());
        glib::g_free(dir.cast());
        let h = glib::cstring(&take(helper));
        if g_file_test(h.as_ptr(), 1) != 0 {
            return Some(h);
        }
        trace(&format!("relay: console helper not found: {}", String::from_utf8_lossy(h.as_bytes())));
        return None;
    }
    #[cfg(not(windows))]
    let _ = tty;
    Some(main_program.to_owned())
}

/// The words of the command reaching link through the relay (tty: for a
/// terminal), None when the link or the relay is not up
///
/// # Safety
/// `link` NULL or a link.
pub unsafe fn ssh_relay_argv(link: *mut SshLink, tty: bool) -> Option<Vec<Vec<u8>>> {
    if link.is_null() || ssh_link_is_up(link) == 0 {
        return None;
    }
    let (port, main_prog, ttl_ms) = {
        let st = state();
        match (&st.program, st.running && st.port != 0) {
            (Some(p), true) => {
                (st.port, p.clone(), if st.ticket_ttl_ms > 0 { st.ticket_ttl_ms } else { TICKET_DEFAULT_TTL_MS })
            }
            _ => return None,
        }
    };
    let prog = relay_program_for(&main_prog, tty)?;
    let dir = relay_dir()?;
    let secret = new_secret();
    let (id, path) = write_ticket_file(&dir, &secret)?;

    let t = Ticket {
        id: id.clone(),
        secret,
        path: Some(path),
        link: ssh_link_ref(link),
        tty,
        expires_us: now_us() + ttl_ms as i64 * 1000,
    };
    {
        let mut st = state();
        if !st.running {
            drop(st);
            drop(t);
            return None;
        }
        st.tickets.get_or_insert_with(HashMap::new).insert(id.clone(), t);
    }

    let base = take(g_path_get_basename(prog.as_ptr()));
    trace(&format!(
        "relay: issued ticket id={} port={} tty={} helper={}",
        String::from_utf8_lossy(&id),
        port,
        tty as i32,
        String::from_utf8_lossy(&base)
    ));

    Some(vec![prog.as_bytes().to_vec(), b"--ssh-channel".to_vec(), port.to_string().into_bytes(), id])
}

// ---------------------------------------------------------------------------
// Server thread lifecycle
// ---------------------------------------------------------------------------

/// The relay-thread-only server state
pub(crate) struct RelayServer {
    service: *mut c_void,
    pub(crate) active_conns: Vec<*mut conn::RelayConn>, // unowned
    pub(crate) live_conns: u32,
    pub(crate) stopping: bool,
    sweep_src: Option<OwnedSource>,
    stop_timer: Option<OwnedSource>,
}

pub(crate) static G_SERVER: AtomicPtr<RelayServer> = AtomicPtr::new(null_mut());

unsafe extern "C" fn on_sweep_tickets(_data: *mut c_void) -> Gboolean {
    sweep_expired_tickets_locked(&mut state());
    1
}

unsafe extern "C" fn on_stop_safety(data: *mut c_void) -> Gboolean {
    let srv = data.cast::<RelayServer>();
    // forgotten, not freed: the C dropped the pointer only (its ref leaks)
    std::mem::forget((*srv).stop_timer.take());
    quit_server_loop();
    0
}

pub(crate) unsafe fn quit_server_loop() {
    let lp = SERVER_LOOP.load(Ordering::SeqCst);
    if !lp.is_null() {
        g_main_loop_quit(lp);
    }
}

unsafe extern "C" fn on_server_stop(_data: *mut c_void) -> Gboolean {
    let srv = G_SERVER.load(Ordering::SeqCst);
    if srv.is_null() {
        quit_server_loop();
        return 0;
    }
    (*srv).stopping = true;
    (*srv).sweep_src = None;
    if !(*srv).service.is_null() {
        g_socket_service_stop((*srv).service);
        g_socket_listener_close((*srv).service);
        glib::g_object_unref(std::mem::replace(&mut (*srv).service, null_mut()));
    }
    // Copy the list before aborting since conn_abort() removes from it
    let list = (*srv).active_conns.clone();
    for c in list {
        conn::conn_abort(c, false);
    }
    if (*srv).live_conns == 0 {
        quit_server_loop();
    } else if (*srv).stop_timer.is_none() {
        let t = g_timeout_source_new(STOP_SAFETY_MS);
        g_source_set_callback(t, on_stop_safety, srv.cast(), None);
        g_source_attach(t, SERVER_CTX.load(Ordering::SeqCst));
        (*srv).stop_timer = OwnedSource::from_raw(t);
    }
    0
}

struct Ptr(*mut c_void);

// SAFETY: GMainContext and GMainLoop are thread-safe
unsafe impl Send for Ptr {}

/// The relay thread: listen, tell the port (or the error), serve until stopped
unsafe fn relay_thread_main(
    ctx: *mut c_void,
    main_loop: *mut c_void,
    started: std::sync::mpsc::Sender<Result<u16, Ptr>>,
) {
    // this thread's own refs, dropped (the loop, then the context) when it ends
    let ctx_ref: gtk4::glib::MainContext = from_glib_none(ctx.cast::<gtk4::glib::ffi::GMainContext>());
    let loop_ref: gtk4::glib::MainLoop = from_glib_none(main_loop.cast::<gtk4::glib::ffi::GMainLoop>());
    g_main_context_push_thread_default(ctx);

    let svc = g_socket_service_new();
    let lo = g_inet_address_new_loopback(SOCKET_FAMILY_IPV4);
    let addr = g_inet_socket_address_new(lo, 0);
    let mut bound: *mut c_void = null_mut();
    let mut err: *mut GError = null_mut();
    let ok = g_socket_listener_add_address(
        svc,
        addr,
        SOCKET_TYPE_STREAM,
        SOCKET_PROTOCOL_TCP,
        null_mut(),
        &mut bound,
        &mut err,
    );
    glib::g_object_unref(addr);
    glib::g_object_unref(lo);
    if ok == 0 {
        glib::g_object_unref(svc);
        let _ = started.send(Err(Ptr(err.cast())));
        g_main_context_pop_thread_default(ctx);
        drop(loop_ref);
        drop(ctx_ref);
        return;
    }
    let port = g_inet_socket_address_get_port(bound);
    glib::g_object_unref(bound);

    let mut srv = RelayServer {
        service: svc,
        active_conns: Vec::new(),
        live_conns: 0,
        stopping: false,
        sweep_src: None,
        stop_timer: None,
    };
    let srv_p: *mut RelayServer = &mut srv;
    G_SERVER.store(srv_p, Ordering::SeqCst);

    g_signal_connect_data(svc, c"incoming".as_ptr(), conn::on_incoming, srv_p.cast(), null_mut(), 0);
    g_socket_service_start(svc);

    let sweep = g_timeout_source_new_seconds(TICKET_SWEEP_SEC);
    g_source_set_callback(sweep, on_sweep_tickets, null_mut(), None);
    g_source_attach(sweep, ctx);
    (*srv_p).sweep_src = OwnedSource::from_raw(sweep);

    trace(&format!("relay: listening on 127.0.0.1:{port}"));
    let _ = started.send(Ok(port));

    loop_ref.run();

    (*srv_p).stop_timer = None;
    (*srv_p).sweep_src = None;
    if !(*srv_p).service.is_null() {
        glib::g_object_unref(std::mem::replace(&mut (*srv_p).service, null_mut()));
    }
    G_SERVER.store(null_mut(), Ordering::SeqCst);
    drop(srv);

    trace("relay: stopped");

    g_main_context_pop_thread_default(ctx);
    drop(loop_ref);
    drop(ctx_ref);
}

/// # Safety
/// `error` NULL or a location.
#[no_mangle]
pub unsafe extern "C" fn ssh_relay_serve(error: *mut *mut GError) -> Gboolean {
    let mut st = state();
    if st.running {
        return 1;
    }
    let ctx = g_main_context_new();
    let main_loop = g_main_loop_new(ctx, 0);
    SERVER_CTX.store(ctx, Ordering::SeqCst);
    SERVER_LOOP.store(main_loop, Ordering::SeqCst);
    let (tx, rx) = std::sync::mpsc::channel();
    let (c, l) = (Ptr(ctx), Ptr(main_loop));
    let th = std::thread::Builder::new()
        .name("ssh-relay".into())
        .spawn(move || {
            let (c, l) = (c, l);
            // SAFETY: the context and loop are kept by the statics until stopped
            unsafe { relay_thread_main(c.0, l.0, tx) }
        })
        .expect("ssh_relay: cannot create the relay thread");
    match rx.recv() {
        Ok(Ok(port)) => {
            st.thread = Some(th);
            st.port = port;
            st.running = true;
            1
        }
        result => {
            let _ = th.join();
            g_main_loop_unref(SERVER_LOOP.swap(null_mut(), Ordering::SeqCst));
            g_main_context_unref(SERVER_CTX.swap(null_mut(), Ordering::SeqCst));
            drop(st);
            if let Ok(Err(e)) = result {
                g_propagate_error(error, e.0.cast());
            }
            0
        }
    }
}

#[no_mangle]
pub extern "C" fn ssh_relay_stop() {
    let (th, ctx, old) = {
        let mut st = state();
        let th = st.thread.take();
        st.running = false;
        st.port = 0;
        let old = st.tickets.as_mut().map(std::mem::take); // dropped outside the lock: files, link refs
        (th, SERVER_CTX.load(Ordering::SeqCst), old)
    };
    drop(old);
    if let Some(th) = th {
        if !ctx.is_null() {
            // SAFETY: the relay thread's context
            unsafe { g_main_context_invoke(ctx, on_server_stop, null_mut()) };
            let _ = th.join();
        }
    }
    let mut st = state();
    // SAFETY: the loop and context the statics owned
    unsafe {
        let lp = SERVER_LOOP.swap(null_mut(), Ordering::SeqCst);
        if !lp.is_null() {
            g_main_loop_unref(lp);
        }
        let cx = SERVER_CTX.swap(null_mut(), Ordering::SeqCst);
        if !cx.is_null() {
            g_main_context_unref(cx);
        }
    }
    st.tickets = None;
}

#[path = "ssh_relay_conn.rs"]
mod conn;

#[cfg(test)]
mod tests {
    use super::same_secret;

    #[test]
    fn secrets() {
        assert!(same_secret(b"abc", b"abc"));
        assert!(!same_secret(b"abc", b"abd"));
        assert!(!same_secret(b"abc", b"abcd"));
        assert!(same_secret(b"", b""));
    }
}
