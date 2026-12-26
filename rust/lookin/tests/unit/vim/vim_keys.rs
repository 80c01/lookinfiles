//! vim_keys: key codes, GDK conversion, notation.

use crate::support::Suite;
use crate::support::{gdk_key, gdk_mods};
use gtk4::gdk::ffi as gdk;
use lookin::vim::vim_keys::{
    ctrl, from_notation, to_display, vim_key_from_gdk, vim_key_normalize, vim_keys_append, KEY_BS, KEY_CR, KEY_DEL,
    KEY_DOWN, KEY_ESC, KEY_HOME, KEY_INSERT, KEY_LEFT, KEY_NL, KEY_PAGEDOWN, KEY_PAGEUP, KEY_TAB, KEY_UP,
};

pub const SUITE: Suite = Suite {
    name: "vim_keys",
    display: false,
    cases: &[
        ("from_gdk_special", from_gdk_special),
        ("from_gdk_ctrl", from_gdk_ctrl),
        ("from_gdk_text", from_gdk_text),
        ("normalize", normalize),
        ("notation", notation),
    ],
    ..Suite::BASE
};

fn from_gdk(keyval: i32, state: gdk::GdkModifierType) -> u32 {
    vim_key_from_gdk(gdk_key(keyval as u32), gdk_mods(state))
}

fn from_gdk_special() {
    assert_eq!(from_gdk(gdk::GDK_KEY_Escape, 0), KEY_ESC);
    assert_eq!(from_gdk(gdk::GDK_KEY_Escape, gdk::GDK_CONTROL_MASK), KEY_ESC);
    assert_eq!(from_gdk(gdk::GDK_KEY_Return, 0), KEY_CR);
    assert_eq!(from_gdk(gdk::GDK_KEY_KP_Enter, gdk::GDK_SHIFT_MASK), KEY_CR);
    assert_eq!(from_gdk(gdk::GDK_KEY_Return, gdk::GDK_CONTROL_MASK), 0);
    assert_eq!(from_gdk(gdk::GDK_KEY_BackSpace, 0), KEY_BS);
    assert_eq!(from_gdk(gdk::GDK_KEY_BackSpace, gdk::GDK_SHIFT_MASK), KEY_BS);
    assert_eq!(from_gdk(gdk::GDK_KEY_Tab, 0), KEY_TAB);
    assert_eq!(from_gdk(gdk::GDK_KEY_Tab, gdk::GDK_SHIFT_MASK), 0);
    assert_eq!(from_gdk(gdk::GDK_KEY_ISO_Left_Tab, 0), 0);
    assert_eq!(from_gdk(gdk::GDK_KEY_Delete, gdk::GDK_SHIFT_MASK), KEY_DEL);
    assert_eq!(from_gdk(gdk::GDK_KEY_KP_Left, 0), KEY_LEFT);
    assert_eq!(from_gdk(gdk::GDK_KEY_Right, gdk::GDK_SHIFT_MASK), 0);
    assert_eq!(from_gdk(gdk::GDK_KEY_Up, 0), KEY_UP);
    assert_eq!(from_gdk(gdk::GDK_KEY_KP_Down, 0), KEY_DOWN);
    assert_eq!(from_gdk(gdk::GDK_KEY_Home, 0), KEY_HOME);
    assert_eq!(from_gdk(gdk::GDK_KEY_End, gdk::GDK_CONTROL_MASK), 0);
    assert_eq!(from_gdk(gdk::GDK_KEY_Page_Up, 0), KEY_PAGEUP);
    assert_eq!(from_gdk(gdk::GDK_KEY_KP_Page_Down, 0), KEY_PAGEDOWN);
    assert_eq!(from_gdk(gdk::GDK_KEY_Insert, 0), KEY_INSERT);
    assert_eq!(from_gdk(gdk::GDK_KEY_F1, 0), 0);
    assert_eq!(from_gdk(gdk::GDK_KEY_Control_L, gdk::GDK_CONTROL_MASK), 0);
}

fn from_gdk_ctrl() {
    assert_eq!(from_gdk(gdk::GDK_KEY_r, gdk::GDK_CONTROL_MASK), ctrl(b'r'));
    assert_eq!(from_gdk(gdk::GDK_KEY_R, gdk::GDK_CONTROL_MASK), ctrl(b'r'));
    // Ctrl-M, Ctrl-I, Ctrl-H, Ctrl-J are the canonical keys
    assert_eq!(from_gdk(gdk::GDK_KEY_m, gdk::GDK_CONTROL_MASK), KEY_CR);
    assert_eq!(from_gdk(gdk::GDK_KEY_i, gdk::GDK_CONTROL_MASK), KEY_TAB);
    assert_eq!(from_gdk(gdk::GDK_KEY_h, gdk::GDK_CONTROL_MASK), KEY_BS);
    assert_eq!(from_gdk(gdk::GDK_KEY_j, gdk::GDK_CONTROL_MASK), KEY_NL);
    assert_eq!(from_gdk(gdk::GDK_KEY_bracketleft, gdk::GDK_CONTROL_MASK), KEY_ESC);
    assert_eq!(from_gdk(gdk::GDK_KEY_bracketright, gdk::GDK_CONTROL_MASK), ctrl(b']'));
    assert_eq!(from_gdk(gdk::GDK_KEY_backslash, gdk::GDK_CONTROL_MASK), ctrl(b'\\'));
    assert_eq!(from_gdk(gdk::GDK_KEY_6, gdk::GDK_CONTROL_MASK), ctrl(b'^'));
    assert_eq!(from_gdk(gdk::GDK_KEY_asciicircum, gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK), ctrl(b'^'));
    assert_eq!(from_gdk(gdk::GDK_KEY_underscore, gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK), ctrl(b'_'));
    assert_eq!(from_gdk(gdk::GDK_KEY_minus, gdk::GDK_CONTROL_MASK), ctrl(b'_'));
    assert_eq!(from_gdk(gdk::GDK_KEY_space, gdk::GDK_CONTROL_MASK), ctrl(b'@'));
    assert_eq!(from_gdk(gdk::GDK_KEY_at, gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK), ctrl(b'@'));
    assert_eq!(from_gdk(gdk::GDK_KEY_V, gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK), 0);
    assert_eq!(from_gdk(gdk::GDK_KEY_period, gdk::GDK_CONTROL_MASK), 0);
    assert_eq!(from_gdk(gdk::GDK_KEY_a, gdk::GDK_ALT_MASK), 0);
    assert_eq!(from_gdk(gdk::GDK_KEY_a, gdk::GDK_SUPER_MASK), 0);
    assert_eq!(from_gdk(gdk::GDK_KEY_Escape, gdk::GDK_META_MASK), 0);
}

fn from_gdk_text() {
    assert_eq!(from_gdk(gdk::GDK_KEY_a, 0), b'a' as u32);
    assert_eq!(from_gdk(gdk::GDK_KEY_A, gdk::GDK_SHIFT_MASK), b'A' as u32);
    assert_eq!(from_gdk(gdk::GDK_KEY_eacute, 0), 0xe9);
    assert_eq!(from_gdk(gdk::GDK_KEY_EuroSign, 0), 0x20ac);
    assert_eq!(from_gdk(gdk::GDK_KEY_space, 0), b' ' as u32);
    assert_eq!(from_gdk(gdk::GDK_KEY_Shift_L, gdk::GDK_SHIFT_MASK), 0);
}

fn normalize() {
    assert_eq!(vim_key_normalize(0x1b), KEY_ESC);
    assert_eq!(vim_key_normalize(b'\r' as u32), KEY_CR);
    assert_eq!(vim_key_normalize(0x08), KEY_BS);
    assert_eq!(vim_key_normalize(0x7f), KEY_BS);
    assert_eq!(vim_key_normalize(b'\t' as u32), KEY_TAB);
    assert_eq!(vim_key_normalize(b'\n' as u32), KEY_NL);
    assert_eq!(vim_key_normalize(0x01), ctrl(b'a'));
    assert_eq!(vim_key_normalize(0x1a), ctrl(b'z'));
    assert_eq!(vim_key_normalize(0x00), ctrl(b'@'));
    assert_eq!(vim_key_normalize(0x1c), ctrl(b'\\'));
    assert_eq!(vim_key_normalize(0x1d), ctrl(b']'));
    assert_eq!(vim_key_normalize(0x1e), ctrl(b'^'));
    assert_eq!(vim_key_normalize(0x1f), ctrl(b'_'));
    assert_eq!(vim_key_normalize(ctrl(b'[')), KEY_ESC);
    assert_eq!(vim_key_normalize(ctrl(b'm')), KEY_CR);
    assert_eq!(vim_key_normalize(ctrl(b'h')), KEY_BS);
    assert_eq!(vim_key_normalize(ctrl(b'i')), KEY_TAB);
    assert_eq!(vim_key_normalize(ctrl(b'j')), KEY_NL);
    assert_eq!(vim_key_normalize(ctrl(b'r')), ctrl(b'r'));
    assert_eq!(vim_key_normalize(b'x' as u32), b'x' as u32);
    assert_eq!(vim_key_normalize(0xe9), 0xe9);
}

fn check_notation(notation: &str, shown: &str) {
    let got = to_display(&from_notation(notation.as_bytes()));
    assert_eq!(String::from_utf8(got).as_deref(), Ok(shown));
}

fn notation() {
    check_notation("a<Esc><C-r><lt>b<CR>", "a^[^R<b^M");
    check_notation("<esc><ENTER><Return><bs><Tab><NL>", "^[^M^M^H^I^J");
    check_notation("<Del><Left><Right><Up><Down>", "<Del><Left><Right><Up><Down>");
    check_notation("<Home><End><PageUp><PageDown><Insert>", "<Home><End><PageUp><PageDown><Insert>");
    check_notation("<Space>x<Bar>", " x|");
    check_notation("<C-[><C-m><C-h><C-i><C-j>", "^[^M^H^I^J");
    check_notation("<C-A><c-@><C-]>", "^A^@^]");
    // Unknown, empty, unterminated and long names stay text
    check_notation("<foo><><C-ab><Esc", "<foo><><C-ab><Esc");
    check_notation("<<Esc>>", "<^[>");
    check_notation("é<Esc>日", "é^[日");
    // Control characters are keys
    check_notation("\x1b\r\t\x01", "^[^M^I^A");
    assert_eq!(from_notation(b""), b"");
    assert_eq!(to_display(b""), b"");
    let mut s = Vec::new();
    vim_keys_append(&mut s, KEY_ESC);
    vim_keys_append(&mut s, b'q' as u32);
    assert_eq!(to_display(&s), b"^[q");
}
