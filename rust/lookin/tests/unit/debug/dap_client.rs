//! dap_client against tests/fixtures/fake_dap.py (a minimal debug adapter
//! in Python; skipped without python3)

use crate::support::dap::{message, Frame};
use crate::support::{borrowed, cstr, owned, skip, Suite};
use glib::ffi::{g_error_free, g_ptr_array_unref, GError};
use lookin::debug::dap_client::*;
use lookin::debug::dap_protocol::*;
use lookin::glib::GPtrArray;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::{null, null_mut};
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "dap_client",
    display: false,
    cases: &[("session", session), ("missing_program", missing_program)],
    ..Suite::BASE
};

#[derive(Default)]
struct Ctx {
    events: String, // "initialized stopped output exited terminated "
    errors: String, // the adapter's standard error
    output: String, // output events
    answers: i32,
    failures: i32, // answers without a response (none expected)
    gone: bool,
    last: Option<String>,
    exit_code: i32,
}

/// WAIT_FOR: the main loop runs until cond, failing after 10 s
fn wait_for(cond: impl FnMut() -> bool) {
    let timed_out = !crate::support::wait_for(Duration::from_secs(10), cond);
    assert!(!timed_out);
}

fn ctx<'a>(data: *mut c_void) -> &'a mut Ctx {
    // SAFETY: the Ctx of the case, alive while the client runs
    unsafe { &mut *(data as *mut Ctx) }
}

unsafe extern "C" fn on_event(_c: *mut DapClient, msg: *const DapMessage, data: *mut c_void) {
    let ctx = ctx(data);
    // SAFETY: a message with its event name and body
    unsafe {
        let m = message(msg);
        let event = borrowed(m.event);
        ctx.events.push_str(&format!("{} ", event.unwrap_or("(null)")));
        if event == Some("output") {
            let text = owned(dap_parse_output(m.body.cast(), null_mut()));
            ctx.output.push_str(text.as_deref().unwrap_or(""));
        } else if event == Some("exited") {
            ctx.exit_code = dap_parse_exited(m.body.cast());
        }
    }
}

unsafe extern "C" fn on_error_text(_c: *mut DapClient, text: *const c_char, data: *mut c_void) {
    // SAFETY: a C string
    ctx(data).errors.push_str(unsafe { borrowed(text) }.unwrap_or(""));
}

unsafe extern "C" fn on_gone(_c: *mut DapClient, data: *mut c_void) {
    ctx(data).gone = true;
}

unsafe extern "C" fn on_answer(_c: *mut DapClient, msg: *const DapMessage, data: *mut c_void) {
    let ctx = ctx(data);
    if msg.is_null() {
        ctx.failures += 1;
        return;
    }
    // SAFETY: a response with its command (and message when it failed)
    unsafe {
        let m = message(msg);
        let what = if m.success != 0 { "ok" } else { borrowed(m.message).unwrap_or("(null)") };
        ctx.last = Some(format!("{}:{}", borrowed(m.command).unwrap_or("(null)"), what));
    }
    ctx.answers += 1;
}

unsafe extern "C" fn on_frames(_c: *mut DapClient, msg: *const DapMessage, data: *mut c_void) {
    let ctx = ctx(data);
    // SAFETY: a stackTrace response; the frames are read then unreferenced
    unsafe {
        let frames = dap_parse_stack(message(msg).body.cast()) as *mut GPtrArray;
        let f = &*(*(*frames).pdata as *const Frame);
        ctx.last = Some(format!("{} {}:{}", borrowed(f.name).unwrap_or("(null)"), borrowed(f.path).unwrap_or("(null)"), f.line));
        g_ptr_array_unref(frames.cast());
    }
    ctx.answers += 1;
}

unsafe extern "C" fn on_evaluated(_c: *mut DapClient, msg: *const DapMessage, data: *mut c_void) {
    let ctx = ctx(data);
    // SAFETY: an evaluate response; the result is handed over
    ctx.last = unsafe { owned(dap_parse_evaluate(message(msg).body.cast(), null_mut())) };
    ctx.answers += 1;
}

fn request(c: *mut DapClient, command: &str, args: *const c_char, func: DapResponseFunc, ctx: *mut Ctx) -> i64 {
    let cmd = cstr(command);
    // SAFETY: a client, C strings, the Ctx alive while the client runs
    unsafe { dap_client_request(c, cmd.as_ptr(), args, Some(func), ctx.cast(), None) }
}

/// A request with arguments made by dap_args_*() (freed after it)
fn request_owned(c: *mut DapClient, command: &str, args: *mut c_char, func: DapResponseFunc, ctx: *mut Ctx) -> i64 {
    let id = request(c, command, args, func, ctx);
    // SAFETY: the arguments made by dap_args_*()
    unsafe { glib::ffi::g_free(args.cast()) };
    id
}

fn session() {
    let python = glib::find_program_in_path("python3");
    let Some(python) = python else {
        skip("python3 is not installed");
        return;
    };
    let cwd = std::env::current_dir().unwrap();
    let script = cwd.join("tests").join("fixtures").join("fake_dap.py");
    let (p, s) = (cstr(python.to_str().unwrap()), cstr(script.to_str().unwrap()));
    let mut argv = [p.as_ptr() as *mut c_char, s.as_ptr() as *mut c_char, null_mut()];
    // The Ctx is reached only through this pointer (the callbacks get it)
    let ctx: *mut Ctx = Box::into_raw(Box::new(Ctx { exit_code: -1, ..Ctx::default() }));
    // SAFETY: the Ctx above, freed at the end of the case
    let get = || unsafe { &*ctx };
    let mut err: *mut GError = null_mut();
    // SAFETY: a NULL-terminated vector, callbacks taking the Ctx
    let c = unsafe { dap_client_new(argv.as_mut_ptr(), null(), Some(on_event), Some(on_error_text), Some(on_gone), ctx.cast(), (&mut err as *mut *mut GError).cast()) };
    assert!(err.is_null());
    // SAFETY: the client of the case
    assert!(unsafe { dap_client_alive(c) } != 0);

    // SAFETY: a C string
    let init = unsafe { dap_args_initialize(c"fake".as_ptr()) };
    assert!(request_owned(c, "initialize", init, on_answer, ctx) > 0);
    wait_for(|| get().answers == 1);
    assert_eq!(get().last.as_deref(), Some("initialize:ok"));
    request(c, "launch", c"{\"program\":\"/p/a.out\"}".as_ptr(), on_answer, ctx);
    wait_for(|| get().events.contains("initialized"));
    // The reverse request was refused
    wait_for(|| get().output.contains("reverse request refused"));

    let lines: [c_int; 1] = [7];
    // SAFETY: a C string, one line, no conditions
    let bp = unsafe { dap_args_set_breakpoints(c"/p/main.c".as_ptr(), lines.as_ptr(), null(), 1) };
    request_owned(c, "setBreakpoints", bp, on_answer, ctx);
    request(c, "configurationDone", null(), on_answer, ctx);
    wait_for(|| get().events.contains("stopped"));

    let st = dap_args_stack_trace(1, 20);
    let before = get().answers;
    request_owned(c, "stackTrace", st, on_frames, ctx);
    wait_for(|| get().answers == before + 1);
    assert_eq!(get().last.as_deref(), Some("main /p/main.c:7"));

    // SAFETY: C strings
    let ev = unsafe { dap_args_evaluate(c"abc".as_ptr(), 100, c"repl".as_ptr()) };
    let before = get().answers;
    request_owned(c, "evaluate", ev, on_evaluated, ctx);
    wait_for(|| get().answers == before + 1);
    assert_eq!(get().last.as_deref(), Some("cba"));

    let before = get().answers;
    request(c, "frobnicate", null(), on_answer, ctx);
    wait_for(|| get().answers == before + 1);
    assert_eq!(get().last.as_deref(), Some("frobnicate:unknown command frobnicate"));

    let th = dap_args_thread(1);
    request_owned(c, "continue", th, on_answer, ctx);
    wait_for(|| get().events.contains("terminated"));
    assert_eq!(get().exit_code, 3);
    assert!(get().output.contains("hello\n"));
    wait_for(|| get().errors.contains("fake-dap ready"));

    // Disconnect: the adapter exits, the client says it is gone; a later
    // request is refused and its data destroyed
    let dc = dap_args_disconnect(1);
    request_owned(c, "disconnect", dc, on_answer, ctx);
    wait_for(|| get().gone);
    // SAFETY: the client of the case, freed after
    unsafe {
        assert!(dap_client_alive(c) == 0);
        assert_eq!(request(c, "threads", null(), on_answer, ctx), 0);
        dap_client_free(c);
    }
    for _ in 0..50 {
        crate::support::iterate(false);
    }
    // SAFETY: the Ctx of the case, not reached any more
    drop(unsafe { Box::from_raw(ctx) });
}

fn missing_program() {
    let mut argv = [c"/nonexistent/lookin-dap-adapter".as_ptr() as *mut c_char, null_mut()];
    let mut err: *mut GError = null_mut();
    // SAFETY: NULL-terminated vectors, no callbacks
    unsafe {
        assert!(dap_client_new(argv.as_mut_ptr(), null(), None, None, None, null_mut(), (&mut err as *mut *mut GError).cast()).is_null());
        assert!(!err.is_null());
        g_error_free(err);
        let mut none: [*mut c_char; 1] = [null_mut()];
        assert!(dap_client_new(none.as_mut_ptr(), null(), None, None, None, null_mut(), null_mut()).is_null());
    }
}
