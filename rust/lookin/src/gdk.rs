//! Keys of GDK as characters

#![forbid(unsafe_code)]

use gtk4::gdk::Key;
use gtk4::glib::translate::IntoGlib;

/// The ASCII character of a key, None for the other keys
pub fn ascii(key: Key) -> Option<u8> {
    u8::try_from(key.into_glib()).ok().filter(u8::is_ascii)
}
