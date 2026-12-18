//! text_tags (rust/lookin/src/theme/text_tags.rs): text tags whose colours and fonts are palette / font
//! roles, set again after a theme change. Headless.

use crate::support::{assert_expected_messages, cstr, expect_message, owned, Suite};
use gtk4::ffi as gtk;
use gtk4::glib::gobject_ffi as gobject;
use lookin::theme::fonts::{fonts_family, fonts_reset, fonts_set};
use lookin::theme::palette::{palette_default, palette_reset, palette_set, ROLES};
use lookin::theme::text_tags::{text_tag_create, text_tags_refresh_all, text_tags_resolve, TagVal};
use std::ffi::{c_int, CStr, CString};

pub const SUITE: Suite = Suite {
    name: "text_tags",
    display: false,
    cases: &[
        ("resolve", resolve),
        ("create_and_refresh", create_and_refresh),
        ("bindings", bindings),
        ("unknown_property", unknown_property),
    ],
    ..Suite::BASE
};

// FontRole (theme/fonts.rs)
use lookin::theme::fonts::FONT_CODE;

/// PAL_<NAME> (src/theme/palette.h): the index of the role in ROLES
fn pal(name: &str) -> c_int {
    ROLES.iter().position(|r| r.0.to_str() == Ok(name)).expect("a role") as c_int
}

/// A property value of text_tag_create()
#[derive(Clone, Copy)]
enum V<'a> {
    S(&'a str),
    I(i32),
    D(f64),
}

/// text_tag_create() (ensure false) / text_tag_ensure() (true): string
/// and GdkRGBA properties as strings, the others of their type; an
/// unknown property ends the list
fn tag_make(buf: *mut gtk::GtkTextBuffer, name: Option<&str>, ensure: bool, props: &[(&str, V)]) -> *mut gtk::GtkTextTag {
    let name = name.map(cstr);
    let pnames: Vec<CString> = props.iter().map(|p| cstr(p.0)).collect();
    let svalues: Vec<Option<CString>> = props.iter().map(|p| if let V::S(s) = p.1 { Some(cstr(s)) } else { None }).collect();
    let values: Vec<(&CStr, TagVal)> = props
        .iter()
        .enumerate()
        .map(|(i, (_, v))| {
            (pnames[i].as_c_str(), match v {
                V::S(_) => TagVal::S(svalues[i].as_deref().unwrap()),
                V::I(n) => TagVal::I(*n),
                V::D(d) => TagVal::D(*d),
            })
        })
        .collect();
    // SAFETY: a live buffer
    let buffer: gtk4::TextBuffer = unsafe { gtk4::glib::translate::from_glib_none(buf) };
    let tag = text_tag_create(&buffer, name.as_deref(), ensure, &values);
    gtk4::glib::object::ObjectType::as_ptr(&tag)
}

fn create(buf: *mut gtk::GtkTextBuffer, name: Option<&str>, props: &[(&str, V)]) -> *mut gtk::GtkTextTag {
    tag_make(buf, name, false, props)
}

fn ensure(buf: *mut gtk::GtkTextBuffer, name: &str, props: &[(&str, V)]) -> *mut gtk::GtkTextTag {
    tag_make(buf, Some(name), true, props)
}

fn get_value(tag: *mut gtk::GtkTextTag, property: &str, ty: glib::ffi::GType) -> gobject::GValue {
    let p = cstr(property);
    // SAFETY: a live tag and one of its properties of type ty
    unsafe {
        let mut v: gobject::GValue = std::mem::zeroed();
        gobject::g_value_init(&mut v, ty);
        gobject::g_object_get_property(tag.cast(), p.as_ptr(), &mut v);
        v
    }
}

fn tag_string(tag: *mut gtk::GtkTextTag, property: &str) -> Option<String> {
    let mut v = get_value(tag, property, gobject::G_TYPE_STRING);
    // SAFETY: a string GValue, copied then unset
    unsafe {
        let s = owned(gobject::g_value_dup_string(&v));
        gobject::g_value_unset(&mut v);
        s
    }
}

fn tag_int(tag: *mut gtk::GtkTextTag, property: &str) -> i32 {
    let mut v = get_value(tag, property, gobject::G_TYPE_INT);
    // SAFETY: an int GValue
    unsafe {
        let n = gobject::g_value_get_int(&v);
        gobject::g_value_unset(&mut v);
        n
    }
}

fn tag_bool(tag: *mut gtk::GtkTextTag, property: &str) -> bool {
    let mut v = get_value(tag, property, gobject::G_TYPE_BOOLEAN);
    // SAFETY: a boolean GValue
    unsafe {
        let b = gobject::g_value_get_boolean(&v) != 0;
        gobject::g_value_unset(&mut v);
        b
    }
}

fn tag_double(tag: *mut gtk::GtkTextTag, property: &str) -> f64 {
    let mut v = get_value(tag, property, gobject::G_TYPE_DOUBLE);
    // SAFETY: a double GValue
    unsafe {
        let d = gobject::g_value_get_double(&v);
        gobject::g_value_unset(&mut v);
        d
    }
}

/// "#rrggbb" of a GdkRGBA property (set)
fn tag_color(tag: *mut gtk::GtkTextTag, property: &str) -> String {
    // SAFETY: GdkRGBA's type
    let mut v = get_value(tag, property, unsafe { gtk4::gdk::ffi::gdk_rgba_get_type() });
    // SAFETY: a boxed GdkRGBA GValue
    unsafe {
        let c = gobject::g_value_get_boxed(&v) as *const gtk4::gdk::ffi::GdkRGBA;
        assert!(!c.is_null());
        let hex = format!(
            "#{:02x}{:02x}{:02x}",
            ((*c).red * 255.0 + 0.5) as u32,
            ((*c).green * 255.0 + 0.5) as u32,
            ((*c).blue * 255.0 + 0.5) as u32
        );
        gobject::g_value_unset(&mut v);
        hex
    }
}

fn resolve_of(s: &str) -> Option<String> {
    text_tags_resolve(s)
}

fn st(text: &std::ffi::CStr) -> Option<&str> {
    text.to_str().ok()
}

fn set_color(role: &str, value: &str) {
    palette_set(pal(role), value.as_bytes());
}

fn buffer() -> *mut gtk::GtkTextBuffer {
    // SAFETY: a new buffer with its own tag table
    unsafe { gtk::gtk_text_buffer_new(std::ptr::null_mut()) }
}

fn unref<T>(o: *mut T) {
    // SAFETY: a reference the case owns
    unsafe { gobject::g_object_unref(o.cast()) };
}

fn resolve() {
    palette_reset();
    fonts_reset();
    assert_eq!(resolve_of("@accent").as_deref(), st(palette_default(pal("accent"))));
    assert_eq!(resolve_of("@font_code"), Some(fonts_family(FONT_CODE)));
    assert_eq!(resolve_of("@nope"), None);
    assert_eq!(resolve_of("#123456"), None);
}

fn create_and_refresh() {
    palette_reset();
    fonts_reset();
    let buf = buffer();
    let tag = create(
        buf,
        Some("t"),
        &[
            ("foreground", V::S("@accent")),
            ("weight", V::I(700)),
            ("family", V::S("@font_code")),
            ("underline-rgba", V::S("@error")),
            ("paragraph-background", V::S("#102030")),
        ],
    );
    assert_eq!(tag_int(tag, "weight"), 700);
    assert_eq!(Some(tag_color(tag, "foreground-rgba").as_str()), st(palette_default(pal("accent"))));
    assert_eq!(tag_string(tag, "family"), Some(fonts_family(FONT_CODE)));

    // Theme change: roles follow, literal values stay
    set_color("accent", "#ff0000");
    set_color("error", "#00ff00");
    fonts_set(FONT_CODE, Some(b"Hack"), 0);
    text_tags_refresh_all();
    assert_eq!(tag_color(tag, "foreground-rgba"), "#ff0000");
    assert_eq!(tag_color(tag, "underline-rgba"), "#00ff00");
    assert_eq!(tag_string(tag, "family").as_deref(), Some("Hack"));
    assert_eq!(tag_color(tag, "paragraph-background-rgba"), "#102030");

    // ensure: an existing tag is returned as is
    assert!(ensure(buf, "t", &[("foreground", V::S("@fg"))]) == tag);
    let other = ensure(buf, "u", &[("background", V::S("@bg_view"))]);
    assert!(other != tag);

    // A finalized tag is forgotten (no crash on refresh)
    unref(buf);
    text_tags_refresh_all();
    palette_reset();
    fonts_reset();
}

fn bindings() {
    palette_reset();
    fonts_reset();
    let buf = buffer();
    // The same property twice: the last role is the one refreshed
    let twice = create(buf, None, &[("foreground", V::S("@accent")), ("foreground", V::S("@error"))]);
    // A literal after a role: set now, but the role is still remembered
    let literal = create(buf, None, &[("background", V::S("@accent")), ("background", V::S("#010203"))]);
    assert_eq!(tag_color(literal, "background-rgba"), "#010203");
    set_color("accent", "#0000ff");
    set_color("error", "#00ff00");
    text_tags_refresh_all();
    assert_eq!(tag_color(twice, "foreground-rgba"), "#00ff00");
    assert_eq!(tag_color(literal, "background-rgba"), "#0000ff");
    // A colour that does not parse leaves a GdkRGBA property unset
    let bad = create(buf, None, &[("underline-rgba", V::S("not a colour")), ("scale", V::D(2.0))]);
    assert!(!tag_bool(bad, "underline-rgba-set"));
    assert_eq!(tag_double(bad, "scale"), 2.0);
    unref(buf);
    palette_reset();
}

fn unknown_property() {
    let buf = buffer();
    // Warned about; the list ends there
    expect_message(None, glib::ffi::G_LOG_LEVEL_WARNING, "text_tag_create: no property \"nosuch\"");
    let tag = create(buf, Some("w"), &[("weight", V::I(800)), ("nosuch", V::S("x")), ("weight", V::I(300))]);
    assert_expected_messages();
    assert_eq!(tag_int(tag, "weight"), 800);
    unref(buf);
}
