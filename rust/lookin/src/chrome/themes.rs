//! Themes in the running application (chrome/themes.rs): switching,
//! zoom, the theme file edited in a tab, and the Appearance page of the
//! Preferences dialog. Theme files: theme_store.

use crate::core::app_events::{app_emit, APP_EVENT_FILES_CHANGED};
use crate::core::app_events::{APP_EVENT_GIT_STATUS_CHANGED, APP_EVENT_PREVIEW_STALE};
use crate::core::app_types::{AppData, EditorTab};
use crate::core::file_types::is_image_file;
use crate::editor::editor::editor_open_file;
use crate::editor::editor_modes::editor_modes_update_status;
use crate::explorer::tree_nav::tree_nav_selected_row;
use crate::gettext::{tr, tr_static_cstr};
use crate::glib::{printf_s, printf_strs};
use crate::media::image_utils::image_from_file;
use crate::theme::fonts::{fonts_family, fonts_mark_base, fonts_size, fonts_valid_family};
use crate::theme::fonts::{FONTS_MAX_SIZE, FONTS_MIN_SIZE, FONT_COUNT};
use crate::theme::icon_sets::icon_sets_use;
use crate::theme::image_theme::{image_theme_derive, ImageTheme};
use crate::theme::palette::PAL_COUNT;
use crate::theme::palette::{palette_color, palette_rgb, palette_set, PAL_ACCENT, PAL_BG_VIEW, PAL_BORDER_STRONG, PAL_FG_TEXT,
                            PAL_SYN_FUNCTION, PAL_SYN_KEYWORD, PAL_SYN_STRING};
use crate::theme::text_tags::text_tags_refresh_all;
#[cfg(have_gsv)]
use crate::theme::text_style::text_style_refresh_scheme;
use crate::theme::theme::theme_reload;
use crate::theme::theme_store::THEME_DEFAULT_NAME;
use crate::theme::theme_store::{
    font_choice_clear, theme_parse, theme_store_apply, theme_store_apply_fonts, theme_store_choice_path,
    theme_store_find, theme_store_icon_set, theme_store_list, theme_store_load_choice, theme_store_load_fonts,
    theme_store_save_choice, theme_store_save_current, theme_store_save_fonts, theme_store_user_dir, FontChoice,
    Theme,
};
#[cfg(have_vte)]
use crate::terminal::terminal::terminal_refresh_theme;
use crate::widgets::dialog::{self as app_dialog, AppDialog};
use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_CLOSE, APP_RESPONSE_OK};
use crate::widgets::minimap::{minimap_viewer_cache_clear, view_cache_clear};
use gtk4 as gtk;
use gtk4::glib::{self, translate::from_glib_borrow};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ffi::{c_int, CStr, CString};
use std::rc::Rc;

/// Colours shown for each theme in the list: bg_view, fg_text, accent,
/// syn_keyword, syn_string, syn_function
const SWATCHES: [c_int; 6] = [PAL_BG_VIEW as c_int, PAL_FG_TEXT as c_int, PAL_ACCENT as c_int, PAL_SYN_KEYWORD as c_int,
                               PAL_SYN_STRING as c_int, PAL_SYN_FUNCTION as c_int];

pub const THEMES_RESPONSE_SAVE_AS: c_int = 1;
pub const THEMES_RESPONSE_EDIT: c_int = 2;
pub const THEMES_RESPONSE_DELETE: c_int = 3;
pub const THEMES_RESPONSE_FROM_IMAGE: c_int = 4;

/// The theme shown: name, interface kind, file (user themes) and its
/// modification time, and its own fonts (before the user's)
struct Current {
    name: Option<CString>,
    dark: bool,
    path: Option<CString>,
    mtime: i64,
    family: [String; FONT_COUNT],
    size: [c_int; FONT_COUNT],
}

thread_local! {
    static CURRENT: RefCell<Current> = const {
        RefCell::new(Current {
            name: None,
            dark: true,
            path: None,
            mtime: -1,
            family: [String::new(), String::new()],
            size: [0, 0],
        })
    };
    /// The message of a theme file that could not be applied, shown from
    /// an idle once the save is over
    static THEME_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn s(text: &'static CStr) -> &'static str {
    text.to_str().unwrap_or_default()
}

fn current_name() -> CString {
    themes_current_name_c()
}

fn current_dark() -> bool {
    CURRENT.with_borrow(|c| c.dark)
}

fn current_path() -> Option<CString> {
    CURRENT.with_borrow(|c| c.path.clone())
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// The application's window (None without one)
fn app_window(app: *mut AppData) -> Option<gtk::Window> {
    // SAFETY: NULL or the application
    let a = unsafe { app.as_ref() }?;
    if a.window.is_null() {
        return None;
    }
    // SAFETY: the main window, alive with the application (borrowed, then referenced)
    Some((*unsafe { from_glib_borrow::<_, gtk::Window>(a.window.cast()) }).clone())
}

fn emit(app: *mut AppData, event: c_int) {
    // SAFETY: NULL or the application
    unsafe { app_emit(app, event) };
}

/// g_printerr() of a text
fn printerr(text: &str) {
    glib::g_printerr!("{}", text);
}

/// Modification time of a file, -1 without one
fn file_mtime(path: Option<&CStr>) -> i64 {
    let Some(path) = path else { return -1 };
    std::fs::metadata(crate::glib::path_from_bytes(path.to_bytes()))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(-1, |d| d.as_secs() as i64)
}

fn themes_current_name_c() -> CString {
    if let Some(name) = CURRENT.with_borrow(|c| c.name.clone()) {
        return name;
    }
    let name = crate::glib::cstring(&theme_store_load_choice(Some(&theme_store_choice_path())));
    CURRENT.with_borrow_mut(|c| c.name = Some(name.clone()));
    name
}

/// The name of the theme shown (the one remembered at first)
pub fn themes_current_name() -> String {
    current_name().to_string_lossy().into_owned()
}

fn load_user_fonts(fonts: &mut FontChoice) {
    theme_store_load_fonts(Some(&theme_store_choice_path()), fonts);
}

fn list_themes() -> Vec<Theme> {
    theme_store_list(Some(&theme_store_user_dir()), None)
}

/// Palette and fonts of a theme with the user's fonts over it; no redraw
fn set_theme(name: &[u8], fonts: &FontChoice) -> Result<(), glib::Error> {
    let themes = list_themes();
    let dark = theme_store_apply(&themes, name)?;
    let t = theme_store_find(&themes, name);
    let path = t.and_then(|t| t.path.clone());
    let mtime = file_mtime(path.as_deref());
    let family: [String; FONT_COUNT] = std::array::from_fn(|r| fonts_family(r as c_int));
    let size: [c_int; FONT_COUNT] = std::array::from_fn(|r| fonts_size(r as c_int));
    CURRENT.with_borrow_mut(|c| {
        c.name = Some(crate::glib::cstring(name));
        c.dark = dark;
        c.path = path;
        c.mtime = mtime;
        c.family = family;
        c.size = size;
    });
    fonts_mark_base();
    theme_store_apply_fonts(fonts);
    Ok(())
}

/// Every widget redrawn: drawing areas (gutters, minimaps, workspace
/// thumbnails) read the palette when they draw
fn queue_draw_tree(widget: &gtk::Widget) {
    widget.queue_draw();
    let mut child = widget.first_child();
    while let Some(c) = child {
        queue_draw_tree(&c);
        child = c.next_sibling();
    }
}

/// Editor tabs of every workspace: minimap caches cleared, status (zoom) updated
fn refresh_editor_tabs(app: *mut AppData) {
    let mut seen: HashSet<*mut EditorTab> = HashSet::new();
    // SAFETY: the application; its editor lists hold EditorTabs alive
    // while it runs, their minimaps are widgets or NULL
    unsafe {
        minimap_viewer_cache_clear(app);
        for w in -1..(*app).num_workspaces {
            let editors = if w < 0 { (*app).editors } else { (*app).workspaces[w as usize].editors };
            let mut l = editors;
            while !l.is_null() {
                let tab = (*l).data.cast::<EditorTab>();
                if !tab.is_null() && seen.insert(tab) {
                    if !(*tab).minimap.is_null() {
                        view_cache_clear(&*from_glib_borrow::<_, gtk::Widget>((*tab).minimap));
                    }
                    editor_modes_update_status(tab);
                }
                l = (*l).next;
            }
        }
    }
}

/// The whole look again after a theme change (`app` NULL: no widget of
/// the application)
pub fn themes_refresh(app: *mut AppData, dark: bool) {
    let icons = theme_store_icon_set();
    icon_sets_use(icons.as_ref().map(|s| s.to_bytes()));
    if let Some(settings) = gtk::Settings::default() {
        settings.set_gtk_application_prefer_dark_theme(dark);
    }
    theme_reload();
    text_tags_refresh_all();
    #[cfg(have_gsv)]
    text_style_refresh_scheme(dark as c_int);
    #[cfg(have_vte)]
    terminal_refresh_theme();
    if app.is_null() {
        return;
    }
    refresh_editor_tabs(app);
    if let Some(window) = app_window(app) {
        queue_draw_tree(window.upcast_ref());
    }
    // Rows and previews written with colours: rebuilt
    emit(app, APP_EVENT_GIT_STATUS_CHANGED);
    emit(app, APP_EVENT_FILES_CHANGED);
    emit(app, APP_EVENT_PREVIEW_STALE);
}

fn save_choice(name: &[u8]) {
    if let Err(e) = theme_store_save_choice(&theme_store_choice_path(), name) {
        printerr(&format!("[ Theme choice not saved: {} ]\n", e.message()));
    }
}

fn save_fonts(fonts: &FontChoice) {
    if let Err(e) = theme_store_save_fonts(&theme_store_choice_path(), fonts) {
        printerr(&format!("[ Fonts not saved: {} ]\n", e.message()));
    }
}

/// Apply the theme name (remember: saved as the choice); an error when
/// it is missing or broken, nothing changed then
pub fn themes_apply(app: *mut AppData, name: &[u8], remember: bool) -> Result<(), glib::Error> {
    let mut fonts = FontChoice::default();
    load_user_fonts(&mut fonts);
    set_theme(name, &fonts)?;
    themes_refresh(app, current_dark());
    if remember {
        save_choice(name);
    }
    Ok(())
}

/// Font sizes one step up or down (0: the theme's), saved
pub fn themes_zoom(app: *mut AppData, delta: c_int) {
    let mut fonts = FontChoice::default();
    load_user_fonts(&mut fonts);
    for r in 0..FONT_COUNT {
        fonts.size[r] = if delta == 0 {
            0
        } else {
            (fonts_size(r as c_int) + delta).clamp(FONTS_MIN_SIZE, FONTS_MAX_SIZE)
        };
    }
    save_fonts(&fonts);
    if set_theme(current_name().to_bytes(), &fonts).is_ok() {
        themes_refresh(app, current_dark());
    }
}

// ---------------------------------------------------------------------------
// Small dialogs
// ---------------------------------------------------------------------------

fn padded_box(spacing: i32) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, spacing);
    b.set_margin_top(14);
    b.set_margin_bottom(14);
    b.set_margin_start(16);
    b.set_margin_end(16);
    b
}

fn message_label(message: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(message));
    label.set_wrap(true);
    label.set_max_width_chars(56);
    label.set_xalign(0.0);
    label
}

/// An AppDialog with the title and the buttons (label, response)
fn dialog_new(title: &str, app: *mut AppData, buttons: &[(&str, c_int)]) -> AppDialog {
    let window = app_window(app);
    let dlg = AppDialog::new(Some(title), window.as_ref());
    for &(label, response) in buttons {
        dlg.add_button(label, response);
    }
    dlg
}

fn notice(app: *mut AppData, title: &str, message: &str) {
    let dlg = dialog_new(title, app, &[(s(tr_static_cstr("_Close")), APP_RESPONSE_CLOSE)]);
    let b = padded_box(0);
    b.append(&message_label(message));
    dlg.content_area().append(&b);
    dlg.set_default_response(APP_RESPONSE_CLOSE);
    dlg.run(None::<&gtk::Widget>);
    dlg.destroy();
}

fn confirm(app: *mut AppData, title: &str, message: &str, ok_label: &str) -> bool {
    let dlg = dialog_new(title, app, &[(s(tr_static_cstr("_Cancel")), APP_RESPONSE_CANCEL)]);
    let ok = dlg.add_button(ok_label, APP_RESPONSE_OK);
    ok.add_css_class("destructive-action");
    let b = padded_box(0);
    b.append(&message_label(message));
    dlg.content_area().append(&b);
    dlg.set_default_response(APP_RESPONSE_CANCEL);
    let resp = dlg.run(dlg.widget_for_response(APP_RESPONSE_CANCEL).as_ref());
    dlg.destroy();
    resp == APP_RESPONSE_OK
}

fn entry_new(text: &str) -> gtk::Entry {
    let entry = gtk::Entry::new();
    entry.set_text(text);
    entry.set_activates_default(true);
    entry
}

/// The stripped text of an entry
fn entry_text(entry: &impl IsA<gtk::Editable>) -> String {
    lossy(crate::glib::strip(entry.text().as_bytes()))
}

/// A name typed by the user, None if cancelled or empty
fn prompt_name(app: *mut AppData, initial: &str) -> Option<String> {
    let dlg = dialog_new(s(tr_static_cstr("Save Theme As")), app,
                         &[(s(tr_static_cstr("_Cancel")), APP_RESPONSE_CANCEL), (s(tr_static_cstr("_Save")), APP_RESPONSE_OK)]);
    dlg.set_default_response(APP_RESPONSE_OK);
    let b = padded_box(8);
    b.append(&message_label(s(tr_static_cstr("Save the current colours and fonts as a theme named:"))));
    let entry = entry_new(initial);
    b.append(&entry);
    dlg.content_area().append(&b);
    let mut name = None;
    if dlg.run(Some(&entry)) == APP_RESPONSE_OK {
        name = Some(entry_text(&entry)).filter(|n| !n.is_empty());
    }
    dlg.destroy();
    name
}

// ---------------------------------------------------------------------------
// Theme file edited in a tab
// ---------------------------------------------------------------------------

fn show_theme_error(app: *mut AppData) {
    let message = THEME_ERROR.take();
    let Some(window) = app_window(app) else { return };
    if let Some(message) = message {
        if !app_dialog::is_open(&window) {
            notice(app, s(tr_static_cstr("Theme Not Applied")), &message);
        }
    }
}

/// APP_EVENT_FILES_CHANGED: the theme shown applied again when its file
/// changed, or its error shown
///
/// The event handler's C signature; `app` is the application.
pub extern "C" fn themes_on_files_changed(app: *mut AppData) {
    let Some(path) = current_path() else { return };
    if file_mtime(Some(&path)) == CURRENT.with_borrow(|c| c.mtime) {
        return;
    }
    let mtime = file_mtime(Some(&path));
    CURRENT.with_borrow_mut(|c| c.mtime = mtime);
    let read = glib::file_get_contents(crate::glib::path_from_bytes(path.to_bytes()))
        .and_then(|text| theme_parse(&text, Some(path.to_bytes())));
    // The file may rename its theme
    let error = match read {
        Ok(t) => match themes_apply(app, t.name.to_bytes(), true) {
            Ok(()) => return,
            Err(e) => e,
        },
        Err(e) => e,
    };
    // Shown once the save is over (the path read again: a failed apply keeps it)
    let path = current_path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    THEME_ERROR.replace(Some(format!("{path}\n\n{}", error.message())));
    glib::idle_add_local_once(move || show_theme_error(app));
}

// ---------------------------------------------------------------------------
// The Appearance page of the Preferences dialog
// ---------------------------------------------------------------------------

struct PageState {
    themes: Vec<Theme>,
    original_name: CString, // restored by Cancel
    original_fonts: FontChoice,
    fonts: FontChoice, // the user's fonts being edited
    family_timer: Option<glib::SourceId>,
    to_edit: Option<CString>, // theme file opened in a tab once the dialog is gone
}

struct Page {
    app: *mut AppData,
    widget: gtk::Box,
    list: gtk::ListBox,
    edit_btn: gtk::Button,
    delete_btn: gtk::Button,
    family: [gtk::Entry; FONT_COUNT],
    size: [gtk::SpinButton; FONT_COUNT],
    updating: Cell<bool>, // filling widgets: no live preview
    row_selected: RefCell<Option<glib::SignalHandlerId>>,
    st: RefCell<PageState>,
}

/// The Appearance page: themes listed (selecting one applies it), the
/// theme buttons and the user's fonts
pub struct ThemesPage(Rc<Page>);

fn ellipsized_label(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label
}

fn swatch(spec: String) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::new();
    area.set_content_width(14);
    area.set_content_height(14);
    area.set_draw_func(move |_, cr, width, height| {
        let Ok(color) = gtk::gdk::RGBA::parse(spec.as_str()) else { return };
        cr.set_source_rgba(color.red() as f64, color.green() as f64, color.blue() as f64, color.alpha() as f64);
        cr.rectangle(0.5, 0.5, (width - 1) as f64, (height - 1) as f64);
        let _ = cr.fill_preserve();
        let (r, g, b) = palette_rgb(PAL_BORDER_STRONG as c_int);
        cr.set_source_rgb(r, g, b);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
    });
    area
}

fn theme_row(themes: &[Theme], t: &Theme, in_use: bool) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);

    // Its colours, read by applying it (the caller restores the current theme)
    let swatches = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    swatches.set_valign(gtk::Align::Center);
    let dark = theme_store_apply(themes, t.name.to_bytes()).unwrap_or(true);
    for role in SWATCHES {
        swatches.append(&swatch(palette_color(role).as_str().to_owned()));
    }
    row.append(&swatches);

    let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let name = ellipsized_label(&t.name.to_string_lossy());
    name.add_css_class("layout-name");
    let origin = match &t.path {
        None => s(tr_static_cstr("built-in")).to_owned(),
        Some(p) => lossy(&printf_s(&tr("your theme, %s"), crate::glib::basename(p.to_bytes()))),
    };
    let kind = if dark { s(tr_static_cstr("Dark")) } else { s(tr_static_cstr("Light")) };
    let use_text = if in_use { s(tr_static_cstr(" · in use")) } else { "" };
    let summary = ellipsized_label(&format!("{kind} · {origin}{use_text}"));
    summary.add_css_class("dim-label");
    summary.add_css_class("layout-summary");
    text.append(&name);
    text.append(&summary);
    row.append(&text);
    row
}

/// The name of the theme of a row (rows follow the theme list)
fn row_name(p: &Page, row: Option<&gtk::ListBoxRow>) -> Option<CString> {
    let row = row?;
    let index = usize::try_from(row.index()).ok()?;
    p.st.borrow().themes.get(index).map(|t| t.name.clone())
}

/// The name and file of the theme selected (None: a built-in theme)
fn selected_theme(p: &Page) -> Option<(CString, Option<CString>)> {
    let name = row_name(p, p.list.selected_row().as_ref())?;
    let st = p.st.borrow();
    theme_store_find(&st.themes, name.to_bytes()).map(|t| (t.name.clone(), t.path.clone()))
}

/// Edit and Delete act on the user's theme files only
fn update_buttons(p: &Page) {
    let user = selected_theme(p).is_some_and(|(_, path)| path.is_some());
    p.edit_btn.set_sensitive(user);
    p.delete_btn.set_sensitive(user);
}

/// Font fields: the user's family (the theme's as placeholder) and the size
fn update_font_fields(p: &Page) {
    p.updating.set(true);
    let fonts = p.st.borrow().fonts.clone();
    let theme_family = CURRENT.with_borrow(|c| c.family.clone());
    for r in 0..FONT_COUNT {
        let family = fonts.family[r].as_deref().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        p.family[r].set_text(&family);
        p.family[r].set_placeholder_text(Some(&theme_family[r]));
        p.family[r].remove_css_class("error");
        p.size[r].set_value(fonts_size(r as c_int) as f64);
    }
    p.updating.set(false);
}

fn user_fonts(p: &Page) -> FontChoice {
    p.st.borrow().fonts.clone()
}

/// Reload the theme list and select name (the first theme if missing)
fn fill_list(p: &Page, select: &[u8]) {
    let themes = list_themes();
    p.updating.set(true);
    while let Some(row) = p.list.row_at_index(0) {
        p.list.remove(&row);
    }
    let original = p.st.borrow().original_name.clone();
    let mut index = 0;
    for (i, t) in themes.iter().enumerate() {
        let in_use = t.name == original;
        p.list.append(&theme_row(&themes, t, in_use));
        if t.name.to_bytes() == select {
            index = i as i32;
        }
    }
    p.st.borrow_mut().themes = themes;
    // The swatches applied each theme: back to the one shown
    let _ = set_theme(current_name().to_bytes(), &user_fonts(p));
    p.list.select_row(p.list.row_at_index(index).as_ref());
    p.updating.set(false);
    update_buttons(p);
}

/// Live preview: selecting a theme applies it
fn on_row_selected(p: &Page, row: Option<&gtk::ListBoxRow>) {
    if p.updating.get() || row.is_none() {
        return;
    }
    if let Some(name) = row_name(p, row) {
        if name != current_name() && set_theme(name.to_bytes(), &user_fonts(p)).is_ok() {
            themes_refresh(p.app, current_dark());
        }
    }
    update_font_fields(p);
    update_buttons(p);
}

fn apply_fonts_live(p: &Page) {
    if set_theme(current_name().to_bytes(), &user_fonts(p)).is_ok() {
        themes_refresh(p.app, current_dark());
    }
}

fn on_size_changed(p: &Page, r: usize) {
    if p.updating.get() {
        return;
    }
    let size = p.size[r].value_as_int();
    let base = CURRENT.with_borrow(|c| c.size[r]);
    p.st.borrow_mut().fonts.size[r] = if size == base { 0 } else { size };
    apply_fonts_live(p);
}

/// Families are applied once the typing pauses
fn apply_families(p: &Page) {
    let mut valid = true;
    for r in 0..FONT_COUNT {
        let text = entry_text(&p.family[r]);
        if text.is_empty() {
            p.st.borrow_mut().fonts.family[r] = None;
            p.family[r].remove_css_class("error");
        } else if fonts_valid_family(text.as_bytes()) {
            p.st.borrow_mut().fonts.family[r] = Some(crate::glib::cstring(text.as_bytes()));
            p.family[r].remove_css_class("error");
        } else {
            p.family[r].add_css_class("error");
            valid = false;
        }
    }
    if valid {
        apply_fonts_live(p);
    }
}

/// A family being typed is applied before any button acts
fn flush_families(p: &Page) {
    let timer = p.st.borrow_mut().family_timer.take();
    if let Some(id) = timer {
        id.remove();
        apply_families(p);
    }
}

fn on_family_changed(page: &Rc<Page>) {
    if page.updating.get() {
        return;
    }
    let old = page.st.borrow_mut().family_timer.take();
    if let Some(id) = old {
        id.remove();
    }
    let weak = Rc::downgrade(page);
    let id = glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
        if let Some(p) = weak.upgrade() {
            // Fired: the source is gone
            drop(p.st.borrow_mut().family_timer.take());
            apply_families(&p);
        }
    });
    page.st.borrow_mut().family_timer = Some(id);
}

fn fonts_grid() -> (gtk::Grid, [gtk::Entry; FONT_COUNT], [gtk::SpinButton; FONT_COUNT]) {
    let grid = gtk::Grid::new();
    grid.set_row_spacing(6);
    grid.set_column_spacing(8);
    let family: [gtk::Entry; FONT_COUNT] = std::array::from_fn(|_| gtk::Entry::new());
    let size: [gtk::SpinButton; FONT_COUNT] =
        std::array::from_fn(|_| gtk::SpinButton::with_range(FONTS_MIN_SIZE as f64, FONTS_MAX_SIZE as f64, 1.0));
    for r in 0..FONT_COUNT {
        let (label_text, tip) = match r {
            0 => (s(tr_static_cstr("Interface")),
                  s(tr_static_cstr("Interface and documents: font names separated by commas (empty: the theme's)"))),
            _ => (s(tr_static_cstr("Code")),
                  s(tr_static_cstr("Files, code and terminals: font names separated by commas (empty: the theme's)"))),
        };
        let label = gtk::Label::new(Some(label_text));
        label.set_xalign(0.0);
        family[r].set_hexpand(true);
        family[r].set_tooltip_text(Some(tip));
        size[r].set_tooltip_text(Some(s(tr_static_cstr("Size in pixels (Ctrl+= / Ctrl+- / Ctrl+0)"))));
        grid.attach(&label, 0, r as i32, 1, 1);
        grid.attach(&family[r], 1, r as i32, 1, 1);
        grid.attach(&size[r], 2, r as i32, 1, 1);
    }
    (grid, family, size)
}

/// The page buttons report their response on the dialog, handled by
/// ThemesPage::handle() once the dialog's run returns
fn page_button(dialog: &AppDialog, row: &gtk::Box, label: &str, response: c_int, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::with_mnemonic(label);
    button.set_tooltip_text(Some(tooltip));
    button.connect_clicked(glib::clone!(#[weak] dialog, move |_| dialog.response(response)));
    row.append(&button);
    button
}

impl ThemesPage {
    /// The page of dialog (`app` the application)
    pub fn new(app: *mut AppData, dialog: &AppDialog) -> ThemesPage {
        let original_name = current_name();
        let mut original_fonts = FontChoice::default();
        load_user_fonts(&mut original_fonts);
        // What is shown is the current theme with the user's fonts
        let _ = set_theme(original_name.to_bytes(), &original_fonts);

        let b = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let dir = theme_store_user_dir();
        let hint = message_label(&lossy(&printf_s(&tr("Selecting a theme applies it at once; Apply keeps it, Cancel goes back. Your themes are INI files in %s."), &dir)));
        hint.add_css_class("dim-label");
        b.append(&hint);

        let list = gtk::ListBox::new();
        list.set_widget_name("theme-list");
        list.set_selection_mode(gtk::SelectionMode::Single);
        list.set_activate_on_single_click(false);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_min_content_height(150);
        scroll.set_max_content_height(300);
        scroll.set_propagate_natural_height(true);
        scroll.set_child(Some(&list));
        b.append(&scroll);

        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        page_button(dialog, &buttons, s(tr_static_cstr("_Save As…")), THEMES_RESPONSE_SAVE_AS,
                    s(tr_static_cstr("Save the current colours and fonts as a theme of yours")));
        page_button(dialog, &buttons, s(tr_static_cstr("From _Image…")), THEMES_RESPONSE_FROM_IMAGE,
                    s(tr_static_cstr("Create a theme of yours from the colours of an image (the selected one by default)")));
        let edit_btn = page_button(dialog, &buttons, s(tr_static_cstr("_Edit")), THEMES_RESPONSE_EDIT,
                                   s(tr_static_cstr("Open the selected theme file in an editor tab: saving it applies it (your themes only)")));
        let delete_btn = page_button(dialog, &buttons, s(tr_static_cstr("_Delete")), THEMES_RESPONSE_DELETE,
                                     s(tr_static_cstr("Delete the selected theme file (your themes only)")));
        delete_btn.add_css_class("destructive-action");
        b.append(&buttons);

        let fonts_title = gtk::Label::new(Some(s(tr_static_cstr("Your fonts, over any theme"))));
        fonts_title.add_css_class("dialog-section");
        fonts_title.set_xalign(0.0);
        fonts_title.set_margin_top(6);
        b.append(&fonts_title);
        let (grid, family, size) = fonts_grid();
        b.append(&grid);

        let page = Rc::new(Page {
            app,
            widget: b,
            list: list.clone(),
            edit_btn,
            delete_btn,
            family,
            size,
            updating: Cell::new(false),
            row_selected: RefCell::new(None),
            st: RefCell::new(PageState {
                themes: Vec::new(),
                original_name: original_name.clone(),
                fonts: original_fonts.clone(),
                original_fonts,
                family_timer: None,
                to_edit: None,
            }),
        });
        for r in 0..FONT_COUNT {
            page.family[r].connect_changed(glib::clone!(#[weak] page, move |_| on_family_changed(&page)));
            page.size[r].connect_value_changed(glib::clone!(#[weak] page, move |_| on_size_changed(&page, r)));
        }
        let id = list.connect_row_selected(glib::clone!(#[weak] page, move |_, row| on_row_selected(&page, row)));
        page.row_selected.replace(Some(id));
        list.connect_row_activated(glib::clone!(#[weak] dialog, move |_, _| dialog.response(APP_RESPONSE_OK)));
        fill_list(&page, original_name.to_bytes());
        update_font_fields(&page);
        ThemesPage(page)
    }

    /// The page's widget, put in the dialog by the caller
    pub fn widget(&self) -> gtk::Widget {
        self.0.widget.clone().upcast()
    }

    /// The widget to focus: the selected row, or the list
    pub fn focus(&self) -> gtk::Widget {
        match self.0.list.selected_row() {
            Some(row) => row.upcast(),
            None => self.0.list.clone().upcast(),
        }
    }

    /// Act on a response of the dialog: None when it is not one of the
    /// page's, else whether the dialog closes (keeping the changes)
    pub fn handle(&self, response: c_int) -> Option<bool> {
        let p = &*self.0;
        flush_families(p);
        let t = selected_theme(p);
        let user_file = t.and_then(|(name, path)| path.map(|p| (name, p)));
        let mut close = false;
        match response {
            THEMES_RESPONSE_SAVE_AS => save_as(p),
            THEMES_RESPONSE_FROM_IMAGE => save_from_image(p),
            THEMES_RESPONSE_DELETE => {
                if let Some((name, path)) = &user_file {
                    let msg = printf_strs(&tr("Delete the theme “%1$s” and its file %2$s?"),
                                          &[name.to_bytes(), path.to_bytes()]);
                    if confirm(p.app, s(tr_static_cstr("Delete Theme")), &lossy(&msg), s(tr_static_cstr("_Delete"))) {
                        let _ = std::fs::remove_file(crate::glib::path_from_bytes(path.to_bytes()));
                        fill_list(p, THEME_DEFAULT_NAME.to_bytes());
                        on_row_selected(p, p.list.selected_row().as_ref());
                    }
                }
            }
            THEMES_RESPONSE_EDIT => {
                if let Some((_, path)) = user_file {
                    p.st.borrow_mut().to_edit = Some(path);
                    close = true;
                }
            }
            _ => return None,
        }
        Some(close)
    }

    /// The dialog answered: keep saves the theme and fonts shown, else the
    /// look before comes back
    pub fn finish(&self, keep: bool) {
        let p = &*self.0;
        flush_families(p);
        if keep {
            save_choice(current_name().to_bytes());
            save_fonts(&user_fonts(p));
        } else {
            let (name, fonts) = {
                let st = p.st.borrow();
                (st.original_name.clone(), st.original_fonts.clone())
            };
            if set_theme(name.to_bytes(), &fonts).is_ok() {
                // Back to what was shown before
                themes_refresh(p.app, current_dark());
            }
        }
        if let Some(id) = p.row_selected.take() {
            p.list.disconnect(id);
        }
    }

    /// Once the dialog is gone: the theme file to edit opened in a tab
    pub fn free(self) {
        let p = &*self.0;
        let (timer, to_edit) = {
            let mut st = p.st.borrow_mut();
            (st.family_timer.take(), st.to_edit.take())
        };
        if let Some(id) = timer {
            id.remove();
        }
        if let Some(path) = to_edit {
            let base = crate::glib::cstring(crate::glib::basename(path.to_bytes()));
            // SAFETY: the application; C strings
            unsafe { editor_open_file(p.app, base.as_ptr(), path.as_ptr()) };
        }
    }
}

/// The new theme holds the fonts: no override needed
fn show_new_theme(p: &Page, name: &[u8]) {
    font_choice_clear(&mut p.st.borrow_mut().fonts);
    fill_list(p, name);
    let _ = set_theme(name, &user_fonts(p));
    update_font_fields(p);
}

fn builtin_name(p: &Page, name: &[u8]) -> bool {
    theme_store_find(&p.st.borrow().themes, name).is_some_and(|t| t.path.is_none())
}

fn save_as(p: &Page) {
    let app = p.app;
    let suggestion = lossy(&printf_s(&tr("%s (mine)"), current_name().to_bytes()));
    let Some(name) = prompt_name(app, &suggestion) else { return };
    if builtin_name(p, name.as_bytes()) {
        notice(app, s(tr_static_cstr("Theme Not Saved")), s(tr_static_cstr("A built-in theme has this name: choose another one.")));
        return;
    }
    match theme_store_save_current(&theme_store_user_dir(), name.as_bytes(), current_dark()) {
        Err(e) => {
            let msg = printf_s(&tr("The theme could not be saved: %s"), e.message().as_bytes());
            notice(app, s(tr_static_cstr("Theme Not Saved")), &lossy(&msg));
        }
        Ok(_) => show_new_theme(p, name.as_bytes()),
    }
}

/// An image path and a theme name typed by the user; None if cancelled
/// or one is empty
fn prompt_image(app: *mut AppData) -> Option<(String, String)> {
    let selected = tree_nav_selected_row(app)
        .map(|r| r.path_bytes())
        .filter(|p| !p.is_empty() && is_image_file(p))
        .unwrap_or_default();
    let dlg = dialog_new(s(tr_static_cstr("Theme from Image")), app,
                         &[(s(tr_static_cstr("_Cancel")), APP_RESPONSE_CANCEL), (s(tr_static_cstr("_Create")), APP_RESPONSE_OK)]);
    dlg.set_default_response(APP_RESPONSE_OK);
    let b = padded_box(8);
    b.append(&message_label(s(tr_static_cstr("Create a theme from the colours of the image file:"))));
    let path_entry = entry_new(&lossy(&selected));
    b.append(&path_entry);
    b.append(&message_label(s(tr_static_cstr("Named:"))));
    let base = crate::glib::basename(if selected.is_empty() { b"Image" } else { &selected });
    let base = match base.iter().rposition(|&c| c == b'.') {
        Some(dot) if dot > 0 => &base[..dot],
        _ => base,
    };
    let name_entry = entry_new(&lossy(base));
    b.append(&name_entry);
    dlg.content_area().append(&b);
    let focus = if selected.is_empty() { &path_entry } else { &name_entry };
    let mut answer = None;
    if dlg.run(Some(focus)) == APP_RESPONSE_OK {
        answer = Some((entry_text(&path_entry), entry_text(&name_entry)));
    }
    dlg.destroy();
    answer.filter(|(path, name)| !path.is_empty() && !name.is_empty())
}

/// Colours of an image file (scaled down: the main colours are enough)
fn derive_from_file(path: &str) -> Option<ImageTheme> {
    let pix = image_from_file(path.as_bytes(), 512)?;
    if pix.bits_per_sample() != 8 {
        return None;
    }
    let pixels = pix.read_pixel_bytes();
    image_theme_derive(&pixels, pix.width(), pix.height(), pix.rowstride(), pix.n_channels())
}

fn save_from_image(p: &Page) {
    let app = p.app;
    let Some((path, name)) = prompt_image(app) else { return };
    let builtin = builtin_name(p, name.as_bytes());
    let colors = if builtin { None } else { derive_from_file(&path) };
    if builtin {
        notice(app, s(tr_static_cstr("Theme Not Created")), s(tr_static_cstr("A built-in theme has this name: choose another one.")));
    } else if let Some(colors) = colors {
        // The current look with the image's colours, saved as a new theme
        for r in 0..PAL_COUNT {
            palette_set(r, colors.color(r as usize).as_bytes());
        }
        match theme_store_save_current(&theme_store_user_dir(), name.as_bytes(), colors.dark) {
            Err(e) => {
                let msg = printf_s(&tr("The theme could not be saved: %s"), e.message().as_bytes());
                notice(app, s(tr_static_cstr("Theme Not Created")), &lossy(&msg));
                let _ = set_theme(current_name().to_bytes(), &user_fonts(p));
            }
            Ok(_) => show_new_theme(p, name.as_bytes()),
        }
        themes_refresh(app, current_dark());
    } else {
        let msg = printf_s(&tr("%s cannot be read as an image (or has no opaque pixel)."), path.as_bytes());
        notice(app, s(tr_static_cstr("Theme Not Created")), &lossy(&msg));
    }
}
