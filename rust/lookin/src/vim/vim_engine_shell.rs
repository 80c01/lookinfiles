//! Vim engine: shell commands (:!cmd, :[range]!cmd, the ! operator, :w !cmd,
//! :r !cmd)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_error::VimError;
use crate::core::shell_command::{output_shown, output_text, shell_command};
use crate::glib::until_nul;

impl VimEngine {
    fn expand_file_wildcards(&self, cmd: &[u8]) -> Result<Vec<u8>, VimError> {
        let fname = self.host_file_name();
        let mut s = Vec::new();
        let mut i = 0;
        let mut quote = None; // that of the shell around the place reached
        while i < cmd.len() {
            let c = cmd[i];
            match quote {
                None if c == b'"' || c == b'\'' => quote = Some(c),
                Some(q) if q == c => quote = None,
                _ => {}
            }
            if c == b'\\' && cmd.get(i + 1) == Some(&b'%') {
                s.push(b'%');
                i += 1;
            } else if c == b'\\' && quote != Some(b'\'') && cmd.get(i + 1).is_some_and(|n| b"\"'\\".contains(n)) {
                s.extend_from_slice(&cmd[i..i + 2]); // not a quote
                i += 1;
            } else if c == b'%' {
                match &fname {
                    Some(f) if !f.is_empty() => s.extend(shell_name(f, quote, cfg!(windows))),
                    _ => return Err("E499: Empty file name for '%'".into()),
                }
            } else {
                s.push(c);
            }
            i += 1;
        }
        Ok(s)
    }
}

/// A file name as the shell reads it back, whatever its characters: alone, or
/// inside the quotes that the command already has around it
fn shell_name(name: &[u8], quote: Option<u8>, windows: bool) -> Vec<u8> {
    let plain =
        |c: &u8| c.is_ascii_alphanumeric() || *c >= 128 || b"/._-+,:@=".contains(c) || (windows && b"\\~".contains(c));
    if name.iter().all(plain) {
        return name.to_vec();
    }
    let escaped = |special: &[u8], with: &[u8]| {
        let mut out = Vec::new();
        for &c in name {
            if special.contains(&c) {
                out.extend_from_slice(with);
            }
            out.push(c);
        }
        out
    };
    match quote {
        Some(b'"') if windows => escaped(b"$`", b"\\"),
        Some(b'"') => escaped(b"$`\"\\", b"\\"),
        Some(_) => escaped(b"'", b"'\\'"),
        None if windows => [b"\"", &escaped(b"$`", b"\\")[..], b"\""].concat(),
        None => [b"'", &escaped(b"'", b"'\\'")[..], b"'"].concat(),
    }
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

impl VimEngine {
    /// The output of a shell command that reads input; it stops after TIMEOUT.
    /// None: it did not run to its end, an error was shown. A command that fails
    /// shows its error too (e.beeped).
    pub fn run_shell(&self, arg: &[u8], input: Option<&[u8]>) -> Option<Vec<u8>> {
        // !! is the last command
        let mut arg = arg.to_vec();
        if arg.first() == Some(&b'!') {
            let last = self.shared.last_shell.borrow().clone();
            if last.is_empty() {
                self.message(true, b"E34: No previous command");
                return None;
            }
            arg.splice(..1, last);
        }
        if arg.is_empty() {
            self.message(true, b"E471: Argument required");
            return None;
        }
        *self.shared.last_shell.borrow_mut() = arg.clone();
        let cmd = match self.expand_file_wildcards(&arg) {
            Ok(c) => c,
            Err(err) => {
                self.message(true, err.message().as_bytes());
                return None;
            }
        };
        let dir =
            self.host_file_name().filter(|f| path_is_absolute(f)).map(|f| dirname(&f)).filter(|d| path_of(d).is_dir()); // not the folder of a remote file
        match shell_command(&cmd, dir.as_deref(), input) {
            Ok(ran) => {
                if let Some(error) = ran.error.filter(|e| !e.is_empty()) {
                    self.message(true, &error);
                }
                Some(ran.out)
            }
            Err(error) => {
                self.message(true, &error);
                None
            }
        }
    }

    fn show_output(&self, out: &[u8]) {
        self.message(false, output_shown(out).as_bytes());
    }

    /// The lines, each with its line break
    fn lines_input(&self, l1: i32, l2: i32) -> Vec<u8> {
        let mut s = Vec::new();
        for l in l1..=l2 {
            s.extend_from_slice(&self.line_text(l));
            s.push(b'\n');
        }
        s
    }

    /// :!cmd shows the output; :[range]!cmd replaces the lines with what the
    /// command makes of them (a command that fails leaves them)
    pub fn ex_filter(&self, cmd: &[u8], range: Option<(i32, i32)>) {
        let Some((l1, l2)) = range else {
            let beeped = self.beeped.replace(false);
            if let Some(out) = self.run_shell(cmd, None) {
                if !self.beeped.get() {
                    self.show_output(&out);
                }
            }
            self.beeped.set(self.beeped.get() || beeped);
            return;
        };
        let l1 = l1.max(0);
        let beeped = self.beeped.replace(false);
        let out = self.run_shell(cmd, Some(&self.lines_input(l1, l2)));
        let failed = self.beeped.get();
        self.beeped.set(failed || beeped);
        let Some(out) = out.filter(|_| !failed) else { return };
        if out.is_empty() {
            self.delete_lines(l1, l2, b'_' as u32, false);
        } else {
            let new = output_text(&out);
            let (mut a, mut b) = (self.iter_line(l1), self.iter_line(l2));
            b.line_end();
            if a.slice(&b) != new {
                self.delete(&mut a, &mut b);
                self.insert_text(&mut a, &new);
            }
        }
        self.set_cursor_line(l1.min(self.last_line()), true);
        if l2 - l1 >= 2 {
            self.message(false, format!("{} lines filtered", l2 - l1 + 1).as_bytes());
        }
    }

    /// :w !cmd: the lines go to the command, the text stays
    pub fn write_to_command(&self, cmd: &[u8], l1: i32, l2: i32) {
        let blank = cmd.iter().take_while(|&&c| c == b' ').count();
        let beeped = self.beeped.replace(false);
        let out = self.run_shell(&cmd[blank..], Some(&self.lines_input(l1, l2)));
        if let Some(out) = out.filter(|_| !self.beeped.get()) {
            self.show_output(&out);
        }
        self.beeped.set(self.beeped.get() || beeped);
    }
}
