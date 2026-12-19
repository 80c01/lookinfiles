//! lsp_client against tests/fixtures/fake_lsp.py (a minimal language
//! server in Python; skipped without python3).

use crate::support::{borrowed, cstr, owned, skip, tmp_dir, Suite};
use lookin::code::lsp_client::{
    lsp_client_cancel, lsp_client_close_document, lsp_client_free, lsp_client_get_capabilities,
    lsp_client_get_documents, lsp_client_get_name, lsp_client_get_root, lsp_client_get_state, lsp_client_new,
    lsp_client_new_mapped, lsp_client_request, lsp_client_set_request_func, lsp_client_sync_document, LspClient,
};
use lookin::code::lsp_protocol::{
    lsp_completion_list_free, lsp_params_completion, lsp_params_position, lsp_params_rename,
    lsp_params_workspace_symbol, lsp_parse_completions, lsp_parse_hover, lsp_parse_locations, lsp_parse_symbols,
    lsp_parse_workspace_edit, lsp_workspace_edit_free, LspCompletionItem, LspFileEdits, LspLocation, LspMessage,
    LspSymbol, LspTextEdit,
};
use lookin::formats::json_view::JsonValue;
use lookin::glib::{ptr_array_items, GPtrArray};
use std::ffi::{c_char, c_int, c_void, CString};
use std::ptr::{null, null_mut};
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

fn ctx_of<'a>(data: *mut c_void) -> &'a mut Ctx {
    // SAFETY: the data of every call is the case's Ctx, alive over it
    unsafe { &mut *(data as *mut Ctx) }
}

unsafe extern "C" fn on_state(_client: *mut LspClient, state: c_int, data: *mut c_void) {
    let ctx = ctx_of(data);
    ctx.state = state;
    ctx.state_calls += 1;
}

/// The result of an answer, as the parsers take it
unsafe fn res(msg: *const LspMessage) -> *const JsonValue {
    (*msg).result().map_or(null(), |v| v as *const JsonValue)
}

/// A parameter string as a C string
fn cs(v: Vec<u8>) -> CString {
    CString::new(v).unwrap()
}

fn items<'a, T>(a: *mut GPtrArray) -> &'a [*mut T] {
    // SAFETY: an array of T, alive while the caller uses it
    unsafe { ptr_array_items::<T>(a) }
}

unsafe extern "C" fn on_definition(_client: *mut LspClient, msg: *const LspMessage, data: *mut c_void) {
    let ctx = ctx_of(data);
    if msg.is_null() {
        ctx.failures += 1;
        return;
    }
    let locs = lsp_parse_locations(res(msg));
    ctx.last = Some(match items::<LspLocation>(locs).first() {
        Some(&l) => format!("{}:{}", (*l).line, (*l).column),
        None => "none".to_string(),
    });
    glib::ffi::g_ptr_array_unref(locs.cast());
    ctx.answers += 1;
}

unsafe extern "C" fn on_hover(_client: *mut LspClient, msg: *const LspMessage, data: *mut c_void) {
    let ctx = ctx_of(data);
    if msg.is_null() {
        ctx.failures += 1;
        return;
    }
    ctx.last = owned(lsp_parse_hover(res(msg)));
    ctx.answers += 1;
}

unsafe extern "C" fn on_completion(_client: *mut LspClient, msg: *const LspMessage, data: *mut c_void) {
    let ctx = ctx_of(data);
    if msg.is_null() {
        ctx.failures += 1;
        return;
    }
    let cl = lsp_parse_completions(res(msg));
    ctx.last = Some(match items::<LspCompletionItem>((*cl).items).first() {
        Some(&it) => borrowed((*it).label).unwrap().to_string(),
        None => String::new(),
    });
    lsp_completion_list_free(cl);
    ctx.answers += 1;
}

unsafe extern "C" fn on_ws_symbols(_client: *mut LspClient, msg: *const LspMessage, data: *mut c_void) {
    let ctx = ctx_of(data);
    if msg.is_null() {
        ctx.failures += 1;
        return;
    }
    let syms = lsp_parse_symbols(res(msg));
    ctx.last = Some(match items::<LspSymbol>(syms).first() {
        Some(&s) => borrowed((*s).name).unwrap().to_string(),
        None => String::new(),
    });
    glib::ffi::g_ptr_array_unref(syms.cast());
    ctx.answers += 1;
}

unsafe extern "C" fn on_rename(_client: *mut LspClient, msg: *const LspMessage, data: *mut c_void) {
    let ctx = ctx_of(data);
    if msg.is_null() {
        ctx.failures += 1;
        return;
    }
    let ws = lsp_parse_workspace_edit(res(msg));
    let fe = if ws.is_null() { None } else { items::<LspFileEdits>((*ws).files).first().copied() };
    let te = fe.and_then(|fe| items::<LspTextEdit>((*fe).edits).first().copied());
    ctx.last = Some(te.map_or(String::new(), |te| borrowed((*te).new_text).unwrap().to_string()));
    lsp_workspace_edit_free(ws);
    ctx.answers += 1;
}

unsafe extern "C" fn count_destroy(data: *mut c_void) {
    ctx_of(data).destroyed += 1;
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
    glib::ffi::G_SOURCE_REMOVE
}

fn python() -> Option<String> {
    // SAFETY: a C string; the result g_malloc'd or NULL
    unsafe { owned(glib::ffi::g_find_program_in_path(c"python3".as_ptr())) }
}

/// The server's command line: python3, the script (absolute: the server
/// runs in the project root, the temporary directory here), extra
fn server_argv(extra: Option<&str>) -> Option<Vec<CString>> {
    let python = python()?;
    let script = std::env::current_dir().unwrap().join("tests").join("fixtures").join("fake_lsp.py");
    let mut argv = vec![cstr(&python), cstr(script.to_str().unwrap())];
    if let Some(e) = extra {
        argv.push(cstr(e));
    }
    Some(argv)
}

fn argv_ptrs(argv: &[CString]) -> Vec<*mut c_char> {
    argv.iter().map(|a| a.as_ptr() as *mut c_char).chain(std::iter::once(null_mut())).collect()
}

unsafe extern "C" fn on_server_request(_client: *mut LspClient, msg: *const LspMessage, data: *mut c_void) -> *mut c_char {
    let ctx = ctx_of(data);
    if (*msg).method.as_deref() != Some(&b"workspace/applyEdit"[..]) {
        return null_mut();
    }
    ctx.destroyed += 100; // seen
    glib::ffi::g_strdup(c"{\"applied\":true}".as_ptr())
}

unsafe extern "C" fn on_executed(_client: *mut LspClient, msg: *const LspMessage, data: *mut c_void) {
    let ctx = ctx_of(data);
    if msg.is_null() {
        ctx.failures += 1;
        return;
    }
    ctx.last = (*msg).result().and_then(JsonValue::string).map(|v| String::from_utf8(v).unwrap());
    ctx.answers += 1;
}

fn tmp() -> String {
    // SAFETY: a static string of GLib
    unsafe { borrowed(glib::ffi::g_get_tmp_dir()).unwrap().to_string() }
}

type Func = unsafe extern "C" fn(*mut LspClient, *const LspMessage, *mut c_void);

fn request(c: *mut LspClient, method: &str, params: *const c_char, func: Func, ctx: *mut Ctx, destroy: bool) -> i64 {
    let m = cstr(method);
    // SAFETY: a client, C strings, the case's Ctx alive over the request
    unsafe {
        lsp_client_request(c, m.as_ptr(), params, Some(func), ctx.cast(),
                           if destroy { Some(count_destroy) } else { None })
    }
}

fn requests() {
    let Some(argv) = server_argv(None) else {
        skip("python3 is not installed");
        return;
    };
    let ctx: *mut Ctx = Box::into_raw(Box::<Ctx>::default());
    let doc = cstr(&format!("{}/a.c", tmp()));
    let t = cstr(&tmp());
    let mut args = argv_ptrs(&argv);
    let mut err: *mut c_void = null_mut();
    // SAFETY: the argv vector, C strings, the case's Ctx alive over the
    // client; every string g_malloc'd by the module freed
    unsafe {
        let c = lsp_client_new(args.as_mut_ptr(), t.as_ptr(), Some(on_state), ctx.cast(), &mut err);
        assert!(err.is_null());
        assert_eq!(lsp_client_get_state(c), LSP_CLIENT_STARTING);
        // Queued until initialized
        lsp_client_sync_document(c, doc.as_ptr(), c"first text".as_ptr());
        let params = cs(lsp_params_position(doc.as_bytes(), 3, 5, -1));
        let id = request(c, "textDocument/definition", params.as_ptr(), on_definition, ctx, true);
        assert!(id > 0);
        wait_for(|| (*ctx).answers == 1);
        assert_eq!((*ctx).state, LSP_CLIENT_READY);
        assert_eq!((*ctx).last.as_deref(), Some("4:5"));
        assert_eq!((*ctx).destroyed, 1);
        assert_eq!(borrowed(lsp_client_get_name(c)), Some("fake-lsp"));
        let caps = lsp_client_get_capabilities(c);
        assert_ne!((*caps).definition, 0);
        assert_eq!((*caps).references, 0);
        assert_ne!((*caps).workspace_symbol, 0);
        assert_ne!((*caps).completion, 0);
        assert_eq!(borrowed((*caps).completion_triggers), Some(".>"));
        assert_ne!((*caps).rename, 0);
        assert_ne!((*caps).prepare_rename, 0);
        assert_eq!(borrowed((*caps).signature_triggers), Some("("));

        // The server sees the documents as synchronized
        let hover = cs(lsp_params_position(doc.as_bytes(), 0, 0, -1));
        request(c, "textDocument/hover", hover.as_ptr(), on_hover, ctx, false);
        wait_for(|| (*ctx).answers == 2);
        assert_eq!((*ctx).last.as_deref(), Some("first text"));
        lsp_client_sync_document(c, doc.as_ptr(), c"first text".as_ptr()); // unchanged: nothing sent
        lsp_client_sync_document(c, doc.as_ptr(), c"second \"text\"\n".as_ptr());
        request(c, "textDocument/hover", hover.as_ptr(), on_hover, ctx, false);
        wait_for(|| (*ctx).answers == 3);
        assert_eq!((*ctx).last.as_deref(), Some("second \"text\"")); // hover text is trimmed
        let docs: *mut glib::ffi::GList = lsp_client_get_documents(c).cast();
        assert_eq!(glib::ffi::g_list_length(docs), 1);
        glib::ffi::g_list_free(docs);
        lsp_client_close_document(c, doc.as_ptr());
        assert!(lsp_client_get_documents(c).is_null());

        // Completion, workspace/symbol, and rename round-trips
        let comp_p = cs(lsp_params_completion(doc.as_bytes(), 0, 2, Some(b".")));
        request(c, "textDocument/completion", comp_p.as_ptr(), on_completion, ctx, false);
        wait_for(|| (*ctx).answers == 4);
        assert_eq!((*ctx).last.as_deref(), Some("fake_fn"));

        let ws_p = cs(lsp_params_workspace_symbol(b"foo"));
        request(c, "workspace/symbol", ws_p.as_ptr(), on_ws_symbols, ctx, false);
        wait_for(|| (*ctx).answers == 5);
        assert_eq!((*ctx).last.as_deref(), Some("ws_foo"));

        let ren_p = cs(lsp_params_rename(doc.as_bytes(), 0, 0, b"bar"));
        request(c, "textDocument/rename", ren_p.as_ptr(), on_rename, ctx, false);
        wait_for(|| (*ctx).answers == 6);
        assert_eq!((*ctx).last.as_deref(), Some("bar"));

        // A server request answered by the request function
        lsp_client_set_request_func(c, Some(on_server_request), ctx.cast());
        request(c, "workspace/executeCommand", c"{\"command\":\"x\"}".as_ptr(), on_executed, ctx, false);
        wait_for(|| (*ctx).answers == 7);
        assert_eq!((*ctx).last.as_deref(), Some("applied"));
        assert_eq!((*ctx).destroyed, 101);
        (*ctx).destroyed -= 100;

        // A cancelled request is never answered; an unknown method fails
        let id = request(c, "textDocument/definition", params.as_ptr(), on_definition, ctx, true);
        lsp_client_cancel(c, id);
        assert_eq!((*ctx).destroyed, 2);
        request(c, "textDocument/unknown", params.as_ptr(), on_definition, ctx, false);
        wait_for(|| (*ctx).failures == 1);
        assert_eq!((*ctx).answers, 7);

        // Freed with a request pending: dropped, destroy called
        request(c, "textDocument/definition", params.as_ptr(), on_definition, ctx, true);
        lsp_client_free(c);
        assert_eq!((*ctx).destroyed, 3);
        assert_eq!((*ctx).answers, 7);
        // Let the exit / reaping run
        for _ in 0..50 {
            glib::ffi::g_main_context_iteration(null_mut(), 0);
        }
        drop(Box::from_raw(ctx));
    }
}

fn server_dies() {
    let Some(argv) = server_argv(Some("--crash-on-definition")) else {
        skip("python3 is not installed");
        return;
    };
    let ctx: *mut Ctx = Box::into_raw(Box::<Ctx>::default());
    let doc = cstr(&format!("{}/a.c", tmp()));
    let t = cstr(&tmp());
    let mut args = argv_ptrs(&argv);
    // SAFETY: the argv vector, C strings, the case's Ctx alive over the client
    unsafe {
        let c = lsp_client_new(args.as_mut_ptr(), t.as_ptr(), Some(on_state), ctx.cast(), null_mut());
        let params = cs(lsp_params_position(doc.as_bytes(), 0, 0, -1));
        request(c, "textDocument/definition", params.as_ptr(), on_definition, ctx, true);
        wait_for(|| (*ctx).state == LSP_CLIENT_FAILED);
        assert_eq!((*ctx).failures, 1);
        assert_eq!((*ctx).destroyed, 1);
        // Requests on a failed client: refused at once
        assert_eq!(request(c, "x", null(), on_definition, ctx, true), 0);
        assert_eq!((*ctx).destroyed, 2);
        lsp_client_free(c);
        drop(Box::from_raw(ctx));
    }
}

/// A server of a remote machine: its folder is not here (no chdir into
/// it), the paths of the messages written as the machine knows them
fn mapped() {
    let Some(argv) = server_argv(None) else {
        skip("python3 is not installed");
        return;
    };
    let ctx: *mut Ctx = Box::into_raw(Box::<Ctx>::default());
    let here = "/lookin-no-such-mount";
    let root = format!("{here}/proj");
    let doc = cstr(&format!("{root}/a.c"));
    let (h, r, t) = (cstr(here), cstr(&root), cstr(&tmp()));
    let mut args = argv_ptrs(&argv);
    let mut err: *mut c_void = null_mut();
    // SAFETY: the argv vector, C strings, the case's Ctx alive over the client
    unsafe {
        let c = lsp_client_new_mapped(args.as_mut_ptr(), r.as_ptr(), h.as_ptr(), t.as_ptr(), Some(on_state),
                                      ctx.cast(), &mut err);
        assert!(err.is_null());
        assert!(!c.is_null());
        let params = cs(lsp_params_position(doc.as_bytes(), 3, 5, -1));
        request(c, "textDocument/definition", params.as_ptr(), on_definition, ctx, true);
        wait_for(|| (*ctx).answers == 1);
        assert_eq!((*ctx).state, LSP_CLIENT_READY);
        assert_eq!(borrowed(lsp_client_get_root(c)), Some(root.as_str())); // as seen here
        lsp_client_free(c);
        drop(Box::from_raw(ctx));
    }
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
    let argv = [cstr(&python), cstr(script.to_str().unwrap()), cstr(dir.to_str().unwrap())];
    let mut args = argv_ptrs(&argv);
    let d = cstr(dir.to_str().unwrap());
    let ctx: *mut Ctx = Box::into_raw(Box::<Ctx>::default());
    // SAFETY: the argv vector, C strings, the case's Ctx alive over the client
    unsafe {
        let c = lsp_client_new(args.as_mut_ptr(), d.as_ptr(), Some(on_state), ctx.cast(), null_mut());
        assert!(!c.is_null());
        wait_for(|| (*ctx).state == LSP_CLIENT_READY);
        request(c, "x/last", c"{}".as_ptr(), on_definition, ctx, true);
        lsp_client_free(c); // the main loop has not run since the request
    }
    // SAFETY: the case's Ctx
    assert_eq!(unsafe { (*ctx).destroyed }, 1);
    let mut text = String::new();
    wait_for(|| {
        text = std::fs::read_to_string(&log).unwrap_or_default();
        text.contains("\nexit ")
    });
    let last = text.find("\nx/last ");
    let shutdown = text.find("\nshutdown ");
    assert!(last.is_some() && shutdown.is_some());
    assert!(last < shutdown && shutdown < text.find("\nexit "));
    // SAFETY: the case's Ctx, the client freed: dropped
    let ctx = unsafe { Box::from_raw(ctx) };
    assert_eq!(ctx.answers + ctx.failures, 0);
    let _ = std::fs::remove_file(&log);
    let _ = std::fs::remove_file(&current);
    let _ = std::fs::remove_dir(&dir);
}

fn missing_program() {
    let argv = [cstr("lookin-no-such-language-server")];
    let mut args = argv_ptrs(&argv);
    let t = cstr(&tmp());
    let mut err: *mut c_void = null_mut();
    // SAFETY: the argv vector, a C string, a GError location
    unsafe {
        let c = lsp_client_new(args.as_mut_ptr(), t.as_ptr(), None, null_mut(), &mut err);
        assert!(c.is_null());
        assert!(!err.is_null());
        glib::ffi::g_error_free(err.cast());
    }
}
