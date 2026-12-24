//! Running a shell command (Vim :! and !{motion}, Emacs M-! and M-|): its
//! output, or why it gave none.
#![forbid(unsafe_code)]

use crate::glib::{path_from_bytes, strip, until_nul};
use gtk4::prelude::*;
use std::time::Duration;

/// The window waits for the command: not for ever
const TIMEOUT: Duration = Duration::from_secs(10);

/// A command that ran to its end
pub struct Ran {
    pub out: Vec<u8>,
    /// Why it is a failure (None: it exited with 0)
    pub error: Option<Vec<u8>>,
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
        let input = input.map(gtk4::glib::Bytes::from);
        let run = child.communicate(input.as_ref(), Some(&cancel));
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
    let text = |b: Option<gtk4::glib::Bytes>| b.map(|b| until_nul(&b).to_vec()).unwrap_or_default();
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
