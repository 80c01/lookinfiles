//! What the libgit2 readers share (src/git/git_lib.h): libgit2 set up once,
//! a work tree opened, a patch printed as git prints it, short ids and
//! git's default date format.

use crate::glib;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;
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

#[repr(C)]
struct GitTime {
    time: i64,
    offset: c_int,
    sign: c_char,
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
    fn g_date_time_new_from_unix_utc(t: i64) -> *mut glib::GDateTime;
    fn g_time_zone_new_offset(seconds: i32) -> *mut c_void;
    fn g_time_zone_unref(tz: *mut c_void);
    fn g_date_time_to_timezone(dt: *mut glib::GDateTime, tz: *mut c_void) -> *mut glib::GDateTime;
    fn g_date_time_get_day_of_week(dt: *mut glib::GDateTime) -> c_int;
    fn g_date_time_get_month(dt: *mut glib::GDateTime) -> c_int;
    fn g_date_time_get_day_of_month(dt: *mut glib::GDateTime) -> c_int;
    fn g_date_time_get_hour(dt: *mut glib::GDateTime) -> c_int;
    fn g_date_time_get_minute(dt: *mut glib::GDateTime) -> c_int;
    fn g_date_time_get_second(dt: *mut glib::GDateTime) -> c_int;
    fn g_date_time_get_year(dt: *mut glib::GDateTime) -> c_int;
}

/// libgit2 is initialised (once, until the process exits)
#[no_mangle]
pub extern "C" fn git_lib_ready() {
    static ONCE: Once = Once::new();
    // SAFETY: plain libgit2 call
    ONCE.call_once(|| unsafe {
        git_libgit2_init();
    });
}

/// The repository whose work tree starts at root, NULL if none (or bare)
///
/// # Safety
/// `root` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn git_lib_open(root: *const c_char) -> *mut c_void {
    if root.is_null() {
        return null_mut();
    }
    git_lib_ready();
    let mut repo = null_mut();
    if git_repository_open_ext(&mut repo, root, REPOSITORY_OPEN_NO_SEARCH, std::ptr::null()) != 0 {
        return null_mut();
    }
    if git_repository_is_bare(repo) != 0 {
        git_repository_free(repo);
        return null_mut();
    }
    repo
}

unsafe fn append(out: *mut c_void, bytes: &[u8]) {
    glib::g_string_append_len(out.cast(), bytes.as_ptr().cast(), bytes.len() as isize);
}

/// git_diff_print() callback (data: a GString): the patch as git prints it
///
/// # Safety
/// The pointers libgit2 gives its print callback; `data` a GString.
#[no_mangle]
pub unsafe extern "C" fn git_lib_patch_line(delta: *const c_void, _hunk: *const c_void, line: *const c_void, data: *mut c_void) -> c_int {
    let delta = &*delta.cast::<DiffDelta>();
    let line = &*line.cast::<DiffLine>();
    let content = if line.content_len == 0 { &[][..] } else { std::slice::from_raw_parts(line.content.cast::<u8>(), line.content_len) };
    match line.origin {
        LINE_CONTEXT | LINE_ADDITION | LINE_DELETION => {
            append(data, &[line.origin as u8]);
            append(data, content);
        }
        LINE_HUNK_HDR => {
            let mut len = content.len();
            while len > 0 && content[len - 1].is_ascii_whitespace() {
                len -= 1;
            }
            append(data, &content[..len]);
            append(data, b"\n");
        }
        LINE_FILE_HDR if delta.old_file.size == 0 && delta.new_file.size == 0 => {
            // No content on either side: git prints no "---" / "+++" lines.
            // The header is read up to a NUL, and up to its first empty row
            let hdr = content.split(|&b| b == 0).next().unwrap_or(&[]);
            for row in hdr.split(|&b| b == b'\n') {
                if row.is_empty() {
                    break;
                }
                if !row.starts_with(b"--- ") && !row.starts_with(b"+++ ") {
                    append(data, row);
                    append(data, b"\n");
                }
            }
        }
        _ => append(data, content),
    }
    0
}

/// Shortest unique abbreviation of an object, like git's %h
///
/// # Safety
/// `obj` a git_object.
#[no_mangle]
pub unsafe extern "C" fn git_lib_short_id(obj: *const c_void) -> *mut c_char {
    let mut buf = GitBuf { ptr: null_mut(), reserved: 0, size: 0 };
    let id = if git_object_short_id(&mut buf, obj) == 0 && !buf.ptr.is_null() {
        let b = std::slice::from_raw_parts(buf.ptr.cast::<u8>(), buf.size);
        glib::strdup(b.split(|&c| c == 0).next().unwrap_or(&[]))
    } else {
        let full = CStr::from_ptr(git_oid_tostr_s(git_object_id(obj))).to_bytes();
        glib::strdup(&full[..full.len().min(7)])
    };
    git_buf_dispose(&mut buf);
    id
}

/// git's default date format, in the signature's time zone and in English
/// whatever the locale: "Thu Nov 5 14:03:12 2026 +0100"
///
/// # Safety
/// `when` a git_time.
#[no_mangle]
pub unsafe extern "C" fn git_lib_signature_date(when: *const c_void) -> *mut c_char {
    const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let when = &*when.cast::<GitTime>();
    let utc = g_date_time_new_from_unix_utc(when.time);
    if utc.is_null() {
        return glib::strdup(b"");
    }
    let tz = g_time_zone_new_offset(when.offset.wrapping_mul(60));
    let t = g_date_time_to_timezone(utc, tz);
    let text = if t.is_null() {
        // Past year 9999 in that zone (the C read a NULL time there)
        String::new()
    } else {
        let offset = when.offset.wrapping_abs();
        let s = format!(
            "{} {} {} {:02}:{:02}:{:02} {} {}{:02}{:02}",
            DAYS[(g_date_time_get_day_of_week(t) - 1) as usize],
            MONTHS[(g_date_time_get_month(t) - 1) as usize],
            g_date_time_get_day_of_month(t),
            g_date_time_get_hour(t),
            g_date_time_get_minute(t),
            g_date_time_get_second(t),
            g_date_time_get_year(t),
            if when.offset < 0 { '-' } else { '+' },
            offset / 60,
            offset % 60
        );
        glib::g_date_time_unref(t);
        s
    };
    g_time_zone_unref(tz);
    glib::g_date_time_unref(utc);
    glib::strdup(text.as_bytes())
}
