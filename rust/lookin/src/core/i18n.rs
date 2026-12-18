//! Translations set-up (see i18n.h): the locale from the environment and the
//! directory of the catalogs. The _() macros stay in i18n.h (gettext, GLib);
//! the Rust side translates with crate::gettext.

use crate::glib::{self, Gboolean};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

/// The catalogs' install directory: the Makefile's LOCALEDIR, given to cargo
/// as LOOKIN_LOCALEDIR (the C default otherwise)
const LOCALEDIR: &str = match option_env!("LOOKIN_LOCALEDIR") {
    Some(dir) => dir,
    None => "/usr/local/share/locale",
};

const GETTEXT_PACKAGE: &std::ffi::CStr = c"lookinfiles";
const G_FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;

extern "C" {
    fn g_getenv(variable: *const c_char) -> *const c_char;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_file_test(filename: *const c_char, test: c_int) -> Gboolean;
    fn g_path_get_dirname(file_name: *const c_char) -> *mut c_char;
    fn g_find_program_in_path(program: *const c_char) -> *mut c_char;
}

#[cfg(not(windows))]
extern "C" {
    fn g_file_read_link(filename: *const c_char, error: *mut *mut c_void) -> *mut c_char;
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

/// The directory holding <lang>/LC_MESSAGES/lookinfiles.mo (see i18n.h)
///
/// # Safety
/// `exe_dir` and `fallback` are NULL or C strings
#[no_mangle]
pub unsafe extern "C" fn i18n_locale_dir(exe_dir: *const c_char, fallback: *const c_char) -> *mut c_char {
    let env = g_getenv(c"LOOKINFILES_LOCALEDIR".as_ptr());
    if !env.is_null() && *env != 0 {
        return glib::g_strdup(env);
    }
    if !exe_dir.is_null() {
        let n: *const c_char = null_mut();
        let candidates = [
            g_build_filename(exe_dir, c"build".as_ptr(), c"locale".as_ptr(), n),
            g_build_filename(exe_dir, c"share".as_ptr(), c"locale".as_ptr(), n),
            g_build_filename(exe_dir, c"..".as_ptr(), c"share".as_ptr(), c"locale".as_ptr(), n),
        ];
        let mut found: *mut c_char = null_mut();
        for c in candidates {
            if found.is_null() && g_file_test(c, G_FILE_TEST_IS_DIR) != 0 {
                found = c;
            } else {
                glib::g_free(c.cast());
            }
        }
        if !found.is_null() {
            return found;
        }
    }
    glib::g_strdup(fallback)
}

/// The running executable's path, NULL if not known
#[cfg(not(windows))]
unsafe fn executable_path() -> *mut c_char {
    g_file_read_link(c"/proc/self/exe".as_ptr(), null_mut())
}

/// The running executable's path, NULL if not known
#[cfg(windows)]
unsafe fn executable_path() -> *mut c_char {
    const MAX_PATH: u32 = 260;
    let mut wpath = [0u16; MAX_PATH as usize];
    let n = GetModuleFileNameW(null_mut(), wpath.as_mut_ptr(), MAX_PATH);
    if n > 0 && n < MAX_PATH {
        glib::g_utf16_to_utf8(wpath.as_ptr(), n as std::ffi::c_long, null_mut(), null_mut(), null_mut())
    } else {
        null_mut()
    }
}

/// The running executable's directory, NULL if it cannot be found
unsafe fn executable_dir(argv0: *const c_char) -> *mut c_char {
    let mut exe = executable_path();
    if exe.is_null() && !argv0.is_null() {
        exe = g_find_program_in_path(argv0);
    }
    if exe.is_null() {
        return null_mut();
    }
    let dir = g_path_get_dirname(exe);
    glib::g_free(exe.cast());
    dir
}

/// Set the locale and bind the catalogs (first thing in main())
///
/// # Safety
/// `argv0` is NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn i18n_init(argv0: *const c_char) {
    libc::setlocale(libc::LC_ALL, c"".as_ptr());
    let exe_dir = executable_dir(argv0);
    let fallback = glib::cstring(LOCALEDIR.as_bytes());
    let dir = i18n_locale_dir(exe_dir, fallback.as_ptr());
    bindtextdomain(GETTEXT_PACKAGE.as_ptr(), dir);
    bind_textdomain_codeset(GETTEXT_PACKAGE.as_ptr(), c"UTF-8".as_ptr());
    textdomain(GETTEXT_PACKAGE.as_ptr());
    glib::g_free(dir.cast());
    glib::g_free(exe_dir.cast());
}
