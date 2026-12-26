//! nav_keys: navigation keys of each global mode.

use crate::support::Suite;
use crate::support::{gdk_key, gdk_mods};
use gtk4::gdk::ffi::*;
use lookin::core::nav_keys::NavAction;
use lookin::core::nav_keys::NavPrefix;
use lookin::core::nav_keys::NavStyle;
use lookin::core::nav_keys::SearchKey;
use lookin::core::nav_keys::{nav_keys_ctrl_x, nav_keys_lookup, nav_keys_search_lookup};

pub const SUITE: Suite = Suite {
    name: "nav_keys",
    display: false,
    cases: &[
        ("universal", universal_keys),
        ("vim_letters_strict", vim_letters_strict),
        ("prefixes", prefixes),
        ("vim", vim),
        ("emacs", emacs),
        ("notepad", notepad),
        ("tabs", tab_keys),
        ("search", search_keys),
    ],
    ..Suite::BASE
};

// NavStyle, NavPrefix, NavAction, NavSearchKey (explorer/nav_keys.rs)

fn lk(style: NavStyle, prefix: NavPrefix, keyval: i32, state: u32, next: Option<&mut NavPrefix>) -> NavAction {
    nav_keys_lookup(style, prefix, gdk_key(keyval as u32), gdk_mods(state), next)
}

fn look(style: NavStyle, keyval: i32, state: u32) -> NavAction {
    lk(style, NavPrefix::None, keyval, state, None)
}

fn sk(style: NavStyle, keyval: i32, state: u32) -> SearchKey {
    nav_keys_search_lookup(style, gdk_key(keyval as u32), gdk_mods(state))
}

fn cx(keyval: i32, state: u32) -> NavAction {
    nav_keys_ctrl_x(gdk_key(keyval as u32), gdk_mods(state))
}

/// Arrows, Home / End and Page Up / Down work in every mode
fn universal_keys() {
    for s in [NavStyle::Notepad, NavStyle::Vim, NavStyle::Emacs] {
        assert_eq!(look(s, GDK_KEY_Down, 0), NavAction::Down);
        assert_eq!(look(s, GDK_KEY_Up, 0), NavAction::Up);
        assert_eq!(look(s, GDK_KEY_Right, 0), NavAction::Forward);
        assert_eq!(look(s, GDK_KEY_Left, 0), NavAction::Backward);
        assert_eq!(look(s, GDK_KEY_Home, 0), NavAction::First);
        assert_eq!(look(s, GDK_KEY_End, 0), NavAction::Last);
        assert_eq!(look(s, GDK_KEY_Page_Down, 0), NavAction::PageDown);
        assert_eq!(look(s, GDK_KEY_a, 0), NavAction::None);
        // Alt+Left cycles the panels at the window level
        assert_eq!(look(s, GDK_KEY_Left, GDK_ALT_MASK), NavAction::None);
    }
}

/// Vim letter keys only in Vim mode (strict bindings)
fn vim_letters_strict() {
    let letters =
        [GDK_KEY_j, GDK_KEY_k, GDK_KEY_h, GDK_KEY_l, GDK_KEY_g, GDK_KEY_z, GDK_KEY_slash, GDK_KEY_n, GDK_KEY_N];
    for i in 0..letters.len() {
        assert_ne!(look(NavStyle::Vim, letters[i], 0), NavAction::None);
        assert_eq!(look(NavStyle::Notepad, letters[i], 0), NavAction::None);
        assert_eq!(look(NavStyle::Emacs, letters[i], 0), NavAction::None);
    }
    assert_eq!(look(NavStyle::Vim, GDK_KEY_G, GDK_SHIFT_MASK), NavAction::Last);
    assert_eq!(look(NavStyle::Emacs, GDK_KEY_G, GDK_SHIFT_MASK), NavAction::None);
    assert_eq!(look(NavStyle::Vim, GDK_KEY_slash, 0), NavAction::Search);
}

fn prefixes() {
    let mut next: NavPrefix = NavPrefix::None;
    assert_eq!(lk(NavStyle::Vim, NavPrefix::None, GDK_KEY_g, 0, Some(&mut next)), NavAction::Pending);
    assert_eq!(next, NavPrefix::G);
    assert_eq!(lk(NavStyle::Vim, next, GDK_KEY_g, 0, Some(&mut next)), NavAction::First);
    assert_eq!(next, NavPrefix::None);
    assert_eq!(lk(NavStyle::Vim, NavPrefix::Z, GDK_KEY_t, 0, Some(&mut next)), NavAction::Top);
    assert_eq!(lk(NavStyle::Vim, NavPrefix::None, GDK_KEY_t, 0, Some(&mut next)), NavAction::OpenDedicated);
    assert_eq!(look(NavStyle::Notepad, GDK_KEY_t, 0), NavAction::None);
    assert_eq!(look(NavStyle::Emacs, GDK_KEY_t, 0), NavAction::None);
    // A modifier pressed alone keeps the prefix
    assert_eq!(
        lk(NavStyle::Emacs, NavPrefix::CtrlX, GDK_KEY_Control_L, GDK_CONTROL_MASK, Some(&mut next)),
        NavAction::Pending
    );
    assert_eq!(next, NavPrefix::CtrlX);
    assert_eq!(lk(NavStyle::Vim, NavPrefix::None, GDK_KEY_Shift_L, 0, Some(&mut next)), NavAction::None);
}

fn vim() {
    let mut next: NavPrefix = NavPrefix::None;
    assert_eq!(look(NavStyle::Vim, GDK_KEY_f, GDK_CONTROL_MASK), NavAction::PageDown);
    assert_eq!(look(NavStyle::Vim, GDK_KEY_b, GDK_CONTROL_MASK), NavAction::PageUp);
    assert_eq!(lk(NavStyle::Vim, NavPrefix::None, GDK_KEY_w, GDK_CONTROL_MASK, Some(&mut next)), NavAction::Pending);
    assert_eq!(next, NavPrefix::CtrlW);
    assert_eq!(lk(NavStyle::Vim, next, GDK_KEY_w, 0, None), NavAction::PanelNext);
    assert_eq!(lk(NavStyle::Vim, next, GDK_KEY_w, GDK_CONTROL_MASK, None), NavAction::PanelNext);
    assert_eq!(lk(NavStyle::Vim, next, GDK_KEY_W, GDK_SHIFT_MASK, None), NavAction::PanelPrev);
    assert_eq!(lk(NavStyle::Vim, next, GDK_KEY_h, 0, None), NavAction::PanelPrev);
    assert_eq!(lk(NavStyle::Vim, next, GDK_KEY_c, 0, None), NavAction::TabClose);
    assert_eq!(lk(NavStyle::Vim, next, GDK_KEY_x, 0, None), NavAction::Cancel);
    // Other modes' chords do nothing
    assert_eq!(look(NavStyle::Vim, GDK_KEY_n, GDK_CONTROL_MASK), NavAction::None);
    assert_eq!(look(NavStyle::Vim, GDK_KEY_F6, 0), NavAction::None);
}

fn emacs() {
    let mut next: NavPrefix = NavPrefix::None;
    assert_eq!(look(NavStyle::Emacs, GDK_KEY_n, GDK_CONTROL_MASK), NavAction::Down);
    assert_eq!(look(NavStyle::Emacs, GDK_KEY_p, GDK_CONTROL_MASK), NavAction::Up);
    assert_eq!(look(NavStyle::Emacs, GDK_KEY_f, GDK_CONTROL_MASK), NavAction::Forward);
    assert_eq!(look(NavStyle::Emacs, GDK_KEY_b, GDK_CONTROL_MASK), NavAction::Backward);
    assert_eq!(look(NavStyle::Emacs, GDK_KEY_v, GDK_CONTROL_MASK), NavAction::PageDown);
    assert_eq!(look(NavStyle::Emacs, GDK_KEY_v, GDK_ALT_MASK), NavAction::PageUp);
    assert_eq!(look(NavStyle::Emacs, GDK_KEY_less, GDK_ALT_MASK | GDK_SHIFT_MASK), NavAction::First);
    assert_eq!(look(NavStyle::Emacs, GDK_KEY_greater, GDK_ALT_MASK | GDK_SHIFT_MASK), NavAction::Last);
    assert_eq!(look(NavStyle::Emacs, GDK_KEY_l, GDK_CONTROL_MASK), NavAction::Recenter);
    assert_eq!(look(NavStyle::Emacs, GDK_KEY_o, GDK_CONTROL_MASK), NavAction::DisplayDedicated);
    assert_eq!(look(NavStyle::Vim, GDK_KEY_o, GDK_CONTROL_MASK), NavAction::None);
    assert_eq!(look(NavStyle::Notepad, GDK_KEY_o, GDK_CONTROL_MASK), NavAction::None);
    assert_eq!(look(NavStyle::Emacs, GDK_KEY_s, GDK_CONTROL_MASK), NavAction::Search);
    assert_eq!(look(NavStyle::Emacs, GDK_KEY_r, GDK_CONTROL_MASK), NavAction::SearchBackward);
    assert_eq!(look(NavStyle::Emacs, GDK_KEY_g, GDK_CONTROL_MASK), NavAction::Cancel);
    assert_eq!(lk(NavStyle::Emacs, NavPrefix::None, GDK_KEY_x, GDK_CONTROL_MASK, Some(&mut next)), NavAction::Pending);
    assert_eq!(next, NavPrefix::CtrlX);
    assert_eq!(lk(NavStyle::Emacs, next, GDK_KEY_o, 0, None), NavAction::PanelNext);
    assert_eq!(lk(NavStyle::Emacs, next, GDK_KEY_k, 0, None), NavAction::Cancel);
    // Ctrl+A / Ctrl+D / Ctrl+U keep their explorer roles
    assert_eq!(look(NavStyle::Emacs, GDK_KEY_a, GDK_CONTROL_MASK), NavAction::None);
    assert_eq!(look(NavStyle::Emacs, GDK_KEY_d, GDK_CONTROL_MASK), NavAction::None);
}

fn notepad() {
    assert_eq!(look(NavStyle::Notepad, GDK_KEY_f, GDK_CONTROL_MASK), NavAction::Search);
    assert_eq!(look(NavStyle::Notepad, GDK_KEY_b, GDK_CONTROL_MASK), NavAction::None);
    assert_eq!(look(NavStyle::Notepad, GDK_KEY_F3, 0), NavAction::SearchNext);
    assert_eq!(look(NavStyle::Notepad, GDK_KEY_F3, GDK_SHIFT_MASK), NavAction::SearchPrev);
    assert_eq!(look(NavStyle::Notepad, GDK_KEY_Home, GDK_CONTROL_MASK), NavAction::First);
    assert_eq!(look(NavStyle::Notepad, GDK_KEY_End, GDK_CONTROL_MASK), NavAction::Last);
    assert_eq!(look(NavStyle::Notepad, GDK_KEY_F6, 0), NavAction::PanelNext);
    assert_eq!(look(NavStyle::Notepad, GDK_KEY_F6, GDK_SHIFT_MASK), NavAction::PanelPrev);
    assert_eq!(look(NavStyle::Notepad, GDK_KEY_w, GDK_CONTROL_MASK), NavAction::None);
}

/// Next / previous tab: gt gT (Vim), C-x <right> <left> (Emacs), Ctrl+Tab
/// (Notepad), Ctrl+PgDn / Ctrl+PgUp (Vim and Notepad)
fn tab_keys() {
    let mut next: NavPrefix = NavPrefix::None;
    assert_eq!(lk(NavStyle::Vim, NavPrefix::G, GDK_KEY_t, 0, Some(&mut next)), NavAction::TabNext);
    assert_eq!(next, NavPrefix::None);
    assert_eq!(lk(NavStyle::Vim, NavPrefix::G, GDK_KEY_T, GDK_SHIFT_MASK, None), NavAction::TabPrev);
    assert_eq!(look(NavStyle::Vim, GDK_KEY_T, GDK_SHIFT_MASK), NavAction::None);
    assert_eq!(look(NavStyle::Vim, GDK_KEY_Page_Down, GDK_CONTROL_MASK), NavAction::TabNext);
    assert_eq!(look(NavStyle::Vim, GDK_KEY_Page_Up, GDK_CONTROL_MASK), NavAction::TabPrev);
    assert_eq!(look(NavStyle::Notepad, GDK_KEY_Page_Down, GDK_CONTROL_MASK), NavAction::TabNext);
    assert_eq!(look(NavStyle::Notepad, GDK_KEY_Tab, GDK_CONTROL_MASK), NavAction::TabNext);
    assert_eq!(look(NavStyle::Notepad, GDK_KEY_ISO_Left_Tab, GDK_CONTROL_MASK | GDK_SHIFT_MASK), NavAction::TabPrev);
    assert_eq!(look(NavStyle::Notepad, GDK_KEY_Tab, 0), NavAction::None);
    // Strict: not in Emacs, Ctrl+Tab not in Vim
    assert_eq!(look(NavStyle::Emacs, GDK_KEY_Page_Down, GDK_CONTROL_MASK), NavAction::None);
    assert_eq!(look(NavStyle::Vim, GDK_KEY_Tab, GDK_CONTROL_MASK), NavAction::None);
    assert_eq!(lk(NavStyle::Emacs, NavPrefix::CtrlX, GDK_KEY_Right, 0, None), NavAction::TabNext);
    assert_eq!(lk(NavStyle::Emacs, NavPrefix::CtrlX, GDK_KEY_Left, GDK_CONTROL_MASK, None), NavAction::TabPrev);
    assert_eq!(cx(GDK_KEY_o, GDK_CONTROL_MASK), NavAction::Cancel);
    // C-x C-f: find-file (quick open); C-x f is not
    assert_eq!(cx(GDK_KEY_f, GDK_CONTROL_MASK), NavAction::QuickOpen);
    assert_eq!(cx(GDK_KEY_f, 0), NavAction::Cancel);
    // M-g s: symbols of the project; M-g then another key drops the prefix
    next = NavPrefix::None;
    assert_eq!(lk(NavStyle::Emacs, NavPrefix::None, GDK_KEY_g, GDK_ALT_MASK, Some(&mut next)), NavAction::Pending);
    assert_eq!(next, NavPrefix::MetaG);
    assert_eq!(lk(NavStyle::Emacs, next, GDK_KEY_s, 0, Some(&mut next)), NavAction::WorkspaceSymbols);
    assert_eq!(next, NavPrefix::None);
    assert_eq!(lk(NavStyle::Emacs, NavPrefix::MetaG, GDK_KEY_x, 0, None), NavAction::Cancel);
    assert_eq!(lk(NavStyle::Emacs, NavPrefix::MetaG, GDK_KEY_s, GDK_CONTROL_MASK, None), NavAction::Cancel);
    assert_eq!(lk(NavStyle::Notepad, NavPrefix::None, GDK_KEY_g, GDK_ALT_MASK, None), NavAction::None);
}

fn search_keys() {
    assert_eq!(sk(NavStyle::Vim, GDK_KEY_Return, 0), SearchKey::Accept);
    assert_eq!(sk(NavStyle::Vim, GDK_KEY_Escape, 0), SearchKey::Accept);
    assert_eq!(sk(NavStyle::Vim, GDK_KEY_s, GDK_CONTROL_MASK), SearchKey::None);
    assert_eq!(sk(NavStyle::Emacs, GDK_KEY_s, GDK_CONTROL_MASK), SearchKey::Next);
    assert_eq!(sk(NavStyle::Emacs, GDK_KEY_r, GDK_CONTROL_MASK), SearchKey::Prev);
    assert_eq!(sk(NavStyle::Emacs, GDK_KEY_g, GDK_CONTROL_MASK), SearchKey::Cancel);
    assert_eq!(sk(NavStyle::Emacs, GDK_KEY_Return, 0), SearchKey::Accept);
    assert_eq!(sk(NavStyle::Notepad, GDK_KEY_Return, 0), SearchKey::Next);
    assert_eq!(sk(NavStyle::Notepad, GDK_KEY_Return, GDK_SHIFT_MASK), SearchKey::Prev);
    assert_eq!(sk(NavStyle::Notepad, GDK_KEY_F3, 0), SearchKey::Next);
    assert_eq!(sk(NavStyle::Notepad, GDK_KEY_a, 0), SearchKey::None);
}
