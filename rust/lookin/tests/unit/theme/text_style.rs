//! Unit tests of text_style (rust/lookin/src/theme/text_style.rs):
//! monospace, padding, the viewer background, code names, the languages of
//! the viewer and of editor buffers, the Dark+ scheme written from the
//! palette and refreshed on a dark or light base. Needs a display: skipped
//! without one. XDG_CACHE_HOME and XDG_DATA_HOME are a folder of the test,
//! with an Org-mode language of its own (the program writes the real one,
//! orgmode_install_gtksourceview_spec(), not part of this test).

use crate::support::display::no_display;
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::prelude::*;
use lookin::theme::text_style::*;
#[cfg(have_gsv)]
use sourceview5::prelude::*;
use std::cell::RefCell;
use std::path::PathBuf;

#[cfg(have_gsv)]
const CASES: &[(&str, fn())] = &[
    ("view", view),
    ("code_file", code_file),
    ("languages", languages),
    ("scheme", scheme),
    ("code_buffer", code_buffer),
];
#[cfg(not(have_gsv))]
const CASES: &[(&str, fn())] = &[("view", view), ("code_file", code_file)];

pub const SUITE: Suite =
    Suite { name: "text_style", display: true, cases: CASES, init: Some(init), fini: Some(fini), ..Suite::BASE };

// PREVIEW_TEXT_PADDING_X / _Y and TEXT_SCROLLBAR_CLEARANCE (core/app_types.rs)
use lookin::core::app_types::{PREVIEW_TEXT_PADDING_X, PREVIEW_TEXT_PADDING_Y, TEXT_SCROLLBAR_CLEARANCE};
#[cfg(have_gsv)]
use std::ffi::c_int;

thread_local! {
    static CACHE: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

fn cache() -> PathBuf {
    CACHE.with_borrow(PathBuf::clone)
}

fn init() {
    let cache = tmp_dir("test-text-style-XXXXXX");
    setenv("XDG_CACHE_HOME", cache.to_str().unwrap());
    setenv("XDG_DATA_HOME", cache.to_str().unwrap());
    let specs = cache.join("gtksourceview-5").join("language-specs");
    std::fs::create_dir_all(&specs).unwrap();
    std::fs::write(
        specs.join("org.lang"),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <language id=\"org\" name=\"Org\" version=\"2.0\" _section=\"Markup\">\n\
         \x20 <metadata><property name=\"globs\">*.org</property></metadata>\n\
         \x20 <definitions>\n\
         \x20   <context id=\"org\"><include>\n\
         \x20     <context id=\"title\"><match>^#\\+TITLE:</match></context>\n\
         \x20   </include></context>\n\
         \x20 </definitions>\n\
         </language>\n",
    )
    .unwrap();
    CACHE.with_borrow_mut(|c| *c = cache);
}

fn fini() {
    let _ = std::fs::remove_dir_all(cache());
}

fn view() {
    if no_display() {
        return;
    }
    let v = gtk4::TextView::new();
    view_monospace(&v, true);
    assert!(v.has_css_class("code-font") && v.is_monospace());
    view_monospace(&v, false);
    assert!(!v.has_css_class("code-font") && !v.is_monospace());
    view_text_padding(&v);
    assert_eq!(v.left_margin(), PREVIEW_TEXT_PADDING_X);
    assert_eq!(v.right_margin(), PREVIEW_TEXT_PADDING_X + TEXT_SCROLLBAR_CLEARANCE);
    assert_eq!(v.top_margin(), PREVIEW_TEXT_PADDING_Y);
    assert_eq!(v.bottom_margin(), PREVIEW_TEXT_PADDING_Y + TEXT_SCROLLBAR_CLEARANCE);
    viewer_background(&v);
    assert_eq!(v.widget_name(), "viewer");
    // Not a text view: only the class
    let label = gtk4::Label::new(None);
    view_monospace(&label, true);
    view_text_padding(&label);
    assert!(label.has_css_class("code-font"));
}

fn code(name: &str) -> bool {
    lookin::theme::text_style::code_file(name.as_bytes())
}

fn code_file() {
    if no_display() {
        return;
    }
    assert!(code("main.C"));
    assert!(code("dir/x.Svelte"));
    assert!(code("MAKEFILE"));
    assert!(code("cmakelists.txt"));
    assert!(code("run.log"));
    assert!(code("x.RS"));
    assert!(!code(""));
    assert!(!code("photo.jpeg"));
}

#[cfg(have_gsv)]
fn lang_of(b: &sourceview5::Buffer) -> Option<String> {
    b.language().map(|l| l.id().into())
}

#[cfg(have_gsv)]
fn languages() {
    if no_display() {
        return;
    }
    let b = &sourceview5::Buffer::new(None);
    buffer_language(b.upcast_ref(), Some(b"a.c"), false);
    assert_eq!(lang_of(b).as_deref(), Some("c"));
    assert!(b.is_highlight_syntax());
    // An .org file without org: plain text
    buffer_language(b.upcast_ref(), Some(b"notes.org"), false);
    assert!(lang_of(b).is_none());
    assert!(!b.is_highlight_syntax());
    buffer_language(b.upcast_ref(), Some(b"a.c"), true);
    assert_eq!(lang_of(b).as_deref(), Some("org"));
    buffer_language(b.upcast_ref(), None, false);
    assert!(lang_of(b).is_none());
    let plain = &gtk4::TextBuffer::new(None);
    buffer_language(plain, Some(b"a.c"), false);

    assert!(viewer_language(Some(b.upcast_ref()), Some(b"tool.sh"), None));
    assert_eq!(lang_of(b).as_deref(), Some("sh"));
    // The content type given wins (a script without extension)
    assert!(viewer_language(Some(b.upcast_ref()), Some(b"tool"), Some("text/x-python")));
    assert!(lang_of(b).is_some());
    assert_ne!(lang_of(b).as_deref(), Some("sh"));
    assert!(!viewer_language(Some(b.upcast_ref()), None, None));
    assert!(lang_of(b).is_none());
    assert!(!b.is_highlight_syntax());
    // A plain buffer, or none: the language is still reported
    assert!(viewer_language(Some(plain), Some(b"a.c"), None));
    assert!(viewer_language(None, Some(b"a.c"), None));
}

#[cfg(have_gsv)]
fn scheme_file() -> String {
    std::fs::read_to_string(cache().join("lookinfiles").join("scheme").join("vscode-dark.xml")).unwrap_or_default()
}

#[cfg(have_gsv)]
fn text_background(b: &sourceview5::Buffer) -> Option<String> {
    let scheme = b.style_scheme().expect("a scheme");
    assert_eq!(scheme.id(), "vscode-dark");
    scheme.style("text").expect("the text style").background().map(Into::into)
}

#[cfg(have_gsv)]
fn scheme() {
    use lookin::theme::palette::{palette_color, palette_reset, palette_set, ROLES};
    if no_display() {
        return;
    }
    let pal = |name: &str| ROLES.iter().position(|r| r.0.to_str() == Ok(name)).expect("a role") as c_int;
    palette_reset();
    let (b, v) = (sourceview5::Buffer::new(None), gtk4::TextView::new());
    vscode_scheme(b.upcast_ref(), &v);
    assert_eq!(v.widget_name(), "viewer");
    let bg_view = palette_color(pal("bg_view"));
    assert_eq!(text_background(&b).as_deref(), Some(bg_view.as_str()));
    let xml = scheme_file();
    assert!(xml.contains("parent-scheme=\"Adwaita-dark\""));
    assert!(!xml.contains("@bg_view"));
    // A new palette on a light base: written again, set on the buffer
    palette_set(pal("bg_view"), b"#fafafa");
    text_style_refresh_scheme(0);
    assert_eq!(text_background(&b).as_deref(), Some("#fafafa"));
    assert!(scheme_file().contains("parent-scheme=\"Adwaita\""));
    // A dropped buffer is forgotten
    drop(b);
    text_style_refresh_scheme(1);
    assert!(scheme_file().contains("parent-scheme=\"Adwaita-dark\""));
    palette_reset();
}

#[cfg(have_gsv)]
fn code_buffer() {
    if no_display() {
        return;
    }
    let code = highlighted_code_buffer(b"c", b"int x;\0ignored").expect("a highlighted buffer");
    assert_eq!(crate::support::gui::buffer_text(&code, false), "int x;");
}
