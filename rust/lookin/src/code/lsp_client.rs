//! One language server process (code/lsp_client.rs): GSubprocess pipes
//! read and written asynchronously with GIO on the thread-default main
//! context, messages of lsp_protocol.
//!
//! The client is a raw box for code_intel; the pending answers and the
//! documents stay GHashTables: failed answers come in their order, and
//! lsp_client_get_documents() lists the table's keys.

use crate::formats::json_view::JsonValue;
use crate::code::lsp_protocol::{
    lsp_frame_bytes, lsp_language_id, lsp_map_paths, lsp_message_parse, lsp_notification,
    lsp_params_cancel, lsp_params_did_change, lsp_params_did_close, lsp_params_did_open, lsp_params_initialize,
    lsp_parse_capabilities, lsp_reply, lsp_request, LspCapabilities, LspMessage, LspReader,
};
use crate::glib::{self, cstr, hash_table_pairs, strdup, Gboolean, GDestroyNotify, GHashTable};
use gtk4::gio;
use gtk4::gio::prelude::*;
use gtk4::glib as gl;
use gtk4::glib::translate::IntoGlibPtr;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::{c_char, c_int, c_void, CStr, CString, OsStr};
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::time::Duration;

const READ_CHUNK: usize = 65536;
const EXIT_DELAY_MS: u64 = 2000;

// LspClientState
const STARTING: c_int = 0;
const READY: c_int = 1;
const FAILED: c_int = 2;

/// LspResponseFunc
pub type LspResponseFunc = unsafe extern "C" fn(*mut LspClient, *const LspMessage, *mut c_void);
/// LspStateFunc
pub type LspStateFunc = unsafe extern "C" fn(*mut LspClient, c_int, *mut c_void);
/// LspNotifyFunc
pub type LspNotifyFunc = unsafe extern "C" fn(*mut LspClient, *const LspMessage, *mut c_void);
/// LspRequestFunc
pub type LspRequestFunc = unsafe extern "C" fn(*mut LspClient, *const LspMessage, *mut c_void) -> *mut c_char;

extern "C" {
    fn g_int64_hash(v: *const c_void) -> u32;
    fn g_int64_equal(a: *const c_void, b: *const c_void) -> Gboolean;
    fn g_hash_table_steal_extended(table: *mut GHashTable, key: *const c_void, orig_key: *mut *mut c_void, value: *mut *mut c_void) -> Gboolean;
    fn g_hash_table_remove(table: *mut GHashTable, key: *const c_void) -> Gboolean;
    fn g_hash_table_get_keys(table: *mut GHashTable) -> *mut c_void;
    fn g_malloc(n: usize) -> *mut c_void;
}

struct Pending {
    func: Option<LspResponseFunc>,
    data: *mut c_void,
    destroy: Option<GDestroyNotify>,
}

struct Document {
    version: c_int,
    digest: Option<String>, // SHA-1 of the last text sent
}

/// What goes to the server's stdin. Apart from the client, which may be freed
/// while a write is under way: the writer then ends what it has to write
/// (shutdown and exit last) by itself
struct Writer {
    client: Cell<*mut LspClient>, // NULL once the client is freed
    input: gio::OutputStream,     // server stdin
    cancellable: gio::Cancellable,
    writes: RefCell<VecDeque<gl::Bytes>>, // framed messages to write
    writing: Cell<bool>,
}

/// LspClient (opaque to C)
pub struct LspClient {
    proc_: gio::Subprocess,
    output: gio::InputStream, // server stdout
    cancellable: gio::Cancellable,
    reader: LspReader,
    state: c_int,
    caps: Option<LspCapabilities>,
    root: Option<CString>,
    program: CString,
    on_state: Option<LspStateFunc>,
    state_data: *mut c_void,
    on_notify: Option<LspNotifyFunc>,
    notify_data: *mut c_void,
    on_request: Option<LspRequestFunc>,
    request_data: *mut c_void,
    next_id: i64,
    /// id (g_malloc'd i64) -> Box<Pending>: a GHashTable, so that the
    /// answers that fail come in the same order as before
    pending: *mut GHashTable,
    queued: VecDeque<Vec<u8>>, // messages waiting for initialize
    writer: Rc<Writer>,
    /// path -> Box<Document>: a GHashTable for lsp_client_get_documents()
    documents: *mut GHashTable,
    map: Option<(Vec<u8>, Vec<u8>)>, // a server on a remote machine: the folder seen here, and there
}

unsafe extern "C" fn pending_free(p: *mut c_void) {
    let pd = Box::from_raw(p.cast::<Pending>());
    if let Some(destroy) = pd.destroy {
        destroy(pd.data);
    }
}

unsafe extern "C" fn document_free(p: *mut c_void) {
    drop(Box::from_raw(p.cast::<Document>()));
}

unsafe fn pending_table() -> *mut GHashTable {
    glib::g_hash_table_new_full(g_int64_hash, g_int64_equal, Some(glib::g_free), Some(pending_free))
}

// --- Writing ---

/// Close the server's stdin: the writer is done
fn writer_close(w: &Writer) {
    let _ = w.input.close(None::<&gio::Cancellable>);
    w.writes.borrow_mut().clear();
}

fn on_written(w: Rc<Writer>, res: Result<isize, gl::Error>) {
    w.writing.set(false);
    let Ok(n) = res else {
        let c = w.client.get();
        if c.is_null() {
            writer_close(&w);
        } else {
            // SAFETY: a live client (its writer's client is cleared when freed)
            unsafe { fail(c) }; // (nothing when it failed already, the write cancelled)
        }
        return;
    };
    let head = w.writes.borrow_mut().pop_front();
    if let Some(head) = head {
        let size = head.len();
        if (n as usize) < size {
            // Partial write: the rest goes first
            w.writes.borrow_mut().push_front(gl::Bytes::from_bytes(&head, n as usize..size));
        }
    }
    if w.client.get().is_null() && w.writes.borrow().is_empty() {
        writer_close(&w);
    } else {
        write_next(&w);
    }
}

fn write_next(w: &Rc<Writer>) {
    let c = w.client.get();
    // SAFETY: NULL or a live client
    let failed = !c.is_null() && unsafe { (*c).state } == FAILED;
    if w.writing.get() || failed {
        return;
    }
    let Some(head) = w.writes.borrow().front().cloned() else { return };
    w.writing.set(true);
    let writer = w.clone();
    w.input.write_bytes_async(&head, gl::Priority::DEFAULT, Some(&w.cancellable), move |res| on_written(writer, res));
}

/// A framed message as bytes
fn framed_bytes(body: &[u8]) -> gl::Bytes {
    gl::Bytes::from_owned(lsp_frame_bytes(body))
}

/// Frame and write a complete message (up to a NUL, as C strings went)
unsafe fn send_now(c: *mut LspClient, body: Vec<u8>) {
    let mut body = glib::until_nul(&body).to_vec();
    if let Some((local, remote)) = &(*c).map {
        // the paths as the remote machine knows them
        body = lsp_map_paths(&body, Some(local), Some(remote));
    }
    let w = &(*c).writer;
    w.writes.borrow_mut().push_back(framed_bytes(&body));
    write_next(w);
}

/// Write now, or once initialized
unsafe fn send(c: *mut LspClient, body: Vec<u8>) {
    match (*c).state {
        FAILED => {}
        STARTING => (*c).queued.push_back(body),
        _ => send_now(c, body),
    }
}

// --- Reading ---

unsafe fn fail(c: *mut LspClient) {
    if (*c).state == FAILED {
        return;
    }
    // Failed first: the answers below must not fail it again
    (*c).state = FAILED;
    (*c).cancellable.cancel();
    (*c).writer.cancellable.cancel();
    // Pending answers will never come
    let pending = (*c).pending;
    (*c).pending = pending_table();
    for (_, value) in hash_table_pairs(pending) {
        let pd = value.cast::<Pending>();
        if let Some(func) = (*pd).func {
            func(c, null(), (*pd).data);
        }
    }
    glib::g_hash_table_destroy(pending);
    (*c).queued.clear();
    if let Some(on_state) = (*c).on_state {
        on_state(c, FAILED, (*c).state_data);
    }
}

unsafe extern "C" fn on_initialized(c: *mut LspClient, msg: *const LspMessage, _data: *mut c_void) {
    if msg.is_null() || (*msg).error().is_some() {
        fail(c);
        return;
    }
    (*c).caps = Some(lsp_parse_capabilities((*msg).result()));
    send_now(c, lsp_notification("initialized", Some(b"{}")));
    // Push an empty configuration so servers that wait for it (e.g. pyright)
    // finish workspace initialization and publish diagnostics
    send_now(c, lsp_notification("workspace/didChangeConfiguration", Some(b"{\"settings\":{}}")));
    (*c).state = READY;
    while let Some(body) = (*c).queued.pop_front() {
        send_now(c, body);
    }
    if let Some(on_state) = (*c).on_state {
        on_state(c, READY, (*c).state_data);
    }
}

unsafe fn handle(c: *mut LspClient, msg: *const LspMessage) {
    let m = &*msg;
    if let Some(method) = &m.method {
        if let Some(id_json) = &m.id_json {
            // A server request: answer it so the server does not wait
            let mut result = null_mut();
            if method == b"workspace/configuration" {
                let n = m.params().and_then(|p| p.get(b"items")).map_or(0, JsonValue::len);
                let mut arr = b"[".to_vec();
                for i in 0..n {
                    arr.extend_from_slice(if i > 0 { b",{}" } else { b"{}" });
                }
                arr.push(b']');
                result = strdup(&arr);
            } else if let Some(on_request) = (*c).on_request {
                result = on_request(c, msg, (*c).request_data);
            }
            send_now(c, lsp_reply(Some(id_json), cstr(result)));
            glib::g_free(result.cast());
        }
        if let Some(on_notify) = (*c).on_notify {
            on_notify(c, msg, (*c).notify_data);
        }
        return;
    }
    if m.id < 0 {
        return;
    }
    let (mut key, mut pd) = (null_mut(), null_mut());
    if g_hash_table_steal_extended((*c).pending, (&m.id as *const i64).cast(), &mut key, &mut pd) == 0 {
        return;
    }
    glib::g_free(key);
    let p = pd.cast::<Pending>();
    if let Some(func) = (*p).func {
        func(c, if m.error().is_none() { msg } else { null() }, (*p).data);
    }
    pending_free(pd);
}

/// A chunk read (or the end, or an error)
///
/// # Safety
/// `c` is a live client unless the read was cancelled.
unsafe fn on_read(c: *mut LspClient, res: Result<gl::Bytes, gl::Error>) {
    if res.as_ref().err().is_some_and(|e| e.matches(gio::IOErrorEnum::Cancelled)) {
        return; // the client is gone
    }
    let bytes = match res {
        Ok(b) if !b.is_empty() => b,
        _ => {
            fail(c);
            return;
        }
    };
    (*c).reader.feed(&bytes);
    drop(bytes);
    while (*c).state != FAILED {
        let Some((mut body, _)) = (*c).reader.next_message() else { break };
        if let Some((local, remote)) = &(*c).map {
            // the remote machine's paths as seen here
            body = lsp_map_paths(&body, Some(remote), Some(local));
        }
        if let Some(msg) = lsp_message_parse(&body) {
            handle(c, &msg);
        }
    }
    if (*c).state != FAILED {
        read_next(c);
    }
}

/// # Safety
/// `c` is a live client.
unsafe fn read_next(c: *mut LspClient) {
    // SAFETY: a cancelled read does not touch the client (freed then)
    (*c).output.read_bytes_async(READ_CHUNK, gl::Priority::DEFAULT, Some(&(*c).cancellable), move |res| unsafe {
        on_read(c, res)
    });
}

// --- Life cycle ---

unsafe fn add_pending(c: *mut LspClient, func: Option<LspResponseFunc>, data: *mut c_void, destroy: Option<GDestroyNotify>) -> i64 {
    let id = (*c).next_id;
    (*c).next_id += 1;
    let key = g_malloc(std::mem::size_of::<i64>()).cast::<i64>();
    key.write(id);
    let pd = Box::into_raw(Box::new(Pending { func, data, destroy }));
    glib::g_hash_table_insert((*c).pending, key.cast(), pd.cast());
    id
}

/// # Safety
/// As lsp_client_new_mapped() without a mapping.
pub unsafe extern "C" fn lsp_client_new(
    argv: *mut *mut c_char,
    root: *const c_char,
    on_state: Option<LspStateFunc>,
    data: *mut c_void,
    error: *mut *mut c_void,
) -> *mut LspClient {
    lsp_client_new_mapped(argv, root, null(), null(), on_state, data, error)
}

/// # Safety
/// `argv` is NULL or a NULL-terminated vector of C strings; `root`,
/// `map_local` and `map_remote` NULL or C strings; `error` NULL or a
/// GError location.
pub unsafe extern "C" fn lsp_client_new_mapped(
    argv: *mut *mut c_char,
    root: *const c_char,
    map_local: *const c_char,
    map_remote: *const c_char,
    on_state: Option<LspStateFunc>,
    data: *mut c_void,
    error: *mut *mut c_void,
) -> *mut LspClient {
    let set_error = |e: gl::Error| {
        if !error.is_null() {
            *error = IntoGlibPtr::<*mut gl::ffi::GError>::into_glib_ptr(e).cast();
        }
    };
    if argv.is_null() || (*argv).is_null() {
        set_error(gl::Error::new(gio::IOErrorEnum::InvalidArgument, "No server command"));
        return null_mut();
    }
    let mut args: Vec<std::path::PathBuf> = Vec::new();
    let mut a = argv;
    while !(*a).is_null() {
        args.push(glib::path_from_bytes(CStr::from_ptr(*a).to_bytes()));
        a = a.add(1);
    }
    let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::STDIN_PIPE | gio::SubprocessFlags::STDOUT_PIPE
                                                | gio::SubprocessFlags::STDERR_SILENCE);
    // A remote machine's folder is not here (the command goes there itself)
    if let (Some(root), true) = (cstr(root), map_local.is_null()) {
        launcher.set_cwd(glib::path_from_bytes(root));
    }
    let argv_os: Vec<&OsStr> = args.iter().map(|a| a.as_os_str()).collect();
    let proc_ = match launcher.spawn(&argv_os) {
        Ok(p) => p,
        Err(e) => {
            set_error(e);
            return null_mut();
        }
    };
    let (Some(input), Some(output)) = (proc_.stdin_pipe(), proc_.stdout_pipe()) else { return null_mut() };
    let mapped = !map_local.is_null() && !map_remote.is_null();
    let c = Box::into_raw(Box::new(LspClient {
        proc_,
        output,
        cancellable: gio::Cancellable::new(),
        reader: LspReader::new(),
        state: STARTING,
        caps: None,
        root: cstr(root).map(glib::cstring),
        program: glib::cstring(glib::basename(CStr::from_ptr(*argv).to_bytes())),
        on_state,
        state_data: data,
        on_notify: None,
        notify_data: null_mut(),
        on_request: None,
        request_data: null_mut(),
        next_id: 1,
        pending: pending_table(),
        queued: VecDeque::new(),
        writer: Rc::new(Writer {
            client: Cell::new(null_mut()),
            input,
            cancellable: gio::Cancellable::new(),
            writes: RefCell::new(VecDeque::new()),
            writing: Cell::new(false),
        }),
        documents: glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), Some(document_free)),
        map: mapped.then(|| (cstr(map_local).unwrap_or_default().to_vec(), cstr(map_remote).unwrap_or_default().to_vec())),
    }));
    (*c).writer.client.set(c);
    // No pid for a server on another machine: it is not one of its processes
    let pid = if mapped { 0 } else { std::process::id() as c_int };
    let params = lsp_params_initialize(pid, cstr(root).unwrap_or(b"/"));
    let id = add_pending(c, Some(on_initialized), null_mut(), None);
    send_now(c, lsp_request(id, "initialize", Some(&params)));
    read_next(c);
    c
}

/// # Safety
/// `client` is NULL or a live client, not used afterwards.
pub unsafe extern "C" fn lsp_client_free(client: *mut LspClient) {
    if client.is_null() {
        return;
    }
    let c = Box::from_raw(client);
    c.cancellable.cancel();
    let w = c.writer.clone();
    w.client.set(null_mut());
    if c.state == READY {
        let msgs = [lsp_request(c.next_id, "shutdown", None), lsp_notification("exit", None)];
        for m in msgs {
            if w.writing.get() {
                // The stream takes one write at a time: after the one under way
                w.writes.borrow_mut().push_back(framed_bytes(&m));
            } else {
                // Synchronous writes (small messages): done even at exit
                let _ = w.input.write_all(&lsp_frame_bytes(&m), None::<&gio::Cancellable>);
            }
        }
    } else {
        w.cancellable.cancel();
    }
    if !w.writing.get() {
        writer_close(&w); // else on_written() does
    }
    // Reap the process; kill it if it does not exit by itself
    let timeout: Rc<Cell<Option<gl::SourceId>>> = Rc::default();
    let proc_ = c.proc_.clone();
    let t = timeout.clone();
    timeout.set(Some(gl::timeout_add_local_once(Duration::from_millis(EXIT_DELAY_MS), move || {
        // This source ends here: the wait must not remove it
        t.take();
        proc_.force_exit();
    })));
    let proc_ = c.proc_.clone();
    c.proc_.wait_async(None::<&gio::Cancellable>, move |_| {
        let _owned = proc_; // the wait owns the process
        if let Some(id) = timeout.take() {
            id.remove();
        }
    });
    glib::g_hash_table_destroy(c.pending);
    glib::g_hash_table_destroy(c.documents);
}

/// # Safety
/// `client` is NULL or a live client.
pub unsafe extern "C" fn lsp_client_set_notify_func(client: *mut LspClient, func: Option<LspNotifyFunc>, data: *mut c_void) {
    if !client.is_null() {
        (*client).on_notify = func;
        (*client).notify_data = data;
    }
}

/// # Safety
/// `client` is NULL or a live client.
pub unsafe extern "C" fn lsp_client_set_request_func(client: *mut LspClient, func: Option<LspRequestFunc>, data: *mut c_void) {
    if !client.is_null() {
        (*client).on_request = func;
        (*client).request_data = data;
    }
}

/// # Safety
/// `client` is NULL or a live client.
pub unsafe extern "C" fn lsp_client_get_state(client: *mut LspClient) -> c_int {
    if client.is_null() {
        FAILED
    } else {
        (*client).state
    }
}

/// # Safety
/// `client` is NULL or a live client.
pub unsafe fn lsp_client_get_capabilities<'a>(client: *mut LspClient) -> Option<&'a LspCapabilities> {
    if !client.is_null() && (*client).state == READY {
        (*client).caps.as_ref()
    } else {
        None
    }
}

/// # Safety
/// `client` is NULL or a live client.
pub unsafe extern "C" fn lsp_client_get_root(client: *mut LspClient) -> *const c_char {
    if client.is_null() {
        null()
    } else {
        (*client).root.as_ref().map_or(null(), |r| r.as_ptr())
    }
}

/// # Safety
/// `client` is NULL or a live client.
pub unsafe extern "C" fn lsp_client_get_name(client: *mut LspClient) -> *const c_char {
    if client.is_null() {
        return null();
    }
    match (*client).caps.as_ref().and_then(|c| c.server_name.as_ref()) {
        Some(name) => name.as_ptr(),
        None => (*client).program.as_ptr(),
    }
}

/// # Safety
/// `client` is NULL or a live client; `method` a C string, `params` NULL
/// or a C string.
pub unsafe extern "C" fn lsp_client_request(
    client: *mut LspClient,
    method: *const c_char,
    params: *const c_char,
    func: Option<LspResponseFunc>,
    data: *mut c_void,
    destroy: Option<GDestroyNotify>,
) -> i64 {
    if client.is_null() || (*client).state == FAILED {
        if let Some(destroy) = destroy {
            destroy(data);
        }
        return 0;
    }
    let id = add_pending(client, func, data, destroy);
    send(client, lsp_request(id, &String::from_utf8_lossy(cstr(method).unwrap_or_default()), cstr(params)));
    id
}

/// # Safety
/// `client` is NULL or a live client.
pub unsafe extern "C" fn lsp_client_cancel(client: *mut LspClient, id: i64) {
    if client.is_null() || id <= 0 {
        return;
    }
    if g_hash_table_remove((*client).pending, (&id as *const i64).cast()) != 0 {
        let params = lsp_params_cancel(id);
        send(client, lsp_notification("$/cancelRequest", Some(&params)));
    }
}

/// # Safety
/// `client` is NULL or a live client; `method` a C string, `params` NULL
/// or a C string.
pub unsafe extern "C" fn lsp_client_notify(client: *mut LspClient, method: *const c_char, params: *const c_char) {
    if !client.is_null() {
        send(client, lsp_notification(&String::from_utf8_lossy(cstr(method).unwrap_or_default()), cstr(params)));
    }
}

/// # Safety
/// `client` is NULL or a live client; `path` and `text` NULL or C strings.
pub unsafe extern "C" fn lsp_client_sync_document(client: *mut LspClient, path: *const c_char, text: *const c_char) {
    if client.is_null() || (*client).state == FAILED || path.is_null() || text.is_null() {
        return;
    }
    let (path_b, text_b) = (cstr(path).unwrap_or_default(), cstr(text).unwrap_or_default());
    let digest = gl::Checksum::new(gl::ChecksumType::Sha1).and_then(|mut sum| {
        sum.update(text_b);
        sum.string()
    });
    let mut doc = glib::g_hash_table_lookup((*client).documents, path.cast()).cast::<Document>();
    let (params, method) = if doc.is_null() {
        doc = Box::into_raw(Box::new(Document { version: 1, digest: None }));
        glib::g_hash_table_insert((*client).documents, strdup(cstr(path).unwrap_or_default()).cast(), doc.cast());
        (lsp_params_did_open(path_b, lsp_language_id(path_b), (*doc).version, text_b), "textDocument/didOpen")
    } else if (*doc).digest != digest {
        (*doc).version += 1;
        (lsp_params_did_change(path_b, (*doc).version, text_b), "textDocument/didChange")
    } else {
        return;
    };
    (*doc).digest = digest;
    send(client, lsp_notification(method, Some(&params)));
}

/// # Safety
/// `client` is NULL or a live client; `path` NULL or a C string.
pub unsafe extern "C" fn lsp_client_close_document(client: *mut LspClient, path: *const c_char) {
    if client.is_null() || path.is_null() || g_hash_table_remove((*client).documents, path.cast()) == 0 {
        return;
    }
    let params = lsp_params_did_close(cstr(path).unwrap_or_default());
    send(client, lsp_notification("textDocument/didClose", Some(&params)));
}

/// # Safety
/// `client` is NULL or a live client.
pub unsafe extern "C" fn lsp_client_get_documents(client: *mut LspClient) -> *mut c_void {
    if client.is_null() {
        null_mut()
    } else {
        g_hash_table_get_keys((*client).documents)
    }
}
