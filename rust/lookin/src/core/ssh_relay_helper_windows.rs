//! ssh_relay_helper.rs on Windows: binary stdio, the console in raw VT
//! mode and UTF-8 code pages for a tty, console input read as UTF-16, a
//! polling resize thread, and a stdin read that can be cancelled (or, when
//! it cannot, a process that ends without waiting for it).

use super::*;
use std::sync::atomic::AtomicPtr;

type Handle = *mut c_void;
type Dword = u32;
type Bool = c_int;

const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
const STD_INPUT_HANDLE: Dword = -10i32 as Dword;
const STD_OUTPUT_HANDLE: Dword = -11i32 as Dword;
const STD_ERROR_HANDLE: Dword = -12i32 as Dword;
const ENABLE_PROCESSED_INPUT: Dword = 0x0001;
const ENABLE_LINE_INPUT: Dword = 0x0002;
const ENABLE_ECHO_INPUT: Dword = 0x0004;
const ENABLE_VIRTUAL_TERMINAL_INPUT: Dword = 0x0200;
const ENABLE_PROCESSED_OUTPUT: Dword = 0x0001;
const ENABLE_VIRTUAL_TERMINAL_PROCESSING: Dword = 0x0004;
const DISABLE_NEWLINE_AUTO_RETURN: Dword = 0x0008;
const CP_UTF8: c_uint = 65001;
const THREAD_TERMINATE: Dword = 0x0001;
const WAIT_OBJECT_0: Dword = 0;
const O_BINARY: c_int = 0x8000;
const CONSOLE_UNITS: usize = 4096; // UTF-16 units per console read: at most 3 UTF-8 bytes each
const _: () = assert!(CONSOLE_UNITS * 4 <= RELAY_MAX_FRAME); // a surrogate pair: 2 units, 4 bytes

#[repr(C)]
#[derive(Default)]
struct Coord {
    x: i16,
    y: i16,
}

#[repr(C)]
#[derive(Default)]
struct SmallRect {
    left: i16,
    top: i16,
    right: i16,
    bottom: i16,
}

/// CONSOLE_SCREEN_BUFFER_INFO
#[repr(C)]
#[derive(Default)]
struct ScreenBufferInfo {
    size: Coord,
    cursor: Coord,
    attributes: u16,
    window: SmallRect,
    max_size: Coord,
}

extern "system" {
    fn GetStdHandle(which: Dword) -> Handle;
    fn WriteFile(h: Handle, buf: *const c_void, len: Dword, written: *mut Dword, overlapped: *mut c_void) -> Bool;
    fn ReadFile(h: Handle, buf: *mut c_void, len: Dword, read: *mut Dword, overlapped: *mut c_void) -> Bool;
    fn ReadConsoleW(h: Handle, buf: *mut c_void, units: Dword, read: *mut Dword, control: *mut c_void) -> Bool;
    fn GetConsoleMode(h: Handle, mode: *mut Dword) -> Bool;
    fn SetConsoleMode(h: Handle, mode: Dword) -> Bool;
    fn GetConsoleCP() -> c_uint;
    fn SetConsoleCP(cp: c_uint) -> Bool;
    fn GetConsoleOutputCP() -> c_uint;
    fn SetConsoleOutputCP(cp: c_uint) -> Bool;
    fn SetConsoleCtrlHandler(handler: *mut c_void, add: Bool) -> Bool;
    fn GetConsoleScreenBufferInfo(h: Handle, info: *mut ScreenBufferInfo) -> Bool;
    fn GetLastError() -> Dword;
    fn GetCurrentProcess() -> Handle;
    fn GetCurrentThread() -> Handle;
    fn DuplicateHandle(
        src_process: Handle,
        src: Handle,
        dst_process: Handle,
        dst: *mut Handle,
        access: Dword,
        inherit: Bool,
        options: Dword,
    ) -> Bool;
    fn CreateEventW(attrs: *mut c_void, manual_reset: Bool, initial: Bool, name: *const u16) -> Handle;
    fn SetEvent(h: Handle) -> Bool;
    fn WaitForSingleObject(h: Handle, ms: Dword) -> Dword;
    fn CancelSynchronousIo(thread: Handle) -> Bool;
    fn CloseHandle(h: Handle) -> Bool;
    fn Sleep(ms: Dword);
    fn ExitProcess(code: c_uint) -> !;
}

extern "C" {
    fn _get_osfhandle(fd: c_int) -> isize;
    fn _setmode(fd: c_int, mode: c_int) -> c_int;
    pub(super) fn g_win32_get_command_line() -> *mut *mut c_char;
}

fn usable(h: Handle) -> bool {
    !h.is_null() && h != INVALID_HANDLE_VALUE
}

/// The handle of C file descriptor fd (0, 1, 2), else the standard handle
/// which: GLib passes a child's pipes as C descriptors, so in a GUI program
/// such as this one GetStdHandle() alone may give none (stdin then seemed
/// to end at once: the remote command got EOF before its first line)
fn std_handle(fd: c_int, which: Dword) -> Handle {
    // SAFETY: plain CRT and Win32 queries
    unsafe {
        let h = _get_osfhandle(fd) as Handle;
        if h.is_null() || h == INVALID_HANDLE_VALUE || h as isize == -2 {
            return GetStdHandle(which);
        }
        h
    }
}

pub(super) fn write_fd_all(fd: c_int, buf: &[u8]) -> bool {
    let h = std_handle(fd, if fd == 2 { STD_ERROR_HANDLE } else { STD_OUTPUT_HANDLE });
    if !usable(h) {
        return false;
    }
    let mut p = buf;
    while !p.is_empty() {
        let chunk = p.len().min(RELAY_MAX_FRAME) as Dword;
        let mut w: Dword = 0;
        // SAFETY: p is a live buffer of at least chunk bytes
        if unsafe { WriteFile(h, p.as_ptr().cast(), chunk, &mut w, null_mut()) } == 0 || w == 0 {
            return false;
        }
        p = &p[w as usize..];
    }
    true
}

/// The text after "cannot write stdout": the Windows error
pub(super) fn error_note() -> String {
    // SAFETY: a plain query
    format!(" (err={})", unsafe { GetLastError() })
}

/// Whether stdin is a console, and the window's rows and columns
pub(super) fn get_winsize() -> (bool, c_int, c_int) {
    // SAFETY: console queries on the standard handles
    unsafe {
        let hin = std_handle(0, STD_INPUT_HANDLE);
        let mut mode: Dword = 0;
        if !usable(hin) || GetConsoleMode(hin, &mut mode) == 0 {
            return (false, 0, 0);
        }
        let hout = std_handle(1, STD_OUTPUT_HANDLE);
        let mut info = ScreenBufferInfo::default();
        if usable(hout) && GetConsoleScreenBufferInfo(hout, &mut info) != 0 {
            let w = &info.window;
            if w.right >= w.left && w.bottom >= w.top {
                return (true, (w.bottom - w.top + 1) as c_int, (w.right - w.left + 1) as c_int);
            }
        }
        (true, 0, 0)
    }
}

/// The console state to put back
#[derive(Default)]
struct WinConsoleState {
    has_in_mode: bool,
    saved_in_mode: Dword,
    has_out_mode: bool,
    saved_out_mode: Dword,
    has_in_cp: bool,
    saved_in_cp: c_uint,
    has_out_cp: bool,
    saved_out_cp: c_uint,
    ctrl_ignored: bool,
    saved_stdin_mode: c_int,
    saved_stdout_mode: c_int,
    saved_stderr_mode: c_int,
}

unsafe fn console_setup(use_tty: bool) -> WinConsoleState {
    let mut w = WinConsoleState {
        // Binary mode always (both pipes and ConPTY): text mode translates
        // \n to \r\n and stops reading at ^Z.
        saved_stdin_mode: _setmode(0, O_BINARY),
        saved_stdout_mode: _setmode(1, O_BINARY),
        saved_stderr_mode: _setmode(2, O_BINARY),
        ..Default::default()
    };
    if !use_tty {
        return w;
    }

    let hin = std_handle(0, STD_INPUT_HANDLE);
    if usable(hin) && GetConsoleMode(hin, &mut w.saved_in_mode) != 0 {
        let raw = (w.saved_in_mode | ENABLE_VIRTUAL_TERMINAL_INPUT)
            & !(ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT);
        if SetConsoleMode(hin, raw) != 0 {
            w.has_in_mode = true;
        }
        trace(
            format!(
                "relay helper: win console in 0x{:x} -> 0x{:x} (ok={})",
                w.saved_in_mode, raw, w.has_in_mode as c_int
            )
            .as_bytes(),
        );
    } else {
        trace(format!("relay helper: win tty stdin has no console (err={})", GetLastError()).as_bytes());
    }

    let hout = std_handle(1, STD_OUTPUT_HANDLE);
    if usable(hout) && GetConsoleMode(hout, &mut w.saved_out_mode) != 0 {
        let mut vt = w.saved_out_mode
            | ENABLE_PROCESSED_OUTPUT
            | ENABLE_VIRTUAL_TERMINAL_PROCESSING
            | DISABLE_NEWLINE_AUTO_RETURN;
        if SetConsoleMode(hout, vt) != 0 {
            w.has_out_mode = true;
        } else {
            vt = w.saved_out_mode | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING;
            if SetConsoleMode(hout, vt) != 0 {
                w.has_out_mode = true;
            }
        }
        trace(
            format!(
                "relay helper: win console out 0x{:x} -> 0x{:x} (ok={})",
                w.saved_out_mode, vt, w.has_out_mode as c_int
            )
            .as_bytes(),
        );
    } else {
        trace(format!("relay helper: win tty stdout has no console (err={})", GetLastError()).as_bytes());
    }

    let in_cp = GetConsoleCP();
    if in_cp != 0 && SetConsoleCP(CP_UTF8) != 0 {
        w.saved_in_cp = in_cp;
        w.has_in_cp = true;
    }
    let out_cp = GetConsoleOutputCP();
    if out_cp != 0 && SetConsoleOutputCP(CP_UTF8) != 0 {
        w.saved_out_cp = out_cp;
        w.has_out_cp = true;
    }
    trace(
        format!(
            "relay helper: win console cp in={}->{} out={}->{}",
            in_cp,
            GetConsoleCP(),
            out_cp,
            GetConsoleOutputCP()
        )
        .as_bytes(),
    );

    if w.has_in_mode && SetConsoleCtrlHandler(null_mut(), 1) != 0 {
        w.ctrl_ignored = true;
    }
    w
}

unsafe fn console_restore(w: &WinConsoleState) {
    if w.ctrl_ignored {
        SetConsoleCtrlHandler(null_mut(), 0);
    }
    if w.has_in_cp {
        SetConsoleCP(w.saved_in_cp);
    }
    if w.has_out_cp {
        SetConsoleOutputCP(w.saved_out_cp);
    }
    if w.has_in_mode {
        let hin = std_handle(0, STD_INPUT_HANDLE);
        if usable(hin) {
            SetConsoleMode(hin, w.saved_in_mode);
        }
    }
    if w.has_out_mode {
        let hout = std_handle(1, STD_OUTPUT_HANDLE);
        if usable(hout) {
            SetConsoleMode(hout, w.saved_out_mode);
        }
    }
    for (fd, mode) in [(0, w.saved_stdin_mode), (1, w.saved_stdout_mode), (2, w.saved_stderr_mode)] {
        if mode != -1 {
            _setmode(fd, mode);
        }
    }
}

/// The Windows part of HelperIo: the stdin thread's handle (for
/// CancelSynchronousIo) and two manual-reset events
pub(crate) struct WinIo {
    stdin_thread: Mutex<Handle>,
    stdin_done_event: AtomicPtr<c_void>,
    stop_event: AtomicPtr<c_void>,
}

impl Default for WinIo {
    fn default() -> Self {
        // SAFETY: unnamed events with default security
        unsafe {
            WinIo {
                stdin_thread: Mutex::new(null_mut()),
                stdin_done_event: AtomicPtr::new(CreateEventW(null_mut(), 1, 0, std::ptr::null())),
                stop_event: AtomicPtr::new(CreateEventW(null_mut(), 1, 0, std::ptr::null())),
            }
        }
    }
}

/// Polls the console size every 250 ms and sends a 'W' frame on a change
fn resize_thread(io: &HelperIo) {
    let (mut last_rows, mut last_cols) = (io.init_rows, io.init_cols);
    let mut first = true;
    while !io.stop.load(Ordering::SeqCst) {
        if !first {
            let stop_event = io.win.stop_event.load(Ordering::SeqCst);
            // SAFETY: the event lives until the thread is joined
            unsafe {
                if !stop_event.is_null() {
                    if WaitForSingleObject(stop_event, 250) == WAIT_OBJECT_0 {
                        break;
                    }
                } else {
                    Sleep(250);
                }
            }
            if io.stop.load(Ordering::SeqCst) {
                break;
            }
        }
        first = false;
        let (console, rows, cols) = get_winsize();
        if console && rows > 0 && cols > 0 && (rows != last_rows || cols != last_cols) {
            last_rows = rows;
            last_cols = cols;
            if !io.send_size(rows, cols) {
                break;
            }
        }
    }
}

/// Read the console as UTF-16 and give UTF-8 in out (CONSOLE_UNITS * 3
/// bytes at least): ReadFile() in the UTF-8 code page gives NUL bytes for
/// non-ASCII keys on many Windows versions (an accent typed in the terminal
/// would be lost). A high surrogate at the end waits in pending for its
/// pair. The byte count (0: nothing yet), None on error.
unsafe fn read_console_utf8(h: Handle, pending: &mut u16, out: &mut [u8]) -> Option<usize> {
    let mut w = [0u16; CONSOLE_UNITS + 1];
    let mut start = 0;
    if *pending != 0 {
        w[0] = *pending;
        start = 1;
        *pending = 0;
    }
    let mut n: Dword = 0;
    if ReadConsoleW(h, w[start..].as_mut_ptr().cast(), CONSOLE_UNITS as Dword, &mut n, null_mut()) == 0 {
        return None;
    }
    let mut units = start + n as usize;
    if units > 0 && (0xD800..=0xDBFF).contains(&w[units - 1]) {
        *pending = w[units - 1];
        units -= 1;
    }
    let mut len = 0;
    let mut i = 0;
    while i < units {
        let mut c = w[i] as u32;
        if (0xD800..=0xDBFF).contains(&c) && i + 1 < units && (0xDC00..=0xDFFF).contains(&w[i + 1]) {
            c = 0x10000 + ((c - 0xD800) << 10) + (w[i + 1] as u32 - 0xDC00);
            i += 1;
        } else if (0xD800..=0xDFFF).contains(&c) {
            c = 0xFFFD; // a lone surrogate
        }
        let ch = char::from_u32(c).unwrap_or('\u{FFFD}');
        len += ch.encode_utf8(&mut out[len..]).len();
        i += 1;
    }
    Some(len)
}

/// stdin -> 'I' frames ('E' at its end); a console read never ends it
fn stdin_thread(io: &HelperIo) {
    // SAFETY: Win32 calls on this thread's handles; the events live until
    // the thread is joined or the process exits
    unsafe {
        let mut dup: Handle = null_mut();
        DuplicateHandle(GetCurrentProcess(), GetCurrentThread(), GetCurrentProcess(), &mut dup, THREAD_TERMINATE, 0, 0);
        *io.win.stdin_thread.lock().unwrap_or_else(|e| e.into_inner()) = dup;

        let hin = std_handle(0, STD_INPUT_HANDLE);
        let mut cmode: Dword = 0;
        let is_console = usable(hin) && GetConsoleMode(hin, &mut cmode) != 0;
        let mut buf = vec![0u8; RELAY_MAX_FRAME];
        let mut pending = 0u16;
        let mut total = 0u64;
        while !io.stop.load(Ordering::SeqCst) {
            let mut nread: Dword = 0;
            let ok;
            if is_console {
                let got = read_console_utf8(hin, &mut pending, &mut buf);
                ok = got.is_some();
                nread = got.unwrap_or(0) as Dword;
            } else {
                ok = ReadFile(hin, buf.as_mut_ptr().cast(), buf.len() as Dword, &mut nread, null_mut()) != 0;
            }
            if io.stop.load(Ordering::SeqCst) {
                break;
            }
            if ok && nread > 0 {
                total += nread as u64;
                if !io.send_frame(b'I', &buf[..nread as usize]) {
                    break;
                }
            } else if ok && nread == 0 && is_console {
                // A console read can return 0 bytes on non-character events; never EOF
                continue;
            } else {
                // 109 (ERROR_BROKEN_PIPE): the normal end of a pipe
                trace(
                    format!(
                        "relay helper: stdin ended after {} bytes (error {})",
                        total,
                        if ok { 0 } else { GetLastError() }
                    )
                    .as_bytes(),
                );
                io.send_frame(b'E', &[]);
                break;
            }
        }

        let h = std::mem::replace(&mut *io.win.stdin_thread.lock().unwrap_or_else(|e| e.into_inner()), null_mut());
        let done = io.win.stdin_done_event.load(Ordering::SeqCst);
        if !done.is_null() {
            SetEvent(done);
        }
        if !h.is_null() {
            CloseHandle(h);
        }
    }
}

/// Binary stdio and the console set up, the stdin (and resize) threads and
/// the frames of pump, then everything put back. A stdin read that cannot
/// be cancelled ends the process here, with the exit status.
pub(super) fn run_io(io: HelperIo, pump: impl FnOnce() -> Outcome) -> Outcome {
    // The threads may outlive this function when the process exits from it:
    // io lives for the rest of the process
    let io: &'static HelperIo = Box::leak(Box::new(io));
    // SAFETY: console and event calls; the leaked io outlives every thread
    unsafe {
        let wcs = console_setup(io.use_tty);
        let resize_th = if io.use_tty {
            std::thread::Builder::new().name("relay-resize".into()).spawn(move || resize_thread(io)).ok()
        } else {
            None
        };
        let stdin_th = std::thread::Builder::new().name("relay-stdin".into()).spawn(move || stdin_thread(io)).ok();
        let o = pump();

        // Stop stdin thread cleanly
        io.stop.store(true, Ordering::SeqCst);
        let stop_event = io.win.stop_event.load(Ordering::SeqCst);
        if !stop_event.is_null() {
            SetEvent(stop_event);
        }
        let done_event = io.win.stdin_done_event.load(Ordering::SeqCst);
        let mut stdin_done = done_event.is_null();
        let mut tries = 0;
        while tries < 50 && !stdin_done {
            {
                let th = io.win.stdin_thread.lock().unwrap_or_else(|e| e.into_inner());
                if !th.is_null() {
                    CancelSynchronousIo(*th);
                }
            }
            stdin_done = WaitForSingleObject(done_event, 10) == WAIT_OBJECT_0;
            tries += 1;
        }
        if let Some(th) = resize_th {
            let _ = th.join();
        }
        console_restore(&wcs);
        if !stdin_done {
            // Its ReadFile() could not be cancelled: never wait for it (the
            // kernel or language server would seem to hang); the process
            // ends with its exit status, which ends the thread too.
            if !o.got_exit {
                print_err(b"connection lost");
            }
            ExitProcess(o.exit_code as c_uint);
        }
        if let Some(th) = stdin_th {
            let _ = th.join();
        }
        for e in [done_event, stop_event] {
            if !e.is_null() {
                CloseHandle(e);
            }
        }
        o
    }
}
