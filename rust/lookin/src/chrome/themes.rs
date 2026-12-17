//! Themes in the running application (src/chrome/themes.h): switching,
//! zoom, the theme file edited in a tab, and the Appearance page of the
//! Preferences dialog. Theme files: theme_store.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_events::{app_emit, APP_EVENT_FILES_CHANGED};
use crate::core::app_types::{AppData, EditorTab};
use crate::core::file_types::is_image_file;
use crate::editor::editor::editor_open_file;
use crate::editor::editor_modes::editor_modes_update_status;
use crate::explorer::tree_nav::tree_nav_selected;
use crate::gettext::{tr, tr_static};
use crate::media::image_utils::pixbuf_from_file;
use crate::theme::fonts::{fonts_family, fonts_mark_base, fonts_size, fonts_valid_family};
use crate::theme::icon_sets::icon_sets_use;
use crate::theme::image_theme::{image_theme_derive, ImageTheme};
use crate::theme::palette::{palette_color, palette_rgb, palette_set, PAL_ACCENT, PAL_BG_VIEW, PAL_BORDER_STRONG, PAL_FG_TEXT,
                            PAL_SYN_FUNCTION, PAL_SYN_KEYWORD, PAL_SYN_STRING};
use crate::theme::text_tags::text_tags_refresh_all;
#[cfg(have_gsv)]
use crate::theme::text_style::text_style_refresh_scheme;
use crate::theme::theme::theme_reload;
use crate::theme::theme_store::{
    font_choice_clear, theme_free, theme_parse, theme_store_apply, theme_store_apply_fonts, theme_store_choice_path,
    theme_store_find, theme_store_icon_set, theme_store_list, theme_store_load_choice, theme_store_load_fonts,
    theme_store_save_choice, theme_store_save_current, theme_store_save_fonts, theme_store_user_dir, FontChoice,
    Theme,
};
#[cfg(have_vte)]
use crate::terminal::terminal::terminal_refresh_theme;
use crate::widgets::dialog::{
    app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area, app_dialog_get_widget_for_response,
    app_dialog_is_open, app_dialog_new_empty, app_dialog_response, app_dialog_run, app_dialog_set_default_response,
};
use crate::widgets::minimap::{minimap_view_cache_clear, minimap_viewer_cache_clear};
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gdk_pixbuf::ffi as pixbuf;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_ulong, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const FONT_COUNT: usize = 2; // FONT_UI, FONT_CODE
const FONTS_MIN_SIZE: c_int = 6;
const FONTS_MAX_SIZE: c_int = 72;
const PAL_COUNT: c_int = crate::theme::palette::ROLES.len() as c_int;
/// Colours shown for each theme in the list: bg_view, fg_text, accent,
/// syn_keyword, syn_string, syn_function
const SWATCHES: [c_int; 6] = [PAL_BG_VIEW as c_int, PAL_FG_TEXT as c_int, PAL_ACCENT as c_int, PAL_SYN_KEYWORD as c_int,
                               PAL_SYN_STRING as c_int, PAL_SYN_FUNCTION as c_int];
const THEME_DEFAULT_NAME: &CStr = c"Dark Modern";

const APP_EVENT_PREVIEW_STALE: c_int = 6;
const APP_EVENT_GIT_STATUS_CHANGED: c_int = 7;

const APP_RESPONSE_OK: c_int = -5;
const APP_RESPONSE_CANCEL: c_int = -6;
const APP_RESPONSE_CLOSE: c_int = -7;

const THEMES_RESPONSE_SAVE_AS: c_int = 1;
const THEMES_RESPONSE_EDIT: c_int = 2;
const THEMES_RESPONSE_DELETE: c_int = 3;
const THEMES_RESPONSE_FROM_IMAGE: c_int = 4;

extern "C" {
    fn g_stat(path: *const c_char, buf: *mut libc::stat) -> c_int;
    fn g_remove(path: *const c_char) -> c_int;
}

/// The theme shown: name, interface kind, file (user themes) and its
/// modification time, and its own fonts (before the user's)
struct Current {
    name: Cell<*mut c_char>,
    dark: Cell<bool>,
    path: Cell<*mut c_char>,
    mtime: Cell<i64>,
    family: [Cell<*mut c_char>; FONT_COUNT],
    size: [Cell<c_int>; FONT_COUNT],
}

thread_local! {
    static CURRENT: Current = const {
        Current {
            name: Cell::new(null_mut()),
            dark: Cell::new(true),
            path: Cell::new(null_mut()),
            mtime: Cell::new(-1),
            family: [Cell::new(null_mut()), Cell::new(null_mut())],
            size: [Cell::new(0), Cell::new(0)],
        }
    };
}

fn current_name() -> *mut c_char {
    CURRENT.with(|c| c.name.get())
}
fn current_dark() -> Gboolean {
    CURRENT.with(|c| c.dark.get()) as Gboolean
}
fn current_path() -> *mut c_char {
    CURRENT.with(|c| c.path.get())
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) -> c_ulong {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0)
}

unsafe fn error_message(error: *mut glib::GError) -> *const c_char {
    (*error).message
}

unsafe fn file_mtime(path: *const c_char) -> i64 {
    if path.is_null() {
        return -1;
    }
    let mut st: libc::stat = std::mem::zeroed();
    if g_stat(path, &mut st) == 0 {
        st.st_mtime as i64
    } else {
        -1
    }
}

/// # Safety
/// Main thread.
#[no_mangle]
pub unsafe extern "C" fn themes_current_name() -> *const c_char {
    if current_name().is_null() {
        let path = theme_store_choice_path();
        let name = theme_store_load_choice(path);
        CURRENT.with(|c| c.name.set(name));
        glib::g_free(path.cast());
    }
    current_name()
}

unsafe fn load_user_fonts(fonts: *mut FontChoice) {
    let path = theme_store_choice_path();
    theme_store_load_fonts(path, fonts);
    glib::g_free(path.cast());
}

unsafe fn list_themes() -> *mut glib::GPtrArray {
    let dir = theme_store_user_dir();
    let themes = theme_store_list(dir, null_mut());
    glib::g_free(dir.cast());
    themes.cast()
}

/// Palette and fonts of a theme with the user's fonts over it; no redraw
unsafe fn set_theme(name: *const c_char, fonts: *const FontChoice, error: *mut *mut glib::GError) -> bool {
    let themes = list_themes();
    let mut dark = TRUE;
    let ok = theme_store_apply(themes.cast(), name, &mut dark, error.cast()) != FALSE;
    if ok {
        let t = theme_store_find(themes.cast(), name);
        let copy = glib::g_strdup(name);
        CURRENT.with(|c| {
            glib::g_free(c.name.replace(copy).cast());
            c.dark.set(dark != FALSE);
            let path = glib::g_strdup((*t).path);
            glib::g_free(c.path.replace(path).cast());
            c.mtime.set(file_mtime(path));
            for r in 0..FONT_COUNT {
                let f = glib::g_strdup(fonts_family(r as c_int));
                glib::g_free(c.family[r].replace(f).cast());
                c.size[r].set(fonts_size(r as c_int));
            }
        });
        fonts_mark_base();
        theme_store_apply_fonts(fonts);
    }
    glib::g_ptr_array_free(themes, TRUE);
    ok
}

/// Every widget redrawn: drawing areas (gutters, minimaps, workspace
/// thumbnails) read the palette when they draw
unsafe fn queue_draw_tree(widget: *mut Widget) {
    gtk::gtk_widget_queue_draw(widget);
    let mut child = gtk::gtk_widget_get_first_child(widget);
    while !child.is_null() {
        queue_draw_tree(child);
        child = gtk::gtk_widget_get_next_sibling(child);
    }
}

/// Editor tabs of every workspace: minimap caches cleared, status (zoom) updated
unsafe fn refresh_editor_tabs(app: *mut AppData) {
    minimap_viewer_cache_clear(app);
    let seen = glib::g_hash_table_new(Some(glib::g_direct_hash), Some(glib::g_direct_equal));
    for w in -1..(*app).num_workspaces {
        let editors = if w < 0 { (*app).editors } else { (*app).workspaces[w as usize].editors };
        let mut l = editors;
        while !l.is_null() {
            let tab = (*l).data.cast::<EditorTab>();
            if !tab.is_null() && glib::g_hash_table_add(seen, tab.cast()) != FALSE {
                minimap_view_cache_clear((*tab).minimap.cast());
                editor_modes_update_status(tab);
            }
            l = (*l).next;
        }
    }
    glib::g_hash_table_destroy(seen);
}

/// # Safety
/// `app` is NULL or an AppData; main thread.
#[no_mangle]
pub unsafe extern "C" fn themes_refresh(app: *mut AppData, dark: Gboolean) {
    icon_sets_use(theme_store_icon_set());
    let settings = gtk::gtk_settings_get_default();
    if !settings.is_null() {
        gobject::g_object_set(settings.cast(), c"gtk-application-prefer-dark-theme".as_ptr(), dark, null::<c_char>());
    }
    theme_reload();
    text_tags_refresh_all();
    #[cfg(have_gsv)]
    text_style_refresh_scheme(dark);
    #[cfg(have_vte)]
    terminal_refresh_theme();
    if app.is_null() {
        return;
    }
    refresh_editor_tabs(app);
    if !(*app).window.is_null() {
        queue_draw_tree((*app).window.cast());
    }
    // Rows and previews written with colours: rebuilt
    app_emit(app, APP_EVENT_GIT_STATUS_CHANGED);
    app_emit(app, APP_EVENT_FILES_CHANGED);
    app_emit(app, APP_EVENT_PREVIEW_STALE);
}

unsafe fn save_choice(name: *const c_char) {
    let path = theme_store_choice_path();
    let mut error: *mut glib::GError = null_mut();
    if theme_store_save_choice(path, name, (&mut error as *mut *mut glib::GError).cast()) == FALSE {
        glib::g_printerr(c"[ Theme choice not saved: %s ]\n".as_ptr(), error_message(error));
        glib::g_clear_error(&mut error);
    }
    glib::g_free(path.cast());
}

unsafe fn save_fonts(fonts: *const FontChoice) {
    let path = theme_store_choice_path();
    let mut error: *mut glib::GError = null_mut();
    if theme_store_save_fonts(path, fonts, (&mut error as *mut *mut glib::GError).cast()) == FALSE {
        glib::g_printerr(c"[ Fonts not saved: %s ]\n".as_ptr(), error_message(error));
        glib::g_clear_error(&mut error);
    }
    glib::g_free(path.cast());
}

fn font_choice_new() -> FontChoice {
    FontChoice { family: [null_mut(); FONT_COUNT], size: [0; FONT_COUNT] }
}

/// # Safety
/// `app` is NULL or an AppData; `name` a string; main thread.
#[no_mangle]
pub unsafe extern "C" fn themes_apply(app: *mut AppData, name: *const c_char, remember: Gboolean,
                                      error: *mut *mut glib::GError) -> Gboolean {
    let mut fonts = font_choice_new();
    load_user_fonts(&mut fonts);
    let ok = set_theme(name, &fonts, error);
    font_choice_clear(&mut fonts);
    if !ok {
        return FALSE;
    }
    themes_refresh(app, current_dark());
    if remember != FALSE {
        save_choice(name);
    }
    TRUE
}

/// # Safety
/// `app` is NULL or an AppData; main thread.
#[no_mangle]
pub unsafe extern "C" fn themes_zoom(app: *mut AppData, delta: c_int) {
    let mut fonts = font_choice_new();
    load_user_fonts(&mut fonts);
    for r in 0..FONT_COUNT {
        fonts.size[r] = if delta == 0 {
            0
        } else {
            (fonts_size(r as c_int) + delta).clamp(FONTS_MIN_SIZE, FONTS_MAX_SIZE)
        };
    }
    save_fonts(&fonts);
    if set_theme(themes_current_name(), &fonts, null_mut()) {
        themes_refresh(app, current_dark());
    }
    font_choice_clear(&mut fonts);
}

// ---------------------------------------------------------------------------
// Small dialogs
// ---------------------------------------------------------------------------

unsafe fn padded_box(spacing: c_int) -> *mut Widget {
    let b = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, spacing);
    gtk::gtk_widget_set_margin_top(b, 14);
    gtk::gtk_widget_set_margin_bottom(b, 14);
    gtk::gtk_widget_set_margin_start(b, 16);
    gtk::gtk_widget_set_margin_end(b, 16);
    b
}

unsafe fn message_label(message: *const c_char) -> *mut Widget {
    let label = gtk::gtk_label_new(message);
    gtk::gtk_label_set_wrap(label.cast(), TRUE);
    gtk::gtk_label_set_max_width_chars(label.cast(), 56);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    label
}

unsafe fn append(b: *mut Widget, child: *mut Widget) {
    gtk::gtk_box_append(b.cast(), child);
}

/// app_dialog_new(): the title and the buttons (label, response)
unsafe fn dialog_new(title: *const c_char, app: *mut AppData, buttons: &[(*const c_char, c_int)]) -> *mut Widget {
    let dlg = app_dialog_new_empty(title, (*app).window);
    for &(label, response) in buttons {
        app_dialog_add_button(dlg.cast(), label, response);
    }
    dlg
}

unsafe fn notice(app: *mut AppData, title: *const c_char, message: *const c_char) {
    let dlg = dialog_new(title, app, &[(tr_static("_Close"), APP_RESPONSE_CLOSE)]);
    let b = padded_box(0);
    append(b, message_label(message));
    append(app_dialog_get_content_area(dlg.cast()), b);
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_CLOSE);
    app_dialog_run(dlg.cast(), null_mut());
    app_dialog_destroy(dlg.cast());
}

unsafe fn confirm(app: *mut AppData, title: *const c_char, message: *const c_char, ok_label: *const c_char) -> bool {
    let dlg = dialog_new(title, app, &[(tr_static("_Cancel"), APP_RESPONSE_CANCEL)]);
    let ok = app_dialog_add_button(dlg.cast(), ok_label, APP_RESPONSE_OK);
    gtk::gtk_widget_add_css_class(ok, c"destructive-action".as_ptr());
    let b = padded_box(0);
    append(b, message_label(message));
    append(app_dialog_get_content_area(dlg.cast()), b);
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_CANCEL);
    let resp = app_dialog_run(dlg.cast(), app_dialog_get_widget_for_response(dlg.cast(), APP_RESPONSE_CANCEL));
    app_dialog_destroy(dlg.cast());
    resp == APP_RESPONSE_OK
}

unsafe fn entry_new(text: *const c_char) -> *mut Widget {
    let entry = gtk::gtk_entry_new();
    gtk::gtk_editable_set_text(entry.cast(), text);
    gtk::gtk_entry_set_activates_default(entry.cast(), TRUE);
    entry
}

/// The stripped text of an entry (caller frees)
unsafe fn entry_text(entry: *mut Widget) -> *mut c_char {
    glib::g_strchomp(glib::g_strchug(glib::g_strdup(gtk::gtk_editable_get_text(entry.cast()))))
}

/// A name typed by the user (caller frees), NULL if cancelled or empty
unsafe fn prompt_name(app: *mut AppData, initial: *const c_char) -> *mut c_char {
    let dlg = dialog_new(tr_static("Save Theme As"), app,
                         &[(tr_static("_Cancel"), APP_RESPONSE_CANCEL), (tr_static("_Save"), APP_RESPONSE_OK)]);
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_OK);
    let b = padded_box(8);
    append(b, message_label(tr_static("Save the current colours and fonts as a theme named:")));
    let entry = entry_new(initial);
    append(b, entry);
    append(app_dialog_get_content_area(dlg.cast()), b);
    let mut name = null_mut();
    if app_dialog_run(dlg.cast(), entry) == APP_RESPONSE_OK {
        name = entry_text(entry);
        if *name == 0 {
            glib::g_free(name.cast());
            name = null_mut();
        }
    }
    app_dialog_destroy(dlg.cast());
    name
}

// ---------------------------------------------------------------------------
// Theme file edited in a tab
// ---------------------------------------------------------------------------

unsafe extern "C" fn show_theme_error(data: glib::gpointer) -> Gboolean {
    let app = data.cast::<AppData>();
    let message = gobject::g_object_steal_data((*app).window.cast(), c"theme-error".as_ptr()).cast::<c_char>();
    if !message.is_null() && app_dialog_is_open((*app).window) == FALSE {
        notice(app, tr_static("Theme Not Applied"), message);
    }
    glib::g_free(message.cast());
    glib::G_SOURCE_REMOVE
}

/// # Safety
/// `app` is an AppData with a window; main thread.
#[no_mangle]
pub unsafe extern "C" fn themes_on_files_changed(app: *mut AppData) {
    let path = current_path();
    if path.is_null() || file_mtime(path) == CURRENT.with(|c| c.mtime.get()) {
        return;
    }
    CURRENT.with(|c| c.mtime.set(file_mtime(path)));
    let mut text: *mut c_char = null_mut();
    let mut error: *mut glib::GError = null_mut();
    let mut t: *mut Theme = null_mut();
    if glib::g_file_get_contents(path, (&mut text as *mut *mut c_char).cast(), null_mut(), &mut error) != FALSE {
        t = theme_parse(text, path, (&mut error as *mut *mut glib::GError).cast());
    }
    glib::g_free(text.cast());
    // The file may rename its theme
    let name = if t.is_null() { null_mut() } else { glib::g_strdup((*t).name) };
    theme_free(t.cast());
    if !name.is_null() && themes_apply(app, name, TRUE, &mut error) != FALSE {
        glib::g_free(name.cast());
        return;
    }
    glib::g_free(name.cast());
    // Shown once the save is over (the path read again: a failed apply keeps it)
    let path = current_path();
    let message = glib::g_strdup_printf(c"%s\n\n%s".as_ptr(), path,
                                        if error.is_null() { c"".as_ptr() } else { error_message(error) });
    glib::g_clear_error(&mut error);
    gobject::g_object_set_data_full((*app).window.cast(), c"theme-error".as_ptr(), message.cast(), Some(glib::g_free));
    glib::g_idle_add(Some(show_theme_error), app.cast());
}

// ---------------------------------------------------------------------------
// The Appearance page of the Preferences dialog
// ---------------------------------------------------------------------------

/// ThemesPage (opaque in themes.h)
pub struct ThemesPage {
    app: *mut AppData,
    dialog: *mut c_void,
    widget: *mut Widget,
    list: *mut gtk::GtkListBox,
    edit_btn: *mut Widget,
    delete_btn: *mut Widget,
    themes: *mut glib::GPtrArray,
    original_name: *mut c_char, // restored by Cancel
    original_fonts: FontChoice,
    fonts: FontChoice, // the user's fonts being edited
    family: [*mut Widget; FONT_COUNT],
    size: [*mut Widget; FONT_COUNT],
    updating: bool, // filling widgets: no live preview
    family_timer: u32,
    to_edit: *mut c_char, // theme file opened in a tab once the dialog is gone
}

unsafe extern "C" fn draw_swatch(area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, width: c_int, height: c_int,
                                 _data: glib::gpointer) {
    let mut color: gdk::GdkRGBA = std::mem::zeroed();
    let spec = gobject::g_object_get_data(area.cast(), c"color".as_ptr()).cast::<c_char>();
    if gdk::gdk_rgba_parse(&mut color, spec) == FALSE {
        return;
    }
    gdk::gdk_cairo_set_source_rgba(cr.cast(), &color);
    cairo::cairo_rectangle(cr, 0.5, 0.5, (width - 1) as f64, (height - 1) as f64);
    cairo::cairo_fill_preserve(cr);
    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
    palette_rgb(PAL_BORDER_STRONG as c_int, &mut r, &mut g, &mut b);
    cairo::cairo_set_source_rgb(cr, r, g, b);
    cairo::cairo_set_line_width(cr, 1.0);
    cairo::cairo_stroke(cr);
}

unsafe fn ellipsized_label(text: *const c_char) -> *mut Widget {
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(label.cast(), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
    label
}

unsafe fn theme_row(themes: *mut glib::GPtrArray, t: *const Theme, in_use: bool) -> *mut Widget {
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 12);
    gobject::g_object_set_data_full(row.cast(), c"theme-name".as_ptr(), glib::g_strdup((*t).name).cast(),
                                    Some(glib::g_free));

    // Its colours, read by applying it (the caller restores the current theme)
    let swatches = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 2);
    gtk::gtk_widget_set_valign(swatches, gtk::GTK_ALIGN_CENTER);
    let mut dark = TRUE;
    theme_store_apply(themes.cast(), (*t).name, &mut dark, null_mut());
    for role in SWATCHES {
        let area = gtk::gtk_drawing_area_new();
        gtk::gtk_drawing_area_set_content_width(area.cast(), 14);
        gtk::gtk_drawing_area_set_content_height(area.cast(), 14);
        gobject::g_object_set_data_full(area.cast(), c"color".as_ptr(), glib::g_strdup(palette_color(role)).cast(),
                                        Some(glib::g_free));
        gtk::gtk_drawing_area_set_draw_func(area.cast(), Some(draw_swatch), null_mut(), None);
        append(swatches, area);
    }
    append(row, swatches);

    let text = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 2);
    let name = ellipsized_label((*t).name);
    gtk::gtk_widget_add_css_class(name, c"layout-name".as_ptr());
    let base = if (*t).path.is_null() { null_mut() } else { glib::g_path_get_basename((*t).path) };
    let origin = if base.is_null() {
        glib::g_strdup(tr_static("built-in"))
    } else {
        glib::g_strdup_printf(tr("your theme, %s").as_ptr(), base)
    };
    let summary_text = glib::g_strdup_printf(c"%s · %s%s".as_ptr(),
                                             if dark != FALSE { tr_static("Dark") } else { tr_static("Light") },
                                             origin, if in_use { tr_static(" · in use") } else { c"".as_ptr() });
    glib::g_free(origin.cast());
    glib::g_free(base.cast());
    let summary = ellipsized_label(summary_text);
    glib::g_free(summary_text.cast());
    gtk::gtk_widget_add_css_class(summary, c"dim-label".as_ptr());
    gtk::gtk_widget_add_css_class(summary, c"layout-summary".as_ptr());
    append(text, name);
    append(text, summary);
    append(row, text);
    row
}

unsafe fn row_name(row: *mut gtk::GtkListBoxRow) -> *const c_char {
    let child = if row.is_null() { null_mut() } else { gtk::gtk_list_box_row_get_child(row) };
    if child.is_null() {
        null()
    } else {
        gobject::g_object_get_data(child.cast(), c"theme-name".as_ptr()).cast()
    }
}

unsafe fn selected_theme(d: *mut ThemesPage) -> *mut Theme {
    theme_store_find((*d).themes.cast(), row_name(gtk::gtk_list_box_get_selected_row((*d).list)))
}

/// Edit and Delete act on the user's theme files only
unsafe fn update_buttons(d: *mut ThemesPage) {
    let t = selected_theme(d);
    let user = (!t.is_null() && !(*t).path.is_null()) as Gboolean;
    gtk::gtk_widget_set_sensitive((*d).edit_btn, user);
    gtk::gtk_widget_set_sensitive((*d).delete_btn, user);
}

/// Font fields: the user's family (the theme's as placeholder) and the size
unsafe fn update_font_fields(d: *mut ThemesPage) {
    (*d).updating = true;
    for r in 0..FONT_COUNT {
        let family = (*d).fonts.family[r];
        gtk::gtk_editable_set_text((*d).family[r].cast(), if family.is_null() { c"".as_ptr() } else { family });
        gtk::gtk_entry_set_placeholder_text((*d).family[r].cast(), CURRENT.with(|c| c.family[r].get()));
        gtk::gtk_widget_remove_css_class((*d).family[r], c"error".as_ptr());
        gtk::gtk_spin_button_set_value((*d).size[r].cast(), fonts_size(r as c_int) as f64);
    }
    (*d).updating = false;
}

/// Reload the theme list and select name (the first theme if missing)
unsafe fn fill_list(d: *mut ThemesPage, select: *const c_char) {
    if !(*d).themes.is_null() {
        glib::g_ptr_array_free((*d).themes, TRUE);
    }
    (*d).themes = list_themes();
    (*d).updating = true;
    loop {
        let row = gtk::gtk_list_box_get_row_at_index((*d).list, 0);
        if row.is_null() {
            break;
        }
        gtk::gtk_list_box_remove((*d).list, row.cast());
    }
    let mut index = 0;
    let themes = (*d).themes;
    for i in 0..(*themes).len {
        let t = *(*themes).pdata.add(i as usize) as *const Theme;
        let in_use = glib::g_strcmp0((*t).name, (*d).original_name) == 0;
        gtk::gtk_list_box_append((*d).list, theme_row(themes, t, in_use));
        if glib::g_strcmp0((*t).name, select) == 0 {
            index = i as c_int;
        }
    }
    // The swatches applied each theme: back to the one shown
    set_theme(current_name(), &(*d).fonts, null_mut());
    gtk::gtk_list_box_select_row((*d).list, gtk::gtk_list_box_get_row_at_index((*d).list, index));
    (*d).updating = false;
    update_buttons(d);
}

/// Live preview: selecting a theme applies it
unsafe extern "C" fn on_row_selected(_list: *mut gtk::GtkListBox, row: *mut gtk::GtkListBoxRow, data: glib::gpointer) {
    let d = data.cast::<ThemesPage>();
    if (*d).updating || row.is_null() {
        return;
    }
    let name = row_name(row);
    if !name.is_null() && glib::g_strcmp0(name, current_name()) != 0 && set_theme(name, &(*d).fonts, null_mut()) {
        themes_refresh((*d).app, current_dark());
    }
    update_font_fields(d);
    update_buttons(d);
}

unsafe extern "C" fn on_row_activated(_list: *mut gtk::GtkListBox, _row: *mut gtk::GtkListBoxRow,
                                      data: glib::gpointer) {
    app_dialog_response(data, APP_RESPONSE_OK);
}

unsafe fn apply_fonts_live(d: *mut ThemesPage) {
    if set_theme(current_name(), &(*d).fonts, null_mut()) {
        themes_refresh((*d).app, current_dark());
    }
}

unsafe extern "C" fn on_size_changed(spin: *mut gtk::GtkSpinButton, data: glib::gpointer) {
    let d = data.cast::<ThemesPage>();
    if (*d).updating {
        return;
    }
    for r in 0..FONT_COUNT {
        if spin.cast::<Widget>() == (*d).size[r] {
            let size = gtk::gtk_spin_button_get_value_as_int(spin);
            (*d).fonts.size[r] = if size == CURRENT.with(|c| c.size[r].get()) { 0 } else { size };
        }
    }
    apply_fonts_live(d);
}

/// Families are applied once the typing pauses
unsafe extern "C" fn apply_families(data: glib::gpointer) -> Gboolean {
    let d = data.cast::<ThemesPage>();
    (*d).family_timer = 0;
    let mut valid = true;
    for r in 0..FONT_COUNT {
        let text = entry_text((*d).family[r]);
        if *text == 0 {
            glib::g_free((*d).fonts.family[r].cast());
            (*d).fonts.family[r] = null_mut();
            gtk::gtk_widget_remove_css_class((*d).family[r], c"error".as_ptr());
        } else if fonts_valid_family(text) != FALSE {
            glib::g_free((*d).fonts.family[r].cast());
            (*d).fonts.family[r] = glib::g_strdup(text);
            gtk::gtk_widget_remove_css_class((*d).family[r], c"error".as_ptr());
        } else {
            gtk::gtk_widget_add_css_class((*d).family[r], c"error".as_ptr());
            valid = false;
        }
        glib::g_free(text.cast());
    }
    if valid {
        apply_fonts_live(d);
    }
    glib::G_SOURCE_REMOVE
}

/// A family being typed is applied before any button acts
unsafe fn flush_families(d: *mut ThemesPage) {
    if (*d).family_timer != 0 {
        glib::g_source_remove((*d).family_timer);
        apply_families(d.cast());
    }
}

unsafe extern "C" fn on_family_changed(_editable: *mut gtk::GtkEditable, data: glib::gpointer) {
    let d = data.cast::<ThemesPage>();
    if (*d).updating {
        return;
    }
    if (*d).family_timer != 0 {
        glib::g_source_remove((*d).family_timer);
    }
    (*d).family_timer = glib::g_timeout_add(500, Some(apply_families), d.cast());
}

unsafe fn fonts_grid(d: *mut ThemesPage) -> *mut Widget {
    let grid = gtk::gtk_grid_new();
    gtk::gtk_grid_set_row_spacing(grid.cast(), 6);
    gtk::gtk_grid_set_column_spacing(grid.cast(), 8);
    for r in 0..FONT_COUNT {
        let (label_text, tip) = match r {
            0 => (tr_static("Interface"),
                  tr_static("Interface and documents: font names separated by commas (empty: the theme's)")),
            _ => (tr_static("Code"),
                  tr_static("Files, code and terminals: font names separated by commas (empty: the theme's)")),
        };
        let label = gtk::gtk_label_new(label_text);
        gtk::gtk_label_set_xalign(label.cast(), 0.0);
        (*d).family[r] = gtk::gtk_entry_new();
        gtk::gtk_widget_set_hexpand((*d).family[r], TRUE);
        gtk::gtk_widget_set_tooltip_text((*d).family[r], tip);
        (*d).size[r] = gtk::gtk_spin_button_new_with_range(FONTS_MIN_SIZE as f64, FONTS_MAX_SIZE as f64, 1.0);
        gtk::gtk_widget_set_tooltip_text((*d).size[r], tr_static("Size in pixels (Ctrl+= / Ctrl+- / Ctrl+0)"));
        gtk::gtk_grid_attach(grid.cast(), label, 0, r as c_int, 1, 1);
        gtk::gtk_grid_attach(grid.cast(), (*d).family[r], 1, r as c_int, 1, 1);
        gtk::gtk_grid_attach(grid.cast(), (*d).size[r], 2, r as c_int, 1, 1);
        connect((*d).family[r].cast(), c"changed", on_family_changed as *const (), d.cast());
        connect((*d).size[r].cast(), c"value-changed", on_size_changed as *const (), d.cast());
    }
    grid
}

unsafe fn copy_fonts(to: *mut FontChoice, from: *const FontChoice) {
    font_choice_clear(to);
    for r in 0..FONT_COUNT {
        (*to).family[r] = glib::g_strdup((*from).family[r]);
        (*to).size[r] = (*from).size[r];
    }
}

/// The page buttons report their response on the dialog, handled by
/// themes_page_handle() once app_dialog_run() returns
unsafe extern "C" fn on_page_button_clicked(button: *mut gtk::GtkButton, data: glib::gpointer) {
    let response = gobject::g_object_get_data(button.cast(), c"response".as_ptr()) as isize as c_int;
    app_dialog_response(data, response);
}

unsafe fn page_button(d: *mut ThemesPage, row: *mut Widget, label: *const c_char, response: c_int,
                      tooltip: *const c_char) -> *mut Widget {
    let button = gtk::gtk_button_new_with_mnemonic(label);
    gtk::gtk_widget_set_tooltip_text(button, tooltip);
    gobject::g_object_set_data(button.cast(), c"response".as_ptr(), response as isize as glib::gpointer);
    connect(button.cast(), c"clicked", on_page_button_clicked as *const (), (*d).dialog);
    append(row, button);
    button
}

/// # Safety
/// `app` is an AppData, `dialog` an AppDialog; main thread.
#[no_mangle]
pub unsafe extern "C" fn themes_page_new(app: *mut AppData, dialog: *mut c_void) -> *mut ThemesPage {
    let d = Box::into_raw(Box::new(ThemesPage {
        app,
        dialog,
        widget: null_mut(),
        list: null_mut(),
        edit_btn: null_mut(),
        delete_btn: null_mut(),
        themes: null_mut(),
        original_name: glib::g_strdup(themes_current_name()),
        original_fonts: font_choice_new(),
        fonts: font_choice_new(),
        family: [null_mut(); FONT_COUNT],
        size: [null_mut(); FONT_COUNT],
        updating: false,
        family_timer: 0,
        to_edit: null_mut(),
    }));
    load_user_fonts(&mut (*d).original_fonts);
    copy_fonts(&mut (*d).fonts, &(*d).original_fonts);
    // What is shown is the current theme with the user's fonts
    set_theme((*d).original_name, &(*d).fonts, null_mut());

    let b = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 8);
    (*d).widget = b;
    let dir = theme_store_user_dir();
    let hint_text = glib::g_strdup_printf(tr("Selecting a theme applies it at once; Apply keeps it, Cancel goes \
                                              back. Your themes are INI files in %s.").as_ptr(), dir);
    glib::g_free(dir.cast());
    let hint = message_label(hint_text);
    glib::g_free(hint_text.cast());
    gtk::gtk_widget_add_css_class(hint, c"dim-label".as_ptr());
    append(b, hint);

    let list = gtk::gtk_list_box_new();
    (*d).list = list.cast();
    gtk::gtk_widget_set_name(list, c"theme-list".as_ptr());
    gtk::gtk_list_box_set_selection_mode((*d).list, gtk::GTK_SELECTION_SINGLE);
    gtk::gtk_list_box_set_activate_on_single_click((*d).list, FALSE);
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_min_content_height(scroll.cast(), 150);
    gtk::gtk_scrolled_window_set_max_content_height(scroll.cast(), 300);
    gtk::gtk_scrolled_window_set_propagate_natural_height(scroll.cast(), TRUE);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), list);
    append(b, scroll);

    let buttons = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    page_button(d, buttons, tr_static("_Save As…"), THEMES_RESPONSE_SAVE_AS,
                tr_static("Save the current colours and fonts as a theme of yours"));
    page_button(d, buttons, tr_static("From _Image…"), THEMES_RESPONSE_FROM_IMAGE,
                tr_static("Create a theme of yours from the colours of an image (the selected one by default)"));
    (*d).edit_btn = page_button(d, buttons, tr_static("_Edit"), THEMES_RESPONSE_EDIT,
                                tr_static("Open the selected theme file in an editor tab: saving it applies it \
                                           (your themes only)"));
    (*d).delete_btn = page_button(d, buttons, tr_static("_Delete"), THEMES_RESPONSE_DELETE,
                                  tr_static("Delete the selected theme file (your themes only)"));
    gtk::gtk_widget_add_css_class((*d).delete_btn, c"destructive-action".as_ptr());
    append(b, buttons);

    let fonts_title = gtk::gtk_label_new(tr_static("Your fonts, over any theme"));
    gtk::gtk_widget_add_css_class(fonts_title, c"dialog-section".as_ptr());
    gtk::gtk_label_set_xalign(fonts_title.cast(), 0.0);
    gtk::gtk_widget_set_margin_top(fonts_title, 6);
    append(b, fonts_title);
    append(b, fonts_grid(d));

    connect(list.cast(), c"row-selected", on_row_selected as *const (), d.cast());
    connect(list.cast(), c"row-activated", on_row_activated as *const (), dialog);
    fill_list(d, (*d).original_name);
    update_font_fields(d);
    d
}

/// # Safety
/// `page` is a ThemesPage.
#[no_mangle]
pub unsafe extern "C" fn themes_page_widget(page: *mut ThemesPage) -> *mut Widget {
    (*page).widget
}

/// # Safety
/// `page` is a ThemesPage.
#[no_mangle]
pub unsafe extern "C" fn themes_page_focus(page: *mut ThemesPage) -> *mut Widget {
    let sel = gtk::gtk_list_box_get_selected_row((*page).list);
    if sel.is_null() {
        (*page).list.cast()
    } else {
        sel.cast()
    }
}

/// The new theme holds the fonts: no override needed
unsafe fn show_new_theme(d: *mut ThemesPage, name: *const c_char) {
    font_choice_clear(&mut (*d).fonts);
    fill_list(d, name);
    set_theme(name, &(*d).fonts, null_mut());
    update_font_fields(d);
}

unsafe fn save_as(d: *mut ThemesPage) {
    let app = (*d).app;
    let suggestion = glib::g_strdup_printf(tr("%s (mine)").as_ptr(), current_name());
    let name = prompt_name(app, suggestion);
    glib::g_free(suggestion.cast());
    let existing = theme_store_find((*d).themes.cast(), name);
    if !name.is_null() && !existing.is_null() && (*existing).path.is_null() {
        notice(app, tr_static("Theme Not Saved"), tr_static("A built-in theme has this name: choose another one."));
    } else if !name.is_null() {
        let udir = theme_store_user_dir();
        let mut error: *mut glib::GError = null_mut();
        let path = theme_store_save_current(udir, name, current_dark(), (&mut error as *mut *mut glib::GError).cast());
        glib::g_free(udir.cast());
        if path.is_null() {
            let msg = glib::g_strdup_printf(tr("The theme could not be saved: %s").as_ptr(), error_message(error));
            notice(app, tr_static("Theme Not Saved"), msg);
            glib::g_free(msg.cast());
            glib::g_clear_error(&mut error);
        } else {
            show_new_theme(d, name);
        }
        glib::g_free(path.cast());
    }
    glib::g_free(name.cast());
}

/// An image path and a theme name typed by the user (caller frees both);
/// None if cancelled or one is empty
unsafe fn prompt_image(app: *mut AppData) -> Option<(*mut c_char, *mut c_char)> {
    let row = tree_nav_selected(app);
    let selected = if !row.is_null() && !(*row).path.is_null() && is_image_file((*row).path) != FALSE {
        (*row).path as *const c_char
    } else {
        c"".as_ptr()
    };
    let dlg = dialog_new(tr_static("Theme from Image"), app,
                         &[(tr_static("_Cancel"), APP_RESPONSE_CANCEL), (tr_static("_Create"), APP_RESPONSE_OK)]);
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_OK);
    let b = padded_box(8);
    append(b, message_label(tr_static("Create a theme from the colours of the image file:")));
    let path_entry = entry_new(selected);
    append(b, path_entry);
    append(b, message_label(tr_static("Named:")));
    let base = glib::g_path_get_basename(if *selected != 0 { selected } else { c"Image".as_ptr() });
    let dot = libc::strrchr(base, b'.' as c_int);
    if !dot.is_null() && dot != base {
        *dot = 0;
    }
    let name_entry = entry_new(base);
    glib::g_free(base.cast());
    append(b, name_entry);
    append(app_dialog_get_content_area(dlg.cast()), b);
    let mut path = null_mut();
    let mut name = null_mut();
    if app_dialog_run(dlg.cast(), if *selected != 0 { name_entry } else { path_entry }) == APP_RESPONSE_OK {
        path = entry_text(path_entry);
        name = entry_text(name_entry);
    }
    app_dialog_destroy(dlg.cast());
    if path.is_null() || *path == 0 || *name == 0 {
        glib::g_free(path.cast());
        glib::g_free(name.cast());
        return None;
    }
    Some((path, name))
}

/// Colours of an image file (scaled down: the main colours are enough)
unsafe fn derive_from_file(path: *const c_char, theme: *mut ImageTheme) -> bool {
    let pix = pixbuf_from_file(path, 512);
    if pix.is_null() {
        return false;
    }
    let ok = pixbuf::gdk_pixbuf_get_bits_per_sample(pix) == 8
        && image_theme_derive(pixbuf::gdk_pixbuf_read_pixels(pix), pixbuf::gdk_pixbuf_get_width(pix),
                              pixbuf::gdk_pixbuf_get_height(pix), pixbuf::gdk_pixbuf_get_rowstride(pix),
                              pixbuf::gdk_pixbuf_get_n_channels(pix), theme)
            != FALSE;
    gobject::g_object_unref(pix.cast());
    ok
}

unsafe fn save_from_image(d: *mut ThemesPage) {
    let app = (*d).app;
    let Some((path, name)) = prompt_image(app) else {
        return;
    };
    let mut colors: ImageTheme = std::mem::zeroed();
    let existing = theme_store_find((*d).themes.cast(), name);
    if !existing.is_null() && (*existing).path.is_null() {
        notice(app, tr_static("Theme Not Created"), tr_static("A built-in theme has this name: choose another one."));
    } else if !derive_from_file(path, &mut colors) {
        let msg = glib::g_strdup_printf(tr("%s cannot be read as an image (or has no opaque pixel).").as_ptr(), path);
        notice(app, tr_static("Theme Not Created"), msg);
        glib::g_free(msg.cast());
    } else {
        // The current look with the image's colours, saved as a new theme
        for r in 0..PAL_COUNT {
            palette_set(r, colors.colors[r as usize].as_ptr().cast());
        }
        let udir = theme_store_user_dir();
        let mut error: *mut glib::GError = null_mut();
        let file = theme_store_save_current(udir, name, colors.dark, (&mut error as *mut *mut glib::GError).cast());
        glib::g_free(udir.cast());
        if file.is_null() {
            let msg = glib::g_strdup_printf(tr("The theme could not be saved: %s").as_ptr(), error_message(error));
            notice(app, tr_static("Theme Not Created"), msg);
            glib::g_free(msg.cast());
            glib::g_clear_error(&mut error);
            set_theme(current_name(), &(*d).fonts, null_mut());
        } else {
            show_new_theme(d, name);
        }
        themes_refresh(app, current_dark());
        glib::g_free(file.cast());
    }
    glib::g_free(path.cast());
    glib::g_free(name.cast());
}

/// # Safety
/// `page` is a ThemesPage, `close` writable.
#[no_mangle]
pub unsafe extern "C" fn themes_page_handle(page: *mut ThemesPage, response: c_int, close: *mut Gboolean) -> Gboolean {
    let d = page;
    *close = FALSE;
    flush_families(d);
    let t = selected_theme(d);
    match response {
        THEMES_RESPONSE_SAVE_AS => save_as(d),
        THEMES_RESPONSE_FROM_IMAGE => save_from_image(d),
        THEMES_RESPONSE_DELETE => {
            if !t.is_null() && !(*t).path.is_null() {
                let msg = glib::g_strdup_printf(tr("Delete the theme “%1$s” and its file %2$s?").as_ptr(), (*t).name,
                                                (*t).path);
                if confirm((*d).app, tr_static("Delete Theme"), msg, tr_static("_Delete")) {
                    g_remove((*t).path);
                    fill_list(d, THEME_DEFAULT_NAME.as_ptr());
                    on_row_selected((*d).list, gtk::gtk_list_box_get_selected_row((*d).list), d.cast());
                }
                glib::g_free(msg.cast());
            }
        }
        THEMES_RESPONSE_EDIT => {
            if !t.is_null() && !(*t).path.is_null() {
                glib::g_free((*d).to_edit.cast());
                (*d).to_edit = glib::g_strdup((*t).path);
                *close = TRUE;
            }
        }
        _ => return FALSE,
    }
    TRUE
}

/// # Safety
/// `page` is a ThemesPage.
#[no_mangle]
pub unsafe extern "C" fn themes_page_finish(page: *mut ThemesPage, keep: Gboolean) {
    flush_families(page);
    if keep != FALSE {
        save_choice(current_name());
        save_fonts(&(*page).fonts);
    } else if set_theme((*page).original_name, &(*page).original_fonts, null_mut()) {
        // Back to what was shown before
        themes_refresh((*page).app, current_dark());
    }
    gobject::g_signal_handlers_disconnect_matched((*page).list.cast(),
                                                  gobject::G_SIGNAL_MATCH_FUNC | gobject::G_SIGNAL_MATCH_DATA, 0, 0,
                                                  null_mut(), on_row_selected as *mut c_void, page.cast());
}

/// # Safety
/// `page` is NULL or a ThemesPage, not used after.
#[no_mangle]
pub unsafe extern "C" fn themes_page_free(page: *mut ThemesPage) {
    if page.is_null() {
        return;
    }
    let mut p = Box::from_raw(page);
    if p.family_timer != 0 {
        glib::g_source_remove(p.family_timer);
    }
    glib::g_ptr_array_free(p.themes, TRUE);
    font_choice_clear(&mut p.fonts);
    font_choice_clear(&mut p.original_fonts);
    glib::g_free(p.original_name.cast());
    if !p.to_edit.is_null() {
        let base = glib::g_path_get_basename(p.to_edit);
        editor_open_file(p.app, base, p.to_edit);
        glib::g_free(base.cast());
        glib::g_free(p.to_edit.cast());
    }
}
