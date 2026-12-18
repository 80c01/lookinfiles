//! Relay helper process (`lookinfiles --ssh-channel <port> <id> [command...]`,
//! see src/core/ssh_relay.h). Runs in its own short-lived process before GTK
//! starts, reads and deletes the ticket file, connects to the running
//! instance over loopback TCP, and copies stdio <-> framed SSH channel
//! traffic. Writes no log but the ssh trace. The Windows side (console
//! modes, UTF-16 console reads, cancellable stdin) is in
//! ssh_relay_helper_windows.rs.

use super::ssh_trace::{ssh_trace_enabled, ssh_trace_setup, ssh_trace_text};
use crate::glib::{self, Gboolean, GErrorHead};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

const RELAY_PROTO_LINE: &[u8] = b"LOOKIN-RELAY 1";
const RELAY_MAX_FRAME: usize = 32768;
const NEWLINE_TYPE_LF: c_int = 0; // G_DATA_STREAM_NEWLINE_TYPE_LF
const IPPROTO_TCP: c_int = 6; // the same on Windows
const TCP_NODELAY: c_int = 1;

extern "C" {
    fn g_ascii_strtoll(nptr: *const c_char, endptr: *mut *mut c_char, base: c_uint) -> i64;
    fn g_strescape(source: *const c_char, exceptions: *const c_char) -> *mut c_char;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_file_get_contents(filename: *const c_char, contents: *mut *mut c_char, length: *mut usize, error: *mut *mut c_void) -> Gboolean;
    fn g_remove(filename: *const c_char) -> c_int;
    fn g_clear_error(error: *mut *mut c_void);
    fn g_socket_client_new() -> *mut c_void;
    fn g_socket_client_set_enable_proxy(client: *mut c_void, enable: Gboolean);
    fn g_socket_client_connect_to_host(client: *mut c_void, host: *const c_char, default_port: u16, cancellable: *mut c_void, error: *mut *mut c_void) -> *mut c_void;
    fn g_socket_connection_get_socket(conn: *mut c_void) -> *mut c_void;
    fn g_socket_set_option(socket: *mut c_void, level: c_int, optname: c_int, value: c_int, error: *mut *mut c_void) -> Gboolean;
    fn g_io_stream_get_input_stream(stream: *mut c_void) -> *mut c_void;
    fn g_io_stream_get_output_stream(stream: *mut c_void) -> *mut c_void;
    fn g_io_stream_close(stream: *mut c_void, cancellable: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_output_stream_write_all(stream: *mut c_void, buffer: *const c_void, count: usize, written: *mut usize, cancellable: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_input_stream_read_all(stream: *mut c_void, buffer: *mut c_void, count: usize, read: *mut usize, cancellable: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_data_input_stream_new(base: *mut c_void) -> *mut c_void;
    fn g_data_input_stream_set_newline_type(stream: *mut c_void, kind: c_int);
    fn g_data_input_stream_read_line(stream: *mut c_void, length: *mut usize, cancellable: *mut c_void, error: *mut *mut c_void) -> *mut c_char;
}

#[cfg(windows)]
#[path = "ssh_relay_helper_windows.rs"]
mod win;
#[cfg(windows)]
use win as host;

/// One line of the ssh trace (printf "%s" stops at a NUL, as cstring())
fn trace(text: &[u8]) {
    // SAFETY: a C string
    unsafe {
        if ssh_trace_enabled() != 0 {
            ssh_trace_text(glib::cstring(text).as_ptr());
        }
    }
}

/// fprintf(stderr, ...): stderr is unbuffered, one write
fn print_err(text: &[u8]) {
    let mut line = b"lookinfiles relay: ".to_vec();
    line.extend_from_slice(glib::until_nul(text));
    line.push(b'\n');
    let mut p = &line[..];
    while !p.is_empty() {
        // SAFETY: p is a live buffer of its length
        let w = unsafe { libc::write(2, p.as_ptr().cast(), p.len() as _) };
        if w <= 0 {
            break;
        }
        p = &p[w as usize..];
    }
}

/// Zero a secret before it is freed
fn wipe(mut v: Vec<u8>) {
    for b in v.iter_mut() {
        // SAFETY: a byte of v; volatile so the zeroing is not optimized away
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    drop(v);
}

/// Zero a g_malloc'd C string and free it
unsafe fn wipe_c(s: *mut c_char) {
    if s.is_null() {
        return;
    }
    let mut p = s;
    while *p != 0 {
        std::ptr::write_volatile(p, 0);
        p = p.add(1);
    }
    glib::g_free(s.cast());
}

fn put_be16(dst: &mut [u8], v: u16) {
    dst[..2].copy_from_slice(&v.to_be_bytes());
}

fn get_be32(src: &[u8]) -> u32 {
    u32::from_be_bytes([src[0], src[1], src[2], src[3]])
}

fn valid_ticket_id(id: &[u8]) -> bool {
    !id.is_empty() && id.iter().all(|&c| c.is_ascii_digit() || c == b'-')
}

/// The ticket of id (its file is deleted at once, even when unread),
/// stripped; None when missing or blank
fn read_and_delete_ticket(id: &CStr) -> Option<Vec<u8>> {
    if !valid_ticket_id(id.to_bytes()) {
        return None;
    }
    // SAFETY: GLib calls on C strings; data is g_malloc'd by GLib
    unsafe {
        let runtime = crate::core::app_paths::app_runtime_path().map_or(std::ptr::null_mut(), |p| crate::glib::strdup(&crate::glib::path_bytes(&p)));
        if runtime.is_null() {
            return None;
        }
        let path = g_build_filename(runtime, c"relay".as_ptr(), id.as_ptr(), null_mut::<c_char>());
        glib::g_free(runtime.cast());
        let mut data: *mut c_char = null_mut();
        let mut len = 0usize;
        let ok = g_file_get_contents(path, &mut data, &mut len, null_mut()) != 0;
        g_remove(path);
        glib::g_free(path.cast());
        if data.is_null() {
            return None;
        }
        // g_strstrip() works on the C string: up to the first NUL
        let text = CStr::from_ptr(data).to_bytes().trim_ascii().to_vec();
        wipe_c(data);
        if !ok || text.is_empty() {
            wipe(text);
            return None;
        }
        Some(text)
    }
}

/// Whether this process was started as a relay helper (--ssh-channel ...)
///
/// # Safety
/// `argv` NULL or argc C strings.
#[no_mangle]
pub unsafe extern "C" fn ssh_relay_is_helper(argc: c_int, argv: *mut *mut c_char) -> Gboolean {
    (argc >= 4 && !argv.is_null() && {
        let a = *argv.add(1);
        !a.is_null() && CStr::from_ptr(a).to_bytes() == b"--ssh-channel"
    }) as Gboolean
}

/// The relay helper process: its exit status
///
/// # Safety
/// `argv` argc C strings.
#[no_mangle]
pub unsafe extern "C" fn ssh_relay_helper_main(argc: c_int, argv: *mut *mut c_char) -> c_int {
    #[cfg(windows)]
    {
        // main()'s argv is in the ANSI code page: an accent in the command
        // (a folder name) would reach the server as invalid UTF-8. The wide
        // command line, as UTF-8, is what ssh.exe gets too.
        let _ = (argc, argv);
        let wargv = win::g_win32_get_command_line();
        let mut n = 0;
        while !(*wargv.add(n)).is_null() {
            n += 1;
        }
        let rc = helper_run(n as c_int, wargv);
        glib::g_strfreev_notify(wargv.cast());
        rc
    }
    #[cfg(not(windows))]
    helper_run(argc, argv)
}

/// What the stdin thread and the frame writer share
pub(crate) struct HelperIo {
    sock_out: *mut c_void,
    write_mu: Mutex<()>,
    stop: AtomicBool,
    use_tty: bool,
    init_rows: c_int,
    init_cols: c_int,
    #[cfg(not(windows))]
    stop_pipe: [c_int; 2],
    #[cfg(windows)]
    win: win::WinIo,
}

// SAFETY: sock_out is a GOutputStream written only under write_mu (GIO
// streams may be used from any thread one call at a time)
unsafe impl Send for HelperIo {}
unsafe impl Sync for HelperIo {}

impl HelperIo {
    /// One frame: type, 32-bit big-endian length, data
    pub(crate) fn send_frame(&self, kind: u8, data: &[u8]) -> bool {
        let mut hdr = [kind, 0, 0, 0, 0];
        hdr[1..].copy_from_slice(&(data.len() as u32).to_be_bytes());
        let _guard = self.write_mu.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: the stream outlives the threads; buffers of their length
        unsafe {
            let mut ok = g_output_stream_write_all(self.sock_out, hdr.as_ptr().cast(), hdr.len(), null_mut(), null_mut(), null_mut()) != 0;
            if ok && !data.is_empty() {
                ok = g_output_stream_write_all(self.sock_out, data.as_ptr().cast(), data.len(), null_mut(), null_mut(), null_mut()) != 0;
            }
            ok
        }
    }

    /// A 'W' frame: rows and columns, 16 bits each
    pub(crate) fn send_size(&self, rows: c_int, cols: c_int) -> bool {
        trace(format!("relay helper: resize {cols}x{rows}").as_bytes());
        let mut payload = [0u8; 4];
        put_be16(&mut payload, rows as u16);
        put_be16(&mut payload[2..], cols as u16);
        self.send_frame(b'W', &payload)
    }
}

/// Frame counts and the exit status the socket gave
pub(crate) struct Outcome {
    pub(crate) exit_code: c_int,
    pub(crate) got_exit: bool,
    out_total: u64,
    err_total: u64,
}

/// Main thread: socket frames -> stdout / stderr / exit status
unsafe fn pump_frames(input: *mut c_void) -> Outcome {
    let mut o = Outcome { exit_code: 255, got_exit: false, out_total: 0, err_total: 0 };
    let mut hdr = [0u8; 5];
    let mut buf = vec![0u8; RELAY_MAX_FRAME];
    loop {
        let mut got = 0usize;
        if g_input_stream_read_all(input, hdr.as_mut_ptr().cast(), hdr.len(), &mut got, null_mut(), null_mut()) == 0 || got < hdr.len() {
            break;
        }
        let kind = hdr[0];
        let len = get_be32(&hdr[1..]) as usize;
        if len > RELAY_MAX_FRAME {
            break;
        }
        if len > 0 {
            let mut body_got = 0usize;
            if g_input_stream_read_all(input, buf.as_mut_ptr().cast(), len, &mut body_got, null_mut(), null_mut()) == 0 || body_got < len {
                break;
            }
        }
        if kind == b'O' || kind == b'R' {
            let (fd, name) = if kind == b'O' { (1, "stdout") } else { (2, "stderr") };
            if kind == b'O' {
                o.out_total += len as u64;
            } else {
                o.err_total += len as u64;
            }
            if len > 0 && !host::write_fd_all(fd, &buf[..len]) {
                trace(format!("relay helper: cannot write {name}{}", host::error_note()).as_bytes());
                break;
            }
        } else if kind == b'X' && len == 4 {
            let st = get_be32(&buf) as i32;
            o.exit_code = if st < 0 { 255 } else { st };
            o.got_exit = true;
            break;
        } else {
            break;
        }
    }
    o
}

unsafe fn helper_run(argc: c_int, argv: *mut *mut c_char) -> c_int {
    if ssh_relay_is_helper(argc, argv) == 0 {
        print_err(b"bad arguments");
        return 255;
    }
    let arg = |i: c_int| CStr::from_ptr(*argv.add(i as usize));
    #[cfg(not(windows))]
    libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    let mut end: *mut c_char = null_mut();
    let port = g_ascii_strtoll(arg(2).as_ptr(), &mut end, 10);
    if end.is_null() || *end != 0 || port <= 0 || port > 65535 {
        print_err(b"bad port");
        return 255;
    }
    ssh_trace_setup(); // LOOKINFILES_SSH_LOG, as the instance
    let id = arg(3).to_bytes();
    let Some(ticket) = read_and_delete_ticket(arg(3)) else {
        trace(&[b"relay helper: missing ticket id=", id].concat());
        print_err(b"missing ticket");
        return 255;
    };

    // Join command words after <id> with spaces (none: empty line -> login shell)
    let words: Vec<&[u8]> = (4..argc).map(|i| arg(i).to_bytes()).collect();
    let cmd = glib::cstring(&words.join(&b' '));
    let esc_cmd = glib::take(g_strescape(cmd.as_ptr(), null_mut())).unwrap_or_default();

    let (_, rows, cols) = host::get_winsize();

    let client = g_socket_client_new();
    g_socket_client_set_enable_proxy(client, 0);
    let mut err: *mut c_void = null_mut();
    let conn = g_socket_client_connect_to_host(client, c"127.0.0.1".as_ptr(), port as u16, null_mut(), &mut err);
    glib::g_object_unref(client);
    if conn.is_null() {
        let msg = if err.is_null() { b"connection failed".to_vec() } else { CStr::from_ptr((*err.cast::<GErrorHead>()).message).to_bytes().to_vec() };
        trace(&[b"relay helper: connect failed id=", id, format!(" port={port}: ").as_bytes(), &msg].concat());
        print_err(&msg);
        g_clear_error(&mut err);
        wipe(ticket);
        return 255;
    }
    let sock = g_socket_connection_get_socket(conn);
    if !sock.is_null() {
        g_socket_set_option(sock, IPPROTO_TCP, TCP_NODELAY, 1, null_mut());
    }

    let mut hs = Vec::new();
    for part in [RELAY_PROTO_LINE, &ticket, format!("{rows} {cols}").as_bytes(), &esc_cmd] {
        hs.extend_from_slice(part);
        hs.push(b'\n');
    }
    wipe(ticket);

    let sock_out = g_io_stream_get_output_stream(conn);
    let sent = g_output_stream_write_all(sock_out, hs.as_ptr().cast(), hs.len(), null_mut(), null_mut(), null_mut()) != 0;
    wipe(hs);
    let close = |input: *mut c_void| {
        if !input.is_null() {
            glib::g_object_unref(input);
        }
        g_io_stream_close(conn, null_mut(), null_mut());
        glib::g_object_unref(conn);
    };
    if !sent {
        trace(&[b"relay helper: handshake write failed id=", id].concat());
        print_err(b"connection lost");
        close(null_mut());
        return 255;
    }

    // Keep this GDataInputStream for the binary frames so buffered bytes are never lost
    let input = g_data_input_stream_new(g_io_stream_get_input_stream(conn));
    g_data_input_stream_set_newline_type(input, NEWLINE_TYPE_LF);
    let Some(reply) = glib::take(g_data_input_stream_read_line(input, null_mut(), null_mut(), null_mut())) else {
        trace(&[b"relay helper: handshake reply lost id=", id].concat());
        print_err(b"connection lost");
        close(input);
        return 255;
    };
    let use_tty = match &reply[..] {
        b"OK" => false,
        b"OK tty" => true,
        _ => {
            let msg = reply.strip_prefix(b"ERR ").unwrap_or(&reply);
            trace(&[b"relay helper: refused id=", id, b": ", msg].concat());
            print_err(msg);
            close(input);
            return 255;
        }
    };
    trace(&[b"relay helper: connected id=", id, format!(" tty={} size={cols}x{rows}", use_tty as c_int).as_bytes()].concat());

    let io = HelperIo {
        sock_out,
        write_mu: Mutex::new(()),
        stop: AtomicBool::new(false),
        use_tty,
        init_rows: rows,
        init_cols: cols,
        #[cfg(not(windows))]
        stop_pipe: [-1, -1],
        #[cfg(windows)]
        win: win::WinIo::default(),
    };
    let o = host::run_io(io, || {
        let o = pump_frames(input);
        trace(
            format!(
                "relay helper: end, stdout {} bytes, stderr {} bytes, exit {}{}",
                o.out_total,
                o.err_total,
                o.exit_code,
                if o.got_exit { "" } else { " (no exit status)" }
            )
            .as_bytes(),
        );
        o
    });

    close(input);
    if !o.got_exit {
        print_err(b"connection lost");
    }
    o.exit_code
}

#[cfg(not(windows))]
mod host {
    use super::*;
    use std::sync::atomic::AtomicI32;

    pub(super) fn write_fd_all(fd: c_int, buf: &[u8]) -> bool {
        let mut p = buf;
        while !p.is_empty() {
            // SAFETY: p is a live buffer of its length
            let w = unsafe { libc::write(fd, p.as_ptr().cast(), p.len()) };
            if w < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            if w <= 0 {
                return false;
            }
            p = &p[w as usize..];
        }
        true
    }

    /// The text after "cannot write stdout" (nothing on Unix)
    pub(super) fn error_note() -> String {
        String::new()
    }

    /// Whether stdin is a terminal, and its rows and columns (0 unknown)
    pub(super) fn get_winsize() -> (bool, c_int, c_int) {
        // SAFETY: plain calls on fd 0 with a zeroed winsize
        unsafe {
            if libc::isatty(libc::STDIN_FILENO) == 0 {
                return (false, 0, 0);
            }
            let mut ws: libc::winsize = std::mem::zeroed();
            if libc::ioctl(libc::STDIN_FILENO, libc::TIOCGWINSZ, &mut ws) == 0 {
                return (true, ws.ws_row as c_int, ws.ws_col as c_int);
            }
            (true, 0, 0)
        }
    }

    static WINCH_WRITE_FD: AtomicI32 = AtomicI32::new(-1);

    extern "C" fn on_sigwinch(_sig: c_int) {
        let fd = WINCH_WRITE_FD.load(Ordering::Relaxed);
        if fd >= 0 {
            let b = 1u8;
            // SAFETY: write() is async-signal-safe
            unsafe { libc::write(fd, (&b as *const u8).cast(), 1) };
        }
    }

    fn errno() -> c_int {
        std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
    }

    /// stdin -> 'I' frames ('E' at its end), terminal resizes -> 'W'
    fn stdin_thread(io: &HelperIo) {
        let mut buf = vec![0u8; RELAY_MAX_FRAME];
        let mut winch: [c_int; 2] = [-1, -1];
        // SAFETY: plain POSIX calls on fds of this thread; the handler only
        // writes to the non-blocking pipe
        unsafe {
            if io.use_tty && libc::pipe(winch.as_mut_ptr()) == 0 {
                let fl = libc::fcntl(winch[1], libc::F_GETFL, 0);
                if fl >= 0 {
                    libc::fcntl(winch[1], libc::F_SETFL, fl | libc::O_NONBLOCK);
                }
                WINCH_WRITE_FD.store(winch[1], Ordering::Relaxed);
                let mut sa: libc::sigaction = std::mem::zeroed();
                sa.sa_sigaction = on_sigwinch as extern "C" fn(c_int) as usize;
                sa.sa_flags = libc::SA_RESTART;
                libc::sigaction(libc::SIGWINCH, &sa, null_mut());
                // Catch a resize that happened during the handshake before SIGWINCH was installed
                let (tty, rows, cols) = get_winsize();
                if tty && rows > 0 && cols > 0 && (rows != io.init_rows || cols != io.init_cols) {
                    io.send_size(rows, cols);
                }
            }

            loop {
                if io.stop.load(Ordering::SeqCst) {
                    break;
                }
                let mut pfds = [
                    libc::pollfd { fd: libc::STDIN_FILENO, events: libc::POLLIN, revents: 0 },
                    libc::pollfd { fd: io.stop_pipe[0], events: libc::POLLIN, revents: 0 },
                    libc::pollfd { fd: winch[0], events: libc::POLLIN, revents: 0 },
                ];
                let nfd = if winch[0] >= 0 { 3 } else { 2 };
                let pr = libc::poll(pfds.as_mut_ptr(), nfd, -1);
                if pr < 0 {
                    if errno() == libc::EINTR {
                        continue;
                    }
                    break;
                }
                if pfds[1].revents != 0 {
                    break;
                }
                if nfd == 3 && pfds[2].revents & libc::POLLIN != 0 {
                    let mut drain = [0u8; 32];
                    libc::read(winch[0], drain.as_mut_ptr().cast(), drain.len());
                    let (tty, rows, cols) = get_winsize();
                    if tty && rows > 0 && cols > 0 && !io.send_size(rows, cols) {
                        break;
                    }
                }
                if pfds[0].revents & libc::POLLNVAL != 0 {
                    io.send_frame(b'E', &[]);
                    break;
                }
                if pfds[0].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
                    let n = libc::read(libc::STDIN_FILENO, buf.as_mut_ptr().cast(), buf.len());
                    if n > 0 {
                        if !io.send_frame(b'I', &buf[..n as usize]) {
                            break;
                        }
                    } else if n == 0 || errno() != libc::EINTR {
                        io.send_frame(b'E', &[]);
                        break;
                    }
                }
            }

            if winch[0] >= 0 {
                libc::signal(libc::SIGWINCH, libc::SIG_DFL);
                WINCH_WRITE_FD.store(-1, Ordering::Relaxed);
                libc::close(winch[0]);
                libc::close(winch[1]);
            }
        }
    }

    /// Raw terminal, the stdin thread and the frames of pump, then
    /// everything put back
    pub(super) fn run_io(mut io: HelperIo, pump: impl FnOnce() -> Outcome) -> Outcome {
        // SAFETY: termios and pipe calls on this process's fds
        unsafe {
            let mut saved: libc::termios = std::mem::zeroed();
            let mut restore = false;
            if io.use_tty && libc::isatty(libc::STDIN_FILENO) != 0 && libc::tcgetattr(libc::STDIN_FILENO, &mut saved) == 0 {
                let mut raw = saved;
                libc::cfmakeraw(&mut raw);
                raw.c_cc[libc::VMIN] = 1;
                raw.c_cc[libc::VTIME] = 0;
                if libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &raw) == 0 {
                    restore = true;
                }
            }
            if libc::pipe(io.stop_pipe.as_mut_ptr()) != 0 {
                io.stop_pipe = [-1, -1];
            }
            let o = std::thread::scope(|scope| {
                let io = &io;
                let stdin_th = std::thread::Builder::new().name("relay-stdin".into()).spawn_scoped(scope, move || stdin_thread(io)).ok();
                let o = pump();
                // Stop stdin thread cleanly
                io.stop.store(true, Ordering::SeqCst);
                if io.stop_pipe[1] >= 0 {
                    let b = 1u8;
                    libc::write(io.stop_pipe[1], (&b as *const u8).cast(), 1);
                }
                if let Some(th) = stdin_th {
                    let _ = th.join();
                }
                o
            });
            for fd in io.stop_pipe {
                if fd >= 0 {
                    libc::close(fd);
                }
            }
            if restore {
                libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &saved);
            }
            o
        }
    }
}
