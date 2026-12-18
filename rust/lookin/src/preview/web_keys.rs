//! Keys a native web view hands back to the application (src/preview/web_keys.h)

use crate::glib::Gboolean;

extern "C" {
    fn gdk_keyval_to_lower(keyval: u32) -> u32;
}

use gtk4::gdk::ffi::GDK_CONTROL_MASK as CONTROL_MASK;
use gtk4::gdk::ffi::GDK_ALT_MASK as ALT_MASK;

mod key {
    pub const A: u32 = 0x061;
    pub const C: u32 = 0x063;
    pub const F: u32 = 0x066;
    pub const V: u32 = 0x076;
    pub const X: u32 = 0x078;
    pub const Y: u32 = 0x079;
    pub const Z: u32 = 0x07a;
    pub const BACKSPACE: u32 = 0xff08;
    pub const RETURN: u32 = 0xff0d;
    pub const HOME: u32 = 0xff50;
    pub const LEFT: u32 = 0xff51;
    pub const UP: u32 = 0xff52;
    pub const RIGHT: u32 = 0xff53;
    pub const DOWN: u32 = 0xff54;
    pub const END: u32 = 0xff57;
    pub const INSERT: u32 = 0xff63;
    pub const KP_ENTER: u32 = 0xff8d;
    pub const F1: u32 = 0xffbe;
    pub const F3: u32 = 0xffc0;
    pub const F7: u32 = 0xffc4;
    pub const F11: u32 = 0xffc8;
    pub const DELETE: u32 = 0xffff;
}

/// Keys the page keeps with Ctrl (and Ctrl+Shift): editing and moving in
/// its text fields, finding in the page
fn page_ctrl_key(lower: u32) -> bool {
    use key::*;
    matches!(
        lower,
        A | C | V | X | Y | Z | F | BACKSPACE | DELETE | INSERT | LEFT | RIGHT | UP | DOWN | HOME | END | RETURN | KP_ENTER
    )
}

#[no_mangle]
pub extern "C" fn web_keys_for_app(keyval: u32, mods: u32) -> Gboolean {
    if keyval == 0 {
        return 0;
    }
    if mods & ALT_MASK != 0 {
        return 1; // Alt+digit, Alt+Left, Ctrl+Alt+Arrow...
    }
    if mods & CONTROL_MASK != 0 {
        // SAFETY: a pure GDK function on a number
        return !page_ctrl_key(unsafe { gdk_keyval_to_lower(keyval) }) as Gboolean;
    }
    ((key::F1..=key::F11).contains(&keyval) && keyval != key::F3 && keyval != key::F7) as Gboolean
}
