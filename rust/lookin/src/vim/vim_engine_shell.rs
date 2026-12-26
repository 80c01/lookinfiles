//! Vim engine: shell commands (:!cmd, :[range]!cmd, the ! operator, :w !cmd,
//! :r !cmd)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_engine_ops::delete_lines;
use super::vim_error::VimError;
use super::vim_motion::line_end;
use crate::core::shell_command::{output_shown, output_text, shell_command};
use crate::glib::until_nul;

fn expand_file_wildcards(e: &VimEngine, cmd: &[u8]) -> Result<Vec<u8>, VimError> {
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
                _ => return Err("E499: Empty file name for '%'".into()),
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
            message(e, true, err.message().as_bytes());
            return None;
        }
    };
    let dir = host_file_name(e).filter(|f| path_is_absolute(f)).map(|f| dirname(&f)).filter(|d| path_of(d).is_dir()); // not the folder of a remote file
    match shell_command(&cmd, dir.as_deref(), input) {
        Ok(ran) => {
            if let Some(error) = ran.error.filter(|e| !e.is_empty()) {
                message(e, true, &error);
            }
            Some(ran.out)
        }
        Err(error) => {
            message(e, true, &error);
            None
        }
    }
}

fn show_output(e: &VimEngine, out: &[u8]) {
    message(e, false, output_shown(out).as_bytes());
}

/// The lines, each with its line break
fn lines_input(e: &VimEngine, l1: i32, l2: i32) -> Vec<u8> {
    let mut s = Vec::new();
    for l in l1..=l2 {
        s.extend_from_slice(&line_text(e, l));
        s.push(b'\n');
    }
    s
}

/// :!cmd shows the output; :[range]!cmd replaces the lines with what the
/// command makes of them (a command that fails leaves them)
pub fn ex_filter(e: &VimEngine, cmd: &[u8], range: Option<(i32, i32)>) {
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
pub fn write_to_command(e: &VimEngine, cmd: &[u8], l1: i32, l2: i32) {
    let blank = cmd.iter().take_while(|&&c| c == b' ').count();
    let beeped = e.beeped.replace(false);
    let out = run_shell(e, &cmd[blank..], Some(&lines_input(e, l1, l2)));
    if let Some(out) = out.filter(|_| !e.beeped.get()) {
        show_output(e, &out);
    }
    e.beeped.set(e.beeped.get() || beeped);
}
