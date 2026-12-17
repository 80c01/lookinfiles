//! file_type_icons: VS Code Seti file icons.

use crate::support::{borrowed, cstr, Suite};
use lookin::theme::file_type_icons::{file_type_icon, FileTypeIcon, FILE_TYPE_ICON_COLORS};
use std::ffi::c_char;

pub const SUITE: Suite = Suite {
    name: "file_type_icons",
    display: false,
    cases: &[
        ("extensions", extensions),
        ("handmade", handmade),
        ("aliases", aliases),
        ("compound_extensions", compound_extensions),
        ("file_names", file_names),
        ("defaults", defaults),
        ("colors_known", colors_known),
    ],
    ..Suite::BASE
};

fn icon_of(name: Option<&str>, is_dir: bool) -> FileTypeIcon {
    let n = name.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { file_type_icon(n.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()), is_dir.into()) }
}

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a static string of the table
    unsafe { borrowed(p) }
}

fn assert_icon(name: Option<&str>, icon: &str, color: &str) {
    let ft = icon_of(name, false);
    assert_eq!(s(ft.icon), Some(icon), "{name:?}");
    assert_eq!(s(ft.color), Some(color), "{name:?}");
}

fn extensions() {
    assert_icon(Some("main.c"), "c", "blue");
    assert_icon(Some("main.h"), "c", "purple");
    assert_icon(Some("README.MD"), "info", "blue");
    assert_icon(Some("notes.md"), "markdown", "blue");
    assert_icon(Some("view.cpp"), "cpp", "blue");
    assert_icon(Some("view.hpp"), "cpp", "purple");
    assert_icon(Some("tool.py"), "python", "blue");
    assert_icon(Some("app.js"), "javascript", "yellow");
    assert_icon(Some("app.ts"), "typescript", "blue");
    assert_icon(Some("data.json"), "json", "yellow");
    assert_icon(Some("run.sh"), "shell", "green");
}

/// Hand-drawn icons for the formats Seti has none for
fn handmade() {
    assert_icon(Some("todo.org"), "org", "green");
    assert_icon(Some("done.org_archive"), "org", "green");
    assert_icon(Some("board.canvas"), "canvas", "purple");
    assert_icon(Some("talk.pptx"), "slides", "orange");
    assert_icon(Some("talk.odp"), "slides", "orange");
    assert_icon(Some("novel.epub"), "book", "yellow");
}

/// Formats Seti leaves generic get the icon of a sibling format
fn aliases() {
    assert_icon(Some("letter.odt"), "word", "blue");
    assert_icon(Some("budget.ods"), "xls", "green");
    assert_icon(Some("cache.sqlite"), "db", "pink");
    assert_icon(Some("trips.parquet"), "db", "pink");
}

fn compound_extensions() {
    assert_icon(Some("app.spec.ts"), "typescript", "orange");
    assert_icon(Some("archive.tar.zip"), "zip", "grey_light");
}

fn file_names() {
    assert_icon(Some("Makefile"), "makefile", "orange");
    assert_icon(Some("CMakeLists.txt"), "makefile", "blue");
    assert_icon(Some("LICENSE"), "license", "yellow");
    assert_icon(Some("Dockerfile"), "docker", "blue");
    assert_icon(Some(".gitignore"), "git", "ignore");
    assert_icon(Some(".bashrc"), "shell", "green");
}

fn defaults() {
    assert_icon(Some("unknown.zzz"), "default", "white");
    assert_icon(Some("noext"), "default", "white");
    assert_icon(Some(""), "default", "white");
    assert_icon(None, "default", "white");
    assert_eq!(s(icon_of(Some("src"), true).icon), Some("folder"));
}

/// Every colour of the table is a known colour (a palette role icon_<color>)
fn colors_known() {
    let names = ["a.c", "a.h", "a.md", "a.js", "a.sh", "a.zip", "a.pdf", "a.vue", "a.rs", "a.yml", "a.ds_store", "TODO"];
    // FILE_TYPE_ICON_COLORS: a NULL-terminated array of C strings
    // (StaticStr is a transparent pointer)
    let colors = FILE_TYPE_ICON_COLORS.as_ptr() as *const *const c_char;
    for name in names {
        let color = s(icon_of(Some(name), false).color);
        let mut known = false;
        let mut j = 0;
        loop {
            // SAFETY: within the NULL-terminated array
            let c = unsafe { *colors.add(j) };
            if c.is_null() {
                break;
            }
            known = known || s(c) == color;
            j += 1;
        }
        assert!(known);
    }
}
