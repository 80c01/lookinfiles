//! A build or test task run on a remote machine (tasks/task_remote.rs)

#![forbid(unsafe_code)]

use crate::core::ssh_process::Stopper;
use crate::core::ssh_session::ssh_session_quote;
use crate::core::vfs::{vfs_exec_bytes, vfs_mount_of, vfs_remote_dir, vfs_spawn_process};
use crate::gettext::tr;
use crate::glib;
use crate::tasks::task_def::TaskDef;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const PID_MARK: &[u8] = b"@@lookinfiles-task ";
/// Output read at a time
const READ_BYTES: usize = 65536;
/// The first line is the process number: never longer than this
const MAX_FIRST_LINE: usize = 256;

/// What a task tells its handler, on the main thread, in this order
pub enum TaskRemoteEvent<'a> {
    /// The folder of the command on the machine
    Ready(&'a [u8]),
    Output(&'a [u8]),
    /// The exit status and why it did not run, if it did not; the last call
    Done(i32, Option<&'a [u8]>),
}

type Handler = Rc<dyn Fn(TaskRemoteEvent<'_>)>;

thread_local! {
    /// The handlers of the tasks not done, by the number of the task (main
    /// thread: the tasks' threads only hold the number)
    static HANDLERS: RefCell<HashMap<u64, Handler>> = RefCell::new(HashMap::new());
    static LAST_ID: Cell<u64> = const { Cell::new(0) };
}

/// Forget the handler of task id: no call comes after
fn take_handler(id: u64) -> Option<Handler> {
    HANDLERS.try_with(|h| h.borrow_mut().remove(&id)).ok().flatten()
}

/// The process and its number on the machine (0: not known yet)
struct Running {
    proc: Option<Stopper>,
    pid: i32,
}

/// A task run on a machine: killed, and its handler dropped, when this is
pub struct TaskRemote(Arc<Shared>);

/// What the owner of a task, its thread and its events share
struct Shared {
    id: u64,
    /// The TaskRemote was dropped
    cancelled: AtomicBool,
    def: TaskDef,
    running: Mutex<Running>,
    /// The folder the machine is seen at and its absolute folder there (set
    /// before Ready)
    places: Mutex<Option<(Vec<u8>, Vec<u8>)>>,
}

impl TaskDef {
    /// The shell command running def on its machine: its process id first,
    /// then the task, errors merged into the output
    pub fn command_line(&self) -> Vec<u8> {
        let mut s = [&b"exec 2>&1; echo \""[..], PID_MARK, b"$$\"; exec"].concat();
        if !self.env.is_empty() {
            s.extend_from_slice(b" env");
            for e in &self.env {
                s.push(b' ');
                s.extend(ssh_session_quote(e));
            }
        }
        match self.detail.as_deref().filter(|_| self.shell) {
            Some(detail) => {
                s.extend_from_slice(b" sh -c ");
                s.extend(ssh_session_quote(detail));
            }
            None => {
                for a in &self.argv {
                    s.push(b' ');
                    s.extend(ssh_session_quote(a));
                }
            }
        }
        s
    }
}

/// The process number of the first line of output, 0 when it is not one
pub fn task_remote_parse_pid(line: &[u8]) -> i32 {
    let Some(rest) = line.strip_prefix(PID_MARK) else { return 0 };
    let pid = glib::ascii_strtoll(rest).0;
    if pid > 0 && pid < i32::MAX as i64 {
        pid as i32
    } else {
        0
    }
}

/// path with "/" separators (the paths of the machine read through the
/// parser have the local ones on Windows)
fn slashes(path: &[u8]) -> Vec<u8> {
    path.iter().map(|&c| if c == b'\\' { b'/' } else { c }).collect()
}

/// The local path of path of the machine whose folder remote_root is seen
/// at mount, None when it is not below remote_root
pub fn task_remote_map_path(remote_root: &[u8], mount: &[u8], path: &[u8]) -> Option<Vec<u8>> {
    let p = slashes(path);
    let mut root = slashes(remote_root);
    while root.len() > 1 && root.last() == Some(&b'/') {
        root.pop();
    }
    let n = root.len();
    let below = |rest: &[u8]| Some(glib::build_filename(mount, glib::until_nul(rest)));
    if root == b"/" && p.first() == Some(&b'/') {
        if p.len() > 1 {
            below(&p[1..])
        } else {
            Some(mount.to_vec())
        }
    } else if p.starts_with(&root) && matches!(p.get(n), None | Some(b'/')) {
        if p.get(n) == Some(&b'/') && p.len() > n + 1 {
            below(&p[n + 1..])
        } else {
            Some(mount.to_vec())
        }
    } else {
        None
    }
}

// --- Events, on the main thread ---

/// A TaskRemoteEvent on its way to the main thread
enum Event {
    Ready(Vec<u8>),
    Output(Vec<u8>),
    Done(i32, Option<Vec<u8>>),
}

/// An event of task id, on the main thread
fn on_event(id: u64, event: &Event) {
    let handler = match event {
        Event::Done(..) => take_handler(id),
        _ => HANDLERS.with(|h| h.borrow().get(&id).cloned()),
    };
    let Some(handler) = handler else { return }; // the task was dropped
    match event {
        Event::Ready(dir) => handler(TaskRemoteEvent::Ready(dir)),
        Event::Output(bytes) => handler(TaskRemoteEvent::Output(bytes)),
        Event::Done(status, error) => handler(TaskRemoteEvent::Done(*status, error.as_deref())),
    }
}

impl Shared {
    /// Hand an event to the main thread (in order: the same priority; a source
    /// of its own, as the main context could else run it in this thread)
    fn post(&self, event: Event) {
        let id = self.id;
        gtk4::glib::idle_add_full(gtk4::glib::Priority::DEFAULT, move || {
            on_event(id, &event);
            gtk4::glib::ControlFlow::Break
        });
    }
}

// --- The thread ---

impl Shared {
    /// The output read: the first line (the process number) kept back
    fn take_output(&self, first: &mut Vec<u8>, first_done: &mut bool, buf: &[u8]) {
        if *first_done {
            self.post(Event::Output(buf.to_vec()));
            return;
        }
        first.extend_from_slice(buf);
        let nl = first.iter().position(|&c| c == b'\n');
        if nl.is_none() && first.len() < MAX_FIRST_LINE {
            return;
        }
        *first_done = true;
        let mut skip = 0;
        if let Some(nl) = nl {
            // g_strndup(): up to a NUL
            let pid = task_remote_parse_pid(glib::until_nul(&first[..nl]));
            if pid > 0 {
                self.running.lock().unwrap_or_else(|e| e.into_inner()).pid = pid;
                skip = nl + 1;
            }
        }
        if first.len() > skip {
            self.post(Event::Output(first[skip..].to_vec()));
        }
        first.clear();
    }
}

impl TaskDef {
    /// The task's folders: where its machine is seen, that folder and the
    /// task's own on the machine; else why not
    fn places(&self) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>), Vec<u8>> {
        let no_place = || tr("the folder is not on a remote machine").as_bytes().to_vec();
        let mount = vfs_mount_of(&self.dir).ok_or_else(no_place)?;
        let root = vfs_remote_dir(&mount).map_err(|e| e.message().as_bytes().to_vec())?;
        let dir = vfs_remote_dir(&self.dir).map_err(|e| e.message().as_bytes().to_vec())?;
        Ok((mount, root, dir))
    }
}

impl Shared {
    fn run(&self) {
        let def = &self.def;
        let (mount, root, dir) = match def.places() {
            Ok(p) => p,
            Err(why) => return self.post(Event::Done(-1, Some(why))),
        };
        *self.places.lock().unwrap_or_else(|e| e.into_inner()) = Some((mount, root));
        if self.cancelled.load(Ordering::SeqCst) {
            return self.post(Event::Done(-1, None));
        }
        let mut process = match vfs_spawn_process(&def.dir, &def.command_line()) {
            Ok(p) => p,
            Err(e) => return self.post(Event::Done(-1, Some(e.message().as_bytes().to_vec()))),
        };
        self.running.lock().unwrap_or_else(|e| e.into_inner()).proc = Some(process.stopper());
        self.post(Event::Ready(dir));
        // No input: a question asked would wait forever
        if let Some(stdin) = process.try_stdin() {
            let _ = stdin.close(gtk4::gio::Cancellable::NONE);
        }
        let input = process.try_stdout();
        let mut buf = vec![0u8; READ_BYTES];
        let mut first = Vec::new();
        let mut first_done = false;
        while let Some(input) = &input {
            match input.read(&mut buf[..], gtk4::gio::Cancellable::NONE) {
                Ok(n) if n > 0 => self.take_output(&mut first, &mut first_done, &buf[..n]),
                _ => break,
            }
        }
        if !first.is_empty() {
            self.post(Event::Output(first));
        }
        let status = process.wait();
        self.running.lock().unwrap_or_else(|e| e.into_inner()).proc = None;
        drop(process);
        self.post(Event::Done(status, None));
    }
}

impl TaskRemote {
    /// Run def on the machine of its folder; handler is called on this
    /// thread, the main one, until Done or this is dropped
    pub fn start(def: &TaskDef, handler: impl Fn(TaskRemoteEvent<'_>) + 'static) -> TaskRemote {
        let id = LAST_ID.with(|n| {
            n.set(n.get() + 1);
            n.get()
        });
        HANDLERS.with(|h| h.borrow_mut().insert(id, Rc::new(handler)));
        let shared = Arc::new(Shared {
            id,
            cancelled: AtomicBool::new(false),
            def: def.clone(),
            running: Mutex::new(Running { proc: None, pid: 0 }),
            places: Mutex::new(None),
        });
        let thread_shared = Arc::clone(&shared);
        let spawned = std::thread::Builder::new().name("task-remote".into()).spawn(move || thread_shared.run());
        if spawned.is_err() {
            shared.post(Event::Done(-1, None));
        }
        TaskRemote(shared)
    }

    /// The local path of a file of the machine, None when it is not seen here
    pub fn local_path(&self, path: &[u8]) -> Option<Vec<u8>> {
        let places = self.0.places.lock().unwrap_or_else(|e| e.into_inner());
        let (mount, root) = places.as_ref()?;
        task_remote_map_path(root, mount, path)
    }

    /// Stop the task and its children, at once (kill_now) or as they like
    pub fn stop(&self, kill_now: bool) {
        let t = &self.0;
        let (pid, running) = {
            let r = t.running.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(p) = r.proc.as_ref().filter(|_| kill_now || r.pid == 0) {
                p.stop();
            }
            (r.pid, r.proc.is_some())
        };
        if !running || pid == 0 {
            return;
        }
        // The children first: once their parent is gone they cannot be found
        let sig = if kill_now { "KILL" } else { "TERM" };
        let dir = t.def.dir.clone();
        let command = format!("pkill -{sig} -P {pid} 2>/dev/null; kill -{sig} {pid} 2>/dev/null; true");
        let job = move || {
            let _ = vfs_exec_bytes(&dir, command.as_bytes(), None, None);
        };
        let _ = std::thread::Builder::new().name("task-remote-stop".into()).spawn(job);
    }
}

impl Drop for TaskRemote {
    fn drop(&mut self) {
        drop(take_handler(self.0.id));
        self.0.cancelled.store(true, Ordering::SeqCst);
        self.stop(true);
    }
}
