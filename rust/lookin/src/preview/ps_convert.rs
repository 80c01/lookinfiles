//! PostScript and DVI files previewed as PDF (src/preview/ps_convert.h)

use crate::gettext::tr;
use crate::glib::{self, cstr, cstring, strdup, strv, Gboolean};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;

/// PsSource
pub const PS_SOURCE_POSTSCRIPT: c_int = 0;
pub const PS_SOURCE_DVI: c_int = 1;

const CACHE_KEEP: usize = 16;
const SOURCE_DVI: c_int = 1;

// GIOErrorEnum
use gtk4::gio::ffi::G_IO_ERROR_FAILED as IO_ERROR_FAILED;
use gtk4::gio::ffi::G_IO_ERROR_NOT_FOUND as IO_ERROR_NOT_FOUND;
// GSubprocessFlags
const SUBPROCESS_STDOUT_PIPE: c_int = 1 << 2;
const SUBPROCESS_STDERR_PIPE: c_int = 1 << 4;
use gtk4::glib::ffi::G_CHECKSUM_SHA1 as CHECKSUM_SHA1;

extern "C" {
    fn g_find_program_in_path(program: *const c_char) -> *mut c_char;
    fn g_io_error_quark() -> u32;
    fn g_set_error(error: *mut *mut c_void, domain: u32, code: c_int, format: *const c_char, ...);
    fn g_subprocess_launcher_new(flags: c_int) -> *mut c_void;
    fn g_subprocess_launcher_set_cwd(launcher: *mut c_void, cwd: *const c_char);
    fn g_subprocess_launcher_spawnv(launcher: *mut c_void, argv: *const *const c_char, error: *mut *mut c_void) -> *mut c_void;
    fn g_subprocess_communicate_utf8(
        proc_: *mut c_void,
        stdin_buf: *const c_char,
        cancellable: *mut c_void,
        stdout_buf: *mut *mut c_char,
        stderr_buf: *mut *mut c_char,
        error: *mut *mut c_void,
    ) -> Gboolean;
    fn g_subprocess_force_exit(proc_: *mut c_void);
    fn g_subprocess_get_successful(proc_: *mut c_void) -> Gboolean;
    fn g_subprocess_get_exit_status(proc_: *mut c_void) -> c_int;
    fn g_object_unref(object: *mut c_void);
    fn g_compute_checksum_for_string(checksum_type: c_int, str_: *const c_char, length: isize) -> *mut c_char;
    fn g_utime(filename: *const c_char, utb: *mut c_void) -> c_int;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_get_user_cache_dir() -> *const c_char;
    fn g_mkdir_with_parents(pathname: *const c_char, mode: c_int) -> c_int;
}

/// The arguments of gs
pub fn gs_args(gs: &[u8], input: &[u8], output: &[u8], eps: bool, last_page: c_int) -> Vec<Vec<u8>> {
    let mut argv: Vec<Vec<u8>> = [gs, b"-q", b"-dSAFER", b"-dBATCH", b"-dNOPAUSE", b"-sDEVICE=pdfwrite"].iter().map(|a| a.to_vec()).collect();
    if eps {
        argv.push(b"-dEPSCrop".to_vec());
    }
    if last_page > 0 {
        argv.push(format!("-dLastPage={last_page}").into_bytes());
    }
    argv.push([b"-sOutputFile=", output].concat());
    argv.push(input.to_vec());
    argv
}

/// The arguments of dvips
pub fn dvips_args(dvips: &[u8], input: &[u8], output: &[u8], last_page: c_int) -> Vec<Vec<u8>> {
    let mut argv: Vec<Vec<u8>> = vec![dvips.to_vec(), b"-q".to_vec(), b"-R2".to_vec()];
    if last_page > 0 {
        argv.push(format!("-l={last_page}").into_bytes());
    }
    argv.extend([b"-o".to_vec(), output.to_vec(), input.to_vec()]);
    argv
}

fn to_strv(argv: &[Vec<u8>]) -> *mut *mut c_char {
    strv(&argv.iter().map(Vec::as_slice).collect::<Vec<_>>())
}

/// # Safety
/// The strings are NULL (as "(null)" would be wrong: C callers pass paths)
/// or C strings.
pub unsafe extern "C" fn ps_gs_argv(gs: *const c_char, input: *const c_char, output: *const c_char, eps: Gboolean, last_page: c_int) -> *mut *mut c_char {
    let s = |p: *const c_char| cstr(p).unwrap_or_default();
    to_strv(&gs_args(s(gs), s(input), s(output), eps != 0, last_page))
}

/// # Safety
/// As ps_gs_argv().
pub unsafe extern "C" fn ps_dvips_argv(dvips: *const c_char, input: *const c_char, output: *const c_char, last_page: c_int) -> *mut *mut c_char {
    let s = |p: *const c_char| cstr(p).unwrap_or_default();
    to_strv(&dvips_args(s(dvips), s(input), s(output), last_page))
}

/// The path of a program in PATH
fn find_program(name: &CStr) -> Option<Vec<u8>> {
    // SAFETY: a C string; GLib returns a new string or NULL
    unsafe { glib::take(g_find_program_in_path(name.as_ptr())) }
}

pub extern "C" fn ps_convert_available(source: c_int) -> Gboolean {
    (find_program(c"gs").is_some() && (source != SOURCE_DVI || find_program(c"dvips").is_some())) as Gboolean
}

/// Remove the oldest conversions beyond CACHE_KEEP
fn prune_cache(dir: &[u8]) {
    let Ok(entries) = std::fs::read_dir(glib::path_from_bytes(dir)) else { return };
    let mut files: Vec<std::path::PathBuf> = entries.flatten().map(|e| e.path()).collect();
    while files.len() > CACHE_KEEP {
        let mtime = |p: &std::path::PathBuf| {
            std::fs::metadata(p).ok().and_then(|m| m.modified().ok()).map_or(0, |t| match t.duration_since(std::time::UNIX_EPOCH) {
                Ok(d) => d.as_secs() as i64,
                Err(e) => -(e.duration().as_secs_f64().ceil() as i64),
            })
        };
        let mut oldest = 0;
        let mut oldest_time = i64::MAX;
        for (i, f) in files.iter().enumerate() {
            let t = mtime(f);
            if t < oldest_time {
                oldest_time = t;
                oldest = i;
            }
        }
        let _ = std::fs::remove_file(&files[oldest]);
        files.swap_remove(oldest);
    }
}

/// First useful line of a tool's error output
fn first_error_line(text: &[u8]) -> Option<Vec<u8>> {
    text.split(|&c| c == b'\n').map(glib::strip).find(|l| !l.is_empty()).map(glib::make_valid)
}

/// The "Error: ..." line of a ghostscript output
fn gs_error_line(text: &[u8]) -> Option<Vec<u8>> {
    let start = text.windows(7).position(|w| w == b"Error: ")?;
    let rest = &text[start..];
    let line = &rest[..rest.iter().position(|&c| c == b'\n').unwrap_or(rest.len())];
    Some(glib::make_valid(glib::strip(line)))
}

/// Runs argv in cwd; with output set, a tool that exits with an error but
/// wrote that file counts as successful (dvips on a missing figure)
unsafe fn run_tool(argv: &[Vec<u8>], cwd: &[u8], output: Option<&[u8]>, cancellable: *mut c_void, error: *mut *mut c_void) -> bool {
    let launcher = g_subprocess_launcher_new(SUBPROCESS_STDOUT_PIPE | SUBPROCESS_STDERR_PIPE);
    let cwd = cwd.to_vec();
    let c_cwd = cstring(&cwd);
    g_subprocess_launcher_set_cwd(launcher, c_cwd.as_ptr());
    let v = to_strv(argv);
    let proc_ = g_subprocess_launcher_spawnv(launcher, v as *const *const c_char, error);
    g_object_unref(launcher);
    if proc_.is_null() {
        glib::g_strfreev_notify(v.cast());
        return false;
    }
    let (mut out, mut err): (*mut c_char, *mut c_char) = (null_mut(), null_mut());
    let mut ok = g_subprocess_communicate_utf8(proc_, std::ptr::null(), cancellable, &mut out, &mut err, error) != 0;
    if !ok {
        g_subprocess_force_exit(proc_);
    } else if g_subprocess_get_successful(proc_) == 0 && !output.is_some_and(|o| glib::path_from_bytes(o).is_file()) {
        // gs prints the reason ("Error: /undefinedfilename in ...") on stdout
        // and only "Unrecoverable error" on stderr; dvips uses stderr
        let (o, e) = (cstr(out).unwrap_or_default(), cstr(err));
        let detail = gs_error_line(o).or_else(|| first_error_line(e.filter(|e| !e.is_empty()).unwrap_or(o)));
        let status = g_subprocess_get_exit_status(proc_);
        match detail {
            Some(d) => {
                let d = cstring(&d);
                g_set_error(error, g_io_error_quark(), IO_ERROR_FAILED, tr("%1$s exited with code %2$d: %3$s").as_ptr(), *v, status, d.as_ptr());
            }
            None => g_set_error(error, g_io_error_quark(), IO_ERROR_FAILED, tr("%1$s exited with code %2$d").as_ptr(), *v, status),
        }
        ok = false;
    }
    glib::g_free(out.cast());
    glib::g_free(err.cast());
    g_object_unref(proc_);
    glib::g_strfreev_notify(v.cast());
    ok
}

/// The size and the modification time (seconds) of a file, as stat() gives them
fn stat(path: &[u8]) -> Option<(i64, i64)> {
    let m = std::fs::metadata(glib::path_from_bytes(path)).ok()?;
    #[cfg(unix)]
    let mtime = std::os::unix::fs::MetadataExt::mtime(&m);
    #[cfg(not(unix))]
    let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
    Some((m.len() as i64, mtime))
}

/// # Safety
/// `path` is a C string; `cancellable` NULL or a GCancellable; `error` NULL
/// or a GError location.
pub unsafe extern "C" fn ps_convert_to_pdf(path: *const c_char, source: c_int, last_page: c_int, cancellable: *mut c_void, error: *mut *mut c_void) -> *mut c_char {
    let p = cstr(path).unwrap_or_default();
    let Some((size, mtime)) = stat(p) else {
        g_set_error(error, g_io_error_quark(), IO_ERROR_NOT_FOUND, tr("cannot read %s").as_ptr(), path);
        return null_mut();
    };
    let gs = find_program(c"gs");
    let dvips = if source == SOURCE_DVI { find_program(c"dvips") } else { None };
    let (Some(gs), true) = (gs.clone(), source != SOURCE_DVI || dvips.is_some()) else {
        let missing = if gs.is_none() { c"ghostscript (gs)" } else { c"dvips" };
        g_set_error(error, g_io_error_quark(), IO_ERROR_NOT_FOUND, tr("%s is not installed (the Diagnostics tab of the + menu gives the command)").as_ptr(), missing.as_ptr());
        return null_mut();
    };

    let dir_p = g_build_filename(g_get_user_cache_dir(), c"lookinfiles".as_ptr(), c"convert".as_ptr(), std::ptr::null::<c_char>());
    g_mkdir_with_parents(dir_p, 0o700);
    let dir = glib::take(dir_p).unwrap_or_default();
    let key = cstring(&[p, format!("|{size}|{mtime}|{last_page}").as_bytes()].concat());
    let sum = glib::take(g_compute_checksum_for_string(CHECKSUM_SHA1, key.as_ptr(), -1)).unwrap_or_default();
    let (c_dir, name) = (cstring(&dir), cstring(&[&sum[..], b".pdf"].concat()));
    let out = glib::take(g_build_filename(c_dir.as_ptr(), name.as_ptr(), std::ptr::null::<c_char>())).unwrap_or_default();
    let c_out = cstring(&out);

    if glib::path_from_bytes(&out).is_file() {
        g_utime(c_out.as_ptr(), null_mut()); // most recently used
        return strdup(&out);
    }
    // Keep the .pdf extension: the AppArmor profile of gs (Ubuntu) only lets
    // it create files with known extensions in the home folder
    let part = [&out[..out.len() - 4], b".part.pdf"].concat();
    let abs = glib::take(glib::g_canonicalize_filename(path, std::ptr::null())).unwrap_or_default();
    let dir_of_input = glib::dirname(&abs);
    let mut ok = true;
    let mut gs_input = abs.clone();
    let mut ps_path = None;
    if source == SOURCE_DVI {
        let ps = [&out[..], b".ps"].concat();
        let _ = std::fs::remove_file(glib::path_from_bytes(&ps)); // a leftover must not pass for this run's output
        let argv = dvips_args(dvips.as_deref().unwrap_or_default(), &abs, &ps, last_page);
        ok = run_tool(&argv, &dir_of_input, Some(&ps), cancellable, error);
        gs_input = ps.clone();
        ps_path = Some(ps);
    }
    if ok {
        let lower = abs.to_ascii_lowercase();
        let eps = lower.ends_with(b".eps") || lower.ends_with(b".epsf") || lower.ends_with(b".epsi");
        let argv = gs_args(&gs, &gs_input, &part, eps, if source == SOURCE_DVI { 0 } else { last_page });
        ok = run_tool(&argv, &dir_of_input, None, cancellable, error);
    }
    if let Some(ps) = &ps_path {
        let _ = std::fs::remove_file(glib::path_from_bytes(ps));
    }
    if ok && std::fs::rename(glib::path_from_bytes(&part), glib::path_from_bytes(&out)).is_ok() {
        prune_cache(&dir);
        return strdup(&out);
    }
    if ok && !error.is_null() && (*error).is_null() {
        g_set_error(error, g_io_error_quark(), IO_ERROR_FAILED, tr("cannot store the converted file").as_ptr());
    }
    let _ = std::fs::remove_file(glib::path_from_bytes(&part));
    null_mut()
}
