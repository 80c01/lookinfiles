//! fonts: application fonts by role.

use crate::support::Suite;
use lookin::theme::fonts::FontRole;
use lookin::theme::fonts::{
    fonts_css_family, fonts_expand, fonts_family, fonts_mark_base, fonts_math_family, fonts_reset, fonts_set,
    fonts_size, fonts_valid_family, fonts_zoom_percent,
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

// FontRole (theme/fonts.rs)

fn family(role: FontRole) -> String {
    fonts_family(role)
}

fn set(role: FontRole, family: Option<&str>, size: c_int) -> bool {
    fonts_set(role, family.map(str::as_bytes), size)
}

fn defaults() {
    fonts_reset();
    assert_eq!(fonts_size(FontRole::Ui), 13);
    assert_eq!(fonts_size(FontRole::Code), 13);
    assert!(family(FontRole::Ui).ends_with("sans-serif"));
    assert!(family(FontRole::Code).ends_with("monospace"));
    assert!(fonts_valid_family(fonts_math_family().as_bytes()));
    assert!(fonts_math_family().ends_with("serif"));
}

fn set_and_reset() {
    fonts_reset();
    assert!(set(FontRole::Code, Some("Fira Code, monospace"), 15));
    assert_eq!(family(FontRole::Code), "Fira Code, monospace");
    assert_eq!(fonts_size(FontRole::Code), 15);
    // NULL / 0 keep the current value
    assert!(set(FontRole::Code, None, 14));
    assert_eq!(family(FontRole::Code), "Fira Code, monospace");
    assert!(set(FontRole::Code, Some("Iosevka"), 0));
    assert_eq!(fonts_size(FontRole::Code), 14);
    // Invalid values change nothing
    assert!(!set(FontRole::Code, Some("Evil'; }"), 0));
    assert!(!set(FontRole::Code, Some("A,,B"), 0));
    assert!(!set(FontRole::Code, Some(""), 0));
    assert!(!set(FontRole::Code, None, 200));
    assert_eq!(family(FontRole::Code), "Iosevka");
    assert_eq!(fonts_size(FontRole::Code), 14);
    fonts_reset();
    assert_eq!(fonts_size(FontRole::Code), 13);
}

fn css_family() {
    fonts_reset();
    set(FontRole::Ui, Some("Segoe UI,  Noto Sans , sans-serif"), 0);
    assert_eq!(fonts_css_family(FontRole::Ui), "'Segoe UI', 'Noto Sans', sans-serif");
    fonts_reset();
}

fn expand() {
    fonts_reset();
    set(FontRole::Ui, Some("Ubuntu, sans-serif"), 15);
    set(FontRole::Code, Some("Hack"), 12);
    let css = concat!(
        "a { font-family: @font_ui; font-size: @size_small; color: @fg; }",
        " b { font: @size_bar @font_code; } c { font-size: @size_title; } d { font-size: @size_code; }",
        " e { font-size: @size_normal; }"
    );
    let s = String::from_utf8(fonts_expand(css.as_bytes())).unwrap();
    assert_eq!(
        s,
        concat!(
            "a { font-family: 'Ubuntu', sans-serif; font-size: 13px; color: @fg; }",
            " b { font: 14px 'Hack'; } c { font-size: 18px; } d { font-size: 12px; }",
            " e { font-size: 15px; }"
        )
    );
    fonts_reset();
}

fn zoom() {
    fonts_reset();
    fonts_mark_base();
    assert_eq!(fonts_zoom_percent(), 100);
    set(FontRole::Code, None, 16);
    assert_eq!(fonts_zoom_percent(), 123);
    fonts_mark_base();
    assert_eq!(fonts_zoom_percent(), 100);
    fonts_reset();
    fonts_mark_base();
}
