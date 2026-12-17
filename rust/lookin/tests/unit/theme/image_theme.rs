//! image_theme: theme colours from an image.

use crate::support::{cstr, Suite};
use lookin::theme::image_theme::{image_theme_contrast, image_theme_derive};
use lookin::theme::palette::{palette_parse_color, ROLES};
use std::ffi::{c_char, c_int, CStr};

pub const SUITE: Suite = Suite {
    name: "image_theme",
    display: false,
    cases: &[("contrast", contrast), ("dark", dark), ("light", light), ("grey", grey), ("alpha", alpha)],
    ..Suite::BASE
};

/// PAL_COUNT (src/theme/palette.h)
const PAL_COUNT: usize = ROLES.len();

/// ImageTheme as src/theme/image_theme.h declares it (the Rust keeps its
/// fields to the crate)
#[repr(C)]
struct ImageTheme {
    colors: [[c_char; 8]; PAL_COUNT],
    dark: c_int,
}

impl ImageTheme {
    fn new() -> Self {
        ImageTheme { colors: [[0; 8]; PAL_COUNT], dark: 0 }
    }
    fn color(&self, role: &str) -> &str {
        self.color_at(pal(role))
    }
    fn color_at(&self, i: usize) -> &str {
        // SAFETY: a NUL-terminated "#rrggbb" in its 8 bytes
        unsafe { CStr::from_ptr(self.colors[i].as_ptr()) }.to_str().unwrap()
    }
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
    let (a, b) = (cstr(a), cstr(b));
    // SAFETY: C strings
    unsafe { image_theme_contrast(a.as_ptr(), b.as_ptr()) }
}

fn derive(px: Option<&[u8]>, w: c_int, h: c_int, stride: c_int, channels: c_int, t: &mut ImageTheme) -> bool {
    // SAFETY: px holds h rows of stride bytes (or is NULL); t has the
    // header's layout
    unsafe { image_theme_derive(px.map_or(std::ptr::null(), |p| p.as_ptr()), w, h, stride, channels, (t as *mut ImageTheme).cast()) != 0 }
}

/// Every role is a colour and the main text pairs are readable
fn check_theme(t: &ImageTheme) {
    for i in 0..PAL_COUNT {
        let mut norm = [0 as c_char; 8];
        // SAFETY: a C string and an 8-byte buffer
        assert!(unsafe { palette_parse_color(t.colors[i].as_ptr(), norm.as_mut_ptr()) } != 0);
        // SAFETY: NUL-terminated by palette_parse_color()
        assert_eq!(unsafe { CStr::from_ptr(norm.as_ptr()) }.to_str().unwrap(), t.color_at(i));
    }
    for role in ["fg", "fg_text", "fg_strong"] {
        assert!(contrast_of(t.color(role), t.color("bg_view")) >= 7.0);
    }
    assert!(contrast_of(t.color("fg_muted"), t.color("bg_view")) >= 4.5);
    assert!(contrast_of(t.color("syn_keyword"), t.color("bg_view")) >= 4.5);
    assert!(contrast_of(t.color("syn_string"), t.color("bg_view")) >= 4.5);
    assert!(contrast_of(t.color("accent_fg"), t.color("bg_view")) >= 4.5);
    assert!(contrast_of(t.color("accent_text"), t.color("accent")) >= 3.0);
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
    let mut t = ImageTheme::new();
    assert!(derive(Some(&px), 100, 50, 300, 3, &mut t));
    assert!(t.dark != 0);
    check_theme(&t);
    let bg = rgb_of(t.color("bg_view"));
    let acc = rgb_of(t.color("accent"));
    assert!(bg[2] > bg[0]); // bluish background
    assert!(acc[0] > acc[2]); // orange accent
    assert!(acc[0] > acc[1]);
}

/// A light image gives a light theme
fn light() {
    let paper = [250, 246, 230];
    let teal = [0, 140, 140];
    let px = two_colours(64, 64, 56, paper, teal);
    let mut t = ImageTheme::new();
    assert!(derive(Some(&px), 64, 64, 64 * 3, 3, &mut t));
    assert!(t.dark == 0);
    check_theme(&t);
    let acc = rgb_of(t.color("accent"));
    assert!(acc[1] > acc[0]); // teal accent
}

/// A grey image still gives a usable theme with a coloured accent
fn grey() {
    let grey = [40, 40, 40];
    let px = two_colours(10, 10, 10, grey, grey);
    let mut t = ImageTheme::new();
    assert!(derive(Some(&px), 10, 10, 30, 3, &mut t));
    assert!(t.dark != 0);
    check_theme(&t);
    let acc = rgb_of(t.color("accent"));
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
    let mut t = ImageTheme::new();
    assert!(!derive(Some(&px), 4, 4, 16, 4, &mut t));
    // One opaque dark pixel among transparent white ones
    px[0] = 10;
    px[1] = 10;
    px[2] = 10;
    px[3] = 255;
    assert!(derive(Some(&px), 4, 4, 16, 4, &mut t));
    assert!(t.dark != 0);
    let mut again = ImageTheme::new();
    assert!(derive(Some(&px), 4, 4, 16, 4, &mut again));
    for i in 0..PAL_COUNT {
        assert_eq!(t.color_at(i), again.color_at(i));
    }
    assert!(!derive(None, 4, 4, 16, 4, &mut t));
    assert!(!derive(Some(&px), 4, 4, 8, 4, &mut t));
    assert!(!derive(Some(&px), 4, 4, 16, 2, &mut t));
}
