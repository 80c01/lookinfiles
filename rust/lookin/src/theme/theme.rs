//! Application-wide CSS theme (src/theme/theme.h; VS Code Dark Modern
//! inspired panels, toolbars, tabs). Colours are the palette roles
//! (palette.rs) as CSS named colours, fonts and sizes the font roles
//! (fonts.rs: @font_ui, @size_normal...). The global stylesheet is
//! theme.css.
//!
//! Written on the C API of GTK, as the C was.

use crate::theme::file_type_icons::FILE_TYPE_ICON_COLORS;
use crate::theme::fonts::{fonts_expand, fonts_mark_base};
use crate::theme::icon_sets::icon_sets_use;
use crate::theme::palette::palette_css_defines;
use crate::theme::theme_store::{font_choice_clear, theme_store_apply, theme_store_apply_fonts, theme_store_choice_path,
                                theme_store_icon_set, theme_store_list, theme_store_load_choice, theme_store_load_fonts,
                                theme_store_user_dir, FontChoice};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use std::cell::RefCell;
use std::ffi::{c_char, c_uint, CStr, CString};
use std::ptr::null_mut;

type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;

/// THEME_DEFAULT_NAME (theme_store.h)
const THEME_DEFAULT_NAME: &CStr = c"Dark Modern";

/// The global stylesheet
const DATA: &str = include_str!("theme.css");

/// A stylesheet added with theme_add_css(), kept to be reloaded with the
/// palette's current values by theme_reload()
struct Sheet {
    provider: *mut gtk::GtkCssProvider,
    source: CString,
}

thread_local! {
    static SHEETS: RefCell<Vec<Sheet>> = const { RefCell::new(Vec::new()) };
    /// The CSS of the file-type icon colours, made once
    static FILE_ICONS: RefCell<Option<CString>> = const { RefCell::new(None) };
}

/// The palette's colours defined, then the source with its font roles expanded
unsafe fn sheet_load(sheet: &Sheet) {
    let defines = palette_css_defines();
    let source = fonts_expand(sheet.source.as_ptr());
    let css = glib::g_strconcat(defines, source, std::ptr::null::<c_char>());
    gtk::gtk_css_provider_load_from_string(sheet.provider, css);
    glib::g_free(css.cast());
    glib::g_free(source.cast());
    glib::g_free(defines.cast());
}

/// The global stylesheet sits just below the others: with the same
/// priority GTK lets the provider added last win whatever the selectors,
/// so a module sheet added before apply_panel_borders() would lose to it
const BASE_PRIORITY: c_uint = gtk::GTK_STYLE_PROVIDER_PRIORITY_APPLICATION as c_uint - 1;

unsafe fn add_sheet(css: &CStr, priority: c_uint) {
    let display = gdk::gdk_display_get_default();
    if display.is_null() {
        return;
    }
    let sheet = Sheet { provider: gtk::gtk_css_provider_new(), source: css.to_owned() };
    sheet_load(&sheet);
    gtk::gtk_style_context_add_provider_for_display(display, sheet.provider.cast(), priority);
    SHEETS.with(|s| s.borrow_mut().push(sheet));
}

/// Add a stylesheet for the display, with the palette's named colours
/// defined; it wins over the global stylesheet, even when added before it.
/// css is copied: it is reloaded by theme_reload().
///
/// # Safety
/// `css` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn theme_add_css(css: *const c_char) {
    if !css.is_null() {
        add_sheet(CStr::from_ptr(css), gtk::GTK_STYLE_PROVIDER_PRIORITY_APPLICATION as c_uint);
    }
}

/// Reload every stylesheet with the palette's current values (after
/// palette_set())
#[no_mangle]
pub extern "C" fn theme_reload() {
    SHEETS.with(|s| {
        for sheet in s.borrow().iter() {
            // SAFETY: a provider of ours, a C string
            unsafe { sheet_load(sheet) };
        }
    });
}

/// At startup, before any widget: set the palette and fonts to the theme
/// remembered in theme.ini (the default theme if it is missing or invalid;
/// problems are reported on stderr). Returns TRUE for a dark theme.
#[no_mangle]
pub extern "C" fn theme_apply_saved() -> Gboolean {
    // SAFETY: theme_store's C API, its strings and arrays freed here
    unsafe {
        let dir = theme_store_user_dir();
        let choice_path = theme_store_choice_path();
        let errors = glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
        let themes = theme_store_list(dir, errors.cast());
        for i in 0..(*errors).len {
            let e = *(*errors).pdata.add(i as usize) as *const c_char;
            glib::g_printerr(c"[ Theme skipped: %s ]\n".as_ptr(), e);
        }
        let name = theme_store_load_choice(choice_path);
        let mut dark: Gboolean = TRUE;
        let mut error: *mut glib::GError = null_mut();
        if theme_store_apply(themes, name, &mut dark, (&mut error as *mut *mut glib::GError).cast()) == 0 {
            glib::g_printerr(c"[ Theme \"%s\" not applied: %s ]\n".as_ptr(), name, (*error).message);
            glib::g_error_free(error);
            theme_store_apply(themes, THEME_DEFAULT_NAME.as_ptr(), &mut dark, null_mut());
        }
        // The user's fonts over the theme's; zoom measured from the theme
        fonts_mark_base();
        let mut fonts: FontChoice = std::mem::zeroed();
        theme_store_load_fonts(choice_path, &mut fonts);
        theme_store_apply_fonts(&fonts);
        font_choice_clear(&mut fonts);
        icon_sets_use(theme_store_icon_set());
        glib::g_free(name.cast());
        glib::g_ptr_array_free(themes.cast(), TRUE);
        glib::g_ptr_array_free(errors, TRUE);
        glib::g_free(choice_path.cast());
        glib::g_free(dir.cast());
        dark
    }
}

/// Install the global stylesheet (call once at startup); the sheets of
/// theme_add_css() win over it, whenever they are added
#[no_mangle]
pub extern "C" fn apply_panel_borders() {
    // SAFETY: the stylesheets are C strings of ours
    unsafe {
        let data = CString::new(DATA).unwrap_or_default();
        add_sheet(&data, BASE_PRIORITY);
        // File-type icons (icons.rs): image.ft-<colour> takes the role
        // icon_<colour>, on selected rows too, as in VS Code. Kept for reloads.
        let file_icons = FILE_ICONS.with(|f| {
            f.borrow_mut()
                .get_or_insert_with(|| {
                    let mut css = String::new();
                    // StaticStr is repr(transparent) over its pointer
                    let names = FILE_TYPE_ICON_COLORS.as_ptr() as *const *const c_char;
                    for c in (0..).map(|i| *names.add(i)).take_while(|c| !c.is_null()) {
                        let c = CStr::from_ptr(c).to_string_lossy();
                        css.push_str(&format!("image.file-type-icon.ft-{c} {{ color: @icon_{c}; }}\n"));
                    }
                    CString::new(css).unwrap_or_default()
                })
                .clone()
        });
        add_sheet(&file_icons, BASE_PRIORITY);
    }
}
