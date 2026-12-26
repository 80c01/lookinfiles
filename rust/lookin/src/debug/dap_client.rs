//! One debug adapter process (debug/dap_client.rs): GSubprocess pipes
//! read and written asynchronously with GIO on the thread-default main
//! context, framed as the LSP does (lsp_protocol), messages of dap_protocol.
#![forbid(unsafe_code)]

use crate::code::lsp_protocol::{lsp_frame_bytes, LspReader};
use crate::debug::dap_protocol::DapMessageKind;
use crate::debug::dap_protocol::{dap_message_parse, dap_request, dap_response_error, DapMessage};
use gtk4::gio::prelude::*;
use gtk4::{gio, glib};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsStr;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

const READ_CHUNK: usize = 65536;
const EXIT_DELAY_MS: u64 = 2000;

/// The answer to a request: None when the adapter went first
pub type DapResponseFunc = Box<dyn FnOnce(&DapClient, Option<&DapMessage>)>;
/// An event of the adapter
pub type DapEventFunc = Box<dyn Fn(&DapClient, &DapMessage)>;
/// Text the adapter wrote to its standard error
pub type DapErrorTextFunc = Box<dyn Fn(&DapClient, &str)>;
/// The adapter is gone (its output ended, or a write failed)
pub type DapGoneFunc = Box<dyn Fn(&DapClient)>;

struct State {
    reader: LspReader, // the framing is the LSP's
    gone: bool,
    next_seq: i64,
    pending: BTreeMap<i64, Option<DapResponseFunc>>,
    writes: VecDeque<glib::Bytes>, // framed messages to write
    writing: bool,
}

struct Inner {
    proc_: gio::Subprocess,
    input: gio::OutputStream, // adapter stdin
    output: gio::InputStream, // adapter stdout
    err: gio::InputStream,    // adapter stderr
    cancellable: gio::Cancellable,
    state: RefCell<State>,
    on_event: Option<DapEventFunc>,
    on_error_text: Option<DapErrorTextFunc>,
    on_gone: Option<DapGoneFunc>,
}

/// A debug adapter: the owner keeps it, the callbacks get a handle; it
/// ends (its input closed, killed 2 s later if still there) when the last
/// handle goes
#[derive(Clone)]
pub struct DapClient {
    inner: Rc<Inner>,
}

impl DapClient {
    /// Whether two handles are of the same adapter
    pub fn is(&self, other: &DapClient) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
    }

    /// Whether the adapter still runs
    pub fn alive(&self) -> bool {
        !self.inner.state.borrow().gone
    }
}

impl Inner {
    fn handle(self: &Rc<Self>) -> DapClient {
        DapClient { inner: self.clone() }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.cancellable.cancel();
        let _ = self.input.close(None::<&gio::Cancellable>);
        let timeout: Rc<Cell<Option<glib::SourceId>>> = Rc::new(Cell::new(None));
        let (t, p) = (timeout.clone(), self.proc_.clone());
        timeout.set(Some(glib::timeout_add_local_once(Duration::from_millis(EXIT_DELAY_MS), move || {
            t.set(None); // fired: nothing to remove
            p.force_exit();
        })));
        // The wait keeps the process
        self.proc_.wait_async(None::<&gio::Cancellable>, move |_| {
            if let Some(id) = timeout.take() {
                id.remove();
            }
        });
    }
}

impl Inner {
    /// The adapter is gone: the pending answers get None, then on_gone
    fn go(self: &Rc<Self>) {
        let pending = {
            let mut st = self.state.borrow_mut();
            if st.gone {
                return;
            }
            st.gone = true;
            std::mem::take(&mut st.pending)
        };
        self.cancellable.cancel();
        let c = self.handle();
        for (_, func) in pending {
            if let Some(func) = func {
                func(&c, None);
            }
        }
        if let Some(on_gone) = &self.on_gone {
            on_gone(&c);
        }
    }
}

fn is_cancelled(err: &glib::Error) -> bool {
    err.matches(gio::IOErrorEnum::Cancelled)
}

impl Inner {
    fn write_next(self: &Rc<Self>) {
        let head = {
            let mut st = self.state.borrow_mut();
            if st.writing || st.gone {
                return;
            }
            let Some(head) = st.writes.front().cloned() else { return };
            st.writing = true;
            head
        };
        let weak = Rc::downgrade(self);
        self.input.write_bytes_async(&head, glib::Priority::DEFAULT, Some(&self.cancellable), move |res| {
            if res.as_ref().is_err_and(is_cancelled) {
                return; // the client is gone
            }
            let Some(inner) = weak.upgrade() else { return };
            inner.state.borrow_mut().writing = false;
            let Ok(n) = res else {
                inner.go();
                return;
            };
            {
                let mut st = inner.state.borrow_mut();
                if let Some(head) = st.writes.pop_front() {
                    let size = head.len();
                    if (n as usize) < size {
                        st.writes.push_front(glib::Bytes::from_bytes(&head, n as usize..size));
                    }
                }
            }
            inner.write_next();
        });
    }

    /// Frame and write a message
    fn send(self: &Rc<Self>, body: &str) {
        {
            let mut st = self.state.borrow_mut();
            if st.gone {
                return;
            }
            st.writes.push_back(glib::Bytes::from_owned(lsp_frame_bytes(body.as_bytes())));
        }
        self.write_next();
    }

    fn dispatch(self: &Rc<Self>, msg: &DapMessage) {
        match msg.kind {
            DapMessageKind::Response => {
                let func = self.state.borrow_mut().pending.remove(&msg.request_seq);
                if let Some(Some(func)) = func {
                    func(&self.handle(), Some(msg));
                }
            }
            DapMessageKind::Event => {
                if let Some(on_event) = &self.on_event {
                    on_event(&self.handle(), msg);
                }
            }
            DapMessageKind::Request => {
                // runInTerminal, startDebugging: not done here
                let seq = {
                    let mut st = self.state.borrow_mut();
                    st.next_seq += 1;
                    st.next_seq - 1
                };
                let command = msg.command.as_deref().unwrap_or("");
                self.send(&dap_response_error(seq, msg.seq, command, "not supported by LookinFiles"));
            }
        }
    }

    fn read_next(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.output.read_bytes_async(READ_CHUNK, glib::Priority::DEFAULT, Some(&self.cancellable), move |res| {
            if res.as_ref().is_err_and(is_cancelled) {
                return;
            }
            let Some(inner) = weak.upgrade() else { return };
            let bytes = match res {
                Ok(b) if !b.is_empty() => b,
                _ => {
                    inner.go();
                    return;
                }
            };
            inner.state.borrow_mut().reader.feed(&bytes);
            loop {
                let next = {
                    let mut st = inner.state.borrow_mut();
                    if st.gone {
                        break;
                    }
                    st.reader.next_message()
                };
                let Some((body, _)) = next else { break };
                if let Some(msg) = dap_message_parse(&body) {
                    inner.dispatch(&msg);
                }
            }
            if !inner.state.borrow().gone {
                inner.read_next();
            }
        });
    }

    fn read_err_next(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.err.read_bytes_async(READ_CHUNK, glib::Priority::DEFAULT, Some(&self.cancellable), move |res| {
            if res.as_ref().is_err_and(is_cancelled) {
                return;
            }
            let Some(inner) = weak.upgrade() else { return };
            let bytes = match res {
                Ok(b) if !b.is_empty() => b,
                _ => return, // stdout's end says when the adapter is gone
            };
            let valid = crate::glib::make_valid(&bytes);
            let text = String::from_utf8_lossy(crate::glib::until_nul(&valid));
            if let Some(on_error_text) = &inner.on_error_text {
                on_error_text(&inner.handle(), &text);
            }
            inner.read_err_next();
        });
    }
}

/// Start an adapter: argv in cwd (None: here)
pub fn dap_client_new(
    argv: &[&OsStr],
    cwd: Option<&Path>,
    on_event: Option<DapEventFunc>,
    on_error_text: Option<DapErrorTextFunc>,
    on_gone: Option<DapGoneFunc>,
) -> Result<DapClient, glib::Error> {
    if argv.is_empty() {
        return Err(glib::Error::new(gio::IOErrorEnum::InvalidArgument, "No debug adapter command"));
    }
    let launcher = gio::SubprocessLauncher::new(
        gio::SubprocessFlags::STDIN_PIPE | gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE,
    );
    if let Some(cwd) = cwd {
        launcher.set_cwd(cwd);
    }
    let proc_ = launcher.spawn(argv)?;
    let (Some(input), Some(output), Some(err)) = (proc_.stdin_pipe(), proc_.stdout_pipe(), proc_.stderr_pipe()) else {
        return Err(glib::Error::new(gio::IOErrorEnum::Failed, "No debug adapter pipes"));
    };
    let inner = Rc::new(Inner {
        proc_,
        input,
        output,
        err,
        cancellable: gio::Cancellable::new(),
        state: RefCell::new(State {
            reader: LspReader::new(),
            gone: false,
            next_seq: 1,
            pending: BTreeMap::new(),
            writes: VecDeque::new(),
            writing: false,
        }),
        on_event,
        on_error_text,
        on_gone,
    });
    inner.read_next();
    inner.read_err_next();
    Ok(DapClient { inner })
}

impl DapClient {
    /// Send a request; func gets its answer. Returns its seq, 0 when the
    /// adapter is gone (func is then dropped)
    pub fn request(&self, command: &str, arguments: Option<&str>, func: Option<DapResponseFunc>) -> i64 {
        let inner = &self.inner;
        let seq = {
            let mut st = inner.state.borrow_mut();
            if st.gone {
                return 0;
            }
            let seq = st.next_seq;
            st.next_seq += 1;
            st.pending.insert(seq, func);
            seq
        };
        inner.send(&dap_request(seq, command, arguments));
        seq
    }
}
