//! web_keys: keys a native web view hands back.

use crate::support::Suite;
use crate::support::{gdk_key, gdk_mods};
use gtk4::gdk::ffi::*;
use lookin::preview::web_keys::web_keys_for_app;

pub const SUITE: Suite = Suite {
    name: "web_keys",
    display: false,
    cases: &[("app_shortcuts", app_shortcuts), ("function_keys", function_keys), ("page_keys", page_keys)],
    ..Suite::BASE
};

fn app(key: u32, mods: u32) -> bool {
    web_keys_for_app(gdk_key(key), gdk_mods(mods))
}

const CTRL: u32 = GDK_CONTROL_MASK;
const SHIFT: u32 = GDK_SHIFT_MASK;
const ALT: u32 = GDK_ALT_MASK;

fn app_shortcuts() {
    assert!(app(GDK_KEY_q as u32, CTRL));
    assert!(app(GDK_KEY_w as u32, CTRL));
    assert!(app(GDK_KEY_l as u32, CTRL));
    assert!(app(GDK_KEY_Tab as u32, CTRL));
    assert!(app(GDK_KEY_ISO_Left_Tab as u32, CTRL | SHIFT));
    assert!(app(GDK_KEY_Page_Down as u32, CTRL));
    assert!(app(GDK_KEY_B as u32, CTRL | SHIFT));
    assert!(app(GDK_KEY_equal as u32, CTRL));
    assert!(app(GDK_KEY_1 as u32, ALT));
    assert!(app(GDK_KEY_Left as u32, ALT));
    assert!(app(GDK_KEY_Right as u32, CTRL | ALT));
    assert!(app(GDK_KEY_h as u32, CTRL | ALT));
}

fn function_keys() {
    assert!(app(GDK_KEY_F1 as u32, 0));
    assert!(app(GDK_KEY_F5 as u32, 0));
    assert!(app(GDK_KEY_F6 as u32, SHIFT));
    assert!(!app(GDK_KEY_F3 as u32, 0));
    assert!(!app(GDK_KEY_F7 as u32, 0));
    assert!(!app(GDK_KEY_F12 as u32, 0));
}

fn page_keys() {
    assert!(!app(GDK_KEY_c as u32, CTRL));
    assert!(!app(GDK_KEY_V as u32, CTRL | SHIFT));
    assert!(!app(GDK_KEY_a as u32, CTRL));
    assert!(!app(GDK_KEY_Z as u32, CTRL | SHIFT));
    assert!(!app(GDK_KEY_f as u32, CTRL));
    assert!(!app(GDK_KEY_Left as u32, CTRL | SHIFT));
    assert!(!app(GDK_KEY_BackSpace as u32, CTRL));
    assert!(!app(GDK_KEY_Escape as u32, 0));
    assert!(!app(GDK_KEY_Tab as u32, 0));
    assert!(!app(GDK_KEY_Left as u32, 0));
    assert!(!app(GDK_KEY_a as u32, 0));
    assert!(!app(0, CTRL));
}
