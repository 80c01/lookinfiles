//! A Jupyter kernel through the bridge script (jupyter/ipynb_kernel.rs):
//! the bridge's stdout read line by line (GDataInputStream), its stdin
//! written with GIO, its stderr's end kept to say why it stopped; the
//! installed kernels listed by another run of the bridge.

#![forbid(unsafe_code)]

use crate::formats::json_view::{self as jv, JsonValue};
use crate::glib::{self, c_int_of};
use gtk4::gio::{self, prelude::*};
use gtk4::glib as g;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::rc::Rc;
use std::time::Duration;

const ERR_TAIL_BYTES: usize = 2048; // the end of the bridge's stderr kept: why it stopped
const ERR_WAIT_MS: u64 = 500; // after the end of its stdout, for the rest of its stderr
const ERR_CHUNK: usize = 1024; // one read of its stderr

// IpynbKernelState
/// The state of a kernel
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KernelState {
    #[default]
    Off,
    Starting,
    Idle,
    Busy,
    Dead,
}

/// A callback of a cell and some text
pub type CellText = Box<dyn Fn(u32, &[u8])>;
/// The started callback: kernelspec, language_info and display (none when
/// the bridge did not say), the Python and its environment ("" when unknown)
pub type Started = Box<dyn Fn(Option<&[u8]>, Option<&[u8]>, Option<&[u8]>, &[u8], &[u8])>;
/// The complete callback: a request, its matches and their kinds (as many,
/// "" when unknown), the start and end of the text they replace
pub type Completed = Box<dyn Fn(u32, &[Vec<u8>], &[Vec<u8>], i32, i32)>;

/// What a kernel tells its owner; none is called once the kernel is dropped
#[derive(Default)]
pub struct IpynbKernelCallbacks {
    /// The new IpynbKernelState
    pub state_changed: Option<Box<dyn Fn(KernelState)>>,
    pub started: Option<Started>,
    /// A code ("exited", "no-kernel", "command"...) and a message
    pub failed: Option<Box<dyn Fn(&[u8], &[u8])>>,
    /// A cell and its execution count (-1: none)
    pub execute_input: Option<Box<dyn Fn(u32, i32)>>,
    /// A cell and one output as JSON
    pub output: Option<CellText>,
    /// A cell, and whether to wait for its next output
    pub clear_output: Option<Box<dyn Fn(u32, bool)>>,
    /// A cell and its status ("ok", "error"...)
    pub done: Option<CellText>,
    /// A prompt, and whether it asks for a password
    pub input_request: Option<Box<dyn Fn(&[u8], bool)>>,
    pub complete: Option<Completed>,
}

/// An installed kernel
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IpynbKernelSpec {
    pub name: Vec<u8>,
    pub display_name: Vec<u8>,
    pub language: Vec<u8>,
}

/// Why the kernels could not be listed: a code and a message
pub type IpynbKernelListError = (Vec<u8>, Vec<u8>);

/// What the listing gives
pub type IpynbKernelListFunc = Box<dyn FnOnce(Result<Vec<IpynbKernelSpec>, IpynbKernelListError>)>;

/// The streams of the bridge, and what goes through them
#[derive(Default)]
struct Io {
    proc_: Option<gio::Subprocess>,
    out: Option<gio::DataInputStream>, // the bridge's events
    input: Option<gio::OutputStream>,  // its commands
    err: Option<gio::InputStream>,     // its stderr (Python tracebacks, ssh errors)
    err_tail: Vec<u8>,                 // the end of it
    err_ended: bool,
    out_ended: bool,               // the bridge exited: told once its stderr is read
    err_wait: Option<g::SourceId>, // stderr not ended in time
    writes: VecDeque<Vec<u8>>,     // command lines waiting
    writing: bool,                 // a line is being written
}

/// What the owner and each operation in flight share
struct Inner {
    cb: IpynbKernelCallbacks,
    freed: Cell<bool>, // the owner let go: no more callbacks
    state: Cell<KernelState>,
    cancel: gio::Cancellable,
    io: RefCell<Io>,
}

/// A kernel; dropping it stops the callbacks, and the bridge once nothing is
/// in flight (its stdin closes)
pub struct IpynbKernel(Rc<Inner>);

impl Drop for IpynbKernel {
    fn drop(&mut self) {
        self.0.freed.set(true);
        self.0.cancel.cancel();
    }
}

impl Inner {
    fn set_state(&self, state: KernelState) {
        if self.state.get() == state {
            return;
        }
        self.state.set(state);
        if let (false, Some(f)) = (self.freed.get(), &self.cb.state_changed) {
            f(state);
        }
    }

    fn failed(&self, code: &[u8], message: Option<&[u8]>) {
        if let (false, Some(f)) = (self.freed.get(), &self.cb.failed) {
            f(glib::until_nul(code), glib::until_nul(message.unwrap_or_default()));
        }
    }
}

// --- Commands ---

/// s as a JSON string (the bridge's reading of it)
fn append_string(out: &mut Vec<u8>, s: &[u8]) {
    out.push(b'"');
    for &c in s {
        match c {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            c if c < 0x20 => out.extend_from_slice(format!("\\u{c:04x}").as_bytes()),
            c => out.push(c),
        }
    }
    out.push(b'"');
}

impl Inner {
    fn write_next(self: &Rc<Self>) {
        let (input, line) = {
            let mut io = self.io.borrow_mut();
            if io.writing {
                return;
            }
            let Some(input) = io.input.clone() else { return };
            let Some(line) = io.writes.pop_front() else { return };
            io.writing = true;
            (input, line)
        };
        let kr = self.clone();
        input.write_all_async(line, g::Priority::DEFAULT, Some(&self.cancel), move |res| {
            let ok = matches!(res, Ok((_, _, None)));
            {
                let mut io = kr.io.borrow_mut();
                io.writing = false;
                if !ok {
                    // The bridge is gone (its end of stdout says so) or we are freed
                    io.writes.clear();
                }
            }
            if ok && !kr.freed.get() {
                kr.write_next();
            }
        });
    }
}

/// A value of a command: a number ("id", "pos") or a string
enum Arg<'a> {
    Num(u32),
    Str(&'a [u8]),
}

impl Inner {
    /// Send {"op": op, then the key / value pairs}
    fn send(self: &Rc<Self>, op: &[u8], args: &[(&[u8], Arg)]) {
        if self.io.borrow().input.is_none() {
            return;
        }
        let mut line = b"{\"op\": ".to_vec();
        append_string(&mut line, op);
        for (key, value) in args {
            line.extend_from_slice(b", ");
            append_string(&mut line, key);
            line.extend_from_slice(b": ");
            match value {
                Arg::Num(n) => line.extend_from_slice(n.to_string().as_bytes()),
                Arg::Str(s) => append_string(&mut line, glib::until_nul(s)),
            }
        }
        line.extend_from_slice(b"}\n");
        self.io.borrow_mut().writes.push_back(line);
        self.write_next();
    }
}

// --- Events ---

/// The string of a member, up to a NUL
fn member_string(v: &JsonValue, key: &[u8]) -> Option<Vec<u8>> {
    v.get(key).and_then(JsonValue::string).map(|s| glib::until_nul(&s).to_vec())
}

fn member_number(v: &JsonValue, key: &[u8]) -> f64 {
    v.get(key).map_or(0.0, JsonValue::number)
}

fn member_uint(v: &JsonValue, key: &[u8]) -> u32 {
    let n = member_number(v, key);
    if n > 0.0 && n < u32::MAX as f64 {
        n as u32
    } else {
        0
    }
}

fn member_int(v: &JsonValue, key: &[u8]) -> i32 {
    let n = member_number(v, key);
    if n > 0.0 && n < i32::MAX as f64 {
        n as i32
    } else {
        0
    }
}

fn member_true(v: &JsonValue, key: &[u8]) -> bool {
    member_string(v, key).as_deref() == Some(b"true")
}

/// The strings of an array member, n of them (or its length, n 0); items
/// that are not strings are ""
fn member_strv(v: &JsonValue, key: &[u8], n: usize) -> Vec<Vec<u8>> {
    let array = v.get(key).filter(|a| a.kind() == jv::ARRAY);
    let len = array.map_or(0, JsonValue::len);
    let n = if n == 0 { len } else { n };
    (0..n)
        .map(|i| {
            array
                .and_then(|a| a.item(i))
                .and_then(JsonValue::string)
                .map(|s| glib::until_nul(&s).to_vec())
                .unwrap_or_default()
        })
        .collect()
}

impl Inner {
    fn handle_event(&self, line: &[u8]) {
        let Ok(v) = JsonValue::parse(line) else { return };
        if v.kind() != jv::OBJECT {
            return;
        }
        let ev = member_string(&v, b"ev");
        let cell = member_uint(&v, b"id");
        let live = !self.freed.get();
        match ev.as_deref() {
            Some(b"status") => match member_string(&v, b"state").as_deref() {
                Some(b"starting") => self.set_state(KernelState::Starting),
                Some(b"idle") => self.set_state(KernelState::Idle),
                Some(b"busy") => self.set_state(KernelState::Busy),
                Some(b"dead") => self.set_state(KernelState::Dead),
                _ => {}
            },
            Some(b"started") => {
                let spec = member_string(&v, b"kernelspec");
                let info = member_string(&v, b"language_info");
                let display = member_string(&v, b"display");
                let python = member_string(&v, b"python").unwrap_or_default();
                let env = member_string(&v, b"env").unwrap_or_default();
                if let (true, Some(f)) = (live, &self.cb.started) {
                    f(spec.as_deref(), info.as_deref(), display.as_deref(), &python, &env);
                }
            }
            Some(b"error") => {
                let code = member_string(&v, b"code");
                let message = member_string(&v, b"message");
                if code.as_deref() != Some(b"command") {
                    self.set_state(KernelState::Off);
                }
                self.failed(code.as_deref().unwrap_or(b"start"), message.as_deref());
            }
            Some(b"execute_input") => {
                let n = v.get(b"count").filter(|c| c.kind() == jv::NUMBER).map_or(-1, |c| c_int_of(c.number()));
                if let (true, Some(f)) = (live, &self.cb.execute_input) {
                    f(cell, n);
                }
            }
            Some(b"output") => {
                if let (Some(json), true, Some(f)) = (member_string(&v, b"json"), live, &self.cb.output) {
                    f(cell, &json);
                }
            }
            Some(b"clear_output") => {
                if let (true, Some(f)) = (live, &self.cb.clear_output) {
                    f(cell, member_true(&v, b"wait"));
                }
            }
            Some(b"done") => {
                let status = member_string(&v, b"status").unwrap_or_else(|| b"ok".to_vec());
                if let (true, Some(f)) = (live, &self.cb.done) {
                    f(cell, &status);
                }
            }
            Some(b"complete") => {
                let matches = member_strv(&v, b"matches", 0);
                let kinds = member_strv(&v, b"kinds", matches.len());
                if let (true, Some(f)) = (live, &self.cb.complete) {
                    f(cell, &matches, &kinds, member_int(&v, b"start"), member_int(&v, b"end"));
                }
            }
            Some(b"input_request") => {
                let prompt = member_string(&v, b"prompt").unwrap_or_default();
                if let (true, Some(f)) = (live, &self.cb.input_request) {
                    f(&prompt, member_true(&v, b"password"));
                }
            }
            _ => {}
        }
    }
}

/// What the bridge wrote to stderr last (whole lines, valid UTF-8, trimmed),
/// or None
fn err_message(text: &[u8]) -> Option<Vec<u8>> {
    let mut text = text;
    if text.len() > ERR_TAIL_BYTES {
        let start = text.len() - ERR_TAIL_BYTES;
        let from = text[start..].iter().position(|&c| c == b'\n').map_or(start, |nl| start + nl + 1);
        text = &text[from..];
    }
    let s = glib::make_valid(text);
    let s = glib::strip(&s);
    if s.is_empty() {
        None
    } else {
        Some(s.to_vec())
    }
}

impl Inner {
    /// The bridge exited, and its stderr is read (or took too long)
    fn exited(&self) {
        let wait = self.io.borrow_mut().err_wait.take();
        if let Some(wait) = wait {
            wait.remove(); // its reference goes with it (the caller holds one)
        }
        let was_on = self.state.get() != KernelState::Off;
        self.set_state(KernelState::Off);
        self.io.borrow_mut().input = None;
        if !was_on {
            return;
        }
        let why = err_message(&self.io.borrow().err_tail);
        self.failed(b"exited", why.as_deref());
    }

    fn read_err(self: &Rc<Self>) {
        let Some(err) = self.io.borrow().err.clone() else { return };
        let kr = self.clone();
        err.read_async(vec![0u8; ERR_CHUNK], g::Priority::DEFAULT, Some(&self.cancel), move |res| {
            if kr.freed.get() {
                return;
            }
            if let Ok((buf, n @ 1..)) = res {
                {
                    let mut io = kr.io.borrow_mut();
                    io.err_tail.extend_from_slice(&buf[..n]);
                    // Keep the end only
                    if io.err_tail.len() > 2 * ERR_TAIL_BYTES {
                        let cut = io.err_tail.len() - ERR_TAIL_BYTES;
                        io.err_tail.drain(..cut);
                    }
                }
                kr.read_err();
                return;
            }
            let out_ended = {
                let mut io = kr.io.borrow_mut();
                io.err_ended = true;
                io.out_ended
            };
            if out_ended {
                kr.exited();
            }
        });
    }

    /// The end of the bridge's stdout: it exited (or crashed)
    fn out_ended(self: &Rc<Self>, error: Option<g::Error>) {
        let err_ended = {
            let mut io = self.io.borrow_mut();
            if let (Some(e), true) = (error, io.err_tail.is_empty()) {
                io.err_tail.extend_from_slice(e.message().as_bytes());
            }
            io.out_ended = true;
            io.err_ended
        };
        if err_ended {
            self.exited();
            return;
        }
        let kw = self.clone();
        let id = g::timeout_add_local_once(Duration::from_millis(ERR_WAIT_MS), move || {
            kw.io.borrow_mut().err_wait = None;
            if !kw.freed.get() {
                kw.exited();
            }
        });
        self.io.borrow_mut().err_wait = Some(id);
    }

    fn read_line(self: &Rc<Self>) {
        let Some(out) = self.io.borrow().out.clone() else { return };
        let kr = self.clone();
        out.read_line_utf8_async(g::Priority::DEFAULT, Some(&self.cancel), move |res| {
            if kr.freed.get() {
                return;
            }
            let line = match res {
                Ok(Some(line)) => line,
                Ok(None) => return kr.out_ended(None),
                Err(e) => return kr.out_ended(Some(e)),
            };
            kr.handle_event(line.as_bytes());
            if kr.freed.get() || kr.io.borrow().out.is_none() {
                return;
            }
            // The next line
            kr.read_line();
        });
    }
}

/// Arguments or environment entries as the OS takes them
fn os_strings(v: &[&[u8]]) -> Vec<OsString> {
    v.iter().map(|s| glib::path_from_bytes(glib::until_nul(s)).into_os_string()).collect()
}

/// The bridge run with its pipes, in environment envp (none: this one)
fn spawn_bridge(argv: &[&[u8]], envp: Option<&[&[u8]]>) -> Result<gio::Subprocess, g::Error> {
    let launcher = gio::SubprocessLauncher::new(
        gio::SubprocessFlags::STDIN_PIPE | gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE,
    );
    if let Some(envp) = envp {
        launcher.set_environ(&os_strings(envp));
    }
    let argv = os_strings(argv);
    launcher.spawn(&argv.iter().map(OsString::as_os_str).collect::<Vec<_>>())
}

impl IpynbKernel {
    pub fn new(callbacks: IpynbKernelCallbacks) -> Self {
        IpynbKernel(Rc::new(Inner {
            cb: callbacks,
            freed: Cell::new(false),
            state: Cell::new(KernelState::Off),
            cancel: gio::Cancellable::new(),
            io: RefCell::new(Io::default()),
        }))
    }

    /// The IpynbKernelState
    pub fn state(&self) -> KernelState {
        self.0.state.get()
    }

    /// Run the bridge (argv) in environment envp (none: this one), starting
    /// kernel_name in cwd ("": the bridge's choices); Ok when it runs
    /// already
    pub fn start(
        &self,
        argv: &[&[u8]],
        envp: Option<&[&[u8]]>,
        kernel_name: &[u8],
        cwd: &[u8],
    ) -> Result<(), g::Error> {
        let k = &self.0;
        if k.io.borrow().proc_.is_some() {
            return Ok(());
        }
        let proc_ = spawn_bridge(argv, envp)?;
        {
            let mut io = k.io.borrow_mut();
            io.input = proc_.stdin_pipe();
            io.out = proc_.stdout_pipe().map(|out| {
                let data = gio::DataInputStream::new(&out);
                data.set_newline_type(gio::DataStreamNewlineType::Lf);
                data
            });
            io.err = proc_.stderr_pipe();
            io.proc_ = Some(proc_);
        }
        k.set_state(KernelState::Starting);
        k.send(b"start", &[(b"kernel", Arg::Str(kernel_name)), (b"cwd", Arg::Str(cwd))]);
        k.read_line();
        k.read_err();
        Ok(())
    }

    /// Run code as the cell's
    pub fn execute(&self, cell: u32, code: &[u8]) {
        self.0.send(b"execute", &[(b"id", Arg::Num(cell)), (b"code", Arg::Str(code))]);
    }

    /// Answer an input request
    pub fn input(&self, value: &[u8]) {
        self.0.send(b"input", &[(b"value", Arg::Str(value))]);
    }

    /// Ask for the completions of code at cursor (in characters)
    pub fn complete(&self, request: u32, code: &[u8], cursor: i32) {
        self.0.send(
            b"complete",
            &[(b"id", Arg::Num(request)), (b"code", Arg::Str(code)), (b"pos", Arg::Num(cursor.max(0) as u32))],
        );
    }

    pub fn interrupt(&self) {
        self.0.send(b"interrupt", &[]);
    }

    pub fn restart(&self) {
        self.0.send(b"restart", &[]);
    }
}

// --- The installed kernels ---

impl IpynbKernelSpec {
    /// The notebook's "kernelspec"
    pub fn to_json(&self) -> Vec<u8> {
        let mut out = b"{\"display_name\": ".to_vec();
        append_string(&mut out, glib::until_nul(&self.display_name));
        out.extend_from_slice(b", \"language\": ");
        append_string(&mut out, glib::until_nul(&self.language));
        out.extend_from_slice(b", \"name\": ");
        append_string(&mut out, glib::until_nul(&self.name));
        out.push(b'}');
        out
    }

    /// The notebook's "language_info", or none without a language
    pub fn language_info(&self) -> Option<Vec<u8>> {
        let language = glib::until_nul(&self.language);
        if language.is_empty() {
            return None;
        }
        let mut out = b"{\"name\": ".to_vec();
        append_string(&mut out, language);
        out.push(b'}');
        Some(out)
    }
}

/// The kernels of the bridge's events (out), or a code and a message; the
/// message of an error event (one without a code does not stop the reading)
fn parse_list(out: &[u8], err: Option<&[u8]>) -> Result<Vec<IpynbKernelSpec>, IpynbKernelListError> {
    let (mut code, mut message) = (None, None);
    for line in out.split(|&c| c == b'\n') {
        if code.is_some() {
            break;
        }
        let Ok(v) = JsonValue::parse(line) else { continue };
        if v.kind() != jv::OBJECT {
            continue;
        }
        match member_string(&v, b"ev").as_deref() {
            Some(b"error") => {
                code = member_string(&v, b"code");
                message = member_string(&v, b"message");
            }
            Some(b"kernels") => {
                let list = v.get(b"kernels").filter(|l| l.kind() == jv::ARRAY);
                let n = list.map_or(0, JsonValue::len);
                let mut specs = Vec::new();
                for item in (0..n).filter_map(|i| list.and_then(|l| l.item(i))) {
                    let Some(name) = member_string(item, b"name").filter(|n| !n.is_empty()) else { continue };
                    specs.push(IpynbKernelSpec {
                        display_name: member_string(item, b"display_name").unwrap_or_else(|| name.clone()),
                        language: member_string(item, b"language").unwrap_or_default(),
                        name,
                    });
                }
                return Ok(specs);
            }
            _ => {}
        }
    }
    match code {
        Some(code) => Err((code, message.unwrap_or_default())),
        None => Err((b"exited".to_vec(), err.and_then(err_message).unwrap_or_default())),
    }
}

/// g_strndup() of a GBytes: up to its first NUL
fn bytes_text(b: Option<&g::Bytes>) -> Option<Vec<u8>> {
    b.map(|b| glib::until_nul(b).to_vec())
}

/// List the kernels the bridge (argv) finds, in environment envp (none:
/// this one); done is called in the main loop, unless cancel is cancelled
pub fn ipynb_kernel_list(
    argv: &[&[u8]],
    envp: Option<&[&[u8]]>,
    cancel: Option<&gio::Cancellable>,
    done: IpynbKernelListFunc,
) {
    let mut args = argv.to_vec();
    args.push(b"--list");
    let cancel = cancel.cloned();
    let proc_ = match spawn_bridge(&args, envp) {
        Ok(proc_) => proc_,
        Err(error) => {
            // In the main loop, as when it runs
            g::idle_add_local_once(move || {
                if !cancel.as_ref().is_some_and(|c| c.is_cancelled()) {
                    done(Err((b"start".to_vec(), error.message().as_bytes().to_vec())));
                }
            });
            return;
        }
    };
    let none = g::Bytes::from_static(b""); // its stdin ends at once
    proc_.communicate_async(Some(&none), cancel.as_ref(), move |res| {
        let result = match res {
            // Bytes: stderr may be in the local code page (Windows)
            Ok((out, err)) => {
                let out = bytes_text(out.as_ref());
                let err = bytes_text(err.as_ref());
                parse_list(out.as_deref().unwrap_or_default(), err.as_deref())
            }
            Err(e) if e.matches(gio::IOErrorEnum::Cancelled) => return,
            Err(e) => Err((b"start".to_vec(), e.message().as_bytes().to_vec())),
        };
        done(result);
    });
}
