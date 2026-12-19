//! One language server process (code/lsp_client.rs): GSubprocess pipes
//! read and written asynchronously with GIO on the thread-default main
//! context, messages of lsp_protocol.

use crate::formats::json_view::JsonValue;
use crate::code::lsp_protocol::{
    lsp_capabilities_free, lsp_frame_bytes, lsp_language_id, lsp_map_paths, lsp_message_parse, lsp_notification,
    lsp_params_cancel, lsp_params_did_change, lsp_params_did_close, lsp_params_did_open, lsp_params_initialize,
    lsp_parse_capabilities, lsp_reply, lsp_request, LspCapabilities, LspMessage, LspReader,
};
use crate::glib::{self, cstr, hash_table_pairs, strdup, Gboolean, GDestroyNotify, GHashTable};
use std::collections::VecDeque;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::{null, null_mut};

const READ_CHUNK: usize = 65536;
const EXIT_DELAY_MS: u32 = 2000;

// G_SUBPROCESS_FLAGS_STDIN_PIPE | STDOUT_PIPE | STDERR_SILENCE
const SUBPROCESS_FLAGS: c_int = 1 | (1 << 2) | (1 << 5);
/// G_IO_ERROR_CANCELLED
use gtk4::gio::ffi::G_IO_ERROR_CANCELLED as IO_ERROR_CANCELLED;
/// G_IO_ERROR_INVALID_ARGUMENT
use gtk4::gio::ffi::G_IO_ERROR_INVALID_ARGUMENT as IO_ERROR_INVALID_ARGUMENT;
/// G_CHECKSUM_SHA1
use gtk4::glib::ffi::G_CHECKSUM_SHA1 as CHECKSUM_SHA1;

// LspClientState
const STARTING: c_int = 0;
const READY: c_int = 1;
const FAILED: c_int = 2;

type AsyncReady = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);
/// LspResponseFunc
pub type LspResponseFunc = unsafe extern "C" fn(*mut LspClient, *const LspMessage, *mut c_void);
/// LspStateFunc
pub type LspStateFunc = unsafe extern "C" fn(*mut LspClient, c_int, *mut c_void);
/// LspNotifyFunc
pub type LspNotifyFunc = unsafe extern "C" fn(*mut LspClient, *const LspMessage, *mut c_void);
/// LspRequestFunc
pub type LspRequestFunc = unsafe extern "C" fn(*mut LspClient, *const LspMessage, *mut c_void) -> *mut c_char;

extern "C" {
    fn g_subprocess_launcher_new(flags: c_int) -> *mut c_void;
    fn g_subprocess_launcher_set_cwd(launcher: *mut c_void, cwd: *const c_char);
    fn g_subprocess_launcher_spawnv(launcher: *mut c_void, argv: *const *const c_char, error: *mut *mut c_void) -> *mut c_void;
    fn g_subprocess_get_stdin_pipe(proc_: *mut c_void) -> *mut c_void;
    fn g_subprocess_get_stdout_pipe(proc_: *mut c_void) -> *mut c_void;
    fn g_subprocess_force_exit(proc_: *mut c_void);
    fn g_subprocess_wait_async(proc_: *mut c_void, cancellable: *mut c_void, callback: AsyncReady, data: *mut c_void);
    fn g_subprocess_wait_finish(proc_: *mut c_void, res: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_cancellable_new() -> *mut c_void;
    fn g_cancellable_cancel(cancellable: *mut c_void);
    fn g_output_stream_write_bytes_async(stream: *mut c_void, bytes: *mut c_void, priority: c_int, cancellable: *mut c_void, callback: AsyncReady, data: *mut c_void);
    fn g_output_stream_write_bytes_finish(stream: *mut c_void, res: *mut c_void, error: *mut *mut c_void) -> isize;
    fn g_output_stream_write_all(stream: *mut c_void, buffer: *const c_void, count: usize, written: *mut usize, cancellable: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_output_stream_close(stream: *mut c_void, cancellable: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_input_stream_read_bytes_async(stream: *mut c_void, count: usize, priority: c_int, cancellable: *mut c_void, callback: AsyncReady, data: *mut c_void);
    fn g_input_stream_read_bytes_finish(stream: *mut c_void, res: *mut c_void, error: *mut *mut c_void) -> *mut c_void;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_get_size(bytes: *mut c_void) -> usize;
    fn g_bytes_new_from_bytes(bytes: *mut c_void, offset: usize, length: usize) -> *mut c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_object_ref(object: *mut c_void) -> *mut c_void;
    fn g_object_unref(object: *mut c_void);
    fn g_object_get_data(object: *mut c_void, key: *const c_char) -> *mut c_void;
    fn g_object_set_data(object: *mut c_void, key: *const c_char, data: *mut c_void);
    fn g_timeout_add(interval: u32, function: unsafe extern "C" fn(*mut c_void) -> Gboolean, data: *mut c_void) -> u32;
    fn g_source_remove(tag: u32) -> Gboolean;
    fn g_int64_hash(v: *const c_void) -> u32;
    fn g_int64_equal(a: *const c_void, b: *const c_void) -> Gboolean;
    fn g_hash_table_steal_extended(table: *mut GHashTable, key: *const c_void, orig_key: *mut *mut c_void, value: *mut *mut c_void) -> Gboolean;
    fn g_hash_table_remove(table: *mut GHashTable, key: *const c_void) -> Gboolean;
    fn g_hash_table_get_keys(table: *mut GHashTable) -> *mut c_void;
    fn g_malloc(n: usize) -> *mut c_void;
    fn g_io_error_quark() -> u32;
    fn g_error_matches(error: *const c_void, domain: u32, code: c_int) -> Gboolean;
    fn g_clear_error(error: *mut *mut c_void);
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_path_get_basename(file_name: *const c_char) -> *mut c_char;
    fn g_compute_checksum_for_string(checksum_type: c_int, s: *const c_char, length: isize) -> *mut c_char;
}

struct Pending {
    func: Option<LspResponseFunc>,
    data: *mut c_void,
    destroy: Option<GDestroyNotify>,
}

struct Document {
    version: c_int,
    digest: Option<Vec<u8>>, // SHA-1 of the last text sent
}

/// What goes to the server's stdin. Apart from the client, which may be freed
/// while a write is under way: the writer then ends what it has to write
/// (shutdown and exit last) by itself
struct Writer {
    client: *mut LspClient, // NULL once the client is freed
    input: *mut c_void,     // server stdin (a reference)
    cancellable: *mut c_void,
    writes: VecDeque<*mut c_void>, // framed messages to write (GBytes)
    writing: bool,
}

/// LspClient (opaque to C)
pub struct LspClient {
    proc_: *mut c_void,
    output: *mut c_void, // server stdout
    cancellable: *mut c_void,
    reader: LspReader,
    state: c_int,
    caps: *mut LspCapabilities,
    root: *mut c_char,
    program: *mut c_char,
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
    writer: *mut Writer,
    /// path -> Box<Document>: a GHashTable for lsp_client_get_documents()
    documents: *mut GHashTable,
    map_local: *mut c_char,  // a server on a remote machine: the folder seen here
    map_remote: *mut c_char, // and the same folder there, written in the messages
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

/// Whether a finished operation was cancelled (the client is then freed)
unsafe fn cancelled(err: &mut *mut c_void) -> bool {
    let yes = !err.is_null() && g_error_matches(*err, g_io_error_quark(), IO_ERROR_CANCELLED) != 0;
    if yes {
        g_clear_error(err);
    }
    yes
}

// --- Writing ---

/// Close the server's stdin and free the writer (no write under way)
unsafe fn writer_free(w: *mut Writer) {
    let w = Box::from_raw(w);
    g_output_stream_close(w.input, null_mut(), null_mut());
    g_object_unref(w.input);
    g_object_unref(w.cancellable);
    for bytes in w.writes {
        g_bytes_unref(bytes);
    }
}

unsafe extern "C" fn on_written(source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let mut err = null_mut();
    let n = g_output_stream_write_bytes_finish(source, res, &mut err);
    let w = data.cast::<Writer>();
    (*w).writing = false;
    if n < 0 {
        g_clear_error(&mut err);
        if (*w).client.is_null() {
            writer_free(w);
        } else {
            fail((*w).client); // (nothing when it failed already, the write cancelled)
        }
        return;
    }
    if let Some(head) = (*w).writes.pop_front() {
        let size = g_bytes_get_size(head);
        if (n as usize) < size {
            // Partial write: the rest goes first
            (*w).writes.push_front(g_bytes_new_from_bytes(head, n as usize, size - n as usize));
        }
        g_bytes_unref(head);
    }
    if (*w).client.is_null() && (*w).writes.is_empty() {
        writer_free(w);
    } else {
        write_next(w);
    }
}

unsafe fn write_next(w: *mut Writer) {
    let failed = !(*w).client.is_null() && (*(*w).client).state == FAILED;
    if (*w).writing || failed {
        return;
    }
    let Some(&head) = (*w).writes.front() else { return };
    (*w).writing = true;
    g_output_stream_write_bytes_async((*w).input, head, 0, (*w).cancellable, on_written, w.cast());
}

/// A framed message as GBytes
unsafe fn framed_bytes(body: &[u8]) -> *mut c_void {
    let framed = lsp_frame_bytes(body);
    let len = framed.len();
    glib::g_bytes_new_take(strdup_len(&framed).cast(), len)
}

/// bytes copied into g_malloc'd memory
unsafe fn strdup_len(bytes: &[u8]) -> *mut c_void {
    let p = g_malloc(bytes.len().max(1));
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.cast::<u8>(), bytes.len());
    p
}

/// Frame and write a complete message (up to a NUL, as C strings went)
unsafe fn send_now(c: *mut LspClient, body: Vec<u8>) {
    let mut body = glib::until_nul(&body).to_vec();
    if !(*c).map_local.is_null() {
        // the paths as the remote machine knows them
        body = lsp_map_paths(&body, cstr((*c).map_local), cstr((*c).map_remote));
    }
    (*(*c).writer).writes.push_back(framed_bytes(&body));
    write_next((*c).writer);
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
    g_cancellable_cancel((*c).cancellable);
    g_cancellable_cancel((*(*c).writer).cancellable);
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
    (*c).caps = lsp_parse_capabilities((*msg).result().map_or(null(), |r| r as *const JsonValue));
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

unsafe extern "C" fn on_read(source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let mut err = null_mut();
    let bytes = g_input_stream_read_bytes_finish(source, res, &mut err);
    if cancelled(&mut err) {
        if !bytes.is_null() {
            g_bytes_unref(bytes);
        }
        return; // the client is gone
    }
    let c = data.cast::<LspClient>();
    if bytes.is_null() || g_bytes_get_size(bytes) == 0 {
        g_clear_error(&mut err);
        if !bytes.is_null() {
            g_bytes_unref(bytes);
        }
        fail(c);
        return;
    }
    let mut len = 0usize;
    let chunk = g_bytes_get_data(bytes, &mut len);
    if len > 0 {
        (*c).reader.feed(std::slice::from_raw_parts(chunk.cast::<u8>(), len));
    }
    g_bytes_unref(bytes);
    while (*c).state != FAILED {
        let Some((mut body, _)) = (*c).reader.next_message() else { break };
        if !(*c).map_local.is_null() {
            // the remote machine's paths as seen here
            body = lsp_map_paths(&body, cstr((*c).map_remote), cstr((*c).map_local));
        }
        if let Some(msg) = lsp_message_parse(&body) {
            handle(c, &msg);
        }
    }
    if (*c).state != FAILED {
        read_next(c);
    }
}

unsafe fn read_next(c: *mut LspClient) {
    g_input_stream_read_bytes_async((*c).output, READ_CHUNK, 0, (*c).cancellable, on_read, c.cast());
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
    if argv.is_null() || (*argv).is_null() {
        g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_ARGUMENT, c"No server command".as_ptr());
        return null_mut();
    }
    let launcher = g_subprocess_launcher_new(SUBPROCESS_FLAGS);
    // A remote machine's folder is not here (the command goes there itself)
    if !root.is_null() && map_local.is_null() {
        g_subprocess_launcher_set_cwd(launcher, root);
    }
    let proc_ = g_subprocess_launcher_spawnv(launcher, argv as *const *const c_char, error);
    g_object_unref(launcher);
    if proc_.is_null() {
        return null_mut();
    }
    let mapped = !map_local.is_null() && !map_remote.is_null();
    let c = Box::into_raw(Box::new(LspClient {
        proc_,
        output: g_subprocess_get_stdout_pipe(proc_),
        cancellable: g_cancellable_new(),
        reader: LspReader::new(),
        state: STARTING,
        caps: null_mut(),
        root: cstr(root).map_or(null_mut(), strdup),
        program: g_path_get_basename(*argv),
        on_state,
        state_data: data,
        on_notify: None,
        notify_data: null_mut(),
        on_request: None,
        request_data: null_mut(),
        next_id: 1,
        pending: pending_table(),
        queued: VecDeque::new(),
        writer: Box::into_raw(Box::new(Writer {
            client: null_mut(),
            input: g_object_ref(g_subprocess_get_stdin_pipe(proc_)),
            cancellable: g_cancellable_new(),
            writes: VecDeque::new(),
            writing: false,
        })),
        documents: glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), Some(document_free)),
        map_local: if mapped { strdup(cstr(map_local).unwrap_or_default()) } else { null_mut() },
        map_remote: if mapped { strdup(cstr(map_remote).unwrap_or_default()) } else { null_mut() },
    }));
    (*(*c).writer).client = c;
    // No pid for a server on another machine: it is not one of its processes
    let pid = if mapped { 0 } else { std::process::id() as c_int };
    let params = lsp_params_initialize(pid, cstr(root).unwrap_or(b"/"));
    let id = add_pending(c, Some(on_initialized), null_mut(), None);
    send_now(c, lsp_request(id, "initialize", Some(&params)));
    read_next(c);
    c
}

unsafe extern "C" fn force_exit(data: *mut c_void) -> Gboolean {
    // This source ends here: on_exited must not remove it (the C did, a
    // critical warning each time a server had to be killed)
    g_object_set_data(data, c"lsp-exit-timeout".as_ptr(), null_mut());
    g_subprocess_force_exit(data);
    0 // G_SOURCE_REMOVE
}

unsafe extern "C" fn on_exited(source: *mut c_void, res: *mut c_void, _data: *mut c_void) {
    g_subprocess_wait_finish(source, res, null_mut());
    let timeout = g_object_get_data(source, c"lsp-exit-timeout".as_ptr()) as usize as u32;
    if timeout != 0 {
        g_source_remove(timeout);
    }
    g_object_unref(source);
}

/// # Safety
/// `client` is NULL or a live client, not used afterwards.
pub unsafe extern "C" fn lsp_client_free(client: *mut LspClient) {
    if client.is_null() {
        return;
    }
    let c = Box::from_raw(client);
    g_cancellable_cancel(c.cancellable);
    let w = c.writer;
    (*w).client = null_mut();
    if c.state == READY {
        let msgs = [lsp_request(c.next_id, "shutdown", None), lsp_notification("exit", None)];
        for m in msgs {
            if (*w).writing {
                // The stream takes one write at a time: after the one under way
                (*w).writes.push_back(framed_bytes(&m));
            } else {
                // Synchronous writes (small messages): done even at exit
                let framed = lsp_frame_bytes(&m);
                g_output_stream_write_all((*w).input, framed.as_ptr().cast(), framed.len(), null_mut(), null_mut(), null_mut());
            }
        }
    } else {
        g_cancellable_cancel((*w).cancellable);
    }
    if !(*w).writing {
        writer_free(w); // else on_written() does
    }
    // Reap the process; kill it if it does not exit by itself
    let timeout = g_timeout_add(EXIT_DELAY_MS, force_exit, c.proc_);
    g_object_set_data(c.proc_, c"lsp-exit-timeout".as_ptr(), timeout as usize as *mut c_void);
    g_subprocess_wait_async(c.proc_, null_mut(), on_exited, null_mut()); // the wait owns proc_
    glib::g_hash_table_destroy(c.pending);
    glib::g_hash_table_destroy(c.documents);
    lsp_capabilities_free(c.caps);
    g_object_unref(c.cancellable);
    for p in [c.root, c.program, c.map_local, c.map_remote] {
        glib::g_free(p.cast());
    }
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
pub unsafe extern "C" fn lsp_client_get_capabilities(client: *mut LspClient) -> *const LspCapabilities {
    if !client.is_null() && (*client).state == READY {
        (*client).caps
    } else {
        null()
    }
}

/// # Safety
/// `client` is NULL or a live client.
pub unsafe extern "C" fn lsp_client_get_root(client: *mut LspClient) -> *const c_char {
    if client.is_null() {
        null()
    } else {
        (*client).root
    }
}

/// # Safety
/// `client` is NULL or a live client.
pub unsafe extern "C" fn lsp_client_get_name(client: *mut LspClient) -> *const c_char {
    if client.is_null() {
        return null();
    }
    let caps = (*client).caps;
    if !caps.is_null() && !(*caps).server_name.is_null() {
        return (*caps).server_name;
    }
    (*client).program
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
    let digest = glib::take(g_compute_checksum_for_string(CHECKSUM_SHA1, text, -1));
    let (path_b, text_b) = (cstr(path).unwrap_or_default(), cstr(text).unwrap_or_default());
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
