//! dap_protocol: the messages of the Debug Adapter Protocol.

use crate::support::Suite;
use lookin::debug::dap_protocol::DapMessageKind;
use lookin::debug::dap_protocol::*;

pub const SUITE: Suite = Suite {
    name: "dap_protocol",
    display: false,
    cases: &[("outgoing", outgoing), ("messages", messages), ("bodies", bodies)],
    ..Suite::BASE
};

fn parse(json: &str) -> Option<DapMessage> {
    dap_message_parse(json.as_bytes())
}

fn outgoing() {
    let s = dap_request(3, "next", Some("{\"threadId\":1}"));
    assert_eq!(s, "{\"seq\":3,\"type\":\"request\",\"command\":\"next\",\"arguments\":{\"threadId\":1}}");
    let s = dap_request(4, "threads", None);
    assert_eq!(s, "{\"seq\":4,\"type\":\"request\",\"command\":\"threads\"}");
    let s = dap_response_error(9, 2, "runInTerminal", "no");
    assert_eq!(s, "{\"seq\":9,\"type\":\"response\",\"request_seq\":2,\"success\":false,\"command\":\"runInTerminal\",\"message\":\"no\"}");
    let s = dap_args_initialize("gdb");
    assert!(s.contains("\"adapterID\":\"gdb\""));
    assert!(s.contains("\"linesStartAt1\":true"));
    let s = dap_args_set_breakpoints("/p/a b.c", &[3, 10], &[None, Some("i > 2")]);
    assert_eq!(
        s,
        "{\"source\":{\"path\":\"/p/a b.c\",\"name\":\"a b.c\"},\"breakpoints\":[{\"line\":3},{\"line\":10,\"condition\":\"i > 2\"}],\"sourceModified\":false}"
    );
    let s = dap_args_set_breakpoints("/p/x.c", &[], &[]);
    assert!(s.contains("\"breakpoints\":[]"));
    let s = dap_args_stack_trace(1, 0);
    assert_eq!(s, "{\"threadId\":1,\"startFrame\":0,\"levels\":64}");
    let s = dap_args_evaluate("a\"b", 7, Some("repl"));
    assert_eq!(s, "{\"expression\":\"a\\\"b\",\"frameId\":7,\"context\":\"repl\"}");
    let s = dap_args_evaluate("x", -1, None);
    assert_eq!(s, "{\"expression\":\"x\",\"context\":\"repl\"}");
    let s = dap_args_evaluate("x", 0, Some("watch")); // gdb's first frame is 0
    assert_eq!(s, "{\"expression\":\"x\",\"frameId\":0,\"context\":\"watch\"}");
    let s = dap_args_disconnect(true);
    assert_eq!(s, "{\"restart\":false,\"terminateDebuggee\":true}");
}

fn messages() {
    let m = parse("{\"seq\":5,\"type\":\"response\",\"request_seq\":2,\"success\":true,\"command\":\"initialize\",\"body\":{\"supportsConfigurationDoneRequest\":true,\"supportsTerminateRequest\":false}}").expect("a message");
    assert_eq!(m.kind, DapMessageKind::Response);
    assert_eq!(m.request_seq, 2);
    assert!(m.success);
    assert_eq!(m.command.as_deref(), Some("initialize"));
    let caps = dap_parse_capabilities(m.body());
    assert!(caps.configuration_done);
    assert!(!caps.terminate);
    assert!(!caps.conditional_breakpoints);

    let m = parse("{\"seq\":6,\"type\":\"response\",\"request_seq\":3,\"success\":false,\"command\":\"launch\",\"message\":\"failed\",\"body\":{\"error\":{\"id\":1,\"format\":\"No such program: a.out\"}}}").unwrap();
    assert!(!m.success);
    assert_eq!(m.message.as_deref(), Some("No such program: a.out"));

    let m = parse("{\"seq\":7,\"type\":\"event\",\"event\":\"stopped\",\"body\":{\"reason\":\"breakpoint\",\"threadId\":2,\"allThreadsStopped\":true,\"description\":\"Breakpoint 1\"}}").unwrap();
    assert_eq!(m.kind, DapMessageKind::Event);
    assert_eq!(m.event.as_deref(), Some("stopped"));
    let st = dap_parse_stopped(m.body()).expect("stopped");
    assert_eq!(st.reason, "breakpoint");
    assert_eq!(st.text.as_deref(), Some("Breakpoint 1"));
    assert_eq!(st.thread_id, 2);
    assert!(st.all_threads);

    let m = parse(
        "{\"seq\":8,\"type\":\"event\",\"event\":\"output\",\"body\":{\"category\":\"stdout\",\"output\":\"hi\\n\"}}",
    )
    .unwrap();
    let (out, cat) = dap_parse_output(m.body());
    assert_eq!(out.as_deref(), Some("hi\n"));
    assert_eq!(cat.as_deref(), Some("stdout"));

    let m = parse("{\"seq\":9,\"type\":\"event\",\"event\":\"exited\",\"body\":{\"exitCode\":3}}").unwrap();
    assert_eq!(dap_parse_exited(m.body()), 3);

    let m = parse("{\"seq\":11,\"type\":\"event\",\"event\":\"breakpoint\",\"body\":{\"reason\":\"changed\",\"breakpoint\":{\"id\":1,\"verified\":true,\"line\":3,\"source\":{\"path\":\"/p/a.c\"}}}}").unwrap();
    let ev = dap_parse_breakpoint_event(m.body()).expect("a breakpoint");
    assert!(ev.verified);
    assert_eq!(ev.line, 3);
    assert_eq!(ev.path.as_deref(), Some("/p/a.c"));
    let m = parse("{\"seq\":12,\"type\":\"event\",\"event\":\"breakpoint\",\"body\":{}}").unwrap();
    assert!(dap_parse_breakpoint_event(m.body()).is_none());

    let m =
        parse("{\"seq\":10,\"type\":\"request\",\"command\":\"runInTerminal\",\"arguments\":{\"args\":[]}}").unwrap();
    assert_eq!(m.kind, DapMessageKind::Request);
    assert_eq!(m.command.as_deref(), Some("runInTerminal"));
    assert!(m.arguments().is_some());

    assert!(parse("[1]").is_none());
    assert!(parse("{\"type\":\"other\"}").is_none());
    assert!(parse("nope").is_none());
}

fn bodies() {
    let m = parse("{\"type\":\"response\",\"request_seq\":1,\"success\":true,\"command\":\"x\",\"body\":{\"threads\":[{\"id\":1,\"name\":\"main\"},{\"id\":2}],\"stackFrames\":[{\"id\":100,\"name\":\"f\",\"line\":7,\"column\":3,\"source\":{\"path\":\"/p/a.c\"}},{\"id\":101,\"name\":\"_start\",\"line\":0,\"column\":0}],\"scopes\":[{\"name\":\"Locals\",\"variablesReference\":10,\"expensive\":false},{\"name\":\"Registers\",\"variablesReference\":11,\"expensive\":true}],\"variables\":[{\"name\":\"x\",\"value\":\"42\",\"type\":\"int\",\"variablesReference\":0},{\"name\":\"n\",\"value\":7,\"variablesReference\":12}],\"breakpoints\":[{\"verified\":true,\"line\":4},{\"verified\":false}],\"result\":\"0x10\"}}").unwrap();
    let body = m.body();
    let threads = dap_parse_threads(body).expect("threads");
    assert_eq!(threads.len(), 2);
    assert_eq!(threads[1].id, 2);
    assert_eq!(threads[1].name, "2");

    let frames = dap_parse_stack(body).expect("frames");
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].name, "f");
    assert_eq!(frames[0].path.as_deref(), Some("/p/a.c"));
    assert_eq!(frames[0].line, 7);
    assert!(frames[1].path.is_none());

    let scopes = dap_parse_scopes(body).expect("scopes");
    assert_eq!(scopes.len(), 2);
    assert!(scopes[1].expensive);
    assert_eq!(scopes[1].reference, 11);

    let vars = dap_parse_variables(body).expect("variables");
    assert_eq!(vars[0].kind.as_deref(), Some("int"));
    assert_eq!(vars[1].value, "7");
    assert!(vars[1].kind.is_none());
    assert_eq!(vars[1].reference, 12);

    let bps = dap_parse_breakpoints(body);
    assert_eq!(bps, vec![(true, 4), (false, 0)]);

    let (res, reference) = dap_parse_evaluate(body);
    assert_eq!(res.as_deref(), Some("0x10"));
    assert_eq!(reference, 0);
    assert!(dap_parse_threads(None).is_none());
}
