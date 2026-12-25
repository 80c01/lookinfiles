//! Unit tests of theme (rust/lookin/src/theme/theme.rs and theme.css): the
//! saved theme applied (the default without theme.ini, a built-in one, a
//! user theme inheriting another, an unknown name falling back to the
//! default with a message, the user's fonts), the global stylesheet on the
//! widgets (framed buttons, file-type icon colours), a sheet of
//! theme_add_css_str() winning over it even when added before, and
//! theme_reload() following a palette change. The config directory is a
//! temporary one. Needs a display: skipped without one.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::window;
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::prelude::*;
use lookin::theme::fonts::fonts_expand;
use lookin::theme::palette::{palette_color, ROLES};
use lookin::theme::theme::{apply_panel_borders, theme_add_css_str, theme_apply_saved, theme_reload};
use lookin::theme::theme_store::{theme_store_choice_path, theme_store_user_dir};
use std::cell::RefCell;
use std::ffi::c_int;
use std::path::{Path, PathBuf};

pub const SUITE: Suite = Suite {
    name: "theme",
    display: true,
    cases: &[("apply_saved", apply_saved), ("sheets", sheets)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static CONFIG_DIR: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static PRINTED: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    // Before GLib reads it: a config directory of the test's own
    let dir = tmp_dir("test-theme-XXXXXX");
    setenv("XDG_CONFIG_HOME", dir.to_str().unwrap());
    CONFIG_DIR.with_borrow_mut(|d| *d = dir);
}

fn fini() {
    let _ = std::fs::remove_dir_all(CONFIG_DIR.with_borrow(PathBuf::clone));
}

/// PAL_<NAME> (src/theme/palette.h): the index of the role in ROLES
fn pal(name: &str) -> c_int {
    ROLES.iter().position(|r| r.0.to_str() == Ok(name)).expect("a role") as c_int
}

fn write_file(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn write_choice(text: Option<&str>) {
    let path = PathBuf::from(String::from_utf8(theme_store_choice_path()).unwrap());
    match text {
        None => {
            let _ = std::fs::remove_file(&path);
        }
        Some(t) => write_file(&path, t),
    }
}

fn color_of(w: &impl IsA<gtk4::Widget>) -> String {
    w.color().to_string()
}

fn color(role: c_int) -> String {
    palette_color(role).as_str().to_owned()
}

/// The colour of role as gdk_rgba_to_string() gives it
fn role_color(role: c_int) -> String {
    let rgba = gtk4::gdk::RGBA::parse(color(role)).expect("a colour");
    rgba.to_str().to_string()
}

fn printed() -> String {
    PRINTED.with_borrow(String::clone)
}

fn apply() -> bool {
    theme_apply_saved() != 0
}

fn apply_saved() {
    if no_display() {
        return;
    }
    PRINTED.with_borrow_mut(String::clear);
    glib::set_printerr_handler(|t| PRINTED.with_borrow_mut(|p| p.push_str(t)));
    // No theme.ini: Dark Modern, dark
    write_choice(None);
    assert!(apply());
    assert_eq!(printed(), "");
    let dark_window = color(pal("bg_window")).to_string();
    // A built-in light theme
    write_choice(Some("[Theme]\ncurrent=Light Modern\n"));
    assert!(!apply());
    assert_ne!(color(pal("bg_window")), dark_window);
    // A user theme inheriting it, one colour of its own
    let dir = PathBuf::from(String::from_utf8(theme_store_user_dir()).unwrap());
    let file = dir.join("mine.ini");
    write_file(&file, "[Theme]\nname=Mine\ninherits=Light Modern\n\n[Colors]\naccent=#123456\n");
    write_choice(Some("[Theme]\ncurrent=Mine\n\n[Fonts]\nui_size=17\n"));
    assert!(!apply());
    assert_eq!(color(pal("accent")), "#123456");
    assert_eq!(fonts_expand(b"@size_normal"), b"17px");
    assert_eq!(printed(), "");
    // Unknown: the default, said on stderr; a broken file skipped
    write_file(&file, "no theme here\n");
    write_choice(Some("[Theme]\ncurrent=Gone\n"));
    assert!(apply());
    assert_eq!(color(pal("bg_window")), dark_window);
    assert!(printed().contains("[ Theme skipped: "));
    assert!(printed().contains("[ Theme \"Gone\" not applied: "));
    glib::unset_printerr_handler();
    let _ = std::fs::remove_file(&file);
    write_choice(None);
    apply();
}

fn sheets() {
    if no_display() {
        return;
    }
    write_choice(None);
    apply();
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    // A button: the global sheet gives buttons a colour of its own
    let dim = &gtk4::Button::with_label("sheet");
    dim.add_css_class("test-theme-sheet");
    let icon = &gtk4::Image::from_icon_name("text-x-generic-symbolic");
    icon.set_css_classes(&["file-type-icon", "ft-red"]);
    let framed = &gtk4::Button::with_label("Framed");
    bx.append(dim);
    bx.append(icon);
    bx.append(framed);
    let win = window(&bx);
    // A module's sheet added before the global one still wins over it
    theme_add_css_str(c"button.test-theme-sheet { color: @accent; }\n");
    apply_panel_borders();
    spin(30);
    assert_eq!(color_of(dim), role_color(pal("accent")));
    // File-type icons take their role
    assert_eq!(color_of(icon), role_color(pal("icon_red")));
    // Framed buttons: the theme's text colour
    assert_eq!(color_of(framed), role_color(pal("fg")));
    // A palette change shows after theme_reload()
    write_choice(Some("[Theme]\ncurrent=Light Modern\n"));
    apply();
    theme_reload();
    spin(30);
    assert_eq!(color_of(dim), role_color(pal("accent")));
    assert_eq!(color_of(icon), role_color(pal("icon_red")));
    win.destroy();
    write_choice(None);
}
