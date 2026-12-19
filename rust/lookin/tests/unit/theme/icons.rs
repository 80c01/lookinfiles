//! Unit tests of icons (rust/lookin/src/theme/icons.rs): the bundled icon
//! first (with the icon set's names before it), fallbacks ending with a
//! GTK built-in, a button's content kept in place when it has the same
//! shape, the file-type colour class replaced, glyphs (known, bundled
//! Adwaita names in grey, unknown), the 16 px paintables and the icons put
//! in a text buffer with a tag. Needs a display: skipped without one.

use crate::support::display::{no_display, painted, render, window};
use crate::support::Suite;
use gtk4::prelude::*;
use lookin::theme::icons::*;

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

/// The icon names of image
fn names(image: &impl IsA<gtk4::Widget>) -> String {
    let image = image.dynamic_cast_ref::<gtk4::Image>().expect("an image");
    image.gicon().map(|icon| IconExt::to_string(&icon).map(|s| s.to_string()).unwrap_or_default()).unwrap_or_default()
}

/// The names asked for, in order (GThemedIcon adds the plain names of the
/// symbolic ones after them)
#[track_caller]
fn assert_names(image: &impl IsA<gtk4::Widget>, expected: &str) {
    let got = names(image);
    if !got.starts_with(expected) {
        assert_eq!(got, expected);
    }
}

fn label_text(w: Option<gtk4::Widget>) -> Option<String> {
    w.and_downcast::<gtk4::Label>().map(|l| l.text().to_string())
}

fn images() {
    if no_display() {
        return;
    }
    let image = icon_image(c"list-add");
    assert_names(&image, ". GThemedIcon lookin-set-list-add-symbolic lookin-set-list-add lookin-list-add-symbolic");
    // Not bundled: the theme's name, then the fallbacks
    let image = icon_image(c"swap-horizontal");
    let got = names(&image);
    if !got.starts_with(". GThemedIcon lookin-")
        && !got.starts_with(". GThemedIcon swap-horizontal-symbolic object-flip-horizontal-symbolic view-dual-symbolic")
    {
        assert_eq!(got, "the fallbacks");
    }
    let label = icon_label(c"folder", None);
    assert!(label.first_child().is_some_and(|c| c.is::<gtk4::Image>()));
    assert!(label.first_child().and_then(|c| c.next_sibling()).is_none());
    let label = icon_label(c"folder", Some(c"Files"));
    assert_eq!(label_text(label.last_child()).as_deref(), Some("Files"));
}

fn button() {
    if no_display() {
        return;
    }
    let button = icon_button(c"list-add", Some(c"Add"));
    assert!(!button.is_focusable());
    assert!(!button.has_frame());
    assert_eq!(button.tooltip_text().as_deref(), Some("Add"));
    // Same shape: the child kept, its icon changed
    let child = button.child().unwrap();
    icon_button_content(&button, c"edit-delete", None);
    assert!(button.child().as_ref() == Some(&child));
    assert_names(&child, ". GThemedIcon lookin-set-edit-delete-symbolic lookin-set-edit-delete lookin-edit-delete-symbolic");
    // Another shape: a new child with a label, then kept with its text
    icon_button_content(&button, c"folder", Some(c"Open"));
    let child = button.child().unwrap();
    assert!(child.is::<gtk4::Box>());
    icon_button_content(&button, c"list-add", Some(c"Close"));
    assert!(button.child().as_ref() == Some(&child));
    assert_eq!(label_text(child.last_child()).as_deref(), Some("Close"));
}

/// The "ft-" colour classes of the image
fn ft_classes(image: &impl IsA<gtk4::Widget>) -> Vec<String> {
    image.css_classes().iter().filter(|c| c.starts_with("ft-")).map(|c| c.to_string()).collect()
}

fn file_types() {
    if no_display() {
        return;
    }
    let image = file_type_image();
    assert!(image.has_css_class("file-type-icon"));
    file_type_image_update(&image, c"main.c", false);
    assert_names(&image, ". GThemedIcon lookin-set-ft-c-symbolic lookin-set-ft-c lookin-ft-c-symbolic");
    assert!(image.has_css_class("ft-blue"));
    // The colour class replaced
    glyph_image_update(&image, Some(b"remote-connected"));
    assert!(!image.has_css_class("ft-blue"));
    assert!(image.has_css_class("ft-green"));
    file_type_image_update(&image, c"README.md", false);
    assert!(!image.has_css_class("ft-green"));
    assert_eq!(ft_classes(&image).len(), 1);
    let label = file_type_label(c"x.py", Some(c"x.py"));
    assert_eq!(label_text(label.last_child()).as_deref(), Some("x.py"));
}

fn exists(glyph: Option<&str>) -> bool {
    glyph_known(glyph.map(str::as_bytes))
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
    let image = glyph_image(Some(b"remote-connected"));
    assert!(image.has_css_class("ft-green"));
    glyph_image_update(&image, Some(b"starred"));
    assert!(image.has_css_class("ft-grey_light"));
    assert!(!image.has_css_class("ft-green"));
    // Unknown: the last glyph ("unknown", white)
    glyph_image_update(&image, Some(b"no-such-glyph"));
    assert!(image.has_css_class("ft-white"));
    assert_names(&image, ". GThemedIcon lookin-set-ft-default-symbolic lookin-set-ft-default lookin-ft-default-symbolic");
    let label = glyph_label(Some(b"home"), Some(c"Home"));
    assert_eq!(label_text(label.last_child()).as_deref(), Some("Home"));
}

fn paintables() {
    if no_display() {
        return;
    }
    let p = glyph_paintable_new(Some(b"folder"));
    assert_eq!(p.intrinsic_width(), 16);
    assert_eq!(p.intrinsic_height(), 16);
    assert_eq!(p.flags(), gtk4::gdk::PaintableFlags::SIZE | gtk4::gdk::PaintableFlags::CONTENTS);
    // Drawn: some pixels painted
    let image = gtk4::Image::from_paintable(Some(&p));
    image.set_pixel_size(16);
    // SAFETY: a window of the case holding the image; the image mapped
    let (win, mut drawn) = unsafe {
        let win = window(image.upcast_ref::<gtk4::Widget>().as_ptr());
        (win, render(image.upcast_ref::<gtk4::Widget>().as_ptr()))
    };
    assert!(painted(&mut drawn) > 20);
    // SAFETY: the case's window
    unsafe { gtk4::ffi::gtk_window_destroy(win.cast()) };
    // In a text buffer, then a space, both with the tag
    let buffer = gtk4::TextBuffer::new(None);
    let t = gtk4::TextTag::new(Some("t"));
    t.set_pixels_above_lines(3);
    buffer.tag_table().add(&t);
    buffer.set_text("ab");
    let mut it = buffer.iter_at_offset(1);
    text_insert_file_icon_at(&buffer, &mut it, b"a.c", false, Some("t"));
    assert_eq!(it.offset(), 3);
    text_insert_glyph_at(&buffer, &mut it, b"folder", None);
    assert_eq!(buffer.char_count(), 6);
    for i in 0..6 {
        let it = buffer.iter_at_offset(i);
        assert_eq!(it.paintable().is_some(), i == 1 || i == 3);
        assert_eq!(it.has_tag(&t), i == 1 || i == 2);
    }
}
