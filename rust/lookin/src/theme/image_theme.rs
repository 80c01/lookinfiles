//! A theme's colours from the colours of an image (theme/image_theme.rs)

#![forbid(unsafe_code)]

use crate::theme::palette::{self, ROLES};
use std::f64::consts::PI;

const COUNT: usize = ROLES.len();

/// The colours image_theme_derive() gives
pub struct ImageTheme {
    /// "#rrggbb" by role, NUL-terminated
    pub(crate) colors: [[u8; 8]; COUNT],
    /// Dark interface
    pub dark: bool,
}

impl ImageTheme {
    /// The colour of a role (PAL_...): "#rrggbb"
    pub fn color(&self, role: usize) -> &str {
        std::str::from_utf8(hex_of(&self.colors[role])).unwrap_or("")
    }
}

/// The index of a palette role by its name (bg_view: PAL_BG_VIEW)
fn r(name: &[u8]) -> usize {
    palette::palette_lookup(name).unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Colour spaces: sRGB, OKLab and OKLCH (L 0..1, C 0..~0.37, h in degrees)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Default)]
struct Lab {
    l: f64,
    a: f64,
    b: f64,
}

#[derive(Clone, Copy, Default)]
struct Lch {
    l: f64,
    c: f64,
    h: f64,
}

fn to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn from_linear(c: f64) -> f64 {
    if c <= 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

fn lab_from_rgb8(r8: u8, g8: u8, b8: u8) -> Lab {
    let (r, g, b) = (to_linear(r8 as f64 / 255.0), to_linear(g8 as f64 / 255.0), to_linear(b8 as f64 / 255.0));
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    Lab {
        l: 0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        a: 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        b: 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    }
}

impl Lch {
    /// Linear RGB of an OKLCH colour; None when outside sRGB (rgb is still set)
    fn to_linear(self, rgb: &mut [f64; 3]) -> bool {
        let (a, b) = (self.c * (self.h * PI / 180.0).cos(), self.c * (self.h * PI / 180.0).sin());
        let l = self.l + 0.3963377774 * a + 0.2158037573 * b;
        let m = self.l - 0.1055613458 * a - 0.0638541728 * b;
        let s = self.l - 0.0894841775 * a - 1.2914855480 * b;
        let (l, m, s) = (l * l * l, m * m * m, s * s * s);
        rgb[0] = 4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s;
        rgb[1] = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s;
        rgb[2] = -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s;
        let eps = 1e-6;
        rgb.iter().all(|&v| !(v < -eps || v > 1.0 + eps))
    }
}

/// CLAMP() of GLib (NaN goes to the high bound, as its comparisons do)
fn clamp(x: f64, lo: f64, hi: f64) -> f64 {
    if x > hi {
        hi
    } else if x < lo {
        lo
    } else {
        x
    }
}

/// MAX() / MIN() of GLib
fn max(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

fn min(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

impl Lch {
    /// "#rrggbb" of an OKLCH colour; chroma reduced until it fits in sRGB
    fn to_hex(mut self) -> [u8; 8] {
        self.l = clamp(self.l, 0.0, 1.0);
        self.c = max(self.c, 0.0);
        let mut rgb = [0.0; 3];
        if !self.to_linear(&mut rgb) {
            let (mut lo, mut hi) = (0.0, self.c);
            for _ in 0..24 {
                let t = Lch { l: self.l, c: (lo + hi) / 2.0, h: self.h };
                if t.to_linear(&mut rgb) {
                    lo = t.c;
                } else {
                    hi = t.c;
                }
            }
            self.c = lo;
            self.to_linear(&mut rgb);
        }
        let mut out = [0u8; 8];
        let v: Vec<u32> = rgb
            .iter()
            .map(|&x| (clamp(from_linear(clamp(x, 0.0, 1.0)), 0.0, 1.0) * 255.0).round() as i64 as u32)
            .collect();
        let s = format!("#{:02x}{:02x}{:02x}", v[0], v[1], v[2]);
        out[..7].copy_from_slice(&s.as_bytes()[..7]);
        out
    }
}

fn hue_diff(a: f64, b: f64) -> f64 {
    (a - b + 540.0) % 360.0 - 180.0
}

fn luminance_hex(hex: &[u8]) -> f64 {
    let Some(norm) = palette::palette_parse_color(hex) else { return -1.0 };
    let v = u32::from_str_radix(std::str::from_utf8(&norm[1..7]).unwrap_or("0"), 16).unwrap_or(0);
    0.2126 * to_linear(((v >> 16) & 0xff) as f64 / 255.0)
        + 0.7152 * to_linear(((v >> 8) & 0xff) as f64 / 255.0)
        + 0.0722 * to_linear((v & 0xff) as f64 / 255.0)
}

/// The bytes of a color up to its NUL
fn hex_of(c: &[u8; 8]) -> &[u8] {
    &c[..c.iter().position(|&b| b == 0).unwrap_or(8)]
}

fn contrast(a: &[u8], b: &[u8]) -> f64 {
    let (la, lb) = (luminance_hex(a), luminance_hex(b));
    if la < 0.0 || lb < 0.0 {
        return 0.0;
    }
    (max(la, lb) + 0.05) / (min(la, lb) + 0.05)
}

/// The WCAG contrast ratio of two colours (1..21), 0 when one is no colour
pub fn image_theme_contrast(a: &str, b: &str) -> f64 {
    contrast(a.as_bytes(), b.as_bytes())
}

// ---------------------------------------------------------------------------
// Main colours of the image: weighted k-means over a colour histogram
// ---------------------------------------------------------------------------

const BIN_BITS: u32 = 4;
const BIN_COUNT: usize = 1 << (3 * BIN_BITS);
const CLUSTERS: usize = 8;
const MAX_SAMPLES: f64 = 65536.0;

#[derive(Clone, Copy, Default)]
struct Cluster {
    /// Share of the pixels, 0..1
    weight: f64,
    lch: Lch,
}

impl Lab {
    fn dist2(self, y: Lab) -> f64 {
        let (dl, da, db) = (self.l - y.l, self.a - y.a, self.b - y.b);
        dl * dl + da * da + db * db
    }
}

/// Clusters by decreasing weight, none without opaque pixels
fn find_clusters(pixels: &[u8], width: usize, height: usize, rowstride: usize, channels: usize) -> Vec<Cluster> {
    let mut sum = vec![Lab::default(); BIN_COUNT];
    let mut count = vec![0.0f64; BIN_COUNT];
    let total_px = width as i64 * height as i64;
    let step = 1.max(crate::glib::c_int_of((total_px as f64 / MAX_SAMPLES).sqrt().ceil())) as usize;
    let mut total = 0.0;
    let mut y = 0;
    while y < height {
        let row = y * rowstride;
        let mut x = 0;
        while x < width {
            let p = &pixels[row + x * channels..];
            x += step;
            if channels == 4 && p[3] < 128 {
                continue;
            }
            let (r8, g8, b8) = (p[0], p[1], p[2]);
            let bin = (((r8 >> (8 - BIN_BITS)) as usize) << (2 * BIN_BITS))
                | (((g8 >> (8 - BIN_BITS)) as usize) << BIN_BITS)
                | (b8 >> (8 - BIN_BITS)) as usize;
            let lab = lab_from_rgb8(r8, g8, b8);
            sum[bin].l += lab.l;
            sum[bin].a += lab.a;
            sum[bin].b += lab.b;
            count[bin] += 1.0;
            total += 1.0;
        }
        y += step;
    }
    let mut point = Vec::new();
    let mut weight = Vec::new();
    for i in 0..BIN_COUNT {
        if count[i] > 0.0 {
            point.push(Lab { l: sum[i].l / count[i], a: sum[i].a / count[i], b: sum[i].b / count[i] });
            weight.push(count[i] / total);
        }
    }
    let n_points = point.len();

    // Seeds: the heaviest colour, then the colours far from the seeds and
    // frequent (deterministic k-means++)
    let mut center = [Lab::default(); CLUSTERS];
    let mut k = 0;
    let mut dmin = vec![f64::MAX; n_points];
    while k < CLUSTERS && k < n_points {
        let mut best = None;
        let mut best_score = 0.0;
        for i in 0..n_points {
            let score = if k == 0 { weight[i] } else { weight[i] * dmin[i] };
            if score > best_score {
                best_score = score;
                best = Some(i);
            }
        }
        let Some(best) = best else { break };
        center[k] = point[best];
        k += 1;
        for i in 0..n_points {
            dmin[i] = min(dmin[i], point[i].dist2(point[best]));
        }
    }

    let mut cw = [0.0f64; CLUSTERS];
    let mut iter = 0;
    while iter < 16 && k > 0 {
        let mut acc = [Lab::default(); CLUSTERS];
        cw = [0.0; CLUSTERS];
        for i in 0..n_points {
            let mut best = 0;
            let mut best_d = f64::MAX;
            for (c, &ctr) in center.iter().enumerate().take(k) {
                let d = point[i].dist2(ctr);
                if d < best_d {
                    best_d = d;
                    best = c;
                }
            }
            acc[best].l += point[i].l * weight[i];
            acc[best].a += point[i].a * weight[i];
            acc[best].b += point[i].b * weight[i];
            cw[best] += weight[i];
        }
        for c in 0..k {
            if cw[c] > 0.0 {
                center[c] = Lab { l: acc[c].l / cw[c], a: acc[c].a / cw[c], b: acc[c].b / cw[c] };
            }
        }
        iter += 1;
    }

    let mut out: Vec<Cluster> = Vec::new();
    for c in 0..k {
        if cw[c] <= 0.0 {
            continue;
        }
        let mut cl = Cluster {
            weight: cw[c],
            lch: Lch {
                l: center[c].l,
                c: center[c].a.hypot(center[c].b),
                h: center[c].b.atan2(center[c].a) * 180.0 / PI,
            },
        };
        if cl.lch.h < 0.0 {
            cl.lch.h += 360.0;
        }
        // Insertion after the heavier ones (stable among equal weights)
        let at = out.iter().position(|o| o.weight < cl.weight).unwrap_or(out.len());
        out.insert(at, cl);
    }
    out
}

// ---------------------------------------------------------------------------
// Roles
// ---------------------------------------------------------------------------

struct Ctx<'a> {
    out: &'a mut ImageTheme,
    cl: &'a [Cluster],
    dark: bool,
    /// Lightness of bg_view
    bg_l: f64,
    /// Hue and chroma of the surfaces
    hue: f64,
    tint: f64,
    /// Accent
    acc_h: f64,
    acc_c: f64,
}

impl Ctx<'_> {
    fn set(&mut self, role: usize, l: f64, c: f64, h: f64) {
        self.out.colors[role] = (Lch { l, c, h }).to_hex();
    }

    fn copy(&mut self, to: usize, from: usize) {
        self.out.colors[to] = self.out.colors[from];
    }

    /// Lightness moved away from bg_view until the contrast reaches target
    fn set_readable(&mut self, role: usize, mut l: f64, c: f64, h: f64, target: f64) {
        let bg = self.out.colors[r(b"bg_view")];
        let dir = if self.dark { 0.01 } else { -0.01 };
        self.set(role, l, c, h);
        while contrast(hex_of(&self.out.colors[role]), hex_of(&bg)) < target && l > 0.0 && l < 1.0 {
            l += dir;
            self.set(role, l, c, h);
        }
    }

    /// A surface: bg_view lightness moved by delta (toward the text)
    fn surface(&mut self, role: &[u8], delta: f64) {
        let l = self.bg_l + if self.dark { delta } else { -delta };
        self.set(r(role), l, self.tint, self.hue);
    }

    /// Hue of a meaning (errors are red...), pulled toward a near hue of
    /// the image
    fn snap_hue(&self, h: f64) -> f64 {
        let mut best = 26.0;
        let mut pull = 0.0;
        for c in self.cl {
            let d = hue_diff(c.lch.h, h);
            if c.lch.c >= 0.05 && d.abs() < best {
                best = d.abs();
                pull = d;
            }
        }
        (h + 0.6 * pull + 360.0) % 360.0
    }

    /// Colour of a meaning: lightness for a dark and a light theme
    fn meaning(&mut self, role: &[u8], h: f64, l_dark: f64, l_light: f64, c: f64) {
        let h = self.snap_hue(h);
        self.set(r(role), if self.dark { l_dark } else { l_light }, c, h);
    }

    fn meaning_bg(&mut self, role: &[u8], h: f64, delta: f64, c: f64) {
        let h = self.snap_hue(h);
        self.set(r(role), self.bg_l + if self.dark { delta } else { -delta }, c, h);
    }

    /// Text on a fill: white or near black, the one that reads better
    fn text_on(&mut self, role: &[u8], fill: &[u8]) {
        let light = (Lch { l: 0.99, c: 0.0, h: 0.0 }).to_hex();
        let dark = (Lch { l: 0.16, c: 0.0, h: 0.0 }).to_hex();
        let f = self.out.colors[r(fill)];
        let f = hex_of(&f);
        self.out.colors[r(role)] = if contrast(hex_of(&light), f) >= contrast(hex_of(&dark), f) { light } else { dark };
    }

    fn surfaces_and_text(&mut self) {
        let surfaces: [(&[u8], f64); 16] = [
            (b"bg_view", 0.0),
            (b"bg_bar", 0.025),
            (b"bg_window", 0.03),
            (b"bg_terminal", 0.045),
            (b"bg_block", 0.035),
            (b"bg_code_inline", 0.07),
            (b"bg_hover", 0.08),
            (b"bg_selected_inactive", 0.12),
            (b"border", 0.06),
            (b"border_strong", 0.14),
            (b"rule", 0.10),
            (b"hover_overlay", 0.25),
            (b"scrollbar", 0.40),
            (b"editor_current_line", 0.025),
            (b"editor_bracket", 0.18),
            (b"editor_occurrence", 0.10),
        ];
        for (role, delta) in surfaces {
            self.surface(role, delta);
        }
        // Menus and entries stand out from a dark view; light ones are white-ish
        if self.dark {
            self.surface(b"bg_raised", 0.075);
            self.surface(b"bg_input", 0.11);
        } else {
            let l = min(1.0, self.bg_l + 0.02);
            self.set(r(b"bg_raised"), l, self.tint, self.hue);
            self.set(r(b"bg_input"), l, self.tint, self.hue);
        }
        self.set(r(b"shadow"), 0.0, 0.0, 0.0);

        let c = min(self.tint, 0.015);
        let d = self.dark;
        let hue = self.hue;
        self.set_readable(r(b"fg"), if d { 0.86 } else { 0.33 }, c, hue, 7.0);
        self.set_readable(r(b"fg_text"), if d { 0.88 } else { 0.25 }, c, hue, 7.0);
        self.set_readable(r(b"fg_strong"), if d { 0.93 } else { 0.18 }, c, hue, 7.0);
        self.set_readable(r(b"fg_bright"), if d { 0.99 } else { 0.10 }, 0.0, hue, 7.0);
        self.set_readable(r(b"fg_muted"), if d { 0.72 } else { 0.45 }, c, hue, 4.5);
        self.set_readable(r(b"fg_subtle"), if d { 0.65 } else { 0.52 }, c, hue, 3.5);
        self.set_readable(r(b"fg_faint"), 0.58, c, hue, 2.5);
        self.set_readable(r(b"syn_comment"), if d { 0.62 } else { 0.52 }, max(self.tint, 0.04), hue, 3.0);
        self.copy(r(b"editor_cursor"), r(b"fg"));
        self.copy(r(b"term_fg"), r(b"fg"));
        self.copy(r(b"term_cursor"), r(b"fg_bright"));
    }

    fn accent(&mut self) {
        let mut best = 0.0;
        let mut found = None;
        for (i, c) in self.cl.iter().enumerate() {
            let score = c.lch.c * (0.25 + c.weight.sqrt());
            if c.lch.c >= 0.04 && score > best {
                best = score;
                found = Some(i);
            }
        }
        match found {
            Some(i) => {
                self.acc_h = self.cl[i].lch.h;
                self.acc_c = clamp(self.cl[i].lch.c, 0.10, 0.20);
            }
            None => {
                // A grey image: the tint of the surfaces, or blue
                self.acc_h = if self.tint >= 0.01 { self.hue } else { 255.0 };
                self.acc_c = 0.13;
            }
        }
        let d = self.dark;
        let (h, c) = (self.acc_h, self.acc_c);
        self.set(r(b"accent"), if d { 0.58 } else { 0.55 }, c, h);
        self.set(r(b"accent_hover"), if d { 0.54 } else { 0.50 }, c, h);
        self.set(r(b"focus_ring"), if d { 0.62 } else { 0.55 }, c, h);
        self.set(r(b"gutter_modified"), if d { 0.58 } else { 0.55 }, c, h);
        self.set_readable(r(b"accent_fg"), if d { 0.78 } else { 0.48 }, c * 0.8, h, 4.5);
        self.set_readable(r(b"link"), if d { 0.72 } else { 0.50 }, c, h, 4.5);
        self.text_on(b"accent_text", b"accent");
        self.set(r(b"bg_selected"), self.bg_l + if d { 0.12 } else { -0.10 }, c * if d { 0.45 } else { 0.35 }, h);
        self.set(r(b"editor_selection"), self.bg_l + if d { 0.15 } else { -0.13 }, c * if d { 0.4 } else { 0.3 }, h);
    }

    /// Syntax: the distinct hues of the image (accent first), then hues
    /// turned from the last one for the roles left
    fn syntax(&mut self) {
        const ROLES9: [&[u8]; 9] = [
            b"syn_keyword",
            b"syn_string",
            b"syn_function",
            b"syn_type",
            b"syn_control",
            b"syn_variable",
            b"syn_number",
            b"syn_escape",
            b"syn_constant",
        ];
        const L_DARK: [f64; 9] = [0.70, 0.76, 0.86, 0.78, 0.72, 0.84, 0.82, 0.80, 0.74];
        let mut hues = [0.0f64; 9];
        let mut n = 0;
        hues[n] = self.acc_h;
        n += 1;
        for c in self.cl {
            if n >= ROLES9.len() {
                break;
            }
            if c.lch.c < 0.04 {
                continue;
            }
            if hues[..n].iter().all(|&h| hue_diff(c.lch.h, h).abs() >= 30.0) {
                hues[n] = c.lch.h;
                n += 1;
            }
        }
        for i in n..ROLES9.len() {
            hues[i] = (hues[i - 1] + 137.5) % 360.0;
        }
        for i in 0..ROLES9.len() {
            let l = if self.dark { L_DARK[i] } else { 0.95 - L_DARK[i] * 0.6 };
            self.set_readable(r(ROLES9[i]), l, if self.dark { 0.12 } else { 0.14 }, hues[i], 4.5);
        }
    }

    fn meanings(&mut self) {
        self.meaning(b"error", H_RED, 0.66, 0.55, 0.19);
        self.copy(r(b"syn_error"), r(b"error"));
        self.copy(r(b"editor_ruler"), r(b"error"));
        self.meaning(b"warning", H_AMBER, 0.75, 0.60, 0.15);
        self.meaning(b"success", H_GREEN, 0.78, 0.55, 0.14);
        self.meaning(b"highlight", H_YELLOW, 0.82, 0.86, 0.16);
        self.text_on(b"highlight_fg", b"highlight");

        self.meaning(b"badge_red", H_RED, 0.55, 0.55, 0.16);
        self.meaning(b"badge_green", H_GREEN, 0.52, 0.52, 0.12);
        self.meaning(b"badge_blue", H_BLUE, 0.50, 0.50, 0.12);
        self.meaning(b"badge_orange", H_AMBER, 0.62, 0.62, 0.13);
        self.text_on(b"badge_fg", b"badge_blue");

        self.meaning(b"git_modified", H_AMBER, 0.82, 0.55, 0.10);
        self.meaning(b"git_added", H_GREEN, 0.76, 0.55, 0.13);
        self.meaning(b"git_deleted", H_RED, 0.62, 0.52, 0.16);
        self.meaning(b"git_conflict", H_RED, 0.58, 0.50, 0.22);
        self.meaning(b"git_renamed", H_CYAN, 0.78, 0.55, 0.12);

        self.meaning(b"icon_blue", H_BLUE - 20.0, 0.65, 0.58, 0.09);
        self.meaning(b"icon_green", H_GREEN - 15.0, 0.75, 0.62, 0.16);
        self.meaning(b"icon_orange", H_ORANGE, 0.67, 0.62, 0.16);
        self.meaning(b"icon_pink", H_PINK, 0.66, 0.60, 0.20);
        self.meaning(b"icon_purple", H_PURPLE, 0.62, 0.55, 0.13);
        self.meaning(b"icon_red", H_RED, 0.57, 0.55, 0.17);
        self.meaning(b"icon_yellow", H_YELLOW + 5.0, 0.80, 0.68, 0.16);
        let (d, hue) = (self.dark, self.hue);
        self.set(r(b"icon_white"), if d { 0.87 } else { 0.45 }, 0.005, hue);
        self.set(r(b"icon_grey"), if d { 0.43 } else { 0.50 }, 0.02, hue);
        self.set(r(b"icon_grey_light"), if d { 0.55 } else { 0.58 }, 0.025, hue);
        self.set(r(b"icon_ignore"), if d { 0.42 } else { 0.65 }, 0.03, hue);

        self.meaning(b"gutter_added", H_GREEN, 0.62, 0.60, 0.15);
        self.meaning(b"gutter_deleted", H_RED, 0.63, 0.60, 0.19);
        self.meaning(b"diff_added_fg", H_GREEN, 0.82, 0.40, 0.08);
        self.meaning(b"diff_removed_fg", H_RED, 0.80, 0.42, 0.08);
        self.meaning(b"diff_hunk_fg", H_CYAN - 15.0, 0.76, 0.48, 0.10);
        self.meaning_bg(b"diff_added_bg", H_GREEN, 0.05, 0.04);
        self.meaning_bg(b"diff_removed_bg", H_RED, 0.05, 0.04);
        self.meaning_bg(b"diff_hunk_bg", H_BLUE - 25.0, 0.04, 0.03);
        self.meaning_bg(b"editor_match", H_ORANGE, 0.15, 0.07);
        self.meaning(b"editor_match_current", H_ORANGE, 0.50, 0.78, 0.12);
    }

    /// The 16 terminal colours: normal then bright, each with its hue
    fn terminal(&mut self) {
        const HUES: [f64; 8] = [0.0, H_RED, H_GREEN, H_YELLOW, H_BLUE, H_MAGENTA, H_CYAN + 10.0, 0.0];
        const L_DARK: [f64; 8] = [0.0, 0.60, 0.70, 0.87, 0.55, 0.58, 0.68, 0.91];
        const L_LIGHT: [f64; 8] = [0.0, 0.52, 0.55, 0.60, 0.48, 0.50, 0.55, 0.75];
        const CHROMA: [f64; 8] = [0.0, 0.19, 0.16, 0.17, 0.16, 0.19, 0.12, 0.0];
        let black = r(b"ansi_black");
        for bright in 0..2 {
            for i in 0..8 {
                let mut l = if self.dark { L_DARK[i] } else { L_LIGHT[i] };
                if bright == 1 {
                    l = if i == 0 {
                        0.50
                    } else if i == 7 {
                        0.98
                    } else {
                        min(1.0, l + 0.08)
                    };
                }
                let h = if CHROMA[i] > 0.0 { self.snap_hue(HUES[i]) } else { self.hue };
                self.set(black + bright * 8 + i, l, CHROMA[i], h);
            }
        }
    }
}

// OKLCH hues of colours with a meaning
const H_RED: f64 = 27.0;
const H_ORANGE: f64 = 55.0;
const H_AMBER: f64 = 80.0;
const H_YELLOW: f64 = 100.0;
const H_GREEN: f64 = 145.0;
const H_CYAN: f64 = 200.0;
const H_BLUE: f64 = 255.0;
const H_PURPLE: f64 = 305.0;
const H_MAGENTA: f64 = 330.0;
const H_PINK: f64 = 355.0;

/// The colours of a theme made from an image: height rows of rowstride
/// bytes, width pixels of 3 (RGB) or 4 (RGBA) bytes each; None for no
/// image or no opaque pixel
pub fn image_theme_derive(pixels: &[u8], width: i32, height: i32, rowstride: i32, channels: i32) -> Option<ImageTheme> {
    if width <= 0 || height <= 0 || (channels != 3 && channels != 4) || rowstride < width.wrapping_mul(channels) {
        return None;
    }
    let (width, height, rowstride, channels) = (width as usize, height as usize, rowstride as usize, channels as usize);
    // The last row may stop after its pixels
    if pixels.len() < (height - 1) * rowstride + width * channels {
        return None;
    }
    let cl = find_clusters(pixels, width, height, rowstride, channels);
    if cl.is_empty() {
        return None;
    }
    let mut theme = ImageTheme { colors: [[0; 8]; COUNT], dark: false };
    let out = &mut theme;
    let mean_l: f64 = cl.iter().fold(0.0, |m, c| m + c.lch.l * c.weight);
    let dark = mean_l < 0.62;
    // A tint shows more on light surfaces
    let tint = min(cl[0].lch.c * 0.35, if dark { 0.035 } else { 0.018 });
    // The view takes the lightness of the main colour when it suits a background
    let bg_l = if dark {
        if cl[0].lch.l < 0.45 {
            clamp(cl[0].lch.l, 0.16, 0.27)
        } else {
            0.20
        }
    } else if cl[0].lch.l > 0.75 {
        clamp(cl[0].lch.l, 0.94, 0.985)
    } else {
        0.97
    };
    out.dark = dark;
    let hue = cl[0].lch.h;
    let mut x = Ctx { out, cl: &cl, dark, bg_l, hue, tint, acc_h: 0.0, acc_c: 0.0 };
    x.surfaces_and_text();
    x.accent();
    x.syntax();
    x.meanings();
    x.terminal();
    Some(theme)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex() {
        let (white, black) = (format!("#{}", "f".repeat(6)), format!("#{}", "0".repeat(6)));
        assert_eq!(&(Lch { l: 1.0, c: 0.0, h: 0.0 }).to_hex()[..7], white.as_bytes());
        assert_eq!(&(Lch { l: 0.0, c: 0.0, h: 0.0 }).to_hex()[..7], black.as_bytes());
        assert!((contrast(b"#fff", b"#000") - 21.0).abs() < 1e-9);
    }
}
