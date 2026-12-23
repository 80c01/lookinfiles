//! Vim engine: shell commands (:!cmd, :[range]!cmd, the ! operator, :w !cmd,
//! :r !cmd)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_engine_ops::delete_lines;
use super::vim_motion::line_end;
use crate::glib::{strip, until_nul};
use crate::vim_cat;
use gtk4::prelude::*;
use std::ffi::c_int;
use std::time::Duration;

/// The window waits for the command: not for ever
const TIMEOUT: Duration = Duration::from_secs(10);
/// Lines of output shown at most
const SHOWN_LINES: usize = 20;

fn expand_file_wildcards(e: &VimEngine, cmd: &[u8]) -> Result<Vec<u8>, Vec<u8>> {
    let fname = host_file_name(e);
    let mut s = Vec::new();
    let mut i = 0;
    while i < cmd.len() {
        let c = cmd[i];
        if c == b'\\' && cmd.get(i + 1) == Some(&b'%') {
            s.push(b'%');
            i += 1;
        } else if c == b'%' {
            match &fname {
                Some(f) if !f.is_empty() => s.extend_from_slice(f),
                _ => return Err(b"E499: Empty file name for '%'".to_vec()),
            }
        } else {
            s.push(c);
        }
        i += 1;
    }
    Ok(s)
}

/// A file path of bytes (as GLib takes them)
pub fn path_of(p: &[u8]) -> std::path::PathBuf {
    #[cfg(unix)]
    return std::path::PathBuf::from(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(until_nul(p)));
    #[cfg(not(unix))]
    return std::path::PathBuf::from(String::from_utf8_lossy(until_nul(p)).into_owned());
}

/// The bytes of a file path
pub fn path_bytes(p: &std::path::Path) -> Vec<u8> {
    #[cfg(unix)]
    return std::os::unix::ffi::OsStrExt::as_bytes(p.as_os_str()).to_vec();
    #[cfg(not(unix))]
    return p.to_string_lossy().as_bytes().to_vec();
}

pub fn path_is_absolute(p: &[u8]) -> bool {
    // g_path_is_absolute(): also a leading separator on Windows
    path_of(p).is_absolute() || p.first().is_some_and(|&c| c == b'/' || (cfg!(windows) && c == b'\\'))
}

pub fn dirname(p: &[u8]) -> Vec<u8> {
    let p = path_of(p);
    path_bytes(p.parent().unwrap_or(&p))
}

/// The output of a shell command that reads input; it stops after TIMEOUT.
/// None: it did not run to its end, an error was shown. A command that fails
/// shows its error too (e.beeped).
pub fn run_shell(e: &VimEngine, arg: &[u8], input: Option<&[u8]>) -> Option<Vec<u8>> {
    // !! is the last command
    let mut arg = arg.to_vec();
    if arg.first() == Some(&b'!') {
        let last = e.shared.last_shell.borrow().clone();
        if last.is_empty() {
            message(e, true, b"E34: No previous command");
            return None;
        }
        arg.splice(..1, last);
    }
    if arg.is_empty() {
        message(e, true, b"E471: Argument required");
        return None;
    }
    *e.shared.last_shell.borrow_mut() = arg.clone();
    let cmd = match expand_file_wildcards(e, &arg) {
        Ok(c) => c,
        Err(err) => {
            message(e, true, &err);
            return None;
        }
    };
    let dir = host_file_name(e).filter(|f| path_is_absolute(f)).map(|f| dirname(&f)).filter(|d| path_of(d).is_dir()); // not the folder of a remote file
    let (shell, flag) = if cfg!(windows) {
        // No /bin/sh: a POSIX sh on PATH (Git for Windows, MSYS2), else cmd
        match gtk4::glib::find_program_in_path("sh") {
            Some(sh) => (sh.into_os_string(), "-c"),
            None => (std::env::var_os("COMSPEC").unwrap_or_else(|| "cmd.exe".into()), "/c"),
        }
    } else {
        ("/bin/sh".into(), "-c")
    };
    // g_spawn_sync() as the C: the program searched in PATH, stdin the
    // input, else /dev/null, both outputs read, in the file's folder
    let cmd = crate::glib::path_from_bytes(&cmd).into_os_string();
    let mut flags = gtk4::gio::SubprocessFlags::STDOUT_PIPE | gtk4::gio::SubprocessFlags::STDERR_PIPE;
    if input.is_some() {
        flags |= gtk4::gio::SubprocessFlags::STDIN_PIPE;
    }
    let launcher = gtk4::gio::SubprocessLauncher::new(flags);
    if let Some(dir) = &dir {
        launcher.set_cwd(crate::glib::path_from_bytes(dir));
    }
    let argv: [&std::ffi::OsStr; 3] = [&shell, flag.as_ref(), &cmd];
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
    let (child, out, err_out) = match run {
        Ok(r) => r,
        Err(err) if err.matches(gtk4::gio::IOErrorEnum::Cancelled) => {
            message(e, true, format!("Command stopped: not finished after {} seconds", TIMEOUT.as_secs()).as_bytes());
            return None;
        }
        Err(err) => {
            message(e, true, &vim_cat!(b"Cannot execute shell: ", err.message().as_bytes()));
            return None;
        }
    };
    // The outputs as strings: up to a NUL, as g_spawn_sync() gave them
    let text = |b: Option<gtk4::glib::Bytes>| b.map(|b| until_nul(&b).to_vec());
    let (out, err_out) = (text(out), text(err_out));
    // g_spawn_check_wait_status(): a failure unless it exited with 0
    let failed = !child.has_exited() || child.exit_status() != 0;
    if failed {
        match &err_out {
            Some(eo) if !eo.is_empty() => {
                let trimmed = strip(eo);
                if !trimmed.is_empty() {
                    let first = trimmed.split(|&c| c == b'\n').next().unwrap_or_default();
                    message(e, true, first);
                }
            }
            _ => {
                if child.has_exited() {
                    message(e, true, &vim_cat!(b"shell returned ", child.exit_status().to_string()));
                } else if child.has_signaled() {
                    message(e, true, format!("Child process killed by signal {}", child.term_sig()).as_bytes());
                } else {
                    message(e, true, b"Child process exited abnormally");
                }
            }
        }
    }
    Some(out.unwrap_or_default())
}

/// Output as text of the buffer: valid UTF-8, up to a NUL, without its last
/// line break
fn output_text(out: &[u8]) -> Vec<u8> {
    let out = until_nul(out);
    let out = if crate::glib::utf8_valid(out) { out.to_vec() } else { crate::glib::make_valid(out) };
    out.strip_suffix(b"\n").map(<[u8]>::to_vec).unwrap_or(out)
}

fn show_output(e: &VimEngine, out: &[u8]) {
    let text = String::from_utf8_lossy(&output_text(out)).into_owned();
    let lines: Vec<&str> = text.lines().collect();
    let mut shown = lines[..lines.len().min(SHOWN_LINES)].join("\n");
    if lines.len() > SHOWN_LINES {
        shown.push_str(&format!("\n({} more lines)", lines.len() - SHOWN_LINES));
    }
    message(e, false, shown.as_bytes());
}

/// The lines, each with its line break
fn lines_input(e: &VimEngine, l1: c_int, l2: c_int) -> Vec<u8> {
    let mut s = Vec::new();
    for l in l1..=l2 {
        s.extend_from_slice(&line_text(e, l));
        s.push(b'\n');
    }
    s
}

/// :!cmd shows the output; :[range]!cmd replaces the lines with what the
/// command makes of them (a command that fails leaves them)
pub fn ex_filter(e: &VimEngine, cmd: &[u8], range: Option<(c_int, c_int)>) {
    let Some((l1, l2)) = range else {
        let beeped = e.beeped.replace(false);
        if let Some(out) = run_shell(e, cmd, None) {
            if !e.beeped.get() {
                show_output(e, &out);
            }
        }
        e.beeped.set(e.beeped.get() || beeped);
        return;
    };
    let l1 = l1.max(0);
    let beeped = e.beeped.replace(false);
    let out = run_shell(e, cmd, Some(&lines_input(e, l1, l2)));
    let failed = e.beeped.get();
    e.beeped.set(failed || beeped);
    let Some(out) = out.filter(|_| !failed) else { return };
    if out.is_empty() {
        delete_lines(e, l1, l2, b'_' as u32, false);
    } else {
        let new = output_text(&out);
        let (mut a, mut b) = (iter_line(e, l1), iter_line(e, l2));
        line_end(&mut b);
        if a.slice(&b) != new {
            delete(e, &mut a, &mut b);
            insert_text(e, &mut a, &new);
        }
    }
    set_cursor_line(e, l1.min(last_line(e)), true);
    if l2 - l1 >= 2 {
        message(e, false, format!("{} lines filtered", l2 - l1 + 1).as_bytes());
    }
}

/// :w !cmd: the lines go to the command, the text stays
pub fn write_to_command(e: &VimEngine, cmd: &[u8], l1: c_int, l2: c_int) {
    let blank = cmd.iter().take_while(|&&c| c == b' ').count();
    let beeped = e.beeped.replace(false);
    let out = run_shell(e, &cmd[blank..], Some(&lines_input(e, l1, l2)));
    if let Some(out) = out.filter(|_| !e.beeped.get()) {
        show_output(e, &out);
    }
    e.beeped.set(e.beeped.get() || beeped);
}
