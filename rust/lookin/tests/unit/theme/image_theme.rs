//! image_theme: theme colours from an image.

use crate::support::Suite;
use lookin::theme::image_theme::{image_theme_contrast, image_theme_derive, ImageTheme};
use lookin::theme::palette::{self, ROLES};

pub const SUITE: Suite = Suite {
    name: "image_theme",
    display: false,
    cases: &[("contrast", contrast), ("dark", dark), ("light", light), ("grey", grey), ("alpha", alpha)],
    ..Suite::BASE
};

/// PAL_COUNT (src/theme/palette.h)
const PAL_COUNT: usize = ROLES.len();

fn color<'a>(t: &'a ImageTheme, role: &str) -> &'a str {
    t.color(pal(role))
}

/// PAL_<NAME> (src/theme/palette.h): the index of the role in ROLES
fn pal(name: &str) -> usize {
    ROLES.iter().position(|r| r.0.to_str() == Ok(name)).expect("a role")
}

/// A width x height RGB image: the left part (split columns) in colour a,
/// the rest in colour b
fn two_colours(width: usize, height: usize, split: usize, a: [u8; 3], b: [u8; 3]) -> Vec<u8> {
    let mut px = vec![0u8; width * height * 3];
    for y in 0..height {
        for x in 0..width {
            let c = if x < split { a } else { b };
            let p = (y * width + x) * 3;
            px[p..p + 3].copy_from_slice(&c);
        }
    }
    px
}

fn rgb_of(hex: &str) -> [i32; 3] {
    let v = u32::from_str_radix(&hex[1..], 16).unwrap();
    [(v >> 16) as i32 & 0xff, (v >> 8) as i32 & 0xff, v as i32 & 0xff]
}

fn contrast_of(a: &str, b: &str) -> f64 {
    image_theme_contrast(a, b)
}

/// No pixels (a NULL in C) is the empty slice
fn derive(px: Option<&[u8]>, w: i32, h: i32, stride: i32, channels: i32, t: &mut Option<ImageTheme>) -> bool {
    *t = image_theme_derive(px.unwrap_or(&[]), w, h, stride, channels);
    t.is_some()
}

/// Every role is a colour and the main text pairs are readable
fn check_theme(t: &ImageTheme) {
    for i in 0..PAL_COUNT {
        let norm = palette::palette_parse_color(t.color(i).as_bytes()).expect("a colour");
        assert_eq!(&norm[..7], t.color(i).as_bytes());
    }
    for role in ["fg", "fg_text", "fg_strong"] {
        assert!(contrast_of(color(t, role), color(&t, "bg_view")) >= 7.0);
    }
    assert!(contrast_of(color(&t, "fg_muted"), color(&t, "bg_view")) >= 4.5);
    assert!(contrast_of(color(&t, "syn_keyword"), color(&t, "bg_view")) >= 4.5);
    assert!(contrast_of(color(&t, "syn_string"), color(&t, "bg_view")) >= 4.5);
    assert!(contrast_of(color(&t, "accent_fg"), color(&t, "bg_view")) >= 4.5);
    assert!(contrast_of(color(&t, "accent_text"), color(&t, "accent")) >= 3.0);
}

fn contrast() {
    assert!((contrast_of("#000", "#fff") - 21.0).abs() < 0.01);
    assert!((contrast_of("#777777", "#777777") - 1.0).abs() < 0.001);
    assert_eq!(contrast_of("red", "#fff"), 0.0);
}

/// A dark blue image with an orange spot: dark theme, blue-tinted
/// surfaces, orange accent
fn dark() {
    let navy = [16, 24, 48];
    let orange = [240, 120, 20];
    let px = two_colours(100, 50, 90, navy, orange);
    let mut t = None;
    assert!(derive(Some(&px), 100, 50, 300, 3, &mut t));
    let t = t.unwrap();
    assert!(t.dark);
    check_theme(&t);
    let bg = rgb_of(color(&t, "bg_view"));
    let acc = rgb_of(color(&t, "accent"));
    assert!(bg[2] > bg[0]); // bluish background
    assert!(acc[0] > acc[2]); // orange accent
    assert!(acc[0] > acc[1]);
}

/// A light image gives a light theme
fn light() {
    let paper = [250, 246, 230];
    let teal = [0, 140, 140];
    let px = two_colours(64, 64, 56, paper, teal);
    let mut t = None;
    assert!(derive(Some(&px), 64, 64, 64 * 3, 3, &mut t));
    let t = t.unwrap();
    assert!(!t.dark);
    check_theme(&t);
    let acc = rgb_of(color(&t, "accent"));
    assert!(acc[1] > acc[0]); // teal accent
}

/// A grey image still gives a usable theme with a coloured accent
fn grey() {
    let grey = [40, 40, 40];
    let px = two_colours(10, 10, 10, grey, grey);
    let mut t = None;
    assert!(derive(Some(&px), 10, 10, 30, 3, &mut t));
    let t = t.unwrap();
    assert!(t.dark);
    check_theme(&t);
    let acc = rgb_of(color(&t, "accent"));
    assert!(acc[2] > acc[0] + 40);
}

/// Transparent pixels are ignored; a fully transparent image gives nothing;
/// the result does not change between runs
fn alpha() {
    let mut px = [0u8; 4 * 4 * 4];
    for i in (0..px.len()).step_by(4) {
        px[i] = 255;
        px[i + 1] = 255;
        px[i + 2] = 255;
        px[i + 3] = 0;
    }
    let mut t = None;
    assert!(!derive(Some(&px), 4, 4, 16, 4, &mut t));
    // One opaque dark pixel among transparent white ones
    px[0] = 10;
    px[1] = 10;
    px[2] = 10;
    px[3] = 255;
    assert!(derive(Some(&px), 4, 4, 16, 4, &mut t));
    assert!(t.as_ref().unwrap().dark);
    let mut again = None;
    assert!(derive(Some(&px), 4, 4, 16, 4, &mut again));
    for i in 0..PAL_COUNT {
        assert_eq!(t.as_ref().unwrap().color(i), again.as_ref().unwrap().color(i));
    }
    assert!(!derive(None, 4, 4, 16, 4, &mut t));
    assert!(!derive(Some(&px), 4, 4, 8, 4, &mut t));
    assert!(!derive(Some(&px), 4, 4, 16, 2, &mut t));
}
