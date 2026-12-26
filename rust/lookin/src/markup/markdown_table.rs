//! Markdown tables for the Markdown renderer (markup/markdown_table.rs):
//! a row split into cells, and the table as a grid widget anchored in the
//! text view (VS Code look; a table wider than the text scrolls
//! horizontally in its own frame) or, without a view, as a text table with
//! box-drawing borders.

#![forbid(unsafe_code)]

use crate::glib::markup_escape as escape;
use crate::markup::markdown_link::{markdown_link_connect_label, markdown_link_enabled};
use crate::markup::md_out::MdOut;
use crate::theme::fonts::FontRole;
use crate::theme::palette::{color_bytes, PAL_BG_CODE_INLINE, PAL_LINK, PAL_SYN_ESCAPE};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

use crate::theme::fonts::FONT_SCALE_CODE;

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

/// Cells of a table row ("| a | b |", up to a NUL byte), trimmed; "\|" is
/// a pipe
pub fn markdown_table_split_row(row_str: &[u8]) -> Vec<Vec<u8>> {
    let mut cells = Vec::new();
    let s = crate::glib::until_nul(row_str);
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
            cells.push(crate::glib::strip(&cur).to_vec());
            cur.clear();
            p += 1;
            continue;
        }
        cur.push(s[p]);
        p += 1;
    }
    if !cur.is_empty() {
        cells.push(crate::glib::strip(&cur).to_vec());
    }
    cells
}

/// Pango markup of a table cell's inline Markdown (code, bold, italic,
/// strikethrough, links, backslash escapes), escaped: the bytes of text
/// from i to len (text goes on after len: the character at the
/// end is read whole)
fn cell_markup_append(out: &mut Vec<u8>, text: &[u8], start: usize, len: usize, links: bool) {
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
                let size = (FONT_SCALE_CODE * 100.0) as i32;
                // As g_markup_printf_escaped() writes it
                out.extend_from_slice(b"<span font_family=\"");
                out.extend_from_slice(&escape(FontRole::Code.family().as_bytes()));
                out.extend_from_slice(format!("\" size=\"{size}%\" foreground=\"").as_bytes());
                out.extend_from_slice(&escape(&color_bytes(PAL_SYN_ESCAPE)));
                out.extend_from_slice(b"\" background=\"");
                out.extend_from_slice(&escape(&color_bytes(PAL_BG_CODE_INLINE)));
                out.extend_from_slice(b"\">");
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
                            // (g_markup_printf_escaped() of the URL up to a NUL)
                            out.extend_from_slice(b"<a href=\"");
                            out.extend_from_slice(&escape(crate::glib::until_nul(&text[close + 2..paren])));
                            out.extend_from_slice(b"\">");
                        }
                        out.extend_from_slice(b"<span foreground=\"");
                        out.extend_from_slice(&color_bytes(PAL_LINK));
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
    cell_markup_append(&mut out, text, 0, text.len(), links);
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

/// The tag that measures the line of a table again
const LINE_TAG: &str = "md_table_line";

/// Have the view measure the line of anchor again: a line measured before its
/// table had a size may keep the height 0, and the page end too early. The
/// text view has no call for it, but a tag with a size makes it measure.
/// Never during a layout: GTK aborts when a line changes under it
fn measure_line_again(view: &gtk4::TextView, anchor: &gtk4::TextChildAnchor) {
    if anchor.is_deleted() || !anchor.widgets().iter().any(|w| w.is_ancestor(view)) {
        return; // the view shows another text since
    }
    let buffer = view.buffer();
    let tag = buffer.tag_table().lookup(LINE_TAG);
    let Some(tag) = tag.or_else(|| buffer.create_tag(Some(LINE_TAG), &[("pixels-above-lines", &0)])) else { return };
    let start = buffer.iter_at_child_anchor(anchor);
    let mut end = start;
    end.forward_char();
    buffer.remove_tag(&tag, &start, &end);
    buffer.apply_tag(&tag, &start, &end);
}

/// The text view sizes an anchored widget at its minimum: the table's frame
/// asks for the table's width, at most the width of the text, and scrolls
/// the rest horizontally (followed on each resize of the view). The view's
/// scrolled window must scroll horizontally too (not GTK_POLICY_NEVER), or
/// the frame's width would hold the view at its old width.
/// true when the size asked for changed: the line is then to measure again
fn fit_table_frame(hadj: &gtk4::Adjustment, frame: &gtk4::ScrolledWindow) -> bool {
    let view = frame.ancestor(gtk4::TextView::static_type()).and_downcast::<gtk4::TextView>();
    let page = hadj.page_size() as i32;
    let Some(view) = view.filter(|_| page > 0) else { return false };
    // - 1: the text layout keeps a pixel for the cursor after the table
    let avail = page - view.left_margin() - view.right_margin() - 1;
    let Some(grid) = frame.child() else { return false };
    let (minimum, natural, _, _) = grid.measure(gtk4::Orientation::Horizontal, -1);
    let width = natural.min(avail).max(1);
    // As tall as the table at the width it is shown at (a frame left to
    // itself would be as tall as the table at its smallest width, its rows
    // wrapped most: space under a table shown wider)
    let (mut height, _, _, _) = grid.measure(gtk4::Orientation::Vertical, width.max(minimum));
    // A fixed (not overlay) scrollbar takes room under the table, which the
    // frame does not count: add it when the table overflows
    let overlay = frame.settings().is_gtk_overlay_scrolling();
    if minimum > width && !(overlay && frame.is_overlay_scrolling()) {
        let (_, bar_h, _, _) = frame.hscrollbar().measure(gtk4::Orientation::Vertical, -1);
        height += bar_h;
    }
    let (old_w, old_h) = frame.size_request();
    let changed = width != old_w || height != old_h;
    if changed {
        frame.set_size_request(width, height);
    }
    changed
}

/// Tables of a view waiting for their first fit (None: no fit planned)
const PENDING_FITS_KEY: &str = "lookin-md-table-fits";

type PendingFits = RefCell<Option<Vec<(gtk4::ScrolledWindow, gtk4::TextChildAnchor)>>>;

fn fit_pending_tables(view: &gtk4::TextView) {
    let frames = crate::gtk_glue::rust_data::<_, PendingFits>(view, PENDING_FITS_KEY).and_then(|f| f.take());
    if let (Some(frames), Some(hadj)) = (frames, view.hadjustment()) {
        for (frame, anchor) in &frames {
            if fit_table_frame(&hadj, frame) {
                measure_line_again(view, anchor);
            }
        }
    }
}

/// Fit the frame before the next frame of the view, with the other tables
/// inserted until then: measuring right after each insertion validates the
/// styles of the view again each time (seconds for a document of hundreds
/// of tables), measuring them together validates them once
fn fit_table_later(view: &gtk4::TextView, frame: &gtk4::ScrolledWindow, anchor: &gtk4::TextChildAnchor) {
    let pending = crate::gtk_glue::rust_data::<_, PendingFits>(view, PENDING_FITS_KEY).unwrap_or_else(|| {
        let p: Rc<PendingFits> = Rc::default();
        crate::gtk_glue::set_rust_data(view, PENDING_FITS_KEY, p.clone());
        p
    });
    let mut frames = pending.borrow_mut();
    if frames.is_none() {
        // Before the layout of the next frame (GDK_PRIORITY_REDRAW)
        let view = view.clone();
        gtk4::glib::idle_add_local_full(gtk4::glib::Priority::HIGH_IDLE, move || {
            fit_pending_tables(&view);
            gtk4::glib::ControlFlow::Break
        });
    }
    frames.get_or_insert_with(Vec::new).push((frame.clone(), anchor.clone()));
}

/// The wheel over a table scrolls the text around it, as over the rest of
/// the text: the frame (vertical policy EXTERNAL) would take it for itself.
/// Shift+wheel stays with the frame (a wide table scrolls sideways).
fn on_frame_scroll(ctrl: &gtk4::EventControllerScroll, _dx: f64, dy: f64) -> gtk4::glib::Propagation {
    let state = ctrl.current_event_state();
    if dy == 0.0 || state.contains(gtk4::gdk::ModifierType::SHIFT_MASK) {
        return gtk4::glib::Propagation::Proceed;
    }
    let mut w = ctrl.widget().and_then(|frame| frame.parent());
    while let Some(cur) = w {
        // The first scrolled window around with something to scroll (the
        // preview's may scroll without a scrollbar: EXTERNAL, its minimap)
        let adj = cur
            .downcast_ref::<gtk4::ScrolledWindow>()
            .filter(|sw| sw.policy().1 != gtk4::PolicyType::Never)
            .map(|sw| sw.vadjustment());
        let Some(adj) = adj.filter(|adj| adj.upper() - adj.lower() > adj.page_size()) else {
            w = cur.parent();
            continue;
        };
        // As GtkScrolledWindow does: a wheel step scrolls page^(2/3)
        let step = if ctrl.unit() == gtk4::gdk::ScrollUnit::Wheel { adj.page_size().powf(2.0 / 3.0) } else { 1.0 };
        adj.set_value(adj.value() + dy * step);
        return gtk4::glib::Propagation::Stop;
    }
    gtk4::glib::Propagation::Proceed
}

/// Table as a grid widget in the text at iter (VS Code: no vertical
/// borders, a line under the header, faint lines between rows; CSS in
/// theme.c); view: the view of buffer
pub fn markdown_table_insert_grid(
    buffer: &gtk4::TextBuffer,
    view: &gtk4::TextView,
    iter: &mut gtk4::TextIter,
    rows: &[Vec<Vec<u8>>],
    aligns: &[Vec<u8>],
    cols: u32,
) {
    if cols == 0 {
        return;
    }
    let grid = gtk4::Grid::new();
    grid.add_css_class("md-table");
    let links = markdown_link_enabled(buffer);
    for (r, cell_list) in rows.iter().enumerate() {
        for c in 0..cols as usize {
            let text: &[u8] = if c < cell_list.len() { crate::glib::until_nul(&cell_list[c]) } else { b"" };
            let markup = cell_markup(text, links);
            let label = gtk4::Label::new(None);
            label.set_markup(&String::from_utf8_lossy(crate::glib::until_nul(&markup)));
            if links {
                markdown_link_connect_label(&label, view);
            }
            let align = if c < aligns.len() { cell_align(crate::glib::until_nul(&aligns[c])) } else { 0.0 };
            label.set_xalign(align);
            label.set_wrap(true);
            label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
            // The text view gives anchored widgets their minimum size: ask for
            // the cell's length (up to 30 chars) so short cells never wrap
            let visible = clean_table_cell_text(text);
            let chars = (crate::glib::utf8_strlen(&visible) as i32 + 1).min(30); // +1: bold header
            label.set_width_chars(chars);
            label.set_max_width_chars(48);
            label.set_selectable(true);
            label.set_focusable(false);
            label.set_valign(gtk4::Align::Fill);
            label.add_css_class(if r == 0 { "md-th" } else { "md-td" });
            if r > 1 {
                label.add_css_class("md-td-sep");
            }
            grid.attach(&label, c as i32, r as i32, 1, 1);
        }
    }
    let frame = gtk4::ScrolledWindow::new();
    frame.add_css_class("md-table-frame");
    // EXTERNAL, not NEVER: the frame's height is the one fit_table_frame()
    // asks for, not the table's tallest
    frame.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::External);
    frame.set_propagate_natural_height(true);
    frame.set_child(Some(&grid));
    let wheel = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
    wheel.set_propagation_phase(gtk4::PropagationPhase::Capture);
    wheel.connect_scroll(on_frame_scroll);
    frame.add_controller(wheel);
    let anchor = buffer.create_child_anchor(iter);
    view.add_child_at_anchor(&frame, &anchor);
    if let Some(hadj) = view.hadjustment() {
        // Disconnected when the frame goes (the text is rendered again)
        let (weak_view, weak_anchor) = (view.downgrade(), anchor.downgrade());
        hadj.connect_closure(
            "changed",
            false,
            gtk4::glib::closure_local!(
                #[watch]
                frame,
                move |hadj: gtk4::Adjustment| {
                    // The width changes during a layout: the line, after it
                    let (view, anchor) = (weak_view.clone(), weak_anchor.clone());
                    if fit_table_frame(&hadj, frame) {
                        gtk4::glib::idle_add_local_full(gtk4::glib::Priority::HIGH_IDLE, move || {
                            if let (Some(view), Some(anchor)) = (view.upgrade(), anchor.upgrade()) {
                                measure_line_again(&view, &anchor);
                            }
                            gtk4::glib::ControlFlow::Break
                        });
                    }
                }
            ),
        );
        fit_table_later(view, &frame, &anchor);
    }
}

impl MdOut {
    /// Without a view (no widgets): a text table with box-drawing borders
    ///
    /// The cells of rows are replaced by their plain text.
    pub fn append_table_text(&mut self, rows: &mut [Vec<Vec<u8>>], cols: u32) {
        if cols == 0 {
            return;
        }
        for rc in rows.iter_mut() {
            for cell in rc.iter_mut() {
                *cell = crate::glib::until_nul(&clean_table_cell_text(crate::glib::until_nul(cell))).to_vec();
            }
        }
        let row_list = &*rows;
        let cols = cols as usize;
        let mut col_widths = vec![3usize; cols];
        for cells in row_list {
            for c in 0..cells.len().min(cols) {
                let clen = crate::glib::utf8_strlen(&cells[c]);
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
        let mut tagged = |text: &[u8], tag: &str| self.append_tagged(text, Some(tag.as_bytes()));

        tagged(border_top.as_bytes(), "md_table_border");

        for (r, cells) in row_list.iter().enumerate() {
            let mut row_str = "│".as_bytes().to_vec();
            for c in 0..cols {
                let cell_text: &[u8] = if c < cells.len() { &cells[c] } else { b"" };
                let clen = crate::glib::utf8_strlen(cell_text);
                let pad = col_widths[c].saturating_sub(clen);
                row_str.push(b' ');
                row_str.extend_from_slice(cell_text);
                row_str.extend(std::iter::repeat_n(b' ', pad));
                row_str.extend_from_slice(" │".as_bytes());
            }
            row_str.push(b'\n');
            tagged(&row_str, if r == 0 { "md_table_header" } else { "md_table" });
            if r == 0 {
                tagged(border_mid.as_bytes(), "md_table_border");
            }
        }

        tagged(border_bot.as_bytes(), "md_table_border");
    }
}
