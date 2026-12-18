//! Markdown tables for the Markdown renderer (markup/markdown_table.rs):
//! a row split into cells, and the table as a grid widget anchored in the
//! text view (VS Code look; a table wider than the text scrolls
//! horizontally in its own frame) or, without a view, as a text table with
//! box-drawing borders.
//!
//! Written on the C API of GTK, as the C was.

use crate::glib::GPtrArray;
use crate::markup::markdown_link::{markdown_link_connect_label, markdown_link_enabled};
use crate::markup::md_out::{md_out_append_tagged, MdOut};
use crate::theme::fonts::fonts_family;
use crate::theme::palette::{palette_color, PAL_BG_CODE_INLINE, PAL_LINK, PAL_SYN_ESCAPE};
use gtk4::ffi as gtk;
use gtk4::glib::translate::{from_glib_borrow, from_glib_none};
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

use crate::theme::fonts::FONT_CODE;
use crate::theme::fonts::FONT_SCALE_CODE;

macro_rules! callback {
    ($f:expr, $t:ty) => {
        std::mem::transmute::<$t, unsafe extern "C" fn()>($f)
    };
}

fn is_punct(c: u8) -> bool {
    c.is_ascii_punctuation()
}

fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

fn find_byte(s: &[u8], from: usize, c: u8) -> Option<usize> {
    s.get(from..)?.iter().position(|&b| b == c).map(|k| from + k)
}

fn clean_table_cell_text(text: &[u8]) -> Vec<u8> {
    let mut clean = Vec::with_capacity(text.len());
    let mut p = 0;
    while p < text.len() {
        let c = text[p];
        // A backslash escape: the character as it is
        if c == b'\\' && is_punct(at(text, p + 1)) {
            clean.push(text[p + 1]);
            p += 2;
            continue;
        }
        if c == b'`' || c == b'*' || c == b'_' || c == b'~' {
            p += 1;
            continue;
        }
        if c == b'[' {
            if let Some(end) = find_byte(text, p, b']') {
                p += 1;
                clean.extend_from_slice(&text[p..end]);
                p = end;
                if at(text, p) == b']' && at(text, p + 1) == b'(' {
                    if let Some(uend) = find_byte(text, p + 2, b')') {
                        p = uend + 1;
                        continue;
                    }
                }
                continue;
            }
        }
        clean.push(c);
        p += 1;
    }
    clean
}

unsafe fn strdup(b: &[u8]) -> *mut c_char {
    crate::glib::strdup(b)
}

unsafe fn cstr<'a>(p: *const c_char) -> &'a [u8] {
    if p.is_null() {
        b""
    } else {
        CStr::from_ptr(p).to_bytes()
    }
}

/// Cells of a table row ("| a | b |"), trimmed; "\|" is a pipe. Free with
/// g_ptr_array_unref().
///
/// # Safety
/// `row_str` is a C string.
pub unsafe extern "C" fn markdown_table_split_row(row_str: *const c_char) -> *mut GPtrArray {
    let cells = glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
    let s = cstr(row_str);
    let mut p = 0;
    while at(s, p) == b' ' {
        p += 1;
    }
    if at(s, p) == b'|' {
        p += 1; // skip leading border pipe
    }
    let mut cur: Vec<u8> = Vec::new();
    while p < s.len() {
        if s[p] == b'\\' && at(s, p + 1) == b'|' {
            cur.push(b'|');
            p += 2;
            continue;
        }
        if s[p] == b'|' {
            let mut rest = p + 1;
            while at(s, rest) == b' ' {
                rest += 1;
            }
            if at(s, rest) == 0 {
                break;
            }
            glib::g_ptr_array_add(cells, strdup(crate::glib::strip(&cur)).cast());
            cur.clear();
            p += 1;
            continue;
        }
        cur.push(s[p]);
        p += 1;
    }
    if !cur.is_empty() {
        glib::g_ptr_array_add(cells, strdup(crate::glib::strip(&cur)).cast());
    }
    cells.cast()
}

unsafe fn escape(b: &[u8]) -> Vec<u8> {
    let e = glib::g_markup_escape_text(b.as_ptr().cast(), b.len() as isize);
    let v = cstr(e).to_vec();
    glib::g_free(e.cast());
    v
}

unsafe fn printf_escaped(format: &CStr, a: *const c_char) -> Vec<u8> {
    let e = glib::g_markup_printf_escaped(format.as_ptr(), a);
    let v = cstr(e).to_vec();
    glib::g_free(e.cast());
    v
}

/// Pango markup of a table cell's inline Markdown (code, bold, italic,
/// strikethrough, links, backslash escapes), escaped: the bytes of text
/// from i to len (text goes on after len: the C read the character at the
/// end whole)
unsafe fn cell_markup_append(out: &mut Vec<u8>, text: &[u8], start: usize, len: usize, links: bool) {
    let mut i = start;
    while i < len {
        let p = i;
        let c = text[p];
        if c == b'\\' && i + 1 < len && is_punct(text[p + 1]) {
            out.extend_from_slice(&escape(&text[p + 1..p + 2]));
            i += 2;
            continue;
        }
        if c == b'`' {
            if let Some(e) = text[p + 1..len].iter().position(|&b| b == b'`').map(|k| p + 1 + k) {
                let esc = escape(&text[p + 1..e]);
                let family = fonts_family(FONT_CODE);
                let size = (FONT_SCALE_CODE * 100.0) as c_int;
                let span = glib::g_markup_printf_escaped(
                    c"<span font_family=\"%s\" size=\"%d%%\" foreground=\"%s\" background=\"%s\">".as_ptr(),
                    family,
                    size,
                    palette_color(PAL_SYN_ESCAPE as c_int),
                    palette_color(PAL_BG_CODE_INLINE as c_int),
                );
                out.extend_from_slice(cstr(span));
                glib::g_free(span.cast());
                out.extend_from_slice(&esc);
                out.extend_from_slice(b"</span>");
                i = e + 1;
                continue;
            }
        }
        if (c == b'*' || c == b'_' || c == b'~') && i + 1 < len && text[p + 1] == c {
            let marker = [c, c];
            let e = if p + 2 <= len {
                text[p + 2..len].windows(2).position(|w| w == marker).map(|k| p + 2 + k)
            } else {
                None
            };
            if let Some(e) = e {
                let tag: &[u8] = if c == b'~' { b"s" } else { b"b" };
                out.push(b'<');
                out.extend_from_slice(tag);
                out.push(b'>');
                cell_markup_append(out, text, p + 2, e, links);
                out.extend_from_slice(b"</");
                out.extend_from_slice(tag);
                out.push(b'>');
                i = e + 2;
                continue;
            }
        }
        if c == b'*' || c == b'_' {
            let e = text[p + 1..len].iter().position(|&b| b == c).map(|k| p + 1 + k);
            if let Some(e) = e {
                if e > p + 1 {
                    out.extend_from_slice(b"<i>");
                    cell_markup_append(out, text, p + 1, e, links);
                    out.extend_from_slice(b"</i>");
                    i = e + 1;
                    continue;
                }
            }
        }
        if c == b'[' {
            let close = text[p..len].iter().position(|&b| b == b']').map(|k| p + k);
            if let Some(close) = close {
                if close + 1 < len && text[close + 1] == b'(' {
                    let paren = text[close..len].iter().position(|&b| b == b')').map(|k| close + k);
                    if let Some(paren) = paren {
                        if links {
                            // followed: GtkLabel link (markdown_link_connect_label())
                            let url = crate::glib::cstring(&text[close + 2..paren]);
                            out.extend_from_slice(&printf_escaped(c"<a href=\"%s\">", url.as_ptr()));
                        }
                        out.extend_from_slice(b"<span foreground=\"");
                        out.extend_from_slice(cstr(palette_color(PAL_LINK as c_int)));
                        out.extend_from_slice(b"\">");
                        cell_markup_append(out, text, p + 1, close, links);
                        out.extend_from_slice(if links { b"</span></a>" } else { b"</span>" });
                        i = paren + 1;
                        continue;
                    }
                }
            }
        }
        let n = match c {
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            0xF8..=0xFB => 5,
            0xFC..=0xFD => 6,
            _ => 1,
        };
        let n = n.min(text.len() - p);
        out.extend_from_slice(&escape(&text[p..p + n]));
        i += n;
    }
}

fn cell_markup(text: &[u8], links: bool) -> Vec<u8> {
    let mut out = Vec::new();
    // SAFETY: GLib string calls on slices of text
    unsafe { cell_markup_append(&mut out, text, 0, text.len(), links) };
    out
}

/// Column alignment from the separator row: ":--" left, "--:" right, ":-:" center
fn cell_align(sep_cell: &[u8]) -> f32 {
    let n = sep_cell.len();
    let left = n > 0 && sep_cell[0] == b':';
    let right = n > 0 && sep_cell[n - 1] == b':';
    if left && right {
        0.5
    } else if right {
        1.0
    } else {
        0.0
    }
}

/// The text view sizes an anchored widget at its minimum: the table's frame
/// asks for the table's width, at most the width of the text, and scrolls
/// the rest horizontally (followed on each resize of the view). The view's
/// scrolled window must scroll horizontally too (not GTK_POLICY_NEVER), or
/// the frame's width would hold the view at its old width.
unsafe extern "C" fn fit_table_frame(hadj: *mut gtk::GtkAdjustment, data: *mut c_void) {
    let frame = data as *mut gtk::GtkWidget;
    let view = gtk::gtk_widget_get_ancestor(frame, gtk::gtk_text_view_get_type());
    let page = gtk::gtk_adjustment_get_page_size(hadj) as c_int;
    if view.is_null() || page <= 0 {
        return;
    }
    // - 1: the text layout keeps a pixel for the cursor after the table
    let avail = page - gtk::gtk_text_view_get_left_margin(view.cast()) - gtk::gtk_text_view_get_right_margin(view.cast())
                - 1;
    let grid = gtk::gtk_scrolled_window_get_child(frame.cast());
    let (mut minimum, mut natural) = (0, 0);
    gtk::gtk_widget_measure(grid, gtk::GTK_ORIENTATION_HORIZONTAL, -1, &mut minimum, &mut natural, null_mut(),
                            null_mut());
    let width = natural.min(avail).max(1);
    // As tall as the table at the width it is shown at (a frame left to
    // itself would be as tall as the table at its smallest width, its rows
    // wrapped most: space under a table shown wider)
    let mut height = 0;
    gtk::gtk_widget_measure(grid, gtk::GTK_ORIENTATION_VERTICAL, width.max(minimum), &mut height, null_mut(),
                            null_mut(), null_mut());
    // A fixed (not overlay) scrollbar takes room under the table, which the
    // frame does not count: add it when the table overflows
    let mut overlay: glib::gboolean = glib::GTRUE;
    gobject::g_object_get(gtk::gtk_widget_get_settings(frame).cast(), c"gtk-overlay-scrolling".as_ptr(),
                          &mut overlay as *mut glib::gboolean, std::ptr::null::<c_char>());
    if minimum > width && !(overlay != 0 && gtk::gtk_scrolled_window_get_overlay_scrolling(frame.cast()) != 0) {
        let mut bar_h = 0;
        gtk::gtk_widget_measure(gtk::gtk_scrolled_window_get_hscrollbar(frame.cast()), gtk::GTK_ORIENTATION_VERTICAL,
                                -1, null_mut(), &mut bar_h, null_mut(), null_mut());
        height += bar_h;
    }
    let (mut old_w, mut old_h) = (0, 0);
    gtk::gtk_widget_get_size_request(frame, &mut old_w, &mut old_h);
    if width != old_w || height != old_h {
        gtk::gtk_widget_set_size_request(frame, width, height);
    }
}

/// Tables of a view waiting for their first fit (GPtrArray of frames)
const PENDING_FITS_KEY: &CStr = c"lookin-md-table-fits";

unsafe extern "C" fn fit_pending_tables(data: *mut c_void) -> glib::gboolean {
    let view = data as *mut gobject::GObject;
    let frames = gobject::g_object_steal_data(view, PENDING_FITS_KEY.as_ptr()) as *mut glib::GPtrArray;
    let hadj = gtk::gtk_scrollable_get_hadjustment(view.cast());
    if !frames.is_null() {
        for i in 0..(*frames).len as usize {
            if hadj.is_null() {
                break;
            }
            fit_table_frame(hadj, *(*frames).pdata.add(i));
        }
        glib::g_ptr_array_unref(frames);
    }
    glib::GFALSE
}

unsafe extern "C" fn object_unref(p: *mut c_void) {
    gobject::g_object_unref(p.cast());
}

unsafe extern "C" fn ptr_array_unref(p: *mut c_void) {
    glib::g_ptr_array_unref(p.cast());
}

/// Fit the frame before the next frame of the view, with the other tables
/// inserted until then: measuring right after each insertion validates the
/// styles of the view again each time (seconds for a document of hundreds
/// of tables), measuring them together validates them once
unsafe fn fit_table_later(view: *mut gtk::GtkTextView, frame: *mut gtk::GtkWidget) {
    let mut frames = gobject::g_object_get_data(view.cast(), PENDING_FITS_KEY.as_ptr()) as *mut glib::GPtrArray;
    if frames.is_null() {
        frames = glib::g_ptr_array_new_with_free_func(Some(object_unref));
        gobject::g_object_set_data_full(view.cast(), PENDING_FITS_KEY.as_ptr(), frames.cast(), Some(ptr_array_unref));
        // Before the layout of the next frame (GDK_PRIORITY_REDRAW)
        glib::g_idle_add_full(glib::G_PRIORITY_HIGH_IDLE, Some(fit_pending_tables), gobject::g_object_ref(view.cast()).cast(),
                              Some(object_unref));
    }
    glib::g_ptr_array_add(frames, gobject::g_object_ref(frame.cast()).cast());
}

/// The wheel over a table scrolls the text around it, as over the rest of
/// the text: the frame (vertical policy EXTERNAL) would take it for itself.
/// Shift+wheel stays with the frame (a wide table scrolls sideways).
unsafe extern "C" fn on_frame_scroll(ctrl: *mut gtk::GtkEventControllerScroll, _dx: f64, dy: f64, _data: *mut c_void)
                                     -> glib::gboolean {
    let state = gtk::gtk_event_controller_get_current_event_state(ctrl.cast());
    if dy == 0.0 || (state & gtk4::gdk::ffi::GDK_SHIFT_MASK) != 0 {
        return glib::GFALSE;
    }
    let frame = gtk::gtk_event_controller_get_widget(ctrl.cast());
    let mut w = gtk::gtk_widget_get_parent(frame);
    while !w.is_null() {
        // The first scrolled window around with something to scroll (the
        // preview's may scroll without a scrollbar: EXTERNAL, its minimap)
        let mut vpolicy = gtk::GTK_POLICY_NEVER;
        let is_sw = gobject::g_type_check_instance_is_a(w.cast(), gtk::gtk_scrolled_window_get_type()) != 0;
        if is_sw {
            gtk::gtk_scrolled_window_get_policy(w.cast(), null_mut(), &mut vpolicy);
        }
        let adj = if vpolicy != gtk::GTK_POLICY_NEVER { gtk::gtk_scrolled_window_get_vadjustment(w.cast()) } else {
            null_mut()
        };
        if adj.is_null()
           || gtk::gtk_adjustment_get_upper(adj) - gtk::gtk_adjustment_get_lower(adj)
              <= gtk::gtk_adjustment_get_page_size(adj)
        {
            w = gtk::gtk_widget_get_parent(w);
            continue;
        }
        // As GtkScrolledWindow does: a wheel step scrolls page^(2/3)
        let step = if gtk::gtk_event_controller_scroll_get_unit(ctrl) == gtk4::gdk::ffi::GDK_SCROLL_UNIT_WHEEL {
            gtk::gtk_adjustment_get_page_size(adj).powf(2.0 / 3.0)
        } else {
            1.0
        };
        gtk::gtk_adjustment_set_value(adj, gtk::gtk_adjustment_get_value(adj) + dy * step);
        return glib::GTRUE;
    }
    glib::GFALSE
}

type ScrollHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerScroll, f64, f64, *mut c_void) -> glib::gboolean;
type AdjHandler = unsafe extern "C" fn(*mut gtk::GtkAdjustment, *mut c_void);

unsafe fn ptr_items<'a>(a: *const GPtrArray) -> &'a [*mut c_char] {
    crate::glib::ptr_array_items::<c_char>(a)
}

/// Table as a grid widget in the text (VS Code: no vertical borders, a line
/// under the header, faint lines between rows; CSS in theme.c)
///
/// # Safety
/// `buffer` is the buffer of `view`, `iter` an iterator of it; rows a
/// GPtrArray of GPtrArrays of C strings, aligns a GPtrArray of C strings.
pub unsafe extern "C" fn markdown_table_insert_grid(buffer: *mut gtk::GtkTextBuffer, view: *mut gtk::GtkTextView,
                                                    iter: *mut gtk::GtkTextIter, rows: *mut GPtrArray,
                                                    aligns: *mut GPtrArray, cols: c_uint) {
    if cols == 0 {
        return;
    }
    let grid = gtk::gtk_grid_new();
    gtk::gtk_widget_add_css_class(grid, c"md-table".as_ptr());
    let row_list = crate::glib::ptr_array_items::<GPtrArray>(rows);
    let align_list = ptr_items(aligns);
    for (r, &cells) in row_list.iter().enumerate() {
        let cell_list = ptr_items(cells);
        for c in 0..cols as usize {
            let text = if c < cell_list.len() { cstr(cell_list[c]) } else { b"" };
            let links = markdown_link_enabled(&from_glib_none(buffer));
            let markup = crate::glib::cstring(&cell_markup(text, links));
            let label = gtk::gtk_label_new(std::ptr::null());
            gtk::gtk_label_set_markup(label.cast(), markup.as_ptr());
            if links {
                // borrowed: the label is still floating
                markdown_link_connect_label(&from_glib_borrow(label.cast::<gtk::GtkLabel>()), &from_glib_borrow(view));
            }
            let align = if c < align_list.len() { cell_align(cstr(align_list[c])) } else { 0.0 };
            gtk::gtk_label_set_xalign(label.cast(), align);
            gtk::gtk_label_set_wrap(label.cast(), glib::GTRUE);
            gtk::gtk_label_set_wrap_mode(label.cast(), gtk4::pango::ffi::PANGO_WRAP_WORD_CHAR);
            // The text view gives anchored widgets their minimum size: ask for
            // the cell's length (up to 30 chars) so short cells never wrap
            let visible = clean_table_cell_text(text);
            let chars = (crate::glib::utf8_strlen(&visible) as c_int + 1).min(30); // +1: bold header
            gtk::gtk_label_set_width_chars(label.cast(), chars);
            gtk::gtk_label_set_max_width_chars(label.cast(), 48);
            gtk::gtk_label_set_selectable(label.cast(), glib::GTRUE);
            gtk::gtk_widget_set_focusable(label, glib::GFALSE);
            gtk::gtk_widget_set_valign(label, gtk::GTK_ALIGN_FILL);
            gtk::gtk_widget_add_css_class(label, if r == 0 { c"md-th".as_ptr() } else { c"md-td".as_ptr() });
            if r > 1 {
                gtk::gtk_widget_add_css_class(label, c"md-td-sep".as_ptr());
            }
            gtk::gtk_grid_attach(grid.cast(), label, c as c_int, r as c_int, 1, 1);
        }
    }
    let frame = gtk::gtk_scrolled_window_new();
    gtk::gtk_widget_add_css_class(frame, c"md-table-frame".as_ptr());
    // EXTERNAL, not NEVER: the frame's height is the one fit_table_frame()
    // asks for, not the table's tallest
    gtk::gtk_scrolled_window_set_policy(frame.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_EXTERNAL);
    gtk::gtk_scrolled_window_set_propagate_natural_height(frame.cast(), glib::GTRUE);
    gtk::gtk_scrolled_window_set_child(frame.cast(), grid);
    let wheel = gtk::gtk_event_controller_scroll_new(gtk::GTK_EVENT_CONTROLLER_SCROLL_VERTICAL);
    gtk::gtk_event_controller_set_propagation_phase(wheel, gtk::GTK_PHASE_CAPTURE);
    gobject::g_signal_connect_data(wheel.cast(), c"scroll".as_ptr(), Some(callback!(on_frame_scroll, ScrollHandler)),
                                   null_mut(), None, 0);
    gtk::gtk_widget_add_controller(frame, wheel);
    let anchor = gtk::gtk_text_buffer_create_child_anchor(buffer, iter);
    gtk::gtk_text_view_add_child_at_anchor(view, frame, anchor);
    let hadj = gtk::gtk_scrollable_get_hadjustment(view.cast());
    if !hadj.is_null() {
        // Disconnected when the frame goes (the text is rendered again)
        gobject::g_signal_connect_object(hadj.cast(), c"changed".as_ptr(), Some(callback!(fit_table_frame, AdjHandler)),
                                         frame.cast(), 0);
        fit_table_later(view, frame);
    }
}

/// Without a view (no widgets): a text table with box-drawing borders
///
/// # Safety
/// `out` is from md_out_new(); rows a GPtrArray of GPtrArrays of C strings
/// (g_free()d: their cells are replaced by their plain text).
pub unsafe extern "C" fn markdown_table_append_text(out: *mut MdOut, rows: *mut GPtrArray, cols: c_uint) {
    if cols == 0 {
        return;
    }
    let row_list = crate::glib::ptr_array_items::<GPtrArray>(rows);
    for &rc in row_list {
        let rc = rc as *mut glib::GPtrArray;
        for c in 0..(*rc).len as usize {
            let slot = (*rc).pdata.add(c);
            let cleaned = strdup(&clean_table_cell_text(cstr(*slot as *const c_char)));
            glib::g_free(*slot);
            *slot = cleaned.cast();
        }
    }
    let cols = cols as usize;
    let mut col_widths = vec![3usize; cols];
    for &rc in row_list {
        let cells = ptr_items(rc);
        for c in 0..cells.len().min(cols) {
            let clen = crate::glib::utf8_strlen(cstr(cells[c]));
            if clen > col_widths[c] {
                col_widths[c] = clen;
            }
        }
    }

    let mut border_top = "┌".to_string();
    let mut border_mid = "├".to_string();
    let mut border_bot = "└".to_string();
    for c in 0..cols {
        for _ in 0..col_widths[c] + 2 {
            border_top.push('─');
            border_mid.push('─');
            border_bot.push('─');
        }
        if c + 1 < cols {
            border_top.push('┬');
            border_mid.push('┼');
            border_bot.push('┴');
        } else {
            border_top.push_str("┐\n");
            border_mid.push_str("┤\n");
            border_bot.push_str("┘\n");
        }
    }
    let tagged = |text: &[u8], tag: &CStr| {
        let t = crate::glib::cstring(text);
        md_out_append_tagged(out, t.as_ptr(), tag.as_ptr());
    };

    tagged(border_top.as_bytes(), c"md_table_border");

    for (r, &rc) in row_list.iter().enumerate() {
        let cells = ptr_items(rc);
        let mut row_str = "│".as_bytes().to_vec();
        for c in 0..cols {
            let cell_text = if c < cells.len() { cstr(cells[c]) } else { b"" };
            let clen = crate::glib::utf8_strlen(cell_text);
            let pad = col_widths[c].saturating_sub(clen);
            row_str.push(b' ');
            row_str.extend_from_slice(cell_text);
            row_str.extend(std::iter::repeat(b' ').take(pad));
            row_str.extend_from_slice(" │".as_bytes());
        }
        row_str.push(b'\n');
        tagged(&row_str, if r == 0 { c"md_table_header" } else { c"md_table" });
        if r == 0 {
            tagged(border_mid.as_bytes(), c"md_table_border");
        }
    }

    tagged(border_bot.as_bytes(), c"md_table_border");
}
