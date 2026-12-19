//! dap_client against tests/fixtures/fake_dap.py (a minimal debug adapter
//! in Python; skipped without python3)

use crate::support::{skip, Suite};
use lookin::debug::dap_client::*;
use lookin::debug::dap_protocol::*;
use std::cell::RefCell;
use std::ffi::OsStr;
use std::rc::Rc;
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

type C = Rc<RefCell<Ctx>>;

/// WAIT_FOR: the main loop runs until cond, failing after 10 s
fn wait_for(cond: impl FnMut() -> bool) {
    let timed_out = !crate::support::wait_for(Duration::from_secs(10), cond);
    assert!(!timed_out);
}

fn on_answer(ctx: &C) -> DapResponseFunc {
    let ctx = ctx.clone();
    Box::new(move |_c, msg| {
        let mut ctx = ctx.borrow_mut();
        let Some(m) = msg else {
            ctx.failures += 1;
            return;
        };
        let what = if m.success { "ok".to_string() } else { m.message.clone().unwrap_or_else(|| "(null)".into()) };
        ctx.last = Some(format!("{}:{}", m.command.as_deref().unwrap_or("(null)"), what));
        ctx.answers += 1;
    })
}

fn on_frames(ctx: &C) -> DapResponseFunc {
    let ctx = ctx.clone();
    Box::new(move |_c, msg| {
        let frames = dap_parse_stack(msg.and_then(|m| m.body())).expect("frames");
        let f = &frames[0];
        let mut ctx = ctx.borrow_mut();
        ctx.last = Some(format!("{} {}:{}", f.name, f.path.as_deref().unwrap_or("(null)"), f.line));
        ctx.answers += 1;
    })
}

fn on_evaluated(ctx: &C) -> DapResponseFunc {
    let ctx = ctx.clone();
    Box::new(move |_c, msg| {
        let mut ctx = ctx.borrow_mut();
        ctx.last = dap_parse_evaluate(msg.and_then(|m| m.body())).0;
        ctx.answers += 1;
    })
}

fn session() {
    let python = glib::find_program_in_path("python3");
    let Some(python) = python else {
        skip("python3 is not installed");
        return;
    };
    let cwd = std::env::current_dir().unwrap();
    let script = cwd.join("tests").join("fixtures").join("fake_dap.py");
    let argv = [python.as_os_str(), script.as_os_str()];
    let ctx: C = Rc::new(RefCell::new(Ctx { exit_code: -1, ..Ctx::default() }));
    let (e, t, g) = (ctx.clone(), ctx.clone(), ctx.clone());
    let c = dap_client_new(
        &argv,
        None,
        Some(Box::new(move |_c, m| {
            let mut ctx = e.borrow_mut();
            let event = m.event.as_deref();
            ctx.events.push_str(&format!("{} ", event.unwrap_or("(null)")));
            if event == Some("output") {
                let (text, _) = dap_parse_output(m.body());
                ctx.output.push_str(text.as_deref().unwrap_or(""));
            } else if event == Some("exited") {
                ctx.exit_code = dap_parse_exited(m.body());
            }
        })),
        Some(Box::new(move |_c, text| t.borrow_mut().errors.push_str(text))),
        Some(Box::new(move |_c| g.borrow_mut().gone = true)),
    )
    .expect("the adapter runs");
    assert!(c.alive());
    let get = || ctx.borrow();

    let init = dap_args_initialize("fake");
    assert!(dap_client_request(&c, "initialize", Some(&init), Some(on_answer(&ctx))) > 0);
    wait_for(|| get().answers == 1);
    assert_eq!(get().last.as_deref(), Some("initialize:ok"));
    dap_client_request(&c, "launch", Some("{\"program\":\"/p/a.out\"}"), Some(on_answer(&ctx)));
    wait_for(|| get().events.contains("initialized"));
    // The reverse request was refused
    wait_for(|| get().output.contains("reverse request refused"));

    let bp = dap_args_set_breakpoints("/p/main.c", &[7], &[]);
    dap_client_request(&c, "setBreakpoints", Some(&bp), Some(on_answer(&ctx)));
    dap_client_request(&c, "configurationDone", None, Some(on_answer(&ctx)));
    wait_for(|| get().events.contains("stopped"));

    let st = dap_args_stack_trace(1, 20);
    let before = get().answers;
    dap_client_request(&c, "stackTrace", Some(&st), Some(on_frames(&ctx)));
    wait_for(|| get().answers == before + 1);
    assert_eq!(get().last.as_deref(), Some("main /p/main.c:7"));

    let ev = dap_args_evaluate("abc", 100, Some("repl"));
    let before = get().answers;
    dap_client_request(&c, "evaluate", Some(&ev), Some(on_evaluated(&ctx)));
    wait_for(|| get().answers == before + 1);
    assert_eq!(get().last.as_deref(), Some("cba"));

    let before = get().answers;
    dap_client_request(&c, "frobnicate", None, Some(on_answer(&ctx)));
    wait_for(|| get().answers == before + 1);
    assert_eq!(get().last.as_deref(), Some("frobnicate:unknown command frobnicate"));

    let th = dap_args_thread(1);
    dap_client_request(&c, "continue", Some(&th), Some(on_answer(&ctx)));
    wait_for(|| get().events.contains("terminated"));
    assert_eq!(get().exit_code, 3);
    assert!(get().output.contains("hello\n"));
    wait_for(|| get().errors.contains("fake-dap ready"));

    // Disconnect: the adapter exits, the client says it is gone; a later
    // request is refused and its handler dropped
    let dc = dap_args_disconnect(true);
    dap_client_request(&c, "disconnect", Some(&dc), Some(on_answer(&ctx)));
    wait_for(|| get().gone);
    assert!(!c.alive());
    let dropped = Rc::new(());
    let witness = dropped.clone();
    assert_eq!(dap_client_request(&c, "threads", None, Some(Box::new(move |_c, _m| drop(witness)))), 0);
    assert_eq!(Rc::strong_count(&dropped), 1);
    assert_eq!(get().failures, 0);
    drop(c);
    for _ in 0..50 {
        crate::support::iterate(false);
    }
}

fn missing_program() {
    let argv = [OsStr::new("/nonexistent/lookin-dap-adapter")];
    assert!(dap_client_new(&argv, None, None, None, None).is_err());
    assert!(dap_client_new(&[], None, None, None, None).is_err());
}
