//! Unit tests of summary_view (rust/lookin/src/preview/summary_view.rs): the
//! text of each kind of line, its tags, the blank line closing the header,
//! the icons, the tab stops measured from the widest entry of each column,
//! a second render replacing the first, NULL emptying the view. Needs a
//! display: skipped without one.

use crate::support::display::no_display;
use crate::support::{cstr, owned, setenv, Suite};
use gtk4::ffi as g;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::translate::FromGlibPtrNone;
use gtk4::prelude::*;
use lookin::preview::preview_summary::PreviewSummaryLine;
use lookin::preview::summary_view::summary_view_render;
use std::ffi::{c_char, c_int, c_void};
use std::mem::MaybeUninit;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "summary_view",
    display: true,
    cases: &[("render", render)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

// PreviewSummaryKind (src/preview/preview_summary.h)
const PREVIEW_SUMMARY_TITLE: c_int = 0;
const PREVIEW_SUMMARY_FIELD: c_int = 1;
const PREVIEW_SUMMARY_HEADING: c_int = 2;
const PREVIEW_SUMMARY_ITEM: c_int = 3;
const PREVIEW_SUMMARY_KEY: c_int = 4;
const PREVIEW_SUMMARY_NOTE: c_int = 5;
const PREVIEW_SUMMARY_TEXT: c_int = 6;

unsafe extern "C" fn line_free(data: *mut c_void) {
    // SAFETY: a line of add()
    unsafe {
        let l = data as *mut PreviewSummaryLine;
        glib::ffi::g_free((*l).text.cast());
        glib::ffi::g_free((*l).detail.cast());
        glib::ffi::g_free((*l).glyph.cast());
        glib::ffi::g_free((*l).file_icon.cast());
        glib::ffi::g_free(l.cast());
    }
}

fn dup(s: Option<&str>) -> *mut c_char {
    match s {
        // SAFETY: a C string copied
        Some(s) => unsafe { glib::ffi::g_strdup(cstr(s).as_ptr()) },
        None => null_mut(),
    }
}

fn add(lines: *mut glib::ffi::GPtrArray, kind: c_int, text: &str, detail: Option<&str>, glyph: Option<&str>, file_icon: Option<&str>) {
    // SAFETY: a new line owned by the array
    unsafe {
        let l = glib::ffi::g_malloc0(std::mem::size_of::<PreviewSummaryLine>()) as *mut PreviewSummaryLine;
        (*l).kind = kind;
        (*l).text = dup(Some(text));
        (*l).detail = dup(detail);
        (*l).glyph = dup(glyph);
        (*l).file_icon = dup(file_icon);
        glib::ffi::g_ptr_array_add(lines, l.cast());
    }
}

fn buffer_text(buffer: *mut g::GtkTextBuffer) -> String {
    // SAFETY: a live buffer; the iterators are filled by GTK
    unsafe {
        let mut a = MaybeUninit::<g::GtkTextIter>::uninit();
        let mut b = MaybeUninit::<g::GtkTextIter>::uninit();
        g::gtk_text_buffer_get_bounds(buffer, a.as_mut_ptr(), b.as_mut_ptr());
        owned(g::gtk_text_buffer_get_slice(buffer, a.as_ptr(), b.as_ptr(), 1)).unwrap()
    }
}

fn lookup(buffer: *mut g::GtkTextBuffer, tag: &str) -> *mut g::GtkTextTag {
    let t = cstr(tag);
    // SAFETY: a live buffer
    let p = unsafe { g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table(buffer), t.as_ptr()) };
    assert!(!p.is_null());
    p
}

fn tag_obj(buffer: *mut g::GtkTextBuffer, tag: &str) -> gtk4::TextTag {
    // SAFETY: a tag of the table (a new reference taken)
    unsafe { gtk4::TextTag::from_glib_none(lookup(buffer, tag)) }
}

/// The tags at the offset of the first occurrence of what, by name
fn has_tag_at(buffer: *mut g::GtkTextBuffer, what: &str, tag: &str) -> bool {
    let text = buffer_text(buffer);
    let at = text.find(what).expect("text found");
    let offset = text[..at].chars().count() as i32;
    let t = lookup(buffer, tag);
    // SAFETY: a live buffer; the iterator is filled by GTK
    unsafe {
        let mut it = MaybeUninit::<g::GtkTextIter>::uninit();
        g::gtk_text_buffer_get_iter_at_offset(buffer, it.as_mut_ptr(), offset);
        g::gtk_text_iter_has_tag(it.as_ptr(), t) != 0
    }
}

fn tab_of(buffer: *mut g::GtkTextBuffer, tag: &str) -> i32 {
    let tabs: Option<gtk4::pango::TabArray> = tag_obj(buffer, tag).property("tabs");
    let tabs = tabs.expect("tabs");
    assert_eq!(tabs.size(), 1);
    assert!(tabs.is_positions_in_pixels());
    let (align, x) = tabs.tab(0);
    assert_eq!(align, gtk4::pango::TabAlign::Left);
    x
}

fn width_of(view: *mut g::GtkWidget, text: &str) -> i32 {
    let t = cstr(text);
    // SAFETY: a live widget; the layout is released here
    unsafe {
        let layout = g::gtk_widget_create_pango_layout(view, t.as_ptr());
        let mut w = 0;
        gtk4::pango::ffi::pango_layout_get_pixel_size(layout, &mut w, null_mut());
        gobject::g_object_unref(layout.cast());
        w
    }
}

fn render_lines(view: *mut g::GtkWidget, lines: *mut glib::ffi::GPtrArray) {
    // SAFETY: a live view, NULL or an array of lines
    unsafe { summary_view_render(view, lines.cast()) };
}

fn render() {
    if no_display() {
        return;
    }
    // SAFETY: GTK is started; the view is held by the case
    let view = unsafe {
        let v = g::gtk_text_view_new();
        gobject::g_object_ref_sink(v.cast());
        v
    };
    // SAFETY: a live view
    let buffer = unsafe { g::gtk_text_view_get_buffer(view.cast()) };
    // SAFETY: a new array freeing its lines
    let lines = unsafe { glib::ffi::g_ptr_array_new_with_free_func(Some(line_free)) };
    add(lines, PREVIEW_SUMMARY_TITLE, "My Notes", None, Some("notebook"), None);
    add(lines, PREVIEW_SUMMARY_FIELD, "Kind", Some("Notebook"), None, None);
    add(lines, PREVIEW_SUMMARY_FIELD, "Longer field", None, None, None);
    add(lines, PREVIEW_SUMMARY_HEADING, "Notes", None, None, None);
    add(lines, PREVIEW_SUMMARY_ITEM, "first.md", Some("Markdown"), None, Some("first.md"));
    add(lines, PREVIEW_SUMMARY_ITEM, "second", None, Some("folder"), None);
    add(lines, PREVIEW_SUMMARY_HEADING, "Shortcuts", None, None, None);
    add(lines, PREVIEW_SUMMARY_KEY, "Enter", Some("Open"), None, None);
    add(lines, PREVIEW_SUMMARY_KEY, "Ctrl+Shift+F", None, None, None);
    add(lines, PREVIEW_SUMMARY_NOTE, "(empty)", None, None, None);
    add(lines, PREVIEW_SUMMARY_TEXT, "Kept *as is*", None, None, None);
    render_lines(view, lines);

    // Icons are one U+FFFC each: the title's, two items'
    assert_eq!(
        buffer_text(buffer),
        concat!(
            "\u{fffc} My Notes\n",
            "Kind\tNotebook\n",
            "Longer field\t\n",
            "\n",
            "Notes\n",
            "  \u{fffc} first.md\tMarkdown\n",
            "  \u{fffc} second\n",
            "\n",
            "Shortcuts\n",
            "  Enter\tOpen\n",
            "  Ctrl+Shift+F\t\n",
            "  (empty)\n",
            "Kept *as is*"
        )
    );
    // SAFETY: a live buffer; the iterator is filled by GTK
    unsafe {
        let mut it = MaybeUninit::<g::GtkTextIter>::uninit();
        g::gtk_text_buffer_get_start_iter(buffer, it.as_mut_ptr());
        assert!(!g::gtk_text_iter_get_paintable(it.as_ptr()).is_null());
    }

    assert!(has_tag_at(buffer, "My Notes", "sum_title"));
    assert!(has_tag_at(buffer, "Kind", "sum_dim"));
    assert!(has_tag_at(buffer, "Kind", "sum_tabs_fields"));
    assert!(!has_tag_at(buffer, "Notebook", "sum_dim"));
    assert!(has_tag_at(buffer, "Notebook", "sum_tabs_fields"));
    assert!(has_tag_at(buffer, "Shortcuts", "sum_section"));
    assert!(has_tag_at(buffer, "first.md", "sum_row"));
    assert!(has_tag_at(buffer, "first.md", "sum_tabs_items"));
    assert!(has_tag_at(buffer, "Markdown", "sum_dim"));
    assert!(has_tag_at(buffer, "Enter", "sum_key"));
    assert!(has_tag_at(buffer, "Enter", "sum_tabs_keys"));
    assert!(!has_tag_at(buffer, "Open", "sum_key"));
    assert!(has_tag_at(buffer, "(empty)", "sum_dim"));
    assert!(!has_tag_at(buffer, "Kept", "sum_dim"));

    // The tag looks
    let title = tag_obj(buffer, "sum_title");
    assert_eq!(title.property::<i32>("weight"), 600);
    assert!((title.property::<f64>("scale") - 1.2).abs() <= 1e-9);
    let section = tag_obj(buffer, "sum_section");
    assert_eq!(section.property::<i32>("pixels-above-lines"), 6);
    assert_eq!(section.property::<i32>("pixels-below-lines"), 6);
    assert_eq!(tag_obj(buffer, "sum_row").property::<i32>("pixels-above-lines"), 2);

    // Tab stops past the widest entry of each column
    let fields = tab_of(buffer, "sum_tabs_fields");
    let items = tab_of(buffer, "sum_tabs_items");
    let keys = tab_of(buffer, "sum_tabs_keys");
    let gap = width_of(view, "    ");
    assert_eq!(fields, width_of(view, "Longer field") + gap);
    assert!(items > width_of(view, "  ") + width_of(view, "first.md") + gap); // and the icon
    assert!(keys > width_of(view, "  ") + width_of(view, "Ctrl+Shift+F") + gap); // bold

    // A second render replaces the text; NULL empties it
    // SAFETY: the case's array
    unsafe { glib::ffi::g_ptr_array_set_size(lines, 0) };
    add(lines, PREVIEW_SUMMARY_FIELD, "Only", Some("field"), None, None);
    add(lines, PREVIEW_SUMMARY_NOTE, "note", None, None, None);
    add(lines, PREVIEW_SUMMARY_HEADING, "Head", None, None, None);
    add(lines, PREVIEW_SUMMARY_ITEM, "a name longer than forty characters for the column, surely", None, None, None);
    render_lines(view, lines);
    assert_eq!(buffer_text(buffer), "Only\tfield\n\n  note\n\nHead\n  a name longer than forty characters for the column, surely\n");
    // Long names: only their first 40 characters place the column
    let items = tab_of(buffer, "sum_tabs_items");
    let forty: String = "a name longer than forty characters for the column, surely".chars().take(40).collect();
    let gap_icon = width_of(view, "  ") + width_of(view, &forty) + gap;
    assert!(items > gap_icon);
    assert!(items < gap_icon + 64); // the icon, not the whole name

    // A heading right under the title: no blank line
    // SAFETY: the case's array
    unsafe { glib::ffi::g_ptr_array_set_size(lines, 0) };
    add(lines, PREVIEW_SUMMARY_TITLE, "Trash", None, None, None);
    add(lines, PREVIEW_SUMMARY_HEADING, "Items", None, None, None);
    render_lines(view, lines);
    assert_eq!(buffer_text(buffer), "Trash\nItems\n");

    render_lines(view, null_mut());
    // SAFETY: a live buffer; then the case's array and view
    unsafe {
        assert_eq!(g::gtk_text_buffer_get_char_count(buffer), 0);
        glib::ffi::g_ptr_array_unref(lines);
        gobject::g_object_unref(view.cast());
    }
}
