//! ssh_relay.rs: one relay connection on the relay thread, an async state
//! machine: the four handshake lines (protocol, ticket, window size,
//! command), then frames both ways (socket -> channel: I stdin, E end of
//! stdin, W window size; channel -> socket: O stdout, R stderr, X exit
//! status) with flow control. The calls in flight keep the connection alive;
//! no borrow of its state is held across a call.

use super::super::ssh_channel::{ChannelKind, PtySize};
use super::*;
use crate::core::bounded_line::read_line_bounded;
use crate::glib::{cstring, strcompress, until_nul};
use std::collections::VecDeque;

const PROTOCOL: &[u8] = b"LOOKIN-RELAY 1";
const FRAME_MAX: usize = 32768;
const HEADER: usize = 5; // type, length
/// Above it the channel is not read any more
const QUEUE_HIGH: usize = 256 * 1024;
const LINE_MAX: usize = 256 * 1024;
const HANDSHAKE_LIMIT: Duration = Duration::from_secs(10);

const IPPROTO_TCP: i32 = 6;
const TCP_NODELAY: i32 = 1; // Linux, Windows, macOS

const PRIORITY: glib::Priority = glib::Priority::DEFAULT;

/// stdout or stderr of the command
#[derive(Default)]
struct Output {
    reading: bool,
    ended: bool,
    total: u64, // for the trace, as State.stdin_total
}

#[derive(Default)]
struct State {
    // Handshake
    timeout: Option<Timer>,
    line: u32,
    refusal: Option<&'static str>,
    grant: Option<Grant>,
    size: (c_int, c_int), // rows, columns

    channel: Option<Rc<SshChannel>>,
    outputs: [Output; 2], // stdout, stderr
    exit: Option<c_int>,
    stdin_total: u64,
    stdin_closed: bool,

    // Channel -> socket
    queue: VecDeque<Vec<u8>>,
    queued: usize, // bytes, those being written too
    writing: bool,

    // The end
    failed: bool,            // the channel is lost: no exit status
    close_after_drain: bool, // once the queue is written
    draining_exit: bool,     // it ends with the exit status
    fin_sent: bool,
    peer_eof: bool,
    closing: bool,
}

pub(super) struct Conn {
    id: u64,
    server: Rc<Server>,
    sock: gio::SocketConnection,
    input: gio::DataInputStream,
    cancel: gio::Cancellable,
    st: RefCell<State>,
}

impl Drop for Conn {
    fn drop(&mut self) {
        let _ = self.sock.close(gio::Cancellable::NONE);
        self.server.live.set(self.server.live.get() - 1); // the server looks after each event
    }
}

/// Serve a new connection
pub(super) fn accept(server: &Rc<Server>, sock: &gio::SocketConnection) {
    let _ = sock.socket().set_option(IPPROTO_TCP, TCP_NODELAY, 1);
    let input = gio::DataInputStream::new(&sock.input_stream());
    input.set_newline_type(gio::DataStreamNewlineType::Lf);
    let id = server.next_id.replace(server.next_id.get() + 1);
    let timeout = server.events.timer(HANDSHAKE_LIMIT, false, move || Event::HandshakeTimeout(id));
    let st = State { timeout: Some(timeout), ..State::default() };
    let conn = Rc::new(Conn {
        id,
        server: Rc::clone(server),
        sock: sock.clone(),
        input,
        cancel: gio::Cancellable::new(),
        st: RefCell::new(st),
    });
    server.live.set(server.live.get() + 1);
    server.conns.borrow_mut().insert(id, Rc::clone(&conn));
    conn.read_line();
}

fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(HEADER + payload.len());
    buf.push(kind);
    buf.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    buf.extend_from_slice(payload);
    buf
}

/// "<rows> <cols>", both 0..65535
fn parse_size(line: &[u8]) -> Option<(c_int, c_int)> {
    let number = |digits: &str| -> Option<c_int> {
        let all_digits = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
        digits.parse().ok().filter(|n| all_digits && *n <= 65535)
    };
    let (rows, cols) = std::str::from_utf8(line).ok()?.split_once(' ')?;
    Some((number(rows)?, number(cols)?))
}

impl Conn {
    fn id_text(&self) -> String {
        self.st.borrow().grant.as_ref().map_or_else(|| "-".to_owned(), |g| g.id.clone())
    }

    fn is_closing(&self) -> bool {
        self.st.borrow().closing
    }

    fn channel(&self) -> Option<Rc<SshChannel>> {
        self.st.borrow().channel.clone()
    }

    /// End the connection; its calls in flight still answer, to nobody
    pub(super) fn abort(&self, graceful: bool) {
        if std::mem::replace(&mut self.st.borrow_mut().closing, true) {
            return;
        }
        let timeout = self.st.borrow_mut().timeout.take();
        drop(timeout);
        let ours = self.server.conns.borrow_mut().remove(&self.id);
        if let Some(ch) = self.channel() {
            ch.force_close();
        }
        let _ = self.sock.socket().shutdown(!graceful, true);
        self.cancel.cancel();
        drop(ours); // the caller has its own
    }

    // --- Channel -> socket

    fn send(self: &Rc<Self>, bytes: Vec<u8>) {
        {
            let mut st = self.st.borrow_mut();
            st.queued += bytes.len();
            st.queue.push_back(bytes);
        }
        self.write_next();
    }

    fn write_next(self: &Rc<Self>) {
        let next = {
            let mut st = self.st.borrow_mut();
            if st.writing || st.closing {
                return;
            }
            let next = st.queue.pop_front();
            st.writing = next.is_some();
            next
        };
        let Some(bytes) = next else {
            self.queue_drained();
            return;
        };
        let me = Rc::clone(self);
        self.sock.output_stream().write_all_async(bytes, PRIORITY, Some(&self.cancel), move |res| {
            let (bytes, error) = match res {
                Ok((bytes, _, error)) => (bytes, error),
                Err((bytes, error)) => (bytes, Some(error)),
            };
            me.written(bytes.len(), error);
        });
    }

    fn written(self: &Rc<Self>, len: usize, error: Option<glib::Error>) {
        {
            let mut st = self.st.borrow_mut();
            st.writing = false;
            st.queued = st.queued.saturating_sub(len);
        }
        if let Some(e) = error {
            if !e.matches(gio::IOErrorEnum::Cancelled) {
                trace(&format!("relay: socket write failed id={}: {}", self.id_text(), e.message()));
            }
            self.abort(false);
            return;
        }
        self.write_next();
        self.read_channel();
    }

    /// Everything is written: end when it was the last
    fn queue_drained(&self) {
        let (draining_exit, fin_sent) = {
            let mut st = self.st.borrow_mut();
            if !st.close_after_drain {
                return;
            }
            let waits = st.draining_exit && !st.peer_eof;
            (waits, waits && std::mem::replace(&mut st.fin_sent, true))
        };
        if !draining_exit {
            self.abort(true);
        } else if !fin_sent {
            // the helper closes its side once it has read the exit status
            if let Some(ch) = self.channel() {
                ch.force_close();
            }
            let _ = self.sock.socket().shutdown(false, true);
        }
    }

    fn refuse(self: &Rc<Self>, message: &str) {
        {
            let mut st = self.st.borrow_mut();
            if st.closing || st.close_after_drain {
                return;
            }
            st.timeout = None;
            st.close_after_drain = true;
        }
        self.send(format!("ERR {}\n", message.replace(['\r', '\n'], " ")).into_bytes());
    }

    /// Send the exit status once it is known and both outputs ended
    fn finish_exit(self: &Rc<Self>) {
        let status = {
            let mut st = self.st.borrow_mut();
            if st.closing || st.failed || st.close_after_drain || !st.outputs.iter().all(|o| o.ended) {
                return;
            }
            let Some(status) = st.exit else { return };
            st.draining_exit = true;
            st.close_after_drain = true;
            status
        };
        let id = self.id_text();
        {
            let st = self.st.borrow();
            trace(&format!(
                "relay: channel exit id={id} status={status} stdout={} stderr={} stdin={}{}",
                st.outputs[0].total,
                st.outputs[1].total,
                st.stdin_total,
                if st.stdin_closed { " (stdin ended)" } else { "" }
            ));
        }
        self.send(frame(b'X', &status.to_be_bytes()));
    }

    /// The link is lost: close without an exit status
    fn channel_failed(&self) {
        self.st.borrow_mut().failed = true;
        self.abort(false);
    }

    /// Read both outputs, unless the socket is late: this channel only waits
    fn read_channel(self: &Rc<Self>) {
        for i in [0, 1] {
            let ch = {
                let mut st = self.st.borrow_mut();
                if st.closing || st.failed || st.queued >= QUEUE_HIGH {
                    return;
                }
                let Some(ch) = st.channel.clone() else { return };
                let out = &mut st.outputs[i];
                if out.ended || std::mem::replace(&mut out.reading, true) {
                    continue;
                }
                ch
            };
            let stream = if i == 0 { ch.stdout() } else { ch.stderr() };
            let me = Rc::clone(self);
            stream.read_async(vec![0u8; FRAME_MAX], PRIORITY, Some(&self.cancel), move |res| {
                me.channel_read(i, res.map(|(buf, n)| frame(b"OR"[i], &buf[..n])).map_err(|(_, e)| e));
            });
        }
    }

    /// A frame of output i (empty: its end)
    fn channel_read(self: &Rc<Self>, i: usize, res: Result<Vec<u8>, glib::Error>) {
        let len = {
            let mut st = self.st.borrow_mut();
            let out = &mut st.outputs[i];
            out.reading = false;
            let len = res.as_ref().map_or(0, |f| f.len() - HEADER);
            out.total += len as u64;
            out.ended = res.is_ok() && len == 0;
            len
        };
        if self.is_closing() {
            return;
        }
        match res {
            Ok(frame) if len > 0 => {
                self.send(frame);
                self.read_channel();
            }
            Ok(_) => self.finish_exit(),
            Err(e) => {
                if !e.matches(gio::IOErrorEnum::Cancelled) {
                    trace(&format!("relay: channel read error id={}: {}", self.id_text(), e.message()));
                }
                self.channel_failed();
            }
        }
    }

    pub(super) fn channel_exited(self: &Rc<Self>, status: Result<c_int, glib::Error>) {
        match status {
            Ok(status) => {
                self.st.borrow_mut().exit = Some(status);
                self.finish_exit();
            }
            Err(e) => {
                trace(&format!("relay: channel wait_exit error id={}: {}", self.id_text(), e.message()));
                self.channel_failed();
            }
        }
    }

    // --- Socket -> channel

    /// Read exactly len bytes; None when the socket ended before
    fn read_exactly(self: &Rc<Self>, len: usize, done: impl FnOnce(&Rc<Self>, Option<Vec<u8>>) + 'static) {
        let me = Rc::clone(self);
        self.input.read_all_async(vec![0u8; len], PRIORITY, Some(&self.cancel), move |res| {
            let bytes = match res {
                Ok((buf, n, None)) if n == buf.len() => Some(buf),
                _ => None,
            };
            done(&me, bytes.filter(|_| !me.is_closing()));
        });
    }

    fn next_frame(self: &Rc<Self>) {
        {
            let st = self.st.borrow();
            if st.closing || (st.close_after_drain && !st.draining_exit) {
                return;
            }
        }
        self.read_exactly(HEADER, |me, header| match header {
            Some(h) => me.frame_header(h[0], u32::from_be_bytes([h[1], h[2], h[3], h[4]]) as usize),
            None => {
                // The relay exited or closed the socket: finish if the end was
                // already sent, or when nothing is left to send
                let (draining, fin_sent) = {
                    let mut st = me.st.borrow_mut();
                    st.peer_eof = true;
                    (st.close_after_drain, st.fin_sent)
                };
                if !draining || fin_sent {
                    me.abort(fin_sent);
                }
            }
        });
    }

    fn frame_header(self: &Rc<Self>, kind: u8, len: usize) {
        let valid = match kind {
            b'I' => len <= FRAME_MAX,
            b'E' => len == 0,
            b'W' => len == 4,
            _ => false,
        };
        if !valid {
            trace(&format!("relay: bad frame id={} type=0x{kind:02x} len={len}", self.id_text()));
            self.abort(false);
        } else if len == 0 {
            self.frame(kind, Vec::new());
        } else {
            self.read_exactly(len, move |me, body| match body {
                Some(body) => me.frame(kind, body),
                None => me.abort(false),
            });
        }
    }

    fn frame(self: &Rc<Self>, kind: u8, body: Vec<u8>) {
        let (ignored, tty, stdin_closed) = {
            let st = self.st.borrow();
            (st.draining_exit, st.grant.as_ref().is_some_and(|g| g.tty), st.stdin_closed)
        };
        let Some(ch) = self.channel().filter(|_| !ignored) else {
            self.next_frame();
            return;
        };
        match kind {
            b'W' => {
                if let ([r1, r0, c1, c0], true) = (&body[..], tty) {
                    let (rows, cols) = (u16::from_be_bytes([*r1, *r0]), u16::from_be_bytes([*c1, *c0]));
                    ch.resize_pty(PtySize { cols: cols.into(), rows: rows.into() });
                    // 0: nothing
                }
                self.next_frame();
            }
            b'E' if !stdin_closed => {
                self.st.borrow_mut().stdin_closed = true;
                let me = Rc::clone(self);
                ch.stdin().close_async(PRIORITY, Some(&self.cancel), move |_| me.next_frame());
            }
            b'I' if !stdin_closed && !body.is_empty() => {
                self.st.borrow_mut().stdin_total += body.len() as u64;
                let me = Rc::clone(self);
                ch.stdin().write_all_async(body, PRIORITY, Some(&self.cancel), move |res| {
                    me.channel_written(match res {
                        Ok((_, _, error)) => error,
                        Err((_, error)) => Some(error),
                    });
                });
            }
            _ => self.next_frame(),
        }
    }

    fn channel_written(self: &Rc<Self>, error: Option<glib::Error>) {
        if self.is_closing() {
            return;
        }
        if let Some(e) = error {
            // G_IO_ERROR_CONNECTION_CLOSED is G_IO_ERROR_BROKEN_PIPE
            if e.matches(gio::IOErrorEnum::BrokenPipe) {
                self.channel_failed();
                return;
            }
            // The command closed its stdin early: its outputs and exit status
            // are still to come
            self.st.borrow_mut().stdin_closed = true;
        }
        self.next_frame();
    }

    // --- Handshake

    fn read_line(self: &Rc<Self>) {
        let me = Rc::clone(self);
        read_line_bounded(&self.input, LINE_MAX, Some(&self.cancel), move |res| {
            if me.is_closing() {
                return;
            }
            match res {
                Ok(Some(mut line)) => {
                    me.handshake_line(&line);
                    wipe(&mut line); // the ticket
                }
                Err(e) if e.matches(gio::IOErrorEnum::MessageTooLarge) => me.refuse("handshake line too long"),
                _ => {
                    let refusal = me.st.borrow().refusal;
                    match refusal {
                        Some(message) => me.refuse(message),
                        None => me.abort(false),
                    }
                }
            }
        });
    }

    fn handshake_line(self: &Rc<Self>, line: &[u8]) {
        if line.len() > LINE_MAX {
            self.refuse("handshake line too long");
            return;
        }
        let line = until_nul(line);
        let (number, refusal) = {
            let mut st = self.st.borrow_mut();
            st.line += 1;
            (st.line, st.refusal)
        };
        match number {
            1 => {
                if line != PROTOCOL {
                    self.refuse("unsupported protocol");
                    return;
                }
            }
            2 => {
                let grant = consume_ticket(line);
                let mut st = self.st.borrow_mut();
                // told after the last line, as every refusal from here on
                st.refusal = grant.is_none().then_some("invalid ticket");
                st.grant = grant;
            }
            3 => {
                if refusal.is_none() {
                    let size = parse_size(line);
                    let mut st = self.st.borrow_mut();
                    st.refusal = size.is_none().then_some("invalid window size");
                    st.size = size.unwrap_or_default();
                }
            }
            _ => {
                match refusal {
                    Some(message) => self.refuse(message),
                    None => self.open_channel(line),
                }
                return;
            }
        }
        self.read_line();
    }

    /// Line 4: the command (g_strescape()d so that multi-line scripts such as
    /// ipynb_bridge.py pass intact), empty for a login shell
    fn open_channel(&self, line: &[u8]) {
        let command = cstring(&strcompress(line));
        let kind = if command.is_empty() { ChannelKind::Shell } else { ChannelKind::Exec(command) };
        let (link, size) = {
            let st = self.st.borrow();
            let Some(grant) = &st.grant else { return };
            let (rows, cols) = st.size;
            let size = PtySize { cols: if cols > 0 { cols } else { 80 }, rows: if rows > 0 { rows } else { 24 } };
            (grant.link.clone(), grant.tty.then_some(size))
        };
        let (events, id) = (Arc::clone(&self.server.events), self.id);
        link.open_channel_async(kind, size, Some(&self.cancel), move |channel| {
            let _ = events.push(Event::Opened(id, channel));
        });
    }

    pub(super) fn channel_opened(self: &Rc<Self>, channel: Result<SshChannel, glib::Error>) {
        let id = self.id_text();
        let channel = match channel {
            Ok(channel) => channel,
            Err(e) => {
                trace(&format!("relay: channel open failed id={id}: {}", e.message()));
                self.refuse(e.message());
                return;
            }
        };
        let tty = {
            let mut st = self.st.borrow_mut();
            st.timeout = None;
            st.grant.as_ref().is_some_and(|g| g.tty)
        };
        trace(&format!("relay: channel open id={id} tty={}", tty as i32));
        let (events, conn) = (Arc::clone(&self.server.events), self.id);
        channel.wait_exit_async(Some(&self.cancel), move |status| {
            let _ = events.push(Event::Exited(conn, status));
        });
        self.st.borrow_mut().channel = Some(Rc::new(channel));
        self.send(if tty { b"OK tty\n".to_vec() } else { b"OK\n".to_vec() });
        self.read_channel();
        self.next_frame();
    }

    pub(super) fn handshake_timeout(&self) {
        if self.channel().is_none() {
            trace(&format!("relay: handshake timeout id={}", self.id_text()));
            self.abort(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse_size;

    #[test]
    fn sizes() {
        assert_eq!(parse_size(b"24 80"), Some((24, 80)));
        assert_eq!(parse_size(b"0 65535"), Some((0, 65535)));
        for bad in [
            &b""[..],
            b"24",
            b"24 ",
            b" 24 80",
            b"24  80",
            b"24 80 ",
            b"+1 2",
            b"-1 2",
            b"1 65536",
            b"1 99999999999999999999",
        ] {
            assert_eq!(parse_size(bad), None);
        }
    }
}
