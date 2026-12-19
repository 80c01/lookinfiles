//! Application-wide CSS theme (theme/theme.rs; VS Code Dark Modern
//! inspired panels, toolbars, tabs). Colours are the palette roles
//! (palette.rs) as CSS named colours, fonts and sizes the font roles
//! (fonts.rs: @font_ui, @size_normal...). The global stylesheet is
//! theme.css.
//!

use crate::theme::file_type_icons::FILE_TYPE_ICON_COLORS;
use crate::theme::fonts::{fonts_expand, fonts_mark_base};
use crate::theme::icon_sets::icon_sets_use;
use crate::theme::palette::palette_css_defines;
use crate::theme::theme_store::{theme_store_apply, theme_store_apply_fonts, theme_store_choice_path,
                                theme_store_icon_set, theme_store_list, theme_store_load_choice, theme_store_load_fonts,
                                theme_store_user_dir, FontChoice};
use std::cell::RefCell;
use std::ffi::{CStr, CString};

type Gboolean = gtk4::glib::ffi::gboolean;

use crate::theme::theme_store::THEME_DEFAULT_NAME;

/// The global stylesheet
const DATA: &str = include_str!("theme.css");

/// A stylesheet added with theme_add_css(), kept to be reloaded with the
/// palette's current values by theme_reload()
struct Sheet {
    provider: gtk4::CssProvider,
    source: CString,
}

thread_local! {
    static SHEETS: RefCell<Vec<Sheet>> = const { RefCell::new(Vec::new()) };
    /// The CSS of the file-type icon colours, made once
    static FILE_ICONS: RefCell<Option<CString>> = const { RefCell::new(None) };
}

/// The palette's colours defined, then the source with its font roles expanded
fn sheet_load(sheet: &Sheet) {
    let css = [palette_css_defines(), fonts_expand(sheet.source.to_bytes())].concat();
    sheet.provider.load_from_string(&String::from_utf8_lossy(crate::glib::until_nul(&css)));
}

/// The global stylesheet sits just below the others: with the same
/// priority GTK lets the provider added last win whatever the selectors,
/// so a module sheet added before apply_panel_borders() would lose to it
const BASE_PRIORITY: u32 = gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION - 1;

fn add_sheet(css: &CStr, priority: u32) {
    let Some(display) = gtk4::gdk::Display::default() else { return };
    let sheet = Sheet { provider: gtk4::CssProvider::new(), source: css.to_owned() };
    sheet_load(&sheet);
    gtk4::style_context_add_provider_for_display(&display, &sheet.provider, priority);
    SHEETS.with(|s| s.borrow_mut().push(sheet));
}

/// Add a stylesheet for the display, with the palette's named colours
/// defined; it wins over the global stylesheet, even when added before it.
/// css is copied: it is reloaded by theme_reload().
pub fn theme_add_css_str(css: &CStr) {
    add_sheet(css, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION);
}

/// theme_add_css_str() of a C string, for the callers not converted yet
///
/// # Safety
/// `css` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn theme_add_css(css: *const std::ffi::c_char) {
    if !css.is_null() {
        theme_add_css_str(CStr::from_ptr(css));
    }
}

/// Reload every stylesheet with the palette's current values (after
/// palette_set())
pub extern "C" fn theme_reload() {
    SHEETS.with(|s| {
        for sheet in s.borrow().iter() {
            sheet_load(sheet);
        }
    });
}

/// At startup, before any widget: set the palette and fonts to the theme
/// remembered in theme.ini (the default theme if it is missing or invalid;
/// problems are reported on stderr). Returns TRUE for a dark theme.
pub extern "C" fn theme_apply_saved() -> Gboolean {
    let dir = theme_store_user_dir();
    let choice_path = theme_store_choice_path();
    let mut errors = Vec::new();
    let themes = theme_store_list(Some(&dir), Some(&mut errors));
    for e in &errors {
        printerr(&[&b"[ Theme skipped: "[..], e, b" ]\n"].concat());
    }
    let name = theme_store_load_choice(Some(&choice_path));
    let dark = match theme_store_apply(&themes, &name) {
        Ok(dark) => dark,
        Err(error) => {
            printerr(&[&b"[ Theme \""[..], &name, b"\" not applied: ", error.message().as_bytes(), b" ]\n"].concat());
            theme_store_apply(&themes, THEME_DEFAULT_NAME.to_bytes()).unwrap_or(true)
        }
    };
    // The user's fonts over the theme's; zoom measured from the theme
    fonts_mark_base();
    let mut fonts = FontChoice::default();
    theme_store_load_fonts(Some(&choice_path), &mut fonts);
    theme_store_apply_fonts(&fonts);
    let icons = theme_store_icon_set();
    icon_sets_use(icons.as_ref().map(|s| s.to_bytes()));
    dark as Gboolean
}

/// g_printerr() of a text
fn printerr(text: &[u8]) {
    gtk4::glib::g_printerr!("{}", String::from_utf8_lossy(text));
}

/// Install the global stylesheet (call once at startup); the sheets of
/// theme_add_css() win over it, whenever they are added
pub extern "C" fn apply_panel_borders() {
    {
        let data = CString::new(DATA).unwrap_or_default();
        add_sheet(&data, BASE_PRIORITY);
        // File-type icons (icons.rs): image.ft-<colour> takes the role
        // icon_<colour>, on selected rows too, as in VS Code. Kept for reloads.
        let file_icons = FILE_ICONS.with(|f| {
            f.borrow_mut()
                .get_or_insert_with(|| {
                    let mut css = String::new();
                    for c in FILE_TYPE_ICON_COLORS {
                        css.push_str(&format!("image.file-type-icon.ft-{c} {{ color: @icon_{c}; }}\n"));
                    }
                    CString::new(css).unwrap_or_default()
                })
                .clone()
        });
        add_sheet(&file_icons, BASE_PRIORITY);
    }
}
