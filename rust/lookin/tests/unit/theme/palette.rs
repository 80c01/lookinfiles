//! palette: application colours by role.

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::theme::palette::{
    palette_color, palette_css_defines, palette_default, palette_description, palette_expand, palette_lookup, palette_name,
    palette_reset, palette_rgb, palette_set, ROLES,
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

fn s(p: *const std::ffi::c_char) -> Option<&'static str> {
    // SAFETY: NULL or a static string of the module
    unsafe { borrowed(p) }
}

fn set(role: c_int, value: Option<&str>) -> bool {
    let v = value.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { palette_set(role, v.as_ref().map_or(std::ptr::null(), |v| v.as_ptr())) != 0 }
}

fn defaults() {
    palette_reset();
    assert_eq!(s(palette_color(pal("bg_window"))), Some("#191a1b"));
    assert_eq!(s(palette_name(pal("bg_window"))), Some("bg_window"));
    assert_eq!(s(palette_default(pal("accent"))), Some("#0078d4"));
    // Every role has a unique CSS name, a #rrggbb default and a description
    for i in 0..pal_count() {
        let v = s(palette_default(i)).unwrap();
        assert_eq!(v.len(), 7);
        assert!(v.starts_with('#'));
        assert!(s(palette_description(i)).is_some());
        let mut found: c_int = -1;
        // SAFETY: the role's static name and an out pointer
        assert!(unsafe { palette_lookup(palette_name(i), &mut found) } != 0);
        assert_eq!(found, i);
    }
    // SAFETY: a C string, no out pointer
    assert!(unsafe { palette_lookup(c"no_such_role".as_ptr(), std::ptr::null_mut()) } == 0);
    // The terminal takes the 16 ANSI colours as a run of roles
    assert_eq!(pal("ansi_bright_white") - pal("ansi_black"), 15);
}

fn set_and_reset() {
    let fg = pal("fg");
    palette_reset();
    assert!(set(fg, Some("#ABC")));
    assert_eq!(s(palette_color(fg)), Some("#aabbcc"));
    assert!(set(fg, Some("#102030")));
    assert_eq!(s(palette_color(fg)), Some("#102030"));
    // Invalid values change nothing
    assert!(!set(fg, Some("red")));
    assert!(!set(fg, Some("#12345")));
    assert!(!set(fg, Some("#12345g")));
    assert!(!set(fg, None));
    assert_eq!(s(palette_color(fg)), Some("#102030"));
    palette_reset();
    assert_eq!(s(palette_color(fg)), Some("#cccccc"));
}

fn rgb() {
    let fg = pal("fg");
    palette_reset();
    set(fg, Some("#ff8000"));
    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
    // SAFETY: three out pointers
    unsafe { palette_rgb(fg, &mut r, &mut g, &mut b) };
    assert!((r - 1.0f64).abs() <= 1e-9);
    assert!((g - 128.0 / 255.0f64).abs() <= 1e-9);
    assert!((b - 0.0f64).abs() <= 1e-9);
    palette_reset();
}

fn css_defines() {
    palette_reset();
    // SAFETY: a g_malloc'd string
    let css = unsafe { owned(palette_css_defines()) }.unwrap();
    assert!(css.contains("@define-color bg_window #191a1b;\n"));
    assert!(css.contains("@define-color ansi_bright_white #e5e5e5;\n"));
}

fn expand_text(text: &str) -> Option<String> {
    let t = cstr(text);
    // SAFETY: a C string; the result is g_malloc'd
    unsafe { owned(palette_expand(t.as_ptr())) }
}

fn expand() {
    palette_reset();
    let s = expand_text("<style fg=\"@syn_comment\" bg=\"@bg_view\"/> mail@example @nope @");
    assert_eq!(s.as_deref(), Some("<style fg=\"#6a9955\" bg=\"#121314\"/> mail@example @nope @"));
    // The longest name is taken: @fg_text is not @fg followed by "_text"
    let s = expand_text("@fg_text;@fg;");
    assert_eq!(s.as_deref(), Some("#d4d4d4;#cccccc;"));
}
