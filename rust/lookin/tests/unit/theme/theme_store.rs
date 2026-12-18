//! theme_store: theme files, inheritance, save and the remembered choice.

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::glib::ptr_array_items;
use lookin::theme::fonts::{fonts_family, fonts_reset, fonts_set, fonts_size};
use lookin::theme::palette::{palette_color, palette_default, palette_name, palette_reset, palette_rgb, palette_set, ROLES};
use lookin::theme::theme_store::*;
use std::ffi::{c_char, c_int, CString};
use std::path::Path;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "theme_store",
    display: false,
    cases: &[
        ("parse", parse),
        ("parse_errors", parse_errors),
        ("list", list),
        ("apply_inheritance", apply_inheritance),
        ("apply_errors", apply_errors),
        ("icon_set", icon_set),
        ("save_round_trip", save_round_trip),
        ("choice", choice),
        ("builtin_contrast", builtin_contrast),
        ("bundled_themes", bundled_themes),
    ],
    ..Suite::BASE
};

// FontRole (src/theme/fonts.h)
const FONT_UI: c_int = 0;
const FONT_CODE: c_int = 1;
const FONT_COUNT: usize = 2;
/// THEME_DEFAULT_NAME (src/theme/theme_store.h)
const THEME_DEFAULT_NAME: &str = "Dark Modern";

/// Theme (src/theme/theme_store.h; the Rust struct keeps its fields
/// private)
#[repr(C)]
struct ThemeFields {
    name: *mut c_char,
    inherits: *mut c_char,
    dark: c_int,
    has_dark: c_int,
    icon_set: *mut c_char,
    path: *mut c_char,
    colors: *mut glib::ffi::GHashTable,
    font_family: [*mut c_char; FONT_COUNT],
    font_size: [c_int; FONT_COUNT],
}

/// FontChoice (src/theme/theme_store.h)
#[repr(C)]
struct Fonts {
    family: [*mut c_char; FONT_COUNT],
    size: [c_int; FONT_COUNT],
}

type GErr = *mut glib::ffi::GError;

/// PALETTE_ROLES (ROLES, generated from the header)
fn pal(name: &str) -> c_int {
    ROLES.iter().position(|r| r.0.to_str() == Ok(name)).expect("a role of palette.h") as c_int
}

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a C string alive while compared
    unsafe { borrowed(p) }
}

fn fields(t: *mut Theme) -> &'static ThemeFields {
    assert!(!t.is_null());
    // SAFETY: a live Theme, of the layout of the header
    unsafe { &*t.cast::<ThemeFields>() }
}

fn color_of(t: &ThemeFields, role: &str) -> Option<&'static str> {
    let r = cstr(role);
    // SAFETY: the colour table of a live theme
    s(unsafe { glib::ffi::g_hash_table_lookup(t.colors, r.as_ptr().cast()) }.cast())
}

fn parse_theme(text: &str, path: Option<&str>, error: &mut GErr) -> *mut Theme {
    let (t, p) = (cstr(text), path.map(cstr));
    // SAFETY: C strings or NULL, an error location
    unsafe { theme_parse(t.as_ptr(), p.as_ref().map_or(null(), |p| p.as_ptr()), (error as *mut GErr).cast()) }
}

fn free_theme(t: *mut Theme) {
    // SAFETY: a theme of theme_parse()
    unsafe { theme_free(t.cast()) };
}

fn no_error(error: GErr) {
    // SAFETY: NULL or an error
    assert!(error.is_null(), "{:?}", unsafe { borrowed((*error).message) });
}

fn clear_error(error: &mut GErr) {
    // SAFETY: NULL or an error
    unsafe { glib::ffi::g_clear_error(error) };
}

fn message(error: GErr) -> &'static str {
    assert!(!error.is_null());
    // SAFETY: an error
    s(unsafe { (*error).message }).unwrap()
}

fn make_dir() -> String {
    crate::support::tmp_dir("lookin-themes-XXXXXX").to_str().unwrap().to_owned()
}

fn write_file(dir: &str, name: &str, text: &str) {
    std::fs::write(Path::new(dir).join(name), text).unwrap();
}

fn remove_dir(dir: &str) {
    let _ = std::fs::remove_dir_all(dir);
}

fn parse() {
    let mut error = null_mut();
    let t = parse_theme(
        concat!(
            "# a comment\n",
            "[Theme]\nname = Sand \ndark=false\ninherits=Dark Modern\n",
            "[Colors]\nbg_window=#ABC\naccent = #123456\n",
            "[Fonts]\nui=Ubuntu, sans-serif\nui_size=14\ncode_size=15\n"
        ),
        Some("/x/sand.ini"),
        &mut error,
    );
    no_error(error);
    let f = fields(t);
    assert_eq!(s(f.name), Some("Sand"));
    assert!(f.dark == 0);
    assert!(f.has_dark != 0);
    assert_eq!(s(f.inherits), Some("Dark Modern"));
    assert_eq!(s(f.path), Some("/x/sand.ini"));
    assert_eq!(color_of(f, "bg_window"), Some("#aabbcc"));
    assert_eq!(color_of(f, "accent"), Some("#123456"));
    assert_eq!(s(f.font_family[FONT_UI as usize]), Some("Ubuntu, sans-serif"));
    assert!(f.font_family[FONT_CODE as usize].is_null());
    assert_eq!(f.font_size[FONT_UI as usize], 14);
    assert_eq!(f.font_size[FONT_CODE as usize], 15);
    free_theme(t);
}

/// A list of themes (g_ptr_array_new_with_free_func(theme_free))
struct Themes(*mut glib::ffi::GPtrArray);

impl Drop for Themes {
    fn drop(&mut self) {
        // SAFETY: an array owning its themes
        unsafe { glib::ffi::g_ptr_array_free(self.0, 1) };
    }
}

impl Themes {
    fn items(&self) -> &[*mut Theme] {
        // SAFETY: a GPtrArray of Theme
        unsafe { ptr_array_items(self.0.cast()) }
    }
    fn apply(&self, name: &str, dark: Option<&mut c_int>, error: Option<&mut GErr>) -> bool {
        let n = cstr(name);
        // SAFETY: a live list, a C string, NULL or out locations
        unsafe {
            theme_store_apply(self.0.cast(), n.as_ptr(), dark.map_or(null_mut(), |d| d as *mut c_int),
                              error.map_or(null_mut(), |e| (e as *mut GErr).cast())) != 0
        }
    }
    fn find(&self, name: &str) -> *mut Theme {
        let n = cstr(name);
        // SAFETY: a live list, a C string
        unsafe { theme_store_find(self.0.cast(), n.as_ptr()) }
    }
}

fn list_themes(dir: Option<&str>, errors: *mut glib::ffi::GPtrArray) -> Themes {
    let d = dir.map(cstr);
    // SAFETY: NULL or a C string, NULL or an array of strings to fill
    Themes(unsafe { theme_store_list(d.as_ref().map_or(null(), |d| d.as_ptr()), errors.cast()) }.cast())
}

fn icon_set_valid(name: &str) -> bool {
    let n = cstr(name);
    // SAFETY: a C string
    unsafe { theme_store_icon_set_valid(n.as_ptr()) != 0 }
}

fn icon_set() {
    assert!(icon_set_valid("desktop"));
    assert!(icon_set_valid("my_set-2"));
    assert!(!icon_set_valid(""));
    assert!(!icon_set_valid("../x"));
    assert!(!icon_set_valid("a b"));

    let mut error = null_mut();
    // SAFETY: a new array owning its themes
    let themes = Themes(unsafe { glib::ffi::g_ptr_array_new_with_free_func(Some(theme_free)) });
    let add = |t: *mut Theme| {
        // SAFETY: the array takes the theme
        unsafe { glib::ffi::g_ptr_array_add(themes.0, t.cast()) }
    };
    add(parse_theme("[Theme]\nname=Retro\nicons=desktop\n", None, &mut error));
    no_error(error);
    add(parse_theme("[Theme]\nname=Kid\ninherits=Retro\n", None, &mut error));
    add(parse_theme("[Theme]\nname=Plain\ninherits=Retro\nicons=default\n", None, &mut error));
    add(parse_theme("[Theme]\nname=Other\ninherits=Retro\nicons=flat\n", None, &mut error));
    no_error(error);
    assert!(themes.apply("Retro", None, None));
    assert_eq!(s(theme_store_icon_set()), Some("desktop"));
    assert!(themes.apply("Kid", None, None));
    assert_eq!(s(theme_store_icon_set()), Some("desktop")); // inherited
    assert!(themes.apply("Other", None, None));
    assert_eq!(s(theme_store_icon_set()), Some("flat"));
    assert!(themes.apply("Plain", None, None));
    assert_eq!(s(theme_store_icon_set()), None); // "default"
    assert!(themes.apply("Retro", None, None));
    // SAFETY: a C string; the INI text is g_malloc'd
    let ini = unsafe { owned(theme_store_current_to_ini(c"Copy".as_ptr(), 0)) }.unwrap();
    assert!(ini.contains("icons=desktop"));
    drop(themes);

    expect_error("[Theme]\nname=A\nicons=../etc\n", "[Theme] icons:");
}

fn expect_error(text: &str, fragment: &str) {
    let mut error = null_mut();
    let t = parse_theme(text, None, &mut error);
    assert!(t.is_null());
    assert!(message(error).contains(fragment), "message \"{}\" lacks \"{fragment}\"", message(error));
    clear_error(&mut error);
}

fn parse_errors() {
    expect_error("not ini at all", "not a theme file");
    expect_error("[Colors]\nfg=#fff\n", "[Theme] group is missing");
    expect_error("[Theme]\ndark=true\n", "name is missing");
    expect_error("[Theme]\nname=A\ndark=maybe\n", "dark");
    expect_error("[Theme]\nname=A\ncolour=red\n", "[Theme] colour: unknown key");
    expect_error("[Theme]\nname=A\n[Extra]\nx=1\n", "[Extra]: unknown group");
    expect_error("[Theme]\nname=A\n[Colors]\nacent=#fff\n", "[Colors] acent: unknown colour role");
    expect_error("[Theme]\nname=A\n[Colors]\naccent=blue\n", "[Colors] accent: \"blue\" is not a colour");
    expect_error("[Theme]\nname=A\n[Fonts]\nui=Evil'}\n", "[Fonts] ui:");
    expect_error("[Theme]\nname=A\n[Fonts]\ncode_size=big\n", "[Fonts] code_size:");
    expect_error("[Theme]\nname=A\n[Fonts]\ncode_size=200\n", "[Fonts] code_size:");
    expect_error("[Theme]\nname=A\n[Fonts]\nheading=X\n", "[Fonts] heading: unknown key");
    expect_error("[Theme]\nname=A\ninherits=A\n", "itself");
}

fn name_of(t: *mut Theme) -> Option<&'static str> {
    s(fields(t).name)
}

fn list() {
    let dir = make_dir();
    write_file(&dir, "b.ini", "[Theme]\nname=Beta\n");
    write_file(&dir, "a.ini", "[Theme]\nname=Alpha\n");
    write_file(&dir, "broken.ini", "[Theme]\nname=Broken\n[Colors]\nfg=nope\n");
    write_file(&dir, "notes.txt", "[Theme]\nname=Ignored\n");
    // A user theme named like a built-in one replaces it
    write_file(&dir, "dark.ini", "[Theme]\nname=Dark Modern\n[Colors]\naccent=#ff0000\n");
    // SAFETY: a new array of strings
    let errors = unsafe { glib::ffi::g_ptr_array_new_with_free_func(Some(glib::ffi::g_free)) };
    let themes = list_themes(Some(&dir), errors);
    // The 3 built-in themes, the bundled ones, then the user's in file name order
    let items = themes.items();
    assert!(items.len() >= 5);
    let first = items[0];
    assert_eq!(name_of(first), Some("Dark Modern"));
    assert!(!fields(first).path.is_null()); // the user's version
    assert_eq!(name_of(items[1]), Some("Light Modern"));
    assert_eq!(name_of(items[2]), Some("High Contrast Dark"));
    assert_eq!(name_of(items[items.len() - 2]), Some("Alpha"));
    assert_eq!(name_of(items[items.len() - 1]), Some("Beta"));
    assert!(themes.find("Ignored").is_null());
    // SAFETY: the array of error strings
    unsafe {
        let errs = ptr_array_items::<c_char>(errors.cast());
        assert_eq!(errs.len(), 1);
        assert!(s(errs[0]).unwrap().contains("broken.ini"));
        glib::ffi::g_ptr_array_free(errors, 1);
    }
    drop(themes);

    // No folder: the built-in themes only
    let themes = list_themes(Some("/nonexistent/lookin-themes"), null_mut());
    assert!(!themes.find(THEME_DEFAULT_NAME).is_null());
    drop(themes);
    remove_dir(&dir);
}

fn color(name: &str) -> Option<&'static str> {
    s(palette_color(pal(name)))
}

fn default_color(name: &str) -> Option<&'static str> {
    s(palette_default(pal(name)))
}

fn apply_inheritance() {
    let dir = make_dir();
    write_file(&dir, "base.ini", "[Theme]\nname=Base\ndark=false\n[Colors]\nfg=#111111\naccent=#222222\n[Fonts]\ncode=Hack\ncode_size=15\n");
    write_file(&dir, "child.ini", "[Theme]\nname=Child\ninherits=Base\n[Colors]\naccent=#333333\n");
    let themes = list_themes(Some(&dir), null_mut());
    let mut dark = 1;
    let mut error = null_mut();
    assert!(themes.apply("Child", Some(&mut dark), Some(&mut error)));
    no_error(error);
    assert!(dark == 0); // inherited
    assert_eq!(color("fg"), Some("#111111"));
    assert_eq!(color("accent"), Some("#333333"));
    assert_eq!(color("bg_window"), default_color("bg_window"));
    assert_eq!(s(fonts_family(FONT_CODE)), Some("Hack"));
    assert_eq!(fonts_size(FONT_CODE), 15);
    assert_eq!(fonts_size(FONT_UI), 13);

    // Back to the default: everything reset
    assert!(themes.apply(THEME_DEFAULT_NAME, Some(&mut dark), None));
    assert!(dark != 0);
    assert_eq!(color("fg"), default_color("fg"));
    assert_eq!(fonts_size(FONT_CODE), 13);
    drop(themes);
    remove_dir(&dir);
}

fn apply_errors() {
    let dir = make_dir();
    write_file(&dir, "a.ini", "[Theme]\nname=A\ninherits=B\n[Colors]\nfg=#010101\n");
    write_file(&dir, "b.ini", "[Theme]\nname=B\ninherits=A\n");
    write_file(&dir, "c.ini", "[Theme]\nname=C\ninherits=Missing\n");
    let themes = list_themes(Some(&dir), null_mut());
    palette_reset();
    let mut error = null_mut();
    assert!(!themes.apply("A", None, Some(&mut error)));
    assert!(message(error).contains("loop"));
    clear_error(&mut error);
    assert!(!themes.apply("C", None, Some(&mut error)));
    assert!(message(error).contains("Missing"));
    clear_error(&mut error);
    assert!(!themes.apply("Nope", None, Some(&mut error)));
    clear_error(&mut error);
    // Nothing changed
    assert_eq!(color("fg"), default_color("fg"));
    drop(themes);
    remove_dir(&dir);
}

fn save_current(dir: &str, name: &str, dark: bool, error: &mut GErr) -> Option<String> {
    let (d, n) = (cstr(dir), cstr(name));
    // SAFETY: C strings, an error location; the path is g_malloc'd
    unsafe { owned(theme_store_save_current(d.as_ptr(), n.as_ptr(), dark.into(), (error as *mut GErr).cast())) }
}

fn save_round_trip() {
    let dir = make_dir();
    palette_reset();
    fonts_reset();
    // SAFETY: C strings
    unsafe {
        palette_set(pal("accent"), c"#abcdef".as_ptr());
        fonts_set(FONT_UI, c"Ubuntu, sans-serif".as_ptr(), 15);
    }
    let mut error = null_mut();
    let path = save_current(&dir, "My  Theme!", false, &mut error);
    no_error(error);
    assert!(path.unwrap().ends_with(&format!("{}my-theme.ini", std::path::MAIN_SEPARATOR)));
    palette_reset();
    fonts_reset();

    let themes = list_themes(Some(&dir), null_mut());
    let mut dark = 1;
    assert!(themes.apply("My  Theme!", Some(&mut dark), None));
    assert!(dark == 0);
    assert_eq!(color("accent"), Some("#abcdef"));
    assert_eq!(s(fonts_family(FONT_UI)), Some("Ubuntu, sans-serif"));
    assert_eq!(fonts_size(FONT_UI), 15);
    assert_eq!(save_current(&dir, "  ", true, &mut error), None);
    clear_error(&mut error);
    palette_reset();
    fonts_reset();
    drop(themes);
    remove_dir(&dir);
}

fn load_choice(path: &CString) -> Option<String> {
    // SAFETY: a C string; the name is g_malloc'd
    unsafe { owned(theme_store_load_choice(path.as_ptr())) }
}

fn save_choice(path: &CString, name: &str) -> bool {
    let n = cstr(name);
    // SAFETY: C strings
    unsafe { theme_store_save_choice(path.as_ptr(), n.as_ptr(), null_mut()) != 0 }
}

fn load_fonts(path: &CString, fonts: &mut Fonts) {
    // SAFETY: a C string, a FontChoice
    unsafe { theme_store_load_fonts(path.as_ptr(), (fonts as *mut Fonts).cast()) };
}

fn clear_fonts(fonts: &mut Fonts) {
    // SAFETY: a FontChoice
    unsafe { font_choice_clear((fonts as *mut Fonts).cast()) };
}

fn choice() {
    let dir = make_dir();
    let path = cstr(Path::new(&dir).join("theme.ini").to_str().unwrap());
    assert_eq!(load_choice(&path).as_deref(), Some(THEME_DEFAULT_NAME));
    assert!(save_choice(&path, "Light Modern"));
    assert_eq!(load_choice(&path).as_deref(), Some("Light Modern"));

    // Fonts saved next to the choice, keeping it, and applied over a theme
    let mut fonts = Fonts { family: [null_mut(); FONT_COUNT], size: [0; FONT_COUNT] };
    // SAFETY: a g_malloc'd copy, freed by font_choice_clear()
    fonts.family[FONT_CODE as usize] = unsafe { glib::ffi::g_strdup(c"Hack, monospace".as_ptr()) };
    fonts.size[FONT_UI as usize] = 15;
    // SAFETY: a C string and a FontChoice
    assert!(unsafe { theme_store_save_fonts(path.as_ptr(), (&fonts as *const Fonts).cast(), null_mut()) } != 0);
    clear_fonts(&mut fonts);
    assert_eq!(load_choice(&path).as_deref(), Some("Light Modern"));
    load_fonts(&path, &mut fonts);
    assert_eq!(s(fonts.family[FONT_CODE as usize]), Some("Hack, monospace"));
    assert!(fonts.family[FONT_UI as usize].is_null());
    assert_eq!(fonts.size[FONT_UI as usize], 15);
    assert_eq!(fonts.size[FONT_CODE as usize], 0);
    // Saving the choice keeps the fonts
    assert!(save_choice(&path, "Dark Modern"));
    clear_fonts(&mut fonts);
    load_fonts(&path, &mut fonts);
    assert_eq!(fonts.size[FONT_UI as usize], 15);
    fonts_reset();
    // SAFETY: a FontChoice
    unsafe { theme_store_apply_fonts((&fonts as *const Fonts).cast()) };
    assert_eq!(s(fonts_family(FONT_CODE)), Some("Hack, monospace"));
    assert_eq!(fonts_size(FONT_UI), 15);
    assert_eq!(fonts_size(FONT_CODE), 13);
    fonts_reset();
    clear_fonts(&mut fonts);

    // Invalid values are ignored
    std::fs::write(path.to_str().unwrap(), "[Fonts]\nui=Bad'}\nui_size=500\ncode_size=x\n").unwrap();
    load_fonts(&path, &mut fonts);
    assert!(fonts.family[FONT_UI as usize].is_null());
    assert_eq!(fonts.size[FONT_UI as usize], 0);
    assert_eq!(fonts.size[FONT_CODE as usize], 0);
    remove_dir(&dir);
}

/// WCAG relative luminance and contrast ratio of two palette roles
fn channel(c: f64) -> f64 {
    if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn luminance(role: c_int) -> f64 {
    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
    // SAFETY: three out values
    unsafe { palette_rgb(role, &mut r, &mut g, &mut b) };
    0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
}

fn contrast(a: c_int, b: c_int) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Apply a theme and check that its main text is readable
fn assert_readable(themes: &Themes, name: &str) {
    const PAIRS: [(&str, &str, f64); 25] = [
        ("fg_text", "bg_view", 4.5), ("fg", "bg_window", 4.5),
        ("fg", "bg_bar", 4.5), ("fg", "bg_raised", 4.5),
        ("fg", "bg_input", 4.5), ("fg_muted", "bg_bar", 4.5),
        ("fg_subtle", "bg_view", 4.5), ("fg_bright", "bg_selected", 4.5),
        ("accent_fg", "bg_view", 4.5), ("accent_text", "accent", 4.5),
        ("link", "bg_view", 4.5), ("error", "bg_view", 4.5),
        ("warning", "bg_view", 4.5), ("syn_comment", "bg_view", 4.5),
        ("syn_keyword", "bg_view", 4.5), ("syn_string", "bg_view", 4.5),
        ("syn_function", "bg_view", 4.5), ("term_fg", "bg_terminal", 4.5),
        ("diff_added_fg", "diff_added_bg", 4.5), ("diff_removed_fg", "diff_removed_bg", 4.5),
        ("highlight_fg", "highlight", 4.5),
        // Bold badges: large-text level
        ("badge_fg", "badge_red", 3.0), ("badge_fg", "badge_green", 3.0),
        ("badge_fg", "badge_blue", 3.0), ("badge_fg", "badge_orange", 3.0),
    ];
    let mut error = null_mut();
    assert!(themes.apply(name, None, Some(&mut error)));
    no_error(error);
    for (text, background, min) in PAIRS {
        let c = contrast(pal(text), pal(background));
        assert!(
            c >= min,
            "{name}: {:?} on {:?} is {c:.2}:1 (needs {min:.1})",
            s(palette_name(pal(text))),
            s(palette_name(pal(background)))
        );
    }
}

/// Every built-in and bundled theme applies, and keeps its main text readable
fn builtin_contrast() {
    let themes = list_themes(None, null_mut());
    assert!(themes.items().len() >= 3);
    for &t in themes.items() {
        assert_readable(&themes, name_of(t).unwrap());
    }
    drop(themes);
    palette_reset();
    fonts_reset();
}

/// The themes of themes/ are built in: they parse, are complete (every
/// colour and font), and keep their text readable.
fn bundled_themes() {
    const NAMES: [&str; 7] =
        ["1970s Phosphor", "1980s Text Mode", "1990s Desktop", "2000s Glossy", "2010s Flat Dark", "2020s Pastel", "Dark LightRed"];
    let themes = list_themes(None, null_mut());
    for name in NAMES {
        let t = themes.find(name);
        assert!(!t.is_null(), "{name}");
        let f = fields(t);
        assert!(f.path.is_null());
        assert!(f.inherits.is_null());
        assert!(f.has_dark != 0);
        // SAFETY: the colour table of a live theme
        assert_eq!(unsafe { glib::ffi::g_hash_table_size(f.colors) } as usize, ROLES.len());
        for r in 0..FONT_COUNT {
            assert!(!f.font_family[r].is_null());
            assert!(f.font_size[r] > 0);
        }
        assert_readable(&themes, name_of(t).unwrap());
    }
    drop(themes);
    palette_reset();
    fonts_reset();
}
