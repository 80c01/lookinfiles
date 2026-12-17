//! fonts: application fonts by role.

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::theme::fonts::{
    fonts_css_family, fonts_expand, fonts_family, fonts_mark_base, fonts_math_family, fonts_reset, fonts_set, fonts_size,
    fonts_valid_family, fonts_zoom_percent,
};
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "fonts",
    display: false,
    cases: &[
        ("defaults", defaults),
        ("set_and_reset", set_and_reset),
        ("css_family", css_family),
        ("expand", expand),
        ("zoom", zoom),
    ],
    ..Suite::BASE
};

// FontRole (src/theme/fonts.h)
const FONT_UI: c_int = 0;
const FONT_CODE: c_int = 1;

fn family(role: c_int) -> &'static str {
    // SAFETY: a static string of the module
    unsafe { borrowed(fonts_family(role)) }.expect("family")
}

fn set(role: c_int, family: Option<&str>, size: c_int) -> bool {
    let f = family.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { fonts_set(role, f.as_ref().map_or(std::ptr::null(), |f| f.as_ptr()), size) != 0 }
}

fn defaults() {
    fonts_reset();
    assert_eq!(fonts_size(FONT_UI), 13);
    assert_eq!(fonts_size(FONT_CODE), 13);
    assert!(family(FONT_UI).ends_with("sans-serif"));
    assert!(family(FONT_CODE).ends_with("monospace"));
    // SAFETY: a static string
    assert!(unsafe { fonts_valid_family(fonts_math_family()) } != 0);
    // SAFETY: a static string
    assert!(unsafe { borrowed(fonts_math_family()) }.unwrap().ends_with("serif"));
}

fn set_and_reset() {
    fonts_reset();
    assert!(set(FONT_CODE, Some("Fira Code, monospace"), 15));
    assert_eq!(family(FONT_CODE), "Fira Code, monospace");
    assert_eq!(fonts_size(FONT_CODE), 15);
    // NULL / 0 keep the current value
    assert!(set(FONT_CODE, None, 14));
    assert_eq!(family(FONT_CODE), "Fira Code, monospace");
    assert!(set(FONT_CODE, Some("Iosevka"), 0));
    assert_eq!(fonts_size(FONT_CODE), 14);
    // Invalid values change nothing
    assert!(!set(FONT_CODE, Some("Evil'; }"), 0));
    assert!(!set(FONT_CODE, Some("A,,B"), 0));
    assert!(!set(FONT_CODE, Some(""), 0));
    assert!(!set(FONT_CODE, None, 200));
    assert_eq!(family(FONT_CODE), "Iosevka");
    assert_eq!(fonts_size(FONT_CODE), 14);
    fonts_reset();
    assert_eq!(fonts_size(FONT_CODE), 13);
}

fn css_family() {
    fonts_reset();
    set(FONT_UI, Some("Segoe UI,  Noto Sans , sans-serif"), 0);
    // SAFETY: a g_malloc'd string
    let css = unsafe { owned(fonts_css_family(FONT_UI)) };
    assert_eq!(css.as_deref(), Some("'Segoe UI', 'Noto Sans', sans-serif"));
    fonts_reset();
}

fn expand() {
    fonts_reset();
    set(FONT_UI, Some("Ubuntu, sans-serif"), 15);
    set(FONT_CODE, Some("Hack"), 12);
    let css = cstr(concat!(
        "a { font-family: @font_ui; font-size: @size_small; color: @fg; }",
        " b { font: @size_bar @font_code; } c { font-size: @size_title; } d { font-size: @size_code; }",
        " e { font-size: @size_normal; }"
    ));
    // SAFETY: a C string; the result is g_malloc'd
    let s = unsafe { owned(fonts_expand(css.as_ptr())) };
    assert_eq!(
        s.as_deref(),
        Some(concat!(
            "a { font-family: 'Ubuntu', sans-serif; font-size: 13px; color: @fg; }",
            " b { font: 14px 'Hack'; } c { font-size: 18px; } d { font-size: 12px; }",
            " e { font-size: 15px; }"
        ))
    );
    fonts_reset();
}

fn zoom() {
    fonts_reset();
    fonts_mark_base();
    assert_eq!(fonts_zoom_percent(), 100);
    set(FONT_CODE, None, 16);
    assert_eq!(fonts_zoom_percent(), 123);
    fonts_mark_base();
    assert_eq!(fonts_zoom_percent(), 100);
    fonts_reset();
    fonts_mark_base();
}
