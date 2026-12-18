//! Text tags that follow the theme (theme/text_tags.rs): a string value
//! may name a palette role ("@accent") or a font role ("@font_code"),
//! resolved now and remembered, set again by text_tags_refresh_all().
//! text_tag_create() and text_tag_ensure() are C wrappers of the header
//! (C-variadic) that collect the properties for text_tag_make().

use crate::theme::fonts::fonts_family;
use crate::theme::palette;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::null;

const BINDINGS_KEY: &CStr = c"text-tags-bindings";
use crate::theme::fonts::{FONT_CODE, FONT_UI};
const LOG_LEVEL_WARNING: c_int = gtk4::glib::ffi::G_LOG_LEVEL_WARNING as c_int;

extern "C" {
    fn g_log(domain: *const c_char, level: c_int, format: *const c_char, ...);
}

/// A property set from a role
struct Binding {
    property: CString,
    /// "@accent"
    role: CString,
}

type Bindings = Vec<Binding>;

thread_local! {
    /// Tags with bindings (weak references: dropped when finalized)
    static BOUND: RefCell<Vec<*mut gobject::GObject>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "C" fn on_tag_finalized(_data: *mut c_void, where_: *mut gobject::GObject) {
    BOUND.with(|b| {
        let mut b = b.borrow_mut();
        // g_ptr_array_remove_fast(): the last one takes its place
        if let Some(i) = b.iter().position(|&t| t == where_) {
            b.swap_remove(i);
        }
    });
}

unsafe extern "C" fn bindings_free(p: *mut c_void) {
    drop(Box::from_raw(p as *mut Bindings));
}

/// "@role" -> its current value, None if s is not a role
fn resolve(s: &[u8]) -> Option<CString> {
    if s.first() != Some(&b'@') {
        return None;
    }
    match s {
        b"@font_code" => Some(crate::glib::cstring(fonts_family(FONT_CODE).as_bytes())),
        b"@font_ui" => Some(crate::glib::cstring(fonts_family(FONT_UI).as_bytes())),
        b"@font_serif" => Some(c"serif".to_owned()),
        _ => palette::lookup(&s[1..]).map(|r| crate::glib::cstring(&crate::glib::static_str(palette::palette_color(r as c_int)))),
    }
}

/// "@role" -> its current value, None if s is not a role
pub fn text_tags_resolve(s: &str) -> Option<String> {
    resolve(s.as_bytes()).map(|v| v.to_string_lossy().into_owned())
}

/// Set a string-valued property (string or GdkRGBA) from a value
unsafe fn set_string_property(tag: *mut gtk::GtkTextTag, pspec: *mut gobject::GParamSpec, value: *const c_char) {
    let object = tag as *mut gobject::GObject;
    if (*pspec).value_type == gtk4::gdk::ffi::gdk_rgba_get_type() {
        let mut rgba = std::mem::zeroed::<gtk4::gdk::ffi::GdkRGBA>();
        if !value.is_null() && gtk4::gdk::ffi::gdk_rgba_parse(&mut rgba, value) != 0 {
            gobject::g_object_set(object, (*pspec).name, &rgba as *const _, null::<c_char>());
        }
    } else {
        gobject::g_object_set(object, (*pspec).name, value, null::<c_char>());
    }
}

unsafe fn bind(tag: *mut gtk::GtkTextTag, property: &CStr, role: &CStr) {
    let object = tag as *mut gobject::GObject;
    let mut bindings = gobject::g_object_get_data(object, BINDINGS_KEY.as_ptr()) as *mut Bindings;
    if bindings.is_null() {
        bindings = Box::into_raw(Box::default());
        gobject::g_object_set_data_full(object, BINDINGS_KEY.as_ptr(), bindings.cast(), Some(bindings_free));
        BOUND.with(|b| b.borrow_mut().push(object));
        gobject::g_object_weak_ref(object, Some(on_tag_finalized), std::ptr::null_mut());
    }
    let bindings = &mut *bindings;
    if let Some(b) = bindings.iter_mut().find(|b| b.property.as_c_str() == property) {
        b.role = role.to_owned();
        return;
    }
    bindings.push(Binding { property: property.to_owned(), role: role.to_owned() });
}

/// What text_tag_create() and text_tag_ensure() do, with the properties
/// collected by their C wrappers (text_tags.rs)
///
/// # Safety
/// `buffer` is a GtkTextBuffer; `names` and `values` hold n entries (names
/// of GtkTextTag properties, their values, strings for string and GdkRGBA
/// ones); stop_name and stop_error NULL or C strings.
pub unsafe extern "C" fn text_tag_make(
    buffer: *mut gtk::GtkTextBuffer,
    name: *const c_char,
    ensure: glib::gboolean,
    n: u32,
    names: *const *const c_char,
    values: *const gobject::GValue,
    stop_name: *const c_char,
    stop_error: *const c_char,
) -> *mut gtk::GtkTextTag {
    if ensure != 0 {
        let tag = gtk::gtk_text_tag_table_lookup(gtk::gtk_text_buffer_get_tag_table(buffer), name);
        if !tag.is_null() {
            return tag;
        }
    }
    let tag = gtk::gtk_text_buffer_create_tag(buffer, name, null::<c_char>());
    let klass = (*(tag as *mut gobject::GTypeInstance)).g_class as *mut gobject::GObjectClass;
    for i in 0..n as usize {
        let property = *names.add(i);
        let value = values.add(i);
        let pspec = gobject::g_object_class_find_property(klass, property);
        let ty = (*pspec).value_type;
        if ty == gobject::G_TYPE_STRING || ty == gtk4::gdk::ffi::gdk_rgba_get_type() {
            let v = gobject::g_value_get_string(value);
            let resolved = if v.is_null() { None } else { resolve(CStr::from_ptr(v).to_bytes()) };
            if resolved.is_some() {
                bind(tag, CStr::from_ptr(property), CStr::from_ptr(v));
            }
            set_string_property(tag, pspec, resolved.as_deref().map_or(v, CStr::as_ptr));
        } else {
            gobject::g_object_set_property(tag as *mut gobject::GObject, property, value);
        }
    }
    if !stop_name.is_null() {
        g_log(null(), LOG_LEVEL_WARNING, c"text_tag_create: no property \"%s\"".as_ptr(), stop_name);
    } else if !stop_error.is_null() {
        g_log(null(), LOG_LEVEL_WARNING, c"text_tag_create: %s".as_ptr(), stop_error);
    }
    tag
}

/// text_tag_make() on a buffer of gtk4-rs: the properties names[i] set to
/// values[i] (of the properties' types; strings for string and GdkRGBA
/// ones); stop_name, a property not found that ended the list, is warned
/// about
pub fn text_tag_make_values(buffer: &gtk4::TextBuffer, name: &CStr, ensure: bool, names: &[&CStr],
                            values: &[gtk4::glib::Value], stop_name: Option<&CStr>) -> gtk4::TextTag {
    use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
    let n = names.len().min(values.len());
    let names: Vec<*const c_char> = names.iter().map(|n| n.as_ptr()).collect();
    // SAFETY: a live buffer; n property names and values (glib::Value is
    // a transparent GValue); C strings
    unsafe {
        let tag = text_tag_make(buffer.to_glib_none().0, name.as_ptr(), ensure as glib::gboolean, n as u32,
                                names.as_ptr(), values.as_ptr().cast::<gobject::GValue>(),
                                stop_name.map_or(null(), CStr::as_ptr), null());
        from_glib_none(tag)
    }
}

/// Resolve the role values of every tag made by text_tag_create() again
pub extern "C" fn text_tags_refresh_all() {
    // By index on the live list, as setting a property may run code that
    // makes or frees tags (no borrow is held across it)
    let mut i = 0;
    while let Some(tag) = BOUND.with(|b| b.borrow().get(i).copied()) {
        i += 1;
        // SAFETY: a live tag (the weak reference drops finalized ones)
        unsafe {
            let bindings = gobject::g_object_get_data(tag, BINDINGS_KEY.as_ptr()) as *const Bindings;
            let Some(bindings) = bindings.as_ref() else { continue };
            let klass = (*(tag as *mut gobject::GTypeInstance)).g_class as *mut gobject::GObjectClass;
            for b in bindings {
                let pspec = gobject::g_object_class_find_property(klass, b.property.as_ptr());
                if let Some(value) = resolve(b.role.as_bytes()) {
                    if !pspec.is_null() {
                        set_string_property(tag as *mut gtk::GtkTextTag, pspec, value.as_ptr());
                    }
                }
            }
        }
    }
}
