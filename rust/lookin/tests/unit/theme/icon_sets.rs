//! Unit tests of icon_sets (rust/lookin/src/theme/icon_sets.rs): the user
//! folder, the list (built-in sets, then user ones, sorted, no duplicates,
//! invalid names and plain files left out), a set put on the icon theme's
//! resource path (built in) or search path (user set with lookin-set-*.svg
//! files) and taken off again, unknown and empty sets. Needs a display:
//! skipped without one. XDG_CONFIG_HOME is a folder of the test.

use crate::support::display::no_display;
use crate::support::{assert_expected_messages, borrowed, cstr, expect_message, owned, setenv, strv, tmp_dir, Suite};
use gtk4::ffi as g;
use lookin::theme::icon_sets::{icon_sets_current, icon_sets_list, icon_sets_use, icon_sets_user_dir};
use std::cell::RefCell;
use std::path::PathBuf;

pub const SUITE: Suite = Suite {
    name: "icon_sets",
    display: true,
    cases: &[("user_dir", user_dir), ("list", list), ("builtin", builtin), ("user_set", user_set)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static CONFIG: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

fn init() {
    let dir = tmp_dir("test-icon-sets-XXXXXX");
    setenv("XDG_CONFIG_HOME", dir.to_str().unwrap());
    CONFIG.with_borrow_mut(|c| *c = dir);
}

fn fini() {
    let _ = std::fs::remove_dir_all(config());
}

fn config() -> PathBuf {
    CONFIG.with_borrow(PathBuf::clone)
}

fn icons_dir(name: &str) -> PathBuf {
    config().join("lookinfiles").join("icons").join(name)
}

fn make_set(name: &str, with_icon: bool) {
    let dir = icons_dir(name);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(if with_icon { "lookin-set-folder-symbolic.svg" } else { "readme.txt" });
    std::fs::write(file, "<svg xmlns=\"http://www.w3.org/2000/svg\"/>").unwrap();
}

/// Count of entries of path list v equal to s
fn count_in(v: &[String], s: &str) -> usize {
    v.iter().filter(|e| *e == s).count()
}

fn icon_theme() -> *mut g::GtkIconTheme {
    // SAFETY: GTK is started: the default display
    unsafe { g::gtk_icon_theme_get_for_display(gtk4::gdk::ffi::gdk_display_get_default()) }
}

fn resources_with(s: &str) -> usize {
    // SAFETY: a new array handed over
    let v = unsafe { strv(g::gtk_icon_theme_get_resource_path(icon_theme())) };
    count_in(&v, s)
}

fn search_with(s: &str) -> usize {
    // SAFETY: a new array handed over
    let v = unsafe { strv(g::gtk_icon_theme_get_search_path(icon_theme())) };
    count_in(&v, s)
}

fn use_set(name: &str) {
    let n = cstr(name);
    // SAFETY: a C string
    unsafe { icon_sets_use(n.as_ptr()) };
}

fn current() -> Option<&'static str> {
    // SAFETY: the module keeps its string
    unsafe { borrowed(icon_sets_current()) }
}

fn user_dir() {
    // SAFETY: a new path handed over
    let d = unsafe { owned(icon_sets_user_dir()) };
    let want = config().join("lookinfiles").join("icons");
    assert_eq!(d.as_deref(), want.to_str());
}

fn list() {
    if no_display() {
        return;
    }
    make_set("mine", true);
    make_set("desktop", true); // a built-in name: listed once
    make_set("bad name", true);
    std::fs::write(icons_dir("plain"), "x").unwrap();
    // SAFETY: a new array handed over
    let list = unsafe { strv(icon_sets_list()) };
    assert_eq!(list.join(","), "desktop,mine,phosphor,textmode");
}

fn builtin() {
    if no_display() {
        return;
    }
    use_set("phosphor");
    assert_eq!(current(), Some("phosphor"));
    assert_eq!(resources_with("/org/lookin/iconsets/phosphor"), 1);
    // Another set takes its place
    use_set("textmode");
    assert_eq!(current(), Some("textmode"));
    assert_eq!(resources_with("/org/lookin/iconsets/phosphor"), 0);
    assert_eq!(resources_with("/org/lookin/iconsets/textmode"), 1);
    use_set("textmode");
    assert_eq!(resources_with("/org/lookin/iconsets/textmode"), 1);
    use_set("default");
    assert!(current().is_none());
    assert_eq!(resources_with("/org/lookin/iconsets/textmode"), 0);
}

fn user_set() {
    if no_display() {
        return;
    }
    make_set("mine", true);
    let dir = icons_dir("mine");
    let dir = dir.to_str().unwrap();
    use_set("mine");
    assert_eq!(current(), Some("mine"));
    assert_eq!(search_with(dir), 1);
    // A user folder without icons: warned about, the built-in set used
    make_set("phosphor", false);
    expect_message(None, glib::ffi::G_LOG_LEVEL_WARNING, "icon set \"phosphor\": * has no lookin-set-<icon>.svg file, ignored");
    use_set("phosphor");
    assert_expected_messages();
    assert_eq!(current(), Some("phosphor"));
    assert_eq!(search_with(dir), 0);
    assert_eq!(resources_with("/org/lookin/iconsets/phosphor"), 1);
    // Unknown: warned about, the default icons
    expect_message(None, glib::ffi::G_LOG_LEVEL_WARNING, "icon set \"nope\" not found*");
    use_set("nope");
    assert_expected_messages();
    assert!(current().is_none());
    assert_eq!(resources_with("/org/lookin/iconsets/phosphor"), 0);
    // An invalid name is the default, without a warning
    use_set("mine");
    use_set("a/b");
    assert!(current().is_none());
    assert_eq!(search_with(dir), 0);
}
