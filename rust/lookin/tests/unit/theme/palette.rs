//! palette: application colours by role.

use crate::support::Suite;
use lookin::theme::palette::{
    palette_color, palette_css_defines, palette_default, palette_description, palette_expand, palette_lookup,
    palette_name, palette_reset, palette_rgb, palette_set, ROLES,
};
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "palette",
    display: false,
    cases: &[
        ("defaults", defaults),
        ("set_and_reset", set_and_reset),
        ("rgb", rgb),
        ("css_defines", css_defines),
        ("expand", expand),
    ],
    ..Suite::BASE
};

/// PAL_<NAME> of src/theme/palette.h: the index of its role in
/// PALETTE_ROLES (ROLES, generated from the header)
fn pal(name: &str) -> c_int {
    ROLES.iter().position(|r| r.0.to_str() == Ok(name)).expect("a role of palette.h") as c_int
}

/// PAL_COUNT
fn pal_count() -> c_int {
    ROLES.len() as c_int
}

fn s(text: &std::ffi::CStr) -> Option<&str> {
    text.to_str().ok()
}

/// No value (a NULL in C) is the empty value
fn set(role: c_int, value: Option<&str>) -> bool {
    palette_set(role, value.unwrap_or("").as_bytes())
}

fn defaults() {
    palette_reset();
    assert_eq!(palette_color(pal("bg_window")).as_str(), "#191a1b");
    assert_eq!(s(palette_name(pal("bg_window"))), Some("bg_window"));
    assert_eq!(s(palette_default(pal("accent"))), Some("#0078d4"));
    // Every role has a unique CSS name, a #rrggbb default and a description
    for i in 0..pal_count() {
        let v = s(palette_default(i)).unwrap();
        assert_eq!(v.len(), 7);
        assert!(v.starts_with('#'));
        assert!(!palette_description(i).is_empty());
        assert_eq!(palette_lookup(palette_name(i).to_bytes()), Some(i as usize));
    }
    assert_eq!(palette_lookup(b"no_such_role"), None);
    // The terminal takes the 16 ANSI colours as a run of roles
    assert_eq!(pal("ansi_bright_white") - pal("ansi_black"), 15);
}

fn set_and_reset() {
    let fg = pal("fg");
    palette_reset();
    assert!(set(fg, Some("#ABC")));
    assert_eq!(palette_color(fg).as_str(), "#aabbcc");
    assert!(set(fg, Some("#102030")));
    assert_eq!(palette_color(fg).as_str(), "#102030");
    // Invalid values change nothing
    assert!(!set(fg, Some("red")));
    assert!(!set(fg, Some("#12345")));
    assert!(!set(fg, Some("#12345g")));
    assert!(!set(fg, None));
    assert_eq!(palette_color(fg).as_str(), "#102030");
    palette_reset();
    assert_eq!(palette_color(fg).as_str(), "#cccccc");
}

fn rgb() {
    let fg = pal("fg");
    palette_reset();
    set(fg, Some("#ff8000"));
    let (r, g, b) = palette_rgb(fg);
    assert!((r - 1.0f64).abs() <= 1e-9);
    assert!((g - 128.0 / 255.0f64).abs() <= 1e-9);
    assert!((b - 0.0f64).abs() <= 1e-9);
    palette_reset();
}

fn css_defines() {
    palette_reset();
    let css = String::from_utf8(palette_css_defines()).unwrap();
    assert!(css.contains("@define-color bg_window #191a1b;\n"));
    assert!(css.contains("@define-color ansi_bright_white #e5e5e5;\n"));
}

fn expand_text(text: &str) -> Option<String> {
    String::from_utf8(palette_expand(text.as_bytes())).ok()
}

fn expand() {
    palette_reset();
    let s = expand_text("<style fg=\"@syn_comment\" bg=\"@bg_view\"/> mail@example @nope @");
    assert_eq!(s.as_deref(), Some("<style fg=\"#6a9955\" bg=\"#121314\"/> mail@example @nope @"));
    // The longest name is taken: @fg_text is not @fg followed by "_text"
    let s = expand_text("@fg_text;@fg;");
    assert_eq!(s.as_deref(), Some("#d4d4d4;#cccccc;"));
}
