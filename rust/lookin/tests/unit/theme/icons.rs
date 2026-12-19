//! Unit tests of icons (rust/lookin/src/theme/icons.rs): the bundled icon
//! first (with the icon set's names before it), fallbacks ending with a
//! GTK built-in, a button's content kept in place when it has the same
//! shape, the file-type colour class replaced, glyphs (known, bundled
//! Adwaita names in grey, unknown), the 16 px paintables and the icons put
//! in a text buffer with a tag. Needs a display: skipped without one.

use crate::support::display::{no_display, painted, render, window};
use crate::support::{borrowed, cstr, owned, Suite};
use gtk4::ffi as g;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::translate::FromGlibPtrNone;
use gtk4::prelude::*;
use lookin::theme::icons::*;
use std::ffi::CString;
use std::mem::MaybeUninit;
use std::ptr::null;

pub const SUITE: Suite = Suite {
    name: "icons",
    display: true,
    cases: &[
        ("images", images),
        ("button", button),
        ("file_types", file_types),
        ("glyphs", glyphs),
        ("paintables", paintables),
    ],
    ..Suite::BASE
};

type W = *mut g::GtkWidget;

fn c(s: &str) -> CString {
    cstr(s)
}

/// The floating reference of a new widget sunk (g_object_ref_sink())
fn sink(w: W) -> W {
    // SAFETY: a new widget
    unsafe { gobject::g_object_ref_sink(w.cast()) };
    w
}

fn unref<T>(p: *mut T) {
    // SAFETY: a reference the case holds
    unsafe { gobject::g_object_unref(p.cast()) };
}

fn is_a(w: W, t: glib::ffi::GType) -> bool {
    // SAFETY: NULL or a GObject
    !w.is_null() && unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) } != 0
}

/// The icon names of image
fn names(image: W) -> String {
    // SAFETY: image is a GtkImage
    unsafe {
        let icon = g::gtk_image_get_gicon(image.cast());
        if icon.is_null() {
            String::new()
        } else {
            owned(gtk4::gio::ffi::g_icon_to_string(icon)).unwrap()
        }
    }
}

/// The names asked for, in order (GThemedIcon adds the plain names of the
/// symbolic ones after them)
#[track_caller]
fn assert_names(image: W, expected: &str) {
    let got = names(image);
    if !got.starts_with(expected) {
        assert_eq!(got, expected);
    }
}

fn label_text(w: W) -> Option<&'static str> {
    // SAFETY: w is a GtkLabel; its text lives while the case holds it
    unsafe { borrowed(g::gtk_label_get_text(w.cast())) }
}

fn last_child(w: W) -> W {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_last_child(w) }
}

fn has_class(w: W, class: &str) -> bool {
    let cl = c(class);
    // SAFETY: a live widget, a C string
    unsafe { g::gtk_widget_has_css_class(w, cl.as_ptr()) != 0 }
}

fn images() {
    if no_display() {
        return;
    }
    let add = c("list-add");
    // SAFETY: C strings; GTK is started
    let image = sink(unsafe { icon_image_new(add.as_ptr()) });
    assert_names(image, ". GThemedIcon lookin-set-list-add-symbolic lookin-set-list-add lookin-list-add-symbolic");
    unref(image);
    // Not bundled: the theme's name, then the fallbacks
    let swap = c("swap-horizontal");
    // SAFETY: as above
    let image = sink(unsafe { icon_image_new(swap.as_ptr()) });
    let got = names(image);
    if !got.starts_with(". GThemedIcon lookin-")
        && !got.starts_with(". GThemedIcon swap-horizontal-symbolic object-flip-horizontal-symbolic view-dual-symbolic")
    {
        assert_eq!(got, "the fallbacks");
    }
    unref(image);
    let folder = c("folder");
    // SAFETY: as above
    unsafe {
        let label = sink(icon_label_new(folder.as_ptr(), null()));
        assert!(is_a(g::gtk_widget_get_first_child(label), g::gtk_image_get_type()));
        assert!(g::gtk_widget_get_next_sibling(g::gtk_widget_get_first_child(label)).is_null());
        unref(label);
        let files = c("Files");
        let label = sink(icon_label_new(folder.as_ptr(), files.as_ptr()));
        assert_eq!(label_text(last_child(label)), Some("Files"));
        unref(label);
    }
}

fn button() {
    if no_display() {
        return;
    }
    let (add, add_t, del, folder, open, close) = (c("list-add"), c("Add"), c("edit-delete"), c("folder"), c("Open"), c("Close"));
    // SAFETY: C strings; GTK is started; the button is held by the case
    unsafe {
        let button = sink(icon_button_new(add.as_ptr(), add_t.as_ptr()));
        assert_eq!(g::gtk_widget_get_focusable(button), 0);
        assert_eq!(g::gtk_button_get_has_frame(button.cast()), 0);
        assert_eq!(borrowed(g::gtk_widget_get_tooltip_text(button)), Some("Add"));
        // Same shape: the child kept, its icon changed
        let child = g::gtk_button_get_child(button.cast());
        icon_button_set_content(button, del.as_ptr(), null());
        assert!(g::gtk_button_get_child(button.cast()) == child);
        assert_names(child, ". GThemedIcon lookin-set-edit-delete-symbolic lookin-set-edit-delete lookin-edit-delete-symbolic");
        // Another shape: a new child with a label, then kept with its text
        icon_button_set_content(button, folder.as_ptr(), open.as_ptr());
        let child = g::gtk_button_get_child(button.cast());
        assert!(is_a(child, g::gtk_box_get_type()));
        icon_button_set_content(button, add.as_ptr(), close.as_ptr());
        assert!(g::gtk_button_get_child(button.cast()) == child);
        assert_eq!(label_text(last_child(child)), Some("Close"));
        unref(button);
    }
}

/// The "ft-" colour classes of the image
fn ft_classes(image: W) -> Vec<String> {
    use gtk4::prelude::*;
    // SAFETY: a live widget, borrowed for the call
    let w: gtk4::glib::translate::Borrowed<gtk4::Widget> = unsafe { gtk4::glib::translate::from_glib_borrow(image) };
    w.css_classes().iter().filter(|c| c.starts_with("ft-")).map(|c| c.to_string()).collect()
}

fn file_types() {
    if no_display() {
        return;
    }
    let (main_c, remote, readme, py) = (c("main.c"), c("remote-connected"), c("README.md"), c("x.py"));
    // SAFETY: C strings; GTK is started; the widgets are held by the case
    unsafe {
        let image = sink(file_type_image_new());
        assert!(has_class(image, "file-type-icon"));
        file_type_image_set(image, main_c.as_ptr(), 0);
        assert_names(image, ". GThemedIcon lookin-set-ft-c-symbolic lookin-set-ft-c lookin-ft-c-symbolic");
        assert!(has_class(image, "ft-blue"));
        // The colour class replaced
        glyph_image_set(image, remote.as_ptr());
        assert!(!has_class(image, "ft-blue"));
        assert!(has_class(image, "ft-green"));
        file_type_image_set(image, readme.as_ptr(), 0);
        assert!(!has_class(image, "ft-green"));
        assert_eq!(ft_classes(image).len(), 1);
        unref(image);
        let label = sink(file_type_label_new(py.as_ptr(), py.as_ptr()));
        assert_eq!(label_text(last_child(label)), Some("x.py"));
        unref(label);
    }
}

fn exists(glyph: Option<&str>) -> bool {
    let g = glyph.map(c);
    // SAFETY: NULL or a C string
    unsafe { glyph_exists(g.as_ref().map_or(null(), |g| g.as_ptr())) != 0 }
}

fn glyphs() {
    if no_display() {
        return;
    }
    assert!(exists(Some("folder")));
    assert!(exists(Some("starred")));
    assert!(!exists(Some("no-such-glyph")));
    assert!(!exists(Some("")));
    assert!(!exists(None));
    assert!(!exists(Some("a/b")));
    let (remote, starred, none, home, home_t) = (c("remote-connected"), c("starred"), c("no-such-glyph"), c("home"), c("Home"));
    // SAFETY: C strings; GTK is started; the widgets are held by the case
    unsafe {
        let image = sink(glyph_image_new(remote.as_ptr()));
        assert!(has_class(image, "ft-green"));
        glyph_image_set(image, starred.as_ptr());
        assert!(has_class(image, "ft-grey_light"));
        assert!(!has_class(image, "ft-green"));
        // Unknown: the last glyph ("unknown", white)
        glyph_image_set(image, none.as_ptr());
        assert!(has_class(image, "ft-white"));
        assert_names(image, ". GThemedIcon lookin-set-ft-default-symbolic lookin-set-ft-default lookin-ft-default-symbolic");
        unref(image);
        let label = sink(glyph_label_new(home.as_ptr(), home_t.as_ptr()));
        assert_eq!(label_text(last_child(label)), Some("Home"));
        unref(label);
    }
}

fn paintables() {
    if no_display() {
        return;
    }
    let folder = c("folder");
    // SAFETY: a C string; GTK is started; the paintable, window and buffer
    // are released below
    unsafe {
        let p = glyph_paintable(folder.as_ptr());
        assert_eq!(gdk::gdk_paintable_get_intrinsic_width(p), 16);
        assert_eq!(gdk::gdk_paintable_get_intrinsic_height(p), 16);
        assert_eq!(gdk::gdk_paintable_get_flags(p), gdk::GDK_PAINTABLE_STATIC_SIZE | gdk::GDK_PAINTABLE_STATIC_CONTENTS);
        // Drawn: some pixels painted
        let image = g::gtk_image_new_from_paintable(p);
        g::gtk_image_set_pixel_size(image.cast(), 16);
        let win = window(image);
        let mut drawn = render(image);
        assert!(painted(&mut drawn) > 20);
        g::gtk_window_destroy(win.cast());
        unref(p);
        // In a text buffer, then a space, both with the tag
        let buffer = g::gtk_text_buffer_new(std::ptr::null_mut());
        let t = g::gtk_text_tag_new(c"t".as_ptr());
        gtk4::TextTag::from_glib_none(t).set_property("pixels-above-lines", 3i32);
        g::gtk_text_tag_table_add(g::gtk_text_buffer_get_tag_table(buffer), t);
        unref(t);
        g::gtk_text_buffer_set_text(buffer, c"ab".as_ptr(), -1);
        let mut it = MaybeUninit::<g::GtkTextIter>::uninit();
        g::gtk_text_buffer_get_iter_at_offset(buffer, it.as_mut_ptr(), 1);
        let mut it = it.assume_init();
        let a_c = c("a.c");
        text_insert_file_icon(buffer, &mut it, a_c.as_ptr(), 0, c"t".as_ptr());
        assert_eq!(g::gtk_text_iter_get_offset(&it), 3);
        text_insert_glyph(buffer, &mut it, folder.as_ptr(), null());
        assert_eq!(g::gtk_text_buffer_get_char_count(buffer), 6);
        let tag = g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table(buffer), c"t".as_ptr());
        for i in 0..6 {
            g::gtk_text_buffer_get_iter_at_offset(buffer, &mut it, i);
            assert_eq!(!g::gtk_text_iter_get_paintable(&it).is_null(), i == 1 || i == 3);
            assert_eq!(g::gtk_text_iter_has_tag(&it, tag) != 0, i == 1 || i == 2);
        }
        unref(buffer);
    }
}
