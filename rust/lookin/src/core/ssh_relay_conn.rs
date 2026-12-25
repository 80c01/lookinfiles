//! ssh_relay.rs: one relay connection on the relay thread, an async state
//! machine: the four handshake lines (protocol, ticket, window size,
//! command), then frames both ways (socket -> channel: I stdin, E end of
//! stdin, W window size; channel -> socket: O stdout, R stderr, X exit
//! status) with flow control.

use super::super::ssh_channel::{
    ssh_channel_force_close, ssh_channel_get_stderr, ssh_channel_resize_pty, ssh_channel_wait_exit_async,
    ssh_channel_wait_exit_finish, SshChannel,
};
use super::super::ssh_link::{
    ssh_link_open_channel_async, ssh_link_open_channel_finish, ssh_link_unref, trace, OwnedSource, SshLink,
};
use super::*;
use std::collections::VecDeque;

// GIOErrorEnum
use gtk4::gio::ffi::G_IO_ERROR_CANCELLED as IO_ERROR_CANCELLED;
use gtk4::gio::ffi::G_IO_ERROR_CONNECTION_CLOSED as IO_ERROR_CONNECTION_CLOSED;

// SshChannelKind
const KIND_EXEC: c_int = 0;
const KIND_SHELL: c_int = 2;

use gtk4::gio::ffi::G_DATA_STREAM_NEWLINE_TYPE_LF as DATA_STREAM_NEWLINE_TYPE_LF;

/// GAsyncReadyCallback as the other modules declare these three calls
type Ready = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_error_matches(error: *const c_void, domain: u32, code: c_int) -> Gboolean;
    fn g_cancellable_new() -> *mut c_void;
    fn g_cancellable_cancel(cancellable: *mut c_void);
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_get_size(bytes: *mut c_void) -> usize;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_io_stream_close(stream: *mut c_void, cancellable: *mut c_void, error: *mut *mut GError) -> Gboolean;
    fn g_io_stream_get_input_stream(stream: *mut c_void) -> *mut c_void;
    fn g_io_stream_get_output_stream(stream: *mut c_void) -> *mut c_void;
    fn g_socket_shutdown(
        socket: *mut c_void,
        shutdown_read: Gboolean,
        shutdown_write: Gboolean,
        error: *mut *mut GError,
    ) -> Gboolean;
    fn g_data_input_stream_new(base: *mut c_void) -> *mut c_void;
    fn g_data_input_stream_set_newline_type(stream: *mut c_void, kind: c_int);
    fn g_data_input_stream_read_line_async(
        stream: *mut c_void,
        prio: c_int,
        cancellable: *mut c_void,
        cb: Ready,
        data: *mut c_void,
    );
    fn g_data_input_stream_read_line_finish(
        stream: *mut c_void,
        result: *mut c_void,
        length: *mut usize,
        error: *mut *mut GError,
    ) -> *mut c_char;
    fn g_input_stream_read_async(
        stream: *mut c_void,
        buffer: *mut c_void,
        count: usize,
        prio: c_int,
        cancellable: *mut c_void,
        cb: Ready,
        data: *mut c_void,
    );
    fn g_input_stream_read_finish(stream: *mut c_void, result: *mut c_void, error: *mut *mut GError) -> isize;
    fn g_input_stream_read_all_async(
        stream: *mut c_void,
        buffer: *mut c_void,
        count: usize,
        prio: c_int,
        cancellable: *mut c_void,
        cb: AsyncReady,
        data: *mut c_void,
    );
    fn g_input_stream_read_all_finish(
        stream: *mut c_void,
        result: *mut c_void,
        bytes_read: *mut usize,
        error: *mut *mut GError,
    ) -> Gboolean;
    fn g_output_stream_write_all_async(
        stream: *mut c_void,
        buffer: *const c_void,
        count: usize,
        prio: c_int,
        cancellable: *mut c_void,
        cb: Ready,
        data: *mut c_void,
    );
    fn g_output_stream_write_all_finish(
        stream: *mut c_void,
        result: *mut c_void,
        bytes_written: *mut usize,
        error: *mut *mut GError,
    ) -> Gboolean;
    fn g_output_stream_write_async(
        stream: *mut c_void,
        buffer: *const c_void,
        count: usize,
        prio: c_int,
        cancellable: *mut c_void,
        cb: AsyncReady,
        data: *mut c_void,
    );
    fn g_output_stream_write_finish(stream: *mut c_void, result: *mut c_void, error: *mut *mut GError) -> isize;
    fn g_output_stream_close_async(
        stream: *mut c_void,
        prio: c_int,
        cancellable: *mut c_void,
        cb: AsyncReady,
        data: *mut c_void,
    );
    fn g_output_stream_close_finish(stream: *mut c_void, result: *mut c_void, error: *mut *mut GError) -> Gboolean;
    fn g_strcompress(source: *const c_char) -> *mut c_char;
    fn g_ascii_strtoll(nptr: *const c_char, endptr: *mut *mut c_char, base: c_uint) -> i64;
}

pub(crate) struct RelayConn {
    refs: u32,
    srv: *mut RelayServer,
    sock: *mut c_void,
    sock_in: *mut c_void, // GDataInputStream
    sock_out: *mut c_void,
    cancel: *mut c_void,
    hs_timeout: Option<OwnedSource>,

    // Handshake state
    hs_line: u32,
    hs_err: Option<&'static CStr>,
    link: *mut SshLink,
    tty: bool,
    ticket_id: Option<Vec<u8>>,
    rows: c_int,
    cols: c_int,

    // Active channel
    ch: *mut SshChannel,
    ch_out: *mut c_void,
    ch_err: *mut c_void,
    ch_in: *mut c_void,

    // Channel -> socket (O, R, X frames) + flow control
    outq: VecDeque<*mut c_void>, // GBytes
    outq_bytes: usize,
    cur_write: *mut c_void,
    sock_writing: bool,
    reading_out: bool,
    reading_err: bool,
    out_eof: bool,
    err_eof: bool,
    exit_done: bool,
    exit_status: c_int,
    out_total: u64, // bytes of the command's stdout / stderr / stdin (the trace)
    err_total: u64,
    in_total: u64,
    channel_error: bool,
    close_after_drain: bool,
    draining_exit: bool,
    fin_sent: bool,
    peer_eof: bool,
    closing: bool,
    out_buf: [u8; RELAY_MAX_FRAME],
    err_buf: [u8; RELAY_MAX_FRAME],

    // Socket -> channel (I, E, W frames) + flow control
    frame_hdr: [u8; 5],
    frame_buf: [u8; RELAY_MAX_FRAME],
    frame_type: u8,
    frame_len: u32,
    ch_write_off: usize,
    ch_in_closed: bool,
}

type Conn = *mut RelayConn;

unsafe fn conn_ref(c: Conn) -> *mut c_void {
    (*c).refs += 1;
    c.cast()
}

unsafe fn id_text(c: Conn) -> String {
    (*c).ticket_id.as_ref().map_or_else(|| "-".to_string(), |i| String::from_utf8_lossy(i).into_owned())
}

unsafe fn err_message<'a>(err: *const GError) -> &'a [u8] {
    let m = if err.is_null() { null_mut() } else { (*err.cast::<glib::GErrorHead>()).message };
    if m.is_null() {
        b""
    } else {
        CStr::from_ptr(m).to_bytes()
    }
}

unsafe fn err_text(err: *const GError) -> String {
    String::from_utf8_lossy(err_message(err)).into_owned()
}

unsafe fn clear_error(err: *mut *mut GError) {
    if !(*err).is_null() {
        glib::g_error_free(*err);
        *err = null_mut();
    }
}

unsafe fn is_cancelled(err: *const GError) -> bool {
    !err.is_null() && g_error_matches(err, g_io_error_quark(), IO_ERROR_CANCELLED) != 0
}

unsafe fn conn_unref(c: Conn) {
    if c.is_null() {
        return;
    }
    (*c).refs -= 1;
    if (*c).refs > 0 {
        return;
    }
    (*c).hs_timeout = None;
    for b in (*c).outq.drain(..) {
        g_bytes_unref(b);
    }
    if !(*c).cur_write.is_null() {
        g_bytes_unref((*c).cur_write);
    }
    if !(*c).ch.is_null() {
        glib::g_object_unref((*c).ch.cast());
    }
    if !(*c).link.is_null() {
        ssh_link_unref((*c).link);
    }
    if !(*c).sock_in.is_null() {
        glib::g_object_unref((*c).sock_in);
    }
    if !(*c).sock.is_null() {
        g_io_stream_close((*c).sock, null_mut(), null_mut());
        glib::g_object_unref((*c).sock);
    }
    if !(*c).cancel.is_null() {
        glib::g_object_unref((*c).cancel);
    }
    let srv = (*c).srv;
    drop(Box::from_raw(c));
    if !srv.is_null() && (*srv).live_conns > 0 {
        (*srv).live_conns -= 1;
        if (*srv).stopping && (*srv).live_conns == 0 {
            quit_server_loop();
        }
    }
}

pub(crate) unsafe fn conn_abort(c: Conn, graceful_write_fin: bool) {
    if (*c).closing {
        return;
    }
    (*c).closing = true;
    (*c).hs_timeout = None;
    if !(*c).srv.is_null() {
        (*(*c).srv).active_conns.retain(|&x| x != c);
    }
    if !(*c).ch.is_null() {
        ssh_channel_force_close((*c).ch);
    }
    if !(*c).sock.is_null() {
        let s = g_socket_connection_get_socket((*c).sock);
        if !s.is_null() {
            g_socket_shutdown(s, (!graceful_write_fin) as Gboolean, 1, null_mut());
        }
    }
    g_cancellable_cancel((*c).cancel);
    conn_unref(c); // drops the server's owning ref
}

unsafe extern "C" fn on_sock_written(src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let c = data.cast::<RelayConn>();
    let mut err: *mut GError = null_mut();
    let ok = g_output_stream_write_all_finish(src, res, null_mut(), &mut err) != 0;
    (*c).sock_writing = false;
    if !(*c).cur_write.is_null() {
        let n = g_bytes_get_size((*c).cur_write);
        (*c).outq_bytes = (*c).outq_bytes.saturating_sub(n);
        g_bytes_unref(std::mem::replace(&mut (*c).cur_write, null_mut()));
    }
    if !ok || (*c).closing {
        if !err.is_null() && !is_cancelled(err) {
            trace(&format!("relay: socket write failed id={}: {}", id_text(c), err_text(err)));
        }
        clear_error(&mut err);
        conn_abort(c, false);
        conn_unref(c);
        return;
    }
    pump_sock_write(c);
    if !(*c).closing && !(*c).ch.is_null() {
        maybe_read_channel(c);
    }
    conn_unref(c);
}

unsafe fn pump_sock_write(c: Conn) {
    if (*c).sock_writing || (*c).closing {
        return;
    }
    let Some(next) = (*c).outq.pop_front() else {
        if (*c).close_after_drain {
            if (*c).draining_exit && !(*c).peer_eof {
                if !(*c).fin_sent {
                    (*c).fin_sent = true;
                    if !(*c).ch.is_null() {
                        ssh_channel_force_close((*c).ch);
                    }
                    let s = if (*c).sock.is_null() { null_mut() } else { g_socket_connection_get_socket((*c).sock) };
                    if !s.is_null() {
                        g_socket_shutdown(s, 0, 1, null_mut());
                    }
                }
            } else {
                conn_abort(c, true);
            }
        }
        return;
    };
    (*c).cur_write = next;
    (*c).sock_writing = true;
    let mut len = 0usize;
    let ptr = g_bytes_get_data(next, &mut len);
    g_output_stream_write_all_async(
        (*c).sock_out,
        ptr,
        len,
        PRIORITY_DEFAULT,
        (*c).cancel,
        on_sock_written,
        conn_ref(c),
    );
}

unsafe fn queue_sock_bytes(c: Conn, bytes: *mut c_void) {
    (*c).outq_bytes += g_bytes_get_size(bytes);
    (*c).outq.push_back(bytes);
    pump_sock_write(c);
}

fn build_frame(kind: u8, payload: &[u8]) -> *mut c_void {
    let mut buf = Vec::with_capacity(5 + payload.len());
    buf.push(kind);
    buf.extend_from_slice(&put_be32(payload.len() as u32));
    buf.extend_from_slice(payload);
    glib::bytes_new(&buf)
}

unsafe fn send_err_and_close(c: Conn, msg: &[u8]) {
    if (*c).closing || (*c).close_after_drain {
        return;
    }
    (*c).hs_timeout = None;
    let mut line = b"ERR ".to_vec();
    line.extend(msg.iter().map(|&b| if b == b'\r' || b == b'\n' { b' ' } else { b }));
    line.push(b'\n');
    (*c).close_after_drain = true;
    queue_sock_bytes(c, glib::bytes_new(&line));
}

unsafe fn maybe_finish_exit(c: Conn) {
    if (*c).closing || (*c).channel_error || (*c).close_after_drain {
        return;
    }
    if !(*c).out_eof || !(*c).err_eof || !(*c).exit_done {
        return;
    }
    trace(&format!(
        "relay: channel exit id={} status={} stdout={} stderr={} stdin={}{}",
        id_text(c),
        (*c).exit_status,
        (*c).out_total,
        (*c).err_total,
        (*c).in_total,
        if (*c).ch_in_closed { " (stdin ended)" } else { "" }
    ));
    (*c).draining_exit = true;
    (*c).close_after_drain = true;
    queue_sock_bytes(c, build_frame(b'X', &put_be32((*c).exit_status as u32)));
}

unsafe fn on_ch_read_done(src: *mut c_void, res: *mut c_void, c: Conn, is_stderr: bool) {
    if is_stderr {
        (*c).reading_err = false;
    } else {
        (*c).reading_out = false;
    }
    let mut err: *mut GError = null_mut();
    let n = g_input_stream_read_finish(src, res, &mut err);
    if (*c).closing {
        clear_error(&mut err);
        conn_unref(c);
        return;
    }
    if n > 0 {
        let n = n as usize;
        if is_stderr {
            (*c).err_total += n as u64;
        } else {
            (*c).out_total += n as u64;
        }
        let frame =
            if is_stderr { build_frame(b'R', &(&(*c).err_buf)[..n]) } else { build_frame(b'O', &(&(*c).out_buf)[..n]) };
        queue_sock_bytes(c, frame);
        maybe_read_channel(c);
    } else if n == 0 {
        if is_stderr {
            (*c).err_eof = true;
        } else {
            (*c).out_eof = true;
        }
        maybe_finish_exit(c);
    } else {
        if !err.is_null() && !is_cancelled(err) {
            trace(&format!("relay: channel read error id={}: {}", id_text(c), err_text(err)));
        }
        clear_error(&mut err);
        (*c).channel_error = true;
        conn_abort(c, false); // link lost: close without X
    }
    conn_unref(c);
}

unsafe extern "C" fn on_ch_stdout(src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    on_ch_read_done(src, res, data.cast(), false);
}

unsafe extern "C" fn on_ch_stderr(src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    on_ch_read_done(src, res, data.cast(), true);
}

unsafe fn maybe_read_channel(c: Conn) {
    if (*c).closing || (*c).channel_error || (*c).ch.is_null() {
        return;
    }
    if (*c).outq_bytes >= RELAY_OUTQ_HIGH {
        return; // backpressure on this channel only
    }
    if !(*c).out_eof && !(*c).reading_out {
        (*c).reading_out = true;
        g_input_stream_read_async(
            (*c).ch_out,
            (*c).out_buf.as_mut_ptr().cast(),
            RELAY_MAX_FRAME,
            PRIORITY_DEFAULT,
            (*c).cancel,
            on_ch_stdout,
            conn_ref(c),
        );
    }
    if !(*c).err_eof && !(*c).reading_err {
        (*c).reading_err = true;
        g_input_stream_read_async(
            (*c).ch_err,
            (*c).err_buf.as_mut_ptr().cast(),
            RELAY_MAX_FRAME,
            PRIORITY_DEFAULT,
            (*c).cancel,
            on_ch_stderr,
            conn_ref(c),
        );
    }
}

unsafe extern "C" fn on_ch_exit(src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let c = data.cast::<RelayConn>();
    let mut err: *mut GError = null_mut();
    let status = ssh_channel_wait_exit_finish(src.cast(), res, (&mut err as *mut *mut GError).cast());
    if (*c).closing {
        clear_error(&mut err);
        conn_unref(c);
        return;
    }
    if !err.is_null() {
        trace(&format!("relay: channel wait_exit error id={}: {}", id_text(c), err_text(err)));
        clear_error(&mut err);
        (*c).channel_error = true;
        conn_abort(c, false); // link lost: close without X
    } else {
        (*c).exit_done = true;
        (*c).exit_status = status;
        maybe_finish_exit(c);
    }
    conn_unref(c);
}

// ---------------------------------------------------------------------------
// Socket -> channel framing
// ---------------------------------------------------------------------------

unsafe extern "C" fn on_ch_written(src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let c = data.cast::<RelayConn>();
    let mut err: *mut GError = null_mut();
    let n = g_output_stream_write_finish(src, res, &mut err);
    if (*c).closing {
        clear_error(&mut err);
        conn_unref(c);
        return;
    }
    if n > 0 {
        (*c).ch_write_off += n as usize;
        if (*c).ch_write_off < (*c).frame_len as usize {
            pump_ch_write(c);
        } else {
            read_next_frame(c);
        }
    } else {
        let lost = !err.is_null() && g_error_matches(err, g_io_error_quark(), IO_ERROR_CONNECTION_CLOSED) != 0;
        clear_error(&mut err);
        if lost {
            (*c).channel_error = true;
            conn_abort(c, false);
        } else {
            // Remote command closed stdin early; keep draining stdout/stderr/exit
            (*c).ch_in_closed = true;
            read_next_frame(c);
        }
    }
    conn_unref(c);
}

unsafe fn pump_ch_write(c: Conn) {
    let off = (*c).ch_write_off;
    g_output_stream_write_async(
        (*c).ch_in,
        (*c).frame_buf.as_ptr().add(off).cast(),
        (*c).frame_len as usize - off,
        PRIORITY_DEFAULT,
        (*c).cancel,
        Some(on_ch_written),
        conn_ref(c),
    );
}

unsafe extern "C" fn on_ch_stdin_closed(src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let c = data.cast::<RelayConn>();
    g_output_stream_close_finish(src, res, null_mut());
    if !(*c).closing {
        read_next_frame(c);
    }
    conn_unref(c);
}

unsafe fn dispatch_frame(c: Conn) {
    if (*c).draining_exit {
        read_next_frame(c);
        return;
    }
    match (*c).frame_type {
        b'W' => {
            let b = &(*c).frame_buf;
            let rows = u16::from_be_bytes([b[0], b[1]]);
            let cols = u16::from_be_bytes([b[2], b[3]]);
            if (*c).tty && rows > 0 && cols > 0 {
                ssh_channel_resize_pty((*c).ch, cols as c_int, rows as c_int);
            }
            read_next_frame(c);
        }
        b'E' => {
            if !(*c).ch_in_closed {
                (*c).ch_in_closed = true;
                g_output_stream_close_async(
                    (*c).ch_in,
                    PRIORITY_DEFAULT,
                    (*c).cancel,
                    Some(on_ch_stdin_closed),
                    conn_ref(c),
                );
            } else {
                read_next_frame(c);
            }
        }
        b'I' => {
            if (*c).ch_in_closed || (*c).frame_len == 0 {
                read_next_frame(c);
            } else {
                (*c).in_total += (*c).frame_len as u64;
                (*c).ch_write_off = 0;
                pump_ch_write(c);
            }
        }
        _ => {}
    }
}

unsafe extern "C" fn on_frame_body(src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let c = data.cast::<RelayConn>();
    let mut got = 0usize;
    let mut err: *mut GError = null_mut();
    let ok = g_input_stream_read_all_finish(src, res, &mut got, &mut err) != 0;
    clear_error(&mut err);
    if (*c).closing || !ok || got < (*c).frame_len as usize {
        conn_abort(c, false);
        conn_unref(c);
        return;
    }
    dispatch_frame(c);
    conn_unref(c);
}

unsafe extern "C" fn on_frame_hdr(src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let c = data.cast::<RelayConn>();
    let mut got = 0usize;
    let mut err: *mut GError = null_mut();
    let ok = g_input_stream_read_all_finish(src, res, &mut got, &mut err) != 0;
    clear_error(&mut err);
    if (*c).closing || !ok || got < 5 {
        (*c).peer_eof = true;
        // Relay exited or closed socket: finish if FIN was already sent or not draining
        if !(*c).close_after_drain || (*c).fin_sent {
            conn_abort(c, (*c).fin_sent);
        }
        conn_unref(c);
        return;
    }
    let h = (*c).frame_hdr;
    let kind = h[0];
    let len = u32::from_be_bytes([h[1], h[2], h[3], h[4]]);
    let valid =
        len as usize <= RELAY_MAX_FRAME && (kind == b'I' || (kind == b'E' && len == 0) || (kind == b'W' && len == 4));
    if !valid {
        trace(&format!("relay: bad frame id={} type=0x{:02x} len={}", id_text(c), kind, len));
        conn_abort(c, false);
        conn_unref(c);
        return;
    }
    (*c).frame_type = kind;
    (*c).frame_len = len;
    if len == 0 {
        dispatch_frame(c);
    } else {
        g_input_stream_read_all_async(
            (*c).sock_in,
            (*c).frame_buf.as_mut_ptr().cast(),
            len as usize,
            PRIORITY_DEFAULT,
            (*c).cancel,
            Some(on_frame_body),
            conn_ref(c),
        );
    }
    conn_unref(c);
}

unsafe fn read_next_frame(c: Conn) {
    if (*c).closing || ((*c).close_after_drain && !(*c).draining_exit) {
        return;
    }
    g_input_stream_read_all_async(
        (*c).sock_in,
        (*c).frame_hdr.as_mut_ptr().cast(),
        5,
        PRIORITY_DEFAULT,
        (*c).cancel,
        Some(on_frame_hdr),
        conn_ref(c),
    );
}

// ---------------------------------------------------------------------------
// Handshake state machine
// ---------------------------------------------------------------------------

unsafe extern "C" fn on_channel_opened(_src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let c = data.cast::<RelayConn>();
    let mut err: *mut GError = null_mut();
    let ch = ssh_link_open_channel_finish((*c).link, res, (&mut err as *mut *mut GError).cast());
    if (*c).closing {
        if !ch.is_null() {
            glib::g_object_unref(ch.cast());
        }
        clear_error(&mut err);
        conn_unref(c);
        return;
    }
    if ch.is_null() {
        trace(&format!(
            "relay: channel open failed id={}: {}",
            id_text(c),
            if err.is_null() { "error".to_string() } else { err_text(err) }
        ));
        let msg = if err.is_null() { b"could not open channel".to_vec() } else { err_message(err).to_vec() };
        send_err_and_close(c, &msg);
        clear_error(&mut err);
        conn_unref(c);
        return;
    }
    (*c).hs_timeout = None;
    (*c).ch = ch;
    (*c).ch_out = g_io_stream_get_input_stream(ch.cast());
    (*c).ch_err = ssh_channel_get_stderr(ch);
    (*c).ch_in = g_io_stream_get_output_stream(ch.cast());

    trace(&format!("relay: channel open id={} tty={}", id_text(c), (*c).tty as i32));
    let ok_line: &[u8] = if (*c).tty { b"OK tty\n" } else { b"OK\n" };
    queue_sock_bytes(c, glib::bytes_new(ok_line));

    ssh_channel_wait_exit_async(ch, (*c).cancel, Some(on_ch_exit), conn_ref(c));
    maybe_read_channel(c);
    read_next_frame(c);
    conn_unref(c);
}

fn is_digit(b: u8) -> bool {
    b.is_ascii_digit()
}

/// "<rows> <cols>", both 0..65535
unsafe fn parse_size_line(line: *const c_char) -> Option<(c_int, c_int)> {
    if line.is_null() || !is_digit(*line as u8) {
        return None;
    }
    let mut end1: *mut c_char = null_mut();
    let rows = g_ascii_strtoll(line, &mut end1, 10);
    if end1.is_null() || *end1 as u8 != b' ' || !is_digit(*end1.add(1) as u8) {
        return None;
    }
    let mut end2: *mut c_char = null_mut();
    let cols = g_ascii_strtoll(end1.add(1), &mut end2, 10);
    if end2.is_null() || *end2 != 0 {
        return None;
    }
    if !(0..=65535).contains(&rows) || !(0..=65535).contains(&cols) {
        return None;
    }
    Some((rows as c_int, cols as c_int))
}

/// Free a line read from the socket, zeroed first (a ticket)
unsafe fn wipe_line(line: *mut c_char) {
    if !line.is_null() {
        let n = CStr::from_ptr(line).to_bytes().len();
        wipe(std::slice::from_raw_parts_mut(line.cast::<u8>(), n));
        glib::g_free(line.cast());
    }
}

unsafe fn read_hs_line(c: Conn) {
    g_data_input_stream_read_line_async((*c).sock_in, PRIORITY_DEFAULT, (*c).cancel, on_hs_line, conn_ref(c));
}

unsafe extern "C" fn on_hs_line(src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let c = data.cast::<RelayConn>();
    let mut len = 0usize;
    let mut err: *mut GError = null_mut();
    let line = g_data_input_stream_read_line_finish(src, res, &mut len, &mut err);
    if (*c).closing || line.is_null() {
        wipe_line(line);
        clear_error(&mut err);
        match (*c).hs_err {
            Some(e) if !(*c).closing => send_err_and_close(c, e.to_bytes()),
            _ => conn_abort(c, false),
        }
        conn_unref(c);
        return;
    }
    if len > RELAY_MAX_HANDSHAKE_LEN {
        wipe_line(line);
        send_err_and_close(c, b"handshake line too long");
        conn_unref(c);
        return;
    }
    (*c).hs_line += 1;
    match (*c).hs_line {
        1 => {
            let ok = CStr::from_ptr(line).to_bytes() == RELAY_PROTO_LINE;
            glib::g_free(line.cast());
            if !ok {
                send_err_and_close(c, b"unsupported protocol");
            } else {
                read_hs_line(c);
            }
        }
        2 => {
            let got = consume_ticket(CStr::from_ptr(line).to_bytes());
            wipe_line(line);
            match got {
                Some((link, tty, id)) => {
                    (*c).link = link;
                    (*c).tty = tty;
                    (*c).ticket_id = Some(id);
                }
                None => (*c).hs_err = Some(c"invalid ticket"),
            }
            read_hs_line(c);
        }
        3 => {
            if (*c).hs_err.is_none() {
                match parse_size_line(line) {
                    Some((rows, cols)) => {
                        (*c).rows = rows;
                        (*c).cols = cols;
                    }
                    None => (*c).hs_err = Some(c"invalid window size"),
                }
            }
            glib::g_free(line.cast());
            read_hs_line(c);
        }
        _ => {
            // Line 4: the command (g_strescape()d so multi-line scripts such as
            // ipynb_bridge.py pass intact)
            if let Some(e) = (*c).hs_err {
                glib::g_free(line.cast());
                send_err_and_close(c, e.to_bytes());
                conn_unref(c);
                return;
            }
            let cmd = g_strcompress(line);
            glib::g_free(line.cast());
            let shell = *cmd == 0;
            let (kind, arg) =
                if shell { (KIND_SHELL, c"xterm-256color".as_ptr()) } else { (KIND_EXEC, cmd.cast_const()) };
            let (mut cols, mut rows) = (0, 0);
            if (*c).tty {
                cols = if (*c).cols > 0 { (*c).cols } else { 80 };
                rows = if (*c).rows > 0 { (*c).rows } else { 24 };
            }
            ssh_link_open_channel_async(
                (*c).link,
                kind,
                arg,
                cols,
                rows,
                (*c).cancel,
                Some(on_channel_opened),
                conn_ref(c),
            );
            glib::g_free(cmd.cast());
        }
    }
    conn_unref(c);
}

unsafe extern "C" fn on_hs_timeout(data: *mut c_void) -> Gboolean {
    let c = data.cast::<RelayConn>();
    // the source is being dispatched: destroying it is fine, it ends with
    // this call (G_SOURCE_REMOVE)
    if let Some(src) = (*c).hs_timeout.take() {
        g_source_unref_only(src.as_ptr());
        std::mem::forget(src); // unreferenced only, not destroyed
    }
    trace(&format!("relay: handshake timeout id={}", id_text(c)));
    conn_abort(c, false);
    0
}

/// Drop the ref the connection held on its timeout source, which GLib
/// destroys after its last dispatch
unsafe fn g_source_unref_only(src: *mut c_void) {
    extern "C" {
        fn g_source_unref(source: *mut c_void);
    }
    g_source_unref(src);
}

/// The socket service's "incoming" signal
pub(crate) unsafe extern "C" fn on_incoming(
    _svc: *mut c_void,
    sock: *mut c_void,
    _src: *mut c_void,
    data: *mut c_void,
) -> Gboolean {
    let srv = data.cast::<RelayServer>();
    if (*srv).stopping {
        return 1;
    }
    enable_nodelay(sock);

    let sock_in = g_data_input_stream_new(g_io_stream_get_input_stream(sock));
    g_data_input_stream_set_newline_type(sock_in, DATA_STREAM_NEWLINE_TYPE_LF);
    let c = Box::into_raw(Box::new(RelayConn {
        refs: 1, // owned by srv.active_conns until conn_abort()
        srv,
        sock: g_object_ref(sock),
        sock_in,
        sock_out: g_io_stream_get_output_stream(sock),
        cancel: g_cancellable_new(),
        hs_timeout: None,
        hs_line: 0,
        hs_err: None,
        link: null_mut(),
        tty: false,
        ticket_id: None,
        rows: 0,
        cols: 0,
        ch: null_mut(),
        ch_out: null_mut(),
        ch_err: null_mut(),
        ch_in: null_mut(),
        outq: VecDeque::new(),
        outq_bytes: 0,
        cur_write: null_mut(),
        sock_writing: false,
        reading_out: false,
        reading_err: false,
        out_eof: false,
        err_eof: false,
        exit_done: false,
        exit_status: -1,
        out_total: 0,
        err_total: 0,
        in_total: 0,
        channel_error: false,
        close_after_drain: false,
        draining_exit: false,
        fin_sent: false,
        peer_eof: false,
        closing: false,
        out_buf: [0; RELAY_MAX_FRAME],
        err_buf: [0; RELAY_MAX_FRAME],
        frame_hdr: [0; 5],
        frame_buf: [0; RELAY_MAX_FRAME],
        frame_type: 0,
        frame_len: 0,
        ch_write_off: 0,
        ch_in_closed: false,
    }));

    (*srv).live_conns += 1;
    (*srv).active_conns.push(c);

    let t = g_timeout_source_new_seconds(RELAY_HANDSHAKE_SEC);
    g_source_set_callback(t, on_hs_timeout, c.cast(), None);
    g_source_attach(t, SERVER_CTX.load(Ordering::SeqCst));
    (*c).hs_timeout = OwnedSource::from_raw(t);

    read_hs_line(c);
    1
}
