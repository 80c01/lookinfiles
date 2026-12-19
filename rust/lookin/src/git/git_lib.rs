//! What the libgit2 readers share (git/git_lib.rs): libgit2 set up once,
//! a work tree opened, a patch printed as git prints it, short ids and
//! git's default date format.

use crate::glib;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null_mut, NonNull};
use std::sync::Once;

const REPOSITORY_OPEN_NO_SEARCH: c_uint = 1;

// git_diff_line_t
const LINE_CONTEXT: c_char = b' ' as c_char;
const LINE_ADDITION: c_char = b'+' as c_char;
const LINE_DELETION: c_char = b'-' as c_char;
const LINE_FILE_HDR: c_char = b'F' as c_char;
const LINE_HUNK_HDR: c_char = b'H' as c_char;

#[repr(C)]
struct DiffFile {
    id: [u8; 20],
    path: *const c_char,
    size: u64,
    flags: u32,
    mode: u16,
    id_abbrev: u16,
}

#[repr(C)]
struct DiffDelta {
    status: c_int,
    flags: u32,
    similarity: u16,
    nfiles: u16,
    old_file: DiffFile,
    new_file: DiffFile,
}

#[repr(C)]
struct DiffLine {
    origin: c_char,
    old_lineno: c_int,
    new_lineno: c_int,
    num_lines: c_int,
    content_len: usize,
    content_offset: i64,
    content: *const c_char,
}

#[repr(C)]
struct GitBuf {
    ptr: *mut c_char,
    reserved: usize,
    size: usize,
}

extern "C" {
    fn git_libgit2_init() -> c_int;
    fn git_repository_open_ext(out: *mut *mut c_void, path: *const c_char, flags: c_uint, ceiling_dirs: *const c_char) -> c_int;
    fn git_repository_is_bare(repo: *const c_void) -> c_int;
    fn git_repository_free(repo: *mut c_void);
    fn git_object_short_id(out: *mut GitBuf, obj: *const c_void) -> c_int;
    fn git_object_id(obj: *const c_void) -> *const c_void;
    fn git_oid_tostr_s(oid: *const c_void) -> *mut c_char;
    fn git_buf_dispose(buf: *mut GitBuf);
}

/// libgit2 is initialised (once, until the process exits)
pub fn git_lib_ready() {
    static ONCE: Once = Once::new();
    // SAFETY: plain libgit2 call
    ONCE.call_once(|| unsafe {
        git_libgit2_init();
    });
}

/// A repository opened by git_lib_open(), freed when dropped
pub struct GitRepo(NonNull<c_void>);

impl GitRepo {
    /// The git_repository, still owned
    pub(crate) fn as_raw(&self) -> *mut c_void {
        self.0.as_ptr()
    }

    /// The git_repository, handed over (git_repository_free() it)
    pub(crate) fn into_raw(self) -> *mut c_void {
        let p = self.0.as_ptr();
        std::mem::forget(self);
        p
    }
}

impl Drop for GitRepo {
    fn drop(&mut self) {
        // SAFETY: a repository of git_lib_open(), freed once
        unsafe { git_repository_free(self.0.as_ptr()) };
    }
}

/// The repository whose work tree starts at root (no search upwards),
/// None if none (or bare)
pub fn git_lib_open(root: &[u8]) -> Option<GitRepo> {
    git_lib_ready();
    let root = glib::cstring(root);
    let mut repo = null_mut();
    // SAFETY: a C string and a location for the repository; then the
    // repository opened, freed by GitRepo
    unsafe {
        if git_repository_open_ext(&mut repo, root.as_ptr(), REPOSITORY_OPEN_NO_SEARCH, std::ptr::null()) != 0 {
            return None;
        }
        let repo = GitRepo(NonNull::new(repo)?);
        (git_repository_is_bare(repo.as_raw()) == 0).then_some(repo)
    }
}

/// git_lib_open() of a C string (NULL: none), the repository handed over
/// (NULL if none), for the libgit2 code of the git/ modules
///
/// # Safety
/// `root` NULL or a C string.
pub(crate) unsafe fn git_lib_open_raw(root: *const c_char) -> *mut c_void {
    glib::cstr(root).and_then(git_lib_open).map_or(null_mut(), GitRepo::into_raw)
}

/// A line of a patch appended to out as git prints it: origin is libgit2's
/// (' ', '+', '-', 'F' for a file header, 'H' for a hunk header...);
/// no_content: the file is empty on both sides
pub fn git_lib_patch_text(out: &mut Vec<u8>, origin: u8, content: &[u8], no_content: bool) {
    match origin as c_char {
        LINE_CONTEXT | LINE_ADDITION | LINE_DELETION => {
            out.push(origin);
            out.extend_from_slice(content);
        }
        LINE_HUNK_HDR => {
            let mut len = content.len();
            while len > 0 && content[len - 1].is_ascii_whitespace() {
                len -= 1;
            }
            out.extend_from_slice(&content[..len]);
            out.push(b'\n');
        }
        LINE_FILE_HDR if no_content => {
            // No content on either side: git prints no "---" / "+++" lines.
            // The header is read up to a NUL, and up to its first empty row
            let hdr = content.split(|&b| b == 0).next().unwrap_or(&[]);
            for row in hdr.split(|&b| b == b'\n') {
                if row.is_empty() {
                    break;
                }
                if !row.starts_with(b"--- ") && !row.starts_with(b"+++ ") {
                    out.extend_from_slice(row);
                    out.push(b'\n');
                }
            }
        }
        _ => out.extend_from_slice(content),
    }
}

/// git_diff_print() callback (data: a GString): the patch as git prints it
///
/// # Safety
/// The pointers libgit2 gives its print callback; `data` a GString.
pub(crate) unsafe extern "C" fn git_lib_patch_line(delta: *const c_void, _hunk: *const c_void, line: *const c_void,
                                                   data: *mut c_void) -> c_int {
    let delta = &*delta.cast::<DiffDelta>();
    let line = &*line.cast::<DiffLine>();
    let content = if line.content_len == 0 { &[][..] } else { std::slice::from_raw_parts(line.content.cast::<u8>(), line.content_len) };
    let mut text = Vec::new();
    git_lib_patch_text(&mut text, line.origin as u8, content, delta.old_file.size == 0 && delta.new_file.size == 0);
    glib::g_string_append_len(data.cast(), text.as_ptr().cast(), text.len() as isize);
    0
}

/// Shortest unique abbreviation of an object, like git's %h
///
/// # Safety
/// `obj` a git_object.
pub(crate) unsafe fn git_lib_short_id(obj: *const c_void) -> Vec<u8> {
    let mut buf = GitBuf { ptr: null_mut(), reserved: 0, size: 0 };
    let id = if git_object_short_id(&mut buf, obj) == 0 && !buf.ptr.is_null() {
        let b = std::slice::from_raw_parts(buf.ptr.cast::<u8>(), buf.size);
        b.split(|&c| c == 0).next().unwrap_or(&[]).to_vec()
    } else {
        let full = CStr::from_ptr(git_oid_tostr_s(git_object_id(obj))).to_bytes();
        full[..full.len().min(7)].to_vec()
    };
    git_buf_dispose(&mut buf);
    id
}

/// git's default date format of a time (seconds since the epoch) in a
/// zone (offset in minutes), in English whatever the locale:
/// "Thu Nov 5 14:03:12 2026 +0100"; "" past the dates GLib holds
pub fn git_lib_signature_date(time: i64, offset: c_int) -> String {
    const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let Ok(utc) = gtk4::glib::DateTime::from_unix_utc(time) else { return String::new() };
    let tz = gtk4::glib::TimeZone::from_offset(offset.wrapping_mul(60));
    // Past year 9999 in that zone: none
    let Ok(t) = utc.to_timezone(&tz) else { return String::new() };
    let abs = offset.wrapping_abs();
    format!(
        "{} {} {} {:02}:{:02}:{:02} {} {}{:02}{:02}",
        DAYS[(t.day_of_week() - 1) as usize],
        MONTHS[(t.month() - 1) as usize],
        t.day_of_month(),
        t.hour(),
        t.minute(),
        t.second(),
        t.year(),
        if offset < 0 { '-' } else { '+' },
        abs / 60,
        abs % 60
    )
}

/// The repository whose work tree starts at root (no search upwards),
/// None if none (or bare): git_lib_open() for the modules on the git2 crate
pub fn git_lib_repo(root: &[u8]) -> Option<git2::Repository> {
    let repo = git2::Repository::open_ext(
        glib::path_from_bytes(root),
        git2::RepositoryOpenFlags::NO_SEARCH,
        std::iter::empty::<&std::ffi::OsStr>(),
    )
    .ok()?;
    (!repo.is_bare()).then_some(repo)
}

/// A diff printed as git prints its patch (git_lib_patch_text() of each
/// line), for the modules on the git2 crate
pub fn git_lib_diff_patch(diff: &git2::Diff) -> Result<Vec<u8>, git2::Error> {
    let mut out = Vec::new();
    diff.print(git2::DiffFormat::Patch, |delta, _hunk, line| {
        let no_content = delta.old_file().size() == 0 && delta.new_file().size() == 0;
        git_lib_patch_text(&mut out, line.origin() as u8, line.content(), no_content);
        true
    })?;
    Ok(out)
}

/// Shortest unique abbreviation of an object, like git's %h (git2)
pub fn git_lib_object_short_id(obj: &git2::Object) -> Vec<u8> {
    match obj.short_id() {
        Ok(buf) => buf.split(|&c| c == 0).next().unwrap_or(&[]).to_vec(),
        Err(_) => {
            let full = obj.id().to_string();
            full.as_bytes()[..full.len().min(7)].to_vec()
        }
    }
}
