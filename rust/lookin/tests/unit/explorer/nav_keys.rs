//! nav_keys: navigation keys of each global mode.

use crate::support::Suite;
use gtk4::gdk::ffi::*;
use lookin::explorer::nav_keys::{nav_keys_ctrl_x, nav_keys_lookup, nav_keys_search_lookup};
use std::ffi::c_int;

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

// NavStyle, NavPrefix, NavAction, NavSearchKey (src/explorer/nav_keys.h)
const NAV_STYLE_NOTEPAD: c_int = 0;
const NAV_STYLE_VIM: c_int = 1;
const NAV_STYLE_EMACS: c_int = 2;
const NAV_PREFIX_NONE: c_int = 0;
const NAV_PREFIX_G: c_int = 1;
const NAV_PREFIX_Z: c_int = 2;
const NAV_PREFIX_CTRL_W: c_int = 3;
const NAV_PREFIX_CTRL_X: c_int = 4;
const NAV_PREFIX_META_G: c_int = 5;
const NAV_NONE: c_int = 0;
const NAV_PENDING: c_int = 1;
const NAV_CANCEL: c_int = 2;
const NAV_DOWN: c_int = 3;
const NAV_UP: c_int = 4;
const NAV_FORWARD: c_int = 5;
const NAV_BACKWARD: c_int = 6;
const NAV_FIRST: c_int = 7;
const NAV_LAST: c_int = 8;
const NAV_PAGE_DOWN: c_int = 9;
const NAV_PAGE_UP: c_int = 10;
const NAV_TOP: c_int = 12;
const NAV_RECENTER: c_int = 14;
const NAV_SEARCH: c_int = 15;
const NAV_SEARCH_BACKWARD: c_int = 16;
const NAV_SEARCH_NEXT: c_int = 17;
const NAV_SEARCH_PREV: c_int = 18;
const NAV_PANEL_NEXT: c_int = 19;
const NAV_PANEL_PREV: c_int = 20;
const NAV_OPEN_DEDICATED: c_int = 21;
const NAV_DISPLAY_DEDICATED: c_int = 22;
const NAV_TAB_NEXT: c_int = 23;
const NAV_TAB_PREV: c_int = 24;
const NAV_TAB_CLOSE: c_int = 25;
const NAV_QUICK_OPEN: c_int = 26;
const NAV_WORKSPACE_SYMBOLS: c_int = 27;
const NAV_SEARCH_KEY_NONE: c_int = 0;
const NAV_SEARCH_KEY_NEXT: c_int = 1;
const NAV_SEARCH_KEY_PREV: c_int = 2;
const NAV_SEARCH_KEY_ACCEPT: c_int = 3;
const NAV_SEARCH_KEY_CANCEL: c_int = 4;

fn lk(style: c_int, prefix: c_int, keyval: c_int, state: u32, next: Option<&mut c_int>) -> c_int {
    // SAFETY: next is NULL or an out pointer
    unsafe { nav_keys_lookup(style, prefix, keyval as u32, state, next.map_or(std::ptr::null_mut(), |n| n as *mut c_int)) }
}

fn look(style: c_int, keyval: c_int, state: u32) -> c_int {
    lk(style, NAV_PREFIX_NONE, keyval, state, None)
}

fn sk(style: c_int, keyval: c_int, state: u32) -> c_int {
    nav_keys_search_lookup(style, keyval as u32, state)
}

fn cx(keyval: c_int, state: u32) -> c_int {
    nav_keys_ctrl_x(keyval as u32, state)
}

/// Arrows, Home / End and Page Up / Down work in every mode
fn universal_keys() {
    for s in NAV_STYLE_NOTEPAD..=NAV_STYLE_EMACS {
        assert_eq!(look(s, GDK_KEY_Down, 0), NAV_DOWN);
        assert_eq!(look(s, GDK_KEY_Up, 0), NAV_UP);
        assert_eq!(look(s, GDK_KEY_Right, 0), NAV_FORWARD);
        assert_eq!(look(s, GDK_KEY_Left, 0), NAV_BACKWARD);
        assert_eq!(look(s, GDK_KEY_Home, 0), NAV_FIRST);
        assert_eq!(look(s, GDK_KEY_End, 0), NAV_LAST);
        assert_eq!(look(s, GDK_KEY_Page_Down, 0), NAV_PAGE_DOWN);
        assert_eq!(look(s, GDK_KEY_a, 0), NAV_NONE);
        // Alt+Left cycles the panels at the window level
        assert_eq!(look(s, GDK_KEY_Left, GDK_ALT_MASK), NAV_NONE);
    }
}

/// Vim letter keys only in Vim mode (strict bindings)
fn vim_letters_strict() {
    let letters = [GDK_KEY_j, GDK_KEY_k, GDK_KEY_h, GDK_KEY_l, GDK_KEY_g, GDK_KEY_z, GDK_KEY_slash, GDK_KEY_n, GDK_KEY_N];
    for i in 0..letters.len() {
        assert_ne!(look(NAV_STYLE_VIM, letters[i], 0), NAV_NONE);
        assert_eq!(look(NAV_STYLE_NOTEPAD, letters[i], 0), NAV_NONE);
        assert_eq!(look(NAV_STYLE_EMACS, letters[i], 0), NAV_NONE);
    }
    assert_eq!(look(NAV_STYLE_VIM, GDK_KEY_G, GDK_SHIFT_MASK), NAV_LAST);
    assert_eq!(look(NAV_STYLE_EMACS, GDK_KEY_G, GDK_SHIFT_MASK), NAV_NONE);
    assert_eq!(look(NAV_STYLE_VIM, GDK_KEY_slash, 0), NAV_SEARCH);
}

fn prefixes() {
    let mut next: c_int = 0;
    assert_eq!(lk(NAV_STYLE_VIM, NAV_PREFIX_NONE, GDK_KEY_g, 0, Some(&mut next)), NAV_PENDING);
    assert_eq!(next, NAV_PREFIX_G);
    assert_eq!(lk(NAV_STYLE_VIM, next, GDK_KEY_g, 0, Some(&mut next)), NAV_FIRST);
    assert_eq!(next, NAV_PREFIX_NONE);
    assert_eq!(lk(NAV_STYLE_VIM, NAV_PREFIX_Z, GDK_KEY_t, 0, Some(&mut next)), NAV_TOP);
    assert_eq!(lk(NAV_STYLE_VIM, NAV_PREFIX_NONE, GDK_KEY_t, 0, Some(&mut next)), NAV_OPEN_DEDICATED);
    assert_eq!(look(NAV_STYLE_NOTEPAD, GDK_KEY_t, 0), NAV_NONE);
    assert_eq!(look(NAV_STYLE_EMACS, GDK_KEY_t, 0), NAV_NONE);
    // A modifier pressed alone keeps the prefix
    assert_eq!(lk(NAV_STYLE_EMACS, NAV_PREFIX_CTRL_X, GDK_KEY_Control_L,
                                    GDK_CONTROL_MASK, Some(&mut next)), NAV_PENDING);
    assert_eq!(next, NAV_PREFIX_CTRL_X);
    assert_eq!(lk(NAV_STYLE_VIM, NAV_PREFIX_NONE, GDK_KEY_Shift_L, 0, Some(&mut next)), NAV_NONE);
}

fn vim() {
    let mut next: c_int = 0;
    assert_eq!(look(NAV_STYLE_VIM, GDK_KEY_f, GDK_CONTROL_MASK), NAV_PAGE_DOWN);
    assert_eq!(look(NAV_STYLE_VIM, GDK_KEY_b, GDK_CONTROL_MASK), NAV_PAGE_UP);
    assert_eq!(lk(NAV_STYLE_VIM, NAV_PREFIX_NONE, GDK_KEY_w, GDK_CONTROL_MASK, Some(&mut next)), NAV_PENDING);
    assert_eq!(next, NAV_PREFIX_CTRL_W);
    assert_eq!(lk(NAV_STYLE_VIM, next, GDK_KEY_w, 0, None), NAV_PANEL_NEXT);
    assert_eq!(lk(NAV_STYLE_VIM, next, GDK_KEY_w, GDK_CONTROL_MASK, None), NAV_PANEL_NEXT);
    assert_eq!(lk(NAV_STYLE_VIM, next, GDK_KEY_W, GDK_SHIFT_MASK, None), NAV_PANEL_PREV);
    assert_eq!(lk(NAV_STYLE_VIM, next, GDK_KEY_h, 0, None), NAV_PANEL_PREV);
    assert_eq!(lk(NAV_STYLE_VIM, next, GDK_KEY_c, 0, None), NAV_TAB_CLOSE);
    assert_eq!(lk(NAV_STYLE_VIM, next, GDK_KEY_x, 0, None), NAV_CANCEL);
    // Other modes' chords do nothing
    assert_eq!(look(NAV_STYLE_VIM, GDK_KEY_n, GDK_CONTROL_MASK), NAV_NONE);
    assert_eq!(look(NAV_STYLE_VIM, GDK_KEY_F6, 0), NAV_NONE);
}

fn emacs() {
    let mut next: c_int = 0;
    assert_eq!(look(NAV_STYLE_EMACS, GDK_KEY_n, GDK_CONTROL_MASK), NAV_DOWN);
    assert_eq!(look(NAV_STYLE_EMACS, GDK_KEY_p, GDK_CONTROL_MASK), NAV_UP);
    assert_eq!(look(NAV_STYLE_EMACS, GDK_KEY_f, GDK_CONTROL_MASK), NAV_FORWARD);
    assert_eq!(look(NAV_STYLE_EMACS, GDK_KEY_b, GDK_CONTROL_MASK), NAV_BACKWARD);
    assert_eq!(look(NAV_STYLE_EMACS, GDK_KEY_v, GDK_CONTROL_MASK), NAV_PAGE_DOWN);
    assert_eq!(look(NAV_STYLE_EMACS, GDK_KEY_v, GDK_ALT_MASK), NAV_PAGE_UP);
    assert_eq!(look(NAV_STYLE_EMACS, GDK_KEY_less, GDK_ALT_MASK | GDK_SHIFT_MASK), NAV_FIRST);
    assert_eq!(look(NAV_STYLE_EMACS, GDK_KEY_greater, GDK_ALT_MASK | GDK_SHIFT_MASK), NAV_LAST);
    assert_eq!(look(NAV_STYLE_EMACS, GDK_KEY_l, GDK_CONTROL_MASK), NAV_RECENTER);
    assert_eq!(look(NAV_STYLE_EMACS, GDK_KEY_o, GDK_CONTROL_MASK), NAV_DISPLAY_DEDICATED);
    assert_eq!(look(NAV_STYLE_VIM, GDK_KEY_o, GDK_CONTROL_MASK), NAV_NONE);
    assert_eq!(look(NAV_STYLE_NOTEPAD, GDK_KEY_o, GDK_CONTROL_MASK), NAV_NONE);
    assert_eq!(look(NAV_STYLE_EMACS, GDK_KEY_s, GDK_CONTROL_MASK), NAV_SEARCH);
    assert_eq!(look(NAV_STYLE_EMACS, GDK_KEY_r, GDK_CONTROL_MASK), NAV_SEARCH_BACKWARD);
    assert_eq!(look(NAV_STYLE_EMACS, GDK_KEY_g, GDK_CONTROL_MASK), NAV_CANCEL);
    assert_eq!(lk(NAV_STYLE_EMACS, NAV_PREFIX_NONE, GDK_KEY_x, GDK_CONTROL_MASK, Some(&mut next)), NAV_PENDING);
    assert_eq!(next, NAV_PREFIX_CTRL_X);
    assert_eq!(lk(NAV_STYLE_EMACS, next, GDK_KEY_o, 0, None), NAV_PANEL_NEXT);
    assert_eq!(lk(NAV_STYLE_EMACS, next, GDK_KEY_k, 0, None), NAV_CANCEL);
    // Ctrl+A / Ctrl+D / Ctrl+U keep their explorer roles
    assert_eq!(look(NAV_STYLE_EMACS, GDK_KEY_a, GDK_CONTROL_MASK), NAV_NONE);
    assert_eq!(look(NAV_STYLE_EMACS, GDK_KEY_d, GDK_CONTROL_MASK), NAV_NONE);
}

fn notepad() {
    assert_eq!(look(NAV_STYLE_NOTEPAD, GDK_KEY_f, GDK_CONTROL_MASK), NAV_SEARCH);
    assert_eq!(look(NAV_STYLE_NOTEPAD, GDK_KEY_b, GDK_CONTROL_MASK), NAV_NONE);
    assert_eq!(look(NAV_STYLE_NOTEPAD, GDK_KEY_F3, 0), NAV_SEARCH_NEXT);
    assert_eq!(look(NAV_STYLE_NOTEPAD, GDK_KEY_F3, GDK_SHIFT_MASK), NAV_SEARCH_PREV);
    assert_eq!(look(NAV_STYLE_NOTEPAD, GDK_KEY_Home, GDK_CONTROL_MASK), NAV_FIRST);
    assert_eq!(look(NAV_STYLE_NOTEPAD, GDK_KEY_End, GDK_CONTROL_MASK), NAV_LAST);
    assert_eq!(look(NAV_STYLE_NOTEPAD, GDK_KEY_F6, 0), NAV_PANEL_NEXT);
    assert_eq!(look(NAV_STYLE_NOTEPAD, GDK_KEY_F6, GDK_SHIFT_MASK), NAV_PANEL_PREV);
    assert_eq!(look(NAV_STYLE_NOTEPAD, GDK_KEY_w, GDK_CONTROL_MASK), NAV_NONE);
}

/// Next / previous tab: gt gT (Vim), C-x <right> <left> (Emacs), Ctrl+Tab
/// (Notepad), Ctrl+PgDn / Ctrl+PgUp (Vim and Notepad)
fn tab_keys() {
    let mut next: c_int = 0;
    assert_eq!(lk(NAV_STYLE_VIM, NAV_PREFIX_G, GDK_KEY_t, 0, Some(&mut next)), NAV_TAB_NEXT);
    assert_eq!(next, NAV_PREFIX_NONE);
    assert_eq!(lk(NAV_STYLE_VIM, NAV_PREFIX_G, GDK_KEY_T, GDK_SHIFT_MASK, None), NAV_TAB_PREV);
    assert_eq!(look(NAV_STYLE_VIM, GDK_KEY_T, GDK_SHIFT_MASK), NAV_NONE);
    assert_eq!(look(NAV_STYLE_VIM, GDK_KEY_Page_Down, GDK_CONTROL_MASK), NAV_TAB_NEXT);
    assert_eq!(look(NAV_STYLE_VIM, GDK_KEY_Page_Up, GDK_CONTROL_MASK), NAV_TAB_PREV);
    assert_eq!(look(NAV_STYLE_NOTEPAD, GDK_KEY_Page_Down, GDK_CONTROL_MASK), NAV_TAB_NEXT);
    assert_eq!(look(NAV_STYLE_NOTEPAD, GDK_KEY_Tab, GDK_CONTROL_MASK), NAV_TAB_NEXT);
    assert_eq!(look(NAV_STYLE_NOTEPAD, GDK_KEY_ISO_Left_Tab, GDK_CONTROL_MASK | GDK_SHIFT_MASK), NAV_TAB_PREV);
    assert_eq!(look(NAV_STYLE_NOTEPAD, GDK_KEY_Tab, 0), NAV_NONE);
    // Strict: not in Emacs, Ctrl+Tab not in Vim
    assert_eq!(look(NAV_STYLE_EMACS, GDK_KEY_Page_Down, GDK_CONTROL_MASK), NAV_NONE);
    assert_eq!(look(NAV_STYLE_VIM, GDK_KEY_Tab, GDK_CONTROL_MASK), NAV_NONE);
    assert_eq!(lk(NAV_STYLE_EMACS, NAV_PREFIX_CTRL_X, GDK_KEY_Right, 0, None), NAV_TAB_NEXT);
    assert_eq!(lk(NAV_STYLE_EMACS, NAV_PREFIX_CTRL_X, GDK_KEY_Left, GDK_CONTROL_MASK, None), NAV_TAB_PREV);
    assert_eq!(cx(GDK_KEY_o, GDK_CONTROL_MASK), NAV_CANCEL);
    // C-x C-f: find-file (quick open); C-x f is not
    assert_eq!(cx(GDK_KEY_f, GDK_CONTROL_MASK), NAV_QUICK_OPEN);
    assert_eq!(cx(GDK_KEY_f, 0), NAV_CANCEL);
    // M-g s: symbols of the project; M-g then another key drops the prefix
    next = NAV_PREFIX_NONE;
    assert_eq!(lk(NAV_STYLE_EMACS, NAV_PREFIX_NONE, GDK_KEY_g, GDK_ALT_MASK, Some(&mut next)), NAV_PENDING);
    assert_eq!(next, NAV_PREFIX_META_G);
    assert_eq!(lk(NAV_STYLE_EMACS, next, GDK_KEY_s, 0, Some(&mut next)), NAV_WORKSPACE_SYMBOLS);
    assert_eq!(next, NAV_PREFIX_NONE);
    assert_eq!(lk(NAV_STYLE_EMACS, NAV_PREFIX_META_G, GDK_KEY_x, 0, None), NAV_CANCEL);
    assert_eq!(lk(NAV_STYLE_EMACS, NAV_PREFIX_META_G, GDK_KEY_s, GDK_CONTROL_MASK, None), NAV_CANCEL);
    assert_eq!(lk(NAV_STYLE_NOTEPAD, NAV_PREFIX_NONE, GDK_KEY_g, GDK_ALT_MASK, None), NAV_NONE);
}

fn search_keys() {
    assert_eq!(sk(NAV_STYLE_VIM, GDK_KEY_Return, 0), NAV_SEARCH_KEY_ACCEPT);
    assert_eq!(sk(NAV_STYLE_VIM, GDK_KEY_Escape, 0), NAV_SEARCH_KEY_ACCEPT);
    assert_eq!(sk(NAV_STYLE_VIM, GDK_KEY_s, GDK_CONTROL_MASK), NAV_SEARCH_KEY_NONE);
    assert_eq!(sk(NAV_STYLE_EMACS, GDK_KEY_s, GDK_CONTROL_MASK), NAV_SEARCH_KEY_NEXT);
    assert_eq!(sk(NAV_STYLE_EMACS, GDK_KEY_r, GDK_CONTROL_MASK), NAV_SEARCH_KEY_PREV);
    assert_eq!(sk(NAV_STYLE_EMACS, GDK_KEY_g, GDK_CONTROL_MASK), NAV_SEARCH_KEY_CANCEL);
    assert_eq!(sk(NAV_STYLE_EMACS, GDK_KEY_Return, 0), NAV_SEARCH_KEY_ACCEPT);
    assert_eq!(sk(NAV_STYLE_NOTEPAD, GDK_KEY_Return, 0), NAV_SEARCH_KEY_NEXT);
    assert_eq!(sk(NAV_STYLE_NOTEPAD, GDK_KEY_Return, GDK_SHIFT_MASK), NAV_SEARCH_KEY_PREV);
    assert_eq!(sk(NAV_STYLE_NOTEPAD, GDK_KEY_F3, 0), NAV_SEARCH_KEY_NEXT);
    assert_eq!(sk(NAV_STYLE_NOTEPAD, GDK_KEY_a, 0), NAV_SEARCH_KEY_NONE);
}
