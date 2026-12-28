//! sftp_client.rs: listing a folder, reading a file (a window of READ
//! requests in flight) and writing one (into a temporary file renamed over
//! it, or in place).

use super::*;
use std::cell::Cell;

const CHUNK: usize = 32768; // bytes per READ / WRITE: what every server takes
const WINDOW: u32 = 16; // READ / WRITE requests in flight per file
const ENTRIES_MAX: usize = 2_000_000; // of a folder
const READ_MAX: u64 = (u32::MAX / 2) as u64; // the most read into memory

/// A call's reply
type Done<T> = Box<dyn FnOnce(Result<T, Error>)>;

// ---------------------------------------------------------------------------
// List a folder
// ---------------------------------------------------------------------------

type Entries = Vec<(Vec<u8>, SftpStat)>;

struct ListRun {
    handle: Vec<u8>,
    entries: Entries,
    done: Done<Entries>,
}

/// A name of a folder, not a path: on Windows '\\' separates too, and would
/// lead out of the machine's folder
fn name_usable(name: &[u8], windows: bool) -> bool {
    !matches!(name, b"" | b"." | b"..") && !name.contains(&b'/') && !(windows && name.contains(&b'\\'))
}

impl ListRun {
    fn read(self, c: &Rc<Core>) {
        c.send(c.on_handle(SFTP_READDIR, &self.handle), move |c, reply| self.got(c, reply));
    }

    fn got(mut self, c: &Rc<Core>, reply: Reply<'_>) {
        match reply {
            // A folder without end would fill the memory
            Ok(a) if a.kind == SFTP_NAME && self.entries.len() < ENTRIES_MAX => match self.add(a.fields) {
                Ok(()) => self.read(c),
                Err(e) => self.close(c, Err(e)),
            },
            other => {
                let r = refusal(other);
                // the end of the folder, or an error
                self.close(c, if r.code == SFTP_EOF { Ok(()) } else { Err(r.error) });
            }
        }
    }

    /// The names of a reply
    fn add(&mut self, mut fields: SftpReader<'_>) -> Result<(), Error> {
        let count = fields.get_u32().unwrap_or_default();
        if count == 0 {
            return Err(bad_reply()); // for ever
        }
        for _ in 0..count {
            let name = fields.get_str().unwrap_or_default().into_bytes();
            fields.get_str(); // the long name
            let Some(a) = fields.get_attrs() else { break };
            if name_usable(&name, cfg!(windows)) {
                self.entries.push((name, SftpStat::of(&a)));
            }
        }
        if fields.ok() {
            Ok(())
        } else {
            Err(bad_reply())
        }
    }

    fn close(self, c: &Rc<Core>, result: Result<(), Error>) {
        let ListRun { handle, entries, done } = self;
        c.send(c.on_handle(SFTP_CLOSE, &handle), move |_, _| done(result.map(|()| entries)));
    }
}

// ---------------------------------------------------------------------------
// Read a file
// ---------------------------------------------------------------------------

struct ReadState {
    size: Option<u64>, // the file's, when the server said
    target: u64,       // where the reading ends: min(size, start + max)
    eof_at: u64,       // where the server said end of file (u64::MAX: not yet)
    next: u64,         // offset of the next READ
    inflight: u32,
    buf: Vec<u8>,
    err: Option<Error>,
}

struct ReadRun {
    handle: Vec<u8>,
    start: u64, // where the reading starts
    cancel: Option<Cancellable>,
    state: RefCell<ReadState>,
    done: Cell<Option<Done<(Bytes, u64)>>>, // None once called
}

impl ReadRun {
    /// The file's attributes: how much there is to read
    fn sized(self: Rc<Self>, c: &Rc<Core>, reply: Reply<'_>) {
        {
            let s = &mut *self.state.borrow_mut();
            let lost = reply.as_ref().err().map(|&e| e.clone());
            match attrs(reply) {
                Ok(a) if a.flags & SFTP_ATTR_SIZE != 0 => {
                    s.size = Some(a.size);
                    s.target = self.start.max(a.size.min(s.target));
                    if s.target - self.start <= READ_MAX {
                        // the room at once, filled as the data comes
                        s.buf = Vec::with_capacity((s.target - self.start) as usize);
                    }
                }
                _ => s.err = lost, // a server that does not say: read on
            }
            if s.target - self.start > READ_MAX {
                if s.size.is_none() {
                    s.target = self.start + READ_MAX;
                } else {
                    s.err = Some(io_error(IOErrorEnum::NoSpace, &tr("the file is too large to read")));
                }
            }
        }
        self.pump(c);
    }

    /// The error of a cancelled read, unless it failed already
    fn check_cancelled(&self, s: &mut ReadState) {
        if s.err.is_none() {
            s.err = self.cancel.as_ref().and_then(|c| c.set_error_if_cancelled().err());
        }
    }

    /// Keep WINDOW reads in flight; close the file once all came back
    fn pump(self: Rc<Self>, c: &Rc<Core>) {
        self.check_cancelled(&mut self.state.borrow_mut());
        while let Some((offset, len)) = self.next_chunk() {
            Rc::clone(&self).read(c, offset, len);
        }
        if self.state.borrow().inflight == 0 {
            c.send(c.on_handle(SFTP_CLOSE, &self.handle), move |_, _| self.finish());
        }
    }

    fn next_chunk(&self) -> Option<(u64, usize)> {
        let s = &mut *self.state.borrow_mut();
        if s.err.is_some() || s.inflight >= WINDOW || s.next >= s.target || s.next >= s.eof_at {
            return None;
        }
        let offset = s.next;
        let len = (CHUNK as u64).min(s.target - offset);
        s.next += len;
        Some((offset, len as usize))
    }

    fn read(self: Rc<Self>, c: &Rc<Core>, offset: u64, len: usize) {
        self.state.borrow_mut().inflight += 1;
        let mut r = c.on_handle(SFTP_READ, &self.handle);
        r.packet.put_u64(offset);
        r.packet.put_u32(len as u32);
        c.send(r, move |c, reply| {
            if let Some((offset, len)) = self.got(reply, offset, len) {
                Rc::clone(&self).read(c, offset, len);
            }
            self.pump(c);
        });
    }

    /// The reply to a READ of len bytes at offset; what is left to ask for
    /// after a short one
    fn got(&self, reply: Reply<'_>, offset: u64, len: usize) -> Option<(u64, usize)> {
        let s = &mut *self.state.borrow_mut();
        s.inflight -= 1;
        match reply {
            Ok(mut a) if a.kind == SFTP_DATA => {
                let Some(data) = a.fields.get_data().filter(|d| !d.is_empty() && d.len() <= len) else {
                    s.err.get_or_insert_with(bad_reply);
                    return None;
                };
                if s.err.is_some() {
                    return None;
                }
                let at = (offset - self.start) as usize; // in the buffer
                let end = at + data.len();
                if s.buf.len() < end {
                    s.buf.resize(end, 0);
                }
                s.buf[at..end].copy_from_slice(data);
                // A short read before the end: ask for the rest
                let next = offset + data.len() as u64;
                (data.len() < len && next < s.eof_at).then_some((next, len - data.len()))
            }
            other => {
                let r = refusal(other);
                if r.code == SFTP_EOF {
                    s.eof_at = s.eof_at.min(offset);
                } else {
                    s.err.get_or_insert(r.error);
                }
                None
            }
        }
    }

    fn finish(&self) {
        let result = {
            let s = &mut *self.state.borrow_mut();
            self.check_cancelled(s);
            match s.err.take() {
                Some(e) => Err(e),
                None => {
                    let end = s.target.min(s.eof_at).saturating_sub(self.start).min(s.buf.len() as u64);
                    let mut buf = std::mem::take(&mut s.buf);
                    buf.truncate(end as usize);
                    Ok((Bytes::from_owned(buf), s.size.unwrap_or(self.start + end)))
                }
            }
        };
        if let Some(done) = self.done.take() {
            done(result);
        }
    }
}

// ---------------------------------------------------------------------------
// Write a file
// ---------------------------------------------------------------------------

/// A file to write, not opened yet
struct WriteJob {
    path: CString,
    contents: Bytes,
    temp: Option<CString>, // None: in place
    mode: u32,
    existed: bool,
    keep_mode: bool, // mode is the replaced file's
    done: Done<()>,
}

/// "<folder>/.<name>.lookin-<random>" next to path
fn temp_name(path: &[u8]) -> CString {
    let (dir, base) = path.split_at(path.iter().rposition(|&b| b == b'/').map_or(0, |i| i + 1));
    let random = gtk4::glib::random_int();
    g::cstring(&[dir, b".", base, format!(".lookin-{random:08x}").as_bytes()].concat())
}

impl WriteJob {
    /// What the server says of the file there now
    fn seen(mut self, c: &Rc<Core>, there: Result<SftpAttrs, Error>) {
        match there {
            Ok(a) => {
                self.existed = true;
                if a.flags & SFTP_ATTR_PERMISSIONS != 0 {
                    self.mode = a.permissions & 0o7777;
                    self.keep_mode = true;
                }
                if a.is_link() {
                    self.temp = None; // keep the link
                }
            }
            Err(e) if e.matches(IOErrorEnum::NotFound) => {}
            Err(e) => {
                (self.done)(Err(e));
                return;
            }
        }
        self.open(c);
    }

    fn open(self, c: &Rc<Core>) {
        let a = SftpAttrs { flags: SFTP_ATTR_PERMISSIONS, permissions: self.mode, ..Default::default() };
        let mut r = c.on_path(SFTP_OPEN, self.temp.as_ref().unwrap_or(&self.path));
        if self.temp.is_some() {
            r.packet.put_u32(SFTP_OPEN_WRITE | SFTP_OPEN_CREAT | SFTP_OPEN_EXCL);
            r.packet.put_attrs(Some(&a));
        } else {
            r.packet.put_u32(SFTP_OPEN_WRITE | SFTP_OPEN_CREAT | SFTP_OPEN_TRUNC);
            r.packet.put_attrs((!self.existed).then_some(&a));
        }
        c.send(r, move |c, reply| self.opened(c, handle(reply)));
    }

    fn opened(mut self, c: &Rc<Core>, handle: Result<Vec<u8>, Refusal>) {
        let handle = match handle {
            Ok(h) => h,
            Err(r) if r.code == SFTP_PERMISSION_DENIED && self.temp.is_some() && self.existed => {
                self.temp = None; // a folder that takes no new file: write the file itself
                self.open(c);
                return;
            }
            Err(r) => {
                (self.done)(Err(r.error));
                return;
            }
        };
        if self.temp.is_some() && self.keep_mode {
            // exactly the old mode, whatever the umask
            let mut r = c.on_handle(SFTP_FSETSTAT, &handle);
            let a = SftpAttrs { flags: SFTP_ATTR_PERMISSIONS, permissions: self.mode, ..Default::default() };
            r.packet.put_attrs(Some(&a));
            c.send(r, |_, _| {});
        }
        let WriteJob { path, contents, temp, done, .. } = self;
        let state = RefCell::new(WriteState { next: 0, inflight: 0, err: None });
        Rc::new(WriteRun { path, contents, temp, handle, state, done: Cell::new(Some(done)) }).pump(c);
    }
}

struct WriteState {
    next: usize,
    inflight: u32,
    err: Option<Error>,
}

/// A file being written
struct WriteRun {
    path: CString,
    contents: Bytes,
    temp: Option<CString>,
    handle: Vec<u8>,
    state: RefCell<WriteState>,
    done: Cell<Option<Done<()>>>, // None once called
}

impl WriteRun {
    /// Keep WINDOW writes in flight; close the file once all are done
    fn pump(self: Rc<Self>, c: &Rc<Core>) {
        while let Some(at) = self.next_chunk() {
            let mut r = c.on_handle(SFTP_WRITE, &self.handle);
            r.packet.put_u64(at as u64);
            r.packet.put_data(&self.contents[at..self.contents.len().min(at + CHUNK)]);
            let run = Rc::clone(&self);
            c.send(r, move |c, reply| {
                run.state.borrow_mut().inflight -= 1;
                run.note(reply);
                run.pump(c);
            });
        }
        if self.state.borrow().inflight == 0 {
            c.send(c.on_handle(SFTP_CLOSE, &self.handle), move |c, reply| {
                self.note(reply); // a full disk may only show here
                self.closed(c);
            });
        }
    }

    fn next_chunk(&self) -> Option<usize> {
        let s = &mut *self.state.borrow_mut();
        if s.err.is_some() || s.inflight >= WINDOW || s.next >= self.contents.len() {
            return None;
        }
        let at = s.next;
        s.next = self.contents.len().min(at + CHUNK);
        s.inflight += 1;
        Some(at)
    }

    /// Keep the first error
    fn note(&self, reply: Reply<'_>) {
        if let Err(r) = status(reply) {
            self.state.borrow_mut().err.get_or_insert(r.error);
        }
    }

    fn closed(self: Rc<Self>, c: &Rc<Core>) {
        let err = self.state.borrow_mut().err.take();
        match (err, &self.temp) {
            (None, Some(temp)) => {
                let (run, core) = (Rc::clone(&self), Rc::clone(c));
                c.rename(temp, &self.path, true, move |renamed| run.finish(&core, renamed));
            }
            (None, None) => self.finish(c, Ok(())),
            (Some(e), _) => self.finish(c, Err(e)),
        }
    }

    fn finish(&self, c: &Rc<Core>, result: Result<(), Error>) {
        if let (Err(_), Some(temp)) = (&result, &self.temp) {
            c.send(c.on_path(SFTP_REMOVE, temp), |_, _| {});
        }
        if let Some(done) = self.done.take() {
            done(result);
        }
    }
}

// ---------------------------------------------------------------------------
// The calls
// ---------------------------------------------------------------------------

impl Sftp {
    /// The entries of a folder, links not followed
    pub fn list(&self, path: &CStr, done: impl FnOnce(Result<Entries, Error>) + 'static) {
        self.0.send(self.0.on_path(SFTP_OPENDIR, path), move |c, reply| match handle(reply) {
            Ok(handle) => ListRun { handle, entries: Vec::new(), done: Box::new(done) }.read(c),
            Err(r) => done(Err(r.error)),
        });
    }

    /// At most max bytes of path from offset on, and the file's size;
    /// cancelled, the file is closed there all the same
    pub fn read(
        &self,
        path: &CStr,
        offset: u64,
        max: u64,
        cancel: Option<&Cancellable>,
        done: impl FnOnce(Result<(Bytes, u64), Error>) + 'static,
    ) {
        let mut r = self.0.on_path(SFTP_OPEN, path);
        r.packet.put_u32(SFTP_OPEN_READ);
        r.packet.put_attrs(None);
        let cancel = cancel.cloned();
        self.0.send(r, move |c, reply| {
            let handle = match handle(reply) {
                Ok(h) => h,
                Err(r) => return done(Err(r.error)),
            };
            let state = ReadState {
                size: None,
                target: offset.saturating_add(max),
                eof_at: u64::MAX,
                next: offset,
                inflight: 0,
                buf: Vec::new(),
                err: None,
            };
            let run = Rc::new(ReadRun {
                handle,
                start: offset,
                cancel,
                state: RefCell::new(state),
                done: Cell::new(Some(Box::new(done))),
            });
            c.send(c.on_handle(SFTP_FSTAT, &run.handle), move |c, reply| run.sized(c, reply));
        });
    }

    /// Write a whole file; mode for a new one, an old one keeps its own
    pub fn write(&self, path: &CStr, contents: &Bytes, mode: u32, done: impl FnOnce(Result<(), Error>) + 'static) {
        let job = WriteJob {
            path: path.to_owned(),
            contents: contents.clone(),
            temp: Some(temp_name(path.to_bytes())),
            mode: mode & 0o7777,
            existed: false,
            keep_mode: false,
            done: Box::new(done),
        };
        self.0.lstat(path, move |c, there| job.seen(c, there));
    }
}

#[cfg(test)]
mod tests {
    use super::name_usable;

    #[test]
    fn names() {
        assert!(name_usable(b"a.txt", true));
        assert!(!name_usable(b"..", false));
        assert!(!name_usable(b"../x", false));
        assert!(name_usable(b"a\\b", false));
        assert!(!name_usable(b"..\\x", true));
    }
}
