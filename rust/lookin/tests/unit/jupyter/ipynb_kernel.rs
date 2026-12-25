//! ipynb_kernel, with a fake bridge (tests/fixtures/fake_ipynb_bridge.py).

#![forbid(unsafe_code)]

use crate::support::Suite;
use gio::prelude::*;
use lookin::jupyter::ipynb_kernel::*;
use std::cell::RefCell;
use std::ffi::c_int;
use std::fmt::Write;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "ipynb_kernel",
    display: false,
    cases: &[("execute", execute), ("complete", complete), ("failures", failures), ("list", list)],
    ..Suite::BASE
};

// IpynbKernelState of jupyter/ipynb_kernel.rs
const IPYNB_KERNEL_OFF: c_int = 0;
const IPYNB_KERNEL_STARTING: c_int = 1;
const IPYNB_KERNEL_IDLE: c_int = 2;

const FAKE: &[&[u8]] = &[b"python3", b"tests/fixtures/fake_ipynb_bridge.py"];
const NONE: &[&[u8]] = &[b"/nonexistent/python3", b"-c", b""];

#[derive(Default)]
struct Run {
    log: String, // one line per callback
    state: c_int,
    done: u32,
    failed: bool,
    completed: u32,
}

type Shared = Rc<RefCell<Run>>;

fn s(b: &[u8]) -> &str {
    std::str::from_utf8(b).unwrap()
}

/// A kernel whose callbacks write to r; input requests are answered "Ada"
fn new_kernel(r: &Shared) -> Rc<IpynbKernel> {
    let me: Rc<RefCell<Weak<IpynbKernel>>> = Rc::default();
    let (r1, r2, r3, r4, r5, r6, r7, r8, r9) =
        (r.clone(), r.clone(), r.clone(), r.clone(), r.clone(), r.clone(), r.clone(), r.clone(), r.clone());
    let me2 = me.clone();
    let cb = IpynbKernelCallbacks {
        state_changed: Some(Box::new(move |state| r1.borrow_mut().state = state)),
        started: Some(Box::new(move |spec, info, display, python, env| {
            assert!(s(spec.unwrap()).contains("\"name\": \"fake\""));
            assert!(s(info.unwrap()).contains("\".py\""));
            writeln!(r2.borrow_mut().log, "started {} {} {}", s(display.unwrap()), s(python), s(env)).unwrap();
        })),
        failed: Some(Box::new(move |code, message| {
            let mut r = r3.borrow_mut();
            r.failed = true;
            writeln!(r.log, "failed {} {}", s(code), s(message)).unwrap();
        })),
        execute_input: Some(Box::new(move |cell, count| {
            writeln!(r4.borrow_mut().log, "input {cell} {count}").unwrap()
        })),
        output: Some(Box::new(move |cell, json| writeln!(r5.borrow_mut().log, "output {cell} {}", s(json)).unwrap())),
        clear_output: Some(Box::new(move |cell, wait| {
            writeln!(r6.borrow_mut().log, "clear {cell} {}", wait as c_int).unwrap()
        })),
        done: Some(Box::new(move |cell, status| {
            let mut r = r7.borrow_mut();
            r.done += 1;
            writeln!(r.log, "done {cell} {}", s(status)).unwrap();
        })),
        input_request: Some(Box::new(move |prompt, password| {
            writeln!(r8.borrow_mut().log, "ask {}{}", s(prompt), password as c_int).unwrap();
            me2.borrow().upgrade().unwrap().input(b"Ada");
        })),
        complete: Some(Box::new(move |request, matches, kinds, start, end| {
            let mut r = r9.borrow_mut();
            r.completed += 1;
            write!(r.log, "complete {request} {start}-{end}").unwrap();
            assert_eq!(matches.len(), kinds.len());
            for (m, k) in matches.iter().zip(kinds) {
                write!(r.log, " {}:{}", s(m), s(k)).unwrap();
            }
            r.log.push('\n');
        })),
    };
    let k = Rc::new(IpynbKernel::new(cb));
    *me.borrow_mut() = Rc::downgrade(&k);
    k
}

fn start(k: &IpynbKernel, argv: &[&[u8]], name: &str, cwd: &str) -> Result<(), glib::Error> {
    k.start(argv, None, name.as_bytes(), cwd.as_bytes())
}

/// Run the main loop until cond holds (or 10 s)
fn wait_for(r: &Shared, cond: fn(&Run) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    while !cond(&r.borrow()) && Instant::now() < end {
        crate::support::iterate(false);
        std::thread::sleep(Duration::from_millis(1));
    }
    let done = cond(&r.borrow());
    done
}

fn three_done(r: &Run) -> bool {
    r.done >= 3 && r.state == IPYNB_KERNEL_IDLE
}

fn has_failed(r: &Run) -> bool {
    r.failed
}

fn log(r: &Shared) -> String {
    r.borrow().log.clone()
}

fn execute() {
    let r = Shared::default();
    let k = new_kernel(&r);
    assert_eq!(k.state(), IPYNB_KERNEL_OFF);
    assert!(start(&k, FAKE, "fake", ".").is_ok());
    assert_eq!(r.borrow().state, IPYNB_KERNEL_STARTING);
    // Queued before the kernel runs: sent in order
    k.execute(7, "print(\"é\\t\")\nx".as_bytes());
    k.execute(8, b"fail");
    k.execute(9, b"ask");
    assert!(wait_for(&r, three_done));
    assert_eq!(
        log(&r),
        "started Fake ~/p/.venv/bin/python p/.venv\n\
         input 7 1\n\
         clear 7 1\n\
         output 7 {\"name\": \"stdout\", \"output_type\": \"stream\", \"text\": \"print(\\\"\\u00e9\\\\t\\\")\\nx\\n\"}\n\
         done 7 ok\n\
         input 8 2\n\
         output 8 {\"ename\": \"ValueError\", \"evalue\": \"bad\", \"output_type\": \"error\", \
         \"traceback\": [\"ValueError: bad\"]}\n\
         done 8 error\n\
         input 9 3\n\
         ask Name? 0\n\
         output 9 {\"name\": \"stdout\", \"output_type\": \"stream\", \"text\": \"hello Ada\\n\"}\n\
         done 9 ok\n"
    );
    assert!(!r.borrow().failed);

    // The bridge exits: failed, off
    k.execute(10, b"quit");
    assert!(wait_for(&r, has_failed));
    assert_eq!(r.borrow().state, IPYNB_KERNEL_OFF);
    assert!(
        log(&r).ends_with("input 10 4\nfailed exited Traceback (most recent call last):\n  ...\nRuntimeError: gone\n")
    );
    drop(k);
}

fn two_completed(r: &Run) -> bool {
    r.completed >= 2
}

/// Completions: the cursor is in characters, the answer goes back with its
/// request
fn complete() {
    let r = Shared::default();
    let k = new_kernel(&r);
    assert!(start(&k, FAKE, "fake", ".").is_ok());
    k.complete(3, "x = \"é\"\np".as_bytes(), 9);
    k.complete(4, b"zz", 2);
    assert!(wait_for(&r, two_completed));
    assert_eq!(
        log(&r),
        "started Fake ~/p/.venv/bin/python p/.venv\n\
         complete 3 8-9 print:function property:class pow:function\n\
         complete 4 0-2\n"
    );
    drop(k);
}

fn spin(n: u32) {
    for _ in 0..n {
        crate::support::iterate(false);
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn failures() {
    let r = Shared::default();
    let k = new_kernel(&r);
    // A kernel that is not installed
    assert!(start(&k, FAKE, "missing", "").is_ok());
    assert!(wait_for(&r, has_failed));
    assert_eq!(log(&r), "failed no-kernel No such kernel named missing\n");
    assert_eq!(r.borrow().state, IPYNB_KERNEL_OFF);
    drop(k);

    // A bridge that cannot run
    let k = IpynbKernel::new(IpynbKernelCallbacks::default());
    assert!(start(&k, NONE, "", "").is_err());
    drop(k);

    // Freed while running: no callback after, the bridge stops
    let q = Shared::default();
    let k = new_kernel(&q);
    assert!(start(&k, FAKE, "", "").is_ok());
    k.execute(1, b"x");
    drop(k);
    spin(200);
    assert_eq!(log(&q), "");
}

#[derive(Default)]
struct Listing {
    log: String,
    done: bool,
    message: Option<String>, // of the last failure
}

/// Run the main loop until l is done (or 10 s)
fn wait_listed(l: &Rc<RefCell<Listing>>) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    while !l.borrow().done && Instant::now() < end {
        crate::support::iterate(false);
        std::thread::sleep(Duration::from_millis(1));
    }
    let done = l.borrow().done;
    done
}

fn list_kernels(argv: &[&[u8]], cancel: Option<&gio::Cancellable>, l: &Rc<RefCell<Listing>>) {
    let l = l.clone();
    ipynb_kernel_list(
        argv,
        None,
        cancel,
        Box::new(move |listed| {
            let mut l = l.borrow_mut();
            l.done = true;
            match listed {
                Err((code, message)) => {
                    writeln!(l.log, "failed {}", s(&code)).unwrap();
                    l.message = Some(s(&message).to_string());
                }
                Ok(specs) => {
                    for spec in specs {
                        let json = String::from_utf8(spec.to_json()).unwrap();
                        let info = spec.language_info().map(|i| String::from_utf8(i).unwrap());
                        writeln!(l.log, "{json} {}", info.as_deref().unwrap_or("(null)")).unwrap();
                    }
                }
            }
        }),
    );
}

fn list() {
    let l: Rc<RefCell<Listing>> = Rc::default();
    list_kernels(FAKE, None, &l);
    assert!(wait_listed(&l));
    assert_eq!(
        l.borrow().log,
        "{\"display_name\": \"Fake\", \"language\": \"python\", \"name\": \"fake\"} {\"name\": \"python\"}\n\
         {\"display_name\": \"R \\\"4\\\"\", \"language\": \"R\", \"name\": \"ir\"} {\"name\": \"R\"}\n"
    );

    // No language: no language_info
    let bare = IpynbKernelSpec { name: b"x".to_vec(), display_name: b"X".to_vec(), language: Vec::new() };
    assert!(bare.language_info().is_none());

    // A bridge that says nothing, or cannot run
    const SILENT: &[&[u8]] = &[b"python3", b"-c", b"import sys; sys.stderr.write('\\nNo module x\\n')"];
    l.borrow_mut().log.clear();
    l.borrow_mut().done = false;
    list_kernels(SILENT, None, &l);
    assert!(wait_listed(&l));
    assert_eq!(l.borrow().message.as_deref(), Some("No module x")); // why, from its stderr
    l.borrow_mut().done = false;
    list_kernels(NONE, None, &l);
    assert!(!l.borrow().done); // in the main loop
    assert!(wait_listed(&l));
    assert_eq!(l.borrow().log, "failed exited\nfailed start\n");

    // Cancelled: never called
    let cancel = gio::Cancellable::new();
    l.borrow_mut().done = false;
    list_kernels(FAKE, Some(&cancel), &l);
    list_kernels(NONE, Some(&cancel), &l);
    cancel.cancel();
    spin(300);
    assert!(!l.borrow().done);
}
