//! The text of a Canvas text box (canvas/canvas_text.rs): the style
//! tags (CanvasStyle bit order), the indent levels, presets, lists and
//! checkboxes, and the keys of a text box.
//!
//! Written on the C API of GTK, as the C was.

use crate::markup::html_tags::{tag_make, TagVal};
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::ObjectType;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gl;
use std::ffi::{c_char, c_int, c_uint, CStr, CString};
use std::ptr::null_mut;

use TagVal::{D, I, S};

/// CanvasPreset
pub const CANVAS_PRESET_H1: c_int = 0;
pub const CANVAS_PRESET_H2: c_int = 1;
pub const CANVAS_PRESET_BODY: c_int = 2;
pub const CANVAS_PRESET_QUOTE: c_int = 3;

type Gboolean = gl::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;
type Buffer = gtk::GtkTextBuffer;
type Iter = gtk::GtkTextIter;
type Tag = gtk::GtkTextTag;

/// Number of style tags recognized in CanvasStyle bit order
pub const CANVAS_TEXT_STYLE_COUNT: c_uint = 17;

// CanvasStyle bits of the keys
const STYLE_BOLD: c_uint = 1 << 0;
const STYLE_ITALIC: c_uint = 1 << 1;
const STYLE_UNDERLINE: c_uint = 1 << 2;
const STYLE_STRIKE: c_uint = 1 << 3;
const STYLE_CODE: c_uint = 1 << 4;
const STYLE_HIGHLIGHT: c_uint = 1 << 7;

// CanvasPreset
const PRESET_H1: c_int = 0;
const PRESET_H2: c_int = 1;
const PRESET_BODY: c_int = 2;
const PRESET_QUOTE: c_int = 3;

// fonts.rs
use crate::theme::fonts::{FONT_SCALE_CODE, FONT_SCALE_H1, FONT_SCALE_H2, FONT_SCALE_H3, FONT_SCALE_SMALL};

// Pango values
use gtk4::pango::ffi::PANGO_WEIGHT_BOLD as WEIGHT_BOLD;
const STYLE_ITALIC_P: i32 = 2;
use gtk4::pango::ffi::PANGO_UNDERLINE_SINGLE as UNDERLINE_SINGLE;

/// A static C string pointer that can live in a static
#[repr(transparent)]
pub struct StaticStr(*const c_char);
// SAFETY: it points to read-only string literals
unsafe impl Sync for StaticStr {}

macro_rules! s {
    ($t:literal) => {
        StaticStr(concat!($t, "\0").as_ptr() as *const c_char)
    };
}

/// Tag names in bit order
pub static CANVAS_TEXT_STYLE_TAGS: [StaticStr; 17] = [
    s!("b"), s!("i"), s!("u"), s!("s"), s!("code"), s!("h"), s!("h2"), s!("mark"), s!("serif"), s!("mono"), s!("sm"),
    s!("lg"), s!("c-muted"), s!("c-accent"), s!("c-danger"), s!("c-success"), s!("c-warning"),
];

const TAG_NAMES: [&CStr; 17] = [
    c"b", c"i", c"u", c"s", c"code", c"h", c"h2", c"mark", c"serif", c"mono", c"sm", c"lg", c"c-muted", c"c-accent",
    c"c-danger", c"c-success", c"c-warning",
];

/// Get the GtkTextTag for the given bit index (0..CANVAS_TEXT_STYLE_COUNT-1)
///
/// # Safety
/// `buffer` is a GtkTextBuffer.
pub unsafe extern "C" fn canvas_text_style_tag(buffer: *mut Buffer, bit_index: c_uint) -> *mut Tag {
    if bit_index >= CANVAS_TEXT_STYLE_COUNT {
        return null_mut();
    }
    let name = TAG_NAMES[bit_index as usize];
    // text_tag_ensure(): the tag of the table when there is one
    let tag = gtk::gtk_text_tag_table_lookup(gtk::gtk_text_buffer_get_tag_table(buffer), name.as_ptr());
    if !tag.is_null() {
        return tag;
    }
    let ensure = |props: &[(&CStr, TagVal)]| tag_make(&from_glib_none(buffer), name, true, props).as_ptr();
    match bit_index {
        0 => ensure(&[(c"weight", I(WEIGHT_BOLD))]),
        1 => ensure(&[(c"style", I(STYLE_ITALIC_P))]),
        2 => ensure(&[(c"underline", I(UNDERLINE_SINGLE))]),
        3 => ensure(&[(c"strikethrough", I(1))]),
        4 => ensure(&[(c"family", S(c"@font_code")), (c"background", S(c"@bg_code_inline")),
                      (c"scale", D(FONT_SCALE_CODE))]),
        5 => ensure(&[(c"weight", I(WEIGHT_BOLD)), (c"scale", D(FONT_SCALE_H1))]),
        6 => ensure(&[(c"weight", I(WEIGHT_BOLD)), (c"scale", D(FONT_SCALE_H2))]),
        7 => ensure(&[(c"background", S(c"@highlight")), (c"foreground", S(c"@highlight_fg"))]),
        8 => ensure(&[(c"family", S(c"@font_serif"))]),
        9 => ensure(&[(c"family", S(c"@font_code"))]),
        10 => ensure(&[(c"scale", D(FONT_SCALE_SMALL))]),
        11 => ensure(&[(c"scale", D(FONT_SCALE_H3))]),
        12 => ensure(&[(c"foreground", S(c"@fg_subtle"))]),
        13 => ensure(&[(c"foreground", S(c"@accent"))]),
        14 => ensure(&[(c"foreground", S(c"@error"))]),
        15 => ensure(&[(c"foreground", S(c"@success"))]),
        16 => ensure(&[(c"foreground", S(c"@warning"))]),
        _ => null_mut(),
    }
}

fn indent_name(level: c_int) -> CString {
    CString::new(format!("indent_{level}")).unwrap_or_default()
}

unsafe fn lookup(buffer: *mut Buffer, name: &CStr) -> *mut Tag {
    gtk::gtk_text_tag_table_lookup(gtk::gtk_text_buffer_get_tag_table(buffer), name.as_ptr())
}

/// Ensure all font/color/weight tags exist on the buffer
///
/// # Safety
/// `buffer` is a GtkTextBuffer.
pub unsafe extern "C" fn canvas_text_ensure_tags(buffer: *mut Buffer) {
    for k in 0..CANVAS_TEXT_STYLE_COUNT {
        canvas_text_style_tag(buffer, k);
    }
    for level in 1..=6 {
        let name = indent_name(level);
        if lookup(buffer, &name).is_null() {
            tag_make(&from_glib_none(buffer), &name, true, &[(c"left-margin", I(level * 24))]);
        }
    }
}

/// Bitmask of CanvasStyle flags active at iter
///
/// # Safety
/// `buffer` is a GtkTextBuffer, `iter` one of its iterators.
pub unsafe extern "C" fn canvas_text_styles_at(buffer: *mut Buffer, iter: *const Iter) -> c_uint {
    let mut styles = 0;
    for k in 0..CANVAS_TEXT_STYLE_COUNT {
        let tag = canvas_text_style_tag(buffer, k);
        if !tag.is_null() && gtk::gtk_text_iter_has_tag(iter, tag) != FALSE {
            styles |= 1 << k;
        }
    }
    styles
}

/// Apply styles bitmask to range [start, end)
///
/// # Safety
/// `buffer` is a GtkTextBuffer.
pub unsafe extern "C" fn canvas_text_apply_styles(buffer: *mut Buffer, start: c_int, end: c_int, styles: c_uint) {
    let mut s: Iter = std::mem::zeroed();
    let mut e: Iter = std::mem::zeroed();
    for k in 0..CANVAS_TEXT_STYLE_COUNT {
        if styles & (1 << k) == 0 {
            continue;
        }
        gtk::gtk_text_buffer_get_iter_at_offset(buffer, &mut s, start);
        gtk::gtk_text_buffer_get_iter_at_offset(buffer, &mut e, end);
        let tag = canvas_text_style_tag(buffer, k);
        if !tag.is_null() {
            gtk::gtk_text_buffer_apply_tag(buffer, tag, &s, &e);
        }
    }
}

/// Styles the format bar shows as on: those over the whole selection, or
/// those of the text typed next at the cursor (pending toggles them)
///
/// # Safety
/// `buffer` is a GtkTextBuffer.
pub unsafe extern "C" fn canvas_text_active_styles(buffer: *mut Buffer, pending: c_uint) -> c_uint {
    let mut s: Iter = std::mem::zeroed();
    let mut e: Iter = std::mem::zeroed();
    let mut styles = 0;
    if gtk::gtk_text_buffer_get_selection_bounds(buffer, &mut s, &mut e) != FALSE {
        for k in 0..CANVAS_TEXT_STYLE_COUNT {
            let tag = canvas_text_style_tag(buffer, k);
            if tag.is_null() || gtk::gtk_text_iter_has_tag(&s, tag) == FALSE {
                continue;
            }
            let mut t = s;
            if gtk::gtk_text_iter_forward_to_tag_toggle(&mut t, tag) == FALSE || gtk::gtk_text_iter_compare(&t, &e) >= 0 {
                styles |= 1 << k;
            }
        }
        return styles;
    }
    // As typing does: the styles of the previous character on the line
    let mut prev = s;
    if gtk::gtk_text_iter_backward_char(&mut prev) != FALSE && gtk::gtk_text_iter_get_char(&prev) != '\n' as u32 {
        styles = canvas_text_styles_at(buffer, &prev);
    }
    styles ^ pending
}

/// Toggle a style bit on the current selection or update pending styles
///
/// # Safety
/// `buffer` is a GtkTextBuffer, `pending` NULL or writable.
pub unsafe extern "C" fn canvas_text_toggle_style(buffer: *mut Buffer, pending: *mut c_uint, style: c_uint) {
    // g_bit_nth_lsf(style, -1): the lowest bit set, -1 when none
    let k = if style == 0 { u32::MAX } else { style.trailing_zeros() };
    let mut s: Iter = std::mem::zeroed();
    let mut e: Iter = std::mem::zeroed();
    if gtk::gtk_text_buffer_get_selection_bounds(buffer, &mut s, &mut e) == FALSE {
        if !pending.is_null() {
            *pending ^= style;
        }
        return;
    }
    let tag = canvas_text_style_tag(buffer, k);
    if tag.is_null() {
        return;
    }
    let mut all = true;
    let mut i = s;
    while gtk::gtk_text_iter_compare(&i, &e) < 0 {
        if gtk::gtk_text_iter_has_tag(&i, tag) == FALSE {
            all = false;
            break;
        }
        gtk::gtk_text_iter_forward_char(&mut i);
    }
    if all {
        gtk::gtk_text_buffer_remove_tag(buffer, tag, &s, &e);
    } else {
        gtk::gtk_text_buffer_apply_tag(buffer, tag, &s, &e);
    }
}

/// Apply a style preset to the current paragraph or selection (H1, H2,
/// Body, Quote)
///
/// # Safety
/// `buffer` is a GtkTextBuffer.
pub unsafe extern "C" fn canvas_text_apply_preset(buffer: *mut Buffer, preset: c_int) {
    let mut s: Iter = std::mem::zeroed();
    let mut e: Iter = std::mem::zeroed();
    if gtk::gtk_text_buffer_get_selection_bounds(buffer, &mut s, &mut e) == FALSE {
        let ins = gtk::gtk_text_buffer_get_insert(buffer);
        gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut s, ins);
        gtk::gtk_text_iter_set_line_offset(&mut s, 0);
        e = s;
        if gtk::gtk_text_iter_ends_line(&e) == FALSE {
            gtk::gtk_text_iter_forward_to_line_end(&mut e);
        }
    }
    let h1 = canvas_text_style_tag(buffer, 5);
    let h2 = canvas_text_style_tag(buffer, 6);
    let mark = canvas_text_style_tag(buffer, 7);
    let code = canvas_text_style_tag(buffer, 4);
    let muted = canvas_text_style_tag(buffer, 12);
    let italic = canvas_text_style_tag(buffer, 1);
    for t in [h1, h2, mark, code, muted, italic] {
        if !t.is_null() {
            gtk::gtk_text_buffer_remove_tag(buffer, t, &s, &e);
        }
    }
    match preset {
        PRESET_H1 => {
            if !h1.is_null() {
                gtk::gtk_text_buffer_apply_tag(buffer, h1, &s, &e);
            }
        }
        PRESET_H2 => {
            if !h2.is_null() {
                gtk::gtk_text_buffer_apply_tag(buffer, h2, &s, &e);
            }
        }
        PRESET_BODY => {}
        PRESET_QUOTE => {
            if !muted.is_null() {
                gtk::gtk_text_buffer_apply_tag(buffer, muted, &s, &e);
            }
            if !italic.is_null() {
                gtk::gtk_text_buffer_apply_tag(buffer, italic, &s, &e);
            }
            canvas_text_indent(buffer, 1);
        }
        _ => {}
    }
}

unsafe fn line_indent_level(buffer: *mut Buffer, line_iter: *const Iter) -> c_int {
    for lvl in (1..=6).rev() {
        let tag = lookup(buffer, &indent_name(lvl));
        if !tag.is_null() && gtk::gtk_text_iter_has_tag(line_iter, tag) != FALSE {
            return lvl;
        }
    }
    0
}

/// Adjust margin/indent of selected paragraphs (step = +1 or -1)
///
/// # Safety
/// `buffer` is a GtkTextBuffer.
pub unsafe extern "C" fn canvas_text_indent(buffer: *mut Buffer, step: c_int) {
    let mut s: Iter = std::mem::zeroed();
    let mut e: Iter = std::mem::zeroed();
    if gtk::gtk_text_buffer_get_selection_bounds(buffer, &mut s, &mut e) == FALSE {
        let ins = gtk::gtk_text_buffer_get_insert(buffer);
        gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut s, ins);
        e = s;
    }
    let start_line = gtk::gtk_text_iter_get_line(&s);
    let end_line = gtk::gtk_text_iter_get_line(&e);
    for line in start_line..=end_line {
        let mut line_start: Iter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_line(buffer, &mut line_start, line);
        let mut line_end = line_start;
        if gtk::gtk_text_iter_ends_line(&line_end) == FALSE {
            gtk::gtk_text_iter_forward_to_line_end(&mut line_end);
        }
        let cur_lvl = line_indent_level(buffer, &line_start);
        for lvl in 1..=6 {
            let tag = lookup(buffer, &indent_name(lvl));
            if !tag.is_null() {
                gtk::gtk_text_buffer_remove_tag(buffer, tag, &line_start, &line_end);
            }
        }
        let new_lvl = (cur_lvl.wrapping_add(step)).clamp(0, 6);
        if new_lvl > 0 {
            let tag = lookup(buffer, &indent_name(new_lvl));
            if !tag.is_null() {
                gtk::gtk_text_buffer_apply_tag(buffer, tag, &line_start, &line_end);
            }
        }
    }
}

/// The text of [from, to) (g_free()d here), as bytes
unsafe fn iter_text(from: *const Iter, to: *const Iter) -> Vec<u8> {
    let p = gtk::gtk_text_iter_get_text(from, to);
    let v = CStr::from_ptr(p).to_bytes().to_vec();
    gl::g_free(p.cast());
    v
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Replace the character after the bracket at byte offset at of the line
/// with what (one character)
unsafe fn set_box_char(buffer: *mut Buffer, line_start: *const Iter, at: usize, what: &CStr) {
    let mut c1 = *line_start;
    gtk::gtk_text_iter_forward_chars(&mut c1, at as c_int + 1);
    let mut c2 = c1;
    gtk::gtk_text_iter_forward_char(&mut c2);
    gtk::gtk_text_buffer_delete(buffer, &mut c1, &mut c2);
    gtk::gtk_text_buffer_insert(buffer, &mut c1, what.as_ptr(), 1);
}

/// Toggle checkbox on the line at cursor, or insert a new checkbox if
/// none: [ ] <-> [X]
///
/// # Safety
/// `buffer` is a GtkTextBuffer.
pub unsafe extern "C" fn canvas_text_toggle_checkbox(buffer: *mut Buffer) -> Gboolean {
    let ins = gtk::gtk_text_buffer_get_insert(buffer);
    let mut iter: Iter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut iter, ins);
    let mut line_start = iter;
    gtk::gtk_text_iter_set_line_offset(&mut line_start, 0);
    let mut line_end = line_start;
    if gtk::gtk_text_iter_ends_line(&line_end) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut line_end);
    }
    let line = iter_text(&line_start, &line_end);
    let cb = find(&line, b"[ ]");
    let cb_done = find(&line, b"[X]").or_else(|| find(&line, b"[x]"));
    // The offset is in bytes, moved by as many characters (as the C did)
    if let Some(offset) = cb {
        set_box_char(buffer, &line_start, offset, c"X");
    } else if let Some(offset) = cb_done {
        set_box_char(buffer, &line_start, offset, c" ");
    } else {
        // No checkbox on line: insert "- [ ] " at start
        gtk::gtk_text_buffer_insert(buffer, &mut line_start, c"- [ ] ".as_ptr(), 6);
    }
    TRUE
}

/// Toggle checkbox when user clicks near [ ] or [X] in the text view
///
/// # Safety
/// `view` is a GtkTextView.
pub unsafe extern "C" fn canvas_text_click_checkbox(view: *mut gtk::GtkTextView, x: f64, y: f64) -> Gboolean {
    let (mut bx, mut by) = (0, 0);
    gtk::gtk_text_view_window_to_buffer_coords(view, gtk::GTK_TEXT_WINDOW_WIDGET, x as c_int, y as c_int, &mut bx,
                                               &mut by);
    let mut iter: Iter = std::mem::zeroed();
    gtk::gtk_text_view_get_iter_at_location(view, &mut iter, bx, by);
    let mut line_start = iter;
    gtk::gtk_text_iter_set_line_offset(&mut line_start, 0);
    let mut line_end = line_start;
    if gtk::gtk_text_iter_ends_line(&line_end) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut line_end);
    }
    let line = iter_text(&line_start, &line_end);
    let pos_box = find(&line, b"[ ]");
    let pos_done = find(&line, b"[X]").or_else(|| find(&line, b"[x]"));
    if let Some(box_start) = pos_box.or(pos_done) {
        let char_idx = gtk::gtk_text_iter_get_line_offset(&iter);
        let box_start = box_start as c_int;
        // If clicked near the brackets: [ ] is 3 chars
        if char_idx >= box_start && char_idx <= box_start + 3 {
            let buf = gtk::gtk_text_view_get_buffer(view);
            set_box_char(buf, &line_start, box_start as usize, if pos_box.is_some() { c"X" } else { c" " });
            return TRUE;
        }
    }
    FALSE
}

/// Insert bullet list (- ), numbered list (1. ), or task (- [ ] )
///
/// # Safety
/// `buffer` is a GtkTextBuffer, `prefix` NULL or a C string.
pub unsafe extern "C" fn canvas_text_insert_list(buffer: *mut Buffer, prefix: *const c_char) {
    if prefix.is_null() {
        return;
    }
    let ins = gtk::gtk_text_buffer_get_insert(buffer);
    let mut iter: Iter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut iter, ins);
    gtk::gtk_text_iter_set_line_offset(&mut iter, 0);
    gtk::gtk_text_buffer_insert(buffer, &mut iter, prefix, -1);
}

unsafe fn insert_at_cursor(buffer: *mut Buffer, text: &[u8]) {
    let c = CString::new(text).unwrap_or_default();
    gtk::gtk_text_buffer_insert_at_cursor(buffer, c.as_ptr(), -1);
}

/// Enter key handler for auto-continuation of lists and checkboxes.
/// Returns TRUE if handled (swallowed), FALSE to let default GtkTextView
/// handler run.
///
/// # Safety
/// `view` is a GtkTextView.
pub unsafe extern "C" fn canvas_text_handle_enter(view: *mut gtk::GtkTextView) -> Gboolean {
    let buffer = gtk::gtk_text_view_get_buffer(view);
    let ins = gtk::gtk_text_buffer_get_insert(buffer);
    let mut iter: Iter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark(buffer, &mut iter, ins);
    let mut line_start = iter;
    gtk::gtk_text_iter_set_line_offset(&mut line_start, 0);

    let line = iter_text(&line_start, &iter);
    let mut i = 0;
    while i < line.len() && (line[i] == b' ' || line[i] == b'\t') {
        i += 1;
    }
    let p = &line[i..];
    let at = |k: usize| -> u8 { p.get(k).copied().unwrap_or(0) };

    // Checkbox list: "- [ ] " or "- [X] "
    if p.starts_with(b"- [ ] ") || p.starts_with(b"- [X] ") || p.starts_with(b"- [x] ") {
        if at(6) == 0 {
            // Empty item: remove checkbox on Enter
            gtk::gtk_text_buffer_delete(buffer, &mut line_start, &mut iter);
            return TRUE;
        }
        gtk::gtk_text_buffer_insert_at_cursor(buffer, c"\n- [ ] ".as_ptr(), 7);
        return TRUE;
    }

    // Bullet list: "- " or "* "
    if (at(0) == b'-' || at(0) == b'*') && at(1) == b' ' {
        if at(2) == 0 {
            // Empty bullet: clear bullet
            gtk::gtk_text_buffer_delete(buffer, &mut line_start, &mut iter);
            return TRUE;
        }
        insert_at_cursor(buffer, &[b'\n', at(0), b' ']);
        return TRUE;
    }

    // Numbered list: "1. ", "2. "
    if at(0).is_ascii_digit() {
        if let Some(dot) = find(p, b". ") {
            if dot < 6 {
                if at(dot + 2) == 0 {
                    // Empty numbered line: clear it
                    gtk::gtk_text_buffer_delete(buffer, &mut line_start, &mut iter);
                    return TRUE;
                }
                let num = crate::glib::ascii_strtoll(p).0 as c_int;
                insert_at_cursor(buffer, format!("\n{}. ", num.wrapping_add(1)).as_bytes());
                return TRUE;
            }
        }
    }
    FALSE
}

/// Keys of a text box: Enter (lists go on), Ctrl+Space / Ctrl+Shift+C
/// (checkbox), Ctrl+Alt+1 / 2 / 0 / Q (paragraph style), Ctrl+B / I / U / E
/// / H, Ctrl+Shift+S (text styles; pending: the styles of the text typed
/// next). Returns TRUE if the key was used.
///
/// # Safety
/// `view` is a GtkTextView, `pending` NULL or writable.
pub unsafe extern "C" fn canvas_text_key(view: *mut gtk::GtkTextView, pending: *mut c_uint, keyval: c_uint,
                                         state: gdk::GdkModifierType) -> Gboolean {
    use gtk4::gdk::ffi::*;
    let buffer = gtk::gtk_text_view_get_buffer(view);
    let ctrl = state & GDK_CONTROL_MASK != 0;
    let shift = state & GDK_SHIFT_MASK != 0;
    let alt = state & GDK_ALT_MASK != 0;
    let k = keyval as i32;

    if (k == GDK_KEY_Return || k == GDK_KEY_KP_Enter) && !ctrl && !alt {
        return canvas_text_handle_enter(view);
    }
    // Ctrl+Space (as in the Org editor) or Ctrl+Shift+C: toggle the checkbox
    if (ctrl && !shift && !alt && k == GDK_KEY_space) || (ctrl && shift && (k == GDK_KEY_c || k == GDK_KEY_C)) {
        canvas_text_toggle_checkbox(buffer);
        return TRUE;
    }
    if ctrl && alt {
        let presets = [(GDK_KEY_1, GDK_KEY_KP_1, PRESET_H1), (GDK_KEY_2, GDK_KEY_KP_2, PRESET_H2),
                       (GDK_KEY_0, GDK_KEY_KP_0, PRESET_BODY), (GDK_KEY_q, GDK_KEY_Q, PRESET_QUOTE)];
        for (key, kp_key, preset) in presets {
            if k == key || k == kp_key {
                canvas_text_apply_preset(buffer, preset);
                return TRUE;
            }
        }
    }
    if !ctrl {
        return FALSE;
    }
    let either = |a: i32, b: i32| k == a || k == b;
    let style = if either(GDK_KEY_b, GDK_KEY_B) {
        if shift || alt { 0 } else { STYLE_BOLD }
    } else if either(GDK_KEY_i, GDK_KEY_I) {
        if shift || alt { 0 } else { STYLE_ITALIC }
    } else if either(GDK_KEY_u, GDK_KEY_U) {
        if shift || alt { 0 } else { STYLE_UNDERLINE }
    } else if either(GDK_KEY_s, GDK_KEY_S) {
        if shift && !alt { STYLE_STRIKE } else { 0 }
    } else if either(GDK_KEY_e, GDK_KEY_E) {
        if shift || alt { 0 } else { STYLE_CODE }
    } else if either(GDK_KEY_h, GDK_KEY_H) {
        STYLE_HIGHLIGHT
    } else {
        0
    };
    if style == 0 {
        return FALSE;
    }
    canvas_text_toggle_style(buffer, pending, style);
    TRUE
}
