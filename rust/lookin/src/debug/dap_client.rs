//! One debug adapter process (src/debug/dap_client.h): GSubprocess pipes
//! read and written asynchronously with GIO on the thread-default main
//! context, framed as the LSP does (lsp_protocol), messages of dap_protocol.

use crate::code::lsp_protocol::{lsp_frame, lsp_reader_feed, lsp_reader_free, lsp_reader_new, lsp_reader_next, LspReader};
use crate::debug::dap_protocol::{dap_message_free, dap_message_parse, dap_request, dap_response_error, DapMessage};
use crate::glib::{self, g_hash_table_destroy, g_hash_table_insert, g_hash_table_new_full, hash_table_pairs, Gboolean, GDestroyNotify, GHashTable};
use std::collections::VecDeque;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::{null, null_mut};

const READ_CHUNK: usize = 65536;
const EXIT_DELAY_MS: u32 = 2000;

// G_SUBPROCESS_FLAGS_STDIN_PIPE | STDOUT_PIPE | STDERR_PIPE
const SUBPROCESS_PIPES: c_int = 1 | (1 << 2) | (1 << 4);
/// G_IO_ERROR_CANCELLED
use gtk4::gio::ffi::G_IO_ERROR_CANCELLED as IO_ERROR_CANCELLED;
/// G_IO_ERROR_INVALID_ARGUMENT
use gtk4::gio::ffi::G_IO_ERROR_INVALID_ARGUMENT as IO_ERROR_INVALID_ARGUMENT;
// DapMessageType
const MSG_RESPONSE: c_int = 0;
const MSG_EVENT: c_int = 1;
const MSG_REQUEST: c_int = 2;

type AsyncReady = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);
/// DapResponseFunc
pub type DapResponseFunc = unsafe extern "C" fn(*mut DapClient, *const DapMessage, *mut c_void);
/// DapEventFunc
pub type DapEventFunc = unsafe extern "C" fn(*mut DapClient, *const DapMessage, *mut c_void);
/// DapErrorTextFunc
pub type DapErrorTextFunc = unsafe extern "C" fn(*mut DapClient, *const c_char, *mut c_void);
/// DapGoneFunc
pub type DapGoneFunc = unsafe extern "C" fn(*mut DapClient, *mut c_void);

extern "C" {
    fn g_subprocess_launcher_new(flags: c_int) -> *mut c_void;
    fn g_subprocess_launcher_set_cwd(launcher: *mut c_void, cwd: *const c_char);
    fn g_subprocess_launcher_spawnv(launcher: *mut c_void, argv: *const *const c_char, error: *mut *mut c_void) -> *mut c_void;
    fn g_subprocess_get_stdin_pipe(proc_: *mut c_void) -> *mut c_void;
    fn g_subprocess_get_stdout_pipe(proc_: *mut c_void) -> *mut c_void;
    fn g_subprocess_get_stderr_pipe(proc_: *mut c_void) -> *mut c_void;
    fn g_subprocess_force_exit(proc_: *mut c_void);
    fn g_subprocess_wait_async(proc_: *mut c_void, cancellable: *mut c_void, callback: AsyncReady, data: *mut c_void);
    fn g_subprocess_wait_finish(proc_: *mut c_void, res: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_cancellable_new() -> *mut c_void;
    fn g_cancellable_cancel(cancellable: *mut c_void);
    fn g_output_stream_write_bytes_async(stream: *mut c_void, bytes: *mut c_void, priority: c_int, cancellable: *mut c_void, callback: AsyncReady, data: *mut c_void);
    fn g_output_stream_write_bytes_finish(stream: *mut c_void, res: *mut c_void, error: *mut *mut c_void) -> isize;
    fn g_output_stream_close(stream: *mut c_void, cancellable: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_input_stream_read_bytes_async(stream: *mut c_void, count: usize, priority: c_int, cancellable: *mut c_void, callback: AsyncReady, data: *mut c_void);
    fn g_input_stream_read_bytes_finish(stream: *mut c_void, res: *mut c_void, error: *mut *mut c_void) -> *mut c_void;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_get_size(bytes: *mut c_void) -> usize;
    fn g_bytes_new_from_bytes(bytes: *mut c_void, offset: usize, length: usize) -> *mut c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_object_unref(object: *mut c_void);
    fn g_object_get_data(object: *mut c_void, key: *const c_char) -> *mut c_void;
    fn g_object_set_data(object: *mut c_void, key: *const c_char, data: *mut c_void);
    fn g_timeout_add(interval: u32, function: unsafe extern "C" fn(*mut c_void) -> Gboolean, data: *mut c_void) -> u32;
    fn g_source_remove(tag: u32) -> Gboolean;
    fn g_int64_hash(v: *const c_void) -> u32;
    fn g_int64_equal(a: *const c_void, b: *const c_void) -> Gboolean;
    fn g_hash_table_steal_extended(table: *mut GHashTable, key: *const c_void, orig_key: *mut *mut c_void, value: *mut *mut c_void) -> Gboolean;
    fn g_malloc(n: usize) -> *mut c_void;
    fn g_io_error_quark() -> u32;
    fn g_error_matches(error: *const c_void, domain: u32, code: c_int) -> Gboolean;
    fn g_clear_error(error: *mut *mut c_void);
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
}

struct Pending {
    func: Option<DapResponseFunc>,
    data: *mut c_void,
    destroy: Option<GDestroyNotify>,
}

/// DapClient (opaque to C)
pub struct DapClient {
    proc_: *mut c_void,
    input: *mut c_void,  // adapter stdin
    output: *mut c_void, // adapter stdout
    err: *mut c_void,    // adapter stderr
    cancellable: *mut c_void,
    reader: *mut LspReader, // the framing is the LSP's
    gone: bool,
    next_seq: i64,
    /// seq (g_malloc'd i64) -> Box<Pending>: a GHashTable, so that the
    /// answers dropped when the adapter goes come in the same order as before
    pending: *mut GHashTable,
    writes: VecDeque<*mut c_void>, // framed messages to write (GBytes)
    writing: bool,
    on_event: Option<DapEventFunc>,
    on_error_text: Option<DapErrorTextFunc>,
    on_gone: Option<DapGoneFunc>,
    data: *mut c_void,
}

unsafe extern "C" fn pending_free(p: *mut c_void) {
    let pd = Box::from_raw(p.cast::<Pending>());
    if let Some(destroy) = pd.destroy {
        destroy(pd.data);
    }
}

unsafe fn pending_table() -> *mut GHashTable {
    g_hash_table_new_full(g_int64_hash, g_int64_equal, Some(glib::g_free), Some(pending_free))
}

/// Whether a finished operation was cancelled (the client is then freed):
/// clears the error
unsafe fn cancelled(err: &mut *mut c_void) -> bool {
    let yes = !err.is_null() && g_error_matches(*err, g_io_error_quark(), IO_ERROR_CANCELLED) != 0;
    if yes {
        g_clear_error(err);
    }
    yes
}

unsafe fn go(c: *mut DapClient) {
    if (*c).gone {
        return;
    }
    (*c).gone = true;
    g_cancellable_cancel((*c).cancellable);
    let pending = (*c).pending;
    (*c).pending = pending_table();
    for (_, value) in hash_table_pairs(pending) {
        let pd = value.cast::<Pending>();
        if let Some(func) = (*pd).func {
            func(c, null(), (*pd).data);
        }
    }
    g_hash_table_destroy(pending);
    if let Some(on_gone) = (*c).on_gone {
        on_gone(c, (*c).data);
    }
}

unsafe extern "C" fn on_written(source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let mut err = null_mut();
    let n = g_output_stream_write_bytes_finish(source, res, &mut err);
    if cancelled(&mut err) {
        return; // the client is gone
    }
    let c = data.cast::<DapClient>();
    (*c).writing = false;
    if n < 0 {
        g_clear_error(&mut err);
        go(c);
        return;
    }
    if let Some(head) = (*c).writes.pop_front() {
        let size = g_bytes_get_size(head);
        if (n as usize) < size {
            (*c).writes.push_front(g_bytes_new_from_bytes(head, n as usize, size - n as usize));
        }
        g_bytes_unref(head);
    }
    write_next(c);
}

unsafe fn write_next(c: *mut DapClient) {
    if (*c).writing || (*c).gone {
        return;
    }
    let Some(&head) = (*c).writes.front() else { return };
    (*c).writing = true;
    g_output_stream_write_bytes_async((*c).input, head, 0, (*c).cancellable, on_written, c.cast());
}

/// Frame and write a message (taken)
unsafe fn send(c: *mut DapClient, body: *mut c_char) {
    if (*c).gone {
        glib::g_free(body.cast());
        return;
    }
    let mut len = 0usize;
    let framed = lsp_frame(body, &mut len);
    glib::g_free(body.cast());
    (*c).writes.push_back(glib::g_bytes_new_take(framed.cast(), len));
    write_next(c);
}

unsafe fn handle(c: *mut DapClient, msg: *mut DapMessage) {
    let m = &*msg;
    match m.kind {
        MSG_RESPONSE => {
            let (mut key, mut pd) = (null_mut(), null_mut());
            if g_hash_table_steal_extended((*c).pending, (&m.request_seq as *const i64).cast(), &mut key, &mut pd) == 0 {
                return;
            }
            glib::g_free(key);
            let p = pd.cast::<Pending>();
            if let Some(func) = (*p).func {
                func(c, msg, (*p).data);
            }
            pending_free(pd);
        }
        MSG_EVENT => {
            if let Some(on_event) = (*c).on_event {
                on_event(c, msg, (*c).data);
            }
        }
        MSG_REQUEST => {
            // runInTerminal, startDebugging: not done here
            let seq = (*c).next_seq;
            (*c).next_seq += 1;
            send(c, dap_response_error(seq, m.seq, m.command, c"not supported by LookinFiles".as_ptr()));
        }
        _ => {}
    }
}

unsafe extern "C" fn on_read(source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let mut err = null_mut();
    let bytes = g_input_stream_read_bytes_finish(source, res, &mut err);
    if cancelled(&mut err) {
        if !bytes.is_null() {
            g_bytes_unref(bytes);
        }
        return;
    }
    let c = data.cast::<DapClient>();
    if bytes.is_null() || g_bytes_get_size(bytes) == 0 {
        g_clear_error(&mut err);
        if !bytes.is_null() {
            g_bytes_unref(bytes);
        }
        go(c);
        return;
    }
    let mut len = 0usize;
    let chunk = g_bytes_get_data(bytes, &mut len);
    lsp_reader_feed((*c).reader, chunk.cast(), len);
    g_bytes_unref(bytes);
    while !(*c).gone {
        let mut body_len = 0usize;
        let body = lsp_reader_next((*c).reader, &mut body_len);
        if body.is_null() {
            break;
        }
        let msg = dap_message_parse(body, body_len);
        if !msg.is_null() {
            handle(c, msg);
            dap_message_free(msg);
        }
    }
    if !(*c).gone {
        read_next(c);
    }
}

unsafe fn read_next(c: *mut DapClient) {
    g_input_stream_read_bytes_async((*c).output, READ_CHUNK, 0, (*c).cancellable, on_read, c.cast());
}

unsafe extern "C" fn on_err_read(source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let mut err = null_mut();
    let bytes = g_input_stream_read_bytes_finish(source, res, &mut err);
    if cancelled(&mut err) {
        if !bytes.is_null() {
            g_bytes_unref(bytes);
        }
        return;
    }
    g_clear_error(&mut err);
    let c = data.cast::<DapClient>();
    if bytes.is_null() || g_bytes_get_size(bytes) == 0 {
        if !bytes.is_null() {
            g_bytes_unref(bytes);
        }
        return; // stdout's end says when the adapter is gone
    }
    let mut len = 0usize;
    let chunk = g_bytes_get_data(bytes, &mut len);
    let text = glib::g_utf8_make_valid(chunk.cast(), len as isize);
    g_bytes_unref(bytes);
    if let Some(on_error_text) = (*c).on_error_text {
        on_error_text(c, text, (*c).data);
    }
    glib::g_free(text.cast());
    read_err_next(c);
}

unsafe fn read_err_next(c: *mut DapClient) {
    g_input_stream_read_bytes_async((*c).err, READ_CHUNK, 0, (*c).cancellable, on_err_read, c.cast());
}

/// # Safety
/// `argv` is NULL or a NULL-terminated vector of C strings, `cwd` NULL or a
/// C string, `error` NULL or a GError location.
pub unsafe extern "C" fn dap_client_new(
    argv: *mut *mut c_char,
    cwd: *const c_char,
    on_event: Option<DapEventFunc>,
    on_error_text: Option<DapErrorTextFunc>,
    on_gone: Option<DapGoneFunc>,
    data: *mut c_void,
    error: *mut *mut c_void,
) -> *mut DapClient {
    if argv.is_null() || (*argv).is_null() {
        g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_ARGUMENT, c"No debug adapter command".as_ptr());
        return null_mut();
    }
    let launcher = g_subprocess_launcher_new(SUBPROCESS_PIPES);
    if !cwd.is_null() {
        g_subprocess_launcher_set_cwd(launcher, cwd);
    }
    let proc_ = g_subprocess_launcher_spawnv(launcher, argv as *const *const c_char, error);
    g_object_unref(launcher);
    if proc_.is_null() {
        return null_mut();
    }
    let c = Box::into_raw(Box::new(DapClient {
        proc_,
        input: g_subprocess_get_stdin_pipe(proc_),
        output: g_subprocess_get_stdout_pipe(proc_),
        err: g_subprocess_get_stderr_pipe(proc_),
        cancellable: g_cancellable_new(),
        reader: lsp_reader_new(),
        gone: false,
        next_seq: 1,
        pending: pending_table(),
        writes: VecDeque::new(),
        writing: false,
        on_event,
        on_error_text,
        on_gone,
        data,
    }));
    read_next(c);
    read_err_next(c);
    c
}

/// # Safety
/// `client` is NULL or a live client, `command` a C string, `arguments`
/// NULL or a C string.
pub unsafe extern "C" fn dap_client_request(
    client: *mut DapClient,
    command: *const c_char,
    arguments: *const c_char,
    func: Option<DapResponseFunc>,
    data: *mut c_void,
    destroy: Option<GDestroyNotify>,
) -> i64 {
    if client.is_null() || (*client).gone {
        if let Some(destroy) = destroy {
            destroy(data);
        }
        return 0;
    }
    let seq = (*client).next_seq;
    (*client).next_seq += 1;
    let key = g_malloc(std::mem::size_of::<i64>()).cast::<i64>();
    key.write(seq);
    let pd = Box::into_raw(Box::new(Pending { func, data, destroy }));
    g_hash_table_insert((*client).pending, key.cast(), pd.cast());
    send(client, dap_request(seq, command, arguments));
    seq
}

/// # Safety
/// `client` is NULL or a live client.
pub unsafe extern "C" fn dap_client_alive(client: *mut DapClient) -> Gboolean {
    (!client.is_null() && !(*client).gone) as Gboolean
}

unsafe extern "C" fn force_exit(data: *mut c_void) -> Gboolean {
    g_object_set_data(data, c"dap-exit-timeout".as_ptr(), null_mut()); // fired: nothing to remove
    g_subprocess_force_exit(data);
    0 // G_SOURCE_REMOVE
}

unsafe extern "C" fn on_exited(source: *mut c_void, res: *mut c_void, _data: *mut c_void) {
    g_subprocess_wait_finish(source, res, null_mut());
    let timeout = g_object_get_data(source, c"dap-exit-timeout".as_ptr()) as usize as u32;
    if timeout != 0 {
        g_source_remove(timeout);
    }
    g_object_unref(source);
}

/// # Safety
/// `client` is NULL or a live client, not used afterwards.
pub unsafe extern "C" fn dap_client_free(client: *mut DapClient) {
    if client.is_null() {
        return;
    }
    let c = Box::from_raw(client);
    g_cancellable_cancel(c.cancellable);
    g_output_stream_close(c.input, null_mut(), null_mut());
    let timeout = g_timeout_add(EXIT_DELAY_MS, force_exit, c.proc_);
    g_object_set_data(c.proc_, c"dap-exit-timeout".as_ptr(), timeout as usize as *mut c_void);
    g_subprocess_wait_async(c.proc_, null_mut(), on_exited, null_mut()); // the wait owns proc_
    g_hash_table_destroy(c.pending);
    for bytes in c.writes {
        g_bytes_unref(bytes);
    }
    lsp_reader_free(c.reader);
    g_object_unref(c.cancellable);
}
