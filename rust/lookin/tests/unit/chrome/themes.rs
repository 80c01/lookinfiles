//! themes: a theme applied (remembered or not, a missing one), the zoom
//! keys, themes_refresh(), the current theme's file edited (applied again,
//! renamed, broken: the error dialog), and the Appearance page: its rows
//! and summaries, the live preview of a selection, Edit / Delete only for
//! the user's themes, the sizes and families of the fonts, Save As, From
//! Image, Delete, Edit (the file opened once the page is freed), Cancel
//! bringing the look back. theme_store, palette, fonts and the dialogs are
//! the real ones; the files opened go through the editor's open hook.
//! Needs a display: skipped without one.

use crate::support::app::{app_new, spin, text_view};
use crate::support::display::no_display;
use crate::support::gui::{all_of, ancestor, click, find, has_class, label_text, nth, prop, sensitive, visible};
use crate::support::{poll, set_mtime, setenv, tmp_dir, Suite};
use gtk4::gdk_pixbuf::{Colorspace, Pixbuf};
use gtk4::prelude::*;
use gtk4::{glib, Button, Entry, Label, ListBox, ListBoxRow, SpinButton, Widget, Window};
use lookin::chrome::themes::*;
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::*;
use lookin::core::app_types::App;
use lookin::editor::editor::editor_set_open_hook;
use lookin::theme::fonts::FontRole;
use lookin::theme::fonts::{fonts_family, fonts_size, FONTS_MAX_SIZE};
use lookin::theme::palette::{palette_color, PAL_BG_VIEW};
use lookin::theme::theme_store::{theme_store_choice_path, theme_store_list, theme_store_user_dir};
use lookin::widgets::dialog::{
    window_overlay_new, AppDialog, APP_RESPONSE_CANCEL, APP_RESPONSE_CLOSE, APP_RESPONSE_OK,
};
use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "themes",
    display: true,
    cases: &[
        ("apply", apply),
        ("zoom", zoom),
        ("file_edited", file_edited),
        ("page", page_case),
        ("page_fonts", page_fonts),
        ("page_actions", page_actions),
    ],
    init: Some(init),
    fini: Some(fini),
};

/// THEME_DEFAULT_NAME (theme_store.rs)
const THEME_DEFAULT_NAME: &str = "Dark Modern";

thread_local! {
    static ROOT: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static UDIR: RefCell<String> = const { RefCell::new(String::new()) };
    static WORLD: RefCell<Option<(App, Window)>> = const { RefCell::new(None) };
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
    static OPENED: RefCell<String> = const { RefCell::new(String::new()) };
    static DIALOGS: RefCell<String> = const { RefCell::new(String::new()) };
    /// The answers of the next dialogs: false cancel; the text of the
    /// (last) entry
    static ANSWER_OK: Cell<bool> = const { Cell::new(false) };
    static ANSWER_TEXT: RefCell<Option<String>> = const { RefCell::new(None) };
    static ANSWER_PATH: RefCell<Option<String>> = const { RefCell::new(None) };
    static NEXT_TIME: Cell<u64> = const { Cell::new(1000000000) };
    static DIALOG: RefCell<Option<AppDialog>> = const { RefCell::new(None) };
    static PAGE: RefCell<Option<ThemesPage>> = const { RefCell::new(None) };
    static PW: RefCell<Option<Widget>> = const { RefCell::new(None) };
    static RESPONSES: RefCell<String> = const { RefCell::new(String::new()) };
}

fn world() -> (App, Window) {
    WORLD.with_borrow(Clone::clone).expect("the application")
}

fn app() -> App {
    world().0
}

fn udir() -> String {
    UDIR.with_borrow(Clone::clone)
}

fn take(s: &'static std::thread::LocalKey<RefCell<String>>) -> String {
    s.with_borrow(Clone::clone)
}

fn clear(s: &'static std::thread::LocalKey<RefCell<String>>) {
    s.with_borrow_mut(String::clear);
}

fn push(s: &'static std::thread::LocalKey<RefCell<String>>, t: &str) {
    s.with_borrow_mut(|s| s.push_str(t));
}

fn on_git(_a: App) {
    push(&EVENTS, "[git]");
}

fn on_files(_a: App) {
    push(&EVENTS, "[files]");
}

fn on_stale(_a: App) {
    push(&EVENTS, "[stale]");
}
fn open_hook(_a: App, name: Option<&[u8]>, full: &[u8], _dedicated: bool) -> bool {
    let name = String::from_utf8_lossy(name.unwrap());
    push(&OPENED, &format!("[{name} {}]", String::from_utf8_lossy(full)));
    true
}

/// A dialog shown: its first label noted, answered
fn drive() {
    let Some(d) = all_of::<AppDialog>(world().1).into_iter().rfind(|d| visible(d)) else { return };
    let labels = all_of::<Label>(&d);
    push(&DIALOGS, &format!("[{}|{}]", labels[0].text(), labels.get(1).map(|l| l.text()).unwrap_or_default()));
    let entries = all_of::<Entry>(&d);
    let ok = ANSWER_OK.get();
    if ok {
        if let ([path, _], Some(p)) = (&entries[..], ANSWER_PATH.with_borrow(Clone::clone)) {
            path.set_text(&p);
        }
        if let (Some(e), Some(t)) = (entries.last(), ANSWER_TEXT.with_borrow(Clone::clone)) {
            e.set_text(&t);
        }
    }
    d.response(match d.widget_for_response(APP_RESPONSE_OK) {
        None => APP_RESPONSE_CLOSE,
        Some(_) if ok => APP_RESPONSE_OK,
        Some(_) => APP_RESPONSE_CANCEL,
    });
}

fn write_theme(file: &str, text: &str) {
    let p = Path::new(&udir()).join(file);
    let _ = std::fs::create_dir_all(udir());
    let _ = std::fs::write(&p, text);
    let next = NEXT_TIME.get();
    NEXT_TIME.set(next + 100);
    set_mtime(&p, next);
}

fn choice_text() -> String {
    let p = String::from_utf8(theme_store_choice_path()).unwrap();
    std::fs::read_to_string(p).unwrap_or_default()
}

fn setup() {
    if WORLD.with_borrow(Option::is_some) {
        return;
    }
    UDIR.set(String::from_utf8(theme_store_user_dir()).unwrap());
    let app = app_new();
    app.num_workspaces.set(1);
    let text = text_view(app);
    let win = Window::builder().default_width(700).default_height(500).build();
    win.set_child(Some(&window_overlay_new(Some(text.upcast_ref()))));
    win.present();
    app.window.set(Some(&win));
    app_events_subscribe(app, AppEvent::GitStatusChanged, Some(on_git));
    app_events_subscribe(app, AppEvent::FilesChanged, Some(on_files));
    app_events_subscribe(app, AppEvent::PreviewStale, Some(on_stale));
    editor_set_open_hook(Some(open_hook));
    WORLD.set(Some((app, win)));
    glib::timeout_add_local(Duration::from_millis(10), || {
        drive();
        glib::ControlFlow::Continue
    });
    write_theme("mine.ini", "[Theme]\nname=Mine\ndark=false\n[Colors]\nbg_view=#fafafa\naccent=#aa3300\n");
}

fn prefer_dark() -> bool {
    prop(&gtk4::Settings::default().unwrap(), "gtk-application-prefer-dark-theme")
}

fn current_name() -> String {
    themes_current_name()
}

fn bg_view() -> String {
    palette_color(PAL_BG_VIEW as c_int).as_str().to_owned()
}

/// themes_apply(): its result; with_error: whether it gave an error
fn apply_theme(app: App, name: &str, remember: bool, error: Option<&mut bool>) -> bool {
    let r = themes_apply(app, name.as_bytes(), remember);
    if let Some(e) = error {
        *e = r.is_err();
    }
    r.is_ok()
}

fn apply() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    assert_eq!(current_name(), THEME_DEFAULT_NAME);
    clear(&EVENTS);
    let mut error = false;
    assert!(apply_theme(app, "Mine", false, Some(&mut error)));
    assert!(!error);
    assert_eq!(current_name(), "Mine");
    assert_eq!(bg_view(), "#fafafa");
    assert!(!prefer_dark());
    assert_eq!(take(&EVENTS), "[git][files][stale]");
    assert!(!choice_text().contains("Mine")); // not remembered
    assert!(apply_theme(app, "High Contrast Dark", true, None));
    assert!(prefer_dark());
    assert_eq!(bg_view(), "#000000");
    assert!(choice_text().contains("current=High Contrast Dark"));
    // Missing: FALSE, nothing changed
    clear(&EVENTS);
    assert!(!apply_theme(app, "Nowhere", true, Some(&mut error)));
    assert!(error);
    assert_eq!(current_name(), "High Contrast Dark");
    assert_eq!(take(&EVENTS), "");
    // No application: applied, no event
    assert_eq!(take(&EVENTS), "");
    themes_refresh(app, true);
    assert_eq!(take(&EVENTS), "[git][files][stale]");
}

fn zoom_by(d: c_int) {
    themes_zoom(app(), d);
}

fn zoom() {
    if no_display() {
        return;
    }
    setup();
    apply_theme(app(), "Dark Modern", true, None);
    let ui = fonts_size(FontRole::Ui);
    let code = fonts_size(FontRole::Code);
    zoom_by(1);
    assert_eq!(fonts_size(FontRole::Ui), ui + 1);
    assert_eq!(fonts_size(FontRole::Code), code + 1);
    assert!(choice_text().contains(&format!("ui_size={}", ui + 1)));
    zoom_by(-1);
    zoom_by(-1);
    assert_eq!(fonts_size(FontRole::Ui), ui - 1);
    zoom_by(0);
    assert_eq!(fonts_size(FontRole::Ui), ui);
    assert_eq!(fonts_size(FontRole::Code), code);
    for _ in 0..80 {
        zoom_by(1);
    }
    assert_eq!(fonts_size(FontRole::Ui), FONTS_MAX_SIZE);
    zoom_by(0);
}

fn files_changed() {
    themes_on_files_changed(app());
}

fn file_edited() {
    if no_display() {
        return;
    }
    setup();
    apply_theme(app(), "Mine", true, None);
    clear(&EVENTS);
    files_changed(); // same time: nothing
    assert_eq!(take(&EVENTS), "");
    write_theme("mine.ini", "[Theme]\nname=Mine\ndark=false\n[Colors]\nbg_view=#eeeeee\n");
    files_changed();
    assert_eq!(bg_view(), "#eeeeee");
    assert_eq!(take(&EVENTS), "[git][files][stale]");
    // Renamed: the new name, remembered
    write_theme("mine.ini", "[Theme]\nname=Mine Two\ndark=false\n[Colors]\nbg_view=#dddddd\n");
    files_changed();
    assert_eq!(current_name(), "Mine Two");
    assert!(choice_text().contains("current=Mine Two"));
    // Broken: the error once the save is over
    write_theme("mine.ini", "[Theme]\nname=Mine Two\n[Colors]\nbg_view=bad\n");
    clear(&DIALOGS);
    files_changed();
    assert_eq!(take(&DIALOGS), "");
    poll(|| !take(&DIALOGS).is_empty()); // from an idle: late under load
    spin(50); // the dialog answered
    let p = Path::new(&udir()).join("mine.ini");
    let d = take(&DIALOGS);
    assert!(d.starts_with("[Theme Not Applied|"));
    assert!(d.contains(p.to_str().unwrap()));
    assert!(d.contains("bg_view"));
    assert_eq!(bg_view(), "#dddddd");
    write_theme("mine.ini", "[Theme]\nname=Mine\ndark=false\n[Colors]\nbg_view=#fafafa\naccent=#aa3300\n");
    apply_theme(app(), "Dark Modern", true, None);
}

// ---- the page -------------------------------------------------------------

fn with_page<R>(f: impl FnOnce(&ThemesPage) -> R) -> R {
    // The page taken out while it acts: its dialogs run nested main loops
    let page = PAGE.take().expect("a page open");
    let r = f(&page);
    PAGE.set(Some(page));
    r
}

fn page_focus() -> Widget {
    with_page(|p| p.focus())
}

fn pw() -> Widget {
    PW.with_borrow(Clone::clone).expect("a page open")
}

fn page_open() {
    clear(&RESPONSES);
    let (app, win) = world();
    let dialog = AppDialog::new(Some("Preferences"), Some(&win));
    dialog.add_button("_Cancel", APP_RESPONSE_CANCEL);
    dialog.connect_response(|_, r| push(&RESPONSES, &format!("[{r}]")));
    let page = ThemesPage::new(app, &dialog);
    dialog.content_area().append(&page.widget());
    PW.set(Some(page.widget()));
    PAGE.set(Some(page));
    DIALOG.set(Some(dialog));
}

fn page_close(keep: bool) {
    with_page(|p| p.finish(keep));
    PW.set(None);
    DIALOG.take().expect("the page's dialog").destroy();
    PAGE.take().expect("a page open").free();
}

fn list() -> ListBox {
    find(pw()).unwrap()
}

/// The row of the theme name
fn row_of(name: &str) -> Option<ListBoxRow> {
    all_of::<ListBoxRow>(list()).into_iter().find(|r| label_text(nth::<Label>(r, 0)) == name)
}

fn summary(name: &str) -> String {
    label_text(nth::<Label>(row_of(name).unwrap(), 1))
}

fn button(label: &str) -> Button {
    all_of::<Button>(pw()).into_iter().find(|b| b.label().as_deref() == Some(label)).expect(label)
}

/// The entry of the family of a font role
fn family_entry(role: FontRole) -> Entry {
    all_of::<Entry>(pw()).into_iter().filter(|e| ancestor::<SpinButton>(e).is_none()).nth(role as usize).unwrap()
}

fn select(r: Option<ListBoxRow>) {
    list().select_row(r.as_ref());
}

fn handle(response: c_int, close: &mut bool) -> bool {
    match with_page(|p| p.handle(response)) {
        Some(c) => {
            *close = c;
            true
        }
        None => {
            *close = false;
            false
        }
    }
}

fn page_case() {
    if no_display() {
        return;
    }
    setup();
    apply_theme(app(), "Dark Modern", true, None);
    page_open();
    // Every theme, the one in use selected and focused
    let all_len = theme_store_list(Some(udir().as_bytes()), None).len();
    assert_eq!(all_of::<ListBoxRow>(list()).len(), all_len);
    assert_eq!(summary("Dark Modern"), "Dark · built-in · in use");
    assert_eq!(summary("Mine"), "Light · your theme, mine.ini");
    assert!(list().selected_row() == row_of("Dark Modern"));
    assert!(page_focus() == row_of("Dark Modern").unwrap());
    assert!(!sensitive(button("_Edit")));
    assert!(!sensitive(button("_Delete")));
    assert_ne!(bg_view(), "#fafafa");
    // Live preview of a selection; Edit and Delete for a user's theme
    clear(&EVENTS);
    select(row_of("Mine"));
    assert_eq!(current_name(), "Mine");
    assert_eq!(bg_view(), "#fafafa");
    assert_eq!(take(&EVENTS), "[git][files][stale]");
    assert!(sensitive(button("_Edit")));
    assert!(sensitive(button("_Delete")));
    // Nothing selected: the focus on the list
    list().unselect_all();
    assert!(page_focus() == list());
    // A row activated, a page button clicked: responses of the dialog
    list().emit_by_name::<()>("row-activated", &[&row_of("Mine").unwrap()]);
    click(button("_Save As…"));
    assert_eq!(take(&RESPONSES), "[-5][1]");
    let mut close = true;
    assert!(!handle(99, &mut close));
    assert!(!close);
    // Cancel: the look before
    page_close(false);
    assert_eq!(current_name(), "Dark Modern");
    assert!(choice_text().contains("current=Dark Modern"));
}

fn page_fonts() {
    if no_display() {
        return;
    }
    setup();
    apply_theme(app(), "Dark Modern", true, None);
    let ui = fonts_size(FontRole::Ui);
    page_open();
    let size_ui: SpinButton = nth(pw(), 0);
    assert_eq!(size_ui.value_as_int(), ui);
    assert_eq!(family_entry(FontRole::Ui).placeholder_text().as_deref(), Some(fonts_family(FontRole::Ui).as_str()));
    size_ui.set_value(f64::from(ui + 4));
    assert_eq!(fonts_size(FontRole::Ui), ui + 4);
    // A family: applied once the typing pauses, or at a button
    family_entry(FontRole::Code).set_text("Bad;Font{");
    spin(700);
    assert!(has_class(family_entry(FontRole::Code), "error"));
    family_entry(FontRole::Code).set_text("Monospace");
    let mut close = false;
    handle(99, &mut close);
    assert!(!has_class(family_entry(FontRole::Code), "error"));
    assert_eq!(fonts_family(FontRole::Code), "Monospace");
    // Kept: saved
    page_close(true);
    let t = choice_text();
    assert!(t.contains(&format!("ui_size={}", ui + 4)));
    assert!(t.contains("code=Monospace"));
    // Back to the theme's size: no override
    page_open();
    nth::<SpinButton>(pw(), 0).set_value(f64::from(ui));
    family_entry(FontRole::Code).set_text("");
    page_close(true);
    let t = choice_text();
    assert!(!t.contains("ui_size"));
    assert!(!t.contains("code="));
}

fn answer(ok: bool, text: Option<&str>, path: Option<&str>) {
    ANSWER_OK.set(ok);
    ANSWER_TEXT.set(text.map(str::to_owned));
    ANSWER_PATH.set(path.map(str::to_owned));
}

fn page_actions() {
    if no_display() {
        return;
    }
    setup();
    apply_theme(app(), "Dark Modern", true, None);
    page_open();
    let mut close = true;
    // Save As: a built-in name refused, a new one saved and selected
    answer(true, Some("Light Modern"), None);
    clear(&DIALOGS);
    assert!(handle(THEMES_RESPONSE_SAVE_AS, &mut close));
    assert!(!close);
    assert_eq!(
        take(&DIALOGS),
        "[Save Theme As|Save the current colours and fonts as a theme named:]\
         [Theme Not Saved|A built-in theme has this name: choose another one.]"
    );
    answer(true, Some("  Saved One "), None);
    clear(&DIALOGS);
    handle(THEMES_RESPONSE_SAVE_AS, &mut close);
    assert!(row_of("Saved One").is_some());
    assert!(list().selected_row() == row_of("Saved One"));
    assert_eq!(current_name(), "Saved One");
    // Cancelled: nothing
    answer(false, Some("  Saved One "), None);
    handle(THEMES_RESPONSE_SAVE_AS, &mut close);
    // From Image: a file that is not one, then an image
    answer(true, Some("Pic"), Some("/nonexistent/x.png"));
    clear(&DIALOGS);
    handle(THEMES_RESPONSE_FROM_IMAGE, &mut close);
    assert!(take(&DIALOGS).contains("[Theme Not Created|/nonexistent/x.png cannot be read as an image"));
    let png = ROOT.with_borrow(|r| r.join("pic.png"));
    answer(true, Some("Pic"), Some(png.to_str().unwrap()));
    handle(THEMES_RESPONSE_FROM_IMAGE, &mut close);
    assert!(row_of("Pic").is_some());
    assert_eq!(current_name(), "Pic");
    // Delete: asked, then the file gone and Dark Modern selected
    select(row_of("Saved One"));
    ANSWER_OK.set(false);
    handle(THEMES_RESPONSE_DELETE, &mut close);
    assert!(row_of("Saved One").is_some());
    ANSWER_OK.set(true);
    clear(&DIALOGS);
    handle(THEMES_RESPONSE_DELETE, &mut close);
    assert!(take(&DIALOGS).starts_with("[Delete Theme|Delete the theme “Saved One” and its file "));
    assert!(row_of("Saved One").is_none());
    assert!(list().selected_row() == row_of("Dark Modern"));
    assert_eq!(current_name(), "Dark Modern");
    // A built-in theme: no Delete, no Edit
    clear(&DIALOGS);
    handle(THEMES_RESPONSE_DELETE, &mut close);
    handle(THEMES_RESPONSE_EDIT, &mut close);
    assert!(!close);
    assert_eq!(take(&DIALOGS), "");
    // Edit: closes, the file opened once the page is freed
    select(row_of("Mine"));
    handle(THEMES_RESPONSE_EDIT, &mut close);
    assert!(close);
    clear(&OPENED);
    page_close(true);
    assert_eq!(take(&OPENED), format!("[mine.ini {}/mine.ini]", udir()));
    assert_eq!(current_name(), "Mine");
    apply_theme(app(), "Dark Modern", true, None);
}

fn make_image() {
    let image = Pixbuf::new(Colorspace::Rgb, false, 8, 40, 30).unwrap();
    for y in 0..30u32 {
        for x in 0..40u32 {
            image.put_pixel(x, y, (x * 6) as u8, if y < 15 { 30 } else { 200 }, (120 + y * 3) as u8, 255);
        }
    }
    image.savev(ROOT.with_borrow(|r| r.join("pic.png")), "png", &[]).unwrap();
}

fn init() {
    setenv("LANGUAGE", "C");
    let root = tmp_dir("themes-XXXXXX");
    let home = root.join(".home");
    setenv("HOME", home.to_str().unwrap());
    setenv("XDG_DATA_HOME", home.join(".data").to_str().unwrap());
    setenv("XDG_CONFIG_HOME", home.join(".config").to_str().unwrap());
    ROOT.set(root);
    make_image();
}

fn fini() {
    let _ = std::fs::remove_dir_all(ROOT.take());
}
