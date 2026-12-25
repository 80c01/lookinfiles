//! Pseudo-terminal of the built-in terminal (terminal/vt_pty.rs): a POSIX
//! pty whose master is read in the main loop, or on Windows a pseudo
//! console (ConPTY) read by a thread.

#[cfg(windows)]
use crate::gettext::tr;
#[cfg(windows)]
use crate::glib::{self, cstr};
#[cfg(windows)]
use std::ffi::{c_char, c_void, CString};
use std::ffi::{c_int, CStr};
#[cfg(windows)]
use std::ptr::{null_mut, NonNull};

/// VtPtyOutputFunc
#[cfg(windows)]
pub type VtPtyOutputFunc = Option<unsafe extern "C" fn(*const c_char, usize, *mut c_void)>;

#[cfg(windows)]
use gtk4::glib::ffi::{G_SPAWN_ERROR_FAILED as SPAWN_ERROR_FAILED, G_SPAWN_ERROR_NOENT as SPAWN_ERROR_NOENT};

#[cfg(windows)]
extern "C" {
    fn g_spawn_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_find_program_in_path(program: *const c_char) -> *mut c_char;
}

/// Sets a GSpawnError of code to format (translated) applied to args
#[cfg(windows)]
unsafe fn spawn_error(error: *mut *mut c_void, code: c_int, format: &str, args: &[&[u8]]) {
    let format = glib::cstring(format.as_bytes());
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
        crate::glib::return_if_fail_warning("vt_pty_spawn", "argv != NULL && argv[0] != NULL");
        return false;
    }
    true
}

/// The error of an empty argv
fn no_program() -> gtk4::glib::Error {
    gtk4::glib::Error::new(gtk4::gio::IOErrorEnum::InvalidArgument, "no program")
}

// ---------------------------------------------------------------------------
// POSIX: pty master read in the main loop
// ---------------------------------------------------------------------------

#[cfg(unix)]
mod unix {
    use super::{argv_ok, GPid, PtyOutput};
    use crate::gettext::tr;
    use crate::glib;
    use gtk4::glib::{self as g, ControlFlow, IOCondition, SourceId};
    use nix::errno::Errno;
    use nix::fcntl::{fcntl, FcntlArg, FdFlag, OFlag};
    use nix::pty::{grantpt, posix_openpt, unlockpt, PtyMaster};
    use nix::sys::signal::{kill, Signal};
    use nix::unistd::{ForkResult, Pid};
    use std::cell::{Cell, RefCell};
    use std::ffi::{c_char, c_int, CStr, CString, OsString};
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::ptr::null;
    use std::rc::{Rc, Weak};

    /// GSpawnError (glib/gspawn.h): domain g_spawn_error_quark()
    #[derive(Clone, Copy)]
    struct SpawnError(c_int);

    impl g::error::ErrorDomain for SpawnError {
        fn domain() -> g::Quark {
            g::Quark::from_str("g-exec-error-quark")
        }
        fn code(self) -> i32 {
            self.0
        }
        fn from(code: i32) -> Option<Self> {
            Some(Self(code))
        }
    }

    /// A GSpawnError of code: format (translated) applied to args
    fn spawn_error(code: c_int, format: &str, args: &[&[u8]]) -> g::Error {
        let message = glib::printf_strs(format, args);
        g::Error::new(SpawnError(code), &String::from_utf8_lossy(&message))
    }

    /// What the read and write sources share with the Pty
    struct Shared {
        master: PtyMaster,
        read_source: Cell<Option<SourceId>>,
        write_source: Cell<Option<SourceId>>,
        unsent: RefCell<Vec<u8>>, // what the pty did not take yet
        output: RefCell<PtyOutput>,
        closed: Cell<bool>, // the Pty was dropped (maybe by output)
    }

    /// A program running in a pseudo-terminal, hung up and closed when dropped
    pub struct Pty {
        shared: Rc<Shared>,
        pid: Pid,
    }

    fn on_readable(weak: &Weak<Shared>) -> ControlFlow {
        let Some(s) = weak.upgrade() else { return ControlFlow::Break };
        let mut buf = [0u8; 16384];
        for _ in 0..8 {
            match nix::unistd::read(&s.master, &mut buf) {
                Ok(n) if n > 0 => {
                    (s.output.borrow_mut())(&buf[..n]);
                    if s.closed.get() {
                        return ControlFlow::Break; // its source is already removed
                    }
                    continue;
                }
                Err(Errno::EAGAIN | Errno::EINTR) => return ControlFlow::Continue,
                _ => {}
            }
            // EIO: the child and its descendants closed the terminal
            s.read_source.take();
            return ControlFlow::Break;
        }
        ControlFlow::Continue
    }

    fn flush_unsent(s: &Shared) {
        let mut unsent = s.unsent.borrow_mut();
        while !unsent.is_empty() {
            match nix::unistd::write(&s.master, &unsent) {
                Ok(n) if n > 0 => {
                    unsent.drain(..n);
                }
                Err(Errno::EINTR) => {}
                Err(Errno::EAGAIN) => return,
                _ => unsent.clear(), // terminal gone
            }
        }
    }

    fn on_writable(weak: &Weak<Shared>) -> ControlFlow {
        let Some(s) = weak.upgrade() else { return ControlFlow::Break };
        flush_unsent(&s);
        if !s.unsent.borrow().is_empty() {
            return ControlFlow::Continue;
        }
        s.write_source.take();
        ControlFlow::Break
    }

    nix::ioctl_write_ptr_bad!(tiocswinsz, libc::TIOCSWINSZ, libc::winsize);

    fn set_size(master: &PtyMaster, cols: c_int, rows: c_int) {
        let ws = libc::winsize {
            ws_row: rows.clamp(1, 65535) as u16,
            ws_col: cols.clamp(1, 65535) as u16,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: TIOCSWINSZ reads a winsize on an open pty
        let _ = unsafe { tiocswinsz(master.as_raw_fd(), &ws) };
    }

    /// The name of the slave side of master
    #[cfg(target_os = "linux")]
    fn slave_name(master: &PtyMaster) -> nix::Result<CString> {
        Ok(CString::new(nix::pty::ptsname_r(master)?).unwrap_or_default())
    }

    #[cfg(not(target_os = "linux"))]
    fn slave_name(master: &PtyMaster) -> nix::Result<CString> {
        // SAFETY: ptsname()'s static buffer is copied at once, on the main thread
        Ok(CString::new(unsafe { nix::pty::ptsname(master) }?).unwrap_or_default())
    }

    /// g_environ_setenv(env, name, value, TRUE)
    fn setenv(env: &mut Vec<OsString>, name: &str, value: &str) {
        let entry = OsString::from(format!("{name}={value}"));
        let prefix = [name.as_bytes(), b"="].concat();
        match env.iter_mut().find(|e| e.as_bytes().starts_with(&prefix)) {
            Some(e) => *e = entry,
            None => env.push(entry),
        }
    }

    /// In the child after fork(): async-signal-safe calls only, on what the
    /// parent prepared (NULL-terminated vectors)
    unsafe fn exec_child(
        slave: &CStr,
        cwd: *const c_char,
        program: &CStr,
        argv: &[*const c_char],
        env: &[*const c_char],
    ) -> ! {
        libc::setsid();
        let fd = libc::open(slave.as_ptr(), libc::O_RDWR);
        if fd < 0 {
            libc::_exit(127);
        }
        libc::ioctl(fd, libc::TIOCSCTTY, 0 as c_int);
        libc::dup2(fd, 0);
        libc::dup2(fd, 1);
        libc::dup2(fd, 2);
        if fd > 2 {
            libc::close(fd);
        }
        if !cwd.is_null() {
            libc::chdir(cwd); // on failure: stays in the current directory
        }
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
        libc::execve(program.as_ptr(), argv.as_ptr(), env.as_ptr());
        libc::_exit(127)
    }

    impl Pty {
        /// Run argv (the first in PATH with search_path) in a new pty of cols x
        /// rows, in cwd, with envv (None: this process's), output called with
        /// what it writes; the pty and the process, or GLib's error
        #[allow(clippy::too_many_arguments)]
        pub fn spawn(
            argv: &[&CStr],
            cwd: Option<&CStr>,
            envv: Option<&[&CStr]>,
            search_path: bool,
            cols: c_int,
            rows: c_int,
            output: PtyOutput,
        ) -> Result<(Pty, GPid), g::Error> {
            if !argv_ok(argv) {
                return Err(super::no_program());
            }
            let arg0 = argv[0].to_bytes();
            let program = if search_path && !arg0.contains(&b'/') {
                g::find_program_in_path(std::ffi::OsStr::from_bytes(arg0))
                    .and_then(|p| CString::new(p.into_os_string().into_vec()).ok())
            } else {
                Some(argv[0].to_owned())
            };
            let Some(program) = program else {
                return Err(spawn_error(g::ffi::G_SPAWN_ERROR_NOENT, &tr("%s: program not found"), &[arg0]));
            };
            let opened = posix_openpt(OFlag::O_RDWR | OFlag::O_NOCTTY).and_then(|m| {
                grantpt(&m)?;
                unlockpt(&m)?;
                let name = slave_name(&m)?;
                Ok((m, name))
            });
            let (master, slave) = match opened {
                Ok(pair) => pair,
                Err(e) => {
                    return Err(spawn_error(
                        g::ffi::G_SPAWN_ERROR_FAILED,
                        &tr("Cannot open a pseudo-terminal: %s"),
                        &[&glib::strerror(e as c_int)],
                    ));
                }
            };
            // Everything the child needs is prepared before fork()
            set_size(&master, cols, rows);
            let _ = fcntl(&master, FcntlArg::F_SETFD(FdFlag::FD_CLOEXEC));
            let mut env: Vec<OsString> = match envv {
                Some(e) => e.iter().map(|v| std::ffi::OsStr::from_bytes(v.to_bytes()).to_owned()).collect(),
                None => g::environ(),
            };
            setenv(&mut env, "TERM", "xterm-256color");
            setenv(&mut env, "COLORTERM", "truecolor");
            let env: Vec<CString> = env.into_iter().filter_map(|v| CString::new(v.into_vec()).ok()).collect();
            let env_p: Vec<*const c_char> = env.iter().map(|v| v.as_ptr()).chain([null()]).collect();
            let argv_p: Vec<*const c_char> = argv.iter().map(|v| v.as_ptr()).chain([null()]).collect();
            let cwd_p = cwd.map_or(null(), CStr::as_ptr);

            // SAFETY: the child only makes async-signal-safe calls on the
            // strings and vectors above, alive in its copy of the memory
            let child = match unsafe { nix::unistd::fork() } {
                Ok(ForkResult::Child) => unsafe { exec_child(&slave, cwd_p, &program, &argv_p, &env_p) },
                Ok(ForkResult::Parent { child }) => child,
                Err(e) => {
                    let format = tr("Cannot start %1$s: %2$s");
                    return Err(spawn_error(g::ffi::G_SPAWN_ERROR_FORK, &format, &[arg0, &glib::strerror(e as c_int)]));
                }
            };
            if let Ok(fl) = fcntl(&master, FcntlArg::F_GETFL) {
                let _ = fcntl(&master, FcntlArg::F_SETFL(OFlag::from_bits_retain(fl) | OFlag::O_NONBLOCK));
            }
            let fd = master.as_raw_fd();
            let shared = Rc::new(Shared {
                master,
                read_source: Cell::new(None),
                write_source: Cell::new(None),
                unsent: RefCell::new(Vec::new()),
                output: RefCell::new(output),
                closed: Cell::new(false),
            });
            let weak = Rc::downgrade(&shared);
            let id = g::unix_fd_add_local(fd, IOCondition::IN | IOCondition::HUP | IOCondition::ERR, move |_, _| {
                on_readable(&weak)
            });
            shared.read_source.set(Some(id));
            Ok((Pty { shared, pid: child }, child.as_raw()))
        }

        /// Send data to the program (kept until the pty takes it)
        pub fn write(&self, data: &[u8]) {
            if data.is_empty() {
                return;
            }
            let s = &self.shared;
            // (guint)len, as the C
            s.unsent.borrow_mut().extend_from_slice(&data[..data.len() as u32 as usize]);
            flush_unsent(s);
            if s.unsent.borrow().is_empty() {
                return;
            }
            match s.write_source.take() {
                Some(id) => s.write_source.set(Some(id)),
                None => {
                    let weak = Rc::downgrade(s);
                    let id =
                        g::unix_fd_add_local(s.master.as_raw_fd(), IOCondition::OUT, move |_, _| on_writable(&weak));
                    s.write_source.set(Some(id));
                }
            }
        }

        /// The terminal is now cols x rows
        pub fn resize(&self, cols: c_int, rows: c_int) {
            set_size(&self.shared.master, cols, rows); // the kernel sends SIGWINCH
        }
    }

    impl Drop for Pty {
        fn drop(&mut self) {
            let s = &self.shared;
            s.closed.set(true);
            if let Some(id) = s.read_source.take() {
                id.remove();
            }
            if let Some(id) = s.write_source.take() {
                id.remove();
            }
            let _ = kill(self.pid, Signal::SIGHUP);
            // the master is closed with the last reference to shared
        }
    }
}

#[cfg(unix)]
pub use unix::Pty;

/// GPid
#[cfg(unix)]
pub type GPid = c_int;
#[cfg(windows)]
pub type GPid = *mut c_void;

#[cfg(windows)]
#[path = "vt_pty_windows.rs"]
mod imp;

/// Release the process of Pty::spawn() once it ended or is left to end
/// (g_spawn_close_pid(): closes its handle on Windows, nothing on Unix)
pub fn close_pid(pid: GPid) {
    #[cfg(windows)]
    // SAFETY: a process handle of spawn(), closed once
    unsafe {
        gtk4::glib::ffi::g_spawn_close_pid(pid)
    }
    #[cfg(not(windows))]
    let _ = pid;
}

#[cfg(windows)]
pub use imp::VtPty;

/// What the program writes to the terminal, as it comes
pub type PtyOutput = Box<dyn FnMut(&[u8])>;

#[cfg(windows)]
/// A program running in a pseudo-terminal, hung up and closed when dropped
pub struct Pty {
    raw: NonNull<VtPty>,
    /// The output function the pty calls (Box::into_raw, freed on drop)
    output: *mut PtyOutput,
}

#[cfg(windows)]
/// The pty's output to its PtyOutput: user_data is the PtyOutput of the
/// Pty, alive while its sources are; data holds len bytes
unsafe extern "C" fn output_trampoline(data: *const c_char, len: usize, user_data: *mut c_void) {
    let f = &mut *user_data.cast::<PtyOutput>();
    f(if len == 0 { &[] } else { std::slice::from_raw_parts(data.cast(), len) });
}

#[cfg(windows)]
/// A NULL-terminated copy of a vector of strings
fn strv(items: &[&CStr]) -> Vec<*mut c_char> {
    items.iter().map(|s| s.as_ptr().cast_mut()).chain([null_mut()]).collect()
}

#[cfg(windows)]
impl Pty {
    /// Run argv (the first in PATH with search_path) in a new pty of cols x
    /// rows, in cwd, with envv (None: this process's), output called with
    /// what it writes; the pty and the process, or GLib's error
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        argv: &[&CStr],
        cwd: Option<&CStr>,
        envv: Option<&[&CStr]>,
        search_path: bool,
        cols: c_int,
        rows: c_int,
        output: PtyOutput,
    ) -> Result<(Pty, GPid), gtk4::glib::Error> {
        if !argv_ok(argv) {
            return Err(no_program());
        }
        let mut argv = strv(argv);
        let mut envv = envv.map(strv);
        let output = Box::into_raw(Box::new(output));
        let mut error: *mut gtk4::glib::ffi::GError = null_mut();
        // SAFETY: NULL-terminated vectors of the caller's strings, kept
        // while the call runs; output lives until the Pty is dropped
        unsafe {
            let mut pid: GPid = std::mem::zeroed(); // 0 or NULL: no process
            let raw = imp::spawn(
                argv.as_mut_ptr(),
                cwd.map_or(std::ptr::null(), CStr::as_ptr),
                envv.as_mut().map_or(null_mut(), |e| e.as_mut_ptr()),
                search_path,
                cols,
                rows,
                Some(output_trampoline),
                output.cast(),
                &mut pid,
                (&mut error as *mut *mut gtk4::glib::ffi::GError).cast(),
            );
            match NonNull::new(raw) {
                Some(raw) => Ok((Pty { raw, output }, pid)),
                None => {
                    drop(Box::from_raw(output));
                    Err(if error.is_null() {
                        gtk4::glib::Error::new(gtk4::gio::IOErrorEnum::Failed, "the terminal did not start")
                    } else {
                        gtk4::glib::translate::from_glib_full(error)
                    })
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

#[cfg(windows)]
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
