//! In-process libssh test server (tests/ssh_test_server.h before) for the
//! suites of ssh_link, ssh_channel and ssh_relay. Listens on 127.0.0.1:0,
//! handles multiple sequential connections and multiple concurrent channels
//! per connection without blocking, supports password, public-key and
//! keyboard-interactive authentication, fixed exec commands, PTY shell +
//! resize, and (when started with sftp) the sftp subsystem bridged to
//! support/sftp_test_server.rs.

use super::sftp_test_server::{server_main, Server};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

pub const FLOOD_TOTAL: u32 = 2 * 1024 * 1024;

// libssh/libssh.h, libssh/server.h (libssh 0.11)
const SSH_OK: c_int = 0;
const SSH_ERROR: c_int = -1;
const SSH_AUTH_SUCCESS: c_int = 0;
const SSH_AUTH_DENIED: c_int = 1;
const SSH_AUTH_METHOD_PASSWORD: c_int = 2;
const SSH_AUTH_METHOD_PUBLICKEY: c_int = 4;
const SSH_AUTH_METHOD_INTERACTIVE: c_int = 16;
const SSH_REQUEST_AUTH: c_int = 1;
const SSH_REQUEST_GLOBAL: c_int = 5;
const SSH_PUBLICKEY_STATE_NONE: c_char = 0;
const SSH_PUBLICKEY_STATE_VALID: c_char = 1;
const SSH_KEY_CMP_PUBLIC: c_int = 0;
const SSH_BIND_OPTIONS_IMPORT_KEY: c_int = 10;
pub const SSH_KEYTYPE_ED25519: c_int = 5;
const SSH_INVALID_SOCKET: c_int = -1;

type Session = *mut c_void;
type Channel = *mut c_void;
type Message = *mut c_void;
pub type Key = *mut c_void;

/// struct ssh_callbacks_struct (libssh/callbacks.h)
#[repr(C)]
struct Callbacks {
    size: usize,
    userdata: *mut c_void,
    auth_function: *const c_void,
    log_function: *const c_void,
    connect_status_function: *const c_void,
    global_request_function: Option<unsafe extern "C" fn(Session, Message, *mut c_void)>,
    channel_open_request_x11_function: *const c_void,
    channel_open_request_auth_agent_function: *const c_void,
    channel_open_request_forwarded_tcpip_function: *const c_void,
}

/// struct ssh_server_callbacks_struct (libssh/callbacks.h)
#[repr(C)]
struct ServerCallbacks {
    size: usize,
    userdata: *mut c_void,
    auth_password_function: Option<unsafe extern "C" fn(Session, *const c_char, *const c_char, *mut c_void) -> c_int>,
    auth_none_function: *const c_void,
    auth_gssapi_mic_function: *const c_void,
    auth_pubkey_function: Option<unsafe extern "C" fn(Session, *const c_char, Key, c_char, *mut c_void) -> c_int>,
    service_request_function: *const c_void,
    channel_open_request_session_function: Option<unsafe extern "C" fn(Session, *mut c_void) -> Channel>,
    gssapi_select_oid_function: *const c_void,
    gssapi_accept_sec_ctx_function: *const c_void,
    gssapi_verify_mic_function: *const c_void,
}

/// struct ssh_channel_callbacks_struct (libssh/callbacks.h)
#[repr(C)]
struct ChannelCallbacks {
    size: usize,
    userdata: *mut c_void,
    channel_data_function:
        Option<unsafe extern "C" fn(Session, Channel, *mut c_void, u32, c_int, *mut c_void) -> c_int>,
    channel_eof_function: Option<unsafe extern "C" fn(Session, Channel, *mut c_void)>,
    channel_close_function: Option<unsafe extern "C" fn(Session, Channel, *mut c_void)>,
    channel_signal_function: *const c_void,
    channel_exit_status_function: *const c_void,
    channel_exit_signal_function: *const c_void,
    channel_pty_request_function:
        Option<unsafe extern "C" fn(Session, Channel, *const c_char, c_int, c_int, c_int, c_int, *mut c_void) -> c_int>,
    channel_shell_request_function: Option<unsafe extern "C" fn(Session, Channel, *mut c_void) -> c_int>,
    channel_auth_agent_req_function: *const c_void,
    channel_x11_req_function: *const c_void,
    channel_pty_window_change_function:
        Option<unsafe extern "C" fn(Session, Channel, c_int, c_int, c_int, c_int, *mut c_void) -> c_int>,
    channel_exec_request_function: Option<unsafe extern "C" fn(Session, Channel, *const c_char, *mut c_void) -> c_int>,
    channel_env_request_function: *const c_void,
    channel_subsystem_request_function:
        Option<unsafe extern "C" fn(Session, Channel, *const c_char, *mut c_void) -> c_int>,
    channel_write_wontblock_function: *const c_void,
    channel_open_response_function: *const c_void,
    channel_request_response_function: *const c_void,
}

extern "C" {
    fn ssh_init() -> c_int;
    fn ssh_threads_get_default() -> *mut c_void;
    fn ssh_threads_set_callbacks(cb: *mut c_void) -> c_int;
    fn ssh_new() -> Session;
    fn ssh_free(s: Session);
    fn ssh_disconnect(s: Session);
    fn ssh_bind_new() -> *mut c_void;
    fn ssh_bind_free(b: *mut c_void);
    fn ssh_bind_options_set(b: *mut c_void, kind: c_int, value: *const c_void) -> c_int;
    fn ssh_bind_accept_fd(b: *mut c_void, s: Session, fd: c_int) -> c_int;
    fn ssh_set_callbacks(s: Session, cb: *mut Callbacks) -> c_int;
    fn ssh_set_server_callbacks(s: Session, cb: *mut ServerCallbacks) -> c_int;
    fn ssh_set_channel_callbacks(ch: Channel, cb: *mut ChannelCallbacks) -> c_int;
    fn ssh_remove_channel_callbacks(ch: Channel, cb: *mut ChannelCallbacks) -> c_int;
    fn ssh_set_message_callback(
        s: Session,
        f: unsafe extern "C" fn(Session, Message, *mut c_void) -> c_int,
        data: *mut c_void,
    );
    fn ssh_set_auth_methods(s: Session, methods: c_int);
    fn ssh_handle_key_exchange(s: Session) -> c_int;
    fn ssh_set_blocking(s: Session, blocking: c_int);
    fn ssh_event_new() -> *mut c_void;
    fn ssh_event_free(e: *mut c_void);
    fn ssh_event_add_session(e: *mut c_void, s: Session) -> c_int;
    fn ssh_event_remove_session(e: *mut c_void, s: Session) -> c_int;
    fn ssh_event_dopoll(e: *mut c_void, timeout: c_int) -> c_int;
    fn ssh_is_connected(s: Session) -> c_int;
    fn ssh_get_fd(s: Session) -> c_int;
    fn ssh_channel_new(s: Session) -> Channel;
    fn ssh_channel_free(ch: Channel);
    fn ssh_channel_is_closed(ch: Channel) -> c_int;
    fn ssh_channel_window_size(ch: Channel) -> u32;
    fn ssh_channel_write(ch: Channel, data: *const c_void, len: u32) -> c_int;
    fn ssh_channel_write_stderr(ch: Channel, data: *const c_void, len: u32) -> c_int;
    fn ssh_channel_send_eof(ch: Channel) -> c_int;
    fn ssh_channel_request_send_exit_status(ch: Channel, status: c_int) -> c_int;
    fn ssh_channel_close(ch: Channel) -> c_int;
    fn ssh_message_type(m: Message) -> c_int;
    fn ssh_message_subtype(m: Message) -> c_int;
    fn ssh_message_reply_default(m: Message) -> c_int;
    fn ssh_message_auth_kbdint_is_response(m: Message) -> c_int;
    fn ssh_message_auth_interactive_request(
        m: Message,
        name: *const c_char,
        instruction: *const c_char,
        num_prompts: u32,
        prompts: *const *const c_char,
        echo: *const c_char,
    ) -> c_int;
    fn ssh_message_auth_reply_success(m: Message, partial: c_int) -> c_int;
    fn ssh_userauth_kbdint_getnanswers(s: Session) -> c_int;
    fn ssh_userauth_kbdint_getanswer(s: Session, i: u32) -> *const c_char;
    fn ssh_key_cmp(k1: Key, k2: Key, what: c_int) -> c_int;
    fn ssh_key_dup(k: Key) -> Key;
    fn ssh_key_free(k: Key);
    fn ssh_pki_generate(kind: c_int, parameter: c_int, pkey: *mut Key) -> c_int;
}

/// What the tests and the server thread share (under the mutex)
pub struct State {
    host_key: Key,
    pub expected_user: Option<CString>,
    pub expected_password: Option<CString>,
    allowed_pubkey: Key,
    require_kbdint: bool,
    kbdint_a1: Option<CString>,
    kbdint_a2: Option<CString>,
    pub drop_keepalive: bool,
    drop_active_conn: bool,
    stop: bool,
    pub auth_success_count: u32,
    pub keepalive_count: u32,
}

// SAFETY: the keys are only used under the mutex (libssh keys may move
// between threads)
unsafe impl Send for State {}

pub struct SshTestServer {
    listen_fd: c_int,
    wake_pipe: [c_int; 2],
    pub port: c_int,
    with_sftp: bool,
    pub mu: Mutex<State>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

pub fn flood_byte(idx: u32) -> u8 {
    (idx.wrapping_mul(13).wrapping_add(idx / 257) & 0xff) as u8
}

fn srv_wake(srv: &SshTestServer) {
    let b: u8 = 1;
    // SAFETY: the server's own pipe
    unsafe { libc::write(srv.wake_pipe[1], (&b as *const u8).cast(), 1) };
}

#[derive(PartialEq, Clone, Copy)]
enum Kind {
    None,
    Echo,
    Flood,
    Hang,
    Shell,
    Sftp,
}

struct SrvChan {
    srv: *const SshTestServer,
    ch: Channel,
    cb: ChannelCallbacks,
    kind: Kind,
    closing: bool,
    eof_in: bool,
    shell_exit: bool,
    /// What waits for the window. Apart from the channel: a write may call
    /// on_srv_ch_data(), which adds to it, while the writer holds a &mut
    /// SrvChan (bytes were lost); never borrowed across a libssh call
    out_q: Rc<RefCell<Vec<u8>>>,
    flood_sent: u32,
    pty_cols: c_int,
    pty_rows: c_int,
    sftp_fd: c_int,
    sftp_thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for SrvChan {
    fn drop(&mut self) {
        // SAFETY: the channel's own descriptor, thread and libssh channel
        unsafe {
            if self.sftp_fd >= 0 {
                libc::close(self.sftp_fd);
                self.sftp_fd = -1;
            }
            if let Some(t) = self.sftp_thread.take() {
                let _ = t.join();
            }
            if !self.ch.is_null() {
                ssh_remove_channel_callbacks(self.ch, &mut self.cb);
                ssh_channel_free(self.ch);
            }
        }
    }
}

unsafe fn chan<'a>(ud: *mut c_void) -> &'a mut SrvChan {
    unsafe { &mut *(ud as *mut SrvChan) }
}

unsafe extern "C" fn on_srv_ch_data(
    _s: Session,
    _ch: Channel,
    data: *mut c_void,
    len: u32,
    _is_stderr: c_int,
    ud: *mut c_void,
) -> c_int {
    unsafe {
        let c = chan(ud);
        let bytes = std::slice::from_raw_parts(data as *const u8, len as usize);
        if c.kind == Kind::Echo {
            c.out_q.borrow_mut().extend_from_slice(bytes);
            return len as c_int;
        }
        if c.kind == Kind::Shell {
            for &b in bytes {
                if b == 0x04 {
                    c.shell_exit = true;
                } else {
                    c.out_q.borrow_mut().push(b);
                }
            }
            return len as c_int;
        }
        if c.kind == Kind::Sftp && c.sftp_fd >= 0 {
            let mut p = 0usize;
            while p < bytes.len() {
                let w = libc::write(c.sftp_fd, bytes[p..].as_ptr().cast(), bytes.len() - p);
                if w < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                if w <= 0 {
                    break;
                }
                p += w as usize;
            }
            return p as c_int;
        }
        len as c_int
    }
}

unsafe extern "C" fn on_srv_ch_eof(_s: Session, _ch: Channel, ud: *mut c_void) {
    unsafe {
        let c = chan(ud);
        c.eof_in = true;
        if c.kind == Kind::Sftp && c.sftp_fd >= 0 {
            libc::shutdown(c.sftp_fd, libc::SHUT_WR);
        }
    }
}

unsafe extern "C" fn on_srv_ch_close(_s: Session, _ch: Channel, ud: *mut c_void) {
    unsafe { chan(ud).closing = true };
}

unsafe extern "C" fn on_srv_pty_req(
    _s: Session,
    _ch: Channel,
    _term: *const c_char,
    w: c_int,
    h: c_int,
    _pw: c_int,
    _ph: c_int,
    ud: *mut c_void,
) -> c_int {
    unsafe {
        let c = chan(ud);
        c.pty_cols = w;
        c.pty_rows = h;
    }
    0
}

unsafe extern "C" fn on_srv_pty_resize(
    _s: Session,
    _ch: Channel,
    w: c_int,
    h: c_int,
    _pw: c_int,
    _ph: c_int,
    ud: *mut c_void,
) -> c_int {
    unsafe {
        let c = chan(ud);
        c.pty_cols = w;
        c.pty_rows = h;
        c.out_q.borrow_mut().extend_from_slice(format!("resize:{w}x{h}\n").as_bytes());
    }
    0
}

unsafe extern "C" fn on_srv_shell_req(_s: Session, _ch: Channel, ud: *mut c_void) -> c_int {
    unsafe {
        let c = chan(ud);
        c.kind = Kind::Shell;
        let line = format!("pty:{}x{}\n", c.pty_cols, c.pty_rows);
        c.out_q.borrow_mut().extend_from_slice(line.as_bytes());
    }
    0
}

unsafe fn write(ch: Channel, data: &[u8]) {
    unsafe { ssh_channel_write(ch, data.as_ptr().cast(), data.len() as u32) };
}

/// EOF, exit status, close
unsafe fn finish(c: &mut SrvChan, ch: Channel, status: c_int) {
    unsafe {
        ssh_channel_send_eof(ch);
        ssh_channel_request_send_exit_status(ch, status);
        ssh_channel_close(ch);
    }
    c.closing = true;
}

unsafe extern "C" fn on_srv_exec_req(_s: Session, ch: Channel, cmd: *const c_char, ud: *mut c_void) -> c_int {
    unsafe {
        let c = chan(ud);
        let cmd = CStr::from_ptr(cmd).to_bytes();
        match cmd {
            b"hello" => {
                write(ch, b"hello stdout\n");
                ssh_channel_write_stderr(ch, c"hello stderr\n".as_ptr().cast(), 13);
                finish(c, ch, 0);
                return 0;
            }
            b"exit42" => {
                write(ch, b"bye");
                finish(c, ch, 42);
                return 0;
            }
            b"echo" => {
                c.kind = Kind::Echo;
                return 0;
            }
            b"flood" => {
                c.kind = Kind::Flood;
                return 0;
            }
            b"hang" => {
                c.kind = Kind::Hang;
                return 0;
            }
            _ => {}
        }
        if let Some(rest) = cmd.strip_prefix(b"echo-cmd:") {
            write(ch, rest);
            finish(c, ch, 0);
            return 0;
        }
        if let Some(rest) = cmd.strip_prefix(b"pty-cmd:") {
            let mut out = format!("pty-exec:{}x{}:", c.pty_cols, c.pty_rows).into_bytes();
            out.extend_from_slice(rest);
            out.push(b'\n');
            write(ch, &out);
            finish(c, ch, 0);
            return 0;
        }
        1
    }
}

unsafe extern "C" fn on_srv_subsys_req(_s: Session, _ch: Channel, subsys: *const c_char, ud: *mut c_void) -> c_int {
    unsafe {
        let c = chan(ud);
        if !(*c.srv).with_sftp {
            return 1;
        }
        if CStr::from_ptr(subsys).to_bytes() == b"sftp" {
            let mut fds = [0 as c_int; 2];
            if libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, fds.as_mut_ptr()) != 0 {
                return 1;
            }
            let fl = libc::fcntl(fds[0], libc::F_GETFL, 0);
            if fl >= 0 {
                libc::fcntl(fds[0], libc::F_SETFL, fl | libc::O_NONBLOCK);
            }
            c.kind = Kind::Sftp;
            c.sftp_fd = fds[0];
            let server = Server { fd: fds[1], out_fd: fds[1], posix_rename: true, ..Server::default() };
            c.sftp_thread =
                Some(std::thread::Builder::new().name("test-sftp".into()).spawn(move || server_main(server)).unwrap());
            return 0;
        }
        1
    }
}

/// Send what is queued as the window allows
unsafe fn send_queue(c: &mut SrvChan) {
    unsafe {
        let (ch, queue) = (c.ch, c.out_q.clone());
        let win = ssh_channel_window_size(ch);
        let chunk: Vec<u8> = queue.borrow().iter().copied().take(win.min(32768) as usize).collect();
        if !chunk.is_empty() {
            let w = ssh_channel_write(ch, chunk.as_ptr().cast(), chunk.len() as u32);
            if w > 0 {
                queue.borrow_mut().drain(..w as usize);
            }
        }
    }
}

unsafe fn pump_srv_chan(c: &mut SrvChan) {
    unsafe {
        if c.closing || c.ch.is_null() || ssh_channel_is_closed(c.ch) != 0 {
            return;
        }
        let ch = c.ch;
        if c.kind == Kind::Echo || c.kind == Kind::Shell {
            send_queue(c);
            if ((c.kind == Kind::Echo && c.eof_in) || (c.kind == Kind::Shell && c.shell_exit))
                && c.out_q.borrow().is_empty()
            {
                finish(c, ch, 0);
            }
        } else if c.kind == Kind::Flood {
            let mut chunk = [0u8; 16384];
            while c.flood_sent < FLOOD_TOTAL {
                let win = ssh_channel_window_size(ch);
                if win == 0 {
                    break;
                }
                let n = (FLOOD_TOTAL - c.flood_sent).min(win.min(chunk.len() as u32));
                for i in 0..n {
                    chunk[i as usize] = flood_byte(c.flood_sent + i);
                }
                let w = ssh_channel_write(ch, chunk.as_ptr().cast(), n);
                if w <= 0 {
                    break;
                }
                c.flood_sent += w as u32;
            }
            if c.flood_sent >= FLOOD_TOTAL {
                finish(c, ch, 0);
            }
        } else if c.kind == Kind::Sftp && c.sftp_fd >= 0 {
            if c.out_q.borrow().len() < 65536 {
                let mut buf = [0u8; 32768];
                let r = libc::read(c.sftp_fd, buf.as_mut_ptr().cast(), buf.len());
                if r > 0 {
                    c.out_q.borrow_mut().extend_from_slice(&buf[..r as usize]);
                } else if r == 0 {
                    libc::close(c.sftp_fd);
                    c.sftp_fd = -1;
                }
            }
            send_queue(c);
            if c.sftp_fd < 0 && c.out_q.borrow().is_empty() {
                finish(c, ch, 0);
            }
        }
    }
}

struct SrvConn {
    srv: *const SshTestServer,
    chans: Vec<Box<SrvChan>>,
    authed: bool,
}

unsafe fn conn<'a>(ud: *mut c_void) -> &'a mut SrvConn {
    unsafe { &mut *(ud as *mut SrvConn) }
}

fn eq(a: *const c_char, b: &Option<CString>) -> bool {
    // g_strcmp0()
    // SAFETY: a is NULL or a C string
    match (a.is_null(), b) {
        (true, None) => true,
        (false, Some(b)) => (unsafe { CStr::from_ptr(a) }) == b.as_c_str(),
        _ => false,
    }
}

unsafe extern "C" fn on_srv_auth_password(
    _s: Session,
    user: *const c_char,
    password: *const c_char,
    ud: *mut c_void,
) -> c_int {
    unsafe {
        let conn = conn(ud);
        let srv = &*conn.srv;
        let ok = {
            let mut st = srv.mu.lock().unwrap();
            let ok = !st.require_kbdint
                && st.expected_password.is_some()
                && eq(user, &st.expected_user)
                && eq(password, &st.expected_password);
            if ok {
                st.auth_success_count += 1;
            }
            ok
        };
        if ok {
            conn.authed = true;
        }
        if ok {
            SSH_AUTH_SUCCESS
        } else {
            SSH_AUTH_DENIED
        }
    }
}

unsafe extern "C" fn on_srv_auth_pubkey(
    _s: Session,
    user: *const c_char,
    pubkey: Key,
    sig_state: c_char,
    ud: *mut c_void,
) -> c_int {
    unsafe {
        let conn = conn(ud);
        let srv = &*conn.srv;
        let matched = {
            let mut st = srv.mu.lock().unwrap();
            let m = !st.allowed_pubkey.is_null()
                && eq(user, &st.expected_user)
                && ssh_key_cmp(pubkey, st.allowed_pubkey, SSH_KEY_CMP_PUBLIC) == 0;
            if m && sig_state == SSH_PUBLICKEY_STATE_VALID {
                st.auth_success_count += 1;
            }
            m
        };
        if !matched {
            return SSH_AUTH_DENIED;
        }
        if sig_state == SSH_PUBLICKEY_STATE_NONE {
            return SSH_AUTH_SUCCESS;
        }
        if sig_state == SSH_PUBLICKEY_STATE_VALID {
            conn.authed = true;
            return SSH_AUTH_SUCCESS;
        }
        SSH_AUTH_DENIED
    }
}

unsafe extern "C" fn on_srv_open_session(s: Session, ud: *mut c_void) -> Channel {
    unsafe {
        let conn = conn(ud);
        if !conn.authed {
            return null_mut();
        }
        let mut c = Box::new(SrvChan {
            srv: conn.srv,
            ch: ssh_channel_new(s),
            cb: std::mem::zeroed(),
            kind: Kind::None,
            closing: false,
            eof_in: false,
            shell_exit: false,
            out_q: Rc::default(),
            flood_sent: 0,
            pty_cols: 0,
            pty_rows: 0,
            sftp_fd: -1,
            sftp_thread: None,
        });
        let me: *mut SrvChan = &mut *c;
        c.cb.userdata = me.cast();
        c.cb.channel_data_function = Some(on_srv_ch_data);
        c.cb.channel_eof_function = Some(on_srv_ch_eof);
        c.cb.channel_close_function = Some(on_srv_ch_close);
        c.cb.channel_exec_request_function = Some(on_srv_exec_req);
        c.cb.channel_subsystem_request_function = Some(on_srv_subsys_req);
        c.cb.channel_pty_request_function = Some(on_srv_pty_req);
        c.cb.channel_pty_window_change_function = Some(on_srv_pty_resize);
        c.cb.channel_shell_request_function = Some(on_srv_shell_req);
        c.cb.size = size_of::<ChannelCallbacks>(); // ssh_callbacks_init()
        ssh_set_channel_callbacks(c.ch, &mut c.cb);
        let ch = c.ch;
        conn.chans.push(c);
        ch
    }
}

unsafe extern "C" fn on_srv_global_req(_s: Session, msg: Message, ud: *mut c_void) {
    unsafe {
        let srv = &*conn(ud).srv;
        let drop = {
            let mut st = srv.mu.lock().unwrap();
            st.keepalive_count += 1;
            st.drop_keepalive
        };
        if !drop {
            ssh_message_reply_default(msg);
        }
    }
}

unsafe extern "C" fn on_srv_message(s: Session, msg: Message, ud: *mut c_void) -> c_int {
    unsafe {
        let conn = conn(ud);
        let srv = &*conn.srv;
        let kind = ssh_message_type(msg);
        let sub = ssh_message_subtype(msg);

        if kind == SSH_REQUEST_AUTH && sub == SSH_AUTH_METHOD_INTERACTIVE {
            let (want, a1, a2) = {
                let st = srv.mu.lock().unwrap();
                (st.require_kbdint, st.kbdint_a1.clone(), st.kbdint_a2.clone())
            };
            if !want {
                return 1;
            }
            if ssh_message_auth_kbdint_is_response(msg) == 0 {
                let prompts = [c"Code 1:".as_ptr(), c"Code 2:".as_ptr()];
                let echo: [c_char; 2] = [0, 0];
                ssh_message_auth_interactive_request(
                    msg,
                    c"2FA".as_ptr(),
                    c"Enter both codes".as_ptr(),
                    2,
                    prompts.as_ptr(),
                    echo.as_ptr(),
                );
            } else {
                let n = ssh_userauth_kbdint_getnanswers(s);
                let r1 = if n >= 1 { ssh_userauth_kbdint_getanswer(s, 0) } else { null() };
                let r2 = if n >= 2 { ssh_userauth_kbdint_getanswer(s, 1) } else { null() };
                if n == 2 && eq(r1, &a1) && eq(r2, &a2) {
                    srv.mu.lock().unwrap().auth_success_count += 1;
                    conn.authed = true;
                    ssh_message_auth_reply_success(msg, 0);
                } else {
                    ssh_message_reply_default(msg);
                }
            }
            return 0;
        }

        if kind == SSH_REQUEST_GLOBAL {
            let drop = {
                let mut st = srv.mu.lock().unwrap();
                st.keepalive_count += 1;
                st.drop_keepalive
            };
            if !drop {
                ssh_message_reply_default(msg);
            }
            return 0;
        }

        1 // let libssh handle via server/channel callbacks or default
    }
}

unsafe fn serve_connection(srv: &SshTestServer, client_fd: c_int) {
    unsafe {
        let b = ssh_bind_new();
        let (hk, methods) = {
            let mut st = srv.mu.lock().unwrap();
            let hk = ssh_key_dup(st.host_key);
            let mut methods = 0;
            if !st.allowed_pubkey.is_null() {
                methods |= SSH_AUTH_METHOD_PUBLICKEY;
            }
            if st.require_kbdint {
                methods |= SSH_AUTH_METHOD_INTERACTIVE;
            } else if st.expected_password.is_some() {
                methods |= SSH_AUTH_METHOD_PASSWORD;
            }
            st.drop_active_conn = false;
            (hk, methods)
        };

        ssh_bind_options_set(b, SSH_BIND_OPTIONS_IMPORT_KEY, hk);

        let s = ssh_new();
        if ssh_bind_accept_fd(b, s, client_fd) != SSH_OK {
            libc::close(client_fd);
            ssh_free(s);
            ssh_bind_free(b);
            return;
        }

        let mut conn = Box::new(SrvConn { srv, chans: Vec::new(), authed: false });
        let ud: *mut SrvConn = &mut *conn;
        let mut ccb: Callbacks = std::mem::zeroed();
        ccb.userdata = ud.cast();
        ccb.global_request_function = Some(on_srv_global_req);
        ccb.size = size_of::<Callbacks>();
        ssh_set_callbacks(s, &mut ccb);

        let mut scb: ServerCallbacks = std::mem::zeroed();
        scb.userdata = ud.cast();
        scb.auth_password_function = Some(on_srv_auth_password);
        scb.auth_pubkey_function = Some(on_srv_auth_pubkey);
        scb.channel_open_request_session_function = Some(on_srv_open_session);
        scb.size = size_of::<ServerCallbacks>();
        ssh_set_server_callbacks(s, &mut scb);
        ssh_set_message_callback(s, on_srv_message, ud.cast());
        ssh_set_auth_methods(s, methods);

        if ssh_handle_key_exchange(s) != SSH_OK {
            (*ud).chans.clear();
            ssh_disconnect(s);
            ssh_free(s);
            ssh_bind_free(b);
            return;
        }

        ssh_set_blocking(s, 0);
        let ev = ssh_event_new();
        ssh_event_add_session(ev, s);

        loop {
            let (stop, drop) = {
                let st = srv.mu.lock().unwrap();
                (st.stop, st.drop_active_conn)
            };
            if stop || drop {
                if drop {
                    // Abruptly close TCP socket without SSH disconnect packet
                    let fd = ssh_get_fd(s);
                    if fd != SSH_INVALID_SOCKET {
                        libc::shutdown(fd, libc::SHUT_RDWR);
                    }
                }
                break;
            }
            let rc = ssh_event_dopoll(ev, 10);
            if rc == SSH_ERROR || ssh_is_connected(s) == 0 {
                break;
            }
            let n = (*std::ptr::addr_of!((*ud).chans)).len();
            for i in 0..n {
                let chans = &mut *std::ptr::addr_of_mut!((*ud).chans);
                let c: *mut SrvChan = &mut *chans[i];
                pump_srv_chan(&mut *c);
            }
        }

        ssh_event_remove_session(ev, s);
        ssh_event_free(ev);
        (*ud).chans.clear();
        ssh_disconnect(s);
        ssh_free(s);
        ssh_bind_free(b);
        drop(conn);
    }
}

fn ssh_test_server_main(srv: Arc<SshTestServer>) {
    loop {
        if srv.mu.lock().unwrap().stop {
            break;
        }
        let mut pfds = [
            libc::pollfd { fd: srv.listen_fd, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: srv.wake_pipe[0], events: libc::POLLIN, revents: 0 },
        ];
        // SAFETY: two pollfds
        let pr = unsafe { libc::poll(pfds.as_mut_ptr(), 2, 50) };
        if pr <= 0 {
            continue;
        }
        if pfds[1].revents & libc::POLLIN != 0 {
            let mut drain = [0u8; 64];
            // SAFETY: the server's own pipe
            unsafe { libc::read(srv.wake_pipe[0], drain.as_mut_ptr().cast(), drain.len()) };
            continue;
        }
        if pfds[0].revents & libc::POLLIN != 0 {
            // SAFETY: the listening socket
            let cfd = unsafe { libc::accept(srv.listen_fd, null_mut(), null_mut()) };
            if cfd >= 0 {
                // SAFETY: a new connection, served here until it ends
                unsafe { serve_connection(&srv, cfd) };
            }
        }
    }
}

/// A started server (the shared state stays alive while the thread runs)
pub type Srv = Arc<SshTestServer>;

/// Start a server for user / password (None: no password authentication)
pub fn ssh_test_server_start(user: &str, password: Option<&str>) -> Srv {
    start(user, password, false)
}

/// Same, the sftp subsystem served (SSH_TEST_SERVER_WITH_SFTP before)
pub fn ssh_test_server_start_with_sftp(user: &str, password: Option<&str>) -> Srv {
    start(user, password, true)
}

fn start(user: &str, password: Option<&str>, with_sftp: bool) -> Srv {
    // SAFETY: libssh set up once per process (repeated calls are harmless)
    unsafe {
        ssh_threads_set_callbacks(ssh_threads_get_default());
        ssh_init();
    }
    // SAFETY: plain socket calls on a new socket and a zeroed address
    let (fd, port) = unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
        assert!(fd >= 0);
        let yes: c_int = 1;
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_REUSEADDR,
            (&yes as *const c_int).cast(),
            size_of::<c_int>() as u32,
        );
        let mut addr: libc::sockaddr_in = std::mem::zeroed();
        addr.sin_family = libc::AF_INET as libc::sa_family_t;
        addr.sin_addr.s_addr = u32::to_be(libc::INADDR_LOOPBACK);
        addr.sin_port = 0;
        let len = size_of::<libc::sockaddr_in>() as libc::socklen_t;
        assert_eq!(libc::bind(fd, (&addr as *const libc::sockaddr_in).cast(), len), 0);
        assert_eq!(libc::listen(fd, 8), 0);
        let mut alen = len;
        assert_eq!(libc::getsockname(fd, (&mut addr as *mut libc::sockaddr_in).cast(), &mut alen), 0);
        (fd, u16::from_be(addr.sin_port) as c_int)
    };
    let mut wake = [0 as c_int; 2];
    // SAFETY: two descriptors
    assert_eq!(unsafe { libc::pipe(wake.as_mut_ptr()) }, 0);
    let mut host_key: Key = null_mut();
    // SAFETY: a key out
    assert_eq!(unsafe { ssh_pki_generate(SSH_KEYTYPE_ED25519, 0, &mut host_key) }, SSH_OK);
    let srv = Arc::new(SshTestServer {
        listen_fd: fd,
        wake_pipe: wake,
        port,
        with_sftp,
        mu: Mutex::new(State {
            host_key,
            expected_user: Some(CString::new(user).unwrap()),
            expected_password: password.map(|p| CString::new(p).unwrap()),
            allowed_pubkey: null_mut(),
            require_kbdint: false,
            kbdint_a1: None,
            kbdint_a2: None,
            drop_keepalive: false,
            drop_active_conn: false,
            stop: false,
            auth_success_count: 0,
            keepalive_count: 0,
        }),
        thread: Mutex::new(None),
    });
    let s2 = srv.clone();
    let t = std::thread::Builder::new().name("ssh-test-server".into()).spawn(move || ssh_test_server_main(s2)).unwrap();
    *srv.thread.lock().unwrap() = Some(t);
    srv
}

pub fn ssh_test_server_rotate_host_key(srv: &SshTestServer) {
    let mut nk: Key = null_mut();
    // SAFETY: a key out
    assert_eq!(unsafe { ssh_pki_generate(SSH_KEYTYPE_ED25519, 0, &mut nk) }, SSH_OK);
    let mut st = srv.mu.lock().unwrap();
    if !st.host_key.is_null() {
        // SAFETY: the old key, no longer used
        unsafe { ssh_key_free(st.host_key) };
    }
    st.host_key = nk;
}

/// # Safety
/// pubkey is NULL or a libssh key (copied)
pub unsafe fn ssh_test_server_set_pubkey(srv: &SshTestServer, pubkey: Key) {
    let mut st = srv.mu.lock().unwrap();
    unsafe {
        if !st.allowed_pubkey.is_null() {
            ssh_key_free(st.allowed_pubkey);
        }
        st.allowed_pubkey = if pubkey.is_null() { null_mut() } else { ssh_key_dup(pubkey) };
    }
}

pub fn ssh_test_server_set_kbdint(srv: &SshTestServer, a1: Option<&str>, a2: Option<&str>) {
    let mut st = srv.mu.lock().unwrap();
    st.require_kbdint = a1.is_some();
    st.kbdint_a1 = a1.map(|a| CString::new(a).unwrap());
    st.kbdint_a2 = a2.map(|a| CString::new(a).unwrap());
}

pub fn ssh_test_server_drop_connection(srv: &SshTestServer) {
    srv.mu.lock().unwrap().drop_active_conn = true;
    srv_wake(srv);
}

pub fn ssh_test_server_set_drop_keepalive(srv: &SshTestServer, drop: bool) {
    srv.mu.lock().unwrap().drop_keepalive = drop;
}

pub fn ssh_test_server_stop(srv: Srv) {
    srv.mu.lock().unwrap().stop = true;
    srv_wake(&srv);
    if let Some(t) = srv.thread.lock().unwrap().take() {
        t.join().unwrap();
    }
    // SAFETY: the server's own descriptors and keys, the thread ended
    unsafe {
        libc::close(srv.listen_fd);
        libc::close(srv.wake_pipe[0]);
        libc::close(srv.wake_pipe[1]);
        let mut st = srv.mu.lock().unwrap();
        if !st.host_key.is_null() {
            ssh_key_free(st.host_key);
            st.host_key = null_mut();
        }
        if !st.allowed_pubkey.is_null() {
            ssh_key_free(st.allowed_pubkey);
            st.allowed_pubkey = null_mut();
        }
    }
}
