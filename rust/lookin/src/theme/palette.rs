//! Application colours by role (src/theme/palette.h)

use crate::glib::{self, cstr, strdup, Gboolean};
use std::sync::Mutex;
use std::ffi::{c_char, c_int};

include!(concat!(env!("OUT_DIR"), "/palette_roles.rs"));

const COUNT: usize = ROLES.len();
/// Number of palette roles
pub const PAL_COUNT: c_int = COUNT as c_int;

/// Current values; an empty entry means the default (global, not per
/// thread: a worker thread may read the palette too)
static CURRENT: Mutex<[[u8; 8]; COUNT]> = Mutex::new([[0; 8]; COUNT]);

fn with_current<R>(f: impl FnOnce(&mut [[u8; 8]; COUNT]) -> R) -> R {
    f(&mut CURRENT.lock().unwrap_or_else(|e| e.into_inner()))
}

fn valid_role(role: c_int) -> Option<usize> {
    usize::try_from(role).ok().filter(|&r| r < COUNT)
}

/// The value of a role as a C string, valid until the role changes (the
/// static storage of the role, or its default)
fn color(role: usize) -> *const c_char {
    with_current(|cur| if cur[role][0] != 0 { cur[role].as_ptr().cast() } else { ROLES[role].1.as_ptr() })
}

/// The value of a role as bytes ("#rrggbb")
pub fn color_bytes(role: usize) -> Vec<u8> {
    with_current(|cur| {
        let c = if cur[role][0] != 0 { &cur[role][..] } else { ROLES[role].1.to_bytes() };
        c.iter().take_while(|&&b| b != 0).copied().collect()
    })
}

#[no_mangle]
pub extern "C" fn palette_color(role: c_int) -> *const c_char {
    match valid_role(role) {
        Some(r) => color(r),
        None => {
            glib::return_if_fail_warning(c"palette_color", c"valid_role(role)");
            c"#ff00ff".as_ptr()
        }
    }
}

/// # Safety
/// `r`, `g` and `b` are valid.
#[no_mangle]
pub unsafe extern "C" fn palette_rgb(role: c_int, r: *mut f64, g: *mut f64, b: *mut f64) {
    let c = cstr(palette_color(role)).unwrap_or_default();
    let hex = &c[1.min(c.len())..];
    let digits = hex.iter().take_while(|c| c.is_ascii_hexdigit()).count();
    let v = std::str::from_utf8(&hex[..digits]).ok().and_then(|s| u64::from_str_radix(s, 16).ok()).unwrap_or(0) as u32;
    *r = ((v >> 16) & 0xff) as f64 / 255.0;
    *g = ((v >> 8) & 0xff) as f64 / 255.0;
    *b = (v & 0xff) as f64 / 255.0;
}

/// The colour of a role as cairo components 0 to 1 (palette_rgb())
pub fn rgb(role: usize) -> (f64, f64, f64) {
    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
    // SAFETY: valid pointers
    unsafe { palette_rgb(role as c_int, &mut r, &mut g, &mut b) };
    (r, g, b)
}

fn info(role: c_int, function: &std::ffi::CStr, field: usize) -> *const c_char {
    match valid_role(role) {
        Some(r) => [ROLES[r].0, ROLES[r].1, ROLES[r].2][field].as_ptr(),
        None => {
            glib::return_if_fail_warning(function, c"valid_role(role)");
            std::ptr::null()
        }
    }
}

#[no_mangle]
pub extern "C" fn palette_name(role: c_int) -> *const c_char {
    info(role, c"palette_name", 0)
}

#[no_mangle]
pub extern "C" fn palette_default(role: c_int) -> *const c_char {
    info(role, c"palette_default", 1)
}

#[no_mangle]
pub extern "C" fn palette_description(role: c_int) -> *const c_char {
    info(role, c"palette_description", 2)
}

/// The role of a name
pub fn lookup(name: &[u8]) -> Option<usize> {
    ROLES.iter().position(|r| r.0.to_bytes() == name)
}

/// # Safety
/// `name` is NULL or a C string; `role` is NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn palette_lookup(name: *const c_char, role: *mut c_int) -> Gboolean {
    match cstr(name).and_then(lookup) {
        Some(r) => {
            if !role.is_null() {
                *role = r as c_int;
            }
            1
        }
        None => 0,
    }
}

/// "#rgb" / "#rrggbb" (any case) as "#rrggbb"
pub fn parse_color(value: &[u8]) -> Option<[u8; 8]> {
    let hex = value.strip_prefix(b"#")?;
    if !(hex.len() == 3 || hex.len() == 6) || !hex.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let mut out = [0u8; 8];
    out[0] = b'#';
    for i in 0..6 {
        // #abc is #aabbcc
        let c = if hex.len() == 3 { hex[i / 2] } else { hex[i] };
        out[1 + i] = c.to_ascii_lowercase();
    }
    Some(out)
}

/// # Safety
/// `value` is NULL or a C string; `out` holds 8 bytes.
#[no_mangle]
pub unsafe extern "C" fn palette_parse_color(value: *const c_char, out: *mut c_char) -> Gboolean {
    match cstr(value).and_then(parse_color) {
        Some(c) => {
            std::ptr::copy_nonoverlapping(c.as_ptr(), out as *mut u8, 8);
            1
        }
        None => 0,
    }
}

/// # Safety
/// `value` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn palette_set(role: c_int, value: *const c_char) -> Gboolean {
    let Some(r) = valid_role(role) else {
        glib::return_if_fail_warning(c"palette_set", c"valid_role(role)");
        return 0;
    };
    match cstr(value).and_then(parse_color) {
        Some(c) => {
            with_current(|cur| cur[r] = c);
            1
        }
        None => 0,
    }
}

#[no_mangle]
pub extern "C" fn palette_reset() {
    with_current(|cur| *cur = [[0; 8]; COUNT]);
}

#[no_mangle]
pub extern "C" fn palette_css_defines() -> *mut c_char {
    let mut css = Vec::new();
    for (r, role) in ROLES.iter().enumerate() {
        css.extend_from_slice(b"@define-color ");
        css.extend_from_slice(role.0.to_bytes());
        css.push(b' ');
        css.extend_from_slice(&color_bytes(r));
        css.extend_from_slice(b";\n");
    }
    strdup(&css)
}

/// Copy of text with each "@name" of a role replaced by its value
pub fn expand(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut p = 0;
    while p < text.len() {
        if text[p] == b'@' {
            let end = p + 1 + text[p + 1..].iter().take_while(|&&c| c.is_ascii_alphanumeric() || c == b'_').count();
            if let Some(r) = lookup(&text[p + 1..end]) {
                out.extend_from_slice(&color_bytes(r));
                p = end;
                continue;
            }
        }
        out.push(text[p]);
        p += 1;
    }
    out
}

/// # Safety
/// `text` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn palette_expand(text: *const c_char) -> *mut c_char {
    match cstr(text) {
        Some(t) => strdup(&expand(t)),
        None => {
            glib::return_if_fail_warning(c"palette_expand", c"text != NULL");
            std::ptr::null_mut()
        }
    }
}
