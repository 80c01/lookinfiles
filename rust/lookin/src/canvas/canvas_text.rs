//! The text of a Canvas text box (canvas/canvas_text.rs): the style
//! tags (CanvasStyle bit order), the indent levels, presets, lists and
//! checkboxes, and the keys of a text box.
#![forbid(unsafe_code)]

use crate::markup::html_tags::{tag_make, TagVal};
use gtk4::prelude::*;
use gtk4::{TextBuffer, TextIter, TextTag, TextView};
use std::ffi::{c_int, c_uint, CStr, CString};

use TagVal::{D, I, S};

/// CanvasPreset
pub const CANVAS_PRESET_H1: c_int = 0;
pub const CANVAS_PRESET_H2: c_int = 1;
pub const CANVAS_PRESET_BODY: c_int = 2;
pub const CANVAS_PRESET_QUOTE: c_int = 3;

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

/// Tag names in bit order
pub const CANVAS_TEXT_STYLE_TAGS: [&CStr; 17] = [
    c"b",
    c"i",
    c"u",
    c"s",
    c"code",
    c"h",
    c"h2",
    c"mark",
    c"serif",
    c"mono",
    c"sm",
    c"lg",
    c"c-muted",
    c"c-accent",
    c"c-danger",
    c"c-success",
    c"c-warning",
];

/// The tag of the table named name
fn lookup(buffer: &TextBuffer, name: &CStr) -> Option<TextTag> {
    buffer.tag_table().lookup(name.to_str().unwrap_or_default())
}

/// The iterator at the start of a line (the end of the buffer past the last)
fn line_iter(buffer: &TextBuffer, line: c_int) -> TextIter {
    buffer.iter_at_line(line).unwrap_or_else(|| buffer.end_iter())
}

/// The iterator at the insertion cursor
fn cursor_iter(buffer: &TextBuffer) -> TextIter {
    buffer.iter_at_mark(&buffer.get_insert())
}

/// The end of the line of iter (iter itself when it ends the line)
fn line_end_of(iter: &TextIter) -> TextIter {
    let mut end = *iter;
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    end
}

/// Get the GtkTextTag for the given bit index (0..CANVAS_TEXT_STYLE_COUNT-1)
pub fn canvas_text_style_tag(buffer: &TextBuffer, bit_index: c_uint) -> Option<TextTag> {
    if bit_index >= CANVAS_TEXT_STYLE_COUNT {
        return None;
    }
    let name = CANVAS_TEXT_STYLE_TAGS[bit_index as usize];
    // text_tag_ensure(): the tag of the table when there is one
    if let Some(tag) = lookup(buffer, name) {
        return Some(tag);
    }
    let ensure = |props: &[(&CStr, TagVal)]| Some(tag_make(buffer, name, true, props));
    match bit_index {
        0 => ensure(&[(c"weight", I(WEIGHT_BOLD))]),
        1 => ensure(&[(c"style", I(STYLE_ITALIC_P))]),
        2 => ensure(&[(c"underline", I(UNDERLINE_SINGLE))]),
        3 => ensure(&[(c"strikethrough", I(1))]),
        4 => ensure(&[
            (c"family", S(c"@font_code")),
            (c"background", S(c"@bg_code_inline")),
            (c"scale", D(FONT_SCALE_CODE)),
        ]),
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
        _ => None,
    }
}

fn indent_name(level: c_int) -> CString {
    CString::new(format!("indent_{level}")).unwrap_or_default()
}

/// Ensure all font/color/weight tags exist on the buffer
pub fn canvas_text_ensure_tags(buffer: &TextBuffer) {
    for k in 0..CANVAS_TEXT_STYLE_COUNT {
        canvas_text_style_tag(buffer, k);
    }
    for level in 1..=6 {
        let name = indent_name(level);
        if lookup(buffer, &name).is_none() {
            tag_make(buffer, &name, true, &[(c"left-margin", I(level * 24))]);
        }
    }
}

/// Bitmask of CanvasStyle flags active at iter
pub fn canvas_text_styles_at(buffer: &TextBuffer, iter: &TextIter) -> c_uint {
    let mut styles = 0;
    for k in 0..CANVAS_TEXT_STYLE_COUNT {
        if canvas_text_style_tag(buffer, k).is_some_and(|tag| iter.has_tag(&tag)) {
            styles |= 1 << k;
        }
    }
    styles
}

/// Apply styles bitmask to range [start, end)
pub fn canvas_text_apply_styles(buffer: &TextBuffer, start: c_int, end: c_int, styles: c_uint) {
    for k in 0..CANVAS_TEXT_STYLE_COUNT {
        if styles & (1 << k) == 0 {
            continue;
        }
        let s = buffer.iter_at_offset(start);
        let e = buffer.iter_at_offset(end);
        if let Some(tag) = canvas_text_style_tag(buffer, k) {
            buffer.apply_tag(&tag, &s, &e);
        }
    }
}

/// Styles the format bar shows as on: those over the whole selection, or
/// those of the text typed next at the cursor (pending toggles them)
pub fn canvas_text_active_styles(buffer: &TextBuffer, pending: c_uint) -> c_uint {
    let mut styles = 0;
    if let Some((s, e)) = buffer.selection_bounds() {
        for k in 0..CANVAS_TEXT_STYLE_COUNT {
            let Some(tag) = canvas_text_style_tag(buffer, k) else { continue };
            if !s.has_tag(&tag) {
                continue;
            }
            let mut t = s;
            if !t.forward_to_tag_toggle(Some(&tag)) || t >= e {
                styles |= 1 << k;
            }
        }
        return styles;
    }
    // As typing does: the styles of the previous character on the line
    let mut prev = cursor_iter(buffer);
    if prev.backward_char() && prev.char() != '\n' {
        styles = canvas_text_styles_at(buffer, &prev);
    }
    styles ^ pending
}

/// Toggle a style bit on the current selection or update pending styles
pub fn canvas_text_toggle_style(buffer: &TextBuffer, pending: Option<&mut c_uint>, style: c_uint) {
    // g_bit_nth_lsf(style, -1): the lowest bit set, -1 when none
    let k = if style == 0 { u32::MAX } else { style.trailing_zeros() };
    let Some((s, e)) = buffer.selection_bounds() else {
        if let Some(pending) = pending {
            *pending ^= style;
        }
        return;
    };
    let Some(tag) = canvas_text_style_tag(buffer, k) else { return };
    let mut all = true;
    let mut i = s;
    while i < e {
        if !i.has_tag(&tag) {
            all = false;
            break;
        }
        i.forward_char();
    }
    if all {
        buffer.remove_tag(&tag, &s, &e);
    } else {
        buffer.apply_tag(&tag, &s, &e);
    }
}

/// Apply a style preset to the current paragraph or selection (H1, H2,
/// Body, Quote)
pub fn canvas_text_apply_preset(buffer: &TextBuffer, preset: c_int) {
    let (s, e) = buffer.selection_bounds().unwrap_or_else(|| {
        let mut s = cursor_iter(buffer);
        s.set_line_offset(0);
        let e = line_end_of(&s);
        (s, e)
    });
    let h1 = canvas_text_style_tag(buffer, 5);
    let h2 = canvas_text_style_tag(buffer, 6);
    let mark = canvas_text_style_tag(buffer, 7);
    let code = canvas_text_style_tag(buffer, 4);
    let muted = canvas_text_style_tag(buffer, 12);
    let italic = canvas_text_style_tag(buffer, 1);
    for t in [&h1, &h2, &mark, &code, &muted, &italic].into_iter().flatten() {
        buffer.remove_tag(t, &s, &e);
    }
    let apply = |t: &Option<TextTag>| {
        if let Some(t) = t {
            buffer.apply_tag(t, &s, &e);
        }
    };
    match preset {
        PRESET_H1 => apply(&h1),
        PRESET_H2 => apply(&h2),
        PRESET_BODY => {}
        PRESET_QUOTE => {
            apply(&muted);
            apply(&italic);
            canvas_text_indent(buffer, 1);
        }
        _ => {}
    }
}

fn line_indent_level(buffer: &TextBuffer, line_iter: &TextIter) -> c_int {
    for lvl in (1..=6).rev() {
        if lookup(buffer, &indent_name(lvl)).is_some_and(|tag| line_iter.has_tag(&tag)) {
            return lvl;
        }
    }
    0
}

/// Adjust margin/indent of selected paragraphs (step = +1 or -1)
pub fn canvas_text_indent(buffer: &TextBuffer, step: c_int) {
    let (s, e) = buffer.selection_bounds().unwrap_or_else(|| {
        let s = cursor_iter(buffer);
        (s, s)
    });
    let start_line = s.line();
    let end_line = e.line();
    for line in start_line..=end_line {
        let line_start = line_iter(buffer, line);
        let line_end = line_end_of(&line_start);
        let cur_lvl = line_indent_level(buffer, &line_start);
        for lvl in 1..=6 {
            if let Some(tag) = lookup(buffer, &indent_name(lvl)) {
                buffer.remove_tag(&tag, &line_start, &line_end);
            }
        }
        let new_lvl = (cur_lvl.wrapping_add(step)).clamp(0, 6);
        if new_lvl > 0 {
            if let Some(tag) = lookup(buffer, &indent_name(new_lvl)) {
                buffer.apply_tag(&tag, &line_start, &line_end);
            }
        }
    }
}

/// The text of [from, to), as bytes
fn iter_text(from: &TextIter, to: &TextIter) -> Vec<u8> {
    from.text(to).as_bytes().to_vec()
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Replace the character after the bracket at byte offset at of the line
/// with what (one character)
fn set_box_char(buffer: &TextBuffer, line_start: &TextIter, at: usize, what: &str) {
    let mut c1 = *line_start;
    c1.forward_chars(at as c_int + 1);
    let mut c2 = c1;
    c2.forward_char();
    buffer.delete(&mut c1, &mut c2);
    buffer.insert(&mut c1, what);
}

/// Toggle checkbox on the line at cursor, or insert a new checkbox if
/// none: [ ] <-> [X]
pub fn canvas_text_toggle_checkbox(buffer: &TextBuffer) -> bool {
    let mut line_start = cursor_iter(buffer);
    line_start.set_line_offset(0);
    let line_end = line_end_of(&line_start);
    let line = iter_text(&line_start, &line_end);
    let cb = find(&line, b"[ ]");
    let cb_done = find(&line, b"[X]").or_else(|| find(&line, b"[x]"));
    // The offset is in bytes, moved by as many characters (as the C did)
    if let Some(offset) = cb {
        set_box_char(buffer, &line_start, offset, "X");
    } else if let Some(offset) = cb_done {
        set_box_char(buffer, &line_start, offset, " ");
    } else {
        // No checkbox on line: insert "- [ ] " at start
        buffer.insert(&mut line_start, "- [ ] ");
    }
    true
}

/// gtk_text_view_get_iter_at_location(), its iterator also when the place
/// is not over text (the nearest one: gtk4-rs gives None then): the start
/// of the line left of the text, its end right of it
fn iter_at_location(view: &TextView, x: c_int, y: c_int) -> TextIter {
    view.iter_at_location(x, y).unwrap_or_else(|| {
        let (mut iter, _) = view.line_at_y(y);
        if x > 0 && !iter.ends_line() {
            iter.forward_to_line_end();
        }
        iter
    })
}

/// Toggle checkbox when user clicks near [ ] or [X] in the text view
pub fn canvas_text_click_checkbox(view: &TextView, x: f64, y: f64) -> bool {
    let (bx, by) = view.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as c_int, y as c_int);
    let iter = iter_at_location(view, bx, by);
    let mut line_start = iter;
    line_start.set_line_offset(0);
    let line_end = line_end_of(&line_start);
    let line = iter_text(&line_start, &line_end);
    let pos_box = find(&line, b"[ ]");
    let pos_done = find(&line, b"[X]").or_else(|| find(&line, b"[x]"));
    if let Some(box_start) = pos_box.or(pos_done) {
        let char_idx = iter.line_offset();
        let box_start = box_start as c_int;
        // If clicked near the brackets: [ ] is 3 chars
        if char_idx >= box_start && char_idx <= box_start + 3 {
            set_box_char(&view.buffer(), &line_start, box_start as usize, if pos_box.is_some() { "X" } else { " " });
            return true;
        }
    }
    false
}

/// Insert bullet list (- ), numbered list (1. ), or task (- [ ] )
pub fn canvas_text_insert_list(buffer: &TextBuffer, prefix: &str) {
    let mut iter = cursor_iter(buffer);
    iter.set_line_offset(0);
    buffer.insert(&mut iter, prefix);
}

fn insert_at_cursor(buffer: &TextBuffer, text: &[u8]) {
    buffer.insert_at_cursor(&String::from_utf8_lossy(text));
}

/// Enter key handler for auto-continuation of lists and checkboxes.
/// Returns true if handled (swallowed), false to let default GtkTextView
/// handler run.
pub fn canvas_text_handle_enter(view: &TextView) -> bool {
    let buffer = view.buffer();
    let mut iter = cursor_iter(&buffer);
    let mut line_start = iter;
    line_start.set_line_offset(0);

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
            buffer.delete(&mut line_start, &mut iter);
            return true;
        }
        buffer.insert_at_cursor("\n- [ ] ");
        return true;
    }

    // Bullet list: "- " or "* "
    if (at(0) == b'-' || at(0) == b'*') && at(1) == b' ' {
        if at(2) == 0 {
            // Empty bullet: clear bullet
            buffer.delete(&mut line_start, &mut iter);
            return true;
        }
        insert_at_cursor(&buffer, &[b'\n', at(0), b' ']);
        return true;
    }

    // Numbered list: "1. ", "2. "
    if at(0).is_ascii_digit() {
        if let Some(dot) = find(p, b". ") {
            if dot < 6 {
                if at(dot + 2) == 0 {
                    // Empty numbered line: clear it
                    buffer.delete(&mut line_start, &mut iter);
                    return true;
                }
                let num = crate::glib::ascii_strtoll(p).0 as c_int;
                insert_at_cursor(&buffer, format!("\n{}. ", num.wrapping_add(1)).as_bytes());
                return true;
            }
        }
    }
    false
}

/// Keys of a text box: Enter (lists go on), Ctrl+Space / Ctrl+Shift+C
/// (checkbox), Ctrl+Alt+1 / 2 / 0 / Q (paragraph style), Ctrl+B / I / U / E
/// / H, Ctrl+Shift+S (text styles; pending: the styles of the text typed
/// next). Returns true if the key was used.
pub fn canvas_text_key(view: &TextView, pending: Option<&mut c_uint>, keyval: c_uint, state: c_uint) -> bool {
    use gtk4::gdk::ffi::*;
    let buffer = view.buffer();
    let ctrl = state & GDK_CONTROL_MASK != 0;
    let shift = state & GDK_SHIFT_MASK != 0;
    let alt = state & GDK_ALT_MASK != 0;
    let k = keyval as i32;

    if (k == GDK_KEY_Return || k == GDK_KEY_KP_Enter) && !ctrl && !alt {
        return canvas_text_handle_enter(view);
    }
    // Ctrl+Space (as in the Org editor) or Ctrl+Shift+C: toggle the checkbox
    if (ctrl && !shift && !alt && k == GDK_KEY_space) || (ctrl && shift && (k == GDK_KEY_c || k == GDK_KEY_C)) {
        canvas_text_toggle_checkbox(&buffer);
        return true;
    }
    if ctrl && alt {
        let presets = [
            (GDK_KEY_1, GDK_KEY_KP_1, PRESET_H1),
            (GDK_KEY_2, GDK_KEY_KP_2, PRESET_H2),
            (GDK_KEY_0, GDK_KEY_KP_0, PRESET_BODY),
            (GDK_KEY_q, GDK_KEY_Q, PRESET_QUOTE),
        ];
        for (key, kp_key, preset) in presets {
            if k == key || k == kp_key {
                canvas_text_apply_preset(&buffer, preset);
                return true;
            }
        }
    }
    if !ctrl {
        return false;
    }
    let either = |a: i32, b: i32| k == a || k == b;
    let style = if either(GDK_KEY_b, GDK_KEY_B) {
        if shift || alt {
            0
        } else {
            STYLE_BOLD
        }
    } else if either(GDK_KEY_i, GDK_KEY_I) {
        if shift || alt {
            0
        } else {
            STYLE_ITALIC
        }
    } else if either(GDK_KEY_u, GDK_KEY_U) {
        if shift || alt {
            0
        } else {
            STYLE_UNDERLINE
        }
    } else if either(GDK_KEY_s, GDK_KEY_S) {
        if shift && !alt {
            STYLE_STRIKE
        } else {
            0
        }
    } else if either(GDK_KEY_e, GDK_KEY_E) {
        if shift || alt {
            0
        } else {
            STYLE_CODE
        }
    } else if either(GDK_KEY_h, GDK_KEY_H) {
        STYLE_HIGHLIGHT
    } else {
        0
    };
    if style == 0 {
        return false;
    }
    canvas_text_toggle_style(&buffer, pending, style);
    true
}
