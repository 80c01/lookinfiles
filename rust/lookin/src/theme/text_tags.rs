//! Text tags that follow the theme (theme/text_tags.rs): a string value
//! may name a palette role ("@accent") or a font role ("@font_code"),
//! resolved now and remembered, set again by text_tags_refresh_all().
//! text_tag_create() makes a tag (or finds it) with its properties.

use crate::theme::fonts::fonts_family;
use crate::theme::fonts::{FONT_CODE, FONT_UI};
use crate::theme::palette;
use gtk4::glib::{self, prelude::*};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, CStr};

extern "C" {
    fn g_log(domain: *const c_char, level: c_int, format: *const c_char, ...);
}

/// A warning of the default domain (as g_warning() in C)
fn warn(message: &str) {
    let m = crate::glib::cstring(message.as_bytes());
    // SAFETY: a format and a C string for its %s
    unsafe {
        g_log(std::ptr::null(), glib::ffi::G_LOG_LEVEL_WARNING as c_int, c"%s".as_ptr(), m.as_ptr());
    }
}

/// A property value of a text tag: a string (a role such as "@accent"
/// too), a number of the property's type
#[derive(Clone, Copy, Debug)]
pub enum TagVal<'a> {
    S(&'a CStr),
    I(i32),
    D(f64),
}

/// The tags with bindings: their properties set from a role ("@accent"),
/// the last role of each property
struct Bound {
    tag: glib::WeakRef<gtk4::TextTag>,
    bindings: Vec<(String, String)>,
}

thread_local! {
    /// By the tag's address; an entry leaves when its tag is finalized
    static BOUND: RefCell<HashMap<usize, Bound>> = RefCell::new(HashMap::new());
}

/// "@role" -> its current value, None if s is not a role
fn resolve(s: &[u8]) -> Option<String> {
    if s.first() != Some(&b'@') {
        return None;
    }
    match s {
        b"@font_code" => Some(fonts_family(FONT_CODE)),
        b"@font_ui" => Some(fonts_family(FONT_UI)),
        b"@font_serif" => Some("serif".to_owned()),
        _ => palette::palette_lookup(&s[1..]).map(|r| palette::palette_color(r as c_int).as_str().to_owned()),
    }
}

/// "@role" -> its current value, None if s is not a role
pub fn text_tags_resolve(s: &str) -> Option<String> {
    resolve(s.as_bytes())
}

/// Set a string-valued property (string or GdkRGBA) from a value; a colour
/// that does not parse leaves it
fn set_string_property(tag: &gtk4::TextTag, pspec: &glib::ParamSpec, value: Option<&str>) {
    if pspec.value_type() == gtk4::gdk::RGBA::static_type() {
        if let Some(rgba) = value.and_then(|v| gtk4::gdk::RGBA::parse(v).ok()) {
            tag.set_property(pspec.name(), rgba);
        }
    } else {
        tag.set_property(pspec.name(), value);
    }
}

fn bind(tag: &gtk4::TextTag, property: &str, role: &str) {
    let key = tag.as_ptr() as usize;
    let added = BOUND.with(|b| {
        let mut b = b.borrow_mut();
        let entry = b.entry(key).or_insert_with(|| Bound { tag: glib::WeakRef::new(), bindings: Vec::new() });
        let added = entry.tag.upgrade().as_ref() != Some(tag);
        if added {
            entry.tag.set(Some(tag));
            entry.bindings.clear();
        }
        match entry.bindings.iter_mut().find(|(p, _)| p == property) {
            Some(b) => b.1 = role.to_owned(),
            None => entry.bindings.push((property.to_owned(), role.to_owned())),
        }
        added
    });
    if added {
        tag.add_weak_ref_notify_local(move || {
            BOUND.with(|b| {
                let mut b = b.borrow_mut();
                // Not a newer tag at the same address
                if b.get(&key).is_some_and(|e| e.tag.upgrade().is_none()) {
                    b.remove(&key);
                }
            });
        });
    }
}

/// The value of a property of type ty (a string one for GdkRGBA)
fn tag_value(ty: glib::Type, value: TagVal) -> glib::Value {
    if ty == glib::Type::STRING || ty == gtk4::gdk::RGBA::static_type() {
        return match value {
            TagVal::S(s) => s.to_str().unwrap_or_default().to_value(),
            _ => None::<&str>.to_value(),
        };
    }
    let (i, d) = match value {
        TagVal::I(i) => (i, i as f64),
        TagVal::D(d) => (d as i32, d),
        TagVal::S(_) => (0, 0.0),
    };
    if ty == glib::Type::F64 {
        d.to_value()
    } else if ty == glib::Type::F32 {
        (d as f32).to_value()
    } else if ty == glib::Type::BOOL {
        (i != 0).to_value()
    } else if ty.is_a(glib::Type::ENUM) {
        glib::EnumClass::with_type(ty).and_then(|c| c.to_value(i)).unwrap_or_else(|| glib::Value::from_type(ty))
    } else if ty == glib::Type::U32 {
        (i as u32).to_value()
    } else {
        i.to_value()
    }
}

/// The tag name of buffer (with ensure: the one there is, as is) with the
/// properties of props, names of GtkTextTag properties: string and
/// GdkRGBA values may be roles, followed on theme changes. An unknown
/// property is warned about and ends the list.
pub fn text_tag_create(buffer: &gtk4::TextBuffer, name: Option<&CStr>, ensure: bool, props: &[(&CStr, TagVal)])
                       -> gtk4::TextTag {
    let name = name.map(|n| n.to_str().unwrap_or_default());
    let table = buffer.tag_table();
    if ensure {
        if let Some(tag) = name.and_then(|n| table.lookup(n)) {
            return tag;
        }
    }
    // As gtk_text_tag_new() (TextTag::new() wants GTK set up from Rust)
    let tag: gtk4::TextTag = glib::Object::builder().property("name", name).build();
    if !table.add(&tag) {
        // GTK warned: a tag of that name is there
        if let Some(there) = name.and_then(|n| table.lookup(n)) {
            return there;
        }
    }
    for &(pname, value) in props {
        let pname = pname.to_str().unwrap_or_default();
        let Some(pspec) = tag.find_property(pname) else {
            warn(&format!("text_tag_create: no property \"{pname}\""));
            break;
        };
        let ty = pspec.value_type();
        if ty == glib::Type::STRING || ty == gtk4::gdk::RGBA::static_type() {
            let v = match value {
                TagVal::S(s) => s.to_str().ok(),
                _ => None,
            };
            let resolved = v.and_then(|v| resolve(v.as_bytes()));
            if let (Some(v), Some(_)) = (v, &resolved) {
                bind(&tag, pname, v);
            }
            set_string_property(&tag, &pspec, resolved.as_deref().or(v));
        } else {
            tag.set_property_from_value(pname, &tag_value(ty, value));
        }
    }
    tag
}

/// Resolve the role values of every tag made by text_tag_create() again
pub fn text_tags_refresh_all() {
    // The tags first: setting a property may run code that makes or frees
    // tags (no borrow is held across it)
    let tags: Vec<_> = BOUND.with(|b| b.borrow().values().map(|e| (e.tag.clone(), e.bindings.clone())).collect());
    for (tag, bindings) in tags {
        let Some(tag) = tag.upgrade() else { continue };
        for (property, role) in &bindings {
            if let (Some(value), Some(pspec)) = (resolve(role.as_bytes()), tag.find_property(property)) {
                set_string_property(&tag, &pspec, Some(&value));
            }
        }
    }
}
