//! ipynb_kernel, with a fake bridge (tests/fixtures/fake_ipynb_bridge.py).

use crate::support::{borrowed, cstr, owned, CStrv, Suite};
use glib::ffi::{g_error_free, GError};
use lookin::jupyter::ipynb_kernel::*;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::fmt::Write;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "ipynb_kernel",
    display: false,
    cases: &[("execute", execute), ("complete", complete), ("failures", failures), ("list", list)],
    ..Suite::BASE
};

// IpynbKernelState of src/jupyter/ipynb_kernel.h
const IPYNB_KERNEL_OFF: c_int = 0;
const IPYNB_KERNEL_STARTING: c_int = 1;
const IPYNB_KERNEL_IDLE: c_int = 2;

const FAKE: &[&str] = &["python3", "tests/fixtures/fake_ipynb_bridge.py"];
const NONE: &[&str] = &["/nonexistent/python3", "-c", ""];

struct Run {
    log: String, // one line per callback
    kernel: *mut IpynbKernel,
    state: c_int,
    done: u32,
    failed: bool,
    completed: u32,
}

/// A Run of the case: the callbacks change it through their pointer, so the
/// case reads it through the same pointer (rr()) and frees it (drop_run())
fn new_run() -> *mut Run {
    Box::into_raw(Box::new(Run { log: String::new(), kernel: null_mut(), state: IPYNB_KERNEL_OFF, done: 0, failed: false, completed: 0 }))
}

fn rr<'a>(r: *mut Run) -> &'a mut Run {
    // SAFETY: a Run of new_run(), not freed yet; used for one statement
    unsafe { &mut *r }
}

fn drop_run(r: *mut Run) {
    // SAFETY: a Run of new_run(), its kernel freed
    drop(unsafe { Box::from_raw(r) });
}

fn s<'a>(p: *const c_char) -> &'a str {
    // SAFETY: a string of the callback
    unsafe { borrowed(p) }.unwrap()
}

unsafe fn run<'a>(data: *mut c_void) -> &'a mut Run {
    // SAFETY: the Run given with the callbacks
    unsafe { &mut *data.cast::<Run>() }
}

unsafe extern "C" fn on_state(state: c_int, data: *mut c_void) {
    // SAFETY: the Run of the kernel
    unsafe { run(data) }.state = state;
}

unsafe extern "C" fn on_started(spec: *const c_char, info: *const c_char, display: *const c_char, python: *const c_char, env: *const c_char, data: *mut c_void) {
    // SAFETY: the Run of the kernel
    let r = unsafe { run(data) };
    assert!(s(spec).contains("\"name\": \"fake\""));
    assert!(s(info).contains("\".py\""));
    writeln!(r.log, "started {} {} {}", s(display), s(python), s(env)).unwrap();
}

unsafe extern "C" fn on_failed(code: *const c_char, message: *const c_char, data: *mut c_void) {
    // SAFETY: the Run of the kernel
    let r = unsafe { run(data) };
    r.failed = true;
    writeln!(r.log, "failed {} {}", s(code), s(message)).unwrap();
}

unsafe extern "C" fn on_input(cell: c_uint, count: c_int, data: *mut c_void) {
    // SAFETY: the Run of the kernel
    writeln!(unsafe { run(data) }.log, "input {cell} {count}").unwrap();
}

unsafe extern "C" fn on_output(cell: c_uint, json: *const c_char, data: *mut c_void) {
    // SAFETY: the Run of the kernel
    writeln!(unsafe { run(data) }.log, "output {cell} {}", s(json)).unwrap();
}

unsafe extern "C" fn on_clear(cell: c_uint, wait: c_int, data: *mut c_void) {
    // SAFETY: the Run of the kernel
    writeln!(unsafe { run(data) }.log, "clear {cell} {wait}").unwrap();
}

unsafe extern "C" fn on_done(cell: c_uint, status: *const c_char, data: *mut c_void) {
    // SAFETY: the Run of the kernel
    let r = unsafe { run(data) };
    r.done += 1;
    writeln!(r.log, "done {cell} {}", s(status)).unwrap();
}

unsafe extern "C" fn on_input_request(prompt: *const c_char, password: c_int, data: *mut c_void) {
    // SAFETY: the Run of the kernel
    let r = unsafe { run(data) };
    writeln!(r.log, "ask {}{password}", s(prompt)).unwrap();
    // SAFETY: the live kernel of the Run; a C string
    unsafe { ipynb_kernel_input(r.kernel, c"Ada".as_ptr()) };
}

unsafe extern "C" fn on_complete(request: c_uint, matches: *const *const c_char, kinds: *const *const c_char, start: c_int, end: c_int, data: *mut c_void) {
    // SAFETY: the Run of the kernel
    let r = unsafe { run(data) };
    r.completed += 1;
    write!(r.log, "complete {request} {start}-{end}").unwrap();
    let mut i = 0;
    // SAFETY: NULL-terminated vectors of the same length
    unsafe {
        while !(*matches.add(i)).is_null() {
            write!(r.log, " {}:{}", s(*matches.add(i)), s(*kinds.add(i))).unwrap();
            i += 1;
        }
    }
    r.log.push('\n');
}

const CALLBACKS: IpynbKernelCallbacks = IpynbKernelCallbacks {
    state_changed: Some(on_state),
    started: Some(on_started),
    failed: Some(on_failed),
    execute_input: Some(on_input),
    output: Some(on_output),
    clear_output: Some(on_clear),
    done: Some(on_done),
    input_request: Some(on_input_request),
    complete: Some(on_complete),
};

fn new_kernel(r: *mut Run) {
    // SAFETY: static callbacks; the Run outlives the kernel (freed first)
    let k = unsafe { ipynb_kernel_new(&CALLBACKS, r.cast()) };
    rr(r).kernel = k;
}

fn start(k: *mut IpynbKernel, argv: &[&str], name: Option<&str>, cwd: Option<&str>, error: Option<&mut *mut GError>) -> bool {
    let argv = CStrv::new(argv);
    let name = name.map(cstr);
    let cwd = cwd.map(cstr);
    // SAFETY: a live kernel; a NULL-ended argv; NULL or C strings; NULL or an error slot of ours
    unsafe {
        ipynb_kernel_start(
            k,
            argv.as_ptr(),
            null(),
            name.as_ref().map_or(null(), |c| c.as_ptr()),
            cwd.as_ref().map_or(null(), |c| c.as_ptr()),
            error.map_or(null_mut(), |e| (e as *mut *mut GError).cast()),
        ) != 0
    }
}

fn execute_code(k: *mut IpynbKernel, cell: c_uint, code: &str) {
    let c = cstr(code);
    // SAFETY: a live kernel; a C string
    unsafe { ipynb_kernel_execute(k, cell, c.as_ptr()) };
}

fn free_kernel(k: *mut IpynbKernel) {
    // SAFETY: a kernel of ours, freed once
    unsafe { ipynb_kernel_free(k) };
}

/// Run the main loop until cond holds (or 10 s)
fn wait_for(r: *mut Run, cond: fn(&Run) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    while !cond(rr(r)) && Instant::now() < end {
        crate::support::iterate(false);
        std::thread::sleep(Duration::from_millis(1));
    }
    cond(rr(r))
}

fn three_done(r: &Run) -> bool {
    r.done >= 3 && r.state == IPYNB_KERNEL_IDLE
}

fn has_failed(r: &Run) -> bool {
    r.failed
}

fn execute() {
    let r = new_run();
    new_kernel(r);
    // SAFETY: a live kernel
    assert_eq!(unsafe { ipynb_kernel_get_state(rr(r).kernel) }, IPYNB_KERNEL_OFF);
    assert!(start(rr(r).kernel, FAKE, Some("fake"), Some("."), None));
    assert_eq!(rr(r).state, IPYNB_KERNEL_STARTING);
    // Queued before the kernel runs: sent in order
    execute_code(rr(r).kernel, 7, "print(\"é\\t\")\nx");
    execute_code(rr(r).kernel, 8, "fail");
    execute_code(rr(r).kernel, 9, "ask");
    assert!(wait_for(r, three_done));
    assert_eq!(
        rr(r).log,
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
    assert!(!rr(r).failed);

    // The bridge exits: failed, off
    execute_code(rr(r).kernel, 10, "quit");
    assert!(wait_for(r, has_failed));
    assert_eq!(rr(r).state, IPYNB_KERNEL_OFF);
    assert!(rr(r).log.ends_with("input 10 4\nfailed exited Traceback (most recent call last):\n  ...\nRuntimeError: gone\n"));
    free_kernel(rr(r).kernel);
    drop_run(r);
}

fn two_completed(r: &Run) -> bool {
    r.completed >= 2
}

/// Completions: the cursor is in characters, the answer goes back with its
/// request
fn complete() {
    let r = new_run();
    new_kernel(r);
    assert!(start(rr(r).kernel, FAKE, Some("fake"), Some("."), None));
    // SAFETY: a live kernel; C strings
    unsafe {
        ipynb_kernel_complete(rr(r).kernel, 3, cstr("x = \"é\"\np").as_ptr(), 9);
        ipynb_kernel_complete(rr(r).kernel, 4, c"zz".as_ptr(), 2);
    }
    assert!(wait_for(r, two_completed));
    assert_eq!(
        rr(r).log,
        "started Fake ~/p/.venv/bin/python p/.venv\n\
         complete 3 8-9 print:function property:class pow:function\n\
         complete 4 0-2\n"
    );
    free_kernel(rr(r).kernel);
    drop_run(r);
}

fn spin(n: u32) {
    for _ in 0..n {
        crate::support::iterate(false);
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn failures() {
    let r = new_run();
    new_kernel(r);
    // A kernel that is not installed
    assert!(start(rr(r).kernel, FAKE, Some("missing"), None, None));
    assert!(wait_for(r, has_failed));
    assert_eq!(rr(r).log, "failed no-kernel No such kernel named missing\n");
    assert_eq!(rr(r).state, IPYNB_KERNEL_OFF);
    free_kernel(rr(r).kernel);
    drop_run(r);

    // A bridge that cannot run
    // SAFETY: no callbacks
    let k = unsafe { ipynb_kernel_new(null(), null_mut()) };
    let mut error = null_mut();
    assert!(!start(k, NONE, None, None, Some(&mut error)));
    assert!(!error.is_null());
    // SAFETY: the error of ours
    unsafe { g_error_free(error) };
    free_kernel(k);

    // Freed while running: no callback after, the bridge stops
    let q = new_run();
    new_kernel(q);
    assert!(start(rr(q).kernel, FAKE, None, None, None));
    execute_code(rr(q).kernel, 1, "x");
    free_kernel(rr(q).kernel);
    spin(200);
    assert_eq!(rr(q).log, "");
    drop_run(q);
}

#[derive(Default)]
struct Listing {
    log: String,
    done: bool,
    message: Option<String>, // of the last failure
}

unsafe extern "C" fn on_listed(specs: *mut lookin::glib::GPtrArray, code: *const c_char, message: *const c_char, data: *mut c_void) {
    // SAFETY: the Listing given with the call
    let l = unsafe { &mut *data.cast::<Listing>() };
    l.done = true;
    if specs.is_null() {
        writeln!(l.log, "failed {}", s(code)).unwrap();
        assert!(!message.is_null());
        l.message = Some(s(message).to_string());
        return;
    }
    // SAFETY: the specs handed over, unreffed at the end
    unsafe {
        for i in 0..(*specs).len as usize {
            let spec = *(*specs).pdata.add(i) as *const IpynbKernelSpec;
            let json = owned(ipynb_kernel_spec_to_json(spec)).unwrap_or_default();
            let info = owned(ipynb_kernel_spec_language_info(spec));
            writeln!(l.log, "{json} {}", info.as_deref().unwrap_or("(null)")).unwrap();
        }
        glib::ffi::g_ptr_array_unref(specs.cast());
    }
}

/// Run the main loop until l is done (or 10 s)
fn wait_listed(l: *mut Listing) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    while !ll(l).done && Instant::now() < end {
        crate::support::iterate(false);
        std::thread::sleep(Duration::from_millis(1));
    }
    ll(l).done
}

/// The Listing of the case, read through the pointer the calls get
fn ll<'a>(l: *mut Listing) -> &'a mut Listing {
    // SAFETY: the Listing of list(), not freed yet; used for one statement
    unsafe { &mut *l }
}

fn list_kernels(argv: &[&str], cancel: *mut gio::ffi::GCancellable, l: *mut Listing) {
    let argv = CStrv::new(argv);
    // SAFETY: a NULL-ended argv; NULL or a cancellable; the Listing outlives the call
    unsafe { ipynb_kernel_list(argv.as_ptr(), null(), cancel.cast(), on_listed, l.cast()) };
}

fn list() {
    let l: *mut Listing = Box::into_raw(Box::default());
    list_kernels(FAKE, null_mut(), l);
    assert!(wait_listed(l));
    assert_eq!(
        ll(l).log,
        "{\"display_name\": \"Fake\", \"language\": \"python\", \"name\": \"fake\"} {\"name\": \"python\"}\n\
         {\"display_name\": \"R \\\"4\\\"\", \"language\": \"R\", \"name\": \"ir\"} {\"name\": \"R\"}\n"
    );

    // No language: no language_info
    let (x, big_x, empty) = (cstr("x"), cstr("X"), cstr(""));
    let bare = IpynbKernelSpec { name: x.as_ptr().cast_mut(), display_name: big_x.as_ptr().cast_mut(), language: empty.as_ptr().cast_mut() };
    // SAFETY: a spec of C strings
    assert!(unsafe { ipynb_kernel_spec_language_info(&bare) }.is_null());

    // A bridge that says nothing, or cannot run
    const SILENT: &[&str] = &["python3", "-c", "import sys; sys.stderr.write('\\nNo module x\\n')"];
    ll(l).log.clear();
    ll(l).done = false;
    list_kernels(SILENT, null_mut(), l);
    assert!(wait_listed(l));
    assert_eq!(ll(l).message.as_deref(), Some("No module x")); // why, from its stderr
    ll(l).done = false;
    list_kernels(NONE, null_mut(), l);
    assert!(!ll(l).done); // in the main loop
    assert!(wait_listed(l));
    assert_eq!(ll(l).log, "failed exited\nfailed start\n");

    // Cancelled: never called
    // SAFETY: a new cancellable, unreffed at the end
    let cancel = unsafe { gio::ffi::g_cancellable_new() };
    ll(l).done = false;
    list_kernels(FAKE, cancel, l);
    list_kernels(NONE, cancel, l);
    // SAFETY: our cancellable
    unsafe { gio::ffi::g_cancellable_cancel(cancel) };
    spin(300);
    assert!(!ll(l).done);
    // SAFETY: our reference
    unsafe { glib::gobject_ffi::g_object_unref(cancel.cast()) };
    // SAFETY: the Listing of Box::into_raw(), no call pending (cancelled)
    drop(unsafe { Box::from_raw(l) });
}
