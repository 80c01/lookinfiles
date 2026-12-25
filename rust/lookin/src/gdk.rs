//! The GDK names the ported modules use: modifier masks, key values
//! (gdk/gdkkeysyms.h; letters and signs are their ASCII code, `b'w' as u32`)

pub use gtk4::gdk::ffi::GDK_SHIFT_MASK as SHIFT_MASK;
pub use gtk4::gdk::ffi::GDK_CONTROL_MASK as CONTROL_MASK;
pub use gtk4::gdk::ffi::GDK_ALT_MASK as ALT_MASK;

pub mod key {
    pub const SHIFT_L: u32 = 0xffe1;
    pub const HYPER_R: u32 = 0xffee;
    pub const ISO_LEVEL3_SHIFT: u32 = 0xfe03;
    pub const ISO_LEVEL5_SHIFT: u32 = 0xfe11;
    pub const ISO_LEFT_TAB: u32 = 0xfe20;
    pub const ISO_ENTER: u32 = 0xfe34;
    pub const TAB: u32 = 0xff09;
    pub const RETURN: u32 = 0xff0d;
    pub const ESCAPE: u32 = 0xff1b;
    pub const HOME: u32 = 0xff50;
    pub const LEFT: u32 = 0xff51;
    pub const UP: u32 = 0xff52;
    pub const RIGHT: u32 = 0xff53;
    pub const DOWN: u32 = 0xff54;
    pub const PAGE_UP: u32 = 0xff55;
    pub const PAGE_DOWN: u32 = 0xff56;
    pub const END: u32 = 0xff57;
    pub const KP_TAB: u32 = 0xff89;
    pub const KP_ENTER: u32 = 0xff8d;
    pub const KP_HOME: u32 = 0xff95;
    pub const KP_LEFT: u32 = 0xff96;
    pub const KP_UP: u32 = 0xff97;
    pub const KP_RIGHT: u32 = 0xff98;
    pub const KP_DOWN: u32 = 0xff99;
    pub const KP_PAGE_UP: u32 = 0xff9a;
    pub const KP_PAGE_DOWN: u32 = 0xff9b;
    pub const KP_END: u32 = 0xff9c;
    pub const F3: u32 = 0xffc0;
    pub const F6: u32 = 0xffc3;
}

extern "C" {
    pub fn gdk_keyval_to_lower(keyval: u32) -> u32;
}

/// gdk_keyval_to_lower()
pub fn to_lower(keyval: u32) -> u32 {
    // SAFETY: a pure function of GDK
    unsafe { gdk_keyval_to_lower(keyval) }
}

/// gdk_keyval_name(): the name of a key value (None: it has none)
pub fn keyval_name(keyval: u32) -> Option<String> {
    // SAFETY: NULL or a C string of GDK's, copied
    unsafe {
        let name = gtk4::gdk::ffi::gdk_keyval_name(keyval);
        crate::glib::cstr(name).map(|n| String::from_utf8_lossy(n).into_owned())
    }
}

/// gdk_keyval_to_unicode(): the character of a key value, 0 for none
pub fn to_unicode(keyval: u32) -> u32 {
    // SAFETY: a pure function of GDK
    unsafe { gtk4::gdk::ffi::gdk_keyval_to_unicode(keyval) }
}

/// The key value of an ASCII character
pub const fn ch(c: u8) -> u32 {
    c as u32
}
