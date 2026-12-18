//! text_tags (rust/lookin/src/theme/text_tags.rs, its C-variadic wrappers in
//! text_tags.h): text tags whose colours and fonts are palette / font
//! roles, set again after a theme change. Headless.

use crate::support::{assert_expected_messages, borrowed, cstr, expect_message, owned, Suite};
use gtk4::ffi as gtk;
use gtk4::glib::gobject_ffi as gobject;
use lookin::theme::fonts::{fonts_family, fonts_reset, fonts_set};
use lookin::theme::palette::{palette_default, palette_reset, palette_set, ROLES};
use lookin::theme::text_tags::{text_tag_make, text_tags_refresh_all, text_tags_resolve};
use std::ffi::{c_char, c_int, CString};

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

// FontRole (src/theme/fonts.h)
use lookin::theme::fonts::FONT_CODE;

/// PAL_<NAME> (src/theme/palette.h): the index of the role in ROLES
fn pal(name: &str) -> c_int {
    ROLES.iter().position(|r| r.0.to_str() == Ok(name)).expect("a role") as c_int
}

/// A property value, as the C-variadic text_tag_create() takes it
#[derive(Clone, Copy)]
enum V<'a> {
    S(&'a str),
    I(i32),
    D(f64),
}

/// text_tag_create() (ensure false) / text_tag_ensure() (true) of
/// text_tags.h: the properties collected as text_tag_make_valist() does
/// (string and GdkRGBA properties as strings, the others of their type; an
/// unknown property ends the list), then text_tag_make()
fn tag_make(buf: *mut gtk::GtkTextBuffer, name: Option<&str>, ensure: bool, props: &[(&str, V)]) -> *mut gtk::GtkTextTag {
    let name = name.map(cstr);
    let pnames: Vec<CString> = props.iter().map(|p| cstr(p.0)).collect();
    let svalues: Vec<Option<CString>> = props.iter().map(|p| if let V::S(s) = p.1 { Some(cstr(s)) } else { None }).collect();
    // SAFETY: the GObject C API on a live buffer; the strings live until the
    // tag is made; the values are unset after
    unsafe {
        let klass = gobject::g_type_class_ref(gtk::gtk_text_tag_get_type()) as *mut gobject::GObjectClass;
        let mut names: Vec<*const c_char> = Vec::new();
        let mut values: Vec<gobject::GValue> = Vec::new();
        let mut stop_name: *const c_char = std::ptr::null();
        for (i, (_, value)) in props.iter().enumerate() {
            let pspec = gobject::g_object_class_find_property(klass, pnames[i].as_ptr());
            if pspec.is_null() {
                stop_name = pnames[i].as_ptr();
                break;
            }
            let ty = (*pspec).value_type;
            let mut v: gobject::GValue = std::mem::zeroed();
            if ty == gobject::G_TYPE_STRING || ty == gtk4::gdk::ffi::gdk_rgba_get_type() {
                gobject::g_value_init(&mut v, gobject::G_TYPE_STRING);
                gobject::g_value_set_static_string(&mut v, svalues[i].as_ref().map_or(std::ptr::null(), |s| s.as_ptr()));
            } else {
                gobject::g_value_init(&mut v, ty);
                match (gobject::g_type_fundamental(ty), value) {
                    (gobject::G_TYPE_DOUBLE, V::D(d)) => gobject::g_value_set_double(&mut v, *d),
                    (gobject::G_TYPE_ENUM, V::I(n)) => gobject::g_value_set_enum(&mut v, *n),
                    (gobject::G_TYPE_INT, V::I(n)) => gobject::g_value_set_int(&mut v, *n),
                    _ => panic!("a value of the property's type"),
                }
            }
            names.push(pnames[i].as_ptr());
            values.push(v);
        }
        let tag = text_tag_make(
            buf,
            name.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()),
            ensure.into(),
            names.len() as u32,
            names.as_ptr(),
            values.as_ptr(),
            stop_name,
            std::ptr::null(),
        );
        for v in values.iter_mut() {
            gobject::g_value_unset(v);
        }
        gobject::g_type_class_unref(klass.cast());
        tag
    }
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

fn resolve_of(s: Option<&str>) -> Option<&'static str> {
    let c = s.map(cstr);
    // SAFETY: NULL or a C string; the result is NULL or static
    unsafe { borrowed(text_tags_resolve(c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()))) }
}

fn st(p: *const c_char) -> Option<&'static str> {
    // SAFETY: a static string of the palette or fonts
    unsafe { borrowed(p) }
}

fn set_color(role: &str, value: &str) {
    let v = cstr(value);
    // SAFETY: a C string
    unsafe { palette_set(pal(role), v.as_ptr()) };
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
    assert_eq!(resolve_of(Some("@accent")), st(palette_default(pal("accent"))));
    assert_eq!(resolve_of(Some("@font_code")), st(fonts_family(FONT_CODE)));
    assert_eq!(resolve_of(Some("@nope")), None);
    assert_eq!(resolve_of(Some("#123456")), None);
    assert_eq!(resolve_of(None), None);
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
    assert_eq!(tag_string(tag, "family").as_deref(), st(fonts_family(FONT_CODE)));

    // Theme change: roles follow, literal values stay
    set_color("accent", "#ff0000");
    set_color("error", "#00ff00");
    // SAFETY: a C string
    unsafe { fonts_set(FONT_CODE, c"Hack".as_ptr(), 0) };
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
