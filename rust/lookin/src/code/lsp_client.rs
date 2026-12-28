//! One language server process (code/lsp_client.rs): GSubprocess pipes
//! read and written asynchronously with GIO on the thread-default main
//! context, messages of lsp_protocol.
//!
//! An LspClient is a handle on the client; the last one dropped shuts the
//! server down. The answers that fail come in the order of their ids.

#![forbid(unsafe_code)]

use crate::code::lsp_protocol::{
    lsp_frame_bytes, lsp_language_id, lsp_map_paths, lsp_message_parse, lsp_notification, lsp_params_cancel,
    lsp_params_did_change, lsp_params_did_close, lsp_params_did_open, lsp_params_initialize, lsp_parse_capabilities,
    lsp_reply, lsp_request, LspCapabilities, LspMessage, LspReader, LspWorkspaceEdit,
};
use crate::formats::json_view::JsonValue;
use crate::glib;
use gtk4::gio;
use gtk4::gio::prelude::*;
use gtk4::glib as gl;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsStr;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// How long after a command of the user the server may ask for edits
const COMMAND_EDITS: Duration = Duration::from_secs(120);

const READ_CHUNK: usize = 65536;
const EXIT_DELAY_MS: u64 = 2000;

// LspClientState
/// The state of a connection to a language server
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClientState {
    #[default]
    Starting,
    Ready,
    Failed,
}

/// Called with the answer to a request (None: an error, or no answer ever:
/// the server failed); dropped unanswered when the request is cancelled or
/// the client goes
pub type LspResponseFunc = Box<dyn FnOnce(&LspClient, Option<&LspMessage>)>;
/// Called when the client becomes ready or fails
pub type LspStateFunc = Box<dyn Fn(&LspClient, ClientState)>;
/// Called with each notification and request of the server
pub type LspNotifyFunc = Rc<dyn Fn(&LspClient, &LspMessage)>;
/// Called with each request of the server: the JSON of its result (None:
/// null)
pub type LspRequestFunc = Rc<dyn Fn(&LspClient, &LspMessage) -> Option<Vec<u8>>>;

struct Document {
    version: i32,
    digest: Option<String>, // SHA-1 of the last text sent
}

/// What goes to the server's stdin. Apart from the client, which may be freed
/// while a write is under way: the writer then ends what it has to write
/// (shutdown and exit last) by itself
struct Writer {
    client: RefCell<Weak<Inner>>, // dangling once the client is freed
    input: gio::OutputStream,     // server stdin
    cancellable: gio::Cancellable,
    writes: RefCell<VecDeque<gl::Bytes>>, // framed messages to write
    writing: Cell<bool>,
}

struct Inner {
    proc_: gio::Subprocess,
    output: gio::InputStream, // server stdout
    cancellable: gio::Cancellable,
    reader: RefCell<LspReader>,
    state: Cell<ClientState>,
    caps: OnceCell<LspCapabilities>,
    root: Option<Vec<u8>>,
    program: Vec<u8>,
    on_state: Option<LspStateFunc>,
    on_notify: RefCell<Option<LspNotifyFunc>>,
    on_request: RefCell<Option<LspRequestFunc>>,
    next_id: Cell<i64>,
    /// id -> its answer's function (None: none)
    pending: RefCell<BTreeMap<i64, Option<LspResponseFunc>>>,
    queued: RefCell<VecDeque<Vec<u8>>>, // messages waiting for initialize
    writer: Rc<Writer>,
    documents: RefCell<BTreeMap<Vec<u8>, Document>>,
    map: Option<(Vec<u8>, Vec<u8>)>, // a server on a remote machine: the folder seen here, and there
    command_at: Cell<Option<Instant>>, // when the user last ran one of its commands
}

/// A language server client (a handle: the server shuts down when the last
/// one goes)
#[derive(Clone)]
pub struct LspClient(Rc<Inner>);

// --- Writing ---

impl Writer {
    /// Close the server's stdin: the writer is done
    fn close(&self) {
        let _ = self.input.close(None::<&gio::Cancellable>);
        self.writes.borrow_mut().clear();
    }
}

fn on_written(w: Rc<Writer>, res: Result<isize, gl::Error>) {
    w.writing.set(false);
    let client = w.client.borrow().upgrade();
    let Ok(n) = res else {
        match client {
            None => w.close(),
            Some(c) => LspClient(c).fail(), // (nothing when it failed already, the write cancelled)
        }
        return;
    };
    let head = w.writes.borrow_mut().pop_front();
    if let Some(head) = head {
        let size = head.len();
        if (n as usize) < size {
            // Partial write: the rest goes first
            w.writes.borrow_mut().push_front(gl::Bytes::from_bytes(&head, n as usize..size));
        }
    }
    if client.is_none() && w.writes.borrow().is_empty() {
        w.close();
    } else {
        drop(client);
        write_next(&w);
    }
}

fn write_next(w: &Rc<Writer>) {
    let failed = w.client.borrow().upgrade().is_some_and(|c| c.state.get() == ClientState::Failed);
    if w.writing.get() || failed {
        return;
    }
    let Some(head) = w.writes.borrow().front().cloned() else { return };
    w.writing.set(true);
    let writer = w.clone();
    w.input.write_bytes_async(&head, gl::Priority::DEFAULT, Some(&w.cancellable), move |res| on_written(writer, res));
}

/// A framed message as bytes
fn framed_bytes(body: &[u8]) -> gl::Bytes {
    gl::Bytes::from_owned(lsp_frame_bytes(body))
}

impl LspClient {
    /// Frame and write a complete message (up to a NUL, as C strings went)
    fn send_now(&self, body: Vec<u8>) {
        let mut body = glib::until_nul(&body).to_vec();
        if let Some((local, remote)) = &self.0.map {
            // the paths as the remote machine knows them
            body = lsp_map_paths(&body, Some(local), Some(remote));
        }
        let w = &self.0.writer;
        w.writes.borrow_mut().push_back(framed_bytes(&body));
        write_next(w);
    }

    /// Write now, or once initialized
    fn send(&self, body: Vec<u8>) {
        match self.0.state.get() {
            ClientState::Failed => {}
            ClientState::Starting => self.0.queued.borrow_mut().push_back(body),
            _ => self.send_now(body),
        }
    }
}

// --- Reading ---

impl LspClient {
    fn fail(&self) {
        let inner = &self.0;
        if inner.state.get() == ClientState::Failed {
            return;
        }
        // Failed first: the answers below must not fail it again
        inner.state.set(ClientState::Failed);
        inner.cancellable.cancel();
        inner.writer.cancellable.cancel();
        // Pending answers will never come
        let pending = std::mem::take(&mut *inner.pending.borrow_mut());
        for func in pending.into_values().flatten() {
            func(self, None);
        }
        inner.queued.borrow_mut().clear();
        if let Some(on_state) = &inner.on_state {
            on_state(self, ClientState::Failed);
        }
    }

    fn on_initialized(&self, msg: Option<&LspMessage>) {
        let Some(msg) = msg.filter(|m| m.error().is_none()) else {
            self.fail();
            return;
        };
        let _ = self.0.caps.set(lsp_parse_capabilities(msg.result()));
        self.send_now(lsp_notification("initialized", Some(b"{}")));
        // Push an empty configuration so servers that wait for it (e.g. pyright)
        // finish workspace initialization and publish diagnostics
        self.send_now(lsp_notification("workspace/didChangeConfiguration", Some(b"{\"settings\":{}}")));
        self.0.state.set(ClientState::Ready);
        loop {
            let body = self.0.queued.borrow_mut().pop_front();
            let Some(body) = body else { break };
            self.send_now(body);
        }
        if let Some(on_state) = &self.0.on_state {
            on_state(self, ClientState::Ready);
        }
    }

    fn handle(&self, m: &LspMessage) {
        if let Some(method) = &m.method {
            if let Some(id_json) = &m.id_json {
                // A server request: answer it so the server does not wait
                let mut result = None;
                if method == b"workspace/configuration" {
                    let n = m.params().and_then(|p| p.get(b"items")).map_or(0, JsonValue::len);
                    let mut arr = b"[".to_vec();
                    for i in 0..n {
                        arr.extend_from_slice(if i > 0 { b",{}" } else { b"{}" });
                    }
                    arr.push(b']');
                    result = Some(arr);
                } else {
                    let on_request = self.0.on_request.borrow().clone();
                    if let Some(on_request) = on_request {
                        result = on_request(self, m);
                    }
                }
                self.send_now(lsp_reply(Some(id_json), result.as_deref()));
            }
            let on_notify = self.0.on_notify.borrow().clone();
            if let Some(on_notify) = on_notify {
                on_notify(self, m);
            }
            return;
        }
        if m.id < 0 {
            return;
        }
        let func = self.0.pending.borrow_mut().remove(&m.id);
        if let Some(Some(func)) = func {
            func(self, if m.error().is_none() { Some(m) } else { None });
        }
    }

    /// A chunk read (or the end, or an error)
    fn on_read(&self, res: Result<gl::Bytes, gl::Error>) {
        let bytes = match res {
            Ok(b) if !b.is_empty() => b,
            _ => {
                self.fail();
                return;
            }
        };
        self.0.reader.borrow_mut().feed(&bytes);
        drop(bytes);
        while self.0.state.get() != ClientState::Failed {
            let next = self.0.reader.borrow_mut().next_message();
            let Some((mut body, _)) = next else { break };
            if let Some((local, remote)) = &self.0.map {
                // the remote machine's paths as seen here
                body = lsp_map_paths(&body, Some(remote), Some(local));
            }
            if let Some(msg) = lsp_message_parse(&body) {
                self.handle(&msg);
            }
        }
        if self.0.state.get() != ClientState::Failed {
            read_next(&self.0);
        }
    }
}

fn read_next(inner: &Rc<Inner>) {
    let weak = Rc::downgrade(inner);
    inner.output.read_bytes_async(READ_CHUNK, gl::Priority::DEFAULT, Some(&inner.cancellable), move |res| {
        if res.as_ref().err().is_some_and(|e| e.matches(gio::IOErrorEnum::Cancelled)) {
            return; // the client is gone
        }
        if let Some(inner) = weak.upgrade() {
            LspClient(inner).on_read(res);
        }
    });
}

// --- Life cycle ---

impl LspClient {
    fn add_pending(&self, func: Option<LspResponseFunc>) -> i64 {
        let id = self.0.next_id.get();
        self.0.next_id.set(id + 1);
        self.0.pending.borrow_mut().insert(id, func);
        id
    }

    /// A server run with argv (its first word the program) in the project
    /// root; on_state told when it is ready or fails
    pub fn new(argv: &[&[u8]], root: Option<&[u8]>, on_state: Option<LspStateFunc>) -> Result<LspClient, gl::Error> {
        LspClient::new_mapped(argv, root, None, on_state)
    }

    /// As new(), for a server on a remote machine when map gives the
    /// machine's folder here and there: the paths of the messages mapped
    /// between them, the command not run in root (not here)
    pub fn new_mapped(
        argv: &[&[u8]],
        root: Option<&[u8]>,
        map: Option<(&[u8], &[u8])>,
        on_state: Option<LspStateFunc>,
    ) -> Result<LspClient, gl::Error> {
        let Some(program) = argv.first() else {
            return Err(gl::Error::new(gio::IOErrorEnum::InvalidArgument, "No server command"));
        };
        let args: Vec<std::path::PathBuf> = argv.iter().map(|a| glib::path_from_bytes(a)).collect();
        let launcher = gio::SubprocessLauncher::new(
            gio::SubprocessFlags::STDIN_PIPE | gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
        );
        // A remote machine's folder is not here (the command goes there itself)
        if let (Some(root), None) = (root, map) {
            launcher.set_cwd(glib::path_from_bytes(root));
        }
        let argv_os: Vec<&OsStr> = args.iter().map(|a| a.as_os_str()).collect();
        let proc_ = launcher.spawn(&argv_os)?;
        let (Some(input), Some(output)) = (proc_.stdin_pipe(), proc_.stdout_pipe()) else {
            return Err(gl::Error::new(gio::IOErrorEnum::Failed, "No server pipes"));
        };
        let inner = Rc::new(Inner {
            proc_,
            output,
            cancellable: gio::Cancellable::new(),
            reader: RefCell::new(LspReader::new()),
            state: Cell::new(ClientState::Starting),
            caps: OnceCell::new(),
            root: root.map(<[u8]>::to_vec),
            program: glib::basename(program).to_vec(),
            on_state,
            on_notify: RefCell::new(None),
            on_request: RefCell::new(None),
            next_id: Cell::new(1),
            pending: RefCell::new(BTreeMap::new()),
            queued: RefCell::new(VecDeque::new()),
            writer: Rc::new(Writer {
                client: RefCell::new(Weak::new()),
                input,
                cancellable: gio::Cancellable::new(),
                writes: RefCell::new(VecDeque::new()),
                writing: Cell::new(false),
            }),
            documents: RefCell::new(BTreeMap::new()),
            map: map.map(|(l, r)| (l.to_vec(), r.to_vec())),
            command_at: Cell::new(None),
        });
        inner.writer.client.replace(Rc::downgrade(&inner));
        let c = LspClient(inner);
        // No pid for a server on another machine: it is not one of its processes
        let pid = if map.is_some() { 0 } else { std::process::id() as i32 };
        let params = lsp_params_initialize(pid, root.unwrap_or(b"/"));
        let id = c.add_pending(Some(Box::new(LspClient::on_initialized)));
        c.send_now(lsp_request(id, "initialize", Some(&params)));
        read_next(&c.0);
        Ok(c)
    }

    /// The function told of the server's notifications (and requests)
    pub fn set_notify_func(&self, func: Option<LspNotifyFunc>) {
        self.0.on_notify.replace(func);
    }

    /// The function answering the server's requests
    pub fn set_request_func(&self, func: Option<LspRequestFunc>) {
        self.0.on_request.replace(func);
    }

    /// LSP_CLIENT_STARTING, READY or FAILED
    pub fn state(&self) -> ClientState {
        self.0.state.get()
    }

    /// The server's capabilities, once it is ready
    pub fn capabilities(&self) -> Option<&LspCapabilities> {
        if self.0.state.get() == ClientState::Ready {
            self.0.caps.get()
        } else {
            None
        }
    }

    /// Whether the server may make edit: one on a remote machine changes the
    /// files of that machine only, never those here
    pub fn may_edit(&self, edit: &LspWorkspaceEdit) -> bool {
        self.0.map.as_ref().is_none_or(|(here, _)| edit.inside(here))
    }

    /// The user runs a command of the server: it may ask for edits
    pub fn command_started(&self) {
        self.0.command_at.set(Some(Instant::now()));
    }

    /// Whether an edit the server asks for can come from a command of the user
    pub fn command_recent(&self) -> bool {
        self.0.command_at.get().is_some_and(|t| t.elapsed() < COMMAND_EDITS)
    }

    /// The project root, as seen here
    pub fn root(&self) -> Option<&[u8]> {
        self.0.root.as_deref()
    }

    /// The server's name: the one it gives, else its program's
    pub fn name(&self) -> Vec<u8> {
        match self.0.caps.get().and_then(|c| c.server_name.as_ref()) {
            Some(name) => name.as_bytes().to_vec(),
            None => self.0.program.clone(),
        }
    }

    /// Send a request (sent once the server is initialized); func gets the
    /// answer. Returns its id, 0 when the client failed (func dropped).
    pub fn request(&self, method: &str, params: Option<&[u8]>, func: Option<LspResponseFunc>) -> i64 {
        if self.0.state.get() == ClientState::Failed {
            return 0;
        }
        let id = self.add_pending(func);
        self.send(lsp_request(id, method, params));
        id
    }

    /// Cancel a request: its function dropped, never called
    pub fn cancel(&self, id: i64) {
        if id <= 0 {
            return;
        }
        let removed = self.0.pending.borrow_mut().remove(&id);
        if removed.is_some() {
            let params = lsp_params_cancel(id);
            self.send(lsp_notification("$/cancelRequest", Some(&params)));
        }
    }

    /// Send a notification
    pub fn notify(&self, method: &str, params: Option<&[u8]>) {
        self.send(lsp_notification(method, params));
    }

    /// Open path with text on the server, or send its change (nothing when
    /// the text did not change)
    pub fn sync_document(&self, path: &[u8], text: &[u8]) {
        if self.0.state.get() == ClientState::Failed {
            return;
        }
        let digest = gl::Checksum::new(gl::ChecksumType::Sha1).and_then(|mut sum| {
            sum.update(text);
            sum.string()
        });
        let (params, method) = {
            let mut docs = self.0.documents.borrow_mut();
            match docs.get_mut(path) {
                None => {
                    docs.insert(path.to_vec(), Document { version: 1, digest });
                    (lsp_params_did_open(path, lsp_language_id(path), 1, text), "textDocument/didOpen")
                }
                Some(doc) if doc.digest != digest => {
                    doc.version += 1;
                    doc.digest = digest;
                    (lsp_params_did_change(path, doc.version, text), "textDocument/didChange")
                }
                Some(_) => return,
            }
        };
        self.send(lsp_notification(method, Some(&params)));
    }

    /// Close path on the server (when it was open)
    pub fn close_document(&self, path: &[u8]) {
        let removed = self.0.documents.borrow_mut().remove(path);
        if removed.is_none() {
            return;
        }
        let params = lsp_params_did_close(path);
        self.send(lsp_notification("textDocument/didClose", Some(&params)));
    }

    /// The paths open on the server
    pub fn documents(&self) -> Vec<Vec<u8>> {
        self.0.documents.borrow().keys().cloned().collect()
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.cancellable.cancel();
        let w = self.writer.clone();
        if self.state.get() == ClientState::Ready {
            let msgs = [lsp_request(self.next_id.get(), "shutdown", None), lsp_notification("exit", None)];
            for m in msgs {
                if w.writing.get() {
                    // The stream takes one write at a time: after the one under way
                    w.writes.borrow_mut().push_back(framed_bytes(&m));
                } else {
                    // Synchronous writes (small messages): done even at exit
                    let _ = w.input.write_all(&lsp_frame_bytes(&m), None::<&gio::Cancellable>);
                }
            }
        } else {
            w.cancellable.cancel();
        }
        if !w.writing.get() {
            w.close(); // else on_written() does
        }
        // Reap the process; kill it if it does not exit by itself
        let timeout: Rc<Cell<Option<gl::SourceId>>> = Rc::default();
        let proc_ = self.proc_.clone();
        let t = timeout.clone();
        timeout.set(Some(gl::timeout_add_local_once(Duration::from_millis(EXIT_DELAY_MS), move || {
            // This source ends here: the wait must not remove it
            t.take();
            proc_.force_exit();
        })));
        let proc_ = self.proc_.clone();
        self.proc_.wait_async(None::<&gio::Cancellable>, move |_| {
            let _owned = proc_; // the wait owns the process
            if let Some(id) = timeout.take() {
                id.remove();
            }
        });
        // The pending answers' functions dropped with the client
    }
}
