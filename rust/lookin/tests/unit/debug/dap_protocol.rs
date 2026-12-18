//! dap_protocol: the messages of the Debug Adapter Protocol.

use crate::support::dap::{message, Capabilities, Frame, Scope, Stopped, Thread, Variable};
use crate::support::{borrowed, owned, Suite};
use glib::ffi::{g_array_unref, g_free, g_ptr_array_unref, g_strdup, GArray};
use lookin::debug::dap_protocol::*;
use lookin::glib::GPtrArray;
use std::ffi::{c_char, c_int, CStr};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "dap_protocol",
    display: false,
    cases: &[("outgoing", outgoing), ("messages", messages), ("bodies", bodies)],
    ..Suite::BASE
};

/// DapMessageType (dap_protocol.rs)
const DAP_MSG_RESPONSE: c_int = 0;
const DAP_MSG_EVENT: c_int = 1;
const DAP_MSG_REQUEST: c_int = 2;

fn parse(json: &CStr) -> *mut DapMessage {
    // SAFETY: a copy of the text, taken by the parser
    unsafe { dap_message_parse(g_strdup(json.as_ptr()), json.to_bytes().len()) }
}

fn take(s: *mut c_char) -> String {
    // SAFETY: a string made by GLib, handed over
    unsafe { owned(s) }.unwrap()
}

fn text(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a C string living while the case reads it
    unsafe { borrowed(p) }
}

fn free(m: *mut DapMessage) {
    // SAFETY: a message of parse()
    unsafe { dap_message_free(m) };
}

fn outgoing() {
    // SAFETY (all the calls of the case): C strings or NULL, arrays of n
    unsafe {
        let s = take(dap_request(3, c"next".as_ptr(), c"{\"threadId\":1}".as_ptr()));
        assert_eq!(s, "{\"seq\":3,\"type\":\"request\",\"command\":\"next\",\"arguments\":{\"threadId\":1}}");
        let s = take(dap_request(4, c"threads".as_ptr(), null()));
        assert_eq!(s, "{\"seq\":4,\"type\":\"request\",\"command\":\"threads\"}");
        let s = take(dap_response_error(9, 2, c"runInTerminal".as_ptr(), c"no".as_ptr()));
        assert_eq!(s, "{\"seq\":9,\"type\":\"response\",\"request_seq\":2,\"success\":false,\"command\":\"runInTerminal\",\"message\":\"no\"}");
        let s = take(dap_args_initialize(c"gdb".as_ptr()));
        assert!(s.contains("\"adapterID\":\"gdb\""));
        assert!(s.contains("\"linesStartAt1\":true"));
        let lines: [c_int; 2] = [3, 10];
        let conds: [*const c_char; 2] = [null(), c"i > 2".as_ptr()];
        let s = take(dap_args_set_breakpoints(c"/p/a b.c".as_ptr(), lines.as_ptr(), conds.as_ptr(), 2));
        assert_eq!(
            s,
            "{\"source\":{\"path\":\"/p/a b.c\",\"name\":\"a b.c\"},\"breakpoints\":[{\"line\":3},{\"line\":10,\"condition\":\"i > 2\"}],\"sourceModified\":false}"
        );
        let s = take(dap_args_set_breakpoints(c"/p/x.c".as_ptr(), null(), null(), 0));
        assert!(s.contains("\"breakpoints\":[]"));
        let s = take(dap_args_stack_trace(1, 0));
        assert_eq!(s, "{\"threadId\":1,\"startFrame\":0,\"levels\":64}");
        let s = take(dap_args_evaluate(c"a\"b".as_ptr(), 7, c"repl".as_ptr()));
        assert_eq!(s, "{\"expression\":\"a\\\"b\",\"frameId\":7,\"context\":\"repl\"}");
        let s = take(dap_args_evaluate(c"x".as_ptr(), -1, null()));
        assert_eq!(s, "{\"expression\":\"x\",\"context\":\"repl\"}");
        let s = take(dap_args_evaluate(c"x".as_ptr(), 0, c"watch".as_ptr())); // gdb's first frame is 0
        assert_eq!(s, "{\"expression\":\"x\",\"frameId\":0,\"context\":\"watch\"}");
        let s = take(dap_args_disconnect(1));
        assert_eq!(s, "{\"restart\":false,\"terminateDebuggee\":true}");
    }
}

fn messages() {
    // SAFETY (all the calls of the case): messages of parse() and their
    // bodies, out locations of the case
    unsafe {
        let m = parse(c"{\"seq\":5,\"type\":\"response\",\"request_seq\":2,\"success\":true,\"command\":\"initialize\",\"body\":{\"supportsConfigurationDoneRequest\":true,\"supportsTerminateRequest\":false}}");
        assert!(!m.is_null());
        let mm = message(m);
        assert_eq!(mm.kind, DAP_MSG_RESPONSE);
        assert_eq!(mm.request_seq, 2);
        assert!(mm.success != 0);
        assert_eq!(text(mm.command), Some("initialize"));
        let mut caps = Capabilities::default();
        dap_parse_capabilities(mm.body.cast(), (&mut caps as *mut Capabilities).cast());
        assert!(caps.configuration_done != 0);
        assert!(caps.terminate == 0);
        assert!(caps.conditional_breakpoints == 0);
        free(m);

        let m = parse(c"{\"seq\":6,\"type\":\"response\",\"request_seq\":3,\"success\":false,\"command\":\"launch\",\"message\":\"failed\",\"body\":{\"error\":{\"id\":1,\"format\":\"No such program: a.out\"}}}");
        assert!(message(m).success == 0);
        assert_eq!(text(message(m).message), Some("No such program: a.out"));
        free(m);

        let m = parse(c"{\"seq\":7,\"type\":\"event\",\"event\":\"stopped\",\"body\":{\"reason\":\"breakpoint\",\"threadId\":2,\"allThreadsStopped\":true,\"description\":\"Breakpoint 1\"}}");
        assert_eq!(message(m).kind, DAP_MSG_EVENT);
        assert_eq!(text(message(m).event), Some("stopped"));
        let mut st = Stopped::default();
        let stp = (&mut st as *mut Stopped).cast();
        assert!(dap_parse_stopped(message(m).body.cast(), stp) != 0);
        assert_eq!(text(st.reason), Some("breakpoint"));
        assert_eq!(text(st.text), Some("Breakpoint 1"));
        assert_eq!(st.thread_id, 2);
        assert!(st.all_threads != 0);
        dap_stopped_clear(stp);
        free(m);

        let m = parse(c"{\"seq\":8,\"type\":\"event\",\"event\":\"output\",\"body\":{\"category\":\"stdout\",\"output\":\"hi\\n\"}}");
        let mut cat: *mut c_char = null_mut();
        let out = owned(dap_parse_output(message(m).body.cast(), &mut cat));
        assert_eq!(out.as_deref(), Some("hi\n"));
        assert_eq!(owned(cat).as_deref(), Some("stdout"));
        free(m);

        let m = parse(c"{\"seq\":9,\"type\":\"event\",\"event\":\"exited\",\"body\":{\"exitCode\":3}}");
        assert_eq!(dap_parse_exited(message(m).body.cast()), 3);
        free(m);

        let m = parse(c"{\"seq\":11,\"type\":\"event\",\"event\":\"breakpoint\",\"body\":{\"reason\":\"changed\",\"breakpoint\":{\"id\":1,\"verified\":true,\"line\":3,\"source\":{\"path\":\"/p/a.c\"}}}}");
        let mut verified = 0;
        let mut bline: c_int = 0;
        let mut bpath: *mut c_char = null_mut();
        assert!(dap_parse_breakpoint_event(message(m).body.cast(), &mut verified, &mut bline, &mut bpath) != 0);
        assert!(verified != 0);
        assert_eq!(bline, 3);
        assert_eq!(text(bpath), Some("/p/a.c"));
        g_free(bpath.cast());
        free(m);
        let m = parse(c"{\"seq\":12,\"type\":\"event\",\"event\":\"breakpoint\",\"body\":{}}");
        assert!(dap_parse_breakpoint_event(message(m).body.cast(), &mut verified, &mut bline, &mut bpath) == 0);
        free(m);

        let m = parse(c"{\"seq\":10,\"type\":\"request\",\"command\":\"runInTerminal\",\"arguments\":{\"args\":[]}}");
        assert_eq!(message(m).kind, DAP_MSG_REQUEST);
        assert_eq!(text(message(m).command), Some("runInTerminal"));
        assert!(!message(m).arguments.is_null());
        free(m);

        assert!(parse(c"[1]").is_null());
        assert!(parse(c"{\"type\":\"other\"}").is_null());
        assert!(parse(c"nope").is_null());
    }
}

/// Item i of an array of T
///
/// # Safety
/// i is below the length of an array of T
unsafe fn item<'a, T>(a: *mut GPtrArray, i: usize) -> &'a T {
    unsafe { &*(*(*a).pdata.add(i) as *const T) }
}

fn bodies() {
    // SAFETY (all the calls of the case): a message of parse() and its
    // body; arrays read below their lengths then unreferenced
    unsafe {
        let m = parse(c"{\"type\":\"response\",\"request_seq\":1,\"success\":true,\"command\":\"x\",\"body\":{\"threads\":[{\"id\":1,\"name\":\"main\"},{\"id\":2}],\"stackFrames\":[{\"id\":100,\"name\":\"f\",\"line\":7,\"column\":3,\"source\":{\"path\":\"/p/a.c\"}},{\"id\":101,\"name\":\"_start\",\"line\":0,\"column\":0}],\"scopes\":[{\"name\":\"Locals\",\"variablesReference\":10,\"expensive\":false},{\"name\":\"Registers\",\"variablesReference\":11,\"expensive\":true}],\"variables\":[{\"name\":\"x\",\"value\":\"42\",\"type\":\"int\",\"variablesReference\":0},{\"name\":\"n\",\"value\":7,\"variablesReference\":12}],\"breakpoints\":[{\"verified\":true,\"line\":4},{\"verified\":false}],\"result\":\"0x10\"}}");
        let body = message(m).body.cast();
        let threads = dap_parse_threads(body);
        assert_eq!((*threads).len, 2);
        let t: &Thread = item(threads, 1);
        assert_eq!(t.id, 2);
        assert_eq!(text(t.name), Some("2"));
        g_ptr_array_unref(threads.cast());

        let frames = dap_parse_stack(body);
        assert_eq!((*frames).len, 2);
        let f: &Frame = item(frames, 0);
        assert_eq!(text(f.name), Some("f"));
        assert_eq!(text(f.path), Some("/p/a.c"));
        assert_eq!(f.line, 7);
        let f: &Frame = item(frames, 1);
        assert!(f.path.is_null());
        g_ptr_array_unref(frames.cast());

        let scopes = dap_parse_scopes(body);
        assert_eq!((*scopes).len, 2);
        let sc: &Scope = item(scopes, 1);
        assert!(sc.expensive != 0);
        assert_eq!(sc.reference, 11);
        g_ptr_array_unref(scopes.cast());

        let vars = dap_parse_variables(body);
        let v: &Variable = item(vars, 0);
        assert_eq!(text(v.kind), Some("int"));
        let v: &Variable = item(vars, 1);
        assert_eq!(text(v.value), Some("7"));
        assert!(v.kind.is_null());
        assert_eq!(v.reference, 12);
        g_ptr_array_unref(vars.cast());

        let mut lines: *mut lookin::glib::GArray = null_mut();
        let verified = dap_parse_breakpoints(body, &mut lines);
        assert_eq!((*verified).len, 2);
        let vs = (*verified).data as *const c_int;
        assert!(*vs != 0);
        assert!(*vs.add(1) == 0);
        let ls = (*lines).data as *const c_int;
        assert_eq!(*ls, 4);
        assert_eq!(*ls.add(1), 0);
        g_array_unref(verified as *mut GArray);
        g_array_unref(lines as *mut GArray);

        let mut reference: i64 = -1;
        let res = owned(dap_parse_evaluate(body, &mut reference));
        assert_eq!(res.as_deref(), Some("0x10"));
        assert_eq!(reference, 0);
        free(m);
        assert!(dap_parse_threads(null()).is_null());
    }
}
