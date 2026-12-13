//! Themes: built-in and user theme files (src/theme/theme_store.h): INI
//! text read with GKeyFile into the Theme records the theme chooser shows,
//! applied to the palette and font roles.

use crate::core::app_paths::app_config_dir;
use crate::glib::{self, cstr, cstring, GHashTable, GPtrArray, Gboolean};
use crate::theme::fonts::{fonts_reset, fonts_set, fonts_valid_family, fonts_family, fonts_size};
use crate::theme::palette::{palette_color, palette_description, palette_lookup, palette_name, palette_parse_color, palette_reset, palette_set};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicPtr, Ordering};

const FONT_COUNT: usize = 2;
const FONTS_MIN_SIZE: i64 = 6;
const FONTS_MAX_SIZE: i64 = 72;
const PAL_COUNT: c_int = crate::theme::palette::ROLES.len() as c_int;
const DEFAULT_NAME: &[u8] = b"Dark Modern"; // THEME_DEFAULT_NAME
/// Resource path of the bundled .ini files of themes/ (theme.gresource.xml,
/// made by the Makefile)
const RESOURCE_DIR: &[u8] = b"/org/lookin/themes/";
const KEY_FILE_KEEP_COMMENTS: c_int = 1;

/// [Fonts] keys of each role: family, size
const FONT_KEYS: [(&CStr, &CStr); FONT_COUNT] = [(c"ui", c"ui_size"), (c"code", c"code_size")];

// Built-in themes, in list order. Dark Modern is the palette and font
// defaults.
const BUILTIN_THEMES: [&str; 3] = [
    concat!(
        "[Theme]\n",
        "name=Dark Modern\n",
        "dark=true\n",
    ),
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

/// Theme (theme_store.h)
#[repr(C)]
pub struct Theme {
    pub(crate) name: *mut c_char,
    inherits: *mut c_char, // NULL: starts from the defaults
    dark: Gboolean,
    has_dark: Gboolean,
    icon_set: *mut c_char, // "default" or a set name; NULL: inherited
    pub(crate) path: *mut c_char, // NULL for a built-in theme
    colors: *mut GHashTable, // role name -> "#rrggbb"
    font_family: [*mut c_char; FONT_COUNT],
    font_size: [c_int; FONT_COUNT],
}

/// FontChoice (theme_store.h)
#[repr(C)]
pub struct FontChoice {
    pub(crate) family: [*mut c_char; FONT_COUNT],
    pub(crate) size: [c_int; FONT_COUNT],
}

/// The public part of a GError
#[repr(C)]
struct GErrorHead {
    domain: u32,
    code: c_int,
    message: *mut c_char,
}

extern "C" {
    fn g_key_file_new() -> *mut c_void;
    fn g_key_file_free(kf: *mut c_void);
    fn g_key_file_load_from_data(kf: *mut c_void, data: *const c_char, length: usize, flags: c_int, error: *mut *mut c_void) -> Gboolean;
    fn g_key_file_load_from_file(kf: *mut c_void, file: *const c_char, flags: c_int, error: *mut *mut c_void) -> Gboolean;
    fn g_key_file_get_groups(kf: *mut c_void, length: *mut usize) -> *mut *mut c_char;
    fn g_key_file_get_keys(kf: *mut c_void, group: *const c_char, length: *mut usize, error: *mut *mut c_void) -> *mut *mut c_char;
    fn g_key_file_has_group(kf: *mut c_void, group: *const c_char) -> Gboolean;
    fn g_key_file_get_string(kf: *mut c_void, group: *const c_char, key: *const c_char, error: *mut *mut c_void) -> *mut c_char;
    fn g_key_file_get_integer(kf: *mut c_void, group: *const c_char, key: *const c_char, error: *mut *mut c_void) -> c_int;
    fn g_key_file_set_string(kf: *mut c_void, group: *const c_char, key: *const c_char, string: *const c_char);
    fn g_key_file_set_boolean(kf: *mut c_void, group: *const c_char, key: *const c_char, value: Gboolean);
    fn g_key_file_set_integer(kf: *mut c_void, group: *const c_char, key: *const c_char, value: c_int);
    fn g_key_file_set_comment(kf: *mut c_void, group: *const c_char, key: *const c_char, comment: *const c_char, error: *mut *mut c_void) -> Gboolean;
    fn g_key_file_remove_group(kf: *mut c_void, group: *const c_char, error: *mut *mut c_void) -> Gboolean;
    fn g_key_file_to_data(kf: *mut c_void, length: *mut usize, error: *mut *mut c_void) -> *mut c_char;
    fn g_key_file_save_to_file(kf: *mut c_void, filename: *const c_char, error: *mut *mut c_void) -> Gboolean;
    fn g_quark_from_static_string(s: *const c_char) -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_error_free(error: *mut c_void);
    fn g_hash_table_unref(table: *mut GHashTable);
    fn g_resources_enumerate_children(path: *const c_char, flags: c_int, error: *mut *mut c_void) -> *mut *mut c_char;
    fn g_resources_lookup_data(path: *const c_char, flags: c_int, error: *mut *mut c_void) -> *mut c_void;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_dir_open(path: *const c_char, flags: std::ffi::c_uint, error: *mut *mut c_void) -> *mut c_void;
    fn g_dir_read_name(dir: *mut c_void) -> *const c_char;
    fn g_dir_close(dir: *mut c_void);
    fn g_file_get_contents(path: *const c_char, contents: *mut *mut c_char, len: *mut usize, error: *mut *mut c_void) -> Gboolean;
    fn g_file_set_contents(path: *const c_char, contents: *const c_char, length: isize, error: *mut *mut c_void) -> Gboolean;
    fn g_mkdir_with_parents(pathname: *const c_char, mode: c_int) -> c_int;
    fn g_path_get_dirname(file_name: *const c_char) -> *mut c_char;
}

/// # Safety
/// `data` is NULL or a Theme.
#[no_mangle]
pub unsafe extern "C" fn theme_free(data: *mut c_void) {
    let t = data.cast::<Theme>();
    if t.is_null() {
        return;
    }
    let t = &mut *t;
    for p in [t.name, t.inherits, t.icon_set, t.path] {
        glib::g_free(p.cast());
    }
    if !t.colors.is_null() {
        g_hash_table_unref(t.colors);
    }
    for f in t.font_family {
        glib::g_free(f.cast());
    }
    glib::g_free(data);
}

// ---- Parsing ----

/// Set error to message (domain "theme-store-error", code 0); false
unsafe fn fail(error: *mut *mut c_void, message: &[u8]) -> bool {
    let m = cstring(message);
    g_set_error_literal(error, g_quark_from_static_string(c"theme-store-error".as_ptr()), 0, m.as_ptr());
    false
}

fn icon_set_valid(name: &[u8]) -> bool {
    !name.is_empty() && name.len() <= 64 && name.iter().all(|&c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// # Safety
/// `name` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn theme_store_icon_set_valid(name: *const c_char) -> Gboolean {
    cstr(name).is_some_and(icon_set_valid) as Gboolean
}

/// Keys of a group (none if missing)
unsafe fn keys(kf: *mut c_void, group: &CStr) -> Vec<Vec<u8>> {
    let v = g_key_file_get_keys(kf, group.as_ptr(), null_mut(), null_mut());
    if v.is_null() {
        return Vec::new();
    }
    let out = glib::strv_items(v);
    glib::g_strfreev_notify(v.cast());
    out
}

/// A key's value, stripped ("" if it does not read)
unsafe fn value(kf: *mut c_void, group: &CStr, key: &[u8]) -> Vec<u8> {
    let k = cstring(key);
    let v = glib::take(g_key_file_get_string(kf, group.as_ptr(), k.as_ptr(), null_mut())).unwrap_or_default();
    glib::strip(&v).to_vec()
}

fn quoted(v: &[u8]) -> Vec<u8> {
    [b"\"", v, b"\""].concat()
}

unsafe fn replace(field: &mut *mut c_char, value: Option<&[u8]>) {
    glib::g_free((*field).cast());
    *field = value.map_or(null_mut(), glib::strdup);
}

unsafe fn parse_theme_group(kf: *mut c_void, t: &mut Theme, error: *mut *mut c_void) -> bool {
    let mut ok = true;
    for key in keys(kf, c"Theme") {
        if !ok {
            break;
        }
        let v = value(kf, c"Theme", &key);
        match key.as_slice() {
            b"name" => {
                if v.is_empty() {
                    ok = fail(error, b"[Theme] name is empty");
                } else {
                    replace(&mut t.name, Some(&v));
                }
            }
            b"inherits" => replace(&mut t.inherits, Some(&v).filter(|v| !v.is_empty()).map(|v| v.as_slice())),
            b"dark" => {
                if v.eq_ignore_ascii_case(b"true") {
                    t.dark = 1;
                } else if v.eq_ignore_ascii_case(b"false") {
                    t.dark = 0;
                } else {
                    ok = fail(error, &[&b"[Theme] dark: "[..], &quoted(&v), b" is not true or false"].concat());
                }
                t.has_dark = 1;
            }
            b"icons" => {
                if !icon_set_valid(&v) {
                    ok = fail(error, &[&b"[Theme] icons: "[..], &quoted(&v), b" is not an icon set name (letters, digits, - and _)"].concat());
                } else {
                    replace(&mut t.icon_set, Some(&v));
                }
            }
            _ => ok = fail(error, &[&b"[Theme] "[..], &key, b": unknown key (name, dark, inherits, icons)"].concat()),
        }
    }
    if ok && t.name.is_null() {
        ok = fail(error, b"[Theme] name is missing");
    }
    ok
}

unsafe fn parse_colors_group(kf: *mut c_void, t: &mut Theme, error: *mut *mut c_void) -> bool {
    for key in keys(kf, c"Colors") {
        let v = value(kf, c"Colors", &key);
        let k = cstring(&key);
        let mut color = [0 as c_char; 8];
        if palette_lookup(k.as_ptr(), null_mut()) == 0 {
            return fail(error, &[&b"[Colors] "[..], &key, b": unknown colour role"].concat());
        }
        let vc = cstring(&v);
        if palette_parse_color(vc.as_ptr(), color.as_mut_ptr()) == 0 {
            return fail(error, &[&b"[Colors] "[..], &key, b": ", &quoted(&v), b" is not a colour (#rgb or #rrggbb)"].concat());
        }
        glib::g_hash_table_replace(t.colors, glib::strdup(&key).cast(), glib::g_strdup(color.as_ptr()).cast());
    }
    true
}

unsafe fn parse_fonts_group(kf: *mut c_void, t: &mut Theme, error: *mut *mut c_void) -> bool {
    for key in keys(kf, c"Fonts") {
        let v = value(kf, c"Fonts", &key);
        let mut known = false;
        for (r, (family_key, size_key)) in FONT_KEYS.iter().enumerate() {
            if key == family_key.to_bytes() {
                known = true;
                let vc = cstring(&v);
                if fonts_valid_family(vc.as_ptr()) == 0 {
                    return fail(error, &[&b"[Fonts] "[..], &key, b": ", &quoted(&v), b" is not a list of font names"].concat());
                }
                replace(&mut t.font_family[r], Some(&v));
            } else if key == size_key.to_bytes() {
                known = true;
                let (size, read) = glib::ascii_strtoll(&v);
                if v.is_empty() || read != v.len() || !(FONTS_MIN_SIZE..=FONTS_MAX_SIZE).contains(&size) {
                    let range = format!(" is not a size in pixels ({FONTS_MIN_SIZE} to {FONTS_MAX_SIZE})");
                    return fail(error, &[&b"[Fonts] "[..], &key, b": ", &quoted(&v), range.as_bytes()].concat());
                }
                t.font_size[r] = size as c_int;
            }
        }
        if !known {
            return fail(error, &[&b"[Fonts] "[..], &key, b": unknown key (ui, ui_size, code, code_size)"].concat());
        }
    }
    true
}

unsafe fn parse(text: *const c_char, path: *const c_char, error: *mut *mut c_void) -> *mut Theme {
    let kf = g_key_file_new();
    let mut local: *mut c_void = null_mut();
    if g_key_file_load_from_data(kf, text, usize::MAX, 0, &mut local) == 0 {
        let message = cstr((*local.cast::<GErrorHead>()).message).unwrap_or_default();
        fail(error, &[&b"not a theme file: "[..], message].concat());
        g_error_free(local);
        g_key_file_free(kf);
        return null_mut();
    }
    let tp = glib::g_malloc0(std::mem::size_of::<Theme>()).cast::<Theme>();
    let t = &mut *tp;
    t.dark = 1;
    t.path = if path.is_null() { null_mut() } else { glib::g_strdup(path) };
    t.colors = glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), Some(glib::g_free));

    let mut ok = true;
    let groups = g_key_file_get_groups(kf, null_mut());
    for g in glib::strv_items(groups) {
        if !matches!(g.as_slice(), b"Theme" | b"Colors" | b"Fonts") {
            ok = fail(error, &[&b"["[..], &g, b"]: unknown group (Theme, Colors, Fonts)"].concat());
            break;
        }
    }
    glib::g_strfreev_notify(groups.cast());
    if ok && g_key_file_has_group(kf, c"Theme".as_ptr()) == 0 {
        ok = fail(error, b"[Theme] group is missing");
    }
    ok = ok && parse_theme_group(kf, t, error) && parse_colors_group(kf, t, error) && parse_fonts_group(kf, t, error);
    if ok && !t.inherits.is_null() && cstr(t.inherits) == cstr(t.name) {
        ok = fail(error, b"[Theme] inherits: a theme cannot inherit from itself");
    }
    g_key_file_free(kf);
    if !ok {
        theme_free(tp.cast());
        return null_mut();
    }
    tp
}

/// # Safety
/// `text` is a C string; `path` NULL or a C string; `error` NULL or a
/// GError location.
#[no_mangle]
pub unsafe extern "C" fn theme_parse(text: *const c_char, path: *const c_char, error: *mut *mut c_void) -> *mut Theme {
    if text.is_null() {
        glib::return_if_fail_warning(c"theme_parse", c"text != NULL");
        return null_mut();
    }
    parse(text, path, error)
}

// ---- List ----

unsafe fn themes_of<'a>(themes: *mut GPtrArray) -> &'a [*mut Theme] {
    if themes.is_null() {
        &[]
    } else {
        glib::ptr_array_items::<Theme>(themes)
    }
}

/// # Safety
/// `themes` is NULL or an array of Themes; `name` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn theme_store_find(themes: *mut GPtrArray, name: *const c_char) -> *mut Theme {
    let Some(name) = cstr(name) else {
        return null_mut();
    };
    themes_of(themes).iter().copied().find(|&t| cstr((*t).name) == Some(name)).unwrap_or(null_mut())
}

unsafe fn put_theme(themes: *mut GPtrArray, theme: *mut Theme) {
    for i in 0..(*themes).len as usize {
        let slot = (*themes).pdata.add(i);
        if cstr((*(*slot).cast::<Theme>()).name) == cstr((*theme).name) {
            theme_free(*slot);
            *slot = theme.cast();
            return;
        }
    }
    glib::g_ptr_array_add(themes, theme.cast());
}

/// Add the themes bundled from themes/ (sorted by file name)
unsafe fn add_bundled_themes(themes: *mut GPtrArray) {
    let dir = cstring(RESOURCE_DIR);
    let children = g_resources_enumerate_children(dir.as_ptr(), 0, null_mut());
    if children.is_null() {
        return;
    }
    let mut names: Vec<Vec<u8>> = glib::strv_items(children).into_iter().filter(|c| c.ends_with(b".ini")).collect();
    glib::g_strfreev_notify(children.cast());
    names.sort();
    for name in names {
        let path = cstring(&[RESOURCE_DIR, &name].concat());
        let bytes = g_resources_lookup_data(path.as_ptr(), 0, null_mut());
        if bytes.is_null() {
            continue;
        }
        let mut size = 0usize;
        let data = g_bytes_get_data(bytes, &mut size).cast::<u8>();
        let text = cstring(glib::until_nul(if data.is_null() { &[] } else { std::slice::from_raw_parts(data, size) }));
        let t = parse(text.as_ptr(), null(), null_mut());
        assert!(!t.is_null(), "bundled theme {} does not parse", String::from_utf8_lossy(&name));
        put_theme(themes, t);
        g_bytes_unref(bytes);
    }
}

/// # Safety
/// `dir` NULL or a C string; `errors` NULL or an array of strings.
#[no_mangle]
pub unsafe extern "C" fn theme_store_list(dir: *const c_char, errors: *mut GPtrArray) -> *mut GPtrArray {
    let themes = glib::g_ptr_array_new_with_free_func(Some(theme_free));
    for text in BUILTIN_THEMES {
        let text = cstring(text.as_bytes());
        let t = parse(text.as_ptr(), null(), null_mut());
        assert!(!t.is_null(), "built-in theme does not parse");
        glib::g_ptr_array_add(themes, t.cast());
    }
    add_bundled_themes(themes);
    let d = if dir.is_null() { null_mut() } else { g_dir_open(dir, 0, null_mut()) };
    if d.is_null() {
        return themes;
    }
    // Sorted file names: the same order on every run
    let mut names = Vec::new();
    loop {
        let entry = g_dir_read_name(d);
        let Some(e) = cstr(entry) else {
            break;
        };
        if e.ends_with(b".ini") {
            names.push(cstring(e));
        }
    }
    g_dir_close(d);
    names.sort();
    for name in names {
        let path = g_build_filename(dir, name.as_ptr(), null::<c_char>());
        let mut text: *mut c_char = null_mut();
        let mut error: *mut c_void = null_mut();
        let mut t = null_mut();
        if g_file_get_contents(path, &mut text, null_mut(), &mut error) != 0 {
            t = parse(text, path, &mut error);
        }
        if !t.is_null() {
            put_theme(themes, t);
        } else if !errors.is_null() {
            let message = cstr((*error.cast::<GErrorHead>()).message).unwrap_or_default();
            glib::g_ptr_array_add(errors, glib::strdup(&[cstr(path).unwrap_or_default(), b": ", message].concat()).cast());
        }
        if !error.is_null() {
            g_error_free(error);
        }
        glib::g_free(text.cast());
        glib::g_free(path.cast());
    }
    themes
}

// ---- Apply ----

/// Icon set of the theme applied last (g_malloc'd), NULL: the default
static CURRENT_ICON_SET: AtomicPtr<c_char> = AtomicPtr::new(null_mut());

fn set_icon_set(value: *mut c_char) {
    let old = CURRENT_ICON_SET.swap(value, Ordering::Relaxed);
    // SAFETY: the previous value was allocated by g_strdup or is NULL
    unsafe { glib::g_free(old.cast()) };
}

#[no_mangle]
pub extern "C" fn theme_store_icon_set() -> *const c_char {
    CURRENT_ICON_SET.load(Ordering::Relaxed)
}

/// # Safety
/// `themes` is NULL or an array of Themes; `name` NULL or a C string;
/// `dark` NULL or writable; `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn theme_store_apply(themes: *mut GPtrArray, name: *const c_char, dark: *mut Gboolean, error: *mut *mut c_void) -> Gboolean {
    // The inheritance chain, from the theme to its root
    let mut chain: Vec<*mut Theme> = Vec::new();
    let mut next = name;
    while let Some(n) = cstr(next) {
        let t = theme_store_find(themes, next);
        if t.is_null() {
            let message = match chain.last() {
                None => [&b"no theme named "[..], &quoted(n)].concat(),
                Some(&last) => [cstr((*last).name).unwrap_or_default(), b" inherits from ", &quoted(n), b", which does not exist"].concat(),
            };
            return fail(error, &message) as Gboolean;
        }
        if chain.contains(&t) {
            return fail(error, &[&b"inheritance loop through "[..], &quoted(cstr((*t).name).unwrap_or_default())].concat()) as Gboolean;
        }
        chain.push(t);
        next = (*t).inherits;
    }

    palette_reset();
    fonts_reset();
    let mut is_dark = 1;
    set_icon_set(null_mut());
    for &t in chain.iter().rev() {
        let t = &*t;
        if t.has_dark != 0 {
            is_dark = t.dark;
        }
        if let Some(set) = cstr(t.icon_set) {
            set_icon_set(if set == b"default" { null_mut() } else { glib::strdup(set) });
        }
        for (key, value) in glib::hash_table_pairs(t.colors) {
            let mut role: c_int = 0;
            if palette_lookup(key.cast(), &mut role) != 0 {
                palette_set(role, value.cast());
            }
        }
        for r in 0..FONT_COUNT {
            fonts_set(r as c_int, t.font_family[r], t.font_size[r]);
        }
    }
    if !dark.is_null() {
        *dark = is_dark;
    }
    1
}

// ---- Save ----

/// # Safety
/// `name` is a C string.
#[no_mangle]
pub unsafe extern "C" fn theme_store_current_to_ini(name: *const c_char, dark: Gboolean) -> *mut c_char {
    let kf = g_key_file_new();
    g_key_file_set_string(kf, c"Theme".as_ptr(), c"name".as_ptr(), name);
    g_key_file_set_boolean(kf, c"Theme".as_ptr(), c"dark".as_ptr(), dark);
    let icons = theme_store_icon_set();
    if !icons.is_null() {
        g_key_file_set_string(kf, c"Theme".as_ptr(), c"icons".as_ptr(), icons);
    }
    for i in 0..PAL_COUNT {
        g_key_file_set_string(kf, c"Colors".as_ptr(), palette_name(i), palette_color(i));
        let comment = cstring(&[b" ", cstr(palette_description(i)).unwrap_or_default()].concat());
        g_key_file_set_comment(kf, c"Colors".as_ptr(), palette_name(i), comment.as_ptr(), null_mut());
    }
    for (r, (family_key, size_key)) in FONT_KEYS.iter().enumerate() {
        g_key_file_set_string(kf, c"Fonts".as_ptr(), family_key.as_ptr(), fonts_family(r as c_int));
        g_key_file_set_integer(kf, c"Fonts".as_ptr(), size_key.as_ptr(), fonts_size(r as c_int));
    }
    let data = g_key_file_to_data(kf, null_mut(), null_mut());
    g_key_file_free(kf);
    data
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

/// # Safety
/// `dir` is a C string; `name` NULL or a C string; `error` NULL or a GError
/// location.
#[no_mangle]
pub unsafe extern "C" fn theme_store_save_current(dir: *const c_char, name: *const c_char, dark: Gboolean, error: *mut *mut c_void) -> *mut c_char {
    let n = cstr(name).unwrap_or_default();
    if glib::strip(n).is_empty() {
        fail(error, b"the theme needs a name");
        return null_mut();
    }
    if g_mkdir_with_parents(dir, 0o755) != 0 {
        fail(error, &[&b"cannot create "[..], cstr(dir).unwrap_or(b"(null)")].concat());
        return null_mut();
    }
    let file = cstring(&slug(n));
    let path = g_build_filename(dir, file.as_ptr(), null::<c_char>());
    let data = theme_store_current_to_ini(name, dark);
    let ok = g_file_set_contents(path, data, -1, error) != 0;
    glib::g_free(data.cast());
    if !ok {
        glib::g_free(path.cast());
        return null_mut();
    }
    path
}

// ---- Chosen theme ----

unsafe fn config_file(name: &CStr) -> *mut c_char {
    let config = app_config_dir();
    let path = g_build_filename(config, name.as_ptr(), null::<c_char>());
    glib::g_free(config.cast());
    path
}

#[no_mangle]
pub extern "C" fn theme_store_user_dir() -> *mut c_char {
    // SAFETY: C strings
    unsafe { config_file(c"themes") }
}

#[no_mangle]
pub extern "C" fn theme_store_choice_path() -> *mut c_char {
    // SAFETY: C strings
    unsafe { config_file(c"theme.ini") }
}

/// # Safety
/// `path` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn theme_store_load_choice(path: *const c_char) -> *mut c_char {
    let kf = g_key_file_new();
    let mut name = None;
    if !path.is_null() && g_key_file_load_from_file(kf, path, 0, null_mut()) != 0 {
        name = glib::take(g_key_file_get_string(kf, c"Theme".as_ptr(), c"current".as_ptr(), null_mut()));
    }
    g_key_file_free(kf);
    match name.as_deref().map(glib::strip) {
        Some(n) if !n.is_empty() => glib::strdup(n),
        _ => glib::strdup(DEFAULT_NAME),
    }
}

/// theme.ini as it is (empty if missing)
unsafe fn open_choice_file(path: *const c_char) -> *mut c_void {
    let kf = g_key_file_new();
    if !path.is_null() {
        g_key_file_load_from_file(kf, path, KEY_FILE_KEEP_COMMENTS, null_mut());
    }
    kf
}

unsafe fn save_choice_file(kf: *mut c_void, path: *const c_char, error: *mut *mut c_void) -> Gboolean {
    let dir = g_path_get_dirname(path);
    g_mkdir_with_parents(dir, 0o755);
    glib::g_free(dir.cast());
    g_key_file_save_to_file(kf, path, error)
}

/// # Safety
/// `path` and `name` are C strings; `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn theme_store_save_choice(path: *const c_char, name: *const c_char, error: *mut *mut c_void) -> Gboolean {
    let kf = open_choice_file(path);
    g_key_file_set_string(kf, c"Theme".as_ptr(), c"current".as_ptr(), name);
    let ok = save_choice_file(kf, path, error);
    g_key_file_free(kf);
    ok
}

/// # Safety
/// `fonts` is a FontChoice.
#[no_mangle]
pub unsafe extern "C" fn font_choice_clear(fonts: *mut FontChoice) {
    let f = &mut *fonts;
    for r in 0..FONT_COUNT {
        replace(&mut f.family[r], None);
        f.size[r] = 0;
    }
}

/// # Safety
/// `path` is NULL or a C string; `fonts` a FontChoice.
#[no_mangle]
pub unsafe extern "C" fn theme_store_load_fonts(path: *const c_char, fonts: *mut FontChoice) {
    font_choice_clear(fonts);
    let f = &mut *fonts;
    let kf = open_choice_file(path);
    for (r, (family_key, size_key)) in FONT_KEYS.iter().enumerate() {
        if let Some(family) = glib::take(g_key_file_get_string(kf, c"Fonts".as_ptr(), family_key.as_ptr(), null_mut())) {
            let family = cstring(glib::strip(&family));
            if fonts_valid_family(family.as_ptr()) != 0 {
                f.family[r] = glib::g_strdup(family.as_ptr());
            }
        }
        let mut error: *mut c_void = null_mut();
        let size = g_key_file_get_integer(kf, c"Fonts".as_ptr(), size_key.as_ptr(), &mut error);
        if error.is_null() && (FONTS_MIN_SIZE..=FONTS_MAX_SIZE).contains(&(size as i64)) {
            f.size[r] = size;
        }
        if !error.is_null() {
            g_error_free(error);
        }
    }
    g_key_file_free(kf);
}

/// # Safety
/// `path` is a C string; `fonts` a FontChoice; `error` NULL or a GError
/// location.
#[no_mangle]
pub unsafe extern "C" fn theme_store_save_fonts(path: *const c_char, fonts: *const FontChoice, error: *mut *mut c_void) -> Gboolean {
    let f = &*fonts;
    let kf = open_choice_file(path);
    g_key_file_remove_group(kf, c"Fonts".as_ptr(), null_mut());
    for (r, (family_key, size_key)) in FONT_KEYS.iter().enumerate() {
        if !f.family[r].is_null() {
            g_key_file_set_string(kf, c"Fonts".as_ptr(), family_key.as_ptr(), f.family[r]);
        }
        if f.size[r] > 0 {
            g_key_file_set_integer(kf, c"Fonts".as_ptr(), size_key.as_ptr(), f.size[r]);
        }
    }
    let ok = save_choice_file(kf, path, error);
    g_key_file_free(kf);
    ok
}

/// # Safety
/// `fonts` is a FontChoice.
#[no_mangle]
pub unsafe extern "C" fn theme_store_apply_fonts(fonts: *const FontChoice) {
    for r in 0..FONT_COUNT {
        fonts_set(r as c_int, (*fonts).family[r], (*fonts).size[r]);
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
