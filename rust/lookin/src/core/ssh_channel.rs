//! A libssh channel (core/ssh_channel.rs): the program it runs seen as three
//! GIO streams and an exit status (SshChannel, any thread), and its state
//! machine (ChannelCore, the thread of the link only). The first sends
//! requests to the second through the link (ChannelHost); every request is
//! answered once, by its Reply.
#![forbid(unsafe_code)]

use super::async_stream::{Reply, SinkStream, SourceStream, StreamSink, StreamSource};
use super::ssh_lib::{Channel, Read, Step, Write};
use crate::gettext::tr;
use gtk4::gio::{self, prelude::*};
use gtk4::glib;
use std::ffi::{c_int, CStr, CString};
use std::sync::{Arc, Mutex, MutexGuard};

/// What a channel runs
#[derive(Clone, Debug)]
pub enum ChannelKind {
    /// A command line
    Exec(CString),
    /// "sftp"
    Subsystem(CString),
    /// A login shell
    Shell,
}

/// The size of a channel's terminal
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PtySize {
    pub cols: c_int,
    pub rows: c_int,
}

pub(crate) fn io_error(code: gio::IOErrorEnum, message: &CStr) -> glib::Error {
    crate::glib::io_error(code, message.to_bytes())
}

pub(crate) fn connection_closed() -> glib::Error {
    // G_IO_ERROR_CONNECTION_CLOSED is G_IO_ERROR_BROKEN_PIPE
    io_error(gio::IOErrorEnum::BrokenPipe, &tr("the SSH connection was closed"))
}

// ---------------------------------------------------------------------------
// What the two sides share
// ---------------------------------------------------------------------------

/// How the channel ended, written by the thread of the link
#[derive(Default)]
struct End {
    stopped: bool,
    exit: Option<c_int>,
    error: Option<glib::Error>,
}

#[derive(Default)]
pub(crate) struct Status(Mutex<End>);

impl Status {
    fn lock(&self) -> MutexGuard<'_, End> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn stopped(&self) -> bool {
        self.lock().stopped
    }

    fn exit(&self) -> Option<c_int> {
        self.lock().exit
    }

    /// Ok(`end`) for a channel that ended well, else its error
    fn end_or<T>(&self, end: T) -> Result<T, glib::Error> {
        self.lock().error.clone().map_or(Ok(end), Err)
    }

    /// The error of a write to a channel that ended
    fn closed(&self) -> glib::Error {
        self.lock()
            .error
            .clone()
            .unwrap_or_else(|| io_error(gio::IOErrorEnum::Closed, &tr("the SSH channel is closed")))
    }

    fn stop(&self, error: Option<&glib::Error>) {
        let mut end = self.lock();
        end.stopped = true;
        if end.error.is_none() {
            end.error = error.cloned();
        }
    }
}

/// A request to the thread of the link
pub(crate) enum Op {
    Read {
        stderr: bool,
        max: usize,
        cancel: Option<gio::Cancellable>,
        reply: Reply<Vec<u8>>,
    },
    Write {
        data: Vec<u8>,
        cancel: Option<gio::Cancellable>,
        reply: Reply<usize>,
    },
    CloseInput(Reply<()>),
    WaitExit {
        cancel: Option<gio::Cancellable>,
        reply: Reply<c_int>,
    },
    Resize(PtySize),
    /// A cancellable of a request was cancelled
    Cancelled,
    ForceClose,
}

/// A request, with the channel it is for
pub(crate) struct ChannelRequest {
    pub(crate) id: u64,
    status: Arc<Status>,
    op: Op,
}

fn cancelled(cancel: &Option<gio::Cancellable>) -> Result<(), glib::Error> {
    cancel.as_ref().map_or(Ok(()), |c| c.set_error_if_cancelled())
}

impl ChannelRequest {
    /// The answer once the channel has ended
    pub(crate) fn answer_ended(self) {
        let status = &self.status;
        match self.op {
            Op::Read { cancel, reply, .. } => reply.send(cancelled(&cancel).and_then(|()| status.end_or(Vec::new()))),
            Op::Write { cancel, reply, .. } => reply.send(cancelled(&cancel).and_then(|()| Err(status.closed()))),
            Op::CloseInput(reply) => reply.send(Ok(())),
            Op::WaitExit { cancel, reply } => {
                reply.send(cancelled(&cancel).and_then(|()| status.exit().map_or_else(|| status.end_or(-1), Ok)));
            }
            Op::Resize(_) | Op::Cancelled | Op::ForceClose => {}
        }
    }
}

/// The link, as a channel sees it
pub(crate) trait ChannelHost: Send + Sync {
    /// Bring a request to the thread of the link (any thread, never blocks)
    fn post(&self, request: ChannelRequest);
    fn is_link_thread(&self) -> bool;
}

/// The requests to a channel; its owners (the SshChannel and its streams)
/// share it, and the channel is closed when the last one goes
struct Handle {
    id: u64,
    host: Arc<dyn ChannelHost>,
    status: Arc<Status>,
}

impl Handle {
    fn post(&self, op: Op) {
        self.host.post(ChannelRequest { id: self.id, status: Arc::clone(&self.status), op });
    }

    /// post(), or the answer at once when the channel has ended
    fn request(&self, op: Op) {
        let request = ChannelRequest { id: self.id, status: Arc::clone(&self.status), op };
        if self.status.stopped() {
            request.answer_ended();
        } else {
            self.host.post(request);
        }
    }

    fn force_close(&self) {
        if !self.status.stopped() {
            self.post(Op::ForceClose);
        }
    }

    /// The main thread never waits for the network, and the thread of the
    /// link would wait for itself
    fn may_wait(&self) -> Result<(), glib::Error> {
        if glib::MainContext::default().is_owner() || self.host.is_link_thread() {
            return Err(glib::Error::new(
                gio::IOErrorEnum::WouldBlock,
                "a blocking call on an SSH channel in the main or link thread",
            ));
        }
        Ok(())
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.force_close();
    }
}

struct Output {
    handle: Arc<Handle>,
    stderr: bool,
}

impl StreamSource for Output {
    fn read(&self, max: usize, cancel: Option<gio::Cancellable>, reply: Reply<Vec<u8>>) {
        self.handle.request(Op::Read { stderr: self.stderr, max, cancel, reply });
    }

    fn may_wait(&self) -> Result<(), glib::Error> {
        self.handle.may_wait()
    }
}

struct Input(Arc<Handle>);

impl StreamSink for Input {
    fn write(&self, data: Vec<u8>, cancel: Option<gio::Cancellable>, reply: Reply<usize>) {
        self.0.request(Op::Write { data, cancel, reply });
    }

    fn close(&self, reply: Reply<()>) {
        self.0.request(Op::CloseInput(reply));
    }

    fn may_wait(&self) -> Result<(), glib::Error> {
        self.0.may_wait()
    }
}

// ---------------------------------------------------------------------------
// SshChannel
// ---------------------------------------------------------------------------

/// A channel of a link: closed when it and its streams are dropped. The
/// blocking calls of the streams are for worker threads.
pub struct SshChannel {
    handle: Arc<Handle>,
    stdin: SinkStream,
    stdout: SourceStream,
    stderr: SourceStream,
}

impl SshChannel {
    /// A channel of `host` and what its thread needs to open it
    pub(crate) fn new(
        host: Arc<dyn ChannelHost>,
        id: u64,
        kind: ChannelKind,
        size: Option<PtySize>,
    ) -> (SshChannel, NewChannel) {
        let status = Arc::<Status>::default();
        let handle = Arc::new(Handle { id, host: Arc::clone(&host), status: Arc::clone(&status) });
        let output = |stderr| SourceStream::new(Arc::new(Output { handle: Arc::clone(&handle), stderr }));
        let channel = SshChannel {
            stdin: SinkStream::new(Arc::new(Input(Arc::clone(&handle)))),
            stdout: output(false),
            stderr: output(true),
            handle,
        };
        (channel, NewChannel { host, id, status, kind, size, opened: None })
    }

    /// The standard input of the program
    pub fn stdin(&self) -> gio::OutputStream {
        self.stdin.clone().upcast()
    }

    pub fn stdout(&self) -> gio::InputStream {
        self.stdout.clone().upcast()
    }

    pub fn stderr(&self) -> gio::InputStream {
        self.stderr.clone().upcast()
    }

    /// Read its stderr until the end, and drop it (a worker thread): unread,
    /// it would fill the channel's window and stall stdout too
    pub fn stderr_drain(&self) -> impl FnOnce() + Send + 'static {
        let stream = self.stderr.clone();
        move || {
            let mut buf = [0u8; 4096];
            while stream.read(&mut buf[..], gio::Cancellable::NONE).is_ok_and(|n| n > 0) {}
        }
    }

    /// Tell the program its terminal's new size (nothing without one)
    pub fn resize_pty(&self, size: PtySize) {
        if size.cols > 0 && size.rows > 0 {
            self.handle.request(Op::Resize(size));
        }
    }

    /// End the program and the channel (any thread)
    pub fn force_close(&self) {
        self.handle.force_close();
    }

    /// What closes it from another thread
    pub fn closer(&self) -> ChannelCloser {
        ChannelCloser(Arc::clone(&self.handle))
    }

    /// The exit status, None as long as it is unknown
    pub fn exit_status(&self) -> Option<c_int> {
        self.handle.status.exit()
    }

    /// Tell `done` the exit status, -1 when the program ended without one.
    /// It is called by the thread of the link, or at once by this one: it
    /// must not block.
    pub fn wait_exit_async(
        &self,
        cancel: Option<&gio::Cancellable>,
        done: impl FnOnce(Result<c_int, glib::Error>) + Send + 'static,
    ) {
        self.handle.request(Op::WaitExit { cancel: cancel.cloned(), reply: Reply::new(done) });
    }

    /// Wait for the exit status, -1 when the program ended without one (a
    /// worker thread)
    pub fn wait_exit(&self, cancel: Option<&gio::Cancellable>) -> Result<c_int, glib::Error> {
        self.handle.may_wait()?;
        Reply::wait(|reply| self.handle.request(Op::WaitExit { cancel: cancel.cloned(), reply }))
    }
}

/// Closes a channel from any thread, while another uses it
#[derive(Clone)]
pub struct ChannelCloser(Arc<Handle>);

impl ChannelCloser {
    pub fn close(&self) {
        self.0.force_close();
    }
}

// ---------------------------------------------------------------------------
// The thread of the link
// ---------------------------------------------------------------------------

/// Who waits for a channel to open
pub(crate) struct Opening {
    pub(crate) cancel: Option<gio::Cancellable>,
    pub(crate) reply: Reply<()>,
}

/// A channel to open, on its way to the thread of the link
pub(crate) struct NewChannel {
    host: Arc<dyn ChannelHost>,
    id: u64,
    status: Arc<Status>,
    kind: ChannelKind,
    size: Option<PtySize>,
    opened: Option<Opening>,
}

impl NewChannel {
    /// Who to tell when it is open, or why not
    pub(crate) fn set_opened(&mut self, opened: Option<Opening>) {
        self.opened = opened;
    }

    /// It cannot be opened
    pub(crate) fn fail(self, error: &glib::Error) {
        self.status.stop(Some(error));
        if let Some(o) = self.opened {
            o.reply.send(Err(error.clone()));
        }
    }
}

/// Sends Op::Cancelled when the cancellable is cancelled, until dropped
struct CancelHook(Option<(gio::Cancellable, gio::CancelledHandlerId)>);

impl Drop for CancelHook {
    fn drop(&mut self) {
        if let Some((cancel, id)) = self.0.take() {
            cancel.disconnect_cancelled(id);
        }
    }
}

/// A request that waits
struct Pending<T> {
    reply: Reply<T>,
    cancel: Option<gio::Cancellable>,
    _hook: CancelHook,
}

impl<T> Pending<T> {
    /// Its answer, the connection to the cancellable gone first
    fn finish(self, answer: Result<T, glib::Error>) {
        let Pending { reply, _hook, .. } = self;
        drop(_hook);
        reply.send(answer);
    }
}

/// Answer the request of a slot when it was cancelled
fn sweep<T: Send + 'static, X>(slot: &mut Option<(Pending<T>, X)>) {
    if let Some(Err(e)) = slot.as_ref().map(|(p, _)| cancelled(&p.cancel)) {
        if let Some((p, _)) = slot.take() {
            p.finish(Err(e));
        }
    }
}

fn finish<T: Send + 'static, X>(slot: &mut Option<(Pending<T>, X)>, answer: Result<T, glib::Error>) {
    if let Some((p, _)) = slot.take() {
        p.finish(answer);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Opening,
    PtyRequest,
    Requesting,
    Open,
}

const STDOUT: usize = 0;
const STDERR: usize = 1;

pub(crate) struct ChannelCore {
    host: Arc<dyn ChannelHost>,
    id: u64,
    status: Arc<Status>,
    kind: ChannelKind,
    size: Option<PtySize>,
    state: State,
    raw: Option<Channel>, // None: it ended
    opening: Option<Pending<()>>,
    reads: [Option<(Pending<Vec<u8>>, usize)>; 2], // stdout, stderr: at most so many bytes
    write: Option<(Pending<usize>, Vec<u8>)>,
    close_input: Option<Reply<()>>,
    exit_waiters: Vec<Pending<c_int>>,
    input_closed: bool,
    eof_wanted: bool,
    eof_sent: bool,
    new_size: Option<PtySize>,
}

impl ChannelCore {
    /// `new` on a libssh channel of the link's session
    pub(crate) fn new(new: NewChannel, raw: Channel) -> ChannelCore {
        let NewChannel { host, id, status, kind, size, opened } = new;
        let mut core = ChannelCore {
            host,
            id,
            status,
            kind,
            size,
            state: State::Opening,
            raw: Some(raw),
            opening: None,
            reads: [None, None],
            write: None,
            close_input: None,
            exit_waiters: Vec::new(),
            input_closed: false,
            eof_wanted: false,
            eof_sent: false,
            new_size: None,
        };
        core.opening = opened.map(|o| core.pending(o.reply, o.cancel));
        core
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// Whether it ended: every request was answered
    pub(crate) fn is_dead(&self) -> bool {
        self.raw.is_none()
    }

    fn pending<T>(&self, reply: Reply<T>, cancel: Option<gio::Cancellable>) -> Pending<T> {
        let hook = cancel.as_ref().and_then(|c| {
            let (host, id, status) = (Arc::clone(&self.host), self.id, Arc::clone(&self.status));
            // called at once when it is cancelled already: the event comes later
            let handler = c.connect_cancelled(move |_| host.post(ChannelRequest { id, status, op: Op::Cancelled }));
            handler.map(|h| (c.clone(), h))
        });
        Pending { reply, cancel, _hook: CancelHook(hook) }
    }

    /// The error of libssh, else `fallback`
    fn ssh_error(raw: &Channel, fallback: &CStr) -> glib::Error {
        let session = raw.session();
        // G_IO_ERROR_CONNECTION_CLOSED is G_IO_ERROR_BROKEN_PIPE
        let code = if session.is_lost() { gio::IOErrorEnum::BrokenPipe } else { gio::IOErrorEnum::Failed };
        crate::glib::io_error(code, &session.error().unwrap_or_else(|| fallback.to_bytes().to_vec()))
    }

    /// End it: with an error, or closed by us or the server
    fn terminate(&mut self, error: Option<&glib::Error>, send_close: bool) {
        let Some(raw) = self.raw.take() else { return };
        let exit = raw.final_exit();
        if let Some(status) = exit {
            self.status.lock().exit.get_or_insert(status);
        }
        self.status.stop(error);
        if send_close {
            raw.close();
        } else {
            drop(raw);
        }
        for read in &mut self.reads {
            finish(read, error.map_or(Ok(Vec::new()), |e| Err(e.clone())));
        }
        finish(&mut self.write, Err(error.cloned().unwrap_or_else(|| self.status.closed())));
        if let Some(reply) = self.close_input.take() {
            reply.send(Ok(()));
        }
        if let Some(opening) = self.opening.take() {
            opening.finish(Err(error.cloned().unwrap_or_else(connection_closed)));
        }
        for waiter in std::mem::take(&mut self.exit_waiters) {
            waiter.finish(exit.map_or_else(|| self.status.end_or(-1), Ok));
        }
    }

    /// The connection is lost
    pub(crate) fn fail(&mut self, error: &glib::Error) {
        self.terminate(Some(error), false);
    }

    /// Take a request; pump() then serves it
    pub(crate) fn handle(&mut self, request: ChannelRequest) {
        if self.is_dead() {
            request.answer_ended();
            return;
        }
        match request.op {
            Op::Read { stderr, max, cancel, reply } => {
                let i = if stderr { STDERR } else { STDOUT };
                if let Err(e) = cancelled(&cancel) {
                    reply.send(Err(e));
                } else if self.reads[i].is_some() {
                    reply.send(Err(io_error(gio::IOErrorEnum::Pending, &tr("read already in progress"))));
                } else {
                    self.reads[i] = Some((self.pending(reply, cancel), max));
                }
            }
            Op::Write { data, cancel, reply } => {
                if let Err(e) = cancelled(&cancel) {
                    reply.send(Err(e));
                } else if self.input_closed {
                    reply.send(Err(self.status.closed()));
                } else if self.write.is_some() {
                    reply.send(Err(io_error(gio::IOErrorEnum::Pending, &tr("write already in progress"))));
                } else {
                    self.write = Some((self.pending(reply, cancel), data));
                }
            }
            Op::CloseInput(reply) => {
                self.input_closed = true;
                if self.eof_sent || self.close_input.is_some() {
                    reply.send(Ok(()));
                } else {
                    self.eof_wanted = true;
                    self.close_input = Some(reply);
                }
            }
            Op::WaitExit { cancel, reply } => {
                if let Err(e) = cancelled(&cancel) {
                    reply.send(Err(e));
                } else {
                    let waiter = self.pending(reply, cancel);
                    self.exit_waiters.push(waiter); // answered by pump() when it is known
                }
            }
            Op::Resize(size) => self.new_size = Some(size),
            Op::Cancelled => self.sweep_cancelled(),
            Op::ForceClose => self.terminate(None, true),
        }
    }

    fn sweep_cancelled(&mut self) {
        if let Some(Err(e)) = self.opening.as_ref().map(|o| cancelled(&o.cancel)) {
            self.terminate(Some(&e), true);
            return;
        }
        for read in &mut self.reads {
            sweep(read);
        }
        sweep(&mut self.write);
        for waiter in std::mem::take(&mut self.exit_waiters) {
            match cancelled(&waiter.cancel) {
                Err(e) => waiter.finish(Err(e)),
                Ok(()) => self.exit_waiters.push(waiter),
            }
        }
    }

    /// Do what can be done without waiting
    pub(crate) fn pump(&mut self) {
        if let Err((error, send_close)) = self.advance() {
            self.terminate(Some(&error), send_close);
        }
    }

    /// pump(), up to an error that ends the channel (and whether to close it
    /// on the server too)
    fn advance(&mut self) -> Result<(), (glib::Error, bool)> {
        let Some(raw) = &self.raw else { return Ok(()) };
        while self.state != State::Open {
            let (step, next, refused, send_close): (Step, State, fn() -> CString, bool) = match self.state {
                State::Opening => {
                    let next = if self.size.is_some() { State::PtyRequest } else { State::Requesting };
                    (raw.open(), next, || tr("could not open an SSH channel"), false)
                }
                State::PtyRequest => {
                    let step = self.size.map_or(Step::Done, |s| raw.request_pty(c"xterm-256color", s.cols, s.rows));
                    (step, State::Requesting, || tr("could not request a remote terminal"), true)
                }
                _ => {
                    let step = match &self.kind {
                        ChannelKind::Exec(command) => raw.request_exec(command),
                        ChannelKind::Subsystem(name) => raw.request_subsystem(name),
                        ChannelKind::Shell => raw.request_shell(),
                    };
                    (step, State::Open, || tr("the remote machine refused the channel request"), true)
                }
            };
            match step {
                Step::Again => return Ok(()),
                Step::Failed => return Err((Self::ssh_error(raw, &refused()), send_close)),
                Step::Done => self.state = next,
            }
        }
        if let Some(opening) = self.opening.take() {
            opening.finish(Ok(()));
        }
        for i in [STDOUT, STDERR] {
            let Some((_, max)) = &self.reads[i] else { continue };
            let max = *max;
            let answer = if max == 0 {
                Vec::new()
            } else {
                match raw.read(max, i == STDERR) {
                    Read::Data(data) => data,
                    Read::End => Vec::new(),
                    Read::Nothing if raw.is_eof() => Vec::new(),
                    Read::Nothing => continue,
                    Read::Failed => {
                        return Err((Self::ssh_error(raw, &tr("failed to read from the SSH channel")), false))
                    }
                }
            };
            finish(&mut self.reads[i], Ok(answer));
        }
        if let Some((_, data)) = &self.write {
            let answer = if data.is_empty() {
                Some(Ok(0))
            } else if raw.is_closed() {
                Some(Err(io_error(
                    gio::IOErrorEnum::BrokenPipe,
                    &tr("the SSH channel was closed by the remote machine"),
                )))
            } else {
                match raw.write(data) {
                    Write::Wrote(n) => Some(Ok(n)),
                    Write::Later => None, // until the server opens the window: never block
                    Write::Failed => {
                        return Err((Self::ssh_error(raw, &tr("failed to write to the SSH channel")), false))
                    }
                }
            };
            if let Some(answer) = answer {
                finish(&mut self.write, answer);
            }
        }
        if let (Some(size), true) = (self.new_size, self.size.is_some()) {
            if raw.resize_pty(size.cols, size.rows) != Step::Again {
                self.new_size = None;
            }
        }
        if self.eof_wanted && self.write.is_none() && (raw.is_closed() || raw.send_eof() != Step::Again) {
            self.eof_wanted = false;
            self.eof_sent = true;
        }
        if !self.eof_wanted {
            if let Some(reply) = self.close_input.take() {
                reply.send(Ok(()));
            }
        }
        let exit = if raw.is_eof() { raw.final_exit() } else { raw.exit() };
        if let Some(status) = exit {
            self.status.lock().exit.get_or_insert(status);
        }
        if exit.is_some() || raw.is_closed() {
            for waiter in std::mem::take(&mut self.exit_waiters) {
                waiter.finish(Ok(exit.unwrap_or(-1)));
            }
        }
        Ok(())
    }
}
