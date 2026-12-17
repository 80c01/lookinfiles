//! Vim key codes: GDK conversion, normalization, <notation> (src/vim/vim_keys.h)

use super::vim_text::{byte, get_char, next, push_char};
use crate::glib::{cstr, strdup};
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use std::ffi::{c_char, c_int, c_uint};

pub const KEY_ESC: u32 = 0xE001;
pub const KEY_CR: u32 = 0xE002;
pub const KEY_BS: u32 = 0xE003;
pub const KEY_TAB: u32 = 0xE004;
pub const KEY_DEL: u32 = 0xE005;
pub const KEY_LEFT: u32 = 0xE006;
pub const KEY_RIGHT: u32 = 0xE007;
pub const KEY_UP: u32 = 0xE008;
pub const KEY_DOWN: u32 = 0xE009;
pub const KEY_HOME: u32 = 0xE00A;
pub const KEY_END: u32 = 0xE00B;
pub const KEY_PAGEUP: u32 = 0xE00C;
pub const KEY_PAGEDOWN: u32 = 0xE00D;
pub const KEY_INSERT: u32 = 0xE00E;
pub const KEY_NL: u32 = b'\n' as u32;

/// VIM_KEY_CTRL(c)
pub const fn ctrl(c: u8) -> u32 {
    0xE100 + c as u32
}

/// VIM_KEY_IS_CTRL(k)
pub const fn is_ctrl(k: u32) -> bool {
    k >= 0xE100 && k < 0xE180
}

/// VIM_KEY_IS_SPECIAL(k)
pub const fn is_special(k: u32) -> bool {
    k >= 0xE000 && k < 0xE200
}

const fn key(k: c_int) -> c_uint {
    k as c_uint
}

/// Key of a GDK key press, 0 when Vim has no use for it
#[no_mangle]
pub extern "C" fn vim_key_from_gdk(keyval: c_uint, state: gdk::GdkModifierType) -> u32 {
    let ctrl_on = state & gdk::GDK_CONTROL_MASK != 0;
    let alt = state & (gdk::GDK_ALT_MASK | gdk::GDK_SUPER_MASK | gdk::GDK_META_MASK) != 0;
    let shift = state & gdk::GDK_SHIFT_MASK != 0;
    if alt {
        return 0;
    }
    let either = ctrl_on || shift;
    match keyval {
        v if v == key(gdk::GDK_KEY_Escape) => return KEY_ESC,
        v if v == key(gdk::GDK_KEY_Return) || v == key(gdk::GDK_KEY_KP_Enter) || v == key(gdk::GDK_KEY_ISO_Enter) => {
            return if ctrl_on { 0 } else { KEY_CR };
        }
        v if v == key(gdk::GDK_KEY_BackSpace) => return if ctrl_on { 0 } else { KEY_BS },
        v if v == key(gdk::GDK_KEY_Tab) || v == key(gdk::GDK_KEY_KP_Tab) => return if either { 0 } else { KEY_TAB },
        v if v == key(gdk::GDK_KEY_ISO_Left_Tab) => return 0,
        v if v == key(gdk::GDK_KEY_Delete) || v == key(gdk::GDK_KEY_KP_Delete) => return if ctrl_on { 0 } else { KEY_DEL },
        v if v == key(gdk::GDK_KEY_Left) || v == key(gdk::GDK_KEY_KP_Left) => return if either { 0 } else { KEY_LEFT },
        v if v == key(gdk::GDK_KEY_Right) || v == key(gdk::GDK_KEY_KP_Right) => return if either { 0 } else { KEY_RIGHT },
        v if v == key(gdk::GDK_KEY_Up) || v == key(gdk::GDK_KEY_KP_Up) => return if either { 0 } else { KEY_UP },
        v if v == key(gdk::GDK_KEY_Down) || v == key(gdk::GDK_KEY_KP_Down) => return if either { 0 } else { KEY_DOWN },
        v if v == key(gdk::GDK_KEY_Home) || v == key(gdk::GDK_KEY_KP_Home) => return if either { 0 } else { KEY_HOME },
        v if v == key(gdk::GDK_KEY_End) || v == key(gdk::GDK_KEY_KP_End) => return if either { 0 } else { KEY_END },
        v if v == key(gdk::GDK_KEY_Page_Up) || v == key(gdk::GDK_KEY_KP_Page_Up) => return if either { 0 } else { KEY_PAGEUP },
        v if v == key(gdk::GDK_KEY_Page_Down) || v == key(gdk::GDK_KEY_KP_Page_Down) => {
            return if either { 0 } else { KEY_PAGEDOWN };
        }
        v if v == key(gdk::GDK_KEY_Insert) || v == key(gdk::GDK_KEY_KP_Insert) => return if either { 0 } else { KEY_INSERT },
        _ => {}
    }
    if ctrl_on {
        if shift && keyval != key(gdk::GDK_KEY_asciicircum) && keyval != key(gdk::GDK_KEY_underscore) && keyval != key(gdk::GDK_KEY_at) {
            return 0; // Ctrl+Shift+V and friends stay with GTK
        }
        // SAFETY: a plain conversion of GDK
        let lower = unsafe { gdk::gdk_keyval_to_lower(keyval) };
        if lower >= key(gdk::GDK_KEY_a) && lower <= key(gdk::GDK_KEY_z) {
            return vim_key_normalize(ctrl(b'a' + (lower - key(gdk::GDK_KEY_a)) as u8));
        }
        return match keyval {
            v if v == key(gdk::GDK_KEY_bracketleft) => KEY_ESC,
            v if v == key(gdk::GDK_KEY_bracketright) => ctrl(b']'),
            v if v == key(gdk::GDK_KEY_backslash) => ctrl(b'\\'),
            v if v == key(gdk::GDK_KEY_asciicircum) || v == key(gdk::GDK_KEY_6) => ctrl(b'^'),
            v if v == key(gdk::GDK_KEY_underscore) || v == key(gdk::GDK_KEY_minus) => ctrl(b'_'),
            v if v == key(gdk::GDK_KEY_at) || v == key(gdk::GDK_KEY_2) || v == key(gdk::GDK_KEY_space) => ctrl(b'@'),
            _ => 0,
        };
    }
    // SAFETY: plain conversions of GDK and GLib
    let uc = unsafe { gdk::gdk_keyval_to_unicode(keyval) };
    if uc == 0 || unsafe { glib::g_unichar_iscntrl(uc) } != 0 {
        return 0;
    }
    uc
}

/// Canonical form of a key
#[no_mangle]
pub extern "C" fn vim_key_normalize(k: u32) -> u32 {
    match k {
        0x1b => KEY_ESC,
        0x0d => KEY_CR,
        0x08 | 0x7f => KEY_BS,
        0x09 => KEY_TAB,
        0x0a => KEY_NL,
        0x01..=0x1a => ctrl(b'a' + (k - 1) as u8),
        0x00 => ctrl(b'@'),
        0x1c => ctrl(b'\\'),
        0x1d => ctrl(b']'),
        0x1e => ctrl(b'^'),
        0x1f => ctrl(b'_'),
        _ if k == ctrl(b'[') => KEY_ESC,
        _ if k == ctrl(b'm') => KEY_CR,
        _ if k == ctrl(b'h') => KEY_BS,
        _ if k == ctrl(b'i') => KEY_TAB,
        _ if k == ctrl(b'j') => KEY_NL,
        _ => k,
    }
}

/// Append one key to a key string
///
/// # Safety
/// `s` is a GString.
#[no_mangle]
pub unsafe extern "C" fn vim_keys_append(s: *mut glib::GString, k: u32) {
    glib::g_string_append_unichar(s, k);
}

const NAMED_KEYS: &[(&[u8], u32)] = &[
    (b"esc", KEY_ESC),
    (b"cr", KEY_CR),
    (b"enter", KEY_CR),
    (b"return", KEY_CR),
    (b"bs", KEY_BS),
    (b"tab", KEY_TAB),
    (b"del", KEY_DEL),
    (b"left", KEY_LEFT),
    (b"right", KEY_RIGHT),
    (b"up", KEY_UP),
    (b"down", KEY_DOWN),
    (b"home", KEY_HOME),
    (b"end", KEY_END),
    (b"pageup", KEY_PAGEUP),
    (b"pagedown", KEY_PAGEDOWN),
    (b"insert", KEY_INSERT),
    (b"nl", KEY_NL),
    (b"lt", b'<' as u32),
    (b"space", b' ' as u32),
    (b"bar", b'|' as u32),
];

/// "<Esc>", "<C-r>", "<lt>"... to a key string
pub fn from_notation(p: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while byte(p, i) != 0 {
        if p[i] == b'<' {
            if let Some(close) = p[i..].iter().position(|&c| c == b'>').map(|c| c + i) {
                if close - i > 1 {
                    // g_ascii_strdown() of the name, up to a NUL inside it
                    let name: Vec<u8> = p[i + 1..close].iter().take_while(|&&c| c != 0).map(|c| c.to_ascii_lowercase()).collect();
                    let mut k = 0;
                    if byte(&name, 0) == b'c' && byte(&name, 1) == b'-' && byte(&name, 2) != 0 && byte(&name, 3) == 0 {
                        // VIM_KEY_CTRL() of a gchar: a byte >= 0x80 is negative
                        k = vim_key_normalize(0xE100u32.wrapping_add(name[2] as i8 as i32 as u32));
                    } else {
                        for (n, key) in NAMED_KEYS {
                            if *n == name.as_slice() {
                                k = *key;
                            }
                        }
                    }
                    if k != 0 {
                        push_char(&mut out, k);
                        i = close + 1;
                        continue;
                    }
                }
            }
        }
        let c = get_char(p, i);
        push_char(&mut out, vim_key_normalize(c));
        i = next(p, i);
    }
    out
}

/// "<Esc>", "<CR>", "<BS>", "<Tab>", "<C-r>", "<lt>"... to a key string
///
/// # Safety
/// `notation` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn vim_keys_from_notation(notation: *const c_char) -> *mut c_char {
    strdup(&from_notation(cstr(notation).unwrap_or_default()))
}

/// Readable form of a key string
pub fn to_display(keys: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while byte(keys, i) != 0 {
        let k = get_char(keys, i);
        let named: &[u8] = match k {
            KEY_ESC => b"^[",
            KEY_CR => b"^M",
            KEY_BS => b"^H",
            KEY_TAB => b"^I",
            KEY_NL => b"^J",
            KEY_DEL => b"<Del>",
            KEY_LEFT => b"<Left>",
            KEY_RIGHT => b"<Right>",
            KEY_UP => b"<Up>",
            KEY_DOWN => b"<Down>",
            KEY_HOME => b"<Home>",
            KEY_END => b"<End>",
            KEY_PAGEUP => b"<PageUp>",
            KEY_PAGEDOWN => b"<PageDown>",
            KEY_INSERT => b"<Insert>",
            _ => b"",
        };
        if !named.is_empty() {
            out.extend_from_slice(named);
        } else if is_ctrl(k) {
            out.push(b'^');
            out.push(((k - 0xE100) as u8).to_ascii_uppercase());
        } else {
            push_char(&mut out, k);
        }
        i = next(keys, i);
    }
    out
}

/// Readable form of a key string ("^[" style for :registers and showcmd)
///
/// # Safety
/// `keys` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn vim_keys_to_display(keys: *const c_char) -> *mut c_char {
    strdup(&to_display(cstr(keys).unwrap_or_default()))
}
