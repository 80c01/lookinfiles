//! Keys a native web view hands back to the application (src/preview/web_keys.h)

use crate::glib::Gboolean;
use gtk4::gdk::{Key, ModifierType};
use gtk4::glib::translate::{from_glib, IntoGlib};

/// Keys the page keeps with Ctrl (and Ctrl+Shift): editing and moving in
/// its text fields, finding in the page
fn page_ctrl_key(lower: Key) -> bool {
    matches!(
        lower,
        Key::a
            | Key::c
            | Key::v
            | Key::x
            | Key::y
            | Key::z
            | Key::f
            | Key::BackSpace
            | Key::Delete
            | Key::Insert
            | Key::Left
            | Key::Right
            | Key::Up
            | Key::Down
            | Key::Home
            | Key::End
            | Key::Return
            | Key::KP_Enter
    )
}

/// Whether the key (GDK key value and modifier mask) goes to the
/// application rather than to the page
pub fn web_keys_for_app(keyval: Key, mods: ModifierType) -> bool {
    if keyval.into_glib() == 0 {
        return false;
    }
    if mods.contains(ModifierType::ALT_MASK) {
        return true; // Alt+digit, Alt+Left, Ctrl+Alt+Arrow...
    }
    if mods.contains(ModifierType::CONTROL_MASK) {
        return !page_ctrl_key(keyval.to_lower());
    }
    (Key::F1..=Key::F11).contains(&keyval) && keyval != Key::F3 && keyval != Key::F7
}

/// web_keys_for_app() for the C web engine of Windows (web_engine_win.c)
#[export_name = "web_keys_for_app"]
extern "C" fn web_keys_for_app_c(keyval: u32, mods: u32) -> Gboolean {
    // SAFETY: any number is a key value
    let key: Key = unsafe { from_glib(keyval) };
    web_keys_for_app(key, ModifierType::from_bits_truncate(mods)) as Gboolean
}
