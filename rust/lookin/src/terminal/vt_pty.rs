//! Pseudo-terminal of the built-in terminal (terminal/vt_pty.rs): a POSIX
//! pty whose master is read in the main loop, or on Windows a pseudo
//! console (ConPTY) read by a thread.

use crate::gettext::tr;
use crate::glib::{self, cstr, Gboolean};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::{null_mut, NonNull};

/// VtPtyOutputFunc
pub type VtPtyOutputFunc = Option<unsafe extern "C" fn(*const c_char, usize, *mut c_void)>;

#[cfg(unix)]
use gtk4::glib::ffi::G_SPAWN_ERROR_FORK as SPAWN_ERROR_FORK;
use gtk4::glib::ffi::{G_SPAWN_ERROR_FAILED as SPAWN_ERROR_FAILED, G_SPAWN_ERROR_NOENT as SPAWN_ERROR_NOENT};

extern "C" {
    fn g_spawn_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_find_program_in_path(program: *const c_char) -> *mut c_char;
}

/// Sets a GSpawnError of code to format (translated) applied to args
unsafe fn spawn_error(error: *mut *mut c_void, code: c_int, format: &CString, args: &[&[u8]]) {
    let args: Vec<CString> = args.iter().map(|a| glib::cstring(a)).collect();
    let message = match args.as_slice() {
        [a] => glib::g_strdup_printf(format.as_ptr(), a.as_ptr()),
        [a, b] => glib::g_strdup_printf(format.as_ptr(), a.as_ptr(), b.as_ptr()),
        _ => glib::g_strdup_printf(c"%s".as_ptr(), format.as_ptr()),
    };
    g_set_error_literal(error, g_spawn_error_quark(), code, message);
    glib::g_free(message.cast());
}

/// g_return_val_if_fail(argv != NULL && argv[0] != NULL, NULL)
fn argv_ok(argv: &[&CStr]) -> bool {
    if argv.is_empty() {
        glib::return_if_fail_warning(c"vt_pty_spawn", c"argv != NULL && argv[0] != NULL");
        return false;
    }
    true
}

// ---------------------------------------------------------------------------
// POSIX: pty master read in the main loop
// ---------------------------------------------------------------------------

#[cfg(unix)]
mod sys {
    use std::ffi::{c_char, c_int, c_ulong, c_void};

    pub const O_RDWR: c_int = 2;
    #[cfg(target_os = "linux")]
    pub const O_NOCTTY: c_int = 0o400;
    #[cfg(target_os = "macos")]
    pub const O_NOCTTY: c_int = 0x20000;
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    pub const O_NOCTTY: c_int = 0x8000; // FreeBSD
    pub const F_SETFD: c_int = 2;
    pub const FD_CLOEXEC: c_int = 1;
    pub const SIGHUP: c_int = 1;
    pub const SIGPIPE: c_int = 13;
    pub const SIG_DFL: usize = 0;
    #[cfg(target_os = "linux")]
    pub const TIOCSWINSZ: c_ulong = 0x5414;
    #[cfg(target_os = "linux")]
    pub const TIOCSCTTY: c_ulong = 0x540E;
    #[cfg(not(target_os = "linux"))]
    pub const TIOCSWINSZ: c_ulong = 0x8008_7467;
    #[cfg(not(target_os = "linux"))]
    pub const TIOCSCTTY: c_ulong = 0x2000_7461;

    /// struct winsize
    #[repr(C)]
    pub struct Winsize {
        pub ws_row: u16,
        pub ws_col: u16,
        pub ws_xpixel: u16,
        pub ws_ypixel: u16,
    }

    extern "C" {
        pub fn posix_openpt(flags: c_int) -> c_int;
        pub fn grantpt(fd: c_int) -> c_int;
        pub fn unlockpt(fd: c_int) -> c_int;
        pub fn ptsname(fd: c_int) -> *mut c_char;
        pub fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
        pub fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
        pub fn fork() -> c_int;
        pub fn setsid() -> c_int;
        pub fn open(path: *const c_char, flags: c_int, ...) -> c_int;
        pub fn dup2(old: c_int, new: c_int) -> c_int;
        pub fn close(fd: c_int) -> c_int;
        pub fn chdir(path: *const c_char) -> c_int;
        pub fn signal(sig: c_int, handler: usize) -> usize;
        pub fn execve(path: *const c_char, argv: *const *mut c_char, envp: *const *mut c_char) -> c_int;
        pub fn _exit(status: c_int) -> !;
        pub fn read(fd: c_int, buf: *mut c_void, count: usize) -> isize;
        pub fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
        pub fn kill(pid: c_int, sig: c_int) -> c_int;
    }
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::ffi::CStr;
    use std::io::ErrorKind;

    type FdFunc = unsafe extern "C" fn(c_int, c_int, *mut c_void) -> Gboolean;

    extern "C" {
        fn g_unix_fd_add(fd: c_int, condition: c_int, function: FdFunc, data: *mut c_void) -> u32;
        fn g_unix_set_fd_nonblocking(fd: c_int, nonblock: Gboolean, error: *mut *mut c_void) -> Gboolean;
        fn g_source_remove(tag: u32) -> Gboolean;
        fn g_get_environ() -> *mut *mut c_char;
        fn g_strdupv(v: *const *mut c_char) -> *mut *mut c_char;
        fn g_environ_setenv(envp: *mut *mut c_char, variable: *const c_char, value: *const c_char, overwrite: Gboolean) -> *mut *mut c_char;
        fn g_strerror(errnum: c_int) -> *const c_char;
    }

    // GIOCondition
    const G_IO_IN: c_int = gtk4::glib::ffi::G_IO_IN as c_int;
    const G_IO_OUT: c_int = gtk4::glib::ffi::G_IO_OUT as c_int;
    const G_IO_ERR: c_int = gtk4::glib::ffi::G_IO_ERR as c_int;
    const G_IO_HUP: c_int = gtk4::glib::ffi::G_IO_HUP as c_int;

    /// VtPty (opaque to C)
    pub struct VtPty {
        master: c_int,
        pid: c_int,
        read_source: u32,
        write_source: u32,
        unsent: Vec<u8>, // what the pty did not take yet
        output_func: VtPtyOutputFunc,
        user_data: *mut c_void,
    }

    fn last_error() -> std::io::Error {
        std::io::Error::last_os_error()
    }

    unsafe extern "C" fn on_readable(fd: c_int, _cond: c_int, data: *mut c_void) -> Gboolean {
        let pty = data.cast::<VtPty>();
        let mut buf = [0u8; 16384];
        for _ in 0..8 {
            let n = sys::read(fd, buf.as_mut_ptr().cast(), buf.len());
            if n > 0 {
                if let Some(f) = (*pty).output_func {
                    f(buf.as_ptr().cast(), n as usize, (*pty).user_data);
                }
                continue;
            }
            if n < 0 && matches!(last_error().kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) {
                return 1; // G_SOURCE_CONTINUE
            }
            // EIO: the child and its descendants closed the terminal
            (*pty).read_source = 0;
            return 0;
        }
        1
    }

    unsafe fn flush_unsent(pty: *mut VtPty) {
        while !(*pty).unsent.is_empty() {
            let n = sys::write((*pty).master, (*pty).unsent.as_ptr().cast(), (*pty).unsent.len());
            if n > 0 {
                (*pty).unsent.drain(..n as usize);
                continue;
            }
            let kind = last_error().kind();
            if n < 0 && kind == ErrorKind::Interrupted {
                continue;
            } else if n < 0 && kind == ErrorKind::WouldBlock {
                return;
            } else {
                (*pty).unsent.clear(); // terminal gone
            }
        }
    }

    unsafe extern "C" fn on_writable(_fd: c_int, _cond: c_int, data: *mut c_void) -> Gboolean {
        let pty = data.cast::<VtPty>();
        flush_unsent(pty);
        if !(*pty).unsent.is_empty() {
            return 1;
        }
        (*pty).write_source = 0;
        0
    }

    unsafe fn set_size(fd: c_int, cols: c_int, rows: c_int) {
        let ws = sys::Winsize { ws_row: rows.clamp(1, 65535) as u16, ws_col: cols.clamp(1, 65535) as u16, ws_xpixel: 0, ws_ypixel: 0 };
        sys::ioctl(fd, sys::TIOCSWINSZ, &ws as *const sys::Winsize);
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
        pid: *mut c_int,
        error: *mut *mut c_void,
    ) -> *mut VtPty {
        let arg0 = cstr(*argv).unwrap_or_default();
        let program =
            if search_path && !arg0.contains(&b'/') { g_find_program_in_path(*argv) } else { glib::strdup(arg0) };
        if program.is_null() {
            spawn_error(error, SPAWN_ERROR_NOENT, &tr("%s: program not found"), &[arg0]);
            return null_mut();
        }
        let master = sys::posix_openpt(sys::O_RDWR | sys::O_NOCTTY);
        let slave_name =
            if master >= 0 && sys::grantpt(master) == 0 && sys::unlockpt(master) == 0 { sys::ptsname(master) } else { null_mut() };
        if slave_name.is_null() {
            let errno = last_error().raw_os_error().unwrap_or(0);
            spawn_error(error, SPAWN_ERROR_FAILED, &tr("Cannot open a pseudo-terminal: %s"), &[cstr(g_strerror(errno)).unwrap_or_default()]);
            if master >= 0 {
                sys::close(master);
            }
            glib::g_free(program.cast());
            return null_mut();
        }
        // Everything the child needs is prepared before fork()
        let slave = CStr::from_ptr(slave_name).to_owned();
        set_size(master, cols, rows);
        sys::fcntl(master, sys::F_SETFD, sys::FD_CLOEXEC);
        let mut env = if envv.is_null() { g_get_environ() } else { g_strdupv(envv) };
        env = g_environ_setenv(env, c"TERM".as_ptr(), c"xterm-256color".as_ptr(), 1);
        env = g_environ_setenv(env, c"COLORTERM".as_ptr(), c"truecolor".as_ptr(), 1);

        let child = sys::fork();
        if child == 0 {
            // Async-signal-safe calls only
            sys::setsid();
            let fd = sys::open(slave.as_ptr(), sys::O_RDWR);
            if fd < 0 {
                sys::_exit(127);
            }
            sys::ioctl(fd, sys::TIOCSCTTY, 0 as c_int);
            sys::dup2(fd, 0);
            sys::dup2(fd, 1);
            sys::dup2(fd, 2);
            if fd > 2 {
                sys::close(fd);
            }
            if !cwd.is_null() {
                sys::chdir(cwd); // on failure: stays in the current directory
            }
            sys::signal(sys::SIGPIPE, sys::SIG_DFL);
            sys::execve(program, argv, env);
            sys::_exit(127);
        }
        let fork_errno = last_error().raw_os_error().unwrap_or(0);
        glib::g_free(program.cast());
        glib::g_strfreev_notify(env.cast());
        if child < 0 {
            spawn_error(error, SPAWN_ERROR_FORK, &tr("Cannot start %1$s: %2$s"), &[arg0, cstr(g_strerror(fork_errno)).unwrap_or_default()]);
            sys::close(master);
            return null_mut();
        }
        g_unix_set_fd_nonblocking(master, 1, null_mut());
        let pty = Box::into_raw(Box::new(VtPty {
            master,
            pid: child,
            read_source: 0,
            write_source: 0,
            unsent: Vec::new(),
            output_func: output,
            user_data,
        }));
        (*pty).read_source = g_unix_fd_add(master, G_IO_IN | G_IO_HUP | G_IO_ERR, on_readable, pty.cast());
        if !pid.is_null() {
            *pid = child;
        }
        pty
    }

    pub unsafe fn write(pty: *mut VtPty, data: *const c_char, len: usize) {
        if pty.is_null() || len == 0 {
            return;
        }
        // (guint)len, as the C
        let len = len as u32 as usize;
        (*pty).unsent.extend_from_slice(std::slice::from_raw_parts(data.cast::<u8>(), len));
        flush_unsent(pty);
        if !(*pty).unsent.is_empty() && (*pty).write_source == 0 {
            (*pty).write_source = g_unix_fd_add((*pty).master, G_IO_OUT, on_writable, pty.cast());
        }
    }

    pub unsafe fn resize(pty: *mut VtPty, cols: c_int, rows: c_int) {
        if !pty.is_null() {
            set_size((*pty).master, cols, rows); // the kernel sends SIGWINCH
        }
    }

    pub unsafe fn free(pty: *mut VtPty) {
        if pty.is_null() {
            return;
        }
        let pty = Box::from_raw(pty);
        if pty.read_source != 0 {
            g_source_remove(pty.read_source);
        }
        if pty.write_source != 0 {
            g_source_remove(pty.write_source);
        }
        sys::kill(pty.pid, sys::SIGHUP);
        sys::close(pty.master);
    }
}

/// GPid
#[cfg(unix)]
pub type GPid = c_int;
#[cfg(windows)]
pub type GPid = *mut c_void;

#[cfg(windows)]
#[path = "vt_pty_windows.rs"]
mod imp;

pub use imp::VtPty;

/// What the program writes to the terminal, as it comes
pub type PtyOutput = Box<dyn FnMut(&[u8])>;

/// A program running in a pseudo-terminal, hung up and closed when dropped
pub struct Pty {
    raw: NonNull<VtPty>,
    /// The output function the pty calls (Box::into_raw, freed on drop)
    output: *mut PtyOutput,
}

/// The pty's output to its PtyOutput: user_data is the PtyOutput of the
/// Pty, alive while its sources are; data holds len bytes
unsafe extern "C" fn output_trampoline(data: *const c_char, len: usize, user_data: *mut c_void) {
    let f = &mut *user_data.cast::<PtyOutput>();
    f(if len == 0 { &[] } else { std::slice::from_raw_parts(data.cast(), len) });
}

/// A NULL-terminated copy of a vector of strings
fn strv(items: &[&CStr]) -> Vec<*mut c_char> {
    items.iter().map(|s| s.as_ptr().cast_mut()).chain([null_mut()]).collect()
}

impl Pty {
    /// Run argv (the first in PATH with search_path) in a new pty of cols x
    /// rows, in cwd, with envv (None: this process's), output called with
    /// what it writes; the pty and the process, or GLib's error (None: no
    /// detail)
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(argv: &[&CStr], cwd: Option<&CStr>, envv: Option<&[&CStr]>, search_path: bool, cols: c_int,
                 rows: c_int, output: PtyOutput) -> Result<(Pty, GPid), Option<gtk4::glib::Error>> {
        if !argv_ok(argv) {
            return Err(None);
        }
        let mut argv = strv(argv);
        let mut envv = envv.map(strv);
        let output = Box::into_raw(Box::new(output));
        let mut error: *mut gtk4::glib::ffi::GError = null_mut();
        // SAFETY: NULL-terminated vectors of the caller's strings, kept
        // while the call runs; output lives until the Pty is dropped
        unsafe {
            let mut pid: GPid = std::mem::zeroed(); // 0 or NULL: no process
            let raw = imp::spawn(argv.as_mut_ptr(), cwd.map_or(std::ptr::null(), CStr::as_ptr),
                                 envv.as_mut().map_or(null_mut(), |e| e.as_mut_ptr()), search_path, cols, rows,
                                 Some(output_trampoline), output.cast(), &mut pid,
                                 (&mut error as *mut *mut gtk4::glib::ffi::GError).cast());
            match NonNull::new(raw) {
                Some(raw) => Ok((Pty { raw, output }, pid)),
                None => {
                    drop(Box::from_raw(output));
                    Err((!error.is_null()).then(|| gtk4::glib::translate::from_glib_full(error)))
                }
            }
        }
    }

    /// Send data to the program (kept until the pty takes it)
    pub fn write(&self, data: &[u8]) {
        // SAFETY: a live pty; data holds data.len() bytes
        unsafe { imp::write(self.raw.as_ptr(), data.as_ptr().cast(), data.len()) }
    }

    /// The terminal is now cols x rows
    pub fn resize(&self, cols: c_int, rows: c_int) {
        // SAFETY: a live pty
        unsafe { imp::resize(self.raw.as_ptr(), cols, rows) }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        // SAFETY: the pty and output function of spawn(), freed once (the
        // pty's sources first, then the function they called)
        unsafe {
            imp::free(self.raw.as_ptr());
            drop(Box::from_raw(self.output));
        }
    }
}
