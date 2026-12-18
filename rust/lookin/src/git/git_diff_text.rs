//! The diff of a commit or of a changed file in a text buffer
//! (src/git/git_diff_text.h): cut to its first lines when huge, then laid
//! out line by line in the colours of the diff preview.
//!
//! Written on the C API of GTK, as the C was.

use crate::gettext::ntr;
use crate::theme::text_tags::text_tag_make;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use std::ffi::{c_char, c_int, c_uint, CStr};
use std::ptr::{null, null_mut};

pub const GIT_DIFF_MAX_LINES: c_uint = 5000;

/// text cut after max_lines lines, with a note of how many are left out
/// (takes text, returns it or a new string)
///
/// # Safety
/// `text` is NULL or a string of g_malloc().
pub unsafe extern "C" fn git_diff_text_cut(text: *mut c_char, max_lines: c_uint) -> *mut c_char {
    if text.is_null() {
        return null_mut();
    }
    let bytes = CStr::from_ptr(text).to_bytes();
    let mut p = 0usize;
    for _ in 0..max_lines {
        match bytes[p..].iter().position(|&c| c == b'\n') {
            Some(i) => p += i + 1,
            None => return text,
        }
    }
    let mut rest: c_uint = bytes[p..].iter().filter(|&&c| c == b'\n').count() as c_uint;
    if rest == 0 && p == bytes.len() {
        return text;
    }
    rest = rest.max(1); // a last line without a line break
    let format = ntr("… %u more line not shown", "… %u more lines not shown", rest as u64);
    let more = glib::g_strdup_printf(format.as_ptr(), rest);
    let cut = glib::g_strdup_printf(c"%.*s\n%s\n".as_ptr(), p as c_int, text, more);
    glib::g_free(more.cast());
    glib::g_free(text.cast());
    cut
}

/// text_tag_create() with string properties (roles) and an int one
unsafe fn tag_create(buffer: *mut gtk::GtkTextBuffer, name: &CStr, strings: &[(&CStr, &CStr)],
                     int: Option<(&CStr, c_int)>) {
    let mut names: Vec<*const c_char> = Vec::new();
    let mut values: Vec<gobject::GValue> = Vec::new();
    for (property, value) in strings {
        let mut v: gobject::GValue = std::mem::zeroed();
        gobject::g_value_init(&mut v, gobject::G_TYPE_STRING);
        gobject::g_value_set_static_string(&mut v, value.as_ptr());
        names.push(property.as_ptr());
        values.push(v);
    }
    if let Some((property, value)) = int {
        let mut v: gobject::GValue = std::mem::zeroed();
        gobject::g_value_init(&mut v, gobject::G_TYPE_INT);
        gobject::g_value_set_int(&mut v, value);
        names.push(property.as_ptr());
        values.push(v);
    }
    text_tag_make(buffer, name.as_ptr(), 0, names.len() as u32, names.as_ptr(), values.as_ptr(), null(), null());
    for v in values.iter_mut() {
        gobject::g_value_unset(v);
    }
}

/// The tags of the diff lines, once per buffer
unsafe fn ensure_tags(buffer: *mut gtk::GtkTextBuffer) {
    let tags = gtk::gtk_text_buffer_get_tag_table(buffer);
    if !gtk::gtk_text_tag_table_lookup(tags, c"diff_add".as_ptr()).is_null() {
        return;
    }
    // Same look as the diff preview (preview_doc_view.c)
    tag_create(buffer, c"diff_add", &[(c"foreground", c"@diff_added_fg"), (c"paragraph-background", c"@diff_added_bg")],
               None);
    tag_create(buffer, c"diff_del",
               &[(c"foreground", c"@diff_removed_fg"), (c"paragraph-background", c"@diff_removed_bg")], None);
    tag_create(buffer, c"diff_hunk", &[(c"foreground", c"@diff_hunk_fg"), (c"paragraph-background", c"@diff_hunk_bg")],
               None);
    tag_create(buffer, c"diff_header", &[(c"foreground", c"@syn_function")], Some((c"weight", pango::PANGO_WEIGHT_BOLD)));
    tag_create(buffer, c"diff_dim", &[(c"foreground", c"@fg_subtle")], None);
}

/// Replace the text of buffer with raw, a patch as git prints it, in the
/// colours of the diff preview; the +/- lines before the first "diff --git"
/// (a commit message, the diffstat) stay plain
///
/// # Safety
/// `buffer` is a GtkTextBuffer, `raw` NULL or a C string (valid UTF-8).
pub unsafe extern "C" fn git_diff_text_show(buffer: *mut gtk::GtkTextBuffer, raw: *const c_char) {
    gtk::gtk_text_buffer_set_text(buffer, c"".as_ptr(), -1);
    if raw.is_null() || *raw == 0 {
        return;
    }
    ensure_tags(buffer);

    let mut iter: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_end_iter(buffer, &mut iter);

    let mut in_diff = false; // +/- lines before the first diff are the message and stat
    for line in CStr::from_ptr(raw).to_bytes().split(|&c| c == b'\n') {
        let has = |prefix: &[u8]| line.starts_with(prefix);
        if has(b"diff --git") {
            in_diff = true;
        }
        let tag_name: Option<&CStr> = if has(b"commit ") || has(b"Author: ") || has(b"Date: ") {
            Some(c"diff_header")
        } else if has(b"diff --git") || has(b"index ") || has(b"--- ") || has(b"+++ ") {
            Some(c"diff_dim")
        } else if has(b"@@") {
            Some(c"diff_hunk")
        } else if in_diff && has(b"+") {
            Some(c"diff_add")
        } else if in_diff && has(b"-") {
            Some(c"diff_del")
        } else {
            None
        };
        let mut with_nl = Vec::with_capacity(line.len() + 1);
        with_nl.extend_from_slice(line);
        with_nl.push(b'\n');
        let text = with_nl.as_ptr() as *const c_char;
        let len = with_nl.len() as c_int;
        match tag_name {
            Some(tag) => gtk::gtk_text_buffer_insert_with_tags_by_name(buffer, &mut iter, text, len, tag.as_ptr(),
                                                                       null::<c_char>()),
            None => gtk::gtk_text_buffer_insert(buffer, &mut iter, text, len),
        }
    }
}
