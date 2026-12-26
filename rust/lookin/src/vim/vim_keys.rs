//! Vim key codes: GDK conversion, normalization, <notation> (vim/vim_keys.rs)

#![forbid(unsafe_code)]

use super::vim_text::{byte, get_char, next, push_char};
use gtk4::gdk::{Key, ModifierType};

pub const VIM_KEY_ESC: u32 = 0xE001;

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

/// Key of a GDK key press, 0 when Vim has no use for it
pub fn vim_key_from_gdk(keyval: Key, state: ModifierType) -> u32 {
    let ctrl_on = state.contains(ModifierType::CONTROL_MASK);
    let alt = state.intersects(ModifierType::ALT_MASK | ModifierType::SUPER_MASK | ModifierType::META_MASK);
    let shift = state.contains(ModifierType::SHIFT_MASK);
    if alt {
        return 0;
    }
    let either = ctrl_on || shift;
    match keyval {
        Key::Escape => return KEY_ESC,
        Key::Return | Key::KP_Enter | Key::ISO_Enter => {
            return if ctrl_on { 0 } else { KEY_CR };
        }
        Key::BackSpace => return if ctrl_on { 0 } else { KEY_BS },
        Key::Tab | Key::KP_Tab => return if either { 0 } else { KEY_TAB },
        Key::ISO_Left_Tab => return 0,
        Key::Delete | Key::KP_Delete => return if ctrl_on { 0 } else { KEY_DEL },
        Key::Left | Key::KP_Left => return if either { 0 } else { KEY_LEFT },
        Key::Right | Key::KP_Right => return if either { 0 } else { KEY_RIGHT },
        Key::Up | Key::KP_Up => return if either { 0 } else { KEY_UP },
        Key::Down | Key::KP_Down => return if either { 0 } else { KEY_DOWN },
        Key::Home | Key::KP_Home => return if either { 0 } else { KEY_HOME },
        Key::End | Key::KP_End => return if either { 0 } else { KEY_END },
        Key::Page_Up | Key::KP_Page_Up => return if either { 0 } else { KEY_PAGEUP },
        Key::Page_Down | Key::KP_Page_Down => {
            return if either { 0 } else { KEY_PAGEDOWN };
        }
        Key::Insert | Key::KP_Insert => return if either { 0 } else { KEY_INSERT },
        _ => {}
    }
    if ctrl_on {
        if shift && keyval != Key::asciicircum && keyval != Key::underscore && keyval != Key::at {
            return 0; // Ctrl+Shift+V and friends stay with GTK
        }
        let lower = keyval.to_lower();
        if let Some(letter) = crate::gdk::ascii(lower).filter(u8::is_ascii_lowercase) {
            return vim_key_normalize(ctrl(letter));
        }
        return match keyval {
            Key::bracketleft => KEY_ESC,
            Key::bracketright => ctrl(b']'),
            Key::backslash => ctrl(b'\\'),
            Key::asciicircum | Key::_6 => ctrl(b'^'),
            Key::underscore | Key::minus => ctrl(b'_'),
            Key::at | Key::_2 | Key::space => ctrl(b'@'),
            _ => 0,
        };
    }
    keyval.to_unicode().filter(|c| !c.is_control()).map_or(0, u32::from)
}

/// Canonical form of a key
pub fn vim_key_normalize(k: u32) -> u32 {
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
pub fn vim_keys_append(s: &mut Vec<u8>, k: u32) {
    push_char(s, k);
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

/// "<Esc>", "<CR>", "<BS>", "<Tab>", "<C-r>", "<lt>"... to a key string
pub fn from_notation(p: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while byte(p, i) != 0 {
        if p[i] == b'<' {
            if let Some(close) = p[i..].iter().position(|&c| c == b'>').map(|c| c + i) {
                if close - i > 1 {
                    // g_ascii_strdown() of the name, up to a NUL inside it
                    let name: Vec<u8> =
                        p[i + 1..close].iter().take_while(|&&c| c != 0).map(|c| c.to_ascii_lowercase()).collect();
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

/// Readable form of a key string ("^[" style for :registers and showcmd)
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
