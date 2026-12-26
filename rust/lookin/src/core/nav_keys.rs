//! Navigation keys of the explorer and viewer panels in each global mode
//! (core/nav_keys.rs)

#![forbid(unsafe_code)]

use gtk4::gdk::{Key, ModifierType};

/// The keys the lists follow
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NavStyle {
    Notepad,
    Vim,
    Emacs,
}

/// The keys typed so far of a sequence
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NavPrefix {
    #[default]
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

const CTRL_ALT: ModifierType = ModifierType::CONTROL_MASK.union(ModifierType::ALT_MASK);

/// The ASCII character of a key value, 0 for other keys
fn ascii(keyval: Key) -> u8 {
    crate::gdk::ascii(keyval).unwrap_or(0)
}

/// Shift, Control, Alt... pressed alone: keeps a pending prefix
fn is_modifier_key(keyval: Key) -> bool {
    (Key::Shift_L..=Key::Hyper_R).contains(&keyval)
        || keyval == Key::ISO_Level3_Shift
        || keyval == Key::ISO_Level5_Shift
}

/// Second key of Vim Ctrl+W: next panel, previous panel, c closes the tab
fn vim_window_key(keyval: Key) -> NavAction {
    match keyval {
        Key::Right | Key::Down => return NavAction::PanelNext,
        Key::Left | Key::Up => return NavAction::PanelPrev,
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
fn universal_key(keyval: Key) -> NavAction {
    match keyval {
        Key::Down | Key::KP_Down => NavAction::Down,
        Key::Up | Key::KP_Up => NavAction::Up,
        Key::Right | Key::KP_Right => NavAction::Forward,
        Key::Left | Key::KP_Left => NavAction::Backward,
        Key::Home | Key::KP_Home => NavAction::First,
        Key::End | Key::KP_End => NavAction::Last,
        Key::Page_Down | Key::KP_Page_Down => NavAction::PageDown,
        Key::Page_Up | Key::KP_Page_Up => NavAction::PageUp,
        _ => NavAction::None,
    }
}

/// Ctrl+PgDn / Ctrl+PgUp: next / previous tab (Vim and Notepad)
fn ctrl_page_key(keyval: Key, state: ModifierType) -> NavAction {
    if state & (CTRL_ALT | ModifierType::SHIFT_MASK) != ModifierType::CONTROL_MASK {
        return NavAction::None;
    }
    match keyval {
        Key::Page_Down | Key::KP_Page_Down => NavAction::TabNext,
        Key::Page_Up | Key::KP_Page_Up => NavAction::TabPrev,
        _ => NavAction::None,
    }
}

/// Vim letter keys without Ctrl / Alt (Vim mode only)
fn vim_plain_key(prefix: NavPrefix, keyval: Key, next: &mut NavPrefix) -> NavAction {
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

fn vim_key(keyval: Key, state: ModifierType, next: &mut NavPrefix) -> NavAction {
    if state & CTRL_ALT != ModifierType::CONTROL_MASK {
        return NavAction::None;
    }
    let tab = ctrl_page_key(keyval, state);
    if tab != NavAction::None {
        return tab;
    }
    match ascii(keyval.to_lower()) {
        b'f' => NavAction::PageDown,
        b'b' => NavAction::PageUp,
        b'w' => {
            *next = NavPrefix::CtrlW;
            NavAction::Pending
        }
        _ => NavAction::None,
    }
}

fn emacs_key(keyval: Key, state: ModifierType, next: &mut NavPrefix) -> NavAction {
    let mods = state & CTRL_ALT;
    if mods == ModifierType::ALT_MASK {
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
    if mods != ModifierType::CONTROL_MASK || state.contains(ModifierType::SHIFT_MASK) {
        return NavAction::None;
    }
    match ascii(keyval.to_lower()) {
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

fn notepad_key(keyval: Key, state: ModifierType) -> NavAction {
    let mods = state & CTRL_ALT;
    let shift = state.contains(ModifierType::SHIFT_MASK);
    if mods.is_empty() && keyval == Key::F3 {
        return if shift { NavAction::SearchPrev } else { NavAction::SearchNext };
    }
    if mods.is_empty() && keyval == Key::F6 {
        return if shift { NavAction::PanelPrev } else { NavAction::PanelNext };
    }
    if mods == ModifierType::CONTROL_MASK && matches!(keyval, Key::Tab | Key::KP_Tab | Key::ISO_Left_Tab) {
        return if shift || keyval == Key::ISO_Left_Tab { NavAction::TabPrev } else { NavAction::TabNext };
    }
    let tab = ctrl_page_key(keyval, state);
    if tab != NavAction::None {
        return tab;
    }
    if mods != ModifierType::CONTROL_MASK || shift {
        return NavAction::None;
    }
    match keyval {
        k if ascii(k) == b'f' || ascii(k) == b'F' => NavAction::Search,
        Key::Home | Key::KP_Home => NavAction::First,
        Key::End | Key::KP_End => NavAction::Last,
        _ => NavAction::None,
    }
}

/// The second key of C-x in Emacs mode
pub fn nav_keys_ctrl_x(keyval: Key, state: ModifierType) -> NavAction {
    if state.contains(ModifierType::ALT_MASK) {
        return NavAction::Cancel;
    }
    let ctrl = state.contains(ModifierType::CONTROL_MASK);
    match keyval {
        // next-buffer / previous-buffer, Ctrl held or not (C-x C-<right>)
        Key::Right | Key::KP_Right => NavAction::TabNext,
        Key::Left | Key::KP_Left => NavAction::TabPrev,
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

pub fn lookup(style: NavStyle, prefix: NavPrefix, keyval: Key, state: ModifierType, next: &mut NavPrefix) -> NavAction {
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
        return if !state.intersects(CTRL_ALT) && ascii(keyval.to_lower()) == b's' {
            NavAction::WorkspaceSymbols
        } else {
            NavAction::Cancel
        };
    }
    if prefix == NavPrefix::CtrlW {
        if state.contains(ModifierType::ALT_MASK) {
            return NavAction::Cancel;
        }
        if state.contains(ModifierType::CONTROL_MASK) {
            return if ascii(keyval.to_lower()) == b'w' { NavAction::PanelNext } else { NavAction::Cancel };
        }
        return vim_window_key(keyval);
    }
    if !state.intersects(CTRL_ALT) {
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

impl NavStyle {
    /// The action of a key in a navigation style; next_prefix (when given)
    /// gets the prefix the next key continues
    pub fn lookup(
        self,
        prefix: NavPrefix,
        keyval: Key,
        state: ModifierType,
        next_prefix: Option<&mut NavPrefix>,
    ) -> NavAction {
        let mut next = NavPrefix::None;
        let a = lookup(self, prefix, keyval, state, &mut next);
        if let Some(n) = next_prefix {
            *n = next;
        }
        a
    }

    /// The search bar key of a navigation style
    pub fn search_lookup(self, keyval: Key, state: ModifierType) -> SearchKey {
        let mods = state & CTRL_ALT;
        let shift = state.contains(ModifierType::SHIFT_MASK);
        let enter = matches!(keyval, Key::Return | Key::KP_Enter | Key::ISO_Enter);
        if mods.is_empty() && keyval == Key::Escape {
            return SearchKey::Accept;
        }
        if self == NavStyle::Emacs && mods == ModifierType::CONTROL_MASK && !shift {
            match ascii(keyval.to_lower()) {
                b's' => return SearchKey::Next,
                b'r' => return SearchKey::Prev,
                b'g' => return SearchKey::Cancel,
                _ => {}
            }
        } else if self == NavStyle::Notepad && mods.is_empty() && (enter || keyval == Key::F3) {
            // Notepad: Enter finds the next match, like a Find box; Escape closes it
            return if shift { SearchKey::Prev } else { SearchKey::Next };
        }
        if enter && mods.is_empty() {
            SearchKey::Accept
        } else {
            SearchKey::None
        }
    }

    /// The name of a navigation style
    pub fn name(self) -> &'static str {
        match self {
            NavStyle::Vim => "Vim",
            NavStyle::Emacs => "Emacs",
            _ => "Notepad",
        }
    }
}
