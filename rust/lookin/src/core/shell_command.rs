//! Running a shell command (Vim :! and !{motion}, Emacs M-! and M-|): its
//! output, or why it gave none.
#![forbid(unsafe_code)]

use crate::glib::{path_from_bytes, strip, until_nul};
use gtk4::gio::{Cancellable, IOErrorEnum, MemoryOutputStream, OutputStream, OutputStreamSpliceFlags, Subprocess};
use gtk4::glib::{Bytes, Error, MainContext, Priority};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// The window waits for the command: not for ever
const TIMEOUT: Duration = Duration::from_secs(10);

/// A command that ran to its end
pub struct Ran {
    pub out: Vec<u8>,
    /// Why it is a failure (None: it exited with 0)
    pub error: Option<Vec<u8>>,
}

/// What a pipe found writable takes without blocking (PIPE_BUF of Linux):
/// GLib writes the whole of a larger block at once, and waits for the
/// command to read it while nobody reads the command's output
const FEED_BLOCK: usize = 4096;

/// Write input to stdin block by block, then close it and count it out of
/// open; what the command does not read is no error
fn feed(stdin: OutputStream, input: Bytes, cancel: Cancellable, open: Rc<Cell<u32>>) {
    if input.is_empty() {
        let _ = stdin.close(None::<&Cancellable>); // the command sees the end
        open.set(open.get() - 1);
        return;
    }
    let block = Bytes::from_bytes(&input, ..input.len().min(FEED_BLOCK));
    stdin.clone().write_bytes_async(&block, Priority::DEFAULT, Some(&cancel.clone()), move |res| {
        let left = match res {
            Ok(n) => Bytes::from_bytes(&input, n as usize..),
            Err(_) => Bytes::from_static(b""),
        };
        feed(stdin, left, cancel, open);
    });
}

/// Give input to child and read its standard output and error until it ends.
/// Unlike g_subprocess_communicate(), a command that ends without reading
/// all its input (head, printf) is no error
fn exchange(child: &Subprocess, input: Option<&[u8]>, cancel: &Cancellable) -> Result<(Vec<u8>, Vec<u8>), Error> {
    let context = MainContext::new();
    let (out, err) = (MemoryOutputStream::new_resizable(), MemoryOutputStream::new_resizable());
    // The streams still open, the first error
    let (open, failed) = (Rc::new(Cell::new(0u32)), Rc::new(RefCell::new(None)));
    let run = context.with_thread_default(|| {
        for (from, to) in [(child.stdout_pipe(), &out), (child.stderr_pipe(), &err)] {
            let Some(from) = from else { continue };
            let (still, failed) = (open.clone(), failed.clone());
            open.set(open.get() + 1);
            let flags = OutputStreamSpliceFlags::CLOSE_SOURCE | OutputStreamSpliceFlags::CLOSE_TARGET;
            to.splice_async(&from, flags, Priority::DEFAULT, Some(cancel), move |res| {
                if let Err(e) = res {
                    failed.borrow_mut().get_or_insert(e);
                }
                still.set(still.get() - 1);
            });
        }
        if let (Some(stdin), Some(input)) = (child.stdin_pipe(), input) {
            open.set(open.get() + 1);
            feed(stdin, Bytes::from(input), cancel.clone(), open.clone());
        }
        while open.get() > 0 {
            context.iteration(true);
        }
    });
    run.map_err(|e| Error::new(IOErrorEnum::Failed, &e.message))?;
    if let Some(e) = failed.take() {
        return Err(e);
    }
    child.wait(Some(cancel))?;
    Ok((out.steal_as_bytes().to_vec(), err.steal_as_bytes().to_vec()))
}

/// Run command in the shell, in dir (None: the current folder), input on its
/// standard input (None: nothing). Err: it could not run, or was stopped
/// after TIMEOUT
pub fn shell_command(command: &[u8], dir: Option<&[u8]>, input: Option<&[u8]>) -> Result<Ran, Vec<u8>> {
    let (shell, flag) = if cfg!(windows) {
        // No /bin/sh: a POSIX sh on PATH (Git for Windows, MSYS2), else cmd
        match gtk4::glib::find_program_in_path("sh") {
            Some(sh) => (sh.into_os_string(), "-c"),
            None => (std::env::var_os("COMSPEC").unwrap_or_else(|| "cmd.exe".into()), "/c"),
        }
    } else {
        ("/bin/sh".into(), "-c")
    };
    let command = path_from_bytes(command).into_os_string();
    let mut flags = gtk4::gio::SubprocessFlags::STDOUT_PIPE | gtk4::gio::SubprocessFlags::STDERR_PIPE;
    if input.is_some() {
        flags |= gtk4::gio::SubprocessFlags::STDIN_PIPE;
    }
    let launcher = gtk4::gio::SubprocessLauncher::new(flags);
    if let Some(dir) = dir {
        launcher.set_cwd(path_from_bytes(dir));
    }
    let argv: [&std::ffi::OsStr; 3] = [&shell, flag.as_ref(), &command];
    let run = launcher.spawn(&argv).and_then(|child| {
        let (done, wait) = std::sync::mpsc::channel::<()>();
        let cancel = gtk4::gio::Cancellable::new();
        let watched = cancel.clone();
        std::thread::spawn(move || {
            if wait.recv_timeout(TIMEOUT) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                watched.cancel();
            }
        });
        let run = exchange(&child, input, &cancel);
        drop(done);
        if cancel.is_cancelled() {
            child.force_exit();
        }
        let (out, err) = run?;
        Ok((child, out, err))
    });
    let (child, out, err) = run.map_err(|err| {
        if err.matches(gtk4::gio::IOErrorEnum::Cancelled) {
            format!("Command stopped: not finished after {} seconds", TIMEOUT.as_secs()).into_bytes()
        } else {
            [b"Cannot execute shell: ", err.message().as_bytes()].concat()
        }
    })?;
    // The outputs as strings: up to a NUL
    let text = |b: Vec<u8>| until_nul(&b).to_vec();
    let (out, err) = (text(out), text(err));
    let failed = !child.has_exited() || child.exit_status() != 0;
    let error = failed.then(|| {
        if !err.is_empty() {
            strip(&err).split(|&c| c == b'\n').next().unwrap_or_default().to_vec()
        } else if child.has_exited() {
            format!("shell returned {}", child.exit_status()).into_bytes()
        } else if child.has_signaled() {
            format!("Child process killed by signal {}", child.term_sig()).into_bytes()
        } else {
            b"Child process exited abnormally".to_vec()
        }
    });
    Ok(Ran { out, error })
}

/// Output as text of a buffer: valid UTF-8, up to a NUL, without its last
/// line break
pub fn output_text(out: &[u8]) -> Vec<u8> {
    let out = until_nul(out);
    let out = if crate::glib::utf8_valid(out) { out.to_vec() } else { crate::glib::make_valid(out) };
    out.strip_suffix(b"\n").map(<[u8]>::to_vec).unwrap_or(out)
}

/// Lines of output shown at most
const SHOWN_LINES: usize = 20;

/// Output as a message: its first lines
pub fn output_shown(out: &[u8]) -> String {
    let text = String::from_utf8_lossy(&output_text(out)).into_owned();
    let lines: Vec<&str> = text.lines().collect();
    let mut shown = lines[..lines.len().min(SHOWN_LINES)].join("\n");
    if lines.len() > SHOWN_LINES {
        shown.push_str(&format!("\n({} more lines)", lines.len() - SHOWN_LINES));
    }
    shown
}
