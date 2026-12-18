//! user_guide: the user guide pages built into the binary
//! (docs/user-guide/ and the reference pages) and their titles. Headless.

use crate::support::{borrowed, cstr, owned, Suite};
use glib::ffi as gffi;
use gtk4::gio::ffi as gio;
use lookin::chrome::user_guide::*;
use lookin::core::diagnostics::{diagnostics_find, diagnostics_items};
use std::ffi::{c_char, c_int};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "user_guide",
    display: false,
    cases: &[
        ("home", home),
        ("pages", pages),
        ("missing", missing),
        ("title", title),
        ("resolve_link", resolve_link),
        ("anchor", anchor),
        ("guide_links", guide_links),
        ("translations", translations),
    ],
    ..Suite::BASE
};

/// USER_GUIDE_HOME (user_guide.rs)
const USER_GUIDE_HOME: &str = "user-guide/README.md";
// UserGuideLink (user_guide.rs)
const USER_GUIDE_LINK_NONE: c_int = 0;
const USER_GUIDE_LINK_PAGE: c_int = 1;
const USER_GUIDE_LINK_WEB: c_int = 2;
const USER_GUIDE_LINK_APP: c_int = 3;

fn read(page: Option<&str>) -> Option<String> {
    let p = page.map(cstr);
    // SAFETY: NULL or a C string; the text owned
    unsafe { owned(user_guide_read(p.as_ref().map_or(null(), |p| p.as_ptr()))) }
}

fn read_in(page: &str, lang: &str) -> Option<String> {
    let (p, l) = (cstr(page), cstr(lang));
    // SAFETY: C strings; the text owned
    unsafe { owned(user_guide_read_in(p.as_ptr(), l.as_ptr())) }
}

fn title_of(text: Option<&str>) -> Option<String> {
    let t = text.map(cstr);
    // SAFETY: NULL or a C string; the title owned
    unsafe { owned(user_guide_title(t.as_ref().map_or(null(), |t| t.as_ptr()))) }
}

fn anchor_of(heading: &str) -> String {
    let h = cstr(heading);
    // SAFETY: a C string; the anchor owned
    unsafe { owned(user_guide_anchor(h.as_ptr())) }.unwrap()
}

/// user_guide_pages(), as strings
fn guide_pages() -> Vec<String> {
    // SAFETY: a NULL-ended vector, freed here
    unsafe {
        let v = user_guide_pages();
        assert!(!v.is_null());
        let mut out = Vec::new();
        let mut i = 0;
        while !(*v.add(i)).is_null() {
            out.push(borrowed(*v.add(i)).unwrap().to_owned());
            i += 1;
        }
        gffi::g_strfreev(v);
        out
    }
}

fn home() {
    let text = read(Some(USER_GUIDE_HOME));
    assert!(text.is_some());
    let title = title_of(text.as_deref());
    assert_eq!(title.as_deref(), Some("LookinFiles User Guide"));
}

fn pages() {
    let pages = guide_pages();
    let (mut home, mut keyboard) = (false, false);
    let mut n = 0u32;
    for (i, page) in pages.iter().enumerate() {
        if page == USER_GUIDE_HOME {
            home = true;
        }
        if page == "keyboard.md" {
            keyboard = true;
        }
        if i > 0 {
            // (g_strcmp0: byte order)
            assert!(pages[i - 1].as_bytes() < page.as_bytes());
        }
        // Every page reads and has a title
        let text = read(Some(page));
        assert!(text.is_some());
        let title = title_of(text.as_deref());
        assert!(title.is_some());
        assert_ne!(title.as_deref(), Some(""));
        n += 1;
    }
    assert!(home);
    assert!(keyboard);
    assert!(n > 10);
}

fn missing() {
    assert!(read(Some("user-guide/nope.md")).is_none());
    assert!(read(Some("../README.md")).is_none());
    assert!(read(Some("user-guide/../keyboard.md")).is_none());
    assert!(read(Some("/org/lookin/guide/keyboard.md")).is_none());
    assert!(read(Some("")).is_none());
    assert!(read(None).is_none());
}

fn title() {
    let t = title_of(Some("Intro\n\n#Not a title\n# The  Title  \ntext\n# Second\n"));
    assert_eq!(t.as_deref(), Some("The  Title"));
    // Headings inside code blocks and deeper levels are skipped
    let t = title_of(Some("```sh\n# comment\n```\n## Sub\n# Real"));
    assert_eq!(t.as_deref(), Some("Real"));
    assert!(title_of(Some("no heading\n")).is_none());
    assert!(title_of(Some("")).is_none());
    assert!(title_of(None).is_none());
}

/// user_guide_resolve_link(): the kind, the page and the anchor
fn resolve(from: &str, href: Option<&str>) -> (c_int, Option<String>, Option<String>) {
    let f = cstr(from);
    let h = href.map(cstr);
    let mut p: *mut c_char = null_mut();
    let mut a: *mut c_char = null_mut();
    // SAFETY: C strings (or NULL), out locations; the outputs owned
    unsafe {
        let kind = user_guide_resolve_link(f.as_ptr(), h.as_ref().map_or(null(), |h| h.as_ptr()), &mut p, &mut a);
        (kind, owned(p), owned(a))
    }
}

#[track_caller]
fn check_link(from: &str, href: Option<&str>, kind: c_int, page: Option<&str>, anchor: Option<&str>) {
    let (k, p, a) = resolve(from, href);
    assert_eq!(k, kind);
    assert_eq!(p.as_deref(), page);
    assert_eq!(a.as_deref(), anchor);
}

fn resolve_link() {
    let from = "user-guide/editor.md";
    check_link(from, Some("vim.md"), USER_GUIDE_LINK_PAGE, Some("user-guide/vim.md"), None);
    check_link(from, Some("./vim.md#options"), USER_GUIDE_LINK_PAGE, Some("user-guide/vim.md"), Some("options"));
    check_link(from, Some("../keyboard.md#editor-tabs"), USER_GUIDE_LINK_PAGE, Some("keyboard.md"), Some("editor-tabs"));
    check_link(from, Some("#splitting"), USER_GUIDE_LINK_PAGE, Some(from), Some("splitting"));
    check_link(from, Some("README.md"), USER_GUIDE_LINK_PAGE, Some(USER_GUIDE_HOME), None);
    check_link("keyboard.md", Some("user-guide/README.md"), USER_GUIDE_LINK_PAGE, Some(USER_GUIDE_HOME), None);
    check_link(
        "keyboard.md",
        Some("configuration.md#language-servers"),
        USER_GUIDE_LINK_PAGE,
        Some("configuration.md"),
        Some("language-servers"),
    );
    // Outside the guide: named for a message
    check_link(from, Some("../../README.md#requirements"), USER_GUIDE_LINK_NONE, Some("README.md"), None);
    check_link("keyboard.md", Some("architecture.md"), USER_GUIDE_LINK_NONE, Some("architecture.md"), None);
    check_link(from, Some("nope.md"), USER_GUIDE_LINK_NONE, Some("user-guide/nope.md"), None);
    check_link(from, Some("/etc/passwd"), USER_GUIDE_LINK_NONE, None, None);
    check_link(from, Some("file:///etc/passwd"), USER_GUIDE_LINK_NONE, None, None);
    check_link(from, Some(""), USER_GUIDE_LINK_NONE, None, None);
    check_link(from, None, USER_GUIDE_LINK_NONE, None, None);
    // Web
    check_link(from, Some("https://ctags.io"), USER_GUIDE_LINK_WEB, None, None);
    check_link(from, Some("mailto:a@b.c"), USER_GUIDE_LINK_WEB, None, None);
    // The application
    check_link(from, Some("lookinfiles:diagnostics"), USER_GUIDE_LINK_APP, Some("diagnostics"), None);
    check_link(from, Some("lookinfiles:diagnostics#ctags"), USER_GUIDE_LINK_APP, Some("diagnostics"), Some("ctags"));
    check_link(from, Some("lookinfiles:diagnostics#"), USER_GUIDE_LINK_APP, Some("diagnostics"), None);
    check_link(from, Some("lookinfiles:welcome"), USER_GUIDE_LINK_APP, Some("welcome"), None);
    check_link(from, Some("lookinfiles:nothing"), USER_GUIDE_LINK_NONE, None, None);
    check_link(from, Some("lookinfiles:"), USER_GUIDE_LINK_NONE, None, None);
}

/// An anchor of a lookinfiles:diagnostics link names a check
fn is_check_id(id: &str) -> bool {
    if let Some(rest) = id.strip_prefix("lsp-") {
        return !rest.is_empty(); // from lsp_config, not linked here
    }
    let i = cstr(id);
    let mut found = false;
    let mut remote = 0;
    while remote < 2 && !found {
        // SAFETY: the items, released here; a C string
        unsafe {
            let items = diagnostics_items(remote);
            found = !diagnostics_find(items, i.as_ptr()).is_null();
            gffi::g_ptr_array_unref(items.cast());
        }
        remote += 1;
    }
    found
}

fn anchor() {
    let cases = [
        ("The global mode: Notepad, Emacs or Vim", "the-global-mode-notepad-emacs-or-vim"),
        ("Go to a file: `Ctrl+P`", "go-to-a-file-ctrlp"),
        ("Saved layouts: `Alt+L`", "saved-layouts-altl"),
        ("Org-mode editing", "org-mode-editing"),
        ("snake_case and Été", "snake_case-and-été"),
        ("", ""),
    ];
    for (heading, want) in cases {
        assert_eq!(anchor_of(heading), want);
    }
}

/// TRUE when markdown has a heading whose anchor is anchor
fn has_anchor(markdown: &str, anchor: &str) -> bool {
    let (mut found, mut in_code) = (false, false);
    for line in markdown.split('\n') {
        if found {
            break;
        }
        if line.starts_with("```") {
            in_code = !in_code;
        }
        if in_code || !line.starts_with('#') {
            continue;
        }
        let t = line.trim_start_matches('#');
        if !t.starts_with(' ') {
            continue;
        }
        found = anchor_of(&t[1..]) == anchor;
    }
    found
}

/// The targets of the links of text: the regex \]\(([^)\s]+)\) of the C
/// test, run by GRegex
fn links(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let t = cstr(text);
    // SAFETY: a valid pattern, a C string; the regex and the match freed here
    unsafe {
        let re = gffi::g_regex_new(c"\\]\\(([^)\\s]+)\\)".as_ptr(), 0, 0, null_mut());
        assert!(!re.is_null());
        let mut m: *mut gffi::GMatchInfo = null_mut();
        gffi::g_regex_match(re, t.as_ptr(), 0, &mut m);
        while gffi::g_match_info_matches(m) != 0 {
            out.push(owned(gffi::g_match_info_fetch(m, 1)).unwrap());
            gffi::g_match_info_next(m, null_mut());
        }
        gffi::g_match_info_free(m);
        gffi::g_regex_unref(re);
    }
    out
}

/// Every link of the guide's own pages leads to a page of the guide (and
/// its anchor) or to the web: none is broken in the Help tab
fn guide_links() {
    let pages = guide_pages();
    let mut checked = 0u32;
    for page_i in pages.iter().filter(|p| p.starts_with("user-guide/")) {
        let text = read(Some(page_i)).unwrap();
        for href in links(&text) {
            let (kind, page, anchor) = resolve(page_i, Some(&href));
            if kind == USER_GUIDE_LINK_NONE {
                panic!("{page_i}: link {href} leads outside the guide");
            }
            if kind == USER_GUIDE_LINK_APP && anchor.as_deref().is_some_and(|a| !is_check_id(a)) {
                panic!("{page_i}: link {href}: no such check");
            }
            if let (USER_GUIDE_LINK_PAGE, Some(anchor)) = (kind, anchor.as_deref()) {
                let target = read(page.as_deref()).unwrap();
                if !has_anchor(&target, anchor) {
                    panic!("{page_i}: link {href}: no heading with that anchor");
                }
            }
            checked += 1;
        }
    }
    assert!(checked > 50);
}

/// The links of the lang translation, checked as /user_guide/guide_links
/// checks the English ones (every page must be translated). Anchors are
/// looked up in the translated target page, or in the English one when the
/// target has no translation (the reference pages).
fn check_links(lang: &str) -> u32 {
    let pages = guide_pages();
    let mut checked = 0u32;
    for page_i in pages.iter().filter(|p| p.starts_with("user-guide/")) {
        let text = match read_in(page_i, lang) {
            Some(t) => t,
            None => panic!("{page_i}: no {lang} translation of the page"),
        };
        assert!(title_of(Some(&text)).is_some());
        for href in links(&text) {
            let (kind, page, anchor) = resolve(page_i, Some(&href));
            if kind == USER_GUIDE_LINK_NONE {
                panic!("{page_i} ({lang}): link {href} leads outside the guide");
            }
            if kind == USER_GUIDE_LINK_APP && anchor.as_deref().is_some_and(|a| !is_check_id(a)) {
                panic!("{page_i} ({lang}): link {href}: no such check");
            }
            if let (USER_GUIDE_LINK_PAGE, Some(anchor)) = (kind, anchor.as_deref()) {
                let page = page.unwrap();
                let target = read_in(&page, lang).or_else(|| read(Some(&page))).unwrap();
                if !has_anchor(&target, anchor) {
                    panic!("{page_i} ({lang}): link {href}: no heading with that anchor");
                }
            }
            checked += 1;
        }
    }
    checked
}

/// g_resources_enumerate_children(), as strings (None: no such folder)
fn children(dir: &str) -> Option<Vec<String>> {
    let d = cstr(dir);
    // SAFETY: a C string; the vector freed here
    unsafe {
        let v = gio::g_resources_enumerate_children(d.as_ptr(), gio::G_RESOURCE_LOOKUP_FLAGS_NONE, null_mut());
        if v.is_null() {
            return None;
        }
        let mut out = Vec::new();
        let mut i = 0;
        while !(*v.add(i)).is_null() {
            out.push(borrowed(*v.add(i)).unwrap().to_owned());
            i += 1;
        }
        gffi::g_strfreev(v);
        Some(out)
    }
}

/// Every translation covers every page of the guide, has no page the guide
/// lacks, and its links and anchors all lead somewhere
fn translations() {
    let langs = children("/org/lookin/guide-l10n/");
    assert!(langs.is_some()); // French at least
    for l in langs.unwrap() {
        let lang = &l[..l.len() - 1]; // "fr/"
        let files = children(&format!("/org/lookin/guide-l10n/{lang}/user-guide/"));
        assert!(files.is_some());
        for f in files.unwrap() {
            let page = format!("user-guide/{f}");
            if read(Some(&page)).is_none() {
                panic!("{lang}: {page} translates no page of the guide");
            }
        }
        assert!(check_links(lang) > 50);
    }
    assert!(read_in("user-guide/README.md", "xx").is_none());
    assert!(read_in("user-guide/README.md", "../fr").is_none());
}
