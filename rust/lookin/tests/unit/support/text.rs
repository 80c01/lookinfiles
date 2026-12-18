//! GtkTextBuffer helpers of the suites: iterators at offsets, the cursor,
//! the text, a selection, the ranges of a tag.

use super::{borrowed, cstr, owned};
use gtk4::ffi as g;
use gtk4::ffi::{GtkTextBuffer, GtkTextIter};

/// A zeroed iterator to fill
pub fn iter() -> GtkTextIter {
    // SAFETY: a plain C struct, filled by GTK before use
    unsafe { std::mem::zeroed() }
}

/// The iterator at a character offset
pub fn iter_at(buf: *mut GtkTextBuffer, offset: i32) -> GtkTextIter {
    let mut it = iter();
    // SAFETY: a live buffer
    unsafe { g::gtk_text_buffer_get_iter_at_offset(buf, &mut it, offset) };
    it
}

/// The iterator at a line and a character of it
pub fn iter_at_line(buf: *mut GtkTextBuffer, line: i32, offset: i32) -> GtkTextIter {
    let mut it = iter();
    // SAFETY: a live buffer
    unsafe { g::gtk_text_buffer_get_iter_at_line_offset(buf, &mut it, line, offset) };
    it
}

/// Put the cursor at a character offset (no selection)
pub fn place_cursor(buf: *mut GtkTextBuffer, offset: i32) {
    let it = iter_at(buf, offset);
    // SAFETY: a live buffer, its iterator
    unsafe { g::gtk_text_buffer_place_cursor(buf, &it) };
}

/// The character offset of the cursor
pub fn cursor_offset(buf: *mut GtkTextBuffer) -> i32 {
    let mut it = iter();
    // SAFETY: a live buffer
    unsafe {
        g::gtk_text_buffer_get_iter_at_mark(buf, &mut it, g::gtk_text_buffer_get_insert(buf));
        g::gtk_text_iter_get_offset(&it)
    }
}

/// Select the characters [a, b)
pub fn select_range(buf: *mut GtkTextBuffer, a: i32, b: i32) {
    let (ia, ib) = (iter_at(buf, a), iter_at(buf, b));
    // SAFETY: a live buffer, its iterators
    unsafe { g::gtk_text_buffer_select_range(buf, &ia, &ib) };
}

/// Replace the text
pub fn set_text(buf: *mut GtkTextBuffer, text: &str) {
    let t = cstr(text);
    // SAFETY: a live buffer, a C string
    unsafe { g::gtk_text_buffer_set_text(buf, t.as_ptr(), -1) };
}

/// The whole text (hidden characters included)
pub fn text(buf: *mut GtkTextBuffer) -> String {
    let (mut s, mut e) = (iter(), iter());
    // SAFETY: a live buffer; the text handed over
    unsafe {
        g::gtk_text_buffer_get_bounds(buf, &mut s, &mut e);
        owned(g::gtk_text_buffer_get_text(buf, &s, &e, 1)).unwrap_or_default()
    }
}

/// Insert text at a character offset
pub fn insert_at(buf: *mut GtkTextBuffer, offset: i32, text: &str) {
    let mut it = iter_at(buf, offset);
    let t = cstr(text);
    // SAFETY: a live buffer, its iterator, a C string
    unsafe { g::gtk_text_buffer_insert(buf, &mut it, t.as_ptr(), -1) };
}

/// Insert text at the cursor (as typed)
pub fn insert_at_cursor(buf: *mut GtkTextBuffer, text: &str) {
    let t = cstr(text);
    // SAFETY: a live buffer, a C string
    unsafe { g::gtk_text_buffer_insert_at_cursor(buf, t.as_ptr(), -1) };
}

/// Insert text at the end
pub fn insert_at_end(buf: *mut GtkTextBuffer, text: &str) {
    let mut it = iter();
    let t = cstr(text);
    // SAFETY: a live buffer, its iterator, a C string
    unsafe {
        g::gtk_text_buffer_get_end_iter(buf, &mut it);
        g::gtk_text_buffer_insert(buf, &mut it, t.as_ptr(), -1);
    }
}

/// The tag of the buffer's table named name (NULL when none)
pub fn tag(buf: *mut GtkTextBuffer, name: &str) -> *mut g::GtkTextTag {
    let n = cstr(name);
    // SAFETY: a live buffer, a C string
    unsafe { g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table(buf), n.as_ptr()) }
}

/// The ranges of the tag named name as "[s e]..." in character offsets
/// (empty without the tag)
pub fn tag_ranges(buf: *mut GtkTextBuffer, name: &str) -> String {
    let t = tag(buf, name);
    let mut s = String::new();
    if t.is_null() {
        return s;
    }
    let mut it = iter();
    // SAFETY: a live buffer, its tag and iterator
    unsafe {
        g::gtk_text_buffer_get_start_iter(buf, &mut it);
        loop {
            if g::gtk_text_iter_starts_tag(&it, t) != 0 {
                s.push_str(&format!("[{}", g::gtk_text_iter_get_offset(&it)));
            } else if g::gtk_text_iter_ends_tag(&it, t) != 0 {
                s.push_str(&format!(" {}]", g::gtk_text_iter_get_offset(&it)));
            }
            if g::gtk_text_iter_forward_to_tag_toggle(&mut it, t) == 0 {
                break;
            }
        }
    }
    s
}

/// The text of a label
pub fn label_text(label: *mut g::GtkWidget) -> String {
    // SAFETY: a live GtkLabel
    unsafe { borrowed(g::gtk_label_get_text(label.cast())).unwrap_or("").to_string() }
}
