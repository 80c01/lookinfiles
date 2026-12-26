//! Rendering helpers of Diff tabs (preview/diff_tab_render.rs): custom
//! source line-number / change-bar gutters and split/unified buffer
//! formatting. Used only by diff_tab.rs.

#![forbid(unsafe_code)]

use crate::formats::side_diff::{SideDiffDoc, SideDiffSpan};
use crate::gettext::tr;
use crate::markup::html_tags::{tag_make, TagVal};
use crate::theme::palette::{
    palette_rgb, PAL_BG_BLOCK, PAL_BG_VIEW, PAL_DIFF_ADDED_BG, PAL_DIFF_REMOVED_BG, PAL_FG_SUBTLE, PAL_GUTTER_ADDED,
    PAL_GUTTER_DELETED, PAL_GUTTER_MODIFIED,
};
use gtk4 as gtk;
use gtk4::cairo;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint, CStr};
use std::rc::{Rc, Weak};

const DIFF_UNIFIED_CTX: c_uint = 3;
const GUTTER_PAD_LEFT: c_int = 8;
const GUTTER_PAD_RIGHT: c_int = 8;
const GUTTER_BAR_WIDTH: c_int = 3;
const GUTTER_MIN_DIGITS: c_int = 2;

use crate::formats::side_diff::{SIDE_DIFF_ADDED, SIDE_DIFF_EQUAL, SIDE_DIFF_MODIFIED, SIDE_DIFF_REMOVED};

/// The diff of a tab, shared by the tab and its gutters (None: no diff)
pub type DiffDocRef = Rc<RefCell<Option<SideDiffDoc>>>;

struct Gutter {
    doc: DiffDocRef,
    is_right: bool,
    area: gtk::DrawingArea,
    view: gtk::TextView,
    width: Cell<c_int>,
}

/// The line-number and change-bar gutter of one side of a split diff
pub struct DiffGutterPane(Rc<Gutter>);

// ---------------------------------------------------------------------------
// Custom source line-number + diff bar gutter
// ---------------------------------------------------------------------------

fn gutter_wanted_width(gp: &Gutter) -> c_int {
    let mut max_line = 1;
    if let Some(doc) = gp.doc.borrow().as_ref() {
        for r in doc.rows.iter().rev() {
            let n = if gp.is_right { r.right_line } else { r.left_line };
            if n > 0 {
                max_line = n;
                break;
            }
        }
    }
    let mut digits = 1;
    let mut n = max_line;
    while n >= 10 {
        digits += 1;
        n /= 10;
    }
    digits = digits.max(GUTTER_MIN_DIGITS);
    let (digit_w, _) = gp.view.create_pango_layout(Some("0")).pixel_size();
    GUTTER_PAD_LEFT + digits * digit_w.max(6) + GUTTER_PAD_RIGHT + GUTTER_BAR_WIDTH
}

fn refresh(gp: &Gutter) {
    let w = gutter_wanted_width(gp);
    if w != gp.width.get() {
        gp.width.set(w);
        gp.area.set_content_width(w);
        gp.area.set_size_request(w, -1);
    }
    gp.area.queue_draw();
}

fn source_role(cr: &cairo::Context, role: usize) {
    let (r, g, b) = palette_rgb(role as c_int);
    cr.set_source_rgb(r, g, b);
}

fn fill_row(cr: &cairo::Context, role: usize, x: f64, y: c_int, w: f64, h: c_int) {
    source_role(cr, role);
    cr.rectangle(x, y as f64, w, h as f64);
    let _ = cr.fill();
}

fn gutter_draw(gp: &Gutter, cr: &cairo::Context, width: c_int, height: c_int) {
    source_role(cr, PAL_BG_VIEW);
    let _ = cr.paint();

    let doc = gp.doc.borrow();
    let Some(all) = doc.as_ref().map(|d| &d.rows).filter(|r| !r.is_empty()) else {
        return;
    };
    let view = &gp.view;
    let buf = view.buffer();

    let vis = view.visible_rect();
    let (first_it, _) = view.line_at_y(vis.y());
    let first = first_it.line();
    let bottom = vis.y() + vis.height();

    let layout = view.create_pango_layout(Some(""));
    let (fg_r, fg_g, fg_b) = palette_rgb(PAL_FG_SUBTLE as c_int);

    let is_right = gp.is_right;
    let mut line = first;
    while line < all.len() as c_int {
        // (past the last line: the end, as gtk_text_buffer_get_iter_at_line())
        let it = buf.iter_at_line(line).unwrap_or_else(|| buf.end_iter());
        let (y, lh) = view.line_yrange(&it);
        if y > bottom {
            break;
        }
        let (_, wy) = view.buffer_to_window_coords(gtk::TextWindowType::Left, 0, y);
        if wy + lh < 0 || wy > height {
            line += 1;
            continue;
        }

        let row = &all[line as usize];
        let src_line = if is_right { row.right_line } else { row.left_line };

        if src_line == 0 {
            fill_row(cr, PAL_BG_BLOCK, 0.0, wy, width as f64, lh);
        } else if row.kind == SIDE_DIFF_ADDED || (row.kind == SIDE_DIFF_MODIFIED && is_right) {
            fill_row(cr, PAL_DIFF_ADDED_BG, 0.0, wy, width as f64, lh);
        } else if row.kind == SIDE_DIFF_REMOVED || (row.kind == SIDE_DIFF_MODIFIED && !is_right) {
            fill_row(cr, PAL_DIFF_REMOVED_BG, 0.0, wy, width as f64, lh);
        }

        if row.kind != SIDE_DIFF_EQUAL && src_line > 0 {
            let bar_role = if row.kind == SIDE_DIFF_MODIFIED {
                PAL_GUTTER_MODIFIED
            } else if row.kind == SIDE_DIFF_ADDED {
                PAL_GUTTER_ADDED
            } else {
                PAL_GUTTER_DELETED
            };
            fill_row(cr, bar_role, (width - GUTTER_BAR_WIDTH) as f64, wy, GUTTER_BAR_WIDTH as f64, lh);
        }

        if src_line > 0 {
            layout.set_text(&src_line.to_string());
            let (tw, th) = layout.pixel_size();
            cr.set_source_rgb(fg_r, fg_g, fg_b);
            cr.move_to((width - GUTTER_BAR_WIDTH - GUTTER_PAD_RIGHT - tw) as f64, wy as f64 + (lh - th) as f64 / 2.0);
            pangocairo::functions::show_layout(cr, &layout);
        }
        line += 1;
    }
}

impl DiffGutterPane {
    /// The gutter of view (in scroll) drawing the lines of doc
    pub fn new(doc: &DiffDocRef, view: &gtk::TextView, scroll: &gtk::ScrolledWindow, is_right: bool) -> Self {
        let gp = Rc::new(Gutter {
            doc: doc.clone(),
            is_right,
            area: gtk::DrawingArea::new(),
            view: view.clone(),
            width: Cell::new(0),
        });
        let weak: Weak<Gutter> = Rc::downgrade(&gp);
        gp.area.set_draw_func(move |_, cr, w, h| {
            if let Some(gp) = weak.upgrade() {
                gutter_draw(&gp, cr, w, h);
            }
        });
        view.set_gutter(gtk::TextWindowType::Left, Some(&gp.area));
        let vadj = scroll.vadjustment();
        let weak = Rc::downgrade(&gp);
        vadj.connect_value_changed(move |_| {
            if let Some(gp) = weak.upgrade() {
                gp.area.queue_draw();
            }
        });
        let weak = Rc::downgrade(&gp);
        vadj.connect_changed(move |_| {
            if let Some(gp) = weak.upgrade() {
                gp.area.queue_draw();
            }
        });
        refresh(&gp);
        DiffGutterPane(gp)
    }

    /// Fit the width to the line numbers and draw again
    pub fn refresh(&self) {
        refresh(&self.0);
    }

    /// The drawing area
    pub fn area(&self) -> gtk::DrawingArea {
        self.0.area.clone()
    }

    /// Its width
    pub fn width(&self) -> c_int {
        self.0.width.get()
    }
}

// ---------------------------------------------------------------------------
// Split & Unified buffer rendering
// ---------------------------------------------------------------------------

fn ensure_diff_tags(buf: &gtk::TextBuffer) {
    use TagVal::{I, S};
    const BOLD: i32 = 700; // PANGO_WEIGHT_BOLD
    const UNDERLINE_SINGLE: i32 = 1; // PANGO_UNDERLINE_SINGLE
    tag_make(buf, c"diff-added", true, &[(c"paragraph-background", S(c"@diff_added_bg"))]);
    tag_make(buf, c"diff-removed", true, &[(c"paragraph-background", S(c"@diff_removed_bg"))]);
    tag_make(buf, c"diff-filler", true, &[(c"paragraph-background", S(c"@bg_block"))]);
    tag_make(
        buf,
        c"diff-added-word",
        true,
        &[(c"foreground", S(c"@diff_added_fg")), (c"weight", I(BOLD)), (c"underline", I(UNDERLINE_SINGLE))],
    );
    tag_make(
        buf,
        c"diff-removed-word",
        true,
        &[(c"foreground", S(c"@diff_removed_fg")), (c"weight", I(BOLD)), (c"underline", I(UNDERLINE_SINGLE))],
    );
    tag_make(
        buf,
        c"diff-hunk",
        true,
        &[(c"foreground", S(c"@diff_hunk_fg")), (c"paragraph-background", S(c"@diff_hunk_bg")), (c"weight", I(BOLD))],
    );
    tag_make(buf, c"diff-subtle", true, &[(c"foreground", S(c"@fg_subtle"))]);
}

fn apply_line_tag(buf: &gtk::TextBuffer, tag: &CStr, line: c_int) {
    let s = buf.iter_at_line(line).unwrap_or_else(|| buf.end_iter());
    let mut e = s;
    if !e.ends_line() {
        e.forward_to_line_end();
    }
    if !e.is_end() {
        e.forward_char();
    }
    buf.apply_tag_by_name(&tag.to_string_lossy(), &s, &e);
}

fn apply_byte_spans(buf: &gtk::TextBuffer, tag: &CStr, line: c_int, line_text: &[u8], spans: &[SideDiffSpan]) {
    let tag = tag.to_string_lossy();
    for sp in spans {
        if sp.start >= sp.end || sp.end as usize > line_text.len() {
            continue;
        }
        let cstart = crate::glib::utf8_strlen(&line_text[..sp.start as usize]);
        let cend = crate::glib::utf8_strlen(&line_text[..sp.end as usize]);
        let s = buf.iter_at_line_offset(line, cstart as c_int).unwrap_or_else(|| buf.end_iter());
        let e = buf.iter_at_line_offset(line, cend as c_int).unwrap_or_else(|| buf.end_iter());
        buf.apply_tag_by_name(&tag, &s, &e);
    }
}

/// The text of bytes put in a buffer (valid UTF-8 only)
fn set_text(buf: &gtk::TextBuffer, text: &[u8]) {
    buf.set_text(&String::from_utf8_lossy(text));
}

/// The two sides of doc in their buffers, with their tags; the gutters
/// refreshed
pub fn diff_render_split(
    doc: &SideDiffDoc,
    left_buf: &gtk::TextBuffer,
    right_buf: &gtk::TextBuffer,
    left_gutter: Option<&DiffGutterPane>,
    right_gutter: Option<&DiffGutterPane>,
) {
    let mut ls: Vec<u8> = Vec::with_capacity(4096);
    let mut rs: Vec<u8> = Vec::with_capacity(4096);
    for (i, r) in doc.rows.iter().enumerate() {
        if i > 0 {
            ls.push(b'\n');
            rs.push(b'\n');
        }
        ls.extend_from_slice(&r.left_text);
        rs.extend_from_slice(&r.right_text);
    }
    set_text(left_buf, &ls);
    set_text(right_buf, &rs);

    ensure_diff_tags(left_buf);
    ensure_diff_tags(right_buf);
    for (i, r) in doc.rows.iter().enumerate() {
        let i = i as c_int;
        if r.kind == SIDE_DIFF_ADDED {
            apply_line_tag(left_buf, c"diff-filler", i);
            apply_line_tag(right_buf, c"diff-added", i);
        } else if r.kind == SIDE_DIFF_REMOVED {
            apply_line_tag(left_buf, c"diff-removed", i);
            apply_line_tag(right_buf, c"diff-filler", i);
        } else if r.kind == SIDE_DIFF_MODIFIED {
            apply_line_tag(left_buf, c"diff-removed", i);
            apply_line_tag(right_buf, c"diff-added", i);
            apply_byte_spans(left_buf, c"diff-removed-word", i, &r.left_text, &r.left_spans);
            apply_byte_spans(right_buf, c"diff-added-word", i, &r.right_text, &r.right_spans);
        }
    }
    for g in [left_gutter, right_gutter].into_iter().flatten() {
        g.refresh();
    }
}

/// "%5d" of printf
fn pad5(n: c_int) -> String {
    format!("{n:5}")
}

/// The lines of a unified diff: where its hunks start, and the source
/// line of each line, on the right side or the left
#[derive(Default, Clone, Debug, PartialEq)]
pub struct DiffUnified {
    /// The line of each hunk header
    pub hunks: Vec<c_uint>,
    /// 1-based right (else left) source lines
    pub src_lines: Vec<c_int>,
    /// True: the right side; false: the left one
    pub src_right: Vec<bool>,
}

/// The unified diff of doc in its buffer, with its tags; its lines
pub fn diff_render_unified(doc: &SideDiffDoc, unified_buf: &gtk::TextBuffer) -> DiffUnified {
    let mut u = DiffUnified::default();
    ensure_diff_tags(unified_buf);
    let hunks = &doc.hunks;
    if hunks.is_empty() {
        unified_buf.set_text(&tr("Files are identical.").to_string_lossy());
        apply_line_tag(unified_buf, c"diff-subtle", 0);
        return u;
    }

    let all = &doc.rows;
    let mut out: Vec<u8> = Vec::with_capacity(4096);
    let mut line_tags: Vec<c_int> = Vec::new();
    let n = all.len() as c_uint;
    let kind = |i: c_uint| all[i as usize].kind;
    // One unified line: its tag and its source line
    let push = |line_tags: &mut Vec<c_int>, u: &mut DiffUnified, k: c_int, sl: c_int, sr: bool| {
        line_tags.push(k);
        u.src_lines.push(sl);
        u.src_right.push(sr);
    };

    let mut h = 0usize;
    while h < hunks.len() {
        let start = hunks[h];
        let mut end = start;
        while end < n && kind(end) != SIDE_DIFF_EQUAL {
            end += 1;
        }
        let mut next_h = h + 1;
        while next_h < hunks.len() {
            let ns = hunks[next_h];
            if ns > end.wrapping_add(2 * DIFF_UNIFIED_CTX) {
                break;
            }
            end = ns;
            while end < n && kind(end) != SIDE_DIFF_EQUAL {
                end += 1;
            }
            next_h += 1;
        }
        let win_start = start.saturating_sub(DIFF_UNIFIED_CTX);
        let win_end = n.min(end.wrapping_add(DIFF_UNIFIED_CTX));

        let (mut l_first, mut r_first) = (0, 0);
        let (mut l_cnt, mut r_cnt) = (0u32, 0u32);
        for i in win_start..win_end {
            let r = &all[i as usize];
            if r.left_line > 0 {
                if l_first == 0 {
                    l_first = r.left_line;
                }
                l_cnt += 1;
            }
            if r.right_line > 0 {
                if r_first == 0 {
                    r_first = r.right_line;
                }
                r_cnt += 1;
            }
        }

        u.hunks.push(line_tags.len() as c_uint);

        if !out.is_empty() {
            out.push(b'\n');
        }
        out.extend_from_slice(format!("@@ -{l_first},{l_cnt} +{r_first},{r_cnt} @@").as_bytes());
        let zero_line = if r_first > 0 { r_first } else { l_first };
        push(&mut line_tags, &mut u, 1, zero_line, r_first > 0);

        let mut i = win_start;
        while i < win_end {
            let r = &all[i as usize];
            if r.kind == SIDE_DIFF_EQUAL {
                out.extend_from_slice(format!("\n{} {}   ", pad5(r.left_line), pad5(r.right_line)).as_bytes());
                out.extend_from_slice(&r.right_text);
                push(&mut line_tags, &mut u, 0, r.right_line, true);
                i += 1;
            } else {
                let b_start = i;
                while i < win_end && kind(i) != SIDE_DIFF_EQUAL {
                    i += 1;
                }
                for j in b_start..i {
                    let cr = &all[j as usize];
                    if cr.left_line > 0 {
                        out.extend_from_slice(format!("\n{}       - ", pad5(cr.left_line)).as_bytes());
                        out.extend_from_slice(&cr.left_text);
                        push(&mut line_tags, &mut u, 2, cr.left_line, false);
                    }
                }
                for j in b_start..i {
                    let cr = &all[j as usize];
                    if cr.right_line > 0 {
                        out.extend_from_slice(format!("\n      {} + ", pad5(cr.right_line)).as_bytes());
                        out.extend_from_slice(&cr.right_text);
                        push(&mut line_tags, &mut u, 3, cr.right_line, true);
                    }
                }
            }
        }
        h = next_h;
    }

    set_text(unified_buf, &out);
    for (i, &k) in line_tags.iter().enumerate() {
        let i = i as c_int;
        match k {
            1 => apply_line_tag(unified_buf, c"diff-hunk", i),
            2 => apply_line_tag(unified_buf, c"diff-removed", i),
            3 => apply_line_tag(unified_buf, c"diff-added", i),
            _ => {}
        }
    }
    u
}
