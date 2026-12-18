//! Unit tests of theme (rust/lookin/src/theme/theme.rs and theme.css): the
//! saved theme applied (the default without theme.ini, a built-in one, a
//! user theme inheriting another, an unknown name falling back to the
//! default with a message, the user's fonts), the global stylesheet on the
//! widgets (framed buttons, file-type icon colours), a sheet of
//! theme_add_css() winning over it even when added before, and
//! theme_reload() following a palette change. The config directory is a
//! temporary one. Needs a display: skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, iterate, owned, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use lookin::theme::fonts::fonts_expand;
use lookin::theme::palette::{palette_color, ROLES};
use lookin::theme::theme::{apply_panel_borders, theme_add_css, theme_apply_saved, theme_reload};
use lookin::theme::theme_store::{theme_store_choice_path, theme_store_user_dir};
use std::cell::RefCell;
use std::ffi::{c_char, c_int};
use std::path::{Path, PathBuf};
use std::ptr::null;
use std::time::{Duration, Instant};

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

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn write_file(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn write_choice(text: Option<&str>) {
    // SAFETY: a new path handed over
    let path = PathBuf::from(unsafe { owned(theme_store_choice_path()) }.unwrap());
    match text {
        None => {
            let _ = std::fs::remove_file(&path);
        }
        Some(t) => write_file(&path, t),
    }
}

fn color_of(w: *mut g::GtkWidget) -> String {
    // SAFETY: a live widget; the colour is filled by GTK
    unsafe {
        let mut c = std::mem::zeroed::<gtk4::gdk::ffi::GdkRGBA>();
        g::gtk_widget_get_color(w, &mut c);
        owned(gtk4::gdk::ffi::gdk_rgba_to_string(&c)).unwrap()
    }
}

fn color(role: c_int) -> &'static str {
    // SAFETY: the palette keeps its strings
    unsafe { borrowed(palette_color(role)) }.unwrap()
}

/// The colour of role as gdk_rgba_to_string() gives it
fn role_color(role: c_int) -> String {
    let rgba = gtk4::gdk::RGBA::parse(color(role)).expect("a colour");
    rgba.to_str().to_string()
}

/// stderr, through the printerr handler
unsafe extern "C" fn on_print(text: *const c_char) {
    // SAFETY: GLib passes a C string
    let t = unsafe { std::ffi::CStr::from_ptr(text) }.to_string_lossy().into_owned();
    PRINTED.with_borrow_mut(|p| p.push_str(&t));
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
    // SAFETY: a handler of GPrintFunc's signature
    let old = unsafe { glib::ffi::g_set_printerr_handler(Some(on_print)) };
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
    // SAFETY: a new path handed over
    let dir = PathBuf::from(unsafe { owned(theme_store_user_dir()) }.unwrap());
    let file = dir.join("mine.ini");
    write_file(&file, "[Theme]\nname=Mine\ninherits=Light Modern\n\n[Colors]\naccent=#123456\n");
    write_choice(Some("[Theme]\ncurrent=Mine\n\n[Fonts]\nui_size=17\n"));
    assert!(!apply());
    assert_eq!(color(pal("accent")), "#123456");
    let css = cstr("@size_normal");
    // SAFETY: a C string; a new string handed over
    let sizes = unsafe { owned(fonts_expand(css.as_ptr())) };
    assert_eq!(sizes.as_deref(), Some("17px"));
    assert_eq!(printed(), "");
    // Unknown: the default, said on stderr; a broken file skipped
    write_file(&file, "no theme here\n");
    write_choice(Some("[Theme]\ncurrent=Gone\n"));
    assert!(apply());
    assert_eq!(color(pal("bg_window")), dark_window);
    assert!(printed().contains("[ Theme skipped: "));
    assert!(printed().contains("[ Theme \"Gone\" not applied: "));
    // SAFETY: the handler that was there
    unsafe { glib::ffi::g_set_printerr_handler(old) };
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
    // SAFETY: GTK is started; the widgets go into the test's window
    let (dim, icon, framed, win) = unsafe {
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        // A button: the global sheet gives buttons a colour of its own
        let dim = g::gtk_button_new_with_label(c"sheet".as_ptr());
        g::gtk_widget_add_css_class(dim, c"test-theme-sheet".as_ptr());
        g::gtk_box_append(bx.cast(), dim);
        let icon = g::gtk_image_new_from_icon_name(c"text-x-generic-symbolic".as_ptr());
        g::gtk_widget_add_css_class(icon, c"file-type-icon".as_ptr());
        g::gtk_widget_add_css_class(icon, c"ft-red".as_ptr());
        g::gtk_box_append(bx.cast(), icon);
        let framed = g::gtk_button_new_with_label(c"Framed".as_ptr());
        g::gtk_box_append(bx.cast(), framed);
        let win = window(bx);
        (dim, icon, framed, win)
    };
    // A module's sheet added before the global one still wins over it
    let css = cstr("button.test-theme-sheet { color: @accent; }\n");
    // SAFETY: a C string, then NULL
    unsafe {
        theme_add_css(css.as_ptr());
        theme_add_css(null());
    }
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
    // SAFETY: the test's window
    unsafe { g::gtk_window_destroy(win.cast()) };
    write_choice(None);
}
