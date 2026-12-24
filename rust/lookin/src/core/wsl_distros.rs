//! The WSL distributions of this computer (core/wsl_distros.rs)

use crate::glib::{self};
use std::ffi::{c_int, c_long};

/// bytes look like UTF-16LE: a byte order mark, or NULs in most odd places
fn looks_utf16le(b: &[u8]) -> bool {
    if b.starts_with(&[0xFF, 0xFE]) {
        return true;
    }
    let pairs = b.len() / 2;
    let zeros = b.chunks_exact(2).filter(|p| p[1] == 0).count();
    pairs > 0 && zeros * 4 >= pairs * 3
}

pub fn output_to_utf8(b: &[u8]) -> Vec<u8> {
    if b.is_empty() {
        return Vec::new();
    }
    let mut text = None;
    if looks_utf16le(b) {
        let skip = if b.starts_with(&[0xFF, 0xFE]) { 2 } else { 0 };
        let mut units: Vec<u16> = b[skip..].chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).collect();
        let n = units.len();
        units.push(0);
        // SAFETY: units holds n units; GLib returns a new string or NULL
        text = unsafe { glib::take(glib::g_utf16_to_utf8(units.as_ptr(), n as c_long, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut())) };
    }
    let text = text.unwrap_or_else(|| glib::make_valid(b));
    // NULs left (a broken UTF-16 tail) end the text; the "\r" of "\r\n" goes
    text.iter().take_while(|&&c| c != 0).filter(|&&c| c != b'\r').copied().collect()
}

/// A distribution listed by wsl.exe
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Distro {
    pub name: Vec<u8>,
    pub version: c_int,
    pub is_default: bool,
    pub running: bool,
}

pub fn parse(verbose: &[u8]) -> Vec<(Vec<u8>, c_int, bool)> {
    let mut out: Vec<Distro> = Vec::new();
    for line in verbose.split(|&c| c == b'\n') {
        let mut line = glib::strip(line);
        let mut is_default = false;
        if line.first() == Some(&b'*') {
            is_default = true;
            let start = line[1..].iter().position(|&c| !glib::is_space(c)).map_or(line.len(), |n| n + 1);
            line = &line[start..];
        }
        let words: Vec<&[u8]> = line.split(|&c| c == b' ' || c == b'\t').filter(|w| !w.is_empty()).collect();
        // A distribution: name, state (one or more words), version number;
        // the header's last word is not a number
        if words.len() < 3 {
            continue;
        }
        let (first, last) = (words[0], words[words.len() - 1]);
        if last.len() == 1 && last[0].is_ascii_digit() && !first.starts_with(b"docker-desktop") && !out.iter().any(|d| d.name == first) {
            out.push(Distro { name: first.to_vec(), version: (last[0] - b'0') as c_int, is_default, running: false });
        }
    }
    out.sort_by(|a, b| b.is_default.cmp(&a.is_default).then_with(|| glib::ascii_casecmp(&a.name, &b.name)));
    out.into_iter().map(|d| (d.name, d.version, d.is_default)).collect()
}

/// The folder of the files of the distribution name: \\\\wsl.localhost\\name\\
pub fn distro_path(name: &[u8]) -> Vec<u8> {
    [b"\\\\wsl.localhost\\", name, b"\\"].concat()
}

fn is_sep(c: u8) -> bool {
    c == b'\\' || c == b'/'
}

/// The length of the "\\host\share" start of path, its host and share
pub fn unc_root(path: &[u8]) -> Option<(usize, &[u8], &[u8])> {
    let at = |i: usize| path.get(i).copied().unwrap_or(0);
    if !is_sep(at(0)) || !is_sep(at(1)) || at(2) == 0 || is_sep(at(2)) {
        return None;
    }
    let he = 2 + path[2..].iter().position(|&c| is_sep(c)).unwrap_or(path.len() - 2);
    if at(he) == 0 || at(he + 1) == 0 || is_sep(at(he + 1)) {
        return None; // "\\host" alone: no share
    }
    let s = he + 1;
    let se = s + path[s..].iter().position(|&c| is_sep(c)).unwrap_or(path.len() - s);
    Some((se, &path[2..he], &path[s..se]))
}

/// The distribution whose files path is in (\\\\wsl.localhost\\name or
/// \\\\wsl$\\name), None for another path
pub fn distro_of_path(path: &[u8]) -> Option<&[u8]> {
    match unc_root(path) {
        Some((_, host, share)) if host.eq_ignore_ascii_case(b"wsl.localhost") || host.eq_ignore_ascii_case(b"wsl$") => Some(share),
        _ => None,
    }
}
