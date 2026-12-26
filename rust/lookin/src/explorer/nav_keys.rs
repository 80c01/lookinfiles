//! Navigation keys of the explorer and viewer panels in each global mode
//! (explorer/nav_keys.rs)

#![forbid(unsafe_code)]

use crate::gdk::{key, to_lower, ALT_MASK, CONTROL_MASK, SHIFT_MASK};
use std::ffi::{c_int, CStr};

/// NavStyle
pub const NAV_STYLE_NOTEPAD: c_int = 0;
pub const NAV_STYLE_VIM: c_int = 1;
pub const NAV_STYLE_EMACS: c_int = 2;

/// NavPrefix
pub const NAV_PREFIX_NONE: c_int = 0;
pub const NAV_PREFIX_CTRL_W: c_int = 3;

/// NavAction
pub const NAV_NONE: c_int = 0;
pub const NAV_FORWARD: c_int = 5;
pub const NAV_BACKWARD: c_int = 6;
pub const NAV_PANEL_NEXT: c_int = 19;
pub const NAV_PANEL_PREV: c_int = 20;
pub const NAV_TAB_NEXT: c_int = 23;
pub const NAV_TAB_PREV: c_int = 24;
pub const NAV_TAB_CLOSE: c_int = 25;
pub const NAV_QUICK_OPEN: c_int = 26;
pub const NAV_WORKSPACE_SYMBOLS: c_int = 27;

/// NavSearchKey
pub const NAV_SEARCH_KEY_NEXT: c_int = 1;
pub const NAV_SEARCH_KEY_PREV: c_int = 2;
pub const NAV_SEARCH_KEY_ACCEPT: c_int = 3;
pub const NAV_SEARCH_KEY_CANCEL: c_int = 4;

// NavStyle
pub const NOTEPAD: c_int = 0;
pub const VIM: c_int = 1;
pub const EMACS: c_int = 2;

// NavPrefix
pub const PREFIX_NONE: c_int = 0;
pub const PREFIX_G: c_int = 1;
pub const PREFIX_Z: c_int = 2;
pub const PREFIX_CTRL_W: c_int = 3;
pub const PREFIX_CTRL_X: c_int = 4;
pub const PREFIX_META_G: c_int = 5;

// NavAction
pub const NONE: c_int = 0;
pub const PENDING: c_int = 1;
pub const CANCEL: c_int = 2;
pub const DOWN: c_int = 3;
pub const UP: c_int = 4;
pub const FORWARD: c_int = 5;
pub const BACKWARD: c_int = 6;
pub const FIRST: c_int = 7;
pub const LAST: c_int = 8;
pub const PAGE_DOWN: c_int = 9;
pub const PAGE_UP: c_int = 10;
pub const CENTER: c_int = 11;
pub const TOP: c_int = 12;
pub const BOTTOM: c_int = 13;
pub const RECENTER: c_int = 14;
pub const SEARCH: c_int = 15;
pub const SEARCH_BACKWARD: c_int = 16;
pub const SEARCH_NEXT: c_int = 17;
pub const SEARCH_PREV: c_int = 18;
pub const PANEL_NEXT: c_int = 19;
pub const PANEL_PREV: c_int = 20;
pub const OPEN_DEDICATED: c_int = 21;
pub const DISPLAY_DEDICATED: c_int = 22;
pub const TAB_NEXT: c_int = 23;
pub const TAB_PREV: c_int = 24;
pub const TAB_CLOSE: c_int = 25;
pub const QUICK_OPEN: c_int = 26;
pub const WORKSPACE_SYMBOLS: c_int = 27;

// NavSearchKey
const SEARCH_KEY_NONE: c_int = 0;
const SEARCH_KEY_NEXT: c_int = 1;
const SEARCH_KEY_PREV: c_int = 2;
const SEARCH_KEY_ACCEPT: c_int = 3;
const SEARCH_KEY_CANCEL: c_int = 4;

const CTRL_ALT: u32 = CONTROL_MASK | ALT_MASK;

/// The ASCII character of a key value, 0 for other keys
fn ascii(keyval: u32) -> u8 {
    if keyval < 0x80 {
        keyval as u8
    } else {
        0
    }
}

/// Shift, Control, Alt... pressed alone: keeps a pending prefix
fn is_modifier_key(keyval: u32) -> bool {
    (key::SHIFT_L..=key::HYPER_R).contains(&keyval)
        || keyval == key::ISO_LEVEL3_SHIFT
        || keyval == key::ISO_LEVEL5_SHIFT
}

/// Second key of Vim Ctrl+W: next panel, previous panel, c closes the tab
fn vim_window_key(keyval: u32) -> c_int {
    match keyval {
        key::RIGHT | key::DOWN => return PANEL_NEXT,
        key::LEFT | key::UP => return PANEL_PREV,
        _ => {}
    }
    match ascii(keyval) {
        b'w' | b'l' | b'j' => PANEL_NEXT,
        b'W' | b'h' | b'k' | b'p' => PANEL_PREV,
        b'c' => TAB_CLOSE,
        _ => CANCEL,
    }
}

/// Arrows, Home / End, Page Up / Down: the same in every mode
fn universal_key(keyval: u32) -> c_int {
    match keyval {
        key::DOWN | key::KP_DOWN => DOWN,
        key::UP | key::KP_UP => UP,
        key::RIGHT | key::KP_RIGHT => FORWARD,
        key::LEFT | key::KP_LEFT => BACKWARD,
        key::HOME | key::KP_HOME => FIRST,
        key::END | key::KP_END => LAST,
        key::PAGE_DOWN | key::KP_PAGE_DOWN => PAGE_DOWN,
        key::PAGE_UP | key::KP_PAGE_UP => PAGE_UP,
        _ => NONE,
    }
}

/// Ctrl+PgDn / Ctrl+PgUp: next / previous tab (Vim and Notepad)
fn ctrl_page_key(keyval: u32, state: u32) -> c_int {
    if state & (CTRL_ALT | SHIFT_MASK) != CONTROL_MASK {
        return NONE;
    }
    match keyval {
        key::PAGE_DOWN | key::KP_PAGE_DOWN => TAB_NEXT,
        key::PAGE_UP | key::KP_PAGE_UP => TAB_PREV,
        _ => NONE,
    }
}

/// Vim letter keys without Ctrl / Alt (Vim mode only)
fn vim_plain_key(prefix: c_int, keyval: u32, next: &mut c_int) -> c_int {
    match ascii(keyval) {
        b'j' => DOWN,
        b'k' => UP,
        b'l' => FORWARD,
        b'h' => BACKWARD,
        b'G' => LAST,
        b'g' if prefix == PREFIX_G => FIRST,
        b'g' => {
            *next = PREFIX_G;
            PENDING
        }
        b'z' if prefix == PREFIX_Z => CENTER,
        b'z' => {
            *next = PREFIX_Z;
            PENDING
        }
        b't' if prefix == PREFIX_G => TAB_NEXT,
        b't' if prefix == PREFIX_Z => TOP,
        b't' => OPEN_DEDICATED,
        b'T' if prefix == PREFIX_G => TAB_PREV,
        b'b' if prefix == PREFIX_Z => BOTTOM,
        b'/' => SEARCH,
        b'n' => SEARCH_NEXT,
        b'N' => SEARCH_PREV,
        _ => NONE,
    }
}

fn vim_key(keyval: u32, state: u32, next: &mut c_int) -> c_int {
    if state & CTRL_ALT != CONTROL_MASK {
        return NONE;
    }
    let tab = ctrl_page_key(keyval, state);
    if tab != NONE {
        return tab;
    }
    match ascii(to_lower(keyval)) {
        b'f' => PAGE_DOWN,
        b'b' => PAGE_UP,
        b'w' => {
            *next = PREFIX_CTRL_W;
            PENDING
        }
        _ => NONE,
    }
}

fn emacs_key(keyval: u32, state: u32, next: &mut c_int) -> c_int {
    let mods = state & CTRL_ALT;
    if mods == ALT_MASK {
        return match ascii(keyval) {
            b'<' => FIRST,
            b'>' => LAST,
            b'v' | b'V' => PAGE_UP,
            b'g' | b'G' => {
                *next = PREFIX_META_G;
                PENDING
            }
            _ => NONE,
        };
    }
    if mods != CONTROL_MASK || state & SHIFT_MASK != 0 {
        return NONE;
    }
    match ascii(to_lower(keyval)) {
        b'n' => DOWN,
        b'p' => UP,
        b'f' => FORWARD,
        b'b' => BACKWARD,
        b'v' => PAGE_DOWN,
        b'l' => RECENTER,
        b'o' => DISPLAY_DEDICATED,
        b's' => SEARCH,
        b'r' => SEARCH_BACKWARD,
        b'g' => CANCEL,
        b'x' => {
            *next = PREFIX_CTRL_X;
            PENDING
        }
        _ => NONE,
    }
}

fn notepad_key(keyval: u32, state: u32) -> c_int {
    let mods = state & CTRL_ALT;
    let shift = state & SHIFT_MASK != 0;
    if mods == 0 && keyval == key::F3 {
        return if shift { SEARCH_PREV } else { SEARCH_NEXT };
    }
    if mods == 0 && keyval == key::F6 {
        return if shift { PANEL_PREV } else { PANEL_NEXT };
    }
    if mods == CONTROL_MASK && matches!(keyval, key::TAB | key::KP_TAB | key::ISO_LEFT_TAB) {
        return if shift || keyval == key::ISO_LEFT_TAB { TAB_PREV } else { TAB_NEXT };
    }
    let tab = ctrl_page_key(keyval, state);
    if tab != NONE {
        return tab;
    }
    if mods != CONTROL_MASK || shift {
        return NONE;
    }
    match keyval {
        k if ascii(k) == b'f' || ascii(k) == b'F' => SEARCH,
        key::HOME | key::KP_HOME => FIRST,
        key::END | key::KP_END => LAST,
        _ => NONE,
    }
}

/// The second key of C-x in Emacs mode
pub fn nav_keys_ctrl_x(keyval: u32, state: u32) -> c_int {
    if state & ALT_MASK != 0 {
        return CANCEL;
    }
    let ctrl = state & CONTROL_MASK != 0;
    match keyval {
        // next-buffer / previous-buffer, Ctrl held or not (C-x C-<right>)
        key::RIGHT | key::KP_RIGHT => TAB_NEXT,
        key::LEFT | key::KP_LEFT => TAB_PREV,
        k if ascii(k) == b'o' => {
            if ctrl {
                CANCEL
            } else {
                PANEL_NEXT
            }
        }
        k if ascii(k) == b'f' => {
            if ctrl {
                QUICK_OPEN
            } else {
                CANCEL
            }
        }
        _ => CANCEL,
    }
}

pub fn lookup(style: c_int, prefix: c_int, keyval: u32, state: u32, next: &mut c_int) -> c_int {
    *next = PREFIX_NONE;
    if is_modifier_key(keyval) {
        *next = prefix;
        return if prefix != PREFIX_NONE { PENDING } else { NONE };
    }
    // Second key of a mode prefix: C-x o, C-x <right> / <left>, Ctrl+W w
    if prefix == PREFIX_CTRL_X {
        return nav_keys_ctrl_x(keyval, state);
    }
    // M-g s: the symbols of the project; anything else drops the prefix
    if prefix == PREFIX_META_G {
        return if state & CTRL_ALT == 0 && ascii(to_lower(keyval)) == b's' { WORKSPACE_SYMBOLS } else { CANCEL };
    }
    if prefix == PREFIX_CTRL_W {
        if state & ALT_MASK != 0 {
            return CANCEL;
        }
        if state & CONTROL_MASK != 0 {
            return if ascii(to_lower(keyval)) == b'w' { PANEL_NEXT } else { CANCEL };
        }
        return vim_window_key(keyval);
    }
    if state & CTRL_ALT == 0 {
        let a = universal_key(keyval);
        return if a != NONE {
            a
        } else if style == VIM {
            vim_plain_key(prefix, keyval, next)
        } else if style == NOTEPAD {
            notepad_key(keyval, state)
        } else {
            NONE
        };
    }
    match style {
        VIM => vim_key(keyval, state, next),
        EMACS => emacs_key(keyval, state, next),
        _ => notepad_key(keyval, state),
    }
}

/// The action of a key in a navigation style; next_prefix (when given)
/// gets the prefix the next key continues
pub fn nav_keys_lookup(style: c_int, prefix: c_int, keyval: u32, state: u32, next_prefix: Option<&mut c_int>) -> c_int {
    let mut next = PREFIX_NONE;
    let a = lookup(style, prefix, keyval, state, &mut next);
    if let Some(n) = next_prefix {
        *n = next;
    }
    a
}

/// The search bar key of a navigation style
pub fn nav_keys_search_lookup(style: c_int, keyval: u32, state: u32) -> c_int {
    let mods = state & CTRL_ALT;
    let shift = state & SHIFT_MASK != 0;
    let enter = matches!(keyval, key::RETURN | key::KP_ENTER | key::ISO_ENTER);
    if mods == 0 && keyval == key::ESCAPE {
        return SEARCH_KEY_ACCEPT;
    }
    if style == EMACS && mods == CONTROL_MASK && !shift {
        match ascii(to_lower(keyval)) {
            b's' => return SEARCH_KEY_NEXT,
            b'r' => return SEARCH_KEY_PREV,
            b'g' => return SEARCH_KEY_CANCEL,
            _ => {}
        }
    } else if style == NOTEPAD && mods == 0 && (enter || keyval == key::F3) {
        // Notepad: Enter finds the next match, like a Find box; Escape closes it
        return if shift { SEARCH_KEY_PREV } else { SEARCH_KEY_NEXT };
    }
    if enter && mods == 0 {
        SEARCH_KEY_ACCEPT
    } else {
        SEARCH_KEY_NONE
    }
}

/// The name of a navigation style
pub fn nav_style_name(style: c_int) -> &'static CStr {
    match style {
        VIM => c"Vim",
        EMACS => c"Emacs",
        _ => c"Notepad",
    }
}
