//! An SFTP v3 client over a pair of streams (core/sftp_client.rs), the
//! packets encoded by sftp_proto. This file: the connection (hello, reading
//! the replies, the queue of packets to write), the requests and their
//! replies matched by id, the single requests and rename;
//! sftp_client_files.rs: listing a folder, reading and writing a file.
//!
//! A session is used on the thread it was opened on, whose main context
//! runs the replies.

#![forbid(unsafe_code)]

use crate::core::sftp_proto::*;
use crate::core::ssh_process::Stopper;
use crate::core::ssh_target::SshTarget;
use crate::gettext::tr;
use crate::glib as g;
use gtk4::gio::{self, prelude::*, Cancellable, IOErrorEnum};
use gtk4::glib::{Bytes, Error, MainContext, Priority};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::ffi::{CStr, CString};
use std::rc::Rc;

#[path = "sftp_client_files.rs"]
mod files;

const MAX_PACKET: u32 = 4 << 20; // a longer reply is a broken connection
const ERR_TAIL: usize = 2048; // bytes of ssh's error output kept
const POSIX_RENAME: &[u8] = b"posix-rename@openssh.com";

/// What the server says of a file
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SftpStat {
    pub is_dir: bool,
    pub is_link: bool,
    /// None when the server did not say
    pub size: Option<i64>,
    /// in seconds; None when the server did not say
    pub mtime: Option<i64>,
}

impl SftpStat {
    fn of(a: &SftpAttrs) -> SftpStat {
        SftpStat {
            is_dir: a.is_dir(),
            is_link: a.is_link(),
            size: (a.flags & SFTP_ATTR_SIZE != 0).then_some(a.size.min(i64::MAX as u64) as i64),
            mtime: (a.flags & SFTP_ATTR_ACMODTIME != 0).then_some(a.mtime as i64),
        }
    }
}

fn io_error(kind: IOErrorEnum, message: &str) -> Error {
    Error::new(kind, message)
}

fn bad_reply() -> Error {
    io_error(IOErrorEnum::InvalidData, &tr("the remote machine sent a reply that makes no sense"))
}

// ---------------------------------------------------------------------------
// Replies
// ---------------------------------------------------------------------------

/// A reply to a request: its type and its fields, after the id
struct Answer<'a> {
    kind: u8,
    fields: SftpReader<'a>,
}

/// What a request gets: the reply, or the error of the connection
type Reply<'a> = Result<Answer<'a>, &'a Error>;
type ReplyFunc = Box<dyn FnOnce(&Rc<Core>, Reply<'_>)>;

/// A request that failed
struct Refusal {
    /// The server's status code; SFTP_FAILURE when there is none
    code: u32,
    error: Error,
}

impl From<Error> for Refusal {
    fn from(error: Error) -> Refusal {
        Refusal { code: SFTP_FAILURE, error }
    }
}

/// A reply that is a status
fn status(reply: Reply<'_>) -> Result<(), Refusal> {
    let mut a = reply.map_err(|e| Refusal::from(e.clone()))?;
    let code = a.fields.get_u32().filter(|_| a.kind == SFTP_STATUS).ok_or_else(bad_reply)?;
    if code == SFTP_OK {
        return Ok(());
    }
    let message = a.fields.get_str().unwrap_or_default();
    Err(Refusal { code, error: sftp_status_error(code, message.as_bytes()) })
}

/// The refusal of a reply that is not what was due ("OK" is none either)
fn refusal(reply: Reply<'_>) -> Refusal {
    status(reply).err().unwrap_or_else(|| bad_reply().into())
}

/// A reply that is a file handle
fn handle(reply: Reply<'_>) -> Result<Vec<u8>, Refusal> {
    match reply {
        Ok(mut a) if a.kind == SFTP_HANDLE => a.fields.get_data().map(<[u8]>::to_vec).ok_or_else(|| bad_reply().into()),
        other => Err(refusal(other)),
    }
}

/// A reply that is attributes
fn attrs(reply: Reply<'_>) -> Result<SftpAttrs, Error> {
    match reply {
        Ok(mut a) if a.kind == SFTP_ATTRS => a.fields.get_attrs().ok_or_else(bad_reply),
        other => Err(refusal(other).error),
    }
}

/// The reply of a request whose status goes to done
fn status_to(done: impl FnOnce(Result<(), Error>) + 'static) -> impl FnOnce(&Rc<Core>, Reply<'_>) + 'static {
    move |_, reply| done(status(reply).map_err(|r| r.error))
}

// ---------------------------------------------------------------------------
// The connection
// ---------------------------------------------------------------------------

struct State {
    ready: bool,          // the server's VERSION came
    error: Option<Error>, // set once the connection is gone
    extensions: HashSet<Vec<u8>>,
    next_id: u32,
    pending: BTreeMap<u32, ReplyFunc>, // the requests waiting, by id
    held: Vec<Bytes>,                  // packets waiting for VERSION
    outq: VecDeque<Bytes>,             // packets to write
    writing: bool,
    err_tail: Vec<u8>, // what ssh wrote on its standard error
}

/// The connection, held by the session and by what runs on it. The state is
/// never borrowed while a reply function runs.
struct Core {
    input: gio::InputStream,
    output: gio::OutputStream,
    stopper: Option<Stopper>, // of ssh or its channel
    io: Cancellable,          // of the reads and writes, cancelled at the end
    context: MainContext,     // where the session was opened: its replies run there
    state: RefCell<State>,
}

/// A request being written: put its fields in the packet, then Core::send()
struct Request {
    id: u32,
    packet: SftpPacket,
}

impl Core {
    fn start(input: gio::InputStream, output: gio::OutputStream, stopper: Option<Stopper>) -> Rc<Core> {
        let mut hello = SftpPacket::new(SFTP_INIT);
        hello.put_u32(3);
        let core = Rc::new(Core {
            input,
            output,
            stopper,
            io: Cancellable::new(),
            context: MainContext::ref_thread_default(),
            state: RefCell::new(State {
                ready: false,
                error: None,
                extensions: HashSet::new(),
                next_id: 1,
                pending: BTreeMap::new(),
                held: Vec::new(),
                outq: VecDeque::from([hello.finish()]),
                writing: false,
                err_tail: Vec::new(),
            }),
        });
        core.write_next();
        core.read_packet();
        core
    }

    fn is_open(&self) -> bool {
        self.state.borrow().error.is_none()
    }

    /// The connection is gone: every request waiting gets the error
    fn lose(self: &Rc<Self>, error: Error) {
        let pending = {
            let mut s = self.state.borrow_mut();
            if s.error.is_some() {
                return;
            }
            s.error = Some(error.clone());
            s.held.clear();
            s.outq.clear();
            std::mem::take(&mut s.pending)
        };
        self.io.cancel();
        for reply in pending.into_values() {
            reply(self, Err(&error));
        }
        if let Some(stopper) = &self.stopper {
            stopper.stop();
        }
    }

    /// The error when the server stops answering: what ssh said, if anything
    fn closed_error(&self, io_error_: Option<Error>) -> Error {
        let said = g::make_valid(&self.state.borrow().err_tail);
        let start = said.iter().position(|&b| !g::is_space(b)).unwrap_or(said.len());
        let end = said.iter().rposition(|&b| !g::is_space(b)).map_or(start, |e| e + 1);
        // G_IO_ERROR_CONNECTION_CLOSED is G_IO_ERROR_BROKEN_PIPE
        if start < end {
            return Error::new(IOErrorEnum::BrokenPipe, &String::from_utf8_lossy(&said[start..end]));
        }
        match io_error_.filter(|e| !e.matches(IOErrorEnum::Cancelled)) {
            Some(e) => Error::new(IOErrorEnum::BrokenPipe, e.message()),
            None => io_error(IOErrorEnum::BrokenPipe, &tr("the connection to the remote machine was closed")),
        }
    }

    /// Write the next packet of the queue, one at a time
    fn write_next(self: &Rc<Self>) {
        let next = {
            let mut s = self.state.borrow_mut();
            if s.writing || s.error.is_some() {
                return;
            }
            let Some(next) = s.outq.pop_front() else { return };
            s.writing = true;
            next
        };
        let me = Rc::clone(self);
        self.output.write_all_async(next, Priority::DEFAULT, Some(&self.io), move |written| {
            me.state.borrow_mut().writing = false;
            match written {
                Ok((_, _, None)) => me.write_next(),
                Ok((_, _, Some(e))) | Err((_, e)) => me.lose(me.closed_error(Some(e))),
            }
        });
    }

    /// Fill buffer from the server, then run func (unless the connection is
    /// lost meanwhile)
    fn read_full<B: AsMut<[u8]> + Send + 'static>(
        self: &Rc<Self>,
        mut buffer: B,
        func: impl FnOnce(&Rc<Core>, B) + 'static,
    ) {
        let want = buffer.as_mut().len();
        let me = Rc::clone(self);
        self.input.read_all_async(buffer, Priority::DEFAULT, Some(&self.io), move |read| match read {
            Ok((buffer, n, None)) if n == want => {
                if me.is_open() {
                    func(&me, buffer);
                }
            }
            Ok((_, _, e)) => me.lose(me.closed_error(e)),
            Err((_, e)) => me.lose(me.closed_error(Some(e))),
        });
    }

    /// Read the packets, one after the other
    fn read_packet(self: &Rc<Self>) {
        self.read_full([0u8; 4], |me, head| {
            let len = u32::from_be_bytes(head);
            if len == 0 || len > MAX_PACKET {
                me.lose(bad_reply());
                return;
            }
            me.read_full(vec![0u8; len as usize], |me, body| {
                me.dispatch(&body);
                if me.is_open() {
                    me.read_packet();
                }
            });
        });
    }

    fn dispatch(self: &Rc<Self>, body: &[u8]) {
        let mut fields = SftpReader::new(body);
        let kind = fields.get_u8().unwrap_or_default();
        if kind == SFTP_VERSION {
            self.hello(fields);
            return;
        }
        let Some(id) = fields.get_u32() else {
            self.lose(bad_reply());
            return;
        };
        let reply = self.state.borrow_mut().pending.remove(&id);
        if let Some(reply) = reply {
            reply(self, Ok(Answer { kind, fields }));
        }
    }

    /// The server's VERSION: the requests held can go
    fn hello(self: &Rc<Self>, mut fields: SftpReader<'_>) {
        if fields.get_u32().is_none_or(|version| version < 3) {
            self.lose(io_error(IOErrorEnum::NotSupported, &tr("the remote machine speaks an older SFTP version")));
            return;
        }
        {
            let mut s = self.state.borrow_mut();
            while fields.ok() && fields.left() > 0 {
                let name = fields.get_str();
                fields.get_str(); // its value
                s.extensions.extend(name.map(CString::into_bytes));
            }
            s.ready = true;
            let held = std::mem::take(&mut s.held);
            s.outq.extend(held);
        }
        self.write_next();
    }

    /// Keep the end of ssh's standard error, for the message when the
    /// connection drops
    fn read_errors(self: &Rc<Self>, stream: gio::InputStream) {
        let me = Rc::clone(self);
        let next = stream.clone();
        stream.read_async(vec![0u8; 512], Priority::DEFAULT, Some(&self.io), move |read| {
            let Ok((buffer, n)) = read else { return };
            if n == 0 {
                return;
            }
            {
                let tail = &mut me.state.borrow_mut().err_tail;
                tail.extend_from_slice(&buffer[..n]);
                let extra = tail.len().saturating_sub(ERR_TAIL);
                tail.drain(..extra);
            }
            me.read_errors(next);
        });
    }

    // --- Requests ---

    fn begin(&self, kind: u8) -> Request {
        let id = {
            let mut s = self.state.borrow_mut();
            let id = s.next_id;
            s.next_id = id.checked_add(1).unwrap_or(1);
            id
        };
        let mut packet = SftpPacket::new(kind);
        packet.put_u32(id);
        Request { id, packet }
    }

    /// A request on a path
    fn on_path(&self, kind: u8, path: &CStr) -> Request {
        let mut r = self.begin(kind);
        r.packet.put_str(path.to_bytes());
        r
    }

    /// A request on a file handle
    fn on_handle(&self, kind: u8, handle: &[u8]) -> Request {
        let mut r = self.begin(kind);
        r.packet.put_data(handle);
        r
    }

    /// Send; reply gets the answer (or the error), never before send()
    /// returns
    fn send(self: &Rc<Self>, request: Request, reply: impl FnOnce(&Rc<Core>, Reply<'_>) + 'static) {
        let lost = self.state.borrow().error.clone();
        if let Some(error) = lost {
            let me = Rc::clone(self);
            self.context.spawn_local(async move { reply(&me, Err(&error)) });
            return;
        }
        let packet = request.packet.finish();
        {
            let mut s = self.state.borrow_mut();
            s.pending.insert(request.id, Box::new(reply));
            if s.ready {
                s.outq.push_back(packet);
            } else {
                s.held.push(packet);
            }
        }
        self.write_next();
    }

    /// The attributes of path itself, a link not followed
    fn lstat(self: &Rc<Self>, path: &CStr, done: impl FnOnce(&Rc<Core>, Result<SftpAttrs, Error>) + 'static) {
        self.send(self.on_path(SFTP_LSTAT, path), move |c, reply| done(c, attrs(reply)));
    }

    fn rename(self: &Rc<Self>, from: &CStr, to: &CStr, replace: bool, done: impl FnOnce(Result<(), Error>) + 'static) {
        if !replace {
            let mut r = self.on_path(SFTP_RENAME, from);
            r.packet.put_str(to.to_bytes());
            self.send(r, status_to(done));
        } else if self.state.borrow().extensions.contains(POSIX_RENAME) {
            let mut r = self.begin(SFTP_EXTENDED);
            for s in [POSIX_RENAME, from.to_bytes(), to.to_bytes()] {
                r.packet.put_str(s);
            }
            self.send(r, status_to(done));
        } else {
            // SFTP v3 renames never replace: the target goes first
            let (from, to) = (from.to_owned(), to.to_owned());
            self.send(self.on_path(SFTP_REMOVE, &to), move |c, reply| match status(reply) {
                Err(r) if r.code != SFTP_NO_SUCH_FILE => done(Err(r.error)),
                _ => c.rename(&from, &to, false, done),
            });
        }
    }
}

// ---------------------------------------------------------------------------
// The session
// ---------------------------------------------------------------------------

/// A session, closed when dropped: the calls waiting then get an error
pub struct Sftp(Rc<Core>);

impl Sftp {
    /// A session over the streams of a server
    pub fn new(input: gio::InputStream, output: gio::OutputStream) -> Sftp {
        Sftp(Core::start(input, output, None))
    }

    /// A session on the machine, over its link or its master connection; an
    /// error when neither is open
    pub fn open(target: &SshTarget) -> Result<Sftp, Error> {
        let s = target.open_sftp()?;
        let core = Core::start(s.stdout, s.stdin, Some(s.stopper));
        if let Some(stderr) = s.stderr {
            core.read_errors(stderr);
        }
        Ok(Sftp(core))
    }

    /// The connection was not lost
    pub fn is_open(&self) -> bool {
        self.0.is_open()
    }

    /// The server has answered
    pub fn is_ready(&self) -> bool {
        let s = self.0.state.borrow();
        s.error.is_none() && s.ready
    }

    /// The server announced this extension
    pub fn has_extension(&self, name: &[u8]) -> bool {
        self.0.state.borrow().extensions.contains(name)
    }

    /// The stat of path, links followed
    pub fn stat(&self, path: &CStr, done: impl FnOnce(Result<SftpStat, Error>) + 'static) {
        self.0.send(self.0.on_path(SFTP_STAT, path), move |_, reply| done(attrs(reply).map(|a| SftpStat::of(&a))));
    }

    /// The stat of path itself, a link not followed
    pub fn lstat(&self, path: &CStr, done: impl FnOnce(Result<SftpStat, Error>) + 'static) {
        self.0.lstat(path, move |_, a| done(a.map(|a| SftpStat::of(&a))));
    }

    /// The absolute path the server gives path
    pub fn realpath(&self, path: &CStr, done: impl FnOnce(Result<CString, Error>) + 'static) {
        self.0.send(self.0.on_path(SFTP_REALPATH, path), move |_, reply| {
            done(match reply {
                Ok(mut a) if a.kind == SFTP_NAME => {
                    let count = a.fields.get_u32().unwrap_or_default();
                    let name = if count >= 1 { a.fields.get_str() } else { None };
                    name.ok_or_else(bad_reply)
                }
                other => Err(refusal(other).error),
            });
        });
    }

    pub fn mkdir(&self, path: &CStr, mode: u32, done: impl FnOnce(Result<(), Error>) + 'static) {
        let mut r = self.0.on_path(SFTP_MKDIR, path);
        let a = SftpAttrs { flags: SFTP_ATTR_PERMISSIONS, permissions: mode & 0o7777, ..Default::default() };
        r.packet.put_attrs(Some(&a));
        self.0.send(r, status_to(done));
    }

    /// Remove a file or a link
    pub fn remove(&self, path: &CStr, done: impl FnOnce(Result<(), Error>) + 'static) {
        self.0.send(self.0.on_path(SFTP_REMOVE, path), status_to(done));
    }

    /// Remove an empty folder
    pub fn rmdir(&self, path: &CStr, done: impl FnOnce(Result<(), Error>) + 'static) {
        self.0.send(self.0.on_path(SFTP_RMDIR, path), status_to(done));
    }

    /// Rename; over an existing file only with replace
    pub fn rename(&self, from: &CStr, to: &CStr, replace: bool, done: impl FnOnce(Result<(), Error>) + 'static) {
        self.0.rename(from, to, replace, done);
    }
}

impl Drop for Sftp {
    fn drop(&mut self) {
        self.0.lose(io_error(IOErrorEnum::Closed, &tr("the connection to the remote machine was closed")));
    }
}
