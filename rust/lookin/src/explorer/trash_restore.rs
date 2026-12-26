//! Put back a file moved to the trash: freedesktop.org trash, Windows
//! Recycle Bin (explorer/trash_restore.rs)

#![forbid(unsafe_code)]

use crate::glib::{self, path_from_bytes, KeyFile};
use std::ffi::c_int;

use gtk4::gio::ffi::G_IO_ERROR_EXISTS as IO_ERROR_EXISTS;
use gtk4::gio::ffi::G_IO_ERROR_NOT_FOUND as IO_ERROR_NOT_FOUND;

/// g_build_filename() of two parts
fn build(a: &[u8], b: &[u8]) -> Vec<u8> {
    glib::build_filename(a, b)
}

fn canonical(path: &[u8]) -> Vec<u8> {
    glib::canonicalize_filename(path, None)
}

fn is_absolute(path: &[u8]) -> bool {
    glib::path_is_absolute(path)
}

/// Original path and deletion date of a .trashinfo text
pub fn info_parse(contents: &[u8], topdir: Option<&[u8]>) -> Option<(Vec<u8>, Vec<u8>)> {
    let kf = KeyFile::new();
    let ok = kf.load_data(contents, 0);
    let get = |key: &std::ffi::CStr| if ok { kf.string(c"Trash Info", key) } else { None };
    let (raw, date) = (get(c"Path"), get(c"DeletionDate"));
    let path = glib::uri_unescape(&raw?)?;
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
    Some(
        entries
            .filter_map(Result::ok)
            .map(|e| glib::path_bytes(std::path::Path::new(&e.file_name())).into_owned())
            .collect(),
    )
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
        if path == want && best.as_ref().is_none_or(|(_, d)| glib::until_nul(&date) >= d.as_slice()) {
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
            let n =
                u32::from_le_bytes(data[WIN_INFO_HEADER..WIN_INFO_HEADER + 4].try_into().unwrap_or_default()) as usize;
            if n > (len - WIN_INFO_HEADER - 4) / 2 {
                return None;
            }
            (&data[WIN_INFO_HEADER + 4..], n)
        }
        _ => return None,
    };
    let wide: Vec<u16> =
        (0..chars).map(|i| u16::from_le_bytes([name[2 * i], name[2 * i + 1]])).take_while(|&c| c != 0).collect();
    if wide.is_empty() {
        return None;
    }
    // g_utf16_to_utf8(): None for an invalid sequence
    let path = String::from_utf16(&wide).ok()?.into_bytes();
    Some((path, le64(&data[16..])))
}

/// A Windows path for comparison: backslashes, no trailing one (but
/// "C:\"), case folded
fn win_path_key(path: &[u8]) -> Vec<u8> {
    let mut copy: Vec<u8> = path.iter().map(|&c| if c == b'/' { b'\\' } else { c }).collect();
    while copy.len() > 3 && copy.last() == Some(&b'\\') {
        copy.pop();
    }
    glib::casefold(glib::until_nul(&copy))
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
    let data_dir = glib::path_bytes(&gtk4::glib::user_data_dir()).into_owned();
    if let Some(found) = find_item(&build(&data_dir, b"Trash"), None, orig_path) {
        return Some(found);
    }
    let top = mount_point_of(&glib::dirname(orig_path))?;
    let uid = nix::unistd::getuid().to_string().into_bytes();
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
        let code = gtk4::gio::functions::io_error_from_errno(errno);
        return Err((gtk4::glib::translate::IntoGlib::into_glib(code), glib::strerror(errno)));
    }
    let _ = std::fs::remove_file(path_from_bytes(&info));
    Ok(())
}
