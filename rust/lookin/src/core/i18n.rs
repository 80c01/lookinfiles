//! Translations set-up (see i18n.h): the locale from the environment and the
//! directory of the catalogs. The _() macros stay in i18n.h (gettext, GLib);
//! the Rust side translates with crate::gettext.

use crate::glib;
use std::ffi::{c_char, CStr};
#[cfg(windows)]
use std::ffi::c_void;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::ptr::null_mut;

/// The catalogs' install directory: the Makefile's LOCALEDIR, given to cargo
/// as LOOKIN_LOCALEDIR (the C default otherwise)
const LOCALEDIR: &str = match option_env!("LOOKIN_LOCALEDIR") {
    Some(dir) => dir,
    None => "/usr/local/share/locale",
};

const GETTEXT_PACKAGE: &CStr = c"lookinfiles";

#[cfg(not(windows))]
extern "C" {
    fn bindtextdomain(domain: *const c_char, dir: *const c_char) -> *mut c_char;
    fn bind_textdomain_codeset(domain: *const c_char, codeset: *const c_char) -> *mut c_char;
    fn textdomain(domain: *const c_char) -> *mut c_char;
}

// MinGW's libintl.h renames them to libintl_*
#[cfg(windows)]
extern "C" {
    #[link_name = "libintl_bindtextdomain"]
    fn bindtextdomain(domain: *const c_char, dir: *const c_char) -> *mut c_char;
    #[link_name = "libintl_bind_textdomain_codeset"]
    fn bind_textdomain_codeset(domain: *const c_char, codeset: *const c_char) -> *mut c_char;
    #[link_name = "libintl_textdomain"]
    fn textdomain(domain: *const c_char) -> *mut c_char;
}

#[cfg(windows)]
extern "system" {
    fn GetModuleFileNameW(module: *mut c_void, name: *mut u16, size: u32) -> u32;
}

/// The directory holding <lang>/LC_MESSAGES/lookinfiles.mo (see i18n.h):
/// $LOOKINFILES_LOCALEDIR, else build/locale, share/locale or
/// ../share/locale next to the executable, else fallback
pub fn locale_dir(exe_dir: Option<&Path>, fallback: &Path) -> PathBuf {
    if let Some(env) = std::env::var_os("LOOKINFILES_LOCALEDIR").filter(|e| !e.is_empty()) {
        return PathBuf::from(env);
    }
    if let Some(exe_dir) = exe_dir {
        let candidates = [&["build", "locale"][..], &["share", "locale"], &["..", "share", "locale"]];
        if let Some(found) = candidates.iter().map(|parts| parts.iter().fold(exe_dir.to_path_buf(), |p, part| p.join(part))).find(|c| c.is_dir()) {
            return found;
        }
    }
    fallback.to_path_buf()
}

/// The running executable's path, if known
#[cfg(not(windows))]
fn executable_path() -> Option<PathBuf> {
    std::fs::read_link("/proc/self/exe").ok()
}

/// The running executable's path, NULL if not known
#[cfg(windows)]
unsafe fn executable_path_c() -> *mut c_char {
    const MAX_PATH: u32 = 260;
    let mut wpath = [0u16; MAX_PATH as usize];
    let n = GetModuleFileNameW(null_mut(), wpath.as_mut_ptr(), MAX_PATH);
    if n > 0 && n < MAX_PATH {
        glib::g_utf16_to_utf8(wpath.as_ptr(), n as std::ffi::c_long, null_mut(), null_mut(), null_mut())
    } else {
        null_mut()
    }
}

/// The running executable's path, if known
#[cfg(windows)]
fn executable_path() -> Option<PathBuf> {
    // SAFETY: a new string or NULL, taken
    unsafe { glib::take(executable_path_c()) }.map(|p| glib::path_from_bytes(&p))
}

/// The running executable's directory, if it can be found
fn executable_dir(argv0: Option<&CStr>) -> Option<PathBuf> {
    let exe = executable_path().or_else(|| gtk4::glib::find_program_in_path(glib::path_from_bytes(argv0?.to_bytes())))?;
    // g_path_get_dirname(): "." for a bare name
    Some(exe.parent().filter(|d| !d.as_os_str().is_empty()).map_or_else(|| PathBuf::from("."), Path::to_path_buf))
}

/// Set the locale and bind the catalogs (first thing in main())
pub fn i18n_init(argv0: Option<&CStr>) {
    let exe_dir = executable_dir(argv0);
    let dir = glib::cstring(&glib::path_bytes(&locale_dir(exe_dir.as_deref(), Path::new(LOCALEDIR))));
    // SAFETY: C strings; the results are GLib's and libintl's
    unsafe {
        libc::setlocale(libc::LC_ALL, c"".as_ptr());
        bindtextdomain(GETTEXT_PACKAGE.as_ptr(), dir.as_ptr());
        bind_textdomain_codeset(GETTEXT_PACKAGE.as_ptr(), c"UTF-8".as_ptr());
        textdomain(GETTEXT_PACKAGE.as_ptr());
    }
}
