//! sftp_client.rs: listing a folder, reading a file (a window of READ
//! requests in flight) and writing one (into a temporary file renamed over
//! it, or in place).

use super::*;
use gtk4::glib::prelude::ObjectType;
use gtk4::glib::translate::{from_glib_full, from_glib_none, IntoGlibPtr};
use std::ffi::CString;

// The runs own their task, handle, error and client through these types:
// each run's fields drop in the order the C freed them (task first)

/// A GTask of a run
type Task = gtk4::glib::Object;
/// A GError of a run
type Error = gtk4::glib::Error;
/// A GBytes of a run (a file handle, the contents to write)
type Bytes = gtk4::glib::Bytes;

/// Own `task` (from new_task())
unsafe fn own_task(task: *mut c_void) -> Task {
    from_glib_full(task.cast::<gtk4::glib::gobject_ffi::GObject>())
}

fn task_ptr(task: &Task) -> *mut c_void {
    task.as_ptr().cast()
}

/// Own `e` (NULL: None)
unsafe fn own_error(e: *mut GError) -> Option<Error> {
    (!e.is_null()).then(|| from_glib_full(e.cast::<gtk4::glib::ffi::GError>()))
}

/// Give up an error, NULL for None
fn error_into_raw(e: Option<Error>) -> *mut GError {
    e.map_or(null_mut(), |e| IntoGlibPtr::<*mut gtk4::glib::ffi::GError>::into_glib_ptr(e).cast())
}

/// Call `f` with `slot` as a GError location (its value as it is), and
/// keep what it leaves there
unsafe fn with_error<R>(slot: &mut Option<Error>, f: impl FnOnce(&mut *mut GError) -> R) -> R {
    let mut e = error_into_raw(slot.take());
    let r = f(&mut e);
    *slot = own_error(e);
    r
}

/// Own `b` (NULL: None)
unsafe fn own_bytes(b: *mut c_void) -> Option<Bytes> {
    (!b.is_null()).then(|| from_glib_full(b.cast::<gtk4::glib::ffi::GBytes>()))
}

fn bytes_ptr(b: &Option<Bytes>) -> *mut c_void {
    b.as_ref().map_or(null_mut(), |b| b.as_ptr().cast())
}

/// A run's reference on its client
struct ClientRef(Client);

impl Drop for ClientRef {
    fn drop(&mut self) {
        // SAFETY: the reference client_ref() gave this run, given up once
        unsafe { client_unref(self.0) }
    }
}

/// The entries of a listing (a GPtrArray of SftpEntry)
struct Entries(*mut GPtrArray);

impl Drop for Entries {
    fn drop(&mut self) {
        // SAFETY: the array this run made, unreferenced once
        unsafe { g_ptr_array_unref(self.0) }
    }
}

// ---------------------------------------------------------------------------
// List a folder
// ---------------------------------------------------------------------------

struct ListRun {
    task: Task,
    handle: Option<Bytes>,
    entries: Entries,
    err: Option<Error>,
    _c: ClientRef,
}

unsafe extern "C" fn ptr_array_unref(p: *mut c_void) {
    g_ptr_array_unref(p.cast());
}

extern "C" {
    fn g_ptr_array_ref(array: *mut GPtrArray) -> *mut GPtrArray;
}

unsafe fn list_return(run: *mut ListRun) {
    let task = task_ptr(&(*run).task);
    if (*run).err.is_some() {
        g_task_return_error(task, error_into_raw((*run).err.take()));
    } else {
        g_task_return_pointer(task, g_ptr_array_ref((*run).entries.0).cast(), Some(ptr_array_unref));
    }
    drop(Box::from_raw(run));
}

unsafe fn on_list_closed(_c: Client, _kind: u8, _r: *mut SftpReader, _error: *const GError, data: *mut c_void) {
    list_return(data.cast());
}

unsafe fn on_readdir(c: Client, kind: u8, r: *mut SftpReader, error: *const GError, data: *mut c_void) {
    let run = data.cast::<ListRun>();
    if error.is_null() && kind == SFTP_NAME {
        let mut count = 0u32;
        sftp_get_u32(&mut *r, &mut count);
        let mut i = 0u32;
        while i < count && (*r).ok() {
            let name = sftp_get_str(&mut *r).map_or(std::ptr::null_mut(), |n| glib::strdup(n.as_bytes()));
            sftp_get_str(&mut *r); // the long name
            let mut a = SftpAttrs::default();
            let ok = sftp_get_attrs(&mut *r, &mut a);
            let keep = ok && !name.is_null() && {
                let n = CStr::from_ptr(name).to_bytes();
                n != b"." && n != b".." && !n.is_empty() && !n.contains(&b'/')
            };
            if keep {
                let e = glib::g_malloc(std::mem::size_of::<SftpEntry>()).cast::<SftpEntry>();
                e.write(SftpEntry { name, attrs: a });
                glib::g_ptr_array_add((*run).entries.0, e.cast());
            } else {
                glib::g_free(name.cast());
            }
            i += 1;
        }
        if !(*r).ok() {
            (*run).err = own_error(bad_reply());
        } else if !with_error(&mut (*run).err, |e| cancelled(task_ptr(&(*run).task), e)) {
            send_handle(c, SFTP_READDIR, bytes_ptr(&(*run).handle), on_readdir, run.cast());
            return;
        }
    } else {
        let mut code = 0u32;
        (*run).err = own_error(status_error(kind, r, error, Some(&mut code)));
        if (*run).err.is_none() {
            (*run).err = own_error(bad_reply());
        }
        if error.is_null() && code == SFTP_EOF {
            (*run).err = None; // the end of the folder
        }
    }
    send_handle(c, SFTP_CLOSE, bytes_ptr(&(*run).handle), on_list_closed, run.cast());
}

unsafe fn on_opendir(c: Client, kind: u8, r: *mut SftpReader, error: *const GError, data: *mut c_void) {
    let run = data.cast::<ListRun>();
    (*run).handle = own_bytes(with_error(&mut (*run).err, |e| handle_reply(kind, r, error, None, e)));
    if (*run).handle.is_none() {
        list_return(run);
        return;
    }
    send_handle(c, SFTP_READDIR, bytes_ptr(&(*run).handle), on_readdir, run.cast());
}

unsafe extern "C" fn entry_free(e: *mut c_void) {
    sftp_entry_free(e);
}

/// # Safety
/// `c` a client, `path` a C string, `cancel` NULL or a cancellable.
pub unsafe extern "C" fn sftp_client_list_async(c: *mut SftpClient, path: *const c_char, cancel: *mut c_void, done: AsyncReady, data: *mut c_void) {
    let c_ref = ClientRef(client_ref(c));
    let task = own_task(new_task(cancel, done, data, sftp_client_list_async as *const c_void));
    let run = Box::into_raw(Box::new(ListRun { task, handle: None, entries: Entries(glib::g_ptr_array_new_with_free_func(Some(entry_free))), err: None, _c: c_ref }));
    send_path(c, SFTP_OPENDIR, path, on_opendir, run.cast());
}

/// # Safety
/// As sftp_client_finish().
pub unsafe extern "C" fn sftp_client_list_finish(result: *mut c_void, error: *mut *mut GError) -> *mut GPtrArray {
    g_task_propagate_pointer(result, error).cast()
}

// ---------------------------------------------------------------------------
// Read a file
// ---------------------------------------------------------------------------

struct ReadRun {
    task: Task,
    handle: Option<Bytes>,
    size_known: bool,
    size: u64,
    start: u64,  // where the reading starts
    target: u64, // where it ends: min(size, start + max)
    eof_at: u64, // where the server said end of file (u64::MAX: not yet)
    next: u64,   // offset of the next READ
    inflight: u32,
    buf: Vec<u8>,
    err: Option<Error>,
    c: ClientRef,
}

struct ReadChunk {
    run: *mut ReadRun,
    off: u64,
    len: u32,
}

/// G_MAXUINT / 2: GByteArray's guint lengths, kept as the C has them
const HALF_UINT: u64 = (u32::MAX / 2) as u64;

unsafe fn read_return(run: *mut ReadRun) {
    if (*run).err.is_some() {
        g_task_return_error(task_ptr(&(*run).task), error_into_raw((*run).err.take()));
    } else {
        let r = &mut *run;
        let task = task_ptr(&r.task);
        let stop = r.target.min(r.eof_at);
        let end = (if stop > r.start { stop - r.start } else { 0 }).min(r.buf.len() as u64);
        r.buf.truncate(end as usize);
        let size = glib::g_malloc(8).cast::<u64>();
        size.write(if r.size_known { r.size } else { r.start + end });
        g_task_set_task_data(task, size.cast(), Some(glib::g_free));
        g_task_return_pointer(task, g_bytes_new(r.buf.as_ptr().cast(), r.buf.len()), Some(g_bytes_unref));
    }
    drop(Box::from_raw(run));
}

unsafe fn on_read_closed(_c: Client, _kind: u8, _r: *mut SftpReader, _error: *const GError, data: *mut c_void) {
    read_return(data.cast());
}

unsafe fn read_chunk(run: *mut ReadRun, off: u64, len: u32) {
    let ch = Box::new(ReadChunk { run, off, len });
    (*run).inflight += 1;
    let mut id = 0;
    let mut b = begin((*run).c.0, SFTP_READ, &mut id);
    put_handle(&mut b, bytes_ptr(&(*run).handle));
    sftp_put_u64(&mut b, off);
    sftp_put_u32(&mut b, len);
    request_send((*run).c.0, b, id, on_read_data, Box::into_raw(ch).cast());
}

/// Keep WINDOW reads in flight; close the file once all came back
unsafe fn read_pump(run: *mut ReadRun) {
    if (*run).err.is_none() {
        with_error(&mut (*run).err, |e| cancelled(task_ptr(&(*run).task), e));
    }
    while (*run).err.is_none() && (*run).inflight < WINDOW && (*run).next < (*run).target && (*run).next < (*run).eof_at {
        let len = (CHUNK as u64).min((*run).target - (*run).next) as u32;
        read_chunk(run, (*run).next, len);
        (*run).next += len as u64;
    }
    if (*run).inflight == 0 {
        send_handle((*run).c.0, SFTP_CLOSE, bytes_ptr(&(*run).handle), on_read_closed, run.cast());
    }
}

unsafe fn on_read_data(_c: Client, kind: u8, r: *mut SftpReader, error: *const GError, data: *mut c_void) {
    let ch = Box::from_raw(data.cast::<ReadChunk>());
    let run = ch.run;
    (*run).inflight -= 1;
    if error.is_null() && kind == SFTP_DATA {
        let bytes = sftp_get_data(&mut *r);
        let n = bytes.map_or(0, |b| b.len() as u32);
        if bytes.is_none() || n > ch.len {
            if (*run).err.is_none() {
                (*run).err = own_error(bad_reply());
            }
        } else if (*run).err.is_none() {
            let at = (ch.off - (*run).start) as usize; // in the buffer
            let buf = &mut (*run).buf;
            if buf.len() < at + n as usize {
                buf.resize(at + n as usize, 0);
            }
            if n > 0 {
                buf[at..at + n as usize].copy_from_slice(bytes.unwrap_or_default());
            }
            // A short read before the end: ask for the rest
            if n < ch.len && ch.off + (n as u64) < (*run).eof_at {
                read_chunk(run, ch.off + n as u64, ch.len - n);
            }
        }
    } else {
        let mut code = 0u32;
        let mut e = status_error(kind, r, error, Some(&mut code));
        if error.is_null() && code == SFTP_EOF {
            g_clear_error(&mut e);
            (*run).eof_at = (*run).eof_at.min(ch.off);
        } else if (*run).err.is_none() {
            (*run).err = own_error(if e.is_null() { bad_reply() } else { e });
        } else {
            g_clear_error(&mut e);
        }
    }
    drop(ch);
    read_pump(run);
}

unsafe fn on_read_fstat(_c: Client, kind: u8, r: *mut SftpReader, error: *const GError, data: *mut c_void) {
    let run = data.cast::<ReadRun>();
    let mut a = SftpAttrs::default();
    if error.is_null() && kind == SFTP_ATTRS && sftp_get_attrs(&mut *r, &mut a) && a.flags & SFTP_ATTR_SIZE != 0 {
        (*run).size_known = true;
        (*run).size = a.size;
        (*run).target = (*run).start.max(a.size.min((*run).target));
        if (*run).target - (*run).start <= HALF_UINT {
            // the room at once, filled as the data comes
            (*run).buf = Vec::with_capacity(((*run).target - (*run).start) as usize);
        }
    } else if !error.is_null() {
        (*run).err = own_error(g_error_copy(error));
    }
    if (*run).target - (*run).start > HALF_UINT {
        if !(*run).size_known {
            (*run).target = (*run).start + HALF_UINT;
        } else if (*run).err.is_none() {
            (*run).err = own_error(io_error(IO_ERROR_NO_SPACE, &tr("the file is too large to read")));
        }
    }
    read_pump(run);
}

unsafe fn on_read_open(c: Client, kind: u8, r: *mut SftpReader, error: *const GError, data: *mut c_void) {
    let run = data.cast::<ReadRun>();
    (*run).handle = own_bytes(with_error(&mut (*run).err, |e| handle_reply(kind, r, error, None, e)));
    if (*run).handle.is_none() {
        read_return(run);
        return;
    }
    send_handle(c, SFTP_FSTAT, bytes_ptr(&(*run).handle), on_read_fstat, run.cast());
}

/// # Safety
/// As sftp_client_list_async().
pub unsafe extern "C" fn sftp_client_read_async(c: *mut SftpClient, path: *const c_char, max_bytes: u64, cancel: *mut c_void, done: AsyncReady, data: *mut c_void) {
    sftp_client_read_range_async(c, path, 0, max_bytes, cancel, done, data);
}

/// # Safety
/// As sftp_client_list_async().
pub unsafe extern "C" fn sftp_client_read_range_async(c: *mut SftpClient, path: *const c_char, offset: u64, max_bytes: u64, cancel: *mut c_void, done: AsyncReady, data: *mut c_void) {
    let c_ref = ClientRef(client_ref(c));
    let task = own_task(new_task(cancel, done, data, sftp_client_read_async as *const c_void));
    let run = Box::into_raw(Box::new(ReadRun {
        task,
        handle: None,
        size_known: false,
        size: 0,
        start: offset,
        target: if max_bytes > u64::MAX - offset { u64::MAX } else { offset + max_bytes },
        eof_at: u64::MAX,
        next: offset,
        inflight: 0,
        buf: Vec::new(),
        err: None,
        c: c_ref,
    }));
    let mut id = 0;
    let mut b = begin(c, SFTP_OPEN, &mut id);
    sftp_put_str(&mut b, glib::cstr(path).unwrap_or_default());
    sftp_put_u32(&mut b, SFTP_OPEN_READ);
    sftp_put_attrs(&mut b, None);
    request_send(c, b, id, on_read_open, run.cast());
}

/// # Safety
/// As sftp_client_finish(); `size` NULL or a location.
pub unsafe extern "C" fn sftp_client_read_finish(result: *mut c_void, size: *mut u64, error: *mut *mut GError) -> *mut c_void {
    let bytes = g_task_propagate_pointer(result, error);
    let s = g_task_get_task_data(result).cast::<u64>();
    if !size.is_null() {
        *size = if !bytes.is_null() && !s.is_null() { *s } else { 0 };
    }
    bytes
}

// ---------------------------------------------------------------------------
// Write a file
// ---------------------------------------------------------------------------

struct WriteRun {
    task: Task,
    contents: Bytes,
    handle: Option<Bytes>,
    err: Option<Error>,
    c: ClientRef,
    path: CString,
    tmp: Option<CString>, // None: in place
    mode: u32,
    existed: bool,
    keep_mode: bool, // mode is the replaced file's
    next: usize,
    inflight: u32,
}

unsafe fn write_return(run: *mut WriteRun) {
    if (*run).err.is_some() {
        if let Some(tmp) = &(*run).tmp {
            send_path((*run).c.0, SFTP_REMOVE, tmp.as_ptr(), ignore_reply, null_mut());
        }
        g_task_return_error(task_ptr(&(*run).task), error_into_raw((*run).err.take()));
    } else {
        g_task_return_boolean(task_ptr(&(*run).task), 1);
    }
    drop(Box::from_raw(run));
}

unsafe extern "C" fn on_write_renamed(_src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let run = data.cast::<WriteRun>();
    with_error(&mut (*run).err, |e| sftp_client_finish(res, e));
    write_return(run);
}

unsafe fn on_write_closed(c: Client, kind: u8, r: *mut SftpReader, error: *const GError, data: *mut c_void) {
    let run = data.cast::<WriteRun>();
    let mut e = status_error(kind, r, error, None); // a full disk may only show here
    if (*run).err.is_none() {
        (*run).err = own_error(e);
    } else {
        g_clear_error(&mut e);
    }
    if (*run).err.is_none() {
        if let Some(tmp) = &(*run).tmp {
            sftp_client_rename_async(c, tmp.as_ptr(), (*run).path.as_ptr(), 1, null_mut(), Some(on_write_renamed), run.cast());
            return;
        }
    }
    write_return(run);
}

unsafe fn on_write_done(_c: Client, kind: u8, r: *mut SftpReader, error: *const GError, data: *mut c_void) {
    let run = data.cast::<WriteRun>();
    (*run).inflight -= 1;
    let mut e = status_error(kind, r, error, None);
    if (*run).err.is_none() {
        (*run).err = own_error(e);
    } else {
        g_clear_error(&mut e);
    }
    write_pump(run);
}

unsafe fn write_pump(run: *mut WriteRun) {
    let mut total = 0usize;
    let data = g_bytes_get_data((*run).contents.as_ptr().cast(), &mut total).cast::<u8>();
    if (*run).err.is_none() {
        with_error(&mut (*run).err, |e| cancelled(task_ptr(&(*run).task), e));
    }
    while (*run).err.is_none() && (*run).inflight < WINDOW && (*run).next < total {
        let len = (CHUNK as usize).min(total - (*run).next);
        let mut id = 0;
        let mut b = begin((*run).c.0, SFTP_WRITE, &mut id);
        put_handle(&mut b, bytes_ptr(&(*run).handle));
        sftp_put_u64(&mut b, (*run).next as u64);
        sftp_put_data(&mut b, std::slice::from_raw_parts(data.add((*run).next), len));
        (*run).inflight += 1;
        (*run).next += len;
        request_send((*run).c.0, b, id, on_write_done, run.cast());
    }
    if (*run).inflight == 0 {
        send_handle((*run).c.0, SFTP_CLOSE, bytes_ptr(&(*run).handle), on_write_closed, run.cast());
    }
}

unsafe fn on_write_open(c: Client, kind: u8, r: *mut SftpReader, error: *const GError, data: *mut c_void) {
    let run = data.cast::<WriteRun>();
    let mut code = 0u32;
    let mut e: *mut GError = null_mut();
    (*run).handle = own_bytes(handle_reply(kind, r, error, Some(&mut code), &mut e));
    if (*run).handle.is_none() {
        if error.is_null() && (*run).tmp.is_some() && (*run).existed && code == SFTP_PERMISSION_DENIED {
            glib::g_error_free(e); // a folder that takes no new file: write the file itself
            (*run).tmp = None;
            write_open(run);
            return;
        }
        (*run).err = own_error(e);
        (*run).tmp = None; // not created
        write_return(run);
        return;
    }
    if (*run).tmp.is_some() && (*run).keep_mode {
        // exactly the old mode, whatever the umask
        let mut id = 0;
        let mut b = begin(c, SFTP_FSETSTAT, &mut id);
        put_handle(&mut b, bytes_ptr(&(*run).handle));
        let a = SftpAttrs { flags: SFTP_ATTR_PERMISSIONS, permissions: (*run).mode, ..Default::default() };
        sftp_put_attrs(&mut b, Some(&a));
        request_send(c, b, id, ignore_reply, null_mut());
    }
    write_pump(run);
}

unsafe fn write_open(run: *mut WriteRun) {
    let mut id = 0;
    let mut b = begin((*run).c.0, SFTP_OPEN, &mut id);
    let a = SftpAttrs { flags: SFTP_ATTR_PERMISSIONS, permissions: (*run).mode, ..Default::default() };
    if let Some(tmp) = &(*run).tmp {
        sftp_put_str(&mut b, tmp.to_bytes());
        sftp_put_u32(&mut b, SFTP_OPEN_WRITE | SFTP_OPEN_CREAT | SFTP_OPEN_EXCL);
        sftp_put_attrs(&mut b, Some(&a));
    } else {
        sftp_put_str(&mut b, (*run).path.to_bytes());
        sftp_put_u32(&mut b, SFTP_OPEN_WRITE | SFTP_OPEN_CREAT | SFTP_OPEN_TRUNC);
        sftp_put_attrs(&mut b, if (*run).existed { None } else { Some(&a) });
    }
    request_send((*run).c.0, b, id, on_write_open, run.cast());
}

extern "C" {
    fn g_random_int() -> u32;
}

/// "<folder>/.<name>.lookin-<random>" next to path
fn temp_name(path: &[u8]) -> CString {
    let (dir, base) = match path.iter().rposition(|&b| b == b'/') {
        Some(i) => (&path[..=i], &path[i + 1..]),
        None => (&b""[..], path),
    };
    // SAFETY: GLib's global random generator
    let r = unsafe { g_random_int() };
    glib::cstring(&[dir, b".", base, format!(".lookin-{r:08x}").as_bytes()].concat())
}

unsafe extern "C" fn on_write_lstat(_src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let run = data.cast::<WriteRun>();
    let mut a = SftpAttrs::default();
    let mut e: *mut GError = null_mut();
    if sftp_client_stat_finish(res, &mut a, &mut e) != 0 {
        (*run).existed = true;
        if a.flags & SFTP_ATTR_PERMISSIONS != 0 {
            (*run).mode = a.permissions & 0o7777;
            (*run).keep_mode = true;
        }
        if sftp_attrs_is_link(&a) {
            (*run).tmp = None; // keep the link
        }
    } else if g_error_matches(e, g_io_error_quark(), IO_ERROR_NOT_FOUND) != 0 {
        g_clear_error(&mut e);
    } else {
        (*run).err = own_error(e);
        (*run).tmp = None;
        write_return(run);
        return;
    }
    if with_error(&mut (*run).err, |e| cancelled(task_ptr(&(*run).task), e)) {
        (*run).tmp = None;
        write_return(run);
        return;
    }
    write_open(run);
}

/// # Safety
/// `c` a client, `path` a C string, `contents` NULL or bytes, `cancel`
/// NULL or a cancellable.
pub unsafe extern "C" fn sftp_client_write_async(c: *mut SftpClient, path: *const c_char, contents: *mut c_void, mode: u32, cancel: *mut c_void, done: AsyncReady, data: *mut c_void) {
    let p = CStr::from_ptr(path);
    let c_ref = ClientRef(client_ref(c));
    let task = own_task(new_task(cancel, done, data, sftp_client_write_async as *const c_void));
    let path_owned = p.to_owned();
    let tmp = Some(temp_name(p.to_bytes()));
    let contents: Bytes = if contents.is_null() {
        from_glib_full(g_bytes_new(std::ptr::null(), 0).cast::<gtk4::glib::ffi::GBytes>())
    } else {
        from_glib_none(contents.cast::<gtk4::glib::ffi::GBytes>()) // g_bytes_ref()
    };
    let run = Box::into_raw(Box::new(WriteRun {
        task,
        contents,
        handle: None,
        err: None,
        c: c_ref,
        path: path_owned,
        tmp,
        mode: mode & 0o7777,
        existed: false,
        keep_mode: false,
        next: 0,
        inflight: 0,
    }));
    sftp_client_stat_async(c, path, 0, null_mut(), Some(on_write_lstat), run.cast());
}
