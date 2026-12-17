//! i18n: the folder of the translations.

use crate::support::{cstr, owned, setenv, tmp_dir, unsetenv, Suite};
use lookin::core::i18n::i18n_locale_dir;
use std::path::{Path, PathBuf};

pub const SUITE: Suite = Suite {
    name: "i18n",
    display: false,
    cases: &[
        ("fallback", fallback),
        ("environment_wins", environment_wins),
        ("source_tree_first", source_tree_first),
        ("portable_then_installed", portable_then_installed),
    ],
    ..Suite::BASE
};

/// A temporary directory with the given subdirectories created
fn make_tree(subdirs: &[&str]) -> PathBuf {
    let root = tmp_dir("lookin-i18n-XXXXXX");
    for s in subdirs {
        std::fs::create_dir_all(root.join(s)).unwrap();
    }
    root
}

fn remove_tree(path: &Path) {
    let _ = std::fs::remove_dir_all(path);
}

fn locale_dir(exe_dir: Option<&Path>, fallback: &str) -> Option<String> {
    let e = exe_dir.map(|p| cstr(p.to_str().unwrap()));
    let f = cstr(fallback);
    // SAFETY: NULL or C strings; the result handed over
    unsafe { owned(i18n_locale_dir(e.as_ref().map_or(std::ptr::null(), |e| e.as_ptr()), f.as_ptr())) }
}

fn s(p: PathBuf) -> Option<String> {
    Some(p.to_str().unwrap().to_string())
}

fn fallback() {
    unsetenv("LOOKINFILES_LOCALEDIR");
    assert_eq!(locale_dir(None, "/usr/share/locale").as_deref(), Some("/usr/share/locale"));

    let root = make_tree(&[]);
    assert_eq!(locale_dir(Some(&root), "/fallback").as_deref(), Some("/fallback"));
    remove_tree(&root);
}

fn environment_wins() {
    let root = make_tree(&["build/locale"]);
    setenv("LOOKINFILES_LOCALEDIR", "/somewhere");
    assert_eq!(locale_dir(Some(&root), "/fallback").as_deref(), Some("/somewhere"));
    unsetenv("LOOKINFILES_LOCALEDIR");
    remove_tree(&root);
}

fn source_tree_first() {
    unsetenv("LOOKINFILES_LOCALEDIR");
    let root = make_tree(&["bin/build/locale", "bin/share/locale", "share/locale"]);
    let bin = root.join("bin");
    assert_eq!(locale_dir(Some(&bin), "/fallback"), s(bin.join("build").join("locale")));
    remove_tree(&root);
}

fn portable_then_installed() {
    unsetenv("LOOKINFILES_LOCALEDIR");
    let root = make_tree(&["share/locale"]);
    assert_eq!(locale_dir(Some(&root), "/fallback"), s(root.join("share").join("locale")));
    remove_tree(&root);

    let root = make_tree(&["usr/bin", "usr/share/locale"]);
    let bin = root.join("usr").join("bin");
    assert_eq!(locale_dir(Some(&bin), "/fallback"), s(bin.join("..").join("share").join("locale")));
    remove_tree(&root);
}
