//! Local copies of the .git folder of remote repositories
//! (src/git/git_mirror.h): a listing run on the machine, then the files new
//! or changed fetched in one ustar stream.

use crate::core::app_paths::app_cache_dir;
use crate::gettext::tr;
use crate::git::git_remote::git_remote_top;
use crate::glib::{self, cstr, strdup, Gboolean, GHashTable};
use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::io::Write;
use std::ptr::null_mut;
use std::sync::{Condvar, Mutex};

const MANIFEST_FILE: &[u8] = b".lookin-manifest"; // the listing the copy was made from, beside .git
const TAR_BLOCK: usize = 512;
const LIST_COMMAND: &CStr = c"cd .git && find . -type f ! -name '*.lock' ! -path './lfs/*' -printf '%s %T@ %P\\0' 2>/dev/null";
const TAR_COMMAND: &CStr = c"cd .git && tar --format=ustar -cf - --null -T - 2>/dev/null";

// GIOErrorEnum
const IO_ERROR_FAILED: c_int = 0;
const IO_ERROR_NOT_FOUND: c_int = 1;
const IO_ERROR_PARTIAL_INPUT: c_int = 34;

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_input_stream_read_all(stream: *mut c_void, buffer: *mut c_void, count: usize, read: *mut usize, cancellable: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_output_stream_write_all(stream: *mut c_void, buffer: *const c_void, count: usize, written: *mut usize, cancellable: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_output_stream_close(stream: *mut c_void, cancellable: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_compute_checksum_for_string(checksum_type: c_int, s: *const c_char, length: isize) -> *mut c_char;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_mkdir_with_parents(pathname: *const c_char, mode: c_int) -> c_int;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_file_get_contents(filename: *const c_char, contents: *mut *mut c_char, length: *mut usize, error: *mut *mut c_void) -> Gboolean;
    fn g_file_set_contents(filename: *const c_char, contents: *const c_char, length: isize, error: *mut *mut c_void) -> Gboolean;
    // src/core/vfs.h
    fn vfs_exec(path: *const c_char, command: *const c_char, input: *mut c_void, cancel: *mut c_void, status: *mut c_int, out: *mut *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn vfs_spawn(path: *const c_char, command: *const c_char, error: *mut *mut c_void) -> *mut c_void;
    // src/core/ssh_process.h
    fn ssh_process_get_stdin(p: *mut c_void) -> *mut c_void;
    fn ssh_process_get_stdout(p: *mut c_void) -> *mut c_void;
    fn ssh_process_force_exit(p: *mut c_void);
    fn ssh_process_wait(p: *mut c_void) -> c_int;
    fn ssh_process_free(p: *mut c_void);
    // src/git/git_utils.h
    fn git_read_head_blob(path: *const c_char, len: *mut usize) -> *mut c_char;
}

unsafe fn set_error(error: *mut *mut c_void, code: c_int, message: &CStr) {
    g_set_error_literal(error, g_io_error_quark(), code, message.as_ptr());
}

unsafe fn new_table() -> *mut GHashTable {
    glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), Some(glib::g_free))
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

unsafe fn parse_listing(d: &[u8]) -> *mut GHashTable {
    let out = new_table();
    for (path, stamp) in parse_records(d) {
        glib::g_hash_table_replace(out, strdup(path).cast(), strdup(stamp).cast());
    }
    out
}

/// # Safety
/// `data` holds len bytes.
#[no_mangle]
pub unsafe extern "C" fn git_mirror_parse_listing(data: *const c_char, len: usize) -> *mut GHashTable {
    let d = if len == 0 || data.is_null() { &[][..] } else { std::slice::from_raw_parts(data.cast::<u8>(), len) };
    parse_listing(d)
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

unsafe fn read_block(input: *mut c_void, buf: &mut [u8], cancel: *mut c_void, error: *mut *mut c_void) -> bool {
    let mut got = 0usize;
    if g_input_stream_read_all(input, buf.as_mut_ptr().cast(), buf.len(), &mut got, cancel, error) == 0 {
        return false;
    }
    if got != buf.len() {
        set_error(error, IO_ERROR_PARTIAL_INPUT, &tr("the copy of the repository was cut short"));
        return false;
    }
    true
}

fn padding(size: u64) -> u64 {
    (TAR_BLOCK as u64 - size % TAR_BLOCK as u64) % TAR_BLOCK as u64
}

/// Write size bytes of input to path (beside, then renamed), the padding read
unsafe fn extract_file(input: *mut c_void, path: &[u8], size: u64, cancel: *mut c_void, error: *mut *mut c_void) -> bool {
    let p = glib::path_from_bytes(path);
    let pc = glib::cstring(path);
    let dir = glib::g_path_get_dirname(pc.as_ptr());
    g_mkdir_with_parents(dir, 0o700);
    glib::g_free(dir.cast());
    let mut part_bytes = path.to_vec();
    part_bytes.extend_from_slice(b".part");
    let part = glib::path_from_bytes(&part_bytes);
    let mut f = std::fs::File::create(&part).ok();
    let mut ok = f.is_some();
    if !ok {
        set_error(error, IO_ERROR_FAILED, &tr("the copy of the repository cannot be written"));
    }
    let mut buf = vec![0u8; 64 * TAR_BLOCK];
    let mut left = size;
    while ok && left > 0 {
        let n = left.min(buf.len() as u64) as usize;
        ok = read_block(input, &mut buf[..n], cancel, error);
        if ok {
            if let Some(file) = f.as_mut() {
                if file.write_all(&buf[..n]).is_err() {
                    set_error(error, IO_ERROR_FAILED, &tr("the copy of the repository cannot be written"));
                    ok = false;
                }
            }
        }
        left -= n as u64;
    }
    drop(f.take()); // closed (an error of the close is not seen, the C's fclose() saw it)
    let pad = padding(size) as usize;
    if ok && pad > 0 {
        ok = read_block(input, &mut buf[..pad], cancel, error);
    }
    if ok && std::fs::rename(&part, &p).is_err() {
        set_error(error, IO_ERROR_FAILED, &tr("the copy of the repository cannot be written"));
        ok = false;
    }
    if !ok {
        let _ = std::fs::remove_file(&part);
    }
    ok
}

/// Skip size bytes of input and their padding
unsafe fn skip_data(input: *mut c_void, size: u64, cancel: *mut c_void, error: *mut *mut c_void) -> bool {
    let total = size.div_ceil(TAR_BLOCK as u64) * TAR_BLOCK as u64;
    let mut buf = [0u8; TAR_BLOCK];
    let mut done = 0u64;
    while done < total {
        if !read_block(input, &mut buf, cancel, error) {
            return false;
        }
        done += TAR_BLOCK as u64;
    }
    true
}

/// A C string field: up to its first NUL
fn field(b: &[u8]) -> &[u8] {
    &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]
}

/// # Safety
/// `input` is a GInputStream; `dir` a C string; `cancel` NULL or a
/// GCancellable; `files` NULL or a guint location; `error` NULL or a GError
/// location.
#[no_mangle]
pub unsafe extern "C" fn git_mirror_extract(input: *mut c_void, dir: *const c_char, cancel: *mut c_void, files: *mut c_uint, error: *mut *mut c_void) -> Gboolean {
    if !files.is_null() {
        *files = 0;
    }
    let mut h = [0u8; TAR_BLOCK];
    let mut long_name: Option<Vec<u8>> = None; // a GNU 'L' entry: the name of the next one
    loop {
        let mut got = 0usize;
        if g_input_stream_read_all(input, h.as_mut_ptr().cast(), TAR_BLOCK, &mut got, cancel, error) == 0 {
            return 0;
        }
        let zero = got == TAR_BLOCK && h.iter().all(|&c| c == 0);
        if got == 0 || zero {
            break; // the end
        }
        if got != TAR_BLOCK {
            set_error(error, IO_ERROR_PARTIAL_INPUT, &tr("the copy of the repository was cut short"));
            return 0;
        }
        let size = octal(&h[124..136]);
        let kind = h[156];
        if kind == b'L' {
            // the long name, in the data
            let total = size.div_ceil(TAR_BLOCK as u64) * TAR_BLOCK as u64;
            let mut data = vec![0u8; total as usize];
            if total > 0 && !read_block(input, &mut data, cancel, error) {
                return 0;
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
        let ok = if (kind == b'0' || kind == 0) && safe_path(rel) {
            let d = glib::cstring(cstr(dir).unwrap_or_default());
            let r = glib::cstring(rel);
            let path = glib::take(g_build_filename(d.as_ptr(), r.as_ptr(), null_mut::<c_char>())).unwrap_or_default();
            let ok = extract_file(input, &path, size, cancel, error);
            if ok && !files.is_null() {
                *files += 1;
            }
            ok
        } else {
            skip_data(input, if kind == b'5' { 0 } else { size }, cancel, error) // folders, links, others: nothing
        };
        if !ok {
            return 0;
        }
    }
    1
}

/// # Safety
/// `top` is a C string.
#[no_mangle]
pub unsafe extern "C" fn git_mirror_root(top: *const c_char) -> *mut c_char {
    let id = g_compute_checksum_for_string(1 /* G_CHECKSUM_SHA1 */, top, -1);
    *id.add(16) = 0;
    let cache = app_cache_dir();
    let root = g_build_filename(cache, c"git-mirrors".as_ptr(), id, null_mut::<c_char>());
    glib::g_free(cache.cast());
    glib::g_free(id.cast());
    root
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

/// Copy the files named (NUL-separated) from top's .git into gitdir
unsafe fn copy_files(top: *const c_char, names: Vec<u8>, gitdir: *const c_char, cancel: *mut c_void, copied: *mut c_uint, error: *mut *mut c_void) -> bool {
    let p = vfs_spawn(top, TAR_COMMAND.as_ptr(), error);
    if p.is_null() {
        return false;
    }
    // The names to tar, written while its output is read (both pipes can fill)
    let feed = Feed(ssh_process_get_stdin(p));
    let t = std::thread::Builder::new()
        .name("git-mirror-names".into())
        .spawn(move || {
            let feed = feed;
            // SAFETY: the stream outlives the thread (joined below)
            unsafe {
                g_output_stream_write_all(feed.0, names.as_ptr().cast(), names.len(), null_mut(), null_mut(), null_mut());
                g_output_stream_close(feed.0, null_mut(), null_mut());
            }
        })
        .expect("git-mirror-names thread");
    let ok = git_mirror_extract(ssh_process_get_stdout(p), gitdir, cancel, copied, error) != 0;
    if !ok {
        ssh_process_force_exit(p);
    }
    let _ = t.join();
    ssh_process_wait(p);
    ssh_process_free(p);
    ok
}

/// # Safety
/// `top` is a C string; `cancel` NULL or a GCancellable; `copied` NULL or
/// a guint location; `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn git_mirror_sync(top: *const c_char, cancel: *mut c_void, copied: *mut c_uint, error: *mut *mut c_void) -> Gboolean {
    if !copied.is_null() {
        *copied = 0;
    }
    let root = git_mirror_root(top);
    let root_bytes = cstr(root).unwrap_or_default().to_vec();
    busy_enter(&root_bytes);
    let mut status = 0;
    let mut listing = null_mut();
    let mut ok = vfs_exec(top, LIST_COMMAND.as_ptr(), null_mut(), cancel, &mut status, &mut listing, error) != 0;
    let mut len = 0usize;
    let data = if ok { g_bytes_get_data(listing, &mut len).cast::<c_char>() } else { null_mut() };
    if ok && (status != 0 || len == 0) {
        set_error(error, IO_ERROR_NOT_FOUND, &tr("no Git repository there"));
        ok = false;
    }
    let gitdir = g_build_filename(root, c".git".as_ptr(), null_mut::<c_char>());
    let manifest = glib::cstring(MANIFEST_FILE);
    let manifest_path = g_build_filename(root, manifest.as_ptr(), null_mut::<c_char>());
    if ok {
        let d = std::slice::from_raw_parts(data.cast::<u8>(), len);
        let remote = parse_records(d);
        let mut old_text = null_mut();
        let mut old_len = 0usize;
        let local: Vec<(Vec<u8>, Vec<u8>)> = if g_file_get_contents(manifest_path, &mut old_text, &mut old_len, null_mut()) != 0 {
            let old = std::slice::from_raw_parts(old_text.cast::<u8>(), old_len);
            parse_records(old).into_iter().map(|(k, v)| (k.to_vec(), v.to_vec())).collect()
        } else {
            Vec::new()
        };
        glib::g_free(old_text.cast());
        // Last record of a path wins, as g_hash_table_replace()
        let remote_map: std::collections::HashMap<&[u8], &[u8]> = remote.iter().copied().collect();
        let local_map: std::collections::HashMap<&[u8], &[u8]> = local.iter().map(|(k, v)| (&k[..], &v[..])).collect();
        let gitdir_bytes = cstr(gitdir).unwrap_or_default().to_vec();
        let in_gitdir = |k: &[u8]| {
            let g = glib::cstring(&gitdir_bytes);
            let kc = glib::cstring(k);
            glib::take(g_build_filename(g.as_ptr(), kc.as_ptr(), null_mut::<c_char>())).unwrap_or_default()
        };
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
        g_mkdir_with_parents(gitdir, 0o700);
        if !wanted.is_empty() {
            ok = copy_files(top, wanted, gitdir, cancel, copied, error);
        }
        // The manifest only once the copy is whole: a sync cut short starts again
        if ok {
            ok = g_file_set_contents(manifest_path, data, len as isize, error) != 0;
        }
    }
    if !listing.is_null() {
        g_bytes_unref(listing);
    }
    busy_leave(&root_bytes);
    glib::g_free(manifest_path.cast());
    glib::g_free(gitdir.cast());
    glib::g_free(root.cast());
    ok as Gboolean
}

/// # Safety
/// `path` is a C string; `len` NULL or a gsize location; `cancel` NULL or a
/// GCancellable.
#[no_mangle]
pub unsafe extern "C" fn git_mirror_head_blob(path: *const c_char, len: *mut usize, cancel: *mut c_void) -> *mut c_char {
    let p = cstr(path).unwrap_or_default();
    let dir = glib::g_path_get_dirname(path);
    let top = git_remote_top(dir, cancel);
    glib::g_free(dir.cast());
    let t = cstr(top).unwrap_or_default();
    let n = t.len();
    let mut blob = null_mut();
    if n > 0 && p.starts_with(t) && p.get(n) == Some(&b'/') && git_mirror_sync(top, cancel, null_mut(), null_mut()) != 0 {
        let root = git_mirror_root(top);
        let copy = g_build_filename(root, path.add(n + 1), null_mut::<c_char>()); // the same file below the copy
        blob = git_read_head_blob(copy, len);
        glib::g_free(copy.cast());
        glib::g_free(root.cast());
    }
    glib::g_free(top.cast());
    blob
}
