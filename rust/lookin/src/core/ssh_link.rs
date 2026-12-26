//! One shared non-blocking libssh connection per remote machine
//! (core/ssh_link.rs). SshLink, shared by any threads, only sends events to
//! the thread of the link, which owns the libssh session and every state
//! that goes with it (LinkThread): libssh is never called elsewhere, as its
//! types cannot leave their thread (ssh_lib.rs). This file: the registry,
//! the public calls, the thread with its socket watch, its prompts, its
//! keep-alive and its channels; ssh_link_auth.rs: connecting, the host key
//! check and the authentication.
#![forbid(unsafe_code)]

use super::async_stream::Reply;
use super::event_queue::{EventQueue, Timer};
use super::ssh_channel::{
    connection_closed, io_error, ChannelCore, ChannelHost, ChannelKind, ChannelRequest, NewChannel, Opening, PtySize,
    SshChannel,
};
use super::ssh_lib::{Key, Poller, Secret, Session};
use super::ssh_target::SshTarget;
pub(crate) use super::ssh_trace::ssh_trace_sample;
use super::ssh_trace::{ssh_trace_bytes, ssh_trace_setup, ssh_trace_thread};
use super::ssh_watch::SocketWatch;
use crate::gettext::tr;
use gtk4::gio::{self, prelude::*};
use gtk4::glib;
use gtk4::glib::ffi::{G_IO_ERR, G_IO_HUP, G_IO_IN, G_IO_OUT};
use std::collections::HashMap;
use std::ffi::{c_int, c_uint, CStr, CString};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

pub(crate) const CONNECT_TIMEOUT_MS: u32 = 20000;
const KEEPALIVE_DEFAULT_MS: u32 = 15000;
const KEEPALIVE_MAX_MISSES: u32 = 3;
const RETRY_MS: u64 = 10; // while libssh has no socket yet

/// Write a trace line (ssh_trace.rs) when tracing is on
pub(crate) fn trace(text: &str) {
    ssh_trace_bytes(text.as_bytes());
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------------------
// The prompts
// ---------------------------------------------------------------------------

/// What a link asks or says
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AskKind {
    /// A password, passphrase or code
    Secret,
    /// Yes (any answer) or no
    Confirm,
    /// Nothing: a text to show
    Notice,
}

/// A question of a link; dropped without an answer, it is refused
pub struct SshLinkAsk {
    shared: Arc<Shared>,
    seq: u64,
    replied: bool,
}

impl SshLinkAsk {
    /// Answer (None: refused)
    pub fn reply(mut self, answer: Option<&[u8]>) {
        self.send(answer);
    }

    fn send(&mut self, answer: Option<&[u8]>) {
        if !std::mem::replace(&mut self.replied, true) {
            self.shared.send(Event::Answer(self.seq, answer.map(Secret::new)));
        }
    }
}

impl Drop for SshLinkAsk {
    fn drop(&mut self) {
        self.send(None);
    }
}

type AskFunc = Arc<dyn Fn(AskKind, &str, Option<SshLinkAsk>) + Send + Sync>;
/// Told once: Ok when the link is up, else why not
type ReadyFunc = Box<dyn FnOnce(Result<(), String>) + Send>;

/// Call f from the main loop
fn on_main(f: impl FnOnce() + Send + 'static) {
    let mut f = Some(f);
    glib::source::idle_add_full(glib::Priority::DEFAULT, move || {
        if let Some(f) = f.take() {
            f();
        }
        glib::ControlFlow::Break
    });
}

// ---------------------------------------------------------------------------
// What the threads share
// ---------------------------------------------------------------------------

/// What reaches the thread of a link
enum Event {
    /// The socket is ready
    Socket,
    ConnectTimeout,
    Retry,
    KeepAlive,
    /// The answer to the question of that number
    Answer(u64, Option<Secret>),
    Open(NewChannel),
    Channel(ChannelRequest),
    Close,
}

struct Shared {
    key: Vec<u8>,
    events: Arc<EventQueue<Event>>,
    up: AtomicBool,
    closing: AtomicBool,
    next_channel: AtomicU64,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Shared {
    /// Send an event to the thread; once it ended, answer what waits
    fn send(&self, event: Event) {
        match self.events.push(event) {
            Err(Event::Open(new)) => new.fail(&connection_closed()),
            Err(Event::Channel(request)) => request.answer_ended(),
            _ => {}
        }
    }

    fn is_closing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }

    fn is_up(&self) -> bool {
        self.up.load(Ordering::SeqCst) && !self.is_closing()
    }
}

impl ChannelHost for Shared {
    fn post(&self, request: ChannelRequest) {
        self.send(Event::Channel(request));
    }

    fn is_link_thread(&self) -> bool {
        self.events.is_owner()
    }
}

// ---------------------------------------------------------------------------
// The registry and the options
// ---------------------------------------------------------------------------

/// "user@host:port" -> the link that is up
static REGISTRY: Mutex<Option<HashMap<Vec<u8>, Weak<Shared>>>> = Mutex::new(None);

/// "user@host:port" of a target
fn target_key(t: &SshTarget) -> Vec<u8> {
    [t.user(), b"@", t.host(), format!(":{}", t.real_port()).as_bytes()].concat()
}

fn registry_insert(l: &Arc<Shared>) {
    let mut reg = lock(&REGISTRY);
    if !l.is_closing() {
        reg.get_or_insert_with(HashMap::new).insert(l.key.clone(), Arc::downgrade(l));
    }
}

fn registry_remove(l: &Arc<Shared>) {
    let mut reg = lock(&REGISTRY);
    if let Some(map) = reg.as_mut() {
        if map.get(&l.key).is_some_and(|w| std::ptr::eq(w.as_ptr(), Arc::as_ptr(l))) {
            map.remove(&l.key);
        }
    }
}

struct Options {
    config_file: Option<CString>,
    known_hosts: Option<CString>,
    try_agent: bool,
    try_default_keys: bool,
    keepalive_ms: u32,
}

static OPTIONS: Mutex<Options> = Mutex::new(Options {
    config_file: None,
    known_hosts: None,
    try_agent: true,
    try_default_keys: true,
    keepalive_ms: KEEPALIVE_DEFAULT_MS,
});

/// For the tests: the configuration file ("": none) and the known_hosts
/// file (None: the user's), whether to try the agent and the keys of ~/.ssh
pub fn ssh_link_set_test_options(
    config_file: Option<&CStr>,
    known_hosts: Option<&CStr>,
    try_agent: bool,
    try_default_keys: bool,
) {
    let mut o = lock(&OPTIONS);
    o.config_file = config_file.map(CStr::to_owned);
    o.known_hosts = known_hosts.map(CStr::to_owned);
    o.try_agent = try_agent;
    o.try_default_keys = try_default_keys;
}

/// The time between two keep-alives of the next links (0: the default)
pub fn ssh_link_set_keepalive_ms(interval_ms: u32) {
    lock(&OPTIONS).keepalive_ms = if interval_ms > 0 { interval_ms } else { KEEPALIVE_DEFAULT_MS };
}

static ENABLED_CHOICE: AtomicI32 = AtomicI32::new(-1); // ssh_link_set_enabled(); -1: the default

/// Use libssh (1), the ssh program (0), or the default of the system (-1)
pub fn ssh_link_set_enabled(choice: c_int) {
    ENABLED_CHOICE.store(choice, Ordering::SeqCst);
}

/// Whether the machines are reached through links
pub fn ssh_link_enabled() -> bool {
    // the variable wins over the choice
    if let Some(e) = std::env::var_os("LOOKINFILES_SSH_LIBSSH").filter(|e| !e.is_empty()) {
        return e != "0";
    }
    let choice = ENABLED_CHOICE.load(Ordering::SeqCst);
    if cfg!(windows) {
        choice != 0
    } else {
        choice > 0
    }
}

// ---------------------------------------------------------------------------
// SshLink
// ---------------------------------------------------------------------------

/// A connection to a machine, shared by its clones (any thread). It lives
/// until close(), or until it is lost.
#[derive(Clone)]
pub struct SshLink(Arc<Shared>);

impl PartialEq for SshLink {
    /// Whether they are the same connection
    fn eq(&self, other: &SshLink) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

fn not_open() -> glib::Error {
    io_error(gio::IOErrorEnum::NotConnected, &tr("the SSH connection to the machine is not open"))
}

impl SshLink {
    /// Connect to a machine. `ask` gets the questions (and the notices,
    /// without an SshLinkAsk), then `ready` the outcome, both from the main
    /// loop and never once the link is closed. None without a host.
    pub fn connect(
        target: &SshTarget,
        ask: Option<AskFunc>,
        ready: impl FnOnce(Result<(), String>) + Send + 'static,
    ) -> Option<SshLink> {
        if target.host().is_empty() {
            return None;
        }
        ssh_trace_setup();
        super::ssh_lib::init();
        let shared = Arc::new(Shared {
            key: target_key(target),
            events: Arc::default(),
            up: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            next_channel: AtomicU64::new(1),
            thread: Mutex::new(None),
        });
        let (theirs, target) = (Arc::clone(&shared), target.clone());
        let handle = std::thread::Builder::new()
            .name("ssh-link".into())
            .spawn(move || LinkThread::new(theirs, target, ask, Box::new(ready)).run())
            .expect("ssh_link: cannot create the link thread");
        *lock(&shared.thread) = Some(handle);
        Some(SshLink(shared))
    }

    /// The machine's link when it is up
    pub fn lookup(target: &SshTarget) -> Option<SshLink> {
        if target.host().is_empty() {
            return None;
        }
        let found = lock(&REGISTRY).as_ref().and_then(|m| m.get(&target_key(target)))?.upgrade()?;
        found.is_up().then_some(SshLink(found))
    }

    pub fn is_up(&self) -> bool {
        self.0.is_up()
    }

    /// Close it and wait for its thread: it leaves the registry at once
    pub fn close(&self) {
        let l = &self.0;
        l.up.store(false, Ordering::SeqCst);
        let first = !l.closing.swap(true, Ordering::SeqCst);
        registry_remove(l);
        if first {
            l.send(Event::Close);
        }
        if l.events.is_owner() {
            return; // the thread does not wait for itself
        }
        let handle = lock(&l.thread).take();
        if let Some(h) = handle {
            let _ = h.join();
        }
    }

    fn new_channel(
        &self,
        kind: ChannelKind,
        size: Option<PtySize>,
        opened: impl FnOnce(SshChannel) -> Option<Opening>,
    ) {
        let id = self.0.next_channel.fetch_add(1, Ordering::SeqCst);
        // the channel goes to `opened`, which may keep it in the reply
        let host: Arc<dyn ChannelHost> = Arc::clone(&self.0) as Arc<dyn ChannelHost>;
        let (channel, mut new) = SshChannel::new(host, id, kind, size);
        new.set_opened(opened(channel));
        self.0.send(Event::Open(new));
    }

    /// A channel at once: its streams wait for it to open (any thread)
    pub fn open_channel(&self, kind: ChannelKind, size: Option<PtySize>) -> Result<SshChannel, glib::Error> {
        if !self.is_up() {
            return Err(not_open());
        }
        let mut opened = None;
        self.new_channel(kind, size, |channel| {
            opened = Some(channel);
            None
        });
        opened.ok_or_else(not_open)
    }

    /// Open a channel and give it to `done`, called by the thread of the
    /// link (or at once by this one): it must not block
    pub fn open_channel_async(
        &self,
        kind: ChannelKind,
        size: Option<PtySize>,
        cancel: Option<&gio::Cancellable>,
        done: impl FnOnce(Result<SshChannel, glib::Error>) + Send + 'static,
    ) {
        if let Some(Err(e)) = cancel.map(|c| c.set_error_if_cancelled()) {
            done(Err(e));
            return;
        }
        if !self.is_up() {
            done(Err(not_open()));
            return;
        }
        let cancel = cancel.cloned();
        self.new_channel(kind, size, |channel| {
            Some(Opening { cancel, reply: Reply::new(move |r: Result<(), glib::Error>| done(r.map(|()| channel))) })
        });
    }

    /// Open a channel and wait for it (a worker thread)
    pub fn open_channel_sync(
        &self,
        kind: ChannelKind,
        size: Option<PtySize>,
        cancel: Option<&gio::Cancellable>,
    ) -> Result<SshChannel, glib::Error> {
        if glib::MainContext::default().is_owner() || self.0.events.is_owner() {
            return Err(glib::Error::new(
                gio::IOErrorEnum::WouldBlock,
                "an SSH channel opened in the main or link thread",
            ));
        }
        Reply::wait(|reply| self.open_channel_async(kind, size, cancel, move |r| reply.send(r)))
    }
}

// ---------------------------------------------------------------------------
// The thread
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
enum LinkState {
    Connecting,
    HostKey,
    Auth,
    WaitAsk,
    Ready,
    Closed,
}

/// The state of a link, owned by its thread
struct LinkThread {
    shared: Arc<Shared>,
    target: SshTarget,
    ask: Option<AskFunc>,
    ready: Option<ReadyFunc>,

    config_file: Option<CString>,
    known_hosts: Option<CString>,
    try_agent: bool,
    try_default_keys: bool,
    keepalive: Duration,

    state: LinkState,
    done: bool,
    login: auth::Login,

    // Dropped in this order: the channels and the poller before the session
    channels: Vec<ChannelCore>,
    poller: Option<Poller>,
    session: Option<Session>,

    watch: Option<SocketWatch>,
    watched: Option<i64>,
    condition: c_uint,
    connect_timer: Option<Timer>,
    retry_timer: Option<Timer>,
    keepalive_timer: Option<Timer>,

    keepalive_sent: bool,
    keepalive_misses: u32,
    keepalive_packets: u64,

    ask_seq: u64,
}

static SOCKET_READY_CALLS: AtomicU32 = AtomicU32::new(0); // spinning shows as a fast count

impl LinkThread {
    fn new(shared: Arc<Shared>, target: SshTarget, ask: Option<AskFunc>, ready: ReadyFunc) -> LinkThread {
        let o = lock(&OPTIONS);
        LinkThread {
            shared,
            target,
            ask,
            ready: Some(ready),
            config_file: o.config_file.clone(),
            known_hosts: o.known_hosts.clone(),
            try_agent: o.try_agent,
            try_default_keys: o.try_default_keys,
            keepalive: Duration::from_millis(o.keepalive_ms.into()),
            state: LinkState::Connecting,
            done: false,
            login: auth::Login::default(),
            channels: Vec::new(),
            poller: None,
            session: None,
            watch: None,
            watched: None,
            condition: 0,
            connect_timer: None,
            retry_timer: None,
            keepalive_timer: None,
            keepalive_sent: false,
            keepalive_misses: 0,
            keepalive_packets: 0,
            ask_seq: 0,
        }
    }

    fn run(mut self) {
        let events = Arc::clone(&self.shared.events);
        let served = events.context().with_thread_default(|| {
            ssh_trace_thread();
            self.start();
            while !self.done {
                let batch = events.wait();
                self.handle(batch);
            }
            self.cleanup(None);
            let rest = events.close(); // nothing arrives any more: answer the last ones
            self.handle(rest);
        });
        if served.is_err() {
            self.fail(&tr("SSH connection failed"));
        }
    }

    /// Take the events, then serve the channels once for all of them
    fn handle(&mut self, events: Vec<Event>) {
        let mut pump = false;
        for event in events {
            match event {
                Event::Socket => {
                    self.trace_socket_ready();
                    match self.state {
                        LinkState::Connecting => self.drive_connect(),
                        LinkState::Auth => self.drive_auth(),
                        LinkState::Ready => pump = true,
                        _ => {}
                    }
                }
                Event::ConnectTimeout => {
                    if self.state == LinkState::Connecting {
                        self.fail(&tr("Timed out while connecting to the remote machine."));
                    }
                }
                Event::Retry => {
                    self.retry_timer = None;
                    self.drive_connect();
                }
                Event::KeepAlive => pump |= self.keep_alive(),
                Event::Answer(seq, answer) => {
                    if self.state == LinkState::WaitAsk && seq == self.ask_seq {
                        self.answered(answer);
                    }
                }
                Event::Open(new) => pump |= self.open(new),
                Event::Channel(request) => match self.channels.iter_mut().find(|c| c.id() == request.id) {
                    Some(core) => {
                        core.handle(request);
                        pump = true;
                    }
                    None => request.answer_ended(),
                },
                Event::Close => {
                    self.cleanup(None);
                    self.done = true;
                }
            }
        }
        if pump {
            self.pump_ready();
        }
    }

    /// A channel to open; whether it needs a pump
    fn open(&mut self, new: NewChannel) -> bool {
        let session = self.session.as_ref().filter(|s| self.state == LinkState::Ready && s.is_connected());
        match session.map(Session::channel) {
            None => new.fail(&not_open()),
            Some(None) => new.fail(&io_error(gio::IOErrorEnum::Failed, &tr("could not allocate an SSH channel"))),
            Some(Some(raw)) => {
                self.channels.push(ChannelCore::new(new, raw));
                return true;
            }
        }
        false
    }

    // --- The socket (level-triggered: ssh_watch.rs)

    fn drop_watch(&mut self) {
        self.watch = None;
        self.watched = None;
        self.condition = 0;
    }

    fn timer(&self, after: Duration, repeat: bool, event: fn() -> Event) -> Timer {
        self.shared.events.timer(after, repeat, event)
    }

    /// Watch the socket for what the session waits for
    fn update_watch(&mut self) {
        let Some(session) = self.session.as_ref().filter(|_| self.state != LinkState::Closed) else {
            self.drop_watch();
            self.retry_timer = None;
            return;
        };
        let Some(fd) = session.socket() else {
            self.drop_watch();
            if self.state == LinkState::Connecting && self.retry_timer.is_none() {
                self.retry_timer = Some(self.timer(Duration::from_millis(RETRY_MS), false, || Event::Retry));
            }
            return;
        };
        self.retry_timer = None;
        let mut cond = G_IO_IN | G_IO_HUP | G_IO_ERR;
        let (flags, received) = (session.poll_flags(), session.bytes_received());
        // Writable is asked for only when libssh has bytes to send, or while
        // the TCP connection is still being made (nothing received yet): a
        // connected socket is always writable, so asking more would spin
        let tcp_pending = self.state == LinkState::Connecting && flags == 0 && received == 0;
        if session.has_output() || tcp_pending {
            cond |= G_IO_OUT;
        }
        if self.watched != Some(fd) {
            self.drop_watch();
            self.watched = Some(fd);
        }
        if self.watch.is_some() && self.condition == cond {
            return;
        }
        trace(&format!(
            "watch fd={fd} in={} out={} poll_flags=0x{flags:x} state={:?} sock_in={received}",
            (cond & G_IO_IN != 0) as i32,
            (cond & G_IO_OUT != 0) as i32,
            self.state
        ));
        match &self.watch {
            Some(watch) => watch.set_condition(cond), // same socket, other condition
            None => {
                let events = Arc::clone(&self.shared.events);
                self.watch = SocketWatch::new(fd, cond, self.shared.events.context(), move || {
                    let _ = events.push(Event::Socket);
                });
                if self.watch.is_none() {
                    trace(&format!("watch failed on fd={fd}"));
                    cond = 0;
                }
            }
        }
        self.condition = cond;
    }

    fn trace_socket_ready(&self) {
        if ssh_trace_sample(&SOCKET_READY_CALLS) {
            trace(&format!(
                "socket ready #{} state={:?} ready=0x{:x} poll_flags=0x{:x} sock_in={}",
                SOCKET_READY_CALLS.load(Ordering::Relaxed),
                self.state,
                self.watch.as_ref().map_or(0, SocketWatch::state),
                self.session.as_ref().map_or(0, Session::poll_flags),
                self.session.as_ref().map_or(0, Session::bytes_received)
            ));
        }
    }

    // --- The main thread

    fn report_ready(&mut self, outcome: Result<(), String>) {
        if let Some(ready) = self.ready.take() {
            let shared = Arc::clone(&self.shared);
            on_main(move || {
                if !shared.is_closing() {
                    ready(outcome);
                }
            });
        }
    }

    fn call_ask(&self, kind: AskKind, text: &[u8], ask: Option<SshLinkAsk>) {
        let Some(f) = self.ask.clone() else { return };
        let text = String::from_utf8_lossy(&crate::glib::make_valid(text)).into_owned();
        let shared = Arc::clone(&self.shared);
        on_main(move || {
            if !shared.is_closing() {
                f(kind, &text, ask);
            }
        });
    }

    fn notice(&self, text: &[u8]) {
        if !text.is_empty() {
            self.call_ask(AskKind::Notice, text, None);
        }
    }

    /// Ask, and wait for Event::Answer
    fn send_ask(&mut self, kind: AskKind, text: &[u8]) {
        // The socket is not polled meanwhile: a hang-up of the server would
        // make the thread spin
        self.watch = None;
        self.condition = 0;
        self.state = LinkState::WaitAsk;
        self.ask_seq += 1;
        let ask = SshLinkAsk { shared: Arc::clone(&self.shared), seq: self.ask_seq, replied: false };
        self.call_ask(kind, text, Some(ask));
    }

    // --- The end

    /// The link is down for everybody else
    fn mark_down(&self) {
        self.shared.up.store(false, Ordering::SeqCst);
        registry_remove(&self.shared);
    }

    fn cleanup(&mut self, error: Option<&glib::Error>) {
        self.mark_down();
        self.state = LinkState::Closed;
        self.connect_timer = None;
        self.retry_timer = None;
        self.keepalive_timer = None;
        self.login.forget_keys();
        if !self.channels.is_empty() {
            let closed =
                io_error(gio::IOErrorEnum::BrokenPipe, &tr("the SSH connection to the remote machine was closed"));
            for mut core in std::mem::take(&mut self.channels) {
                core.fail(error.unwrap_or(&closed));
            }
        }
        self.drop_watch();
        self.poller = None; // freed before the session
        if let Some(session) = self.session.take() {
            session.disconnect();
        }
    }

    fn fail(&mut self, message: &CStr) {
        self.fail_with(message.to_bytes());
    }

    fn fail_with(&mut self, message: &[u8]) {
        let text = String::from_utf8_lossy(message).into_owned();
        trace(&format!("link failed (state={:?}): {text}", self.state));
        self.cleanup(Some(&glib::Error::new(gio::IOErrorEnum::BrokenPipe, &text)));
        self.report_ready(Err(text));
        self.done = true;
    }

    /// Fail with libssh's error, else `fallback`
    fn fail_session(&mut self, fallback: &CStr) {
        let message = self.session.as_ref().and_then(Session::error);
        self.fail_with(message.as_deref().unwrap_or(fallback.to_bytes()));
    }

    // --- Ready: keep-alive and channels

    fn enter_ready(&mut self) {
        trace("authenticated");
        self.login.forget_keys();
        self.state = LinkState::Ready;
        self.poller = self.session.as_ref().and_then(Session::poller);
        self.keepalive_sent = false;
        self.keepalive_misses = 0;
        self.keepalive_packets = self.packets_received();
        self.keepalive_timer = Some(self.timer(self.keepalive, true, || Event::KeepAlive));
        self.shared.up.store(true, Ordering::SeqCst);
        registry_insert(&self.shared);
        self.report_ready(Ok(()));
        self.update_watch();
    }

    fn packets_received(&self) -> u64 {
        self.session.as_ref().map_or(0, Session::packets_received)
    }

    /// Ask the server for a sign of life; false once it gave none for too long
    fn keep_alive(&mut self) -> bool {
        if self.state != LinkState::Ready {
            return false;
        }
        let packets = self.packets_received();
        if self.keepalive_sent {
            if packets != self.keepalive_packets {
                self.keepalive_misses = 0;
            } else {
                self.keepalive_misses += 1;
                if self.keepalive_misses >= KEEPALIVE_MAX_MISSES {
                    self.fail(&tr("the SSH connection timed out"));
                    return false;
                }
            }
        }
        self.keepalive_packets = packets;
        self.keepalive_sent = true;
        if let Some(session) = &self.session {
            session.send_keepalive();
        }
        true
    }

    /// Read and write the socket: whether packets came, and whether the
    /// connection is lost (then down before the channels hear of it: none
    /// may find the link up)
    fn poll_socket(&mut self) -> (bool, bool) {
        let before = self.packets_received();
        let polled = self.poller.as_ref().map_or(true, Poller::poll);
        let came = self.packets_received() != before;
        if came {
            self.keepalive_misses = 0;
        }
        let lost = !polled || self.session.as_ref().map_or(true, Session::is_lost);
        if lost {
            self.mark_down();
        }
        (came, lost)
    }

    fn pump_channels(&mut self) {
        for core in &mut self.channels {
            core.pump();
        }
        self.channels.retain(|c| !c.is_dead());
    }

    fn pump_ready(&mut self) {
        if self.state != LinkState::Ready {
            return;
        }
        let (_, lost) = self.poll_socket();
        self.pump_channels(); // the last bytes received still reach them
        if lost {
            self.fail_session(&tr("the connection to the remote machine was closed"));
            return;
        }
        // Send what the channels just queued, without blocking
        if self.poller.is_some() && self.session.as_ref().is_some_and(Session::has_output) {
            let (came, lost) = self.poll_socket();
            if came {
                self.pump_channels();
            }
            if lost {
                self.fail_session(&tr("the connection to the remote machine was closed"));
                return;
            }
        }
        self.update_watch();
    }
}

#[path = "ssh_link_auth.rs"]
mod auth;
