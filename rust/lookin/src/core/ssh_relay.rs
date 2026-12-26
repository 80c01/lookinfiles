//! Loopback TCP relay between a child process (Jupyter kernel, language
//! server, terminal) and an SSH channel on an existing SshLink
//! (core/ssh_relay.rs): the server side, on a thread of its own that owns
//! its connections; the other threads and the links send it events. This
//! file: the single-use tickets, the relay command lines and the server;
//! ssh_relay_conn.rs: one connection (handshake, frames, flow control). The
//! helper side is ssh_relay_helper.rs.
#![forbid(unsafe_code)]

use super::event_queue::{EventQueue, Timer};
use super::ssh_channel::SshChannel;
use super::ssh_lib::{random, wipe, Secret};
use super::ssh_link::{trace, SshLink};
use crate::glib::{path_bytes, path_from_bytes};
use gtk4::gio::{self, prelude::*};
use gtk4::glib;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_int;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const TICKET_DEFAULT_TTL: Duration = Duration::from_secs(60);
const TICKET_SWEEP: Duration = Duration::from_secs(5);
/// How long a stopped server waits for its connections to end
const STOP_LIMIT: Duration = Duration::from_secs(2);

// ---------------------------------------------------------------------------
// The tickets (any thread)
// ---------------------------------------------------------------------------

/// Constant-time comparison (same pattern as ssh_askpass)
fn same_secret(a: &[u8], b: &[u8]) -> bool {
    let mut diff = (a.len() != b.len()) as u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

/// `<runtime>/relay`, created 0700, or None when no private runtime dir exists
fn relay_dir() -> Option<PathBuf> {
    let dir = super::app_paths::app_runtime_path()?.join("relay");
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&dir).ok()?;
    Some(dir)
}

/// 128 random bits as 32 lowercase hex digits
fn new_secret() -> Secret {
    let mut bytes = [0u8; 16];
    let ok = random(&mut bytes);
    #[cfg(unix)]
    let ok = ok || {
        use std::io::Read;
        std::fs::File::open("/dev/urandom").is_ok_and(|mut f| f.read_exact(&mut bytes).is_ok())
    };
    if !ok {
        for b in bytes.iter_mut() {
            *b = glib::random_int_range(0, 256) as u8;
        }
    }
    let mut hex = [0u8; 32];
    for (pair, b) in hex.chunks_exact_mut(2).zip(bytes) {
        pair[0] = b"0123456789abcdef"[usize::from(b >> 4)];
        pair[1] = b"0123456789abcdef"[usize::from(b & 0x0f)];
    }
    let secret = Secret::new(&hex);
    wipe(&mut bytes);
    wipe(&mut hex);
    secret
}

/// The right to open one channel, given to a helper through a private file
struct Ticket {
    id: String,
    secret: Secret,
    path: PathBuf, // removed with the ticket
    link: SshLink,
    tty: bool,
    expires: Instant,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// A server that runs
struct Running {
    port: u16,
    events: Arc<EventQueue<Event>>,
    thread: std::thread::JoinHandle<()>,
}

struct State {
    program: Option<Vec<u8>>,
    ticket_ttl: Option<Duration>, // None: TICKET_DEFAULT_TTL
    ticket_seq: u64,
    tickets: Vec<Ticket>,
    server: Option<Running>,
}

static STATE: Mutex<State> =
    Mutex::new(State { program: None, ticket_ttl: None, ticket_seq: 0, tickets: Vec::new(), server: None });

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn sweep_expired_tickets() {
    let now = Instant::now();
    state().tickets.retain(|t| {
        let live = now < t.expires;
        if !live {
            trace(&format!("relay: ticket expired id={}", t.id));
        }
        live
    });
}

/// What a valid ticket opens
struct Grant {
    link: SshLink,
    tty: bool,
    id: String,
}

/// Constant-time ticket lookup; consumes the ticket and deletes its file
fn consume_ticket(candidate: &[u8]) -> Option<Grant> {
    if candidate.is_empty() {
        return None;
    }
    let mut st = state();
    let mut found = None;
    // Always compare every ticket so timing does not reveal matches
    for (i, t) in st.tickets.iter().enumerate() {
        if same_secret(candidate, t.secret.as_bytes()) {
            found = Some(i);
        }
    }
    let t = st.tickets.swap_remove(found?); // single-use; its file goes with it
    drop(st);
    let expired = Instant::now() >= t.expires;
    if expired || !t.link.is_up() {
        trace(&format!("relay: ticket rejected id={} expired={}", t.id, expired as i32));
        return None;
    }
    Some(Grant { link: t.link.clone(), tty: t.tty, id: t.id.clone() })
}

/// The program the relay command lines run (None: no relay)
pub fn ssh_relay_set_program(program: Option<&[u8]>) {
    state().program = program.filter(|p| !p.is_empty()).map(<[u8]>::to_vec);
}

/// How long the next tickets are valid (0: the default)
pub fn ssh_relay_set_ticket_ttl_ms(ttl_ms: u32) {
    state().ticket_ttl = (ttl_ms > 0).then(|| Duration::from_millis(ttl_ms.into()));
}

/// The port of the server, 0 when it does not run
pub fn ssh_relay_port() -> u16 {
    state().server.as_ref().map_or(0, |s| s.port)
}

/// Create the ticket file 0600, new (O_EXCL), retrying the id on collision:
/// (id, path)
fn write_ticket_file(dir: &Path, secret: &Secret) -> Option<(String, PathBuf)> {
    use std::io::Write;
    for _ in 0..8 {
        let seq = {
            let mut st = state();
            st.ticket_seq += 1;
            st.ticket_seq
        };
        let id = format!("{}-{seq}", std::process::id());
        let path = dir.join(&id);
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
        let ok = f.write_all(secret.as_bytes()).and_then(|()| f.write_all(b"\n")).is_ok();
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
fn relay_program_for(main_program: Vec<u8>, tty: bool) -> Option<Vec<u8>> {
    if !cfg!(windows) || !tty {
        return Some(main_program);
    }
    let helper = path_from_bytes(&main_program).with_file_name("lookinfiles-relay.exe");
    if helper.is_file() {
        return Some(path_bytes(&helper).into_owned());
    }
    trace(&format!("relay: console helper not found: {}", helper.display()));
    None
}

impl SshLink {
    /// The words of the command reaching link through the relay (tty: for a
    /// terminal), None when the link or the relay is not up
    pub fn relay_argv(&self, tty: bool) -> Option<Vec<Vec<u8>>> {
        if !self.is_up() {
            return None;
        }
        let (port, program, ttl) = {
            let st = state();
            (st.server.as_ref()?.port, st.program.clone()?, st.ticket_ttl.unwrap_or(TICKET_DEFAULT_TTL))
        };
        let program = relay_program_for(program, tty)?;
        let dir = relay_dir()?;
        let secret = new_secret();
        let (id, path) = write_ticket_file(&dir, &secret)?;
        let ticket = Ticket { id: id.clone(), secret, path, link: self.clone(), tty, expires: Instant::now() + ttl };
        {
            let mut st = state();
            if st.server.is_none() {
                drop(st);
                return None; // stopped meanwhile: the ticket goes, with its file
            }
            st.tickets.push(ticket);
        }
        let base = String::from_utf8_lossy(crate::glib::basename(&program)).into_owned();
        trace(&format!("relay: issued ticket id={id} port={port} tty={} helper={base}", tty as i32));
        Some(vec![program, b"--ssh-channel".to_vec(), port.to_string().into_bytes(), id.into_bytes()])
    }
}

// ---------------------------------------------------------------------------
// The server
// ---------------------------------------------------------------------------

/// What reaches the relay thread (a number: the connection's)
enum Event {
    Sweep,
    HandshakeTimeout(u64),
    Opened(u64, Result<SshChannel, glib::Error>),
    Exited(u64, Result<c_int, glib::Error>),
    Stop,
    StopTimeout,
}

/// The state of the relay thread
struct Server {
    events: Arc<EventQueue<Event>>,
    /// the open connections
    conns: RefCell<HashMap<u64, Rc<conn::Conn>>>,
    /// how many exist, those whose last calls are ending too
    live: Cell<u32>,
    next_id: Cell<u64>,
}

impl Server {
    fn conn(&self, id: u64) -> Option<Rc<conn::Conn>> {
        self.conns.borrow().get(&id).cloned()
    }

    /// Serve until stopped
    fn run(self: &Rc<Self>, service: gio::SocketService) {
        let mut service = Some(service);
        let mut sweep = Some(self.events.timer(TICKET_SWEEP, true, || Event::Sweep));
        let mut stop_timer: Option<Timer> = None;
        let mut expired = false;
        while !(expired || (service.is_none() && self.live.get() == 0)) {
            for event in self.events.wait() {
                match event {
                    Event::Sweep => sweep_expired_tickets(),
                    Event::HandshakeTimeout(id) => {
                        if let Some(c) = self.conn(id) {
                            c.handshake_timeout();
                        }
                    }
                    // gone: the channel is dropped, hence closed
                    Event::Opened(id, channel) => {
                        if let Some(c) = self.conn(id) {
                            c.channel_opened(channel);
                        }
                    }
                    Event::Exited(id, status) => {
                        if let Some(c) = self.conn(id) {
                            c.channel_exited(status);
                        }
                    }
                    Event::Stop => {
                        sweep = None;
                        if let Some(s) = service.take() {
                            s.stop();
                            s.close();
                        }
                        let conns: Vec<_> = self.conns.borrow().values().cloned().collect();
                        for c in conns {
                            c.abort(false);
                        }
                        stop_timer = Some(self.events.timer(STOP_LIMIT, false, || Event::StopTimeout));
                    }
                    Event::StopTimeout => expired = true,
                }
            }
        }
        drop((sweep, stop_timer));
    }
}

/// Listen on 127.0.0.1, on a port the system chooses
fn listen() -> Result<(gio::SocketService, u16), glib::Error> {
    let service = gio::SocketService::new();
    let any = gio::InetSocketAddress::new(&gio::InetAddress::new_loopback(gio::SocketFamily::Ipv4), 0);
    let bound = service.add_address(&any, gio::SocketType::Stream, gio::SocketProtocol::Tcp, None::<&glib::Object>)?;
    let port = bound.downcast_ref::<gio::InetSocketAddress>().map_or(0, InetSocketAddressExt::port);
    Ok((service, port))
}

/// The relay thread: listen, tell the port (or the error), serve until stopped
fn relay_thread(events: Arc<EventQueue<Event>>, started: mpsc::Sender<Result<u16, glib::Error>>) {
    let ctx = events.context().clone();
    let _ = ctx.with_thread_default(|| {
        let (service, port) = match listen() {
            Ok(s) => s,
            Err(e) => {
                let _ = started.send(Err(e));
                return;
            }
        };
        let server = Rc::new(Server {
            events: Arc::clone(&events),
            conns: RefCell::default(),
            live: Cell::new(0),
            next_id: Cell::new(1),
        });
        let accepting = Rc::clone(&server);
        service.connect_incoming(move |_, sock, _| {
            conn::accept(&accepting, sock);
            true
        });
        service.start();
        trace(&format!("relay: listening on 127.0.0.1:{port}"));
        let _ = started.send(Ok(port));
        server.run(service);
        drop(events.close());
        trace("relay: stopped");
    });
}

/// Start the server unless it runs
pub fn ssh_relay_serve() -> Result<(), glib::Error> {
    let mut st = state();
    if st.server.is_some() {
        return Ok(());
    }
    let events = Arc::<EventQueue<Event>>::default();
    let theirs = Arc::clone(&events);
    let (tx, rx) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("ssh-relay".into())
        .spawn(move || relay_thread(theirs, tx))
        .expect("ssh_relay: cannot create the relay thread");
    match rx.recv() {
        Ok(Ok(port)) => {
            st.server = Some(Running { port, events, thread });
            Ok(())
        }
        failed => {
            let _ = thread.join();
            Err(failed
                .ok()
                .and_then(Result::err)
                .unwrap_or_else(|| glib::Error::new(gio::IOErrorEnum::Failed, "cannot use a main context")))
        }
    }
}

/// Stop the server, its connections and tickets
pub fn ssh_relay_stop() {
    let (server, tickets) = {
        let mut st = state();
        (st.server.take(), std::mem::take(&mut st.tickets))
    };
    drop(tickets); // outside the lock: files, links
    if let Some(s) = server {
        let _ = s.events.push(Event::Stop);
        let _ = s.thread.join();
    }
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
