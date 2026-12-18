//! Local copies of the .git folder of remote repositories
//! (git/git_mirror.rs): a listing run on the machine, then the files new
//! or changed fetched in one ustar stream.

use crate::core::app_paths::app_cache_path;
use crate::core::ssh_process::{
    ssh_process_force_exit, ssh_process_free, ssh_process_get_stdin, ssh_process_get_stdout, ssh_process_wait,
};
use crate::core::vfs::{vfs_exec, vfs_spawn};
use crate::gettext::tr;
use crate::git::git_remote::git_remote_top;
use crate::git::git_utils::git_read_head_blob;
use crate::glib::{self, cstring};
use gtk4::gio;
use gtk4::glib as glib_rs;
use gtk4::glib::translate::{from_glib_full, from_glib_none};
use gtk4::prelude::*;
use std::collections::{HashMap, HashSet};
use std::ffi::{c_uint, c_void, CStr};
use std::io::Write;
use std::ptr::null_mut;
use std::sync::{Condvar, Mutex};

const MANIFEST_FILE: &[u8] = b".lookin-manifest"; // the listing the copy was made from, beside .git
const TAR_BLOCK: usize = 512;
const LIST_COMMAND: &CStr = c"cd .git && find . -type f ! -name '*.lock' ! -path './lfs/*' -printf '%s %T@ %P\\0' 2>/dev/null";
const TAR_COMMAND: &CStr = c"cd .git && tar --format=ustar -cf - --null -T - 2>/dev/null";

/// A GIOError of code with message
fn io_error(code: gio::IOErrorEnum, message: &CStr) -> glib_rs::Error {
    glib_rs::Error::new(code, &message.to_string_lossy())
}

/// A GError of the C (NULL: none) taken over, or a generic one
fn take_error(error: *mut c_void) -> glib_rs::Error {
    // SAFETY: NULL or a GError handed over
    let e: Option<glib_rs::Error> = unsafe { from_glib_full(error as *mut glib_rs::ffi::GError) };
    e.unwrap_or_else(|| glib_rs::Error::new(gio::IOErrorEnum::Failed, ""))
}

fn parse_records(d: &[u8]) -> Vec<(&[u8], &[u8])> {
    let mut out = Vec::new();
    let mut p = 0;
    while p < d.len() {
        let Some(nul) = d[p..].iter().position(|&c| c == 0).map(|i| p + i) else { break }; // cut short
        let rec = &d[p..nul];
        p = nul + 1;
        let Some(s1) = rec.iter().position(|&c| c == b' ') else { continue };
        let Some(s2) = rec[s1 + 1..].iter().position(|&c| c == b' ').map(|i| s1 + 1 + i) else { continue };
        if s2 + 1 >= rec.len() {
            continue;
        }
        out.push((&rec[s2 + 1..], &rec[..s2]));
    }
    out
}

/// The files of LIST_COMMAND output: path -> "size mtime" (the last record
/// of a path wins)
pub fn git_mirror_parse_listing(data: &[u8]) -> HashMap<Vec<u8>, Vec<u8>> {
    parse_records(data).into_iter().map(|(path, stamp)| (path.to_vec(), stamp.to_vec())).collect()
}

/// A path of the archive that stays below its folder
fn safe_path(rel: &[u8]) -> bool {
    !(rel.is_empty() || rel[0] == b'/') && !rel.split(|&c| c == b'/').any(|part| part == b"..")
}

/// The octal number of a header field
fn octal(field: &[u8]) -> u64 {
    let mut v = 0u64;
    for &c in field {
        if c == 0 || c == b' ' || !(b'0'..=b'7').contains(&c) {
            break;
        }
        v = v.wrapping_mul(8).wrapping_add((c - b'0') as u64);
    }
    v
}

/// g_input_stream_read_all(): the bytes read
fn read_all(input: &gio::InputStream, buf: &mut [u8], cancel: Option<&gio::Cancellable>) -> Result<usize, glib_rs::Error> {
    match input.read_all(buf, cancel) {
        Ok((n, None)) => Ok(n),
        Ok((_, Some(e))) | Err(e) => Err(e),
    }
}

fn read_block(input: &gio::InputStream, buf: &mut [u8], cancel: Option<&gio::Cancellable>) -> Result<(), glib_rs::Error> {
    if read_all(input, buf, cancel)? != buf.len() {
        return Err(io_error(gio::IOErrorEnum::PartialInput, &tr("the copy of the repository was cut short")));
    }
    Ok(())
}

fn padding(size: u64) -> u64 {
    (TAR_BLOCK as u64 - size % TAR_BLOCK as u64) % TAR_BLOCK as u64
}

/// Write size bytes of input to path (beside, then renamed), the padding read
fn write_error() -> glib_rs::Error {
    io_error(gio::IOErrorEnum::Failed, &tr("the copy of the repository cannot be written"))
}

fn extract_file(input: &gio::InputStream, path: &[u8], size: u64, cancel: Option<&gio::Cancellable>)
                -> Result<(), glib_rs::Error> {
    let p = glib::path_from_bytes(path);
    glib_rs::mkdir_with_parents(glib::path_from_bytes(&glib::dirname(path)), 0o700);
    let mut part_bytes = path.to_vec();
    part_bytes.extend_from_slice(b".part");
    let part = glib::path_from_bytes(&part_bytes);
    let mut f = std::fs::File::create(&part).ok();
    let mut res = if f.is_some() { Ok(()) } else { Err(write_error()) };
    let mut buf = vec![0u8; 64 * TAR_BLOCK];
    let mut left = size;
    while res.is_ok() && left > 0 {
        let n = left.min(buf.len() as u64) as usize;
        res = read_block(input, &mut buf[..n], cancel);
        if res.is_ok() {
            if let Some(file) = f.as_mut() {
                if file.write_all(&buf[..n]).is_err() {
                    res = Err(write_error());
                }
            }
        }
        left -= n as u64;
    }
    drop(f.take()); // closed (an error of the close is not seen, the C's fclose() saw it)
    let pad = padding(size) as usize;
    if res.is_ok() && pad > 0 {
        res = read_block(input, &mut buf[..pad], cancel);
    }
    if res.is_ok() && std::fs::rename(&part, &p).is_err() {
        res = Err(write_error());
    }
    if res.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    res
}

/// Skip size bytes of input and their padding
fn skip_data(input: &gio::InputStream, size: u64, cancel: Option<&gio::Cancellable>) -> Result<(), glib_rs::Error> {
    let total = size.div_ceil(TAR_BLOCK as u64) * TAR_BLOCK as u64;
    let mut buf = [0u8; TAR_BLOCK];
    let mut done = 0u64;
    while done < total {
        read_block(input, &mut buf, cancel)?;
        done += TAR_BLOCK as u64;
    }
    Ok(())
}

/// A C string field: up to its first NUL
fn field(b: &[u8]) -> &[u8] {
    &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]
}

/// The regular files of the ustar stream input written below dir (the
/// files counted in files); the error when the stream is cut short or a
/// file cannot be written
pub fn git_mirror_extract(input: &gio::InputStream, dir: &[u8], cancel: Option<&gio::Cancellable>, files: &mut c_uint)
                          -> Result<(), glib_rs::Error> {
    *files = 0;
    let mut h = [0u8; TAR_BLOCK];
    let mut long_name: Option<Vec<u8>> = None; // a GNU 'L' entry: the name of the next one
    loop {
        let got = read_all(input, &mut h, cancel)?;
        let zero = got == TAR_BLOCK && h.iter().all(|&c| c == 0);
        if got == 0 || zero {
            break; // the end
        }
        if got != TAR_BLOCK {
            return Err(io_error(gio::IOErrorEnum::PartialInput, &tr("the copy of the repository was cut short")));
        }
        let size = octal(&h[124..136]);
        let kind = h[156];
        if kind == b'L' {
            // the long name, in the data
            let total = size.div_ceil(TAR_BLOCK as u64) * TAR_BLOCK as u64;
            let mut data = vec![0u8; total as usize];
            if total > 0 {
                read_block(input, &mut data, cancel)?;
            }
            long_name = Some(field(&data[..size as usize]).to_vec());
            continue;
        }
        let name = match long_name.take() {
            Some(n) => n,
            None => {
                let n = field(&h[..100]);
                let prefix = field(&h[345..500]);
                if prefix.is_empty() {
                    n.to_vec()
                } else {
                    [prefix, b"/", n].concat()
                }
            }
        };
        let mut rel = &name[..];
        while rel.starts_with(b"./") {
            rel = &rel[2..];
        }
        if (kind == b'0' || kind == 0) && safe_path(rel) {
            let path = glib::build_filename(glib::until_nul(dir), rel);
            extract_file(input, &path, size, cancel)?;
            *files += 1;
        } else {
            skip_data(input, if kind == b'5' { 0 } else { size }, cancel)?; // folders, links, others: nothing
        }
    }
    Ok(())
}

/// app_cache_path()
fn cache_dir() -> Vec<u8> {
    glib::path_bytes(&app_cache_path()).into_owned()
}

/// The folder of the local copy of the repository at top (a remote path):
/// .git and the manifest in it
pub fn git_mirror_root(top: &[u8]) -> Vec<u8> {
    let mut sum = glib_rs::Checksum::new(glib_rs::ChecksumType::Sha1).expect("SHA-1");
    sum.update(glib::until_nul(top));
    let id = sum.string().unwrap_or_default();
    let id = &id.as_bytes()[..16.min(id.len())];
    glib::build_filename(&glib::build_filename(&cache_dir(), b"git-mirrors"), id)
}

/// One sync of a repository at a time
static BUSY: Mutex<Option<HashSet<Vec<u8>>>> = Mutex::new(None);
static BUSY_COND: Condvar = Condvar::new();

fn busy_enter(root: &[u8]) {
    let mut busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    while busy.as_ref().is_some_and(|b| b.contains(root)) {
        busy = BUSY_COND.wait(busy).unwrap_or_else(|e| e.into_inner());
    }
    busy.get_or_insert_with(HashSet::new).insert(root.to_vec());
}

fn busy_leave(root: &[u8]) {
    let mut busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(b) = busy.as_mut() {
        b.remove(root);
    }
    BUSY_COND.notify_all();
}

/// The tar's stdin, for the thread that writes the names to it
struct Feed(*mut c_void);
// SAFETY: the stream is used by that thread only until it is joined
unsafe impl Send for Feed {}

extern "C" {
    fn g_output_stream_write_all(stream: *mut c_void, buffer: *const c_void, count: usize, written: *mut usize,
                                 cancellable: *mut c_void, error: *mut *mut c_void) -> glib::Gboolean;
    fn g_output_stream_close(stream: *mut c_void, cancellable: *mut c_void, error: *mut *mut c_void) -> glib::Gboolean;
}

/// Write names to the stream of feed, then close it
fn feed_names(feed: Feed, names: &[u8]) {
    // SAFETY: a GOutputStream that outlives the thread calling this (joined)
    unsafe {
        g_output_stream_write_all(feed.0, names.as_ptr().cast(), names.len(), null_mut(), null_mut(), null_mut());
        g_output_stream_close(feed.0, null_mut(), null_mut());
    }
}

/// A process of TAR_COMMAND run in top, NULL with error set if none
fn spawn_tar(top: &[u8]) -> Result<*mut c_void, glib_rs::Error> {
    let top = cstring(top);
    let mut error: *mut c_void = null_mut();
    // SAFETY: C strings, a GError location; a new SshProcess or NULL
    let p = unsafe { vfs_spawn(top.as_ptr(), TAR_COMMAND.as_ptr(), &mut error) };
    if p.is_null() {
        Err(take_error(error))
    } else {
        Ok(p)
    }
}

/// Copy the files named (NUL-separated) from top's .git into gitdir
fn copy_files(top: &[u8], names: Vec<u8>, gitdir: &[u8], cancel: Option<&gio::Cancellable>, copied: &mut c_uint)
              -> Result<(), glib_rs::Error> {
    let p = spawn_tar(top)?;
    // SAFETY: the live process; its streams belong to it
    let (stdin, stdout): (*mut c_void, Option<gio::InputStream>) =
        unsafe { (ssh_process_get_stdin(p.cast()), from_glib_none(ssh_process_get_stdout(p.cast()) as *mut gio::ffi::GInputStream)) };
    // The names to tar, written while its output is read (both pipes can fill)
    let feed = Feed(stdin);
    let t = std::thread::Builder::new()
        .name("git-mirror-names".into())
        .spawn(move || feed_names(feed, &names))
        .expect("git-mirror-names thread");
    let res = match &stdout {
        Some(out) => git_mirror_extract(out, gitdir, cancel, copied),
        None => Err(io_error(gio::IOErrorEnum::Failed, c"")),
    };
    drop(stdout);
    // SAFETY: the live process, freed last (after the thread is joined)
    unsafe {
        if res.is_err() {
            ssh_process_force_exit(p.cast());
        }
        let _ = t.join();
        ssh_process_wait(p.cast());
        ssh_process_free(p.cast());
    }
    res
}

/// The output of LIST_COMMAND run in top
fn list(top: &[u8], cancel: Option<&gio::Cancellable>) -> Result<Vec<u8>, glib_rs::Error> {
    let top = cstring(top);
    let mut status = 0;
    let mut out: *mut c_void = null_mut();
    let mut error: *mut c_void = null_mut();
    // SAFETY: C strings, a GCancellable or NULL, locations; the output is a
    // new GBytes or NULL, the error a new GError or NULL
    let (ran, out): (bool, Option<glib_rs::Bytes>) = unsafe {
        let ran = vfs_exec(top.as_ptr(), LIST_COMMAND.as_ptr(), null_mut(), cancel.map_or(null_mut(), |c| c.as_ptr().cast()),
                           &mut status, &mut out, &mut error) != 0;
        (ran, from_glib_full(out as *mut glib_rs::ffi::GBytes))
    };
    if !ran {
        return Err(take_error(error));
    }
    let data = out.as_deref().unwrap_or_default().to_vec();
    if status != 0 || data.is_empty() {
        return Err(io_error(gio::IOErrorEnum::NotFound, &tr("no Git repository there")));
    }
    Ok(data)
}

/// Bring the local copy of the .git of the repository at top (a remote
/// path) up to date, the files copied counted in copied
pub fn git_mirror_sync(top: &[u8], cancel: Option<&gio::Cancellable>, copied: &mut c_uint) -> Result<(), glib_rs::Error> {
    *copied = 0;
    let root = git_mirror_root(top);
    busy_enter(&root);
    let res = sync(top, &root, cancel, copied);
    busy_leave(&root);
    res
}

fn sync(top: &[u8], root: &[u8], cancel: Option<&gio::Cancellable>, copied: &mut c_uint) -> Result<(), glib_rs::Error> {
    let data = list(top, cancel)?;
    let gitdir = glib::build_filename(root, b".git");
    let manifest_path = glib::build_filename(root, MANIFEST_FILE);
    let remote = parse_records(&data);
    let old = std::fs::read(glib::path_from_bytes(&manifest_path)).unwrap_or_default();
    let local = parse_records(&old);
    // Last record of a path wins, as g_hash_table_replace()
    let remote_map: HashMap<&[u8], &[u8]> = remote.iter().copied().collect();
    let local_map: HashMap<&[u8], &[u8]> = local.iter().copied().collect();
    let in_gitdir = |k: &[u8]| glib::build_filename(&gitdir, k);
    // What changed: copied; what went: removed
    let mut wanted = Vec::new();
    let mut seen = HashSet::new();
    for (k, _) in &remote {
        if !seen.insert(*k) {
            continue;
        }
        let v = remote_map[k];
        let path = in_gitdir(k);
        if local_map.get(k) != Some(&v) || !glib::path_from_bytes(&path).is_file() {
            wanted.extend_from_slice(k);
            wanted.push(0);
        }
    }
    for k in local_map.keys() {
        if remote_map.contains_key(k) || !safe_path(k) {
            continue;
        }
        let _ = std::fs::remove_file(glib::path_from_bytes(&in_gitdir(k)));
    }
    glib_rs::mkdir_with_parents(glib::path_from_bytes(&gitdir), 0o700);
    if !wanted.is_empty() {
        copy_files(top, wanted, &gitdir, cancel, copied)?;
    }
    // The manifest only once the copy is whole: a sync cut short starts again
    glib_rs::file_set_contents(glib::path_from_bytes(&manifest_path), &data)
}

/// The text of path (on a remote machine) as HEAD has it, from the local
/// copy of its repository; None if none
pub fn git_mirror_head_blob(path: &[u8], cancel: Option<&gio::Cancellable>) -> Option<Vec<u8>> {
    let path = glib::until_nul(path);
    let top = git_remote_top(&glib::dirname(path), cancel).unwrap_or_default();
    let n = top.len();
    if n == 0 || !path.starts_with(&top) || path.get(n) != Some(&b'/') {
        return None;
    }
    let mut copied = 0;
    git_mirror_sync(&top, cancel, &mut copied).ok()?;
    let copy = glib::build_filename(&git_mirror_root(&top), &path[n + 1..]); // the same file below the copy
    head_blob(&copy)
}

/// git_read_head_blob() of path
fn head_blob(path: &[u8]) -> Option<Vec<u8>> {
    let p = cstring(path);
    let mut len = 0usize;
    // SAFETY: a C string, a length location; the text is new or NULL
    unsafe {
        let text = git_read_head_blob(p.as_ptr(), &mut len);
        if text.is_null() {
            return None;
        }
        let out = std::slice::from_raw_parts(text.cast::<u8>(), len).to_vec();
        glib::g_free(text.cast());
        Some(out)
    }
}
