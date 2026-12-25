//! Navigation keys of the explorer and viewer panels in each global mode
//! (core/nav_keys.rs)

#![forbid(unsafe_code)]

use crate::gdk::{key, to_lower, ALT_MASK, CONTROL_MASK, SHIFT_MASK};
use std::ffi::CStr;

/// The keys the lists follow
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NavStyle {
    Notepad,
    Vim,
    Emacs,
}

/// The keys typed so far of a sequence
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NavPrefix {
    None,
    G,
    Z,
    CtrlW,
    CtrlX,
    MetaG,
}

/// What a key does in a list
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NavAction {
    None,
    Pending,
    Cancel,
    Down,
    Up,
    Forward,
    Backward,
    First,
    Last,
    PageDown,
    PageUp,
    Center,
    Top,
    Bottom,
    Recenter,
    Search,
    SearchBackward,
    SearchNext,
    SearchPrev,
    PanelNext,
    PanelPrev,
    OpenDedicated,
    DisplayDedicated,
    TabNext,
    TabPrev,
    TabClose,
    QuickOpen,
    WorkspaceSymbols,
}

/// What a key does in a search entry
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SearchKey {
    None,
    Next,
    Prev,
    Accept,
    Cancel,
}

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
fn vim_window_key(keyval: u32) -> NavAction {
    match keyval {
        key::RIGHT | key::DOWN => return NavAction::PanelNext,
        key::LEFT | key::UP => return NavAction::PanelPrev,
        _ => {}
    }
    match ascii(keyval) {
        b'w' | b'l' | b'j' => NavAction::PanelNext,
        b'W' | b'h' | b'k' | b'p' => NavAction::PanelPrev,
        b'c' => NavAction::TabClose,
        _ => NavAction::Cancel,
    }
}

/// Arrows, Home / End, Page Up / Down: the same in every mode
fn universal_key(keyval: u32) -> NavAction {
    match keyval {
        key::DOWN | key::KP_DOWN => NavAction::Down,
        key::UP | key::KP_UP => NavAction::Up,
        key::RIGHT | key::KP_RIGHT => NavAction::Forward,
        key::LEFT | key::KP_LEFT => NavAction::Backward,
        key::HOME | key::KP_HOME => NavAction::First,
        key::END | key::KP_END => NavAction::Last,
        key::PAGE_DOWN | key::KP_PAGE_DOWN => NavAction::PageDown,
        key::PAGE_UP | key::KP_PAGE_UP => NavAction::PageUp,
        _ => NavAction::None,
    }
}

/// Ctrl+PgDn / Ctrl+PgUp: next / previous tab (Vim and Notepad)
fn ctrl_page_key(keyval: u32, state: u32) -> NavAction {
    if state & (CTRL_ALT | SHIFT_MASK) != CONTROL_MASK {
        return NavAction::None;
    }
    match keyval {
        key::PAGE_DOWN | key::KP_PAGE_DOWN => NavAction::TabNext,
        key::PAGE_UP | key::KP_PAGE_UP => NavAction::TabPrev,
        _ => NavAction::None,
    }
}

/// Vim letter keys without Ctrl / Alt (Vim mode only)
fn vim_plain_key(prefix: NavPrefix, keyval: u32, next: &mut NavPrefix) -> NavAction {
    match ascii(keyval) {
        b'j' => NavAction::Down,
        b'k' => NavAction::Up,
        b'l' => NavAction::Forward,
        b'h' => NavAction::Backward,
        b'G' => NavAction::Last,
        b'g' if prefix == NavPrefix::G => NavAction::First,
        b'g' => {
            *next = NavPrefix::G;
            NavAction::Pending
        }
        b'z' if prefix == NavPrefix::Z => NavAction::Center,
        b'z' => {
            *next = NavPrefix::Z;
            NavAction::Pending
        }
        b't' if prefix == NavPrefix::G => NavAction::TabNext,
        b't' if prefix == NavPrefix::Z => NavAction::Top,
        b't' => NavAction::OpenDedicated,
        b'T' if prefix == NavPrefix::G => NavAction::TabPrev,
        b'b' if prefix == NavPrefix::Z => NavAction::Bottom,
        b'/' => NavAction::Search,
        b'n' => NavAction::SearchNext,
        b'N' => NavAction::SearchPrev,
        _ => NavAction::None,
    }
}

fn vim_key(keyval: u32, state: u32, next: &mut NavPrefix) -> NavAction {
    if state & CTRL_ALT != CONTROL_MASK {
        return NavAction::None;
    }
    let tab = ctrl_page_key(keyval, state);
    if tab != NavAction::None {
        return tab;
    }
    match ascii(to_lower(keyval)) {
        b'f' => NavAction::PageDown,
        b'b' => NavAction::PageUp,
        b'w' => {
            *next = NavPrefix::CtrlW;
            NavAction::Pending
        }
        _ => NavAction::None,
    }
}

fn emacs_key(keyval: u32, state: u32, next: &mut NavPrefix) -> NavAction {
    let mods = state & CTRL_ALT;
    if mods == ALT_MASK {
        return match ascii(keyval) {
            b'<' => NavAction::First,
            b'>' => NavAction::Last,
            b'v' | b'V' => NavAction::PageUp,
            b'g' | b'G' => {
                *next = NavPrefix::MetaG;
                NavAction::Pending
            }
            _ => NavAction::None,
        };
    }
    if mods != CONTROL_MASK || state & SHIFT_MASK != 0 {
        return NavAction::None;
    }
    match ascii(to_lower(keyval)) {
        b'n' => NavAction::Down,
        b'p' => NavAction::Up,
        b'f' => NavAction::Forward,
        b'b' => NavAction::Backward,
        b'v' => NavAction::PageDown,
        b'l' => NavAction::Recenter,
        b'o' => NavAction::DisplayDedicated,
        b's' => NavAction::Search,
        b'r' => NavAction::SearchBackward,
        b'g' => NavAction::Cancel,
        b'x' => {
            *next = NavPrefix::CtrlX;
            NavAction::Pending
        }
        _ => NavAction::None,
    }
}

fn notepad_key(keyval: u32, state: u32) -> NavAction {
    let mods = state & CTRL_ALT;
    let shift = state & SHIFT_MASK != 0;
    if mods == 0 && keyval == key::F3 {
        return if shift { NavAction::SearchPrev } else { NavAction::SearchNext };
    }
    if mods == 0 && keyval == key::F6 {
        return if shift { NavAction::PanelPrev } else { NavAction::PanelNext };
    }
    if mods == CONTROL_MASK && matches!(keyval, key::TAB | key::KP_TAB | key::ISO_LEFT_TAB) {
        return if shift || keyval == key::ISO_LEFT_TAB { NavAction::TabPrev } else { NavAction::TabNext };
    }
    let tab = ctrl_page_key(keyval, state);
    if tab != NavAction::None {
        return tab;
    }
    if mods != CONTROL_MASK || shift {
        return NavAction::None;
    }
    match keyval {
        k if ascii(k) == b'f' || ascii(k) == b'F' => NavAction::Search,
        key::HOME | key::KP_HOME => NavAction::First,
        key::END | key::KP_END => NavAction::Last,
        _ => NavAction::None,
    }
}

/// The second key of C-x in Emacs mode
pub fn nav_keys_ctrl_x(keyval: u32, state: u32) -> NavAction {
    if state & ALT_MASK != 0 {
        return NavAction::Cancel;
    }
    let ctrl = state & CONTROL_MASK != 0;
    match keyval {
        // next-buffer / previous-buffer, Ctrl held or not (C-x C-<right>)
        key::RIGHT | key::KP_RIGHT => NavAction::TabNext,
        key::LEFT | key::KP_LEFT => NavAction::TabPrev,
        k if ascii(k) == b'o' => {
            if ctrl {
                NavAction::Cancel
            } else {
                NavAction::PanelNext
            }
        }
        k if ascii(k) == b'f' => {
            if ctrl {
                NavAction::QuickOpen
            } else {
                NavAction::Cancel
            }
        }
        _ => NavAction::Cancel,
    }
}

pub fn lookup(style: NavStyle, prefix: NavPrefix, keyval: u32, state: u32, next: &mut NavPrefix) -> NavAction {
    *next = NavPrefix::None;
    if is_modifier_key(keyval) {
        *next = prefix;
        return if prefix != NavPrefix::None { NavAction::Pending } else { NavAction::None };
    }
    // Second key of a mode prefix: C-x o, C-x <right> / <left>, Ctrl+W w
    if prefix == NavPrefix::CtrlX {
        return nav_keys_ctrl_x(keyval, state);
    }
    // M-g s: the symbols of the project; anything else drops the prefix
    if prefix == NavPrefix::MetaG {
        return if state & CTRL_ALT == 0 && ascii(to_lower(keyval)) == b's' {
            NavAction::WorkspaceSymbols
        } else {
            NavAction::Cancel
        };
    }
    if prefix == NavPrefix::CtrlW {
        if state & ALT_MASK != 0 {
            return NavAction::Cancel;
        }
        if state & CONTROL_MASK != 0 {
            return if ascii(to_lower(keyval)) == b'w' { NavAction::PanelNext } else { NavAction::Cancel };
        }
        return vim_window_key(keyval);
    }
    if state & CTRL_ALT == 0 {
        let a = universal_key(keyval);
        return if a != NavAction::None {
            a
        } else if style == NavStyle::Vim {
            vim_plain_key(prefix, keyval, next)
        } else if style == NavStyle::Notepad {
            notepad_key(keyval, state)
        } else {
            NavAction::None
        };
    }
    match style {
        NavStyle::Vim => vim_key(keyval, state, next),
        NavStyle::Emacs => emacs_key(keyval, state, next),
        _ => notepad_key(keyval, state),
    }
}

/// The action of a key in a navigation style; next_prefix (when given)
/// gets the prefix the next key continues
pub fn nav_keys_lookup(
    style: NavStyle,
    prefix: NavPrefix,
    keyval: u32,
    state: u32,
    next_prefix: Option<&mut NavPrefix>,
) -> NavAction {
    let mut next = NavPrefix::None;
    let a = lookup(style, prefix, keyval, state, &mut next);
    if let Some(n) = next_prefix {
        *n = next;
    }
    a
}

/// The search bar key of a navigation style
pub fn nav_keys_search_lookup(style: NavStyle, keyval: u32, state: u32) -> SearchKey {
    let mods = state & CTRL_ALT;
    let shift = state & SHIFT_MASK != 0;
    let enter = matches!(keyval, key::RETURN | key::KP_ENTER | key::ISO_ENTER);
    if mods == 0 && keyval == key::ESCAPE {
        return SearchKey::Accept;
    }
    if style == NavStyle::Emacs && mods == CONTROL_MASK && !shift {
        match ascii(to_lower(keyval)) {
            b's' => return SearchKey::Next,
            b'r' => return SearchKey::Prev,
            b'g' => return SearchKey::Cancel,
            _ => {}
        }
    } else if style == NavStyle::Notepad && mods == 0 && (enter || keyval == key::F3) {
        // Notepad: Enter finds the next match, like a Find box; Escape closes it
        return if shift { SearchKey::Prev } else { SearchKey::Next };
    }
    if enter && mods == 0 {
        SearchKey::Accept
    } else {
        SearchKey::None
    }
}

/// The name of a navigation style
pub fn nav_style_name(style: NavStyle) -> &'static CStr {
    match style {
        NavStyle::Vim => c"Vim",
        NavStyle::Emacs => c"Emacs",
        _ => c"Notepad",
    }
}
