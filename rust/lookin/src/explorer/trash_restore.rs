//! Put back a file moved to the trash: freedesktop.org trash, Windows
//! Recycle Bin (src/explorer/trash_restore.h)

use crate::glib::{self, cstr, path_from_bytes, strdup, Gboolean};
use std::ffi::{c_char, c_int, c_long, c_void, CString};
use std::ptr::null_mut;

extern "C" {
    fn g_key_file_new() -> *mut c_void;
    fn g_key_file_free(kf: *mut c_void);
    fn g_key_file_load_from_data(kf: *mut c_void, data: *const c_char, length: usize, flags: c_int, error: *mut *mut c_void) -> Gboolean;
    fn g_key_file_get_string(kf: *mut c_void, group: *const c_char, key: *const c_char, error: *mut *mut c_void) -> *mut c_char;
    fn g_uri_unescape_string(escaped: *const c_char, illegal: *const c_char) -> *mut c_char;
    fn g_path_is_absolute(file_name: *const c_char) -> Gboolean;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_utf8_casefold(s: *const c_char, len: isize) -> *mut c_char;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_io_error_quark() -> u32;
    fn g_io_error_from_errno(err_no: c_int) -> c_int;
    fn g_strerror(errnum: c_int) -> *const c_char;
}

const IO_ERROR_NOT_FOUND: c_int = 1;
const IO_ERROR_EXISTS: c_int = 2;

fn c(s: &[u8]) -> CString {
    CString::new(glib::until_nul(s)).unwrap_or_default()
}

/// A string GLib allocated, copied then freed
///
/// # Safety
/// `p` is NULL or a C string from g_malloc.
unsafe fn take(p: *mut c_char) -> Option<Vec<u8>> {
    let v = cstr(p).map(<[u8]>::to_vec);
    glib::g_free(p.cast());
    v
}

/// g_build_filename() of two parts
fn build(a: &[u8], b: &[u8]) -> Vec<u8> {
    let (a, b) = (c(a), c(b));
    // SAFETY: C strings, the list ends with NULL
    unsafe { take(g_build_filename(a.as_ptr(), b.as_ptr(), std::ptr::null::<c_char>())).unwrap_or_default() }
}

fn canonical(path: &[u8]) -> Vec<u8> {
    let p = c(path);
    // SAFETY: p is a C string
    unsafe { take(glib::g_canonicalize_filename(p.as_ptr(), std::ptr::null())).unwrap_or_default() }
}

fn is_absolute(path: &[u8]) -> bool {
    let p = c(path);
    // SAFETY: p is a C string
    unsafe { g_path_is_absolute(p.as_ptr()) != 0 }
}

/// Original path and deletion date of a .trashinfo text
pub fn info_parse(contents: &[u8], topdir: Option<&[u8]>) -> Option<(Vec<u8>, Vec<u8>)> {
    let text = c(contents);
    // SAFETY: GKeyFile calls on a key file freed here
    let (raw, date) = unsafe {
        let kf = g_key_file_new();
        let ok = g_key_file_load_from_data(kf, text.as_ptr(), usize::MAX, 0, null_mut()) != 0;
        let get = |key: &std::ffi::CStr| if ok { take(g_key_file_get_string(kf, c"Trash Info".as_ptr(), key.as_ptr(), null_mut())) } else { None };
        let pair = (get(c"Path"), get(c"DeletionDate"));
        g_key_file_free(kf);
        pair
    };
    let raw = c(&raw?);
    // SAFETY: raw is a C string
    let path = unsafe { take(g_uri_unescape_string(raw.as_ptr(), std::ptr::null())) }?;
    if path.is_empty() || (!is_absolute(&path) && topdir.is_none()) {
        return None;
    }
    let path = match topdir {
        Some(top) if !is_absolute(&path) => build(top, &path),
        _ => path,
    };
    Some((canonical(&path), date.unwrap_or_default()))
}

/// The names in a folder (g_dir_read_name order), None when it cannot be read
fn dir_names(dir: &[u8]) -> Option<Vec<Vec<u8>>> {
    let entries = std::fs::read_dir(path_from_bytes(dir)).ok()?;
    Some(entries.filter_map(Result::ok).map(|e| glib::path_bytes(std::path::Path::new(&e.file_name())).into_owned()).collect())
}

fn read_file(path: &[u8]) -> Option<Vec<u8>> {
    std::fs::read(path_from_bytes(path)).ok()
}

/// Newest item of trash_dir that came from orig_path: its path under
/// files/ and its .trashinfo
pub fn find_item(trash_dir: &[u8], topdir: Option<&[u8]>, orig_path: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let info_dir = build(trash_dir, b"info");
    let names = dir_names(&info_dir)?;
    let want = canonical(orig_path);
    let mut best: Option<(Vec<u8>, Vec<u8>)> = None; // name, date
    for name in names {
        if !name.ends_with(b".trashinfo") {
            continue;
        }
        let Some(contents) = read_file(&build(&info_dir, &name)) else { continue };
        let Some((path, date)) = info_parse(&contents, topdir) else { continue };
        // ISO 8601 dates compare as strings: keep the newest
        if path == want && best.as_ref().map_or(true, |(_, d)| glib::until_nul(&date) >= d.as_slice()) {
            best = Some((name, glib::until_nul(&date).to_vec()));
        }
    }
    let (name, _) = best?;
    let base = &name[..name.len() - b".trashinfo".len()];
    Some((build(&build(trash_dir, b"files"), base), build(&info_dir, &name)))
}

const WIN_INFO_HEADER: usize = 24; // version, size, deletion time: 3 x 64 bits
const WIN_INFO_V1_CHARS: usize = 260; // MAX_PATH

fn le64(p: &[u8]) -> u64 {
    u64::from_le_bytes(p[..8].try_into().unwrap_or_default())
}

/// Original path and deletion time of a Recycle Bin $I file
pub fn win_info_parse(data: &[u8]) -> Option<(Vec<u8>, u64)> {
    let len = data.len();
    if len < WIN_INFO_HEADER {
        return None;
    }
    let (name, chars) = match le64(data) {
        1 => (&data[WIN_INFO_HEADER..], ((len - WIN_INFO_HEADER) / 2).min(WIN_INFO_V1_CHARS)),
        2 if len >= WIN_INFO_HEADER + 4 => {
            let n = u32::from_le_bytes(data[WIN_INFO_HEADER..WIN_INFO_HEADER + 4].try_into().unwrap_or_default()) as usize;
            if n > (len - WIN_INFO_HEADER - 4) / 2 {
                return None;
            }
            (&data[WIN_INFO_HEADER + 4..], n)
        }
        _ => return None,
    };
    let wide: Vec<u16> = (0..chars).map(|i| u16::from_le_bytes([name[2 * i], name[2 * i + 1]])).take_while(|&c| c != 0).collect();
    if wide.is_empty() {
        return None;
    }
    // SAFETY: wide holds wide.len() units
    let path = unsafe { take(glib::g_utf16_to_utf8(wide.as_ptr(), wide.len() as c_long, null_mut(), null_mut(), null_mut())) }?;
    Some((path, le64(&data[16..])))
}

/// A Windows path for comparison: backslashes, no trailing one (but
/// "C:\"), case folded
fn win_path_key(path: &[u8]) -> Vec<u8> {
    let mut copy: Vec<u8> = path.iter().map(|&c| if c == b'/' { b'\\' } else { c }).collect();
    while copy.len() > 3 && copy.last() == Some(&b'\\') {
        copy.pop();
    }
    let p = c(&copy);
    // SAFETY: p is a C string
    unsafe { take(g_utf8_casefold(p.as_ptr(), -1)).unwrap_or_default() }
}

/// Newest item of a Recycle Bin directory that came from orig_path: its
/// $R path and its $I file
pub fn win_find_item(bin_dir: &[u8], orig_path: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let names = dir_names(bin_dir)?;
    let want = win_path_key(orig_path);
    let mut best: Option<(Vec<u8>, u64)> = None;
    for name in names {
        if !name.starts_with(b"$I") {
            continue;
        }
        let Some((path, time)) = read_file(&build(bin_dir, &name)).and_then(|d| win_info_parse(&d)) else { continue };
        if best.as_ref().is_some_and(|(_, t)| time < *t) {
            continue;
        }
        let item = build(bin_dir, &[b"$R", &name[2..]].concat());
        if win_path_key(&path) == want && path_from_bytes(&item).exists() {
            best = Some((name, time));
        }
    }
    let (name, _) = best?;
    Some((build(bin_dir, &[b"$R", &name[2..]].concat()), build(bin_dir, &name)))
}

/// The Recycle Bin of the drive of orig_path: every user directory of
/// <drive>:\$Recycle.Bin, those of other users failing to open
#[cfg(windows)]
fn find_in_trashes(orig_path: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    if orig_path.len() < 2 || !orig_path[0].is_ascii_alphabetic() || orig_path[1] != b':' {
        return None; // network paths have no Recycle Bin
    }
    let root = [&[orig_path[0].to_ascii_uppercase()][..], b":\\$Recycle.Bin"].concat();
    dir_names(&root)?.iter().find_map(|name| win_find_item(&build(&root, name), orig_path))
}

/// Mount point holding path: the top directory whose parent is on another device
#[cfg(not(windows))]
fn mount_point_of(path: &[u8]) -> Option<Vec<u8>> {
    use std::os::unix::fs::MetadataExt;
    let dev = std::fs::metadata(path_from_bytes(path)).ok()?.dev();
    let mut dir = path.to_vec();
    loop {
        let parent = glib::dirname(&dir);
        if parent == dir || std::fs::metadata(path_from_bytes(&parent)).map_or(true, |m| m.dev() != dev) {
            return Some(dir);
        }
        dir = parent;
    }
}

/// Find the trashed copy of orig_path in each trash it may be in
#[cfg(not(windows))]
fn find_in_trashes(orig_path: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    extern "C" {
        fn getuid() -> u32;
        fn g_get_user_data_dir() -> *const c_char;
    }
    // SAFETY: a static string of GLib
    let data_dir = unsafe { cstr(g_get_user_data_dir()).unwrap_or_default().to_vec() };
    if let Some(found) = find_item(&build(&data_dir, b"Trash"), None, orig_path) {
        return Some(found);
    }
    let top = mount_point_of(&glib::dirname(orig_path))?;
    // SAFETY: getuid() cannot fail
    let uid = unsafe { getuid() }.to_string().into_bytes();
    let trashes = [build(&top, &[b".Trash-", uid.as_slice()].concat()), build(&build(&top, b".Trash"), &uid)];
    trashes.iter().find_map(|t| find_item(t, Some(&top), orig_path))
}

/// Move the newest trashed copy of orig_path back, or the error message
/// and its GIOErrorEnum code
pub fn restore(orig_path: &[u8]) -> Result<(), (c_int, Vec<u8>)> {
    let p = path_from_bytes(orig_path);
    if p.exists() || p.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
        return Err((IO_ERROR_EXISTS, ["“".as_bytes(), orig_path, "” exists again".as_bytes()].concat()));
    }
    let Some((item, info)) = find_in_trashes(orig_path) else {
        return Err((IO_ERROR_NOT_FOUND, b"it is no longer in the trash".to_vec()));
    };
    if let Err(e) = std::fs::rename(path_from_bytes(&item), &p) {
        let errno = e.raw_os_error().unwrap_or(0);
        // SAFETY: GLib calls without pointers in, a static string out
        let (code, msg) = unsafe { (g_io_error_from_errno(errno), cstr(g_strerror(errno)).unwrap_or_default().to_vec()) };
        return Err((code, msg));
    }
    let _ = std::fs::remove_file(path_from_bytes(&info));
    Ok(())
}

/// # Safety
/// `contents` and `topdir` are NULL or C strings; the out pointers valid.
#[no_mangle]
pub unsafe extern "C" fn trash_info_parse(contents: *const c_char, topdir: *const c_char, out_path: *mut *mut c_char, out_date: *mut *mut c_char) -> Gboolean {
    *out_path = null_mut();
    *out_date = null_mut();
    let Some((path, date)) = cstr(contents).and_then(|t| info_parse(t, cstr(topdir))) else { return 0 };
    *out_path = strdup(&path);
    *out_date = strdup(&date);
    1
}

/// # Safety
/// The strings are NULL (topdir) or C strings; `out_info` is valid.
#[no_mangle]
pub unsafe extern "C" fn trash_find_item(trash_dir: *const c_char, topdir: *const c_char, orig_path: *const c_char, out_info: *mut *mut c_char) -> *mut c_char {
    *out_info = null_mut();
    match find_item(cstr(trash_dir).unwrap_or_default(), cstr(topdir), cstr(orig_path).unwrap_or_default()) {
        Some((item, info)) => {
            *out_info = strdup(&info);
            strdup(&item)
        }
        None => null_mut(),
    }
}

/// # Safety
/// `data` is NULL or holds len bytes; the out pointers are valid.
#[no_mangle]
pub unsafe extern "C" fn trash_win_info_parse(data: *const u8, len: usize, out_path: *mut *mut c_char, out_time: *mut u64) -> Gboolean {
    *out_path = null_mut();
    *out_time = 0;
    if data.is_null() {
        return 0;
    }
    match win_info_parse(std::slice::from_raw_parts(data, len)) {
        Some((path, time)) => {
            *out_path = strdup(&path);
            *out_time = time;
            1
        }
        None => 0,
    }
}

/// # Safety
/// The strings are C strings; `out_info` is valid.
#[no_mangle]
pub unsafe extern "C" fn trash_win_find_item(bin_dir: *const c_char, orig_path: *const c_char, out_info: *mut *mut c_char) -> *mut c_char {
    *out_info = null_mut();
    match win_find_item(cstr(bin_dir).unwrap_or_default(), cstr(orig_path).unwrap_or_default()) {
        Some((item, info)) => {
            *out_info = strdup(&info);
            strdup(&item)
        }
        None => null_mut(),
    }
}

/// # Safety
/// `orig_path` is a C string; `error` is NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn trash_restore(orig_path: *const c_char, error: *mut *mut c_void) -> Gboolean {
    match restore(cstr(orig_path).unwrap_or_default()) {
        Ok(()) => 1,
        Err((code, msg)) => {
            let msg = c(&msg);
            g_set_error_literal(error, g_io_error_quark(), code, msg.as_ptr());
            0
        }
    }
}
