//! Themes: built-in and user theme files (theme/theme_store.rs): INI
//! text read with GKeyFile into the Theme records the theme chooser shows,
//! applied to the palette and font roles.

#![forbid(unsafe_code)]

use crate::core::app_paths::app_config_path;
use crate::glib::{self, cstring};
use crate::theme::fonts::FontRole;
use crate::theme::fonts::{fonts_family, fonts_reset, fonts_set, fonts_size, fonts_valid_family};
use crate::theme::palette::{
    palette_color, palette_description, palette_lookup, palette_name, palette_parse_color, palette_reset, palette_set,
};
use gtk4::gio;
use gtk4::glib::{Error, KeyFile, KeyFileFlags};
use std::collections::HashMap;
use std::ffi::{c_int, CStr, CString};
use std::sync::Mutex;

use crate::theme::fonts::{FONTS_MAX_SIZE, FONTS_MIN_SIZE, FONT_COUNT};

/// Name of the default theme: the palette and font defaults
pub const THEME_DEFAULT_NAME: &CStr = c"Dark Modern";
use crate::theme::palette::PAL_COUNT;
const DEFAULT_NAME: &[u8] = b"Dark Modern"; // THEME_DEFAULT_NAME
/// Resource path of the bundled .ini files of themes/ (theme.gresource.xml,
/// made by the Makefile)
const RESOURCE_DIR: &[u8] = b"/org/lookin/themes/";

/// [Fonts] keys of each role: family, size
const FONT_KEYS: [(&CStr, &CStr); FONT_COUNT] = [(c"ui", c"ui_size"), (c"code", c"code_size")];

// Built-in themes, in list order. Dark Modern is the palette and font
// defaults.
const BUILTIN_THEMES: [&str; 3] = [
    concat!("[Theme]\n", "name=Dark Modern\n", "dark=true\n",),
    // VS Code Light Modern / Light+
    concat!(
        "[Theme]\n",
        "name=Light Modern\n",
        "dark=false\n",
        "[Colors]\n",
        "bg_window=#f8f8f8\n",
        "bg_bar=#f3f3f3\n",
        "bg_view=#ffffff\n",
        "bg_terminal=#ffffff\n",
        "bg_raised=#f8f8f8\n",
        "bg_input=#ffffff\n",
        "bg_block=#f3f3f3\n",
        "bg_code_inline=#ebebeb\n",
        "bg_hover=#ebebeb\n",
        "bg_selected=#cfe3f8\n",
        "bg_selected_inactive=#e4e6f1\n",
        "hover_overlay=#9a9a9a\n",
        "shadow=#000000\n",
        "scrollbar=#646464\n",
        "border=#e5e5e5\n",
        "border_strong=#cecece\n",
        "rule=#dcdcdc\n",
        "fg=#3b3b3b\n",
        "fg_text=#1f1f1f\n",
        "fg_strong=#111111\n",
        "fg_bright=#000000\n",
        "fg_muted=#5f5f5f\n",
        "fg_subtle=#6b6b6b\n",
        "fg_faint=#8b8b8b\n",
        "accent=#005fb8\n",
        "accent_hover=#0258a8\n",
        "accent_fg=#005fb8\n",
        "accent_text=#ffffff\n",
        "focus_ring=#005fb8\n",
        "link=#005fb8\n",
        "error=#c4314b\n",
        "warning=#895503\n",
        "success=#2e7d32\n",
        "highlight=#ffd33d\n",
        "highlight_fg=#1f1f1f\n",
        "git_modified=#895503\n",
        "git_added=#007100\n",
        "git_deleted=#ad0707\n",
        "git_conflict=#ad0707\n",
        "git_renamed=#005fb8\n",
        "icon_blue=#498ba7\n",
        "icon_grey=#455155\n",
        "icon_grey_light=#627379\n",
        "icon_green=#7fae42\n",
        "icon_orange=#cc6d2e\n",
        "icon_pink=#dd4b78\n",
        "icon_purple=#9068b0\n",
        "icon_red=#b8383d\n",
        "icon_white=#6c6c6c\n",
        "icon_yellow=#b7b73b\n",
        "icon_ignore=#8a9499\n",
        "gutter_added=#2ea043\n",
        "gutter_modified=#005fb8\n",
        "gutter_deleted=#e5534b\n",
        "diff_added_fg=#1a5e1a\n",
        "diff_added_bg=#e6ffec\n",
        "diff_removed_fg=#8b1a1a\n",
        "diff_removed_bg=#ffebe9\n",
        "diff_hunk_fg=#0550ae\n",
        "diff_hunk_bg=#ddf4ff\n",
        "syn_comment=#008000\n",
        "syn_keyword=#0000ff\n",
        "syn_control=#af00db\n",
        "syn_string=#a31515\n",
        "syn_number=#098658\n",
        "syn_type=#267f99\n",
        "syn_function=#795e26\n",
        "syn_variable=#001080\n",
        "syn_escape=#a35c00\n",
        "syn_constant=#0070c1\n",
        "syn_error=#e51400\n",
        "editor_selection=#add6ff\n",
        "editor_current_line=#f5f5f5\n",
        "editor_cursor=#000000\n",
        "editor_bracket=#d0e8d0\n",
        "editor_occurrence=#e0e0e0\n",
        "editor_match=#f8d5b0\n",
        "editor_match_current=#f0b46c\n",
        "editor_ruler=#e51400\n",
        "term_fg=#3b3b3b\n",
        "term_cursor=#000000\n",
        "ansi_black=#000000\n",
        "ansi_red=#cd3131\n",
        "ansi_green=#107c10\n",
        "ansi_yellow=#949800\n",
        "ansi_blue=#0451a5\n",
        "ansi_magenta=#bc05bc\n",
        "ansi_cyan=#0598bc\n",
        "ansi_white=#555555\n",
        "ansi_bright_black=#666666\n",
        "ansi_bright_red=#cd3131\n",
        "ansi_bright_green=#14ce14\n",
        "ansi_bright_yellow=#b5ba00\n",
        "ansi_bright_blue=#0451a5\n",
        "ansi_bright_magenta=#bc05bc\n",
        "ansi_bright_cyan=#0598bc\n",
        "ansi_bright_white=#a5a5a5\n",
    ),
    // High contrast on black, from Dark Modern
    concat!(
        "[Theme]\n",
        "name=High Contrast Dark\n",
        "dark=true\n",
        "inherits=Dark Modern\n",
        "[Colors]\n",
        "bg_window=#000000\n",
        "bg_bar=#000000\n",
        "bg_view=#000000\n",
        "bg_terminal=#000000\n",
        "bg_raised=#0b0b0b\n",
        "bg_input=#000000\n",
        "bg_block=#111111\n",
        "bg_code_inline=#1c1c1c\n",
        "bg_hover=#1f1f1f\n",
        "bg_selected=#0f4a85\n",
        "bg_selected_inactive=#333333\n",
        "hover_overlay=#ffffff\n",
        "border=#6fc3df\n",
        "border_strong=#6fc3df\n",
        "rule=#7f7f7f\n",
        "fg=#ffffff\n",
        "fg_text=#ffffff\n",
        "fg_strong=#ffffff\n",
        "fg_bright=#ffffff\n",
        "fg_muted=#e0e0e0\n",
        "fg_subtle=#c8c8c8\n",
        "fg_faint=#a8a8a8\n",
        "accent=#0f4a85\n",
        "accent_hover=#1b5c9e\n",
        "accent_fg=#6fc3df\n",
        "focus_ring=#f38518\n",
        "link=#21a6ff\n",
        "error=#f48771\n",
        "warning=#ffd700\n",
        "success=#89d185\n",
        "highlight=#ffd700\n",
        "highlight_fg=#000000\n",
        "diff_added_bg=#0f2b10\n",
        "diff_removed_bg=#3a0f0f\n",
        "diff_hunk_bg=#0b2230\n",
        "syn_comment=#7ca668\n",
        "syn_error=#f48771\n",
        "editor_current_line=#111111\n",
        "editor_cursor=#ffffff\n",
        "editor_bracket=#555555\n",
        "editor_occurrence=#333333\n",
        "term_fg=#ffffff\n",
    ),
];

/// A theme: its name, what it inherits and what it sets
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Theme {
    pub name: CString,
    /// None: starts from the defaults
    pub inherits: Option<CString>,
    pub dark: bool,
    pub has_dark: bool,
    /// "default" or a set name; None: inherited
    pub icon_set: Option<CString>,
    /// None for a built-in theme
    pub path: Option<CString>,
    /// Role name -> "#rrggbb"
    pub colors: HashMap<Vec<u8>, Vec<u8>>,
    pub font_family: [Option<CString>; FONT_COUNT],
    pub font_size: [c_int; FONT_COUNT],
}

/// The user's fonts, over any theme: None and 0 keep the theme's
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontChoice {
    pub family: [Option<CString>; FONT_COUNT],
    pub size: [c_int; FONT_COUNT],
}

/// The error domain "theme-store-error" (code 0)
#[derive(Clone, Copy)]
struct ThemeStoreError;

impl gtk4::glib::error::ErrorDomain for ThemeStoreError {
    fn domain() -> gtk4::glib::Quark {
        gtk4::glib::Quark::from_str("theme-store-error")
    }
    fn code(self) -> i32 {
        0
    }
    fn from(_code: i32) -> Option<Self> {
        Some(ThemeStoreError)
    }
}

// ---- Parsing ----

/// An error of message (domain "theme-store-error", code 0)
fn fail(message: &[u8]) -> Error {
    Error::new(ThemeStoreError, &String::from_utf8_lossy(message))
}

fn icon_set_valid(name: &[u8]) -> bool {
    !name.is_empty() && name.len() <= 64 && name.iter().all(|&c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// Whether name can name an icon set (letters, digits, - and _)
pub fn theme_store_icon_set_valid(name: &[u8]) -> bool {
    icon_set_valid(glib::until_nul(name))
}

/// Keys of a group (none if missing)
fn keys(kf: &KeyFile, group: &str) -> Vec<Vec<u8>> {
    kf.keys(group).map(|v| v.iter().map(|k| k.as_bytes().to_vec()).collect()).unwrap_or_default()
}

/// A key's value, stripped ("" if it does not read)
fn value(kf: &KeyFile, group: &str, key: &[u8]) -> Vec<u8> {
    let v = kf.string(group, &String::from_utf8_lossy(key)).map(|v| v.as_bytes().to_vec()).unwrap_or_default();
    glib::strip(&v).to_vec()
}

fn quoted(v: &[u8]) -> Vec<u8> {
    [b"\"", v, b"\""].concat()
}

fn parse_theme_group(kf: &KeyFile, t: &mut Theme) -> Result<(), Error> {
    let mut named = false;
    for key in keys(kf, "Theme") {
        let v = value(kf, "Theme", &key);
        match key.as_slice() {
            b"name" => {
                if v.is_empty() {
                    return Err(fail(b"[Theme] name is empty"));
                }
                t.name = cstring(&v);
                named = true;
            }
            b"inherits" => t.inherits = Some(&v).filter(|v| !v.is_empty()).map(|v| cstring(v)),
            b"dark" => {
                if v.eq_ignore_ascii_case(b"true") {
                    t.dark = true;
                } else if v.eq_ignore_ascii_case(b"false") {
                    t.dark = false;
                } else {
                    return Err(fail(&[&b"[Theme] dark: "[..], &quoted(&v), b" is not true or false"].concat()));
                }
                t.has_dark = true;
            }
            b"icons" => {
                if !icon_set_valid(&v) {
                    return Err(fail(
                        &[&b"[Theme] icons: "[..], &quoted(&v), b" is not an icon set name (letters, digits, - and _)"]
                            .concat(),
                    ));
                }
                t.icon_set = Some(cstring(&v));
            }
            _ => return Err(fail(&[&b"[Theme] "[..], &key, b": unknown key (name, dark, inherits, icons)"].concat())),
        }
    }
    if !named {
        return Err(fail(b"[Theme] name is missing"));
    }
    Ok(())
}

fn parse_colors_group(kf: &KeyFile, t: &mut Theme) -> Result<(), Error> {
    for key in keys(kf, "Colors") {
        let v = value(kf, "Colors", &key);
        if palette_lookup(&key).is_none() {
            return Err(fail(&[&b"[Colors] "[..], &key, b": unknown colour role"].concat()));
        }
        let Some(color) = palette_parse_color(&v) else {
            return Err(fail(
                &[&b"[Colors] "[..], &key, b": ", &quoted(&v), b" is not a colour (#rgb or #rrggbb)"].concat(),
            ));
        };
        t.colors.insert(key, color[..7].to_vec());
    }
    Ok(())
}

fn parse_fonts_group(kf: &KeyFile, t: &mut Theme) -> Result<(), Error> {
    for key in keys(kf, "Fonts") {
        let v = value(kf, "Fonts", &key);
        let mut known = false;
        for (r, (family_key, size_key)) in FONT_KEYS.iter().enumerate() {
            if key == family_key.to_bytes() {
                known = true;
                if !fonts_valid_family(&v) {
                    return Err(fail(
                        &[&b"[Fonts] "[..], &key, b": ", &quoted(&v), b" is not a list of font names"].concat(),
                    ));
                }
                t.font_family[r] = Some(cstring(&v));
            } else if key == size_key.to_bytes() {
                known = true;
                let (size, read) = glib::ascii_strtoll(&v);
                if v.is_empty()
                    || read != v.len()
                    || !((FONTS_MIN_SIZE as i64)..=(FONTS_MAX_SIZE as i64)).contains(&size)
                {
                    let range = format!(" is not a size in pixels ({FONTS_MIN_SIZE} to {FONTS_MAX_SIZE})");
                    return Err(fail(&[&b"[Fonts] "[..], &key, b": ", &quoted(&v), range.as_bytes()].concat()));
                }
                t.font_size[r] = size as c_int;
            }
        }
        if !known {
            return Err(fail(&[&b"[Fonts] "[..], &key, b": unknown key (ui, ui_size, code, code_size)"].concat()));
        }
    }
    Ok(())
}

/// The theme of an INI text (up to its first NUL); path: its file, None
/// for a built-in theme
pub fn theme_parse(text: &[u8], path: Option<&[u8]>) -> Result<Theme, Error> {
    let kf = KeyFile::new();
    let bytes = gtk4::glib::Bytes::from(glib::until_nul(text));
    if let Err(e) = kf.load_from_bytes(&bytes, KeyFileFlags::NONE) {
        return Err(fail(&[&b"not a theme file: "[..], e.message().as_bytes()].concat()));
    }
    let mut t = Theme { dark: true, path: path.map(cstring), ..Theme::default() };
    for g in kf.groups().iter() {
        if !matches!(g.as_bytes(), b"Theme" | b"Colors" | b"Fonts") {
            return Err(fail(&[&b"["[..], g.as_bytes(), b"]: unknown group (Theme, Colors, Fonts)"].concat()));
        }
    }
    if !kf.has_group("Theme") {
        return Err(fail(b"[Theme] group is missing"));
    }
    parse_theme_group(&kf, &mut t)?;
    parse_colors_group(&kf, &mut t)?;
    parse_fonts_group(&kf, &mut t)?;
    if t.inherits.as_ref() == Some(&t.name) {
        return Err(fail(b"[Theme] inherits: a theme cannot inherit from itself"));
    }
    Ok(t)
}

// ---- List ----

/// The theme named name
pub fn theme_store_find<'a>(themes: &'a [Theme], name: &[u8]) -> Option<&'a Theme> {
    let name = glib::until_nul(name);
    themes.iter().find(|t| t.name.to_bytes() == name)
}

/// Add theme, or replace the one of the same name
fn put_theme(themes: &mut Vec<Theme>, theme: Theme) {
    match themes.iter_mut().find(|t| t.name == theme.name) {
        Some(slot) => *slot = theme,
        None => themes.push(theme),
    }
}

/// Add the themes bundled from themes/ (sorted by file name)
fn add_bundled_themes(themes: &mut Vec<Theme>) {
    let dir = std::str::from_utf8(RESOURCE_DIR).unwrap_or_default();
    let Ok(children) = gio::resources_enumerate_children(dir, gio::ResourceLookupFlags::NONE) else { return };
    let mut names: Vec<String> = children.iter().map(|c| c.to_string()).filter(|c| c.ends_with(".ini")).collect();
    names.sort();
    for name in names {
        let Ok(bytes) = gio::resources_lookup_data(&format!("{dir}{name}"), gio::ResourceLookupFlags::NONE) else {
            continue;
        };
        let t = theme_parse(&bytes, None);
        let Ok(t) = t else { panic!("bundled theme {name} does not parse") };
        put_theme(themes, t);
    }
}

/// The built-in themes, the bundled ones, then those of dir (sorted by file
/// name; one named like another replaces it); a file that does not read
/// adds "path: message" to errors
pub fn theme_store_list(dir: Option<&[u8]>, mut errors: Option<&mut Vec<Vec<u8>>>) -> Vec<Theme> {
    let mut themes = Vec::new();
    for text in BUILTIN_THEMES {
        let t = theme_parse(text.as_bytes(), None);
        let Ok(t) = t else { panic!("built-in theme does not parse") };
        themes.push(t);
    }
    add_bundled_themes(&mut themes);
    let Some(dir) = dir.map(glib::until_nul) else { return themes };
    let Ok(entries) = std::fs::read_dir(glib::path_from_bytes(dir)) else { return themes };
    // Sorted file names: the same order on every run
    let mut names: Vec<Vec<u8>> = entries
        .filter_map(|e| e.ok())
        .map(|e| glib::path_bytes(std::path::Path::new(&e.file_name())).into_owned())
        .filter(|n| n.ends_with(b".ini"))
        .collect();
    names.sort();
    for name in names {
        let path = glib::build_filename(dir, &name);
        let read = gtk4::glib::file_get_contents(glib::path_from_bytes(&path))
            .and_then(|text| theme_parse(&text, Some(&path)));
        match read {
            Ok(t) => put_theme(&mut themes, t),
            Err(e) => {
                if let Some(errors) = errors.as_deref_mut() {
                    errors.push([&path[..], b": ", e.message().as_bytes()].concat());
                }
            }
        }
    }
    themes
}

// ---- Apply ----

/// Icon set of the theme applied last, None: the default
static CURRENT_ICON_SET: Mutex<Option<CString>> = Mutex::new(None);

fn set_icon_set(value: Option<CString>) {
    *CURRENT_ICON_SET.lock().unwrap_or_else(|e| e.into_inner()) = value;
}

/// The icon set of the theme applied last, None: the default
pub fn theme_store_icon_set() -> Option<CString> {
    CURRENT_ICON_SET.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Apply the theme named name over what it inherits to the palette, the
/// fonts and the icon set; whether it is dark
pub fn theme_store_apply(themes: &[Theme], name: &[u8]) -> Result<bool, Error> {
    // The inheritance chain, from the theme to its root
    let mut chain: Vec<&Theme> = Vec::new();
    let mut next = Some(glib::until_nul(name));
    while let Some(n) = next {
        let Some(t) = theme_store_find(themes, n) else {
            let message = match chain.last() {
                None => [&b"no theme named "[..], &quoted(n)].concat(),
                Some(last) => {
                    [last.name.to_bytes(), b" inherits from ", &quoted(n), b", which does not exist"].concat()
                }
            };
            return Err(fail(&message));
        };
        if chain.iter().any(|c| std::ptr::eq(*c, t)) {
            return Err(fail(&[&b"inheritance loop through "[..], &quoted(t.name.to_bytes())].concat()));
        }
        chain.push(t);
        next = t.inherits.as_deref().map(CStr::to_bytes);
    }

    palette_reset();
    fonts_reset();
    let mut is_dark = true;
    set_icon_set(None);
    for t in chain.iter().rev() {
        if t.has_dark {
            is_dark = t.dark;
        }
        if let Some(set) = &t.icon_set {
            set_icon_set(if set.to_bytes() == b"default" { None } else { Some(set.clone()) });
        }
        for (key, value) in &t.colors {
            if let Some(role) = palette_lookup(key) {
                palette_set(role as c_int, value);
            }
        }
        for r in 0..FONT_COUNT {
            fonts_set(FontRole::ALL[r], t.font_family[r].as_deref().map(CStr::to_bytes), t.font_size[r]);
        }
    }
    Ok(is_dark)
}

// ---- Save ----

/// The current palette, fonts and icon set as the INI text of a theme
pub fn theme_store_current_to_ini(name: &[u8], dark: bool) -> Vec<u8> {
    let kf = KeyFile::new();
    kf.set_string("Theme", "name", &String::from_utf8_lossy(glib::until_nul(name)));
    kf.set_boolean("Theme", "dark", dark);
    if let Some(icons) = theme_store_icon_set() {
        kf.set_string("Theme", "icons", &icons.to_string_lossy());
    }
    for i in 0..PAL_COUNT {
        let key = palette_name(i).to_string_lossy();
        kf.set_string("Colors", &key, palette_color(i).as_str());
        let comment = [" ", &palette_description(i).to_string_lossy()].concat();
        let _ = kf.set_comment(Some("Colors"), Some(&key), &comment);
    }
    for (r, (family_key, size_key)) in FONT_KEYS.iter().enumerate() {
        kf.set_string("Fonts", &family_key.to_string_lossy(), &fonts_family(FontRole::ALL[r]));
        kf.set_integer("Fonts", &size_key.to_string_lossy(), fonts_size(FontRole::ALL[r]));
    }
    kf.to_data().as_bytes().to_vec()
}

/// File name of a theme: lowercase letters and digits, other runs as '-'
fn slug(name: &[u8]) -> Vec<u8> {
    let mut slug = Vec::new();
    for &c in name {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if slug.last().is_some_and(|&l| l != b'-') {
            slug.push(b'-');
        }
    }
    while slug.last() == Some(&b'-') {
        slug.pop();
    }
    if slug.is_empty() {
        slug.extend_from_slice(b"theme");
    }
    slug.extend_from_slice(b".ini");
    slug
}

/// Save the current look as the theme name in dir; the path of its file
pub fn theme_store_save_current(dir: &[u8], name: &[u8], dark: bool) -> Result<Vec<u8>, Error> {
    let (dir, n) = (glib::until_nul(dir), glib::until_nul(name));
    if glib::strip(n).is_empty() {
        return Err(fail(b"the theme needs a name"));
    }
    if gtk4::glib::mkdir_with_parents(glib::path_from_bytes(dir), 0o755) != 0 {
        return Err(fail(&[&b"cannot create "[..], dir].concat()));
    }
    let path = glib::build_filename(dir, &slug(n));
    gtk4::glib::file_set_contents(glib::path_from_bytes(&path), &theme_store_current_to_ini(n, dark))?;
    Ok(path)
}

// ---- Chosen theme ----

fn config_file(name: &[u8]) -> Vec<u8> {
    glib::build_filename(&glib::path_bytes(&app_config_path()), name)
}

/// The folder of the user's themes
pub fn theme_store_user_dir() -> Vec<u8> {
    config_file(b"themes")
}

/// The file of the theme chosen and the user's fonts
pub fn theme_store_choice_path() -> Vec<u8> {
    config_file(b"theme.ini")
}

/// The theme chosen in the file at path, else the default
pub fn theme_store_load_choice(path: Option<&[u8]>) -> Vec<u8> {
    let kf = KeyFile::new();
    let mut name = None;
    if let Some(path) = path {
        if kf.load_from_file(glib::path_from_bytes(glib::until_nul(path)), KeyFileFlags::NONE).is_ok() {
            name = kf.string("Theme", "current").ok().map(|n| n.as_bytes().to_vec());
        }
    }
    match name.as_deref().map(glib::strip) {
        Some(n) if !n.is_empty() => n.to_vec(),
        _ => DEFAULT_NAME.to_vec(),
    }
}

/// theme.ini as it is (empty if missing)
fn open_choice_file(path: Option<&[u8]>) -> KeyFile {
    let kf = KeyFile::new();
    if let Some(path) = path {
        let _ = kf.load_from_file(glib::path_from_bytes(glib::until_nul(path)), KeyFileFlags::KEEP_COMMENTS);
    }
    kf
}

fn save_choice_file(kf: &KeyFile, path: &[u8]) -> Result<(), Error> {
    let path = glib::until_nul(path);
    gtk4::glib::mkdir_with_parents(glib::path_from_bytes(&glib::dirname(path)), 0o755);
    kf.save_to_file(glib::path_from_bytes(path))
}

/// Remember name as the theme chosen in the file at path
pub fn theme_store_save_choice(path: &[u8], name: &[u8]) -> Result<(), Error> {
    let kf = open_choice_file(Some(path));
    kf.set_string("Theme", "current", &String::from_utf8_lossy(glib::until_nul(name)));
    save_choice_file(&kf, path)
}

/// No font chosen
pub fn font_choice_clear(fonts: &mut FontChoice) {
    *fonts = FontChoice::default();
}

/// The user's fonts of the file at path (invalid values left out)
pub fn theme_store_load_fonts(path: Option<&[u8]>, fonts: &mut FontChoice) {
    font_choice_clear(fonts);
    let kf = open_choice_file(path);
    for (r, (family_key, size_key)) in FONT_KEYS.iter().enumerate() {
        if let Ok(family) = kf.string("Fonts", &family_key.to_string_lossy()) {
            let family = glib::strip(family.as_bytes());
            if fonts_valid_family(family) {
                fonts.family[r] = Some(cstring(family));
            }
        }
        if let Ok(size) = kf.integer("Fonts", &size_key.to_string_lossy()) {
            if ((FONTS_MIN_SIZE as i64)..=(FONTS_MAX_SIZE as i64)).contains(&(size as i64)) {
                fonts.size[r] = size;
            }
        }
    }
}

/// Save the user's fonts in the file at path, keeping the rest of it
pub fn theme_store_save_fonts(path: &[u8], fonts: &FontChoice) -> Result<(), Error> {
    let kf = open_choice_file(Some(path));
    let _ = kf.remove_group("Fonts");
    for (r, (family_key, size_key)) in FONT_KEYS.iter().enumerate() {
        if let Some(family) = &fonts.family[r] {
            kf.set_string("Fonts", &family_key.to_string_lossy(), &family.to_string_lossy());
        }
        if fonts.size[r] > 0 {
            kf.set_integer("Fonts", &size_key.to_string_lossy(), fonts.size[r]);
        }
    }
    save_choice_file(&kf, path)
}

/// Apply the user's fonts over the fonts of the theme
pub fn theme_store_apply_fonts(fonts: &FontChoice) {
    for r in 0..FONT_COUNT {
        fonts_set(FontRole::ALL[r], fonts.family[r].as_deref().map(CStr::to_bytes), fonts.size[r]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slug(b"My  Theme!"), b"my-theme.ini");
        assert_eq!(slug(b"--"), b"theme.ini");
        assert_eq!(slug(b"\xc3\xa9t\xc3\xa9"), b"t.ini");
    }

    #[test]
    fn icon_sets() {
        assert!(icon_set_valid(b"desktop_2-x"));
        assert!(!icon_set_valid(b""));
        assert!(!icon_set_valid(b"a b"));
        assert!(!icon_set_valid(&[b'a'; 65]));
    }
}
