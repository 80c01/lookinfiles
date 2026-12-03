//! The WSL distributions of this computer (src/core/wsl_distros.h)

use crate::glib::{self, cstr, strdup, Gboolean, GPtrArray};
use std::ffi::{c_char, c_int, c_long, c_void};

/// WslDistro: allocated with g_malloc0, freed by wsl_distro_free()
#[repr(C)]
pub struct WslDistro {
    pub name: *mut c_char,
    pub version: c_int,
    pub is_default: Gboolean,
    pub running: Gboolean,
}

/// # Safety
/// `data` is NULL or a WslDistro of this module.
#[no_mangle]
pub unsafe extern "C" fn wsl_distro_free(data: *mut c_void) {
    let d = data as *mut WslDistro;
    if !d.is_null() {
        glib::g_free((*d).name.cast());
        glib::g_free(d.cast());
    }
}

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

struct Distro {
    name: Vec<u8>,
    version: c_int,
    is_default: bool,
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
            out.push(Distro { name: first.to_vec(), version: (last[0] - b'0') as c_int, is_default });
        }
    }
    out.sort_by(|a, b| b.is_default.cmp(&a.is_default).then_with(|| glib::ascii_casecmp(&a.name, &b.name)));
    out.into_iter().map(|d| (d.name, d.version, d.is_default)).collect()
}

/// # Safety
/// `bytes` is NULL or holds len bytes.
#[no_mangle]
pub unsafe extern "C" fn wsl_output_to_utf8(bytes: *const c_char, len: usize) -> *mut c_char {
    if bytes.is_null() || len == 0 {
        return strdup(b"");
    }
    strdup(&output_to_utf8(std::slice::from_raw_parts(bytes.cast(), len)))
}

/// # Safety
/// `verbose` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn wsl_distros_parse(verbose: *const c_char) -> *mut GPtrArray {
    let items: Vec<*mut WslDistro> = parse(cstr(verbose).unwrap_or_default())
        .into_iter()
        .map(|(name, version, is_default)| {
            let d = glib::g_malloc0(std::mem::size_of::<WslDistro>()) as *mut WslDistro;
            *d = WslDistro { name: strdup(&name), version, is_default: is_default as Gboolean, running: 0 };
            d
        })
        .collect();
    glib::ptr_array_from(&items, wsl_distro_free)
}

unsafe fn find(distros: *mut GPtrArray, name: &[u8]) -> *mut WslDistro {
    glib::ptr_array_items::<WslDistro>(distros).iter().copied().find(|&d| cstr((*d).name) == Some(name)).unwrap_or(std::ptr::null_mut())
}

/// # Safety
/// `distros` is NULL or from wsl_distros_parse(); `running` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn wsl_distros_mark_running(distros: *mut GPtrArray, running: *const c_char) {
    let Some(running) = cstr(running).filter(|_| !distros.is_null()) else { return };
    for line in running.split(|&c| c == b'\n') {
        let d = find(distros, glib::strip(line));
        if !d.is_null() {
            (*d).running = 1;
        }
    }
}

/// # Safety
/// `distros` is NULL or from wsl_distros_parse(); `name` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn wsl_distros_find(distros: *mut GPtrArray, name: *const c_char) -> *mut WslDistro {
    cstr(name).map_or(std::ptr::null_mut(), |n| find(distros, n))
}

/// # Safety
/// `name` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn wsl_distro_path(name: *const c_char) -> *mut c_char {
    strdup(&[b"\\\\wsl.localhost\\", cstr(name).unwrap_or_default(), b"\\"].concat())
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

/// # Safety
/// `path` is NULL or a C string; `host` and `share` are NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn wsl_unc_root(path: *const c_char, host: *mut *mut c_char, share: *mut *mut c_char) -> usize {
    if !host.is_null() {
        *host = std::ptr::null_mut();
    }
    if !share.is_null() {
        *share = std::ptr::null_mut();
    }
    let Some((n, h, s)) = cstr(path).and_then(unc_root) else { return 0 };
    if !host.is_null() {
        *host = strdup(h);
    }
    if !share.is_null() {
        *share = strdup(s);
    }
    n
}

/// # Safety
/// `path` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn wsl_distro_of_path(path: *const c_char) -> *mut c_char {
    match cstr(path).and_then(unc_root) {
        Some((_, host, share)) if host.eq_ignore_ascii_case(b"wsl.localhost") || host.eq_ignore_ascii_case(b"wsl$") => strdup(share),
        _ => std::ptr::null_mut(),
    }
}
