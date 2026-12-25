//! theme_store: theme files, inheritance, save and the remembered choice.

use crate::support::Suite;
use lookin::theme::fonts::FontRole;
use lookin::theme::fonts::{fonts_family, fonts_reset, fonts_set, fonts_size};
use lookin::theme::palette::{
    palette_color, palette_default, palette_name, palette_reset, palette_rgb, palette_set, ROLES,
};
use lookin::theme::theme_store::*;
use std::ffi::{c_int, CString};
use std::path::Path;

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

// FontRole (theme/fonts.rs)
/// THEME_DEFAULT_NAME (theme/theme_store.rs)
const THEME_DEFAULT_NAME: &str = "Dark Modern";

/// An error of theme_store, None for none
type GErr = Option<glib::Error>;

/// PALETTE_ROLES (ROLES, generated from the header)
fn pal(name: &str) -> c_int {
    ROLES.iter().position(|r| r.0.to_str() == Ok(name)).expect("a role of palette.h") as c_int
}

fn s(p: Option<&CString>) -> Option<&str> {
    p.map(|p| p.to_str().unwrap())
}

fn fields(t: Option<&Theme>) -> &Theme {
    t.unwrap()
}

fn color_of<'a>(t: &'a Theme, role: &str) -> Option<&'a str> {
    t.colors.get(role.as_bytes()).map(|c| std::str::from_utf8(c).unwrap())
}

fn parse_theme(text: &str, path: Option<&str>, error: &mut GErr) -> Option<Theme> {
    match theme_parse(text.as_bytes(), path.map(str::as_bytes)) {
        Ok(t) => Some(t),
        Err(e) => {
            *error = Some(e);
            None
        }
    }
}

fn no_error(error: &GErr) {
    assert!(error.is_none(), "{:?}", error.as_ref().map(|e| e.message().to_owned()));
}

fn clear_error(error: &mut GErr) {
    *error = None;
}

fn message(error: &GErr) -> &str {
    error.as_ref().unwrap().message()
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
    let mut error = None;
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
    no_error(&error);
    let f = fields(t.as_ref());
    assert_eq!(s(Some(&f.name)), Some("Sand"));
    assert!(!f.dark);
    assert!(f.has_dark);
    assert_eq!(s(f.inherits.as_ref()), Some("Dark Modern"));
    assert_eq!(s(f.path.as_ref()), Some("/x/sand.ini"));
    assert_eq!(color_of(f, "bg_window"), Some("#aabbcc"));
    assert_eq!(color_of(f, "accent"), Some("#123456"));
    assert_eq!(s(f.font_family[FontRole::Ui as usize].as_ref()), Some("Ubuntu, sans-serif"));
    assert!(f.font_family[FontRole::Code as usize].is_none());
    assert_eq!(f.font_size[FontRole::Ui as usize], 14);
    assert_eq!(f.font_size[FontRole::Code as usize], 15);
}

/// A list of themes
struct Themes(Vec<Theme>);

impl Themes {
    fn items(&self) -> &[Theme] {
        &self.0
    }
    fn apply(&self, name: &str, dark: Option<&mut c_int>, error: Option<&mut GErr>) -> bool {
        match theme_store_apply(&self.0, name.as_bytes()) {
            Ok(d) => {
                if let Some(dark) = dark {
                    *dark = d as c_int;
                }
                true
            }
            Err(e) => {
                if let Some(error) = error {
                    *error = Some(e);
                }
                false
            }
        }
    }
    fn find(&self, name: &str) -> Option<&Theme> {
        theme_store_find(&self.0, name.as_bytes())
    }
}

fn list_themes(dir: Option<&str>, errors: Option<&mut Vec<Vec<u8>>>) -> Themes {
    Themes(theme_store_list(dir.map(str::as_bytes), errors))
}

fn icon_set_valid(name: &str) -> bool {
    theme_store_icon_set_valid(name.as_bytes())
}

fn icon_set() {
    assert!(icon_set_valid("desktop"));
    assert!(icon_set_valid("my_set-2"));
    assert!(!icon_set_valid(""));
    assert!(!icon_set_valid("../x"));
    assert!(!icon_set_valid("a b"));

    let mut error = None;
    let mut themes = Themes(Vec::new());
    let mut add = |t: Option<Theme>| themes.0.push(t.unwrap());
    add(parse_theme("[Theme]\nname=Retro\nicons=desktop\n", None, &mut error));
    no_error(&error);
    add(parse_theme("[Theme]\nname=Kid\ninherits=Retro\n", None, &mut error));
    add(parse_theme("[Theme]\nname=Plain\ninherits=Retro\nicons=default\n", None, &mut error));
    add(parse_theme("[Theme]\nname=Other\ninherits=Retro\nicons=flat\n", None, &mut error));
    no_error(&error);
    let icon_set = || theme_store_icon_set().map(|s| s.into_string().unwrap());
    assert!(themes.apply("Retro", None, None));
    assert_eq!(icon_set().as_deref(), Some("desktop"));
    assert!(themes.apply("Kid", None, None));
    assert_eq!(icon_set().as_deref(), Some("desktop")); // inherited
    assert!(themes.apply("Other", None, None));
    assert_eq!(icon_set().as_deref(), Some("flat"));
    assert!(themes.apply("Plain", None, None));
    assert_eq!(icon_set().as_deref(), None); // "default"
    assert!(themes.apply("Retro", None, None));
    let ini = String::from_utf8(theme_store_current_to_ini(b"Copy", false)).unwrap();
    assert!(ini.contains("icons=desktop"));
    drop(themes);

    expect_error("[Theme]\nname=A\nicons=../etc\n", "[Theme] icons:");
}

fn expect_error(text: &str, fragment: &str) {
    let mut error = None;
    let t = parse_theme(text, None, &mut error);
    assert!(t.is_none());
    assert!(message(&error).contains(fragment), "message \"{}\" lacks \"{fragment}\"", message(&error));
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

fn name_of(t: &Theme) -> Option<&str> {
    s(Some(&t.name))
}

fn list() {
    let dir = make_dir();
    write_file(&dir, "b.ini", "[Theme]\nname=Beta\n");
    write_file(&dir, "a.ini", "[Theme]\nname=Alpha\n");
    write_file(&dir, "broken.ini", "[Theme]\nname=Broken\n[Colors]\nfg=nope\n");
    write_file(&dir, "notes.txt", "[Theme]\nname=Ignored\n");
    // A user theme named like a built-in one replaces it
    write_file(&dir, "dark.ini", "[Theme]\nname=Dark Modern\n[Colors]\naccent=#ff0000\n");
    let mut errors = Vec::new();
    let themes = list_themes(Some(&dir), Some(&mut errors));
    // The 3 built-in themes, the bundled ones, then the user's in file name order
    let items = themes.items();
    assert!(items.len() >= 5);
    let first = &items[0];
    assert_eq!(name_of(first), Some("Dark Modern"));
    assert!(first.path.is_some()); // the user's version
    assert_eq!(name_of(&items[1]), Some("Light Modern"));
    assert_eq!(name_of(&items[2]), Some("High Contrast Dark"));
    assert_eq!(name_of(&items[items.len() - 2]), Some("Alpha"));
    assert_eq!(name_of(&items[items.len() - 1]), Some("Beta"));
    assert!(themes.find("Ignored").is_none());
    assert_eq!(errors.len(), 1);
    assert!(String::from_utf8_lossy(&errors[0]).contains("broken.ini"));
    drop(themes);

    // No folder: the built-in themes only
    let themes = list_themes(Some("/nonexistent/lookin-themes"), None);
    assert!(themes.find(THEME_DEFAULT_NAME).is_some());
    drop(themes);
    remove_dir(&dir);
}

fn color(name: &str) -> Option<String> {
    Some(palette_color(pal(name)).as_str().to_owned())
}

fn default_color(name: &str) -> Option<&'static str> {
    palette_default(pal(name)).to_str().ok()
}

fn apply_inheritance() {
    let dir = make_dir();
    write_file(
        &dir,
        "base.ini",
        "[Theme]\nname=Base\ndark=false\n[Colors]\nfg=#111111\naccent=#222222\n[Fonts]\ncode=Hack\ncode_size=15\n",
    );
    write_file(&dir, "child.ini", "[Theme]\nname=Child\ninherits=Base\n[Colors]\naccent=#333333\n");
    let themes = list_themes(Some(&dir), None);
    let mut dark = 1;
    let mut error = None;
    assert!(themes.apply("Child", Some(&mut dark), Some(&mut error)));
    no_error(&error);
    assert!(dark == 0); // inherited
    assert_eq!(color("fg").as_deref(), Some("#111111"));
    assert_eq!(color("accent").as_deref(), Some("#333333"));
    assert_eq!(color("bg_window").as_deref(), default_color("bg_window"));
    assert_eq!(fonts_family(FontRole::Code), "Hack");
    assert_eq!(fonts_size(FontRole::Code), 15);
    assert_eq!(fonts_size(FontRole::Ui), 13);

    // Back to the default: everything reset
    assert!(themes.apply(THEME_DEFAULT_NAME, Some(&mut dark), None));
    assert!(dark != 0);
    assert_eq!(color("fg").as_deref(), default_color("fg"));
    assert_eq!(fonts_size(FontRole::Code), 13);
    drop(themes);
    remove_dir(&dir);
}

fn apply_errors() {
    let dir = make_dir();
    write_file(&dir, "a.ini", "[Theme]\nname=A\ninherits=B\n[Colors]\nfg=#010101\n");
    write_file(&dir, "b.ini", "[Theme]\nname=B\ninherits=A\n");
    write_file(&dir, "c.ini", "[Theme]\nname=C\ninherits=Missing\n");
    let themes = list_themes(Some(&dir), None);
    palette_reset();
    let mut error = None;
    assert!(!themes.apply("A", None, Some(&mut error)));
    assert!(message(&error).contains("loop"));
    clear_error(&mut error);
    assert!(!themes.apply("C", None, Some(&mut error)));
    assert!(message(&error).contains("Missing"));
    clear_error(&mut error);
    assert!(!themes.apply("Nope", None, Some(&mut error)));
    clear_error(&mut error);
    // Nothing changed
    assert_eq!(color("fg").as_deref(), default_color("fg"));
    drop(themes);
    remove_dir(&dir);
}

fn save_current(dir: &str, name: &str, dark: bool, error: &mut GErr) -> Option<String> {
    match theme_store_save_current(dir.as_bytes(), name.as_bytes(), dark) {
        Ok(path) => Some(String::from_utf8(path).unwrap()),
        Err(e) => {
            *error = Some(e);
            None
        }
    }
}

fn save_round_trip() {
    let dir = make_dir();
    palette_reset();
    fonts_reset();
    palette_set(pal("accent"), b"#abcdef");
    fonts_set(FontRole::Ui, Some(b"Ubuntu, sans-serif"), 15);
    let mut error = None;
    let path = save_current(&dir, "My  Theme!", false, &mut error);
    no_error(&error);
    assert!(path.unwrap().ends_with(&format!("{}my-theme.ini", std::path::MAIN_SEPARATOR)));
    palette_reset();
    fonts_reset();

    let themes = list_themes(Some(&dir), None);
    let mut dark = 1;
    assert!(themes.apply("My  Theme!", Some(&mut dark), None));
    assert!(dark == 0);
    assert_eq!(color("accent").as_deref(), Some("#abcdef"));
    assert_eq!(fonts_family(FontRole::Ui), "Ubuntu, sans-serif");
    assert_eq!(fonts_size(FontRole::Ui), 15);
    assert_eq!(save_current(&dir, "  ", true, &mut error), None);
    clear_error(&mut error);
    palette_reset();
    fonts_reset();
    drop(themes);
    remove_dir(&dir);
}

fn load_choice(path: &CString) -> Option<String> {
    Some(String::from_utf8(theme_store_load_choice(Some(path.to_bytes()))).unwrap())
}

fn save_choice(path: &CString, name: &str) -> bool {
    theme_store_save_choice(path.to_bytes(), name.as_bytes()).is_ok()
}

fn load_fonts(path: &CString, fonts: &mut FontChoice) {
    theme_store_load_fonts(Some(path.to_bytes()), fonts);
}

fn clear_fonts(fonts: &mut FontChoice) {
    font_choice_clear(fonts);
}

fn choice() {
    let dir = make_dir();
    let path = CString::new(Path::new(&dir).join("theme.ini").to_str().unwrap()).unwrap();
    assert_eq!(load_choice(&path).as_deref(), Some(THEME_DEFAULT_NAME));
    assert!(save_choice(&path, "Light Modern"));
    assert_eq!(load_choice(&path).as_deref(), Some("Light Modern"));

    // Fonts saved next to the choice, keeping it, and applied over a theme
    let mut fonts = FontChoice::default();
    fonts.family[FontRole::Code as usize] = Some(c"Hack, monospace".to_owned());
    fonts.size[FontRole::Ui as usize] = 15;
    assert!(theme_store_save_fonts(path.to_bytes(), &fonts).is_ok());
    clear_fonts(&mut fonts);
    assert_eq!(load_choice(&path).as_deref(), Some("Light Modern"));
    load_fonts(&path, &mut fonts);
    assert_eq!(s(fonts.family[FontRole::Code as usize].as_ref()), Some("Hack, monospace"));
    assert!(fonts.family[FontRole::Ui as usize].is_none());
    assert_eq!(fonts.size[FontRole::Ui as usize], 15);
    assert_eq!(fonts.size[FontRole::Code as usize], 0);
    // Saving the choice keeps the fonts
    assert!(save_choice(&path, "Dark Modern"));
    clear_fonts(&mut fonts);
    load_fonts(&path, &mut fonts);
    assert_eq!(fonts.size[FontRole::Ui as usize], 15);
    fonts_reset();
    theme_store_apply_fonts(&fonts);
    assert_eq!(fonts_family(FontRole::Code), "Hack, monospace");
    assert_eq!(fonts_size(FontRole::Ui), 15);
    assert_eq!(fonts_size(FontRole::Code), 13);
    fonts_reset();
    clear_fonts(&mut fonts);

    // Invalid values are ignored
    std::fs::write(path.to_str().unwrap(), "[Fonts]\nui=Bad'}\nui_size=500\ncode_size=x\n").unwrap();
    load_fonts(&path, &mut fonts);
    assert!(fonts.family[FontRole::Ui as usize].is_none());
    assert_eq!(fonts.size[FontRole::Ui as usize], 0);
    assert_eq!(fonts.size[FontRole::Code as usize], 0);
    remove_dir(&dir);
}

/// WCAG relative luminance and contrast ratio of two palette roles
fn channel(c: f64) -> f64 {
    if c <= 0.03928 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn luminance(role: c_int) -> f64 {
    let (r, g, b) = palette_rgb(role);
    0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
}

fn contrast(a: c_int, b: c_int) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Apply a theme and check that its main text is readable
fn assert_readable(themes: &Themes, name: &str) {
    const PAIRS: [(&str, &str, f64); 25] = [
        ("fg_text", "bg_view", 4.5),
        ("fg", "bg_window", 4.5),
        ("fg", "bg_bar", 4.5),
        ("fg", "bg_raised", 4.5),
        ("fg", "bg_input", 4.5),
        ("fg_muted", "bg_bar", 4.5),
        ("fg_subtle", "bg_view", 4.5),
        ("fg_bright", "bg_selected", 4.5),
        ("accent_fg", "bg_view", 4.5),
        ("accent_text", "accent", 4.5),
        ("link", "bg_view", 4.5),
        ("error", "bg_view", 4.5),
        ("warning", "bg_view", 4.5),
        ("syn_comment", "bg_view", 4.5),
        ("syn_keyword", "bg_view", 4.5),
        ("syn_string", "bg_view", 4.5),
        ("syn_function", "bg_view", 4.5),
        ("term_fg", "bg_terminal", 4.5),
        ("diff_added_fg", "diff_added_bg", 4.5),
        ("diff_removed_fg", "diff_removed_bg", 4.5),
        ("highlight_fg", "highlight", 4.5),
        // Bold badges: large-text level
        ("badge_fg", "badge_red", 3.0),
        ("badge_fg", "badge_green", 3.0),
        ("badge_fg", "badge_blue", 3.0),
        ("badge_fg", "badge_orange", 3.0),
    ];
    let mut error = None;
    assert!(themes.apply(name, None, Some(&mut error)));
    no_error(&error);
    for (text, background, min) in PAIRS {
        let c = contrast(pal(text), pal(background));
        assert!(
            c >= min,
            "{name}: {:?} on {:?} is {c:.2}:1 (needs {min:.1})",
            palette_name(pal(text)),
            palette_name(pal(background))
        );
    }
}

/// Every built-in and bundled theme applies, and keeps its main text readable
fn builtin_contrast() {
    let themes = list_themes(None, None);
    assert!(themes.items().len() >= 3);
    for t in themes.items() {
        assert_readable(&themes, name_of(t).unwrap());
    }
    palette_reset();
    fonts_reset();
}

/// The themes of themes/ are built in: they parse, are complete (every
/// colour and font), and keep their text readable.
fn bundled_themes() {
    const NAMES: [&str; 7] = [
        "1970s Phosphor",
        "1980s Text Mode",
        "1990s Desktop",
        "2000s Glossy",
        "2010s Flat Dark",
        "2020s Pastel",
        "Dark LightRed",
    ];
    let themes = list_themes(None, None);
    for name in NAMES {
        let t = themes.find(name);
        assert!(t.is_some(), "{name}");
        let f = fields(t);
        assert!(f.path.is_none());
        assert!(f.inherits.is_none());
        assert!(f.has_dark);
        assert_eq!(f.colors.len(), ROLES.len());
        for r in 0..lookin::theme::fonts::FONT_COUNT {
            assert!(f.font_family[r].is_some());
            assert!(f.font_size[r] > 0);
        }
        assert_readable(&themes, name_of(f).unwrap());
    }
    palette_reset();
    fonts_reset();
}
