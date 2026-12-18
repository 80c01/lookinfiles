//! An SFTP v3 client over a pair of streams (core/sftp_client.rs), the
//! packets encoded by sftp_proto (C). This file: the connection (hello,
//! reading the replies, the queue of packets to write), the requests and
//! their replies matched by id, the single requests and rename;
//! sftp_client_files.rs: listing a folder, reading and writing a file.

use super::ssh_session::{ssh_session_argv, ssh_session_control_path, ssh_session_launcher, SshTarget};
use crate::gettext::tr;
use crate::glib::{self, GPtrArray, Gboolean};
use std::collections::{HashSet, VecDeque};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

#[cfg(have_libssh)]
use super::ssh_channel::{ssh_channel_force_close, ssh_channel_get_stderr};
#[cfg(have_libssh)]
use super::ssh_link::{ssh_link_enabled, ssh_link_lookup, ssh_link_open_channel, ssh_link_unref};

pub(crate) const CHUNK: u32 = 32768; // bytes per READ / WRITE: what every server takes
pub(crate) const WINDOW: u32 = 16; // READ / WRITE requests in flight per file
const MAX_PACKET: u32 = 4 << 20; // a longer reply is a broken connection
const ERR_TAIL: usize = 2048; // bytes of ssh's error output kept
const POSIX_RENAME: &CStr = c"posix-rename@openssh.com";

// Packet types and status codes (sftp_proto.rs)
use crate::core::sftp_proto::{SFTP_INIT, SFTP_VERSION};
pub(crate) use crate::core::sftp_proto::{SFTP_CLOSE, SFTP_OPEN, SFTP_READ, SFTP_WRITE};
use crate::core::sftp_proto::SFTP_LSTAT;
pub(crate) use crate::core::sftp_proto::{SFTP_FSETSTAT, SFTP_FSTAT, SFTP_OPENDIR, SFTP_READDIR, SFTP_REMOVE};
use crate::core::sftp_proto::{SFTP_HANDLE, SFTP_MKDIR, SFTP_REALPATH, SFTP_RENAME, SFTP_RMDIR, SFTP_STAT,
                              SFTP_STATUS};
pub(crate) use crate::core::sftp_proto::{SFTP_ATTRS, SFTP_DATA, SFTP_NAME};
use crate::core::sftp_proto::{SFTP_EXTENDED, SFTP_OK};
pub(crate) use crate::core::sftp_proto::{SFTP_ATTR_PERMISSIONS, SFTP_ATTR_SIZE, SFTP_EOF, SFTP_FAILURE,
                                         SFTP_NO_SUCH_FILE, SFTP_OPEN_CREAT, SFTP_OPEN_EXCL, SFTP_OPEN_READ,
                                         SFTP_OPEN_TRUNC, SFTP_OPEN_WRITE, SFTP_PERMISSION_DENIED};

// GIOErrorEnum
use gtk4::gio::ffi::G_IO_ERROR_CANCELLED as IO_ERROR_CANCELLED;
use gtk4::gio::ffi::G_IO_ERROR_CLOSED as IO_ERROR_CLOSED;
use gtk4::gio::ffi::G_IO_ERROR_CONNECTION_CLOSED as IO_ERROR_CONNECTION_CLOSED;
use gtk4::gio::ffi::G_IO_ERROR_INVALID_DATA as IO_ERROR_INVALID_DATA;
use gtk4::gio::ffi::G_IO_ERROR_NOT_SUPPORTED as IO_ERROR_NOT_SUPPORTED;
use gtk4::gio::ffi::G_IO_ERROR_NOT_CONNECTED as IO_ERROR_NOT_CONNECTED;
pub(crate) use gtk4::gio::ffi::G_IO_ERROR_NO_SPACE as IO_ERROR_NO_SPACE;
pub(crate) use gtk4::gio::ffi::G_IO_ERROR_NOT_FOUND as IO_ERROR_NOT_FOUND;

use gtk4::glib::ffi::G_PRIORITY_DEFAULT as PRIORITY_DEFAULT;
const FILE_TEST_EXISTS: c_int = gtk4::glib::ffi::G_FILE_TEST_EXISTS as c_int;
// GSubprocessFlags
const STDIN_PIPE: c_int = 1;
const STDOUT_PIPE: c_int = 4;
const STDERR_PIPE: c_int = 16;
#[cfg(have_libssh)]
const CHANNEL_KIND_SUBSYSTEM: c_int = 1;

#[cfg(have_libssh)]
extern "C" {
    fn g_io_stream_get_input_stream(stream: *mut c_void) -> *mut c_void;
    fn g_io_stream_get_output_stream(stream: *mut c_void) -> *mut c_void;
}

pub(crate) type GError = c_void;
type Ready = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);
pub(crate) type AsyncReady = Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void)>;
type SourceFunc = unsafe extern "C" fn(*mut c_void) -> Gboolean;
type Destroy = Option<unsafe extern "C" fn(*mut c_void)>;

pub use super::sftp_proto::{SftpAttrs, SftpPacket, SftpReader};
use gtk4::glib::translate::IntoGlibPtr;
pub(crate) use super::sftp_proto::{sftp_attrs_is_link, sftp_get_attrs, sftp_get_data, sftp_get_str, sftp_get_u32, sftp_packet_begin, sftp_put_attrs, sftp_put_data, sftp_put_str, sftp_put_u32, sftp_put_u64};
use super::sftp_proto::{sftp_get_u8, sftp_packet_finish, sftp_reader_init, sftp_status_error};

/// SftpEntry (sftp_client.rs)
#[repr(C)]
pub struct SftpEntry {
    pub(crate) name: *mut c_char,
    pub(crate) attrs: SftpAttrs,
}

extern "C" {

    pub(crate) fn g_bytes_new(data: *const c_void, size: usize) -> *mut c_void;
    pub(crate) fn g_bytes_ref(bytes: *mut c_void) -> *mut c_void;
    pub(crate) fn g_bytes_unref(bytes: *mut c_void);
    pub(crate) fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_object_ref(object: *mut c_void) -> *mut c_void;
    fn g_cancellable_new() -> *mut c_void;
    fn g_cancellable_cancel(cancellable: *mut c_void);
    fn g_cancellable_set_error_if_cancelled(cancellable: *mut c_void, error: *mut *mut GError) -> Gboolean;
    fn g_main_context_ref_thread_default() -> *mut c_void;
    fn g_main_context_unref(context: *mut c_void);
    fn g_idle_source_new() -> *mut c_void;
    fn g_source_set_callback(source: *mut c_void, func: SourceFunc, data: *mut c_void, notify: Destroy);
    fn g_source_attach(source: *mut c_void, context: *mut c_void) -> c_uint;
    fn g_source_unref(source: *mut c_void);
    fn g_io_error_quark() -> u32;
    fn g_error_new_literal(domain: u32, code: c_int, message: *const c_char) -> *mut GError;
    pub(crate) fn g_error_copy(error: *const GError) -> *mut GError;
    pub(crate) fn g_error_matches(error: *const c_void, domain: u32, code: c_int) -> Gboolean;
    pub(crate) fn g_clear_error(err: *mut *mut GError);
    fn g_set_error_literal(err: *mut *mut GError, domain: u32, code: c_int, message: *const c_char);
    fn g_input_stream_read_all_async(stream: *mut c_void, buffer: *mut c_void, count: usize, prio: c_int, cancellable: *mut c_void, cb: AsyncReady, data: *mut c_void);
    fn g_input_stream_read_all_finish(stream: *mut c_void, result: *mut c_void, bytes_read: *mut usize, error: *mut *mut GError) -> Gboolean;
    fn g_input_stream_read_async(stream: *mut c_void, buffer: *mut c_void, count: usize, prio: c_int, cancellable: *mut c_void, cb: Ready, data: *mut c_void);
    fn g_input_stream_read_finish(stream: *mut c_void, res: *mut c_void, error: *mut *mut c_void) -> isize;
    fn g_output_stream_write_all_async(stream: *mut c_void, buffer: *const c_void, count: usize, prio: c_int, cancellable: *mut c_void, cb: Ready, data: *mut c_void);
    fn g_output_stream_write_all_finish(stream: *mut c_void, res: *mut c_void, written: *mut usize, error: *mut *mut c_void) -> Gboolean;
    fn g_subprocess_launcher_spawnv(launcher: *mut c_void, argv: *const *const c_char, error: *mut *mut GError) -> *mut c_void;
    fn g_subprocess_get_stdin_pipe(p: *mut c_void) -> *mut c_void;
    fn g_subprocess_get_stdout_pipe(p: *mut c_void) -> *mut c_void;
    fn g_subprocess_get_stderr_pipe(p: *mut c_void) -> *mut c_void;
    fn g_subprocess_force_exit(p: *mut c_void);
    fn g_ptr_array_unref(array: *mut GPtrArray);
    fn g_ptr_array_insert(array: *mut GPtrArray, index: c_int, data: *mut c_void);
    fn g_file_test(filename: *const c_char, test: c_int) -> Gboolean;
    fn g_hash_table_new_full(hash: unsafe extern "C" fn(*const c_void) -> c_uint, equal: unsafe extern "C" fn(*const c_void, *const c_void) -> Gboolean, key_destroy: Destroy, value_destroy: Destroy) -> *mut c_void;
    fn g_hash_table_insert(table: *mut c_void, key: *mut c_void, value: *mut c_void) -> Gboolean;
    fn g_hash_table_steal_extended(table: *mut c_void, key: *const c_void, orig_key: *mut *mut c_void, value: *mut *mut c_void) -> Gboolean;
    fn g_hash_table_foreach(table: *mut c_void, func: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void), data: *mut c_void);
    fn g_hash_table_unref(table: *mut c_void);
    fn g_direct_hash(v: *const c_void) -> c_uint;
    fn g_direct_equal(a: *const c_void, b: *const c_void) -> Gboolean;
    pub(crate) fn g_task_new(source: *mut c_void, cancellable: *mut c_void, callback: AsyncReady, data: *mut c_void) -> *mut c_void;
    fn g_task_set_source_tag(task: *mut c_void, tag: *const c_void);
    fn g_task_get_cancellable(task: *mut c_void) -> *mut c_void;
    pub(crate) fn g_task_return_error(task: *mut c_void, error: *mut GError);
    pub(crate) fn g_task_return_boolean(task: *mut c_void, result: Gboolean);
    pub(crate) fn g_task_return_pointer(task: *mut c_void, result: *mut c_void, destroy: Destroy);
    pub(crate) fn g_task_propagate_boolean(task: *mut c_void, error: *mut *mut GError) -> Gboolean;
    pub(crate) fn g_task_propagate_pointer(task: *mut c_void, error: *mut *mut GError) -> *mut c_void;
    pub(crate) fn g_task_set_task_data(task: *mut c_void, data: *mut c_void, destroy: Destroy);
    pub(crate) fn g_task_get_task_data(task: *mut c_void) -> *mut c_void;
}

/// What gets the reply to a request (type, the reader after the id), or
/// the error of the connection
pub(crate) type ReplyFunc = unsafe fn(c: *mut SftpClient, kind: u8, r: *mut SftpReader, error: *const GError, data: *mut c_void);

struct Pending {
    func: ReplyFunc,
    data: *mut c_void,
}

pub struct SftpClient {
    refs: u32, // the caller, the reads and writes running, the operations
    in_: *mut c_void,
    out: *mut c_void,
    proc_: *mut c_void, // ssh, or NULL
    #[cfg(have_libssh)]
    channel: *mut c_void, // libssh channel, or NULL
    io: *mut c_void,
    context: *mut c_void, // where the client was made: its callbacks run there
    ready: bool,          // the server's VERSION came
    pub(crate) error: *mut GError, // set once the connection is gone
    extensions: HashSet<Vec<u8>>,
    next_id: u32,
    pending: *mut c_void, // GHashTable: id -> Pending (its order of the C)
    held: VecDeque<*mut c_void>, // packets waiting for VERSION
    outq: VecDeque<*mut c_void>, // packets to write
    writing: *mut c_void,
    head: [u8; 4],
    body: Vec<u8>,
    body_len: u32,
    err_buf: [u8; 512],
    err_tail: Vec<u8>, // what ssh wrote on its standard error
}

pub(crate) type Client = *mut SftpClient;

pub(crate) unsafe fn client_ref(c: Client) -> Client {
    (*c).refs += 1;
    c
}

pub(crate) unsafe fn client_unref(c: Client) {
    (*c).refs -= 1;
    if (*c).refs > 0 {
        return;
    }
    let b = Box::from_raw(c);
    for o in [b.in_, b.out, b.proc_, b.io] {
        if !o.is_null() {
            glib::g_object_unref(o);
        }
    }
    #[cfg(have_libssh)]
    if !b.channel.is_null() {
        glib::g_object_unref(b.channel);
    }
    g_main_context_unref(b.context);
    let mut e = b.error;
    g_clear_error(&mut e);
    g_hash_table_unref(b.pending);
    for x in b.held.iter().chain(b.outq.iter()) {
        g_bytes_unref(*x);
    }
    if !b.writing.is_null() {
        g_bytes_unref(b.writing);
    }
}

/// # Safety
/// `entry` NULL or an SftpEntry.
pub unsafe extern "C" fn sftp_entry_free(entry: *mut c_void) {
    let e = entry.cast::<SftpEntry>();
    if e.is_null() {
        return;
    }
    glib::g_free((*e).name.cast());
    glib::g_free(e.cast());
}

unsafe extern "C" fn pending_free(p: *mut c_void) {
    drop(Box::from_raw(p.cast::<Pending>()));
}

unsafe fn new_pending_table() -> *mut c_void {
    g_hash_table_new_full(g_direct_hash, g_direct_equal, None, Some(pending_free))
}

pub(crate) unsafe fn io_error(code: c_int, message: &CStr) -> *mut GError {
    g_error_new_literal(g_io_error_quark(), code, message.as_ptr())
}

// ---------------------------------------------------------------------------
// The connection
// ---------------------------------------------------------------------------

unsafe extern "C" fn collect_pending(_key: *mut c_void, value: *mut c_void, data: *mut c_void) {
    (*data.cast::<Vec<*mut Pending>>()).push(value.cast());
}

unsafe fn clear_queue(q: &mut VecDeque<*mut c_void>) {
    for b in q.drain(..) {
        g_bytes_unref(b);
    }
}

/// The connection is gone: every request waiting gets err (taken)
pub(crate) unsafe fn lose(c: Client, err: *mut GError) {
    if !(*c).error.is_null() {
        glib::g_error_free(err);
        return;
    }
    client_ref(c);
    (*c).error = err;
    g_cancellable_cancel((*c).io);
    clear_queue(&mut (*c).held);
    clear_queue(&mut (*c).outq);
    let pending = std::mem::replace(&mut (*c).pending, new_pending_table());
    let mut list: Vec<*mut Pending> = Vec::new();
    g_hash_table_foreach(pending, collect_pending, (&mut list as *mut Vec<*mut Pending>).cast());
    for p in list {
        ((*p).func)(c, 0, null_mut(), (*c).error, (*p).data);
    }
    g_hash_table_unref(pending);
    if !(*c).proc_.is_null() {
        g_subprocess_force_exit((*c).proc_);
    }
    #[cfg(have_libssh)]
    if !(*c).channel.is_null() {
        ssh_channel_force_close((*c).channel.cast());
    }
    client_unref(c);
}

/// g_ascii_isspace() (g_strstrip()): not \v
fn ascii_space(b: u8) -> bool {
    glib::is_space(b)
}

/// The error when the server stops answering: what ssh said, if anything
unsafe fn closed_error(c: Client, mut io_err: *mut GError) -> *mut GError {
    let tail = &(*c).err_tail;
    let said = glib::take(glib::g_utf8_make_valid(tail.as_ptr().cast(), tail.len() as isize)).unwrap_or_default();
    let start = said.iter().position(|&b| !ascii_space(b)).unwrap_or(said.len());
    let end = said.iter().rposition(|&b| !ascii_space(b)).map_or(start, |e| e + 1);
    let e = if start < end {
        io_error_bytes(IO_ERROR_CONNECTION_CLOSED, &said[start..end])
    } else if !io_err.is_null() && g_error_matches(io_err, g_io_error_quark(), IO_ERROR_CANCELLED) == 0 {
        g_error_new_literal(g_io_error_quark(), IO_ERROR_CONNECTION_CLOSED, (*io_err.cast::<glib::GErrorHead>()).message)
    } else {
        io_error(IO_ERROR_CONNECTION_CLOSED, &tr("the connection to the remote machine was closed"))
    };
    g_clear_error(&mut io_err);
    e
}

unsafe fn io_error_bytes(code: c_int, message: &[u8]) -> *mut GError {
    io_error(code, &glib::cstring(message))
}

pub(crate) unsafe fn bad_reply() -> *mut GError {
    io_error(IO_ERROR_INVALID_DATA, &tr("the remote machine sent a reply that makes no sense"))
}

unsafe extern "C" fn on_written(src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let c = data.cast::<SftpClient>();
    let mut err: *mut GError = null_mut();
    let ok = g_output_stream_write_all_finish(src, res, null_mut(), &mut err) != 0;
    if !(*c).writing.is_null() {
        g_bytes_unref(std::mem::replace(&mut (*c).writing, null_mut()));
    }
    if !ok {
        lose(c, closed_error(c, err));
    } else {
        write_next(c);
    }
    client_unref(c);
}

unsafe fn write_next(c: Client) {
    if !(*c).writing.is_null() || !(*c).error.is_null() {
        return;
    }
    let Some(next) = (*c).outq.pop_front() else { return };
    (*c).writing = next;
    let mut len = 0usize;
    let data = g_bytes_get_data(next, &mut len);
    g_output_stream_write_all_async((*c).out, data, len, PRIORITY_DEFAULT, (*c).io, on_written, client_ref(c).cast());
}

unsafe fn dispatch(c: Client, body: *const u8, len: u32) {
    let mut r = sftp_reader_init(if body.is_null() { &[] } else { std::slice::from_raw_parts(body, len as usize) });
    let mut kind = 0u8;
    sftp_get_u8(&mut r, &mut kind);
    if kind == SFTP_VERSION {
        let mut version = 0u32;
        if !sftp_get_u32(&mut r, &mut version) || version < 3 {
            lose(c, io_error(IO_ERROR_NOT_SUPPORTED, &tr("the remote machine speaks an older SFTP version")));
            return;
        }
        while r.ok() && r.left() > 0 {
            let name = sftp_get_str(&mut r);
            sftp_get_str(&mut r);
            if let Some(n) = name {
                (*c).extensions.insert(n.into_bytes());
            }
        }
        (*c).ready = true;
        while let Some(b) = (*c).held.pop_front() {
            (*c).outq.push_back(b);
        }
        write_next(c);
        return;
    }
    let mut id = 0u32;
    if !sftp_get_u32(&mut r, &mut id) {
        lose(c, bad_reply());
        return;
    }
    let mut p: *mut c_void = null_mut();
    if g_hash_table_steal_extended((*c).pending, id as usize as *const c_void, null_mut(), &mut p) == 0 {
        return;
    }
    let p = Box::from_raw(p.cast::<Pending>());
    (p.func)(c, kind, &mut r, std::ptr::null(), p.data);
}

unsafe extern "C" fn on_body(src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let c = data.cast::<SftpClient>();
    let mut err: *mut GError = null_mut();
    let mut n = 0usize;
    let ok = g_input_stream_read_all_finish(src, res, &mut n, &mut err) != 0;
    if !ok || n < (*c).body_len as usize {
        lose(c, closed_error(c, err));
    } else if (*c).error.is_null() {
        let body = std::mem::take(&mut (*c).body);
        dispatch(c, body.as_ptr(), (*c).body_len);
        if (*c).error.is_null() {
            read_head(c);
        }
    }
    (*c).body = Vec::new();
    client_unref(c);
}

unsafe extern "C" fn on_head(src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let c = data.cast::<SftpClient>();
    let mut err: *mut GError = null_mut();
    let mut n = 0usize;
    let ok = g_input_stream_read_all_finish(src, res, &mut n, &mut err) != 0;
    if !ok || n < 4 {
        lose(c, closed_error(c, err));
    } else if (*c).error.is_null() {
        let len = u32::from_be_bytes((*c).head);
        if len == 0 || len > MAX_PACKET {
            lose(c, bad_reply());
        } else {
            (*c).body_len = len;
            (*c).body = vec![0; len as usize];
            g_input_stream_read_all_async((*c).in_, (*c).body.as_mut_ptr().cast(), len as usize, PRIORITY_DEFAULT, (*c).io, Some(on_body), client_ref(c).cast());
        }
    }
    client_unref(c);
}

unsafe fn read_head(c: Client) {
    g_input_stream_read_all_async((*c).in_, (*c).head.as_mut_ptr().cast(), 4, PRIORITY_DEFAULT, (*c).io, Some(on_head), client_ref(c).cast());
}

/// ssh's standard error, kept for the message when the connection drops
unsafe extern "C" fn on_err(src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let c = data.cast::<SftpClient>();
    let n = g_input_stream_read_finish(src, res, null_mut());
    if n > 0 {
        let got = (&(*c).err_buf)[..n as usize].to_vec();
        let tail = &mut (*c).err_tail;
        tail.extend_from_slice(&got);
        if tail.len() > ERR_TAIL {
            tail.drain(..tail.len() - ERR_TAIL);
        }
        read_err(c, src);
    }
    client_unref(c);
}

unsafe fn read_err(c: Client, stream: *mut c_void) {
    g_input_stream_read_async(stream, (*c).err_buf.as_mut_ptr().cast(), 512, PRIORITY_DEFAULT, (*c).io, on_err, client_ref(c).cast());
}

/// # Safety
/// `in_` and `out` streams.
pub unsafe extern "C" fn sftp_client_new(in_: *mut c_void, out: *mut c_void) -> *mut SftpClient {
    let c = Box::into_raw(Box::new(SftpClient {
        refs: 1,
        in_: g_object_ref(in_),
        out: g_object_ref(out),
        proc_: null_mut(),
        #[cfg(have_libssh)]
        channel: null_mut(),
        io: g_cancellable_new(),
        context: g_main_context_ref_thread_default(),
        ready: false,
        error: null_mut(),
        extensions: HashSet::new(),
        next_id: 1,
        pending: new_pending_table(),
        held: VecDeque::new(),
        outq: VecDeque::new(),
        writing: null_mut(),
        head: [0; 4],
        body: Vec::new(),
        body_len: 0,
        err_buf: [0; 512],
        err_tail: Vec::new(),
    }));
    let mut b = sftp_packet_begin(SFTP_INIT);
    sftp_put_u32(&mut b, 3);
    (*c).outq.push_back(packet_ptr(b));
    write_next(c);
    read_head(c);
    c
}

unsafe fn not_connected(error: *mut *mut GError) {
    g_set_error_literal(error, g_io_error_quark(), IO_ERROR_NOT_CONNECTED, tr("the SSH connection to the machine is not open").as_ptr());
}

/// # Safety
/// `target` a target, `error` NULL or a location.
pub unsafe extern "C" fn sftp_client_spawn(target: *const SshTarget, error: *mut *mut GError) -> *mut SftpClient {
    #[cfg(have_libssh)]
    {
        let link = ssh_link_lookup(target.cast());
        if !link.is_null() {
            let ch = ssh_link_open_channel(link, CHANNEL_KIND_SUBSYSTEM, c"sftp".as_ptr(), 0, 0, error.cast());
            ssh_link_unref(link);
            if ch.is_null() {
                return null_mut();
            }
            let c = sftp_client_new(g_io_stream_get_input_stream(ch.cast()), g_io_stream_get_output_stream(ch.cast()));
            (*c).channel = ch.cast();
            read_err(c, ssh_channel_get_stderr(ch));
            return c;
        }
        if ssh_link_enabled() != 0 {
            // Notify the application to open the link (same rule as master-missing)
            g_ptr_array_unref(ssh_session_argv(target, 0));
            not_connected(error);
            return null_mut();
        }
    }
    let sock = glib::take(ssh_session_control_path(target));
    let argv = ssh_session_argv(target, 0); // asks for the master when it is not open
    if sock.is_some_and(|s| g_file_test(glib::cstring(&s).as_ptr(), FILE_TEST_EXISTS) == 0) {
        g_ptr_array_unref(argv);
        not_connected(error);
        return null_mut();
    }
    g_ptr_array_insert(argv, (*argv).len as c_int - 1, glib::strdup(b"-s").cast()); // before the destination
    glib::g_ptr_array_add(argv, glib::strdup(b"sftp").cast());
    glib::g_ptr_array_add(argv, null_mut());
    let l = ssh_session_launcher(STDIN_PIPE | STDOUT_PIPE | STDERR_PIPE);
    let p = g_subprocess_launcher_spawnv(l, (*argv).pdata as *const *const c_char, error);
    glib::g_object_unref(l);
    g_ptr_array_unref(argv);
    if p.is_null() {
        return null_mut();
    }
    let c = sftp_client_new(g_subprocess_get_stdout_pipe(p), g_subprocess_get_stdin_pipe(p));
    (*c).proc_ = p;
    read_err(c, g_subprocess_get_stderr_pipe(p));
    c
}

/// # Safety
/// `c` NULL or a client, not used after.
pub unsafe extern "C" fn sftp_client_free(c: *mut SftpClient) {
    if c.is_null() {
        return;
    }
    lose(c, io_error(IO_ERROR_CLOSED, &tr("the connection to the remote machine was closed")));
    client_unref(c);
}

/// # Safety
/// `c` NULL or a client.
pub unsafe extern "C" fn sftp_client_is_open(c: *const SftpClient) -> Gboolean {
    (!c.is_null() && (*c).error.is_null()) as Gboolean
}

/// # Safety
/// `c` NULL or a client.
pub unsafe extern "C" fn sftp_client_is_ready(c: *const SftpClient) -> Gboolean {
    (sftp_client_is_open(c) != 0 && (*c).ready) as Gboolean
}

/// # Safety
/// `c` NULL or a client.
pub unsafe extern "C" fn sftp_client_error(c: *const SftpClient) -> *const GError {
    if c.is_null() {
        std::ptr::null()
    } else {
        (*c).error
    }
}

/// # Safety
/// `c` NULL or a client, `name` a C string.
pub unsafe extern "C" fn sftp_client_has_extension(c: *const SftpClient, name: *const c_char) -> Gboolean {
    (!c.is_null() && (*c).extensions.contains(CStr::from_ptr(name).to_bytes())) as Gboolean
}

// ---------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------

struct FailLater {
    c: Client,
    func: ReplyFunc,
    data: *mut c_void,
}

unsafe extern "C" fn on_fail_later(data: *mut c_void) -> Gboolean {
    let f = Box::from_raw(data.cast::<FailLater>());
    (f.func)(f.c, 0, null_mut(), (*f.c).error, f.data);
    client_unref(f.c);
    0
}

/// The GBytes of a finished packet, for the queues
fn packet_ptr(b: SftpPacket) -> *mut c_void {
    IntoGlibPtr::<*mut gtk4::glib::ffi::GBytes>::into_glib_ptr(sftp_packet_finish(b)).cast()
}

/// A request packet with its id: put the fields, then request_send()
pub(crate) unsafe fn begin(c: Client, kind: u8, id: &mut u32) -> SftpPacket {
    *id = (*c).next_id;
    (*c).next_id = (*c).next_id.wrapping_add(1);
    if (*c).next_id == 0 {
        (*c).next_id = 1;
    }
    let mut b = sftp_packet_begin(kind);
    sftp_put_u32(&mut b, *id);
    b
}

/// Send; func gets the reply (or the error), never before request_send()
/// returns
pub(crate) unsafe fn request_send(c: Client, b: SftpPacket, id: u32, func: ReplyFunc, data: *mut c_void) {
    if !(*c).error.is_null() {
        drop(b);
        let f = Box::new(FailLater { c: client_ref(c), func, data });
        let idle = g_idle_source_new();
        g_source_set_callback(idle, on_fail_later, Box::into_raw(f).cast(), None);
        g_source_attach(idle, (*c).context);
        g_source_unref(idle);
        return;
    }
    let p = Box::new(Pending { func, data });
    g_hash_table_insert((*c).pending, id as usize as *mut c_void, Box::into_raw(p).cast());
    let packet = packet_ptr(b);
    if (*c).ready {
        (*c).outq.push_back(packet);
    } else {
        (*c).held.push_back(packet);
    }
    write_next(c);
}

/// A request on a path
pub(crate) unsafe fn send_path(c: Client, kind: u8, path: *const c_char, func: ReplyFunc, data: *mut c_void) {
    let mut id = 0;
    let mut b = begin(c, kind, &mut id);
    sftp_put_str(&mut b, glib::cstr(path).unwrap_or_default());
    request_send(c, b, id, func, data);
}

pub(crate) unsafe fn put_handle(b: &mut SftpPacket, handle: *mut c_void) {
    let mut n = 0usize;
    let h = g_bytes_get_data(handle, &mut n);
    sftp_put_data(b, if h.is_null() { &[] } else { std::slice::from_raw_parts(h.cast::<u8>(), n) });
}

/// A request on a handle
pub(crate) unsafe fn send_handle(c: Client, kind: u8, handle: *mut c_void, func: ReplyFunc, data: *mut c_void) {
    let mut id = 0;
    let mut b = begin(c, kind, &mut id);
    put_handle(&mut b, handle);
    request_send(c, b, id, func, data);
}

/// NULL for a SFTP_OK status; else the error of the reply (*code gets the
/// status code, or SFTP_FAILURE)
pub(crate) unsafe fn status_error(kind: u8, r: *mut SftpReader, error: *const GError, code: Option<&mut u32>) -> *mut GError {
    let mut dummy = 0u32;
    let code = code.unwrap_or(&mut dummy);
    *code = SFTP_FAILURE;
    if !error.is_null() {
        return g_error_copy(error);
    }
    if kind != SFTP_STATUS {
        return bad_reply();
    }
    let mut st = 0u32;
    if !sftp_get_u32(&mut *r, &mut st) {
        return bad_reply();
    }
    *code = st;
    if st == SFTP_OK {
        return null_mut();
    }
    let msg = sftp_get_str(&mut *r).unwrap_or_default();
    IntoGlibPtr::<*mut gtk4::glib::ffi::GError>::into_glib_ptr(sftp_status_error(st, msg.as_bytes())).cast()
}

/// The handle of a HANDLE reply, else NULL and *err
pub(crate) unsafe fn handle_reply(kind: u8, r: *mut SftpReader, error: *const GError, code: Option<&mut u32>, err: &mut *mut GError) -> *mut c_void {
    if error.is_null() && kind == SFTP_HANDLE {
        if let Some(h) = sftp_get_data(&mut *r) {
            return g_bytes_new(h.as_ptr().cast(), h.len());
        }
        *err = bad_reply();
        return null_mut();
    }
    *err = status_error(kind, r, error, code);
    if err.is_null() {
        *err = bad_reply(); // "OK" where a handle was due
    }
    null_mut()
}

pub(crate) unsafe fn cancelled(task: *mut c_void, err: &mut *mut GError) -> bool {
    g_cancellable_set_error_if_cancelled(g_task_get_cancellable(task), err) != 0
}

pub(crate) unsafe fn ignore_reply(_c: Client, _kind: u8, _r: *mut SftpReader, _error: *const GError, _data: *mut c_void) {}

// ---------------------------------------------------------------------------
// Single requests
// ---------------------------------------------------------------------------

pub(crate) unsafe fn new_task(cancel: *mut c_void, done: AsyncReady, data: *mut c_void, tag: *const c_void) -> *mut c_void {
    let task = g_task_new(null_mut(), cancel, done, data);
    g_task_set_source_tag(task, tag);
    task
}

pub(crate) unsafe fn on_status_task(_c: Client, kind: u8, r: *mut SftpReader, error: *const GError, data: *mut c_void) {
    let task = data;
    let e = status_error(kind, r, error, None);
    if !e.is_null() {
        g_task_return_error(task, e);
    } else {
        g_task_return_boolean(task, 1);
    }
    glib::g_object_unref(task);
}

/// # Safety
/// `result` a task of this client, `error` NULL or a location.
pub unsafe extern "C" fn sftp_client_finish(result: *mut c_void, error: *mut *mut GError) -> Gboolean {
    g_task_propagate_boolean(result, error)
}

/// # Safety
/// `c` a client, `path` a C string, `cancel` NULL or a cancellable.
pub unsafe extern "C" fn sftp_client_mkdir_async(c: *mut SftpClient, path: *const c_char, mode: u32, cancel: *mut c_void, done: AsyncReady, data: *mut c_void) {
    let task = new_task(cancel, done, data, sftp_client_mkdir_async as *const c_void);
    let mut id = 0;
    let mut b = begin(c, SFTP_MKDIR, &mut id);
    sftp_put_str(&mut b, glib::cstr(path).unwrap_or_default());
    let a = SftpAttrs { flags: SFTP_ATTR_PERMISSIONS, permissions: mode & 0o7777, ..Default::default() };
    sftp_put_attrs(&mut b, Some(&a));
    request_send(c, b, id, on_status_task, task);
}

/// # Safety
/// As sftp_client_mkdir_async().
pub unsafe extern "C" fn sftp_client_remove_async(c: *mut SftpClient, path: *const c_char, cancel: *mut c_void, done: AsyncReady, data: *mut c_void) {
    send_path(c, SFTP_REMOVE, path, on_status_task, new_task(cancel, done, data, sftp_client_remove_async as *const c_void));
}

/// # Safety
/// As sftp_client_mkdir_async().
pub unsafe extern "C" fn sftp_client_rmdir_async(c: *mut SftpClient, path: *const c_char, cancel: *mut c_void, done: AsyncReady, data: *mut c_void) {
    send_path(c, SFTP_RMDIR, path, on_status_task, new_task(cancel, done, data, sftp_client_rmdir_async as *const c_void));
}

unsafe fn on_realpath(_c: Client, kind: u8, r: *mut SftpReader, error: *const GError, data: *mut c_void) {
    let task = data;
    let mut count = 0u32;
    let mut name: *mut c_char = null_mut();
    if error.is_null() && kind == SFTP_NAME && sftp_get_u32(&mut *r, &mut count) && count >= 1 {
        name = sftp_get_str(&mut *r).map_or(null_mut(), |n| glib::strdup(n.as_bytes()));
    }
    if !name.is_null() {
        g_task_return_pointer(task, name.cast(), Some(glib::g_free));
    } else {
        let e = status_error(kind, r, error, None);
        g_task_return_error(task, if e.is_null() { bad_reply() } else { e });
    }
    glib::g_object_unref(task);
}

/// # Safety
/// As sftp_client_mkdir_async().
pub unsafe extern "C" fn sftp_client_realpath_async(c: *mut SftpClient, path: *const c_char, cancel: *mut c_void, done: AsyncReady, data: *mut c_void) {
    send_path(c, SFTP_REALPATH, path, on_realpath, new_task(cancel, done, data, sftp_client_realpath_async as *const c_void));
}

/// # Safety
/// As sftp_client_finish().
pub unsafe extern "C" fn sftp_client_realpath_finish(result: *mut c_void, error: *mut *mut GError) -> *mut c_char {
    g_task_propagate_pointer(result, error).cast()
}

unsafe fn on_stat(_c: Client, kind: u8, r: *mut SftpReader, error: *const GError, data: *mut c_void) {
    let task = data;
    let mut a = SftpAttrs::default();
    if error.is_null() && kind == SFTP_ATTRS && sftp_get_attrs(&mut *r, &mut a) {
        let copy = glib::g_malloc(std::mem::size_of::<SftpAttrs>()).cast::<SftpAttrs>();
        copy.write(a);
        g_task_return_pointer(task, copy.cast(), Some(glib::g_free));
    } else {
        let e = status_error(kind, r, error, None);
        g_task_return_error(task, if e.is_null() { bad_reply() } else { e });
    }
    glib::g_object_unref(task);
}

/// # Safety
/// As sftp_client_mkdir_async().
pub unsafe extern "C" fn sftp_client_stat_async(c: *mut SftpClient, path: *const c_char, follow: Gboolean, cancel: *mut c_void, done: AsyncReady, data: *mut c_void) {
    let kind = if follow != 0 { SFTP_STAT } else { SFTP_LSTAT };
    send_path(c, kind, path, on_stat, new_task(cancel, done, data, sftp_client_stat_async as *const c_void));
}

/// # Safety
/// As sftp_client_finish(); `attrs` NULL or a location.
pub unsafe extern "C" fn sftp_client_stat_finish(result: *mut c_void, attrs: *mut SftpAttrs, error: *mut *mut GError) -> Gboolean {
    let a = g_task_propagate_pointer(result, error).cast::<SftpAttrs>();
    if a.is_null() {
        return 0;
    }
    if !attrs.is_null() {
        *attrs = *a;
    }
    glib::g_free(a.cast());
    1
}

// ---------------------------------------------------------------------------
// Rename
// ---------------------------------------------------------------------------

struct RenameRun {
    task: *mut c_void,
    from: std::ffi::CString,
    to: std::ffi::CString,
}

unsafe fn send_rename(c: Client, run: Box<RenameRun>) {
    let mut id = 0;
    let mut b = begin(c, SFTP_RENAME, &mut id);
    sftp_put_str(&mut b, run.from.to_bytes());
    sftp_put_str(&mut b, run.to.to_bytes());
    request_send(c, b, id, on_status_task, run.task);
}

/// The target removed (or not there): now the rename itself
unsafe fn on_rename_cleared(c: Client, kind: u8, r: *mut SftpReader, error: *const GError, data: *mut c_void) {
    let run = Box::from_raw(data.cast::<RenameRun>());
    let mut code = 0u32;
    let mut e = status_error(kind, r, error, Some(&mut code));
    if !e.is_null() && (!error.is_null() || code != SFTP_NO_SUCH_FILE) {
        g_task_return_error(run.task, e);
        glib::g_object_unref(run.task);
        return;
    }
    g_clear_error(&mut e);
    send_rename(c, run);
}

/// # Safety
/// `c` a client, `from` and `to` C strings, `cancel` NULL or a cancellable.
pub unsafe extern "C" fn sftp_client_rename_async(c: *mut SftpClient, from: *const c_char, to: *const c_char, replace: Gboolean, cancel: *mut c_void, done: AsyncReady, data: *mut c_void) {
    let run = Box::new(RenameRun {
        task: new_task(cancel, done, data, sftp_client_rename_async as *const c_void),
        from: CStr::from_ptr(from).to_owned(),
        to: CStr::from_ptr(to).to_owned(),
    });
    if replace != 0 && sftp_client_has_extension(c, POSIX_RENAME.as_ptr()) != 0 {
        let mut id = 0;
        let mut b = begin(c, SFTP_EXTENDED, &mut id);
        sftp_put_str(&mut b, POSIX_RENAME.to_bytes());
        sftp_put_str(&mut b, glib::cstr(from).unwrap_or_default());
        sftp_put_str(&mut b, glib::cstr(to).unwrap_or_default());
        request_send(c, b, id, on_status_task, run.task);
    } else if replace != 0 {
        send_path(c, SFTP_REMOVE, to, on_rename_cleared, Box::into_raw(run).cast()); // SFTP v3 renames never replace
    } else {
        send_rename(c, run);
    }
}

#[path = "sftp_client_files.rs"]
mod files;
pub use files::*;
