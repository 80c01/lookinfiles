//! Windows: pseudo console (ConPTY, Windows 10 1809 and later), its output
//! read by a thread and handed to the main thread by an idle.

use super::*;
use crate::glib::Gboolean;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

type Handle = *mut c_void;

/// COORD
#[repr(C)]
#[derive(Clone, Copy)]
struct Coord {
    x: i16,
    y: i16,
}

/// STARTUPINFOW
#[repr(C)]
struct StartupInfoW {
    cb: u32,
    reserved: *mut u16,
    desktop: *mut u16,
    title: *mut u16,
    x: u32,
    y: u32,
    x_size: u32,
    y_size: u32,
    x_count_chars: u32,
    y_count_chars: u32,
    fill_attribute: u32,
    flags: u32,
    show_window: u16,
    reserved2_len: u16,
    reserved2: *mut u8,
    std_input: Handle,
    std_output: Handle,
    std_error: Handle,
}

/// STARTUPINFOEXW
#[repr(C)]
struct StartupInfoExW {
    startup_info: StartupInfoW,
    attribute_list: *mut c_void,
}

/// PROCESS_INFORMATION
#[repr(C)]
struct ProcessInformation {
    process: Handle,
    thread: Handle,
    process_id: u32,
    thread_id: u32,
}

const STARTF_USESTDHANDLES: u32 = 0x100;
const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
const CREATE_UNICODE_ENVIRONMENT: u32 = 0x400;
const PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE: usize = 0x0002_0016;

extern "system" {
    fn CreatePipe(read: *mut Handle, write: *mut Handle, attributes: *mut c_void, size: u32) -> c_int;
    fn CloseHandle(handle: Handle) -> c_int;
    fn GetLastError() -> u32;
    fn CreatePseudoConsole(size: Coord, input: Handle, output: Handle, flags: u32, console: *mut Handle) -> i32;
    fn ResizePseudoConsole(console: Handle, size: Coord) -> i32;
    fn ClosePseudoConsole(console: Handle);
    fn InitializeProcThreadAttributeList(list: *mut c_void, count: u32, flags: u32, size: *mut usize) -> c_int;
    fn UpdateProcThreadAttribute(
        list: *mut c_void,
        flags: u32,
        attribute: usize,
        value: *mut c_void,
        size: usize,
        previous: *mut c_void,
        return_size: *mut usize,
    ) -> c_int;
    fn DeleteProcThreadAttributeList(list: *mut c_void);
    #[allow(clippy::too_many_arguments)]
    fn CreateProcessW(
        application: *const u16,
        command_line: *mut u16,
        process_attributes: *mut c_void,
        thread_attributes: *mut c_void,
        inherit_handles: c_int,
        flags: u32,
        environment: *mut c_void,
        current_directory: *const u16,
        startup_info: *mut StartupInfoW,
        process_information: *mut ProcessInformation,
    ) -> c_int;
    fn ReadFile(file: Handle, buffer: *mut c_void, len: u32, read: *mut u32, overlapped: *mut c_void) -> c_int;
    fn WriteFile(file: Handle, buffer: *const c_void, len: u32, written: *mut u32, overlapped: *mut c_void) -> c_int;
}

extern "C" {
    fn g_win32_error_message(error: c_int) -> *mut c_char;
    fn g_utf8_to_utf16(
        s: *const c_char,
        len: std::ffi::c_long,
        read: *mut std::ffi::c_long,
        written: *mut std::ffi::c_long,
        error: *mut *mut c_void,
    ) -> *mut u16;
    fn g_file_test(filename: *const c_char, test: c_int) -> Gboolean;
    fn g_idle_add(function: unsafe extern "C" fn(*mut c_void) -> Gboolean, data: *mut c_void) -> u32;
}

const G_FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;

/// What the reader thread and the main thread share
struct Shared {
    console: Handle,
    input: Handle,                   // we write what the user types here
    output: Handle,                  // the reader thread reads the console here
    pending: Mutex<(Vec<u8>, bool)>, // read, not yet handed to the main thread; idle queued
    closed: AtomicBool,
    output_func: VtPtyOutputFunc, // called on the main thread only
    user_data: *mut c_void,
}

// SAFETY: handles are usable from any thread; output_func and user_data are
// used on the main thread only (flush_output, an idle of the main context)
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: the last reference: nobody reads it any more
        unsafe { CloseHandle(self.output) };
    }
}

/// VtPty (opaque to C): an Arc<Shared> given to C as a raw pointer
#[repr(transparent)]
pub struct VtPty(Shared);

unsafe extern "C" fn flush_output(data: *mut c_void) -> Gboolean {
    let shared = Arc::from_raw(data.cast::<Shared>());
    let chunk = {
        let mut p = shared.pending.lock().unwrap_or_else(|e| e.into_inner());
        p.1 = false;
        std::mem::take(&mut p.0)
    };
    if !shared.closed.load(Ordering::SeqCst) && !chunk.is_empty() {
        if let Some(f) = shared.output_func {
            f(chunk.as_ptr().cast(), chunk.len(), shared.user_data);
        }
    }
    0 // G_SOURCE_REMOVE
}

fn reader_thread(shared: Arc<Shared>) {
    let mut buf = vec![0u8; 16384];
    loop {
        let mut n = 0u32;
        // SAFETY: buf holds its length; the handle is open while shared lives
        let ok = unsafe { ReadFile(shared.output, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n, null_mut()) };
        if ok == 0 || n == 0 {
            return;
        }
        let mut p = shared.pending.lock().unwrap_or_else(|e| e.into_inner());
        p.0.extend_from_slice(&buf[..n as usize]);
        if !p.1 {
            p.1 = true;
            // SAFETY: the idle owns this reference
            unsafe { g_idle_add(flush_output, Arc::into_raw(shared.clone()) as *mut c_void) };
        }
    }
}

/// One argument quoted for CommandLineToArgvW() / the C runtime
fn append_quoted(cmd: &mut Vec<u8>, arg: &[u8]) {
    if !arg.is_empty() && !arg.iter().any(|c| b" \t\n\x0b\"".contains(c)) {
        cmd.extend_from_slice(arg);
        return;
    }
    cmd.push(b'"');
    let mut i = 0;
    loop {
        let mut backslashes = 0;
        while i < arg.len() && arg[i] == b'\\' {
            backslashes += 1;
            i += 1;
        }
        if i == arg.len() {
            cmd.extend(std::iter::repeat(b'\\').take(backslashes * 2));
            break;
        }
        let count = if arg[i] == b'"' { backslashes * 2 + 1 } else { backslashes };
        cmd.extend(std::iter::repeat(b'\\').take(count));
        cmd.push(arg[i]);
        i += 1;
    }
    cmd.push(b'"');
}

/// UTF-16 of a UTF-8 string, without its terminator (None: not UTF-8)
unsafe fn utf16(s: &[u8]) -> Option<Vec<u16>> {
    let c = glib::cstring(s);
    let mut n: std::ffi::c_long = 0;
    let p = g_utf8_to_utf16(c.as_ptr(), -1, null_mut(), &mut n, null_mut());
    if p.is_null() {
        return None;
    }
    let v = std::slice::from_raw_parts(p, n as usize).to_vec();
    glib::g_free(p.cast());
    Some(v)
}

/// The same, NUL-terminated
unsafe fn utf16z(s: &[u8]) -> Option<Vec<u16>> {
    utf16(s).map(|mut v| {
        v.push(0);
        v
    })
}

/// Environment block of envv: "NAME=value" strings, each ended by a NUL,
/// then a final NUL (UTF-16). (The C converted the whole block at once:
/// g_utf8_to_utf16() stops at the first NUL, so only the first variable,
/// without the final NUL, reached CreateProcessW().)
unsafe fn environment_block(envv: *mut *mut c_char) -> Vec<u16> {
    let mut block = Vec::new();
    let mut e = envv;
    while !(*e).is_null() {
        if let Some(v) = utf16(cstr(*e).unwrap_or_default()) {
            block.extend_from_slice(&v);
            block.push(0);
        }
        e = e.add(1);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    block
}

unsafe fn win32_message(err: u32) -> Vec<u8> {
    glib::take(g_win32_error_message(err as c_int)).unwrap_or_default()
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn spawn(
    argv: *mut *mut c_char,
    cwd: *const c_char,
    envv: *mut *mut c_char,
    search_path: bool,
    cols: c_int,
    rows: c_int,
    output: VtPtyOutputFunc,
    user_data: *mut c_void,
    pid: *mut GPid,
    error: *mut *mut c_void,
) -> *mut VtPty {
    let arg0 = cstr(*argv).unwrap_or_default();
    let Some(program) = glib::take(if search_path { g_find_program_in_path(*argv) } else { glib::strdup(arg0) }) else {
        spawn_error(error, SPAWN_ERROR_NOENT, &tr("%s: program not found"), &[arg0]);
        return null_mut();
    };
    let (mut in_read, mut in_write, mut out_read, mut out_write) = (null_mut(), null_mut(), null_mut(), null_mut());
    if CreatePipe(&mut in_read, &mut in_write, null_mut(), 0) == 0
        || CreatePipe(&mut out_read, &mut out_write, null_mut(), 0) == 0
    {
        let msg = win32_message(GetLastError());
        spawn_error(error, SPAWN_ERROR_FAILED, &tr("Cannot create pipes: %s"), &[&msg]);
        if !in_read.is_null() {
            CloseHandle(in_read);
            CloseHandle(in_write);
        }
        return null_mut();
    }
    let size = Coord { x: cols.max(1) as i16, y: rows.max(1) as i16 };
    let mut console: Handle = null_mut();
    let hr = CreatePseudoConsole(size, in_read, out_write, 0, &mut console);
    // The console host has its own copies of its ends of the pipes
    CloseHandle(in_read);
    CloseHandle(out_write);
    if hr < 0 {
        let format = glib::cstring(
            tr("Cannot create a pseudo console (error 0x%08lx; Windows 10 1809 or later needed)").as_bytes(),
        );
        let message = glib::g_strdup_printf(format.as_ptr(), hr as u32 as std::ffi::c_ulong);
        g_set_error_literal(error, g_spawn_error_quark(), SPAWN_ERROR_FAILED, message);
        glib::g_free(message.cast());
        CloseHandle(in_write);
        CloseHandle(out_read);
        return null_mut();
    }

    let mut si: StartupInfoExW = std::mem::zeroed();
    si.startup_info.cb = std::mem::size_of::<StartupInfoExW>() as u32;
    // No standard handles of ours: the child uses the pseudo console
    si.startup_info.flags = STARTF_USESTDHANDLES;
    let mut attr_size = 0usize;
    InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut attr_size);
    si.attribute_list = glib::g_malloc0(attr_size.max(1)).cast();
    let mut ok = InitializeProcThreadAttributeList(si.attribute_list, 1, 0, &mut attr_size) != 0
        && UpdateProcThreadAttribute(
            si.attribute_list,
            0,
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
            console,
            std::mem::size_of::<Handle>(),
            null_mut(),
            null_mut(),
        ) != 0;

    let mut cmd = Vec::new();
    let mut a = argv;
    while !(*a).is_null() {
        if a != argv {
            cmd.push(b' ');
        }
        append_quoted(&mut cmd, cstr(*a).unwrap_or_default());
        a = a.add(1);
    }
    let program_w = utf16z(&program);
    let mut cmd_w = utf16z(&cmd);
    let cwd_w = match cstr(cwd) {
        Some(c) if g_file_test(cwd, G_FILE_TEST_IS_DIR) != 0 => utf16z(c),
        _ => None,
    };
    let mut env_w = if envv.is_null() { None } else { Some(environment_block(envv)) };

    let mut pi: ProcessInformation = std::mem::zeroed();
    let flags = EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT;
    ok = ok
        && program_w.is_some()
        && cmd_w.is_some()
        && CreateProcessW(
            program_w.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()),
            cmd_w.as_mut().map_or(null_mut(), |c| c.as_mut_ptr()),
            null_mut(),
            null_mut(),
            0,
            flags,
            env_w.as_mut().map_or(null_mut(), |e| e.as_mut_ptr().cast()),
            cwd_w.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
            &mut si.startup_info,
            &mut pi,
        ) != 0;
    let err = if ok { 0 } else { GetLastError() };
    DeleteProcThreadAttributeList(si.attribute_list);
    glib::g_free(si.attribute_list);

    if !ok {
        let msg = win32_message(err);
        spawn_error(error, SPAWN_ERROR_FAILED, &tr("Cannot run %1$s: %2$s"), &[&program, &msg]);
        ClosePseudoConsole(console);
        CloseHandle(in_write);
        CloseHandle(out_read);
        return null_mut();
    }
    CloseHandle(pi.thread);
    if pid.is_null() {
        CloseHandle(pi.process);
    } else {
        *pid = pi.process;
    }

    let shared = Arc::new(Shared {
        console,
        input: in_write,
        output: out_read,
        pending: Mutex::new((Vec::new(), false)),
        closed: AtomicBool::new(false),
        output_func: output,
        user_data,
    });
    let reader = shared.clone();
    std::thread::Builder::new()
        .name("conpty-reader".into())
        .spawn(move || reader_thread(reader))
        .expect("conpty reader thread");
    Arc::into_raw(shared) as *mut VtPty
}

pub unsafe fn write(pty: *mut VtPty, data: *const c_char, len: usize) {
    if pty.is_null() {
        return;
    }
    let shared = &(*pty).0;
    let (mut data, mut len) = (data, len);
    while !shared.closed.load(Ordering::SeqCst) && len > 0 {
        let mut written = 0u32;
        if WriteFile(shared.input, data.cast(), len.min(65536) as u32, &mut written, null_mut()) == 0 || written == 0 {
            return;
        }
        data = data.add(written as usize);
        len -= written as usize;
    }
}

pub unsafe fn resize(pty: *mut VtPty, cols: c_int, rows: c_int) {
    if pty.is_null() || (*pty).0.closed.load(Ordering::SeqCst) {
        return;
    }
    let size = Coord { x: cols.clamp(1, i16::MAX as c_int) as i16, y: rows.clamp(1, i16::MAX as c_int) as i16 };
    ResizePseudoConsole((*pty).0.console, size);
}

pub unsafe fn free(pty: *mut VtPty) {
    if pty.is_null() {
        return;
    }
    let shared = Arc::from_raw(pty.cast::<Shared>());
    shared.closed.store(true, Ordering::SeqCst);
    // ClosePseudoConsole() waits for the console host to finish (which may
    // wait for its output to be read): off the main thread, which hands
    // over its reference
    std::thread::Builder::new()
        .name("conpty-close".into())
        .spawn(move || {
            // SAFETY: the handles are ours until the last reference goes
            unsafe {
                ClosePseudoConsole(shared.console);
                CloseHandle(shared.input);
            }
        })
        .expect("conpty close thread");
}
