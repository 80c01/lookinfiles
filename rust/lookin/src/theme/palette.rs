//! Application colours by role (src/theme/palette.h)

#![forbid(unsafe_code)]

use crate::glib;
use std::ffi::{c_int, CStr};
use std::sync::Mutex;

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

/// A colour of the palette: "#rrggbb", also a C string (as_ptr())
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PaletteColor([u8; 8]);

impl PaletteColor {
    /// "#rrggbb"
    pub fn as_str(&self) -> &str {
        self.to_str().unwrap_or("")
    }
}

impl std::ops::Deref for PaletteColor {
    type Target = CStr;
    fn deref(&self) -> &CStr {
        CStr::from_bytes_until_nul(&self.0).unwrap_or_default()
    }
}

impl std::fmt::Debug for PaletteColor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::fmt::Display for PaletteColor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The value of a role (the role's colour set, or its default)
fn color(role: usize) -> PaletteColor {
    with_current(|cur| {
        if cur[role][0] != 0 {
            PaletteColor(cur[role])
        } else {
            let mut c = [0u8; 8];
            let d = ROLES[role].1.to_bytes();
            c[..d.len().min(7)].copy_from_slice(&d[..d.len().min(7)]);
            PaletteColor(c)
        }
    })
}

/// The value of a role as bytes ("#rrggbb")
pub fn color_bytes(role: usize) -> Vec<u8> {
    color(role).to_bytes().to_vec()
}

/// The colour of a role (PAL_...), "#rrggbb"
pub fn palette_color(role: c_int) -> PaletteColor {
    match valid_role(role) {
        Some(r) => color(r),
        None => {
            glib::return_if_fail_warning(c"palette_color", c"valid_role(role)");
            PaletteColor(*b"#ff00ff\0")
        }
    }
}

/// The colour of a role as cairo components 0 to 1
pub fn palette_rgb(role: c_int) -> (f64, f64, f64) {
    let c = palette_color(role);
    let c = c.to_bytes();
    let hex = &c[1.min(c.len())..];
    let digits = hex.iter().take_while(|c| c.is_ascii_hexdigit()).count();
    let v = std::str::from_utf8(&hex[..digits]).ok().and_then(|s| u64::from_str_radix(s, 16).ok()).unwrap_or(0) as u32;
    (((v >> 16) & 0xff) as f64 / 255.0, ((v >> 8) & 0xff) as f64 / 255.0, (v & 0xff) as f64 / 255.0)
}

/// The colour of a role (PAL_...) as cairo components 0 to 1
pub fn rgb(role: usize) -> (f64, f64, f64) {
    palette_rgb(role as c_int)
}

fn info(role: c_int, function: &CStr, field: usize) -> &'static CStr {
    match valid_role(role) {
        Some(r) => [ROLES[r].0, ROLES[r].1, ROLES[r].2][field],
        None => {
            glib::return_if_fail_warning(function, c"valid_role(role)");
            c""
        }
    }
}

/// The name of a role ("accent"), "" for no role
pub fn palette_name(role: c_int) -> &'static CStr {
    info(role, c"palette_name", 0)
}

/// The default colour of a role, "" for no role
pub fn palette_default(role: c_int) -> &'static CStr {
    info(role, c"palette_default", 1)
}

/// What a role colours, "" for no role
pub fn palette_description(role: c_int) -> &'static CStr {
    info(role, c"palette_description", 2)
}

/// The role of a name ("accent": PAL_ACCENT)
pub fn palette_lookup(name: &[u8]) -> Option<usize> {
    ROLES.iter().position(|r| r.0.to_bytes() == name)
}

/// "#rgb" / "#rrggbb" (any case) as "#rrggbb" (NUL-terminated)
pub fn palette_parse_color(value: &[u8]) -> Option<[u8; 8]> {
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

/// Set the colour of a role ("#rgb" or "#rrggbb"); false, changing
/// nothing, for another value
pub fn palette_set(role: c_int, value: &[u8]) -> bool {
    let Some(r) = valid_role(role) else {
        glib::return_if_fail_warning(c"palette_set", c"valid_role(role)");
        return false;
    };
    match palette_parse_color(value) {
        Some(c) => {
            with_current(|cur| cur[r] = c);
            true
        }
        None => false,
    }
}

/// Every role back to its default
pub fn palette_reset() {
    with_current(|cur| *cur = [[0; 8]; COUNT]);
}

/// The CSS defining each role as a colour: "@define-color accent #...;"
pub fn palette_css_defines() -> Vec<u8> {
    let mut css = Vec::new();
    for (r, role) in ROLES.iter().enumerate() {
        css.extend_from_slice(b"@define-color ");
        css.extend_from_slice(role.0.to_bytes());
        css.push(b' ');
        css.extend_from_slice(&color_bytes(r));
        css.extend_from_slice(b";\n");
    }
    css
}

/// Copy of text with each "@name" of a role replaced by its value
pub fn palette_expand(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut p = 0;
    while p < text.len() {
        if text[p] == b'@' {
            let end = p + 1 + text[p + 1..].iter().take_while(|&&c| c.is_ascii_alphanumeric() || c == b'_').count();
            if let Some(r) = palette_lookup(&text[p + 1..end]) {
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
