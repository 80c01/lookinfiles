//! lsp_client against tests/fixtures/fake_lsp.py (a minimal language
//! server in Python; skipped without python3).

use crate::support::{borrowed, owned, skip, tmp_dir, Suite};
use lookin::code::lsp_client::{LspClient, LspResponseFunc};
use lookin::code::lsp_protocol::{
    lsp_params_completion, lsp_params_position, lsp_params_rename, lsp_params_workspace_symbol, lsp_parse_completions,
    lsp_parse_hover, lsp_parse_locations, lsp_parse_symbols, lsp_parse_workspace_edit, LspMessage,
};
use lookin::formats::json_view::JsonValue;
use std::cell::RefCell;
use std::ffi::{c_int, c_void};
use std::ptr::null_mut;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "lsp_client",
    cases: &[
        ("requests", requests),
        ("server_dies", server_dies),
        ("missing_program", missing_program),
        ("mapped", mapped),
        ("freed_writing", freed_writing),
    ],
    ..Suite::BASE
};

// LspClientState (code/lsp_client.rs)
const LSP_CLIENT_STARTING: c_int = 0;
const LSP_CLIENT_READY: c_int = 1;
const LSP_CLIENT_FAILED: c_int = 2;

#[derive(Default)]
struct Ctx {
    state: c_int,
    #[allow(dead_code)]
    state_calls: i32,
    answers: i32,
    failures: i32,
    /// hover text or "line:col" of a definition
    last: Option<String>,
    destroyed: i32,
}

type C = Rc<RefCell<Ctx>>;

fn on_state(ctx: &C) -> lookin::code::lsp_client::LspStateFunc {
    let ctx = ctx.clone();
    Box::new(move |_client, state| {
        let mut c = ctx.borrow_mut();
        c.state = state;
        c.state_calls += 1;
    })
}

/// Counts the drop of a request's function ("destroyed")
struct Destroy(C);

impl Drop for Destroy {
    fn drop(&mut self) {
        self.0.borrow_mut().destroyed += 1;
    }
}

type Parse = fn(&LspMessage) -> Option<String>;

fn parse_definition(msg: &LspMessage) -> Option<String> {
    let locs = lsp_parse_locations(msg.result());
    Some(match locs.first() {
        Some(l) => format!("{}:{}", l.line, l.column),
        None => "none".to_string(),
    })
}

fn parse_hover(msg: &LspMessage) -> Option<String> {
    lsp_parse_hover(msg.result()).map(|s| s.into_string().unwrap())
}

fn parse_completion(msg: &LspMessage) -> Option<String> {
    let cl = lsp_parse_completions(msg.result());
    Some(cl.items.first().map_or(String::new(), |it| it.label.to_str().unwrap().to_string()))
}

fn parse_ws_symbols(msg: &LspMessage) -> Option<String> {
    let syms = lsp_parse_symbols(msg.result());
    Some(syms.first().map_or(String::new(), |s| s.name.to_str().unwrap().to_string()))
}

fn parse_rename(msg: &LspMessage) -> Option<String> {
    let ws = lsp_parse_workspace_edit(msg.result());
    let te = ws.as_ref().and_then(|ws| ws.files.first()).and_then(|fe| fe.edits.first());
    Some(te.map_or(String::new(), |te| te.new_text.to_str().unwrap().to_string()))
}

fn parse_executed(msg: &LspMessage) -> Option<String> {
    msg.result().and_then(JsonValue::string).map(|v| String::from_utf8(v).unwrap())
}

/// A request's function: the answer parsed into last (answers), or a
/// failure counted; its drop counted when destroy
fn answer(ctx: &C, parse: Parse, destroy: bool) -> LspResponseFunc {
    let ctx = ctx.clone();
    let guard = destroy.then(|| Destroy(ctx.clone()));
    Box::new(move |_client, msg: Option<&LspMessage>| {
        let _guard = guard;
        let mut c = ctx.borrow_mut();
        match msg {
            None => c.failures += 1,
            Some(m) => {
                c.last = parse(m);
                c.answers += 1;
            }
        }
    })
}

/// Run the main context until cond becomes true (or 10 s pass)
#[track_caller]
fn wait_for(mut cond: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    let mut timed_out = false;
    while !cond() && !timed_out {
        // SAFETY: the default main context (blocking at most 50 ms: a
        // timeout source wakes it)
        unsafe {
            let t = glib::ffi::g_timeout_add(50, Some(wake), null_mut());
            glib::ffi::g_main_context_iteration(null_mut(), 1);
            glib::ffi::g_source_remove(t);
        }
        timed_out = Instant::now() >= end;
    }
    assert!(!timed_out);
}

unsafe extern "C" fn wake(_data: *mut c_void) -> c_int {
    glib::ffi::G_SOURCE_CONTINUE // removed by wait_for() (a second removal is fatal)
}

fn python() -> Option<String> {
    // SAFETY: a C string; the result g_malloc'd or NULL
    unsafe { owned(glib::ffi::g_find_program_in_path(c"python3".as_ptr())) }
}

/// The server's command line: python3, the script (absolute: the server
/// runs in the project root, the temporary directory here), extra
fn server_argv(extra: Option<&str>) -> Option<Vec<String>> {
    let python = python()?;
    let script = std::env::current_dir().unwrap().join("tests").join("fixtures").join("fake_lsp.py");
    let mut argv = vec![python, script.to_str().unwrap().to_string()];
    if let Some(e) = extra {
        argv.push(e.to_string());
    }
    Some(argv)
}

fn words(argv: &[String]) -> Vec<&[u8]> {
    argv.iter().map(String::as_bytes).collect()
}

fn tmp() -> String {
    // SAFETY: a static string of GLib
    unsafe { borrowed(glib::ffi::g_get_tmp_dir()).unwrap().to_string() }
}

fn request(c: &LspClient, method: &str, params: Option<&[u8]>, parse: Parse, ctx: &C, destroy: bool) -> i64 {
    c.request(method, params, Some(answer(ctx, parse, destroy)))
}

fn get<T>(ctx: &C, f: impl FnOnce(&Ctx) -> T) -> T {
    f(&ctx.borrow())
}

fn requests() {
    let Some(argv) = server_argv(None) else {
        skip("python3 is not installed");
        return;
    };
    let ctx: C = C::default();
    let doc = format!("{}/a.c", tmp());
    let t = tmp();
    let c = LspClient::new(&words(&argv), Some(t.as_bytes()), Some(on_state(&ctx))).unwrap();
    assert_eq!(c.state(), LSP_CLIENT_STARTING);
    // Queued until initialized
    c.sync_document(doc.as_bytes(), b"first text");
    let params = lsp_params_position(doc.as_bytes(), 3, 5, -1);
    let id = request(&c, "textDocument/definition", Some(&params), parse_definition, &ctx, true);
    assert!(id > 0);
    wait_for(|| get(&ctx, |x| x.answers) == 1);
    assert_eq!(get(&ctx, |x| x.state), LSP_CLIENT_READY);
    assert_eq!(get(&ctx, |x| x.last.clone()).as_deref(), Some("4:5"));
    assert_eq!(get(&ctx, |x| x.destroyed), 1);
    assert_eq!(c.name(), b"fake-lsp");
    let caps = c.capabilities().unwrap();
    assert!(caps.definition);
    assert!(!caps.references);
    assert!(caps.workspace_symbol);
    assert!(caps.completion);
    assert_eq!(caps.completion_triggers.to_str(), Ok(".>"));
    assert!(caps.rename);
    assert!(caps.prepare_rename);
    assert_eq!(caps.signature_triggers.to_str(), Ok("("));

    // The server sees the documents as synchronized
    let hover = lsp_params_position(doc.as_bytes(), 0, 0, -1);
    request(&c, "textDocument/hover", Some(&hover), parse_hover, &ctx, false);
    wait_for(|| get(&ctx, |x| x.answers) == 2);
    assert_eq!(get(&ctx, |x| x.last.clone()).as_deref(), Some("first text"));
    c.sync_document(doc.as_bytes(), b"first text"); // unchanged: nothing sent
    c.sync_document(doc.as_bytes(), b"second \"text\"\n");
    request(&c, "textDocument/hover", Some(&hover), parse_hover, &ctx, false);
    wait_for(|| get(&ctx, |x| x.answers) == 3);
    assert_eq!(get(&ctx, |x| x.last.clone()).as_deref(), Some("second \"text\"")); // hover text is trimmed
    assert_eq!(c.documents().len(), 1);
    c.close_document(doc.as_bytes());
    assert!(c.documents().is_empty());

    // Completion, workspace/symbol, and rename round-trips
    let comp_p = lsp_params_completion(doc.as_bytes(), 0, 2, Some(b"."));
    request(&c, "textDocument/completion", Some(&comp_p), parse_completion, &ctx, false);
    wait_for(|| get(&ctx, |x| x.answers) == 4);
    assert_eq!(get(&ctx, |x| x.last.clone()).as_deref(), Some("fake_fn"));

    let ws_p = lsp_params_workspace_symbol(b"foo");
    request(&c, "workspace/symbol", Some(&ws_p), parse_ws_symbols, &ctx, false);
    wait_for(|| get(&ctx, |x| x.answers) == 5);
    assert_eq!(get(&ctx, |x| x.last.clone()).as_deref(), Some("ws_foo"));

    let ren_p = lsp_params_rename(doc.as_bytes(), 0, 0, b"bar");
    request(&c, "textDocument/rename", Some(&ren_p), parse_rename, &ctx, false);
    wait_for(|| get(&ctx, |x| x.answers) == 6);
    assert_eq!(get(&ctx, |x| x.last.clone()).as_deref(), Some("bar"));

    // A server request answered by the request function
    let seen = ctx.clone();
    c.set_request_func(Some(Rc::new(move |_client, msg: &LspMessage| {
        if msg.method.as_deref() != Some(&b"workspace/applyEdit"[..]) {
            return None;
        }
        seen.borrow_mut().destroyed += 100; // seen
        Some(b"{\"applied\":true}".to_vec())
    })));
    request(&c, "workspace/executeCommand", Some(b"{\"command\":\"x\"}"), parse_executed, &ctx, false);
    wait_for(|| get(&ctx, |x| x.answers) == 7);
    assert_eq!(get(&ctx, |x| x.last.clone()).as_deref(), Some("applied"));
    assert_eq!(get(&ctx, |x| x.destroyed), 101);
    ctx.borrow_mut().destroyed -= 100;

    // A cancelled request is never answered; an unknown method fails
    let id = request(&c, "textDocument/definition", Some(&params), parse_definition, &ctx, true);
    c.cancel(id);
    assert_eq!(get(&ctx, |x| x.destroyed), 2);
    request(&c, "textDocument/unknown", Some(&params), parse_definition, &ctx, false);
    wait_for(|| get(&ctx, |x| x.failures) == 1);
    assert_eq!(get(&ctx, |x| x.answers), 7);

    // Freed with a request pending: dropped, destroy called
    request(&c, "textDocument/definition", Some(&params), parse_definition, &ctx, true);
    c.set_request_func(None); // (its closure holds the context)
    drop(c);
    assert_eq!(get(&ctx, |x| x.destroyed), 3);
    assert_eq!(get(&ctx, |x| x.answers), 7);
    // Let the exit / reaping run
    for _ in 0..50 {
        // SAFETY: the default main context
        unsafe { glib::ffi::g_main_context_iteration(null_mut(), 0) };
    }
}

fn server_dies() {
    let Some(argv) = server_argv(Some("--crash-on-definition")) else {
        skip("python3 is not installed");
        return;
    };
    let ctx: C = C::default();
    let doc = format!("{}/a.c", tmp());
    let t = tmp();
    let c = LspClient::new(&words(&argv), Some(t.as_bytes()), Some(on_state(&ctx))).unwrap();
    let params = lsp_params_position(doc.as_bytes(), 0, 0, -1);
    request(&c, "textDocument/definition", Some(&params), parse_definition, &ctx, true);
    wait_for(|| get(&ctx, |x| x.state) == LSP_CLIENT_FAILED);
    assert_eq!(get(&ctx, |x| x.failures), 1);
    assert_eq!(get(&ctx, |x| x.destroyed), 1);
    // Requests on a failed client: refused at once
    assert_eq!(request(&c, "x", None, parse_definition, &ctx, true), 0);
    assert_eq!(get(&ctx, |x| x.destroyed), 2);
}

/// A server of a remote machine: its folder is not here (no chdir into
/// it), the paths of the messages written as the machine knows them
fn mapped() {
    let Some(argv) = server_argv(None) else {
        skip("python3 is not installed");
        return;
    };
    let ctx: C = C::default();
    let here = "/lookin-no-such-mount";
    let root = format!("{here}/proj");
    let doc = format!("{root}/a.c");
    let t = tmp();
    let c = LspClient::new_mapped(&words(&argv), Some(root.as_bytes()), Some((here.as_bytes(), t.as_bytes())),
                                  Some(on_state(&ctx))).unwrap();
    let params = lsp_params_position(doc.as_bytes(), 3, 5, -1);
    request(&c, "textDocument/definition", Some(&params), parse_definition, &ctx, true);
    wait_for(|| get(&ctx, |x| x.answers) == 1);
    assert_eq!(get(&ctx, |x| x.state), LSP_CLIENT_READY);
    assert_eq!(c.root(), Some(root.as_bytes())); // as seen here
}

/// Freed while a message is being written: the server still gets it, then
/// shutdown and exit, in order (it is not left to be killed)
fn freed_writing() {
    let Some(python) = python() else {
        skip("python3 is not installed");
        return;
    };
    let dir = tmp_dir("lsp-client-XXXXXX");
    let log = dir.join("log");
    let current = dir.join("current");
    let script = std::env::current_dir().unwrap().join("tests").join("fixtures").join("fake_lsp_script.py");
    let argv = [python, script.to_str().unwrap().to_string(), dir.to_str().unwrap().to_string()];
    let ctx: C = C::default();
    let c = LspClient::new(&words(&argv), Some(dir.to_str().unwrap().as_bytes()), Some(on_state(&ctx))).unwrap();
    wait_for(|| get(&ctx, |x| x.state) == LSP_CLIENT_READY);
    request(&c, "x/last", Some(b"{}"), parse_definition, &ctx, true);
    drop(c); // the main loop has not run since the request
    assert_eq!(get(&ctx, |x| x.destroyed), 1);
    let mut text = String::new();
    wait_for(|| {
        text = std::fs::read_to_string(&log).unwrap_or_default();
        text.contains("\nexit ")
    });
    let last = text.find("\nx/last ");
    let shutdown = text.find("\nshutdown ");
    assert!(last.is_some() && shutdown.is_some());
    assert!(last < shutdown && shutdown < text.find("\nexit "));
    assert_eq!(get(&ctx, |x| x.answers + x.failures), 0);
    let _ = std::fs::remove_file(&log);
    let _ = std::fs::remove_file(&current);
    let _ = std::fs::remove_dir(&dir);
}

fn missing_program() {
    let t = tmp();
    let c = LspClient::new(&[b"lookin-no-such-language-server"], Some(t.as_bytes()), None);
    assert!(c.is_err());
}
