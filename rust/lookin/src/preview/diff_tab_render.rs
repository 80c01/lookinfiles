//! Rendering helpers of Diff tabs (preview/diff_tab_render.rs): custom
//! source line-number / change-bar gutters and split/unified buffer
//! formatting. Used only by diff_tab.c.
//!
//! Written on the C API of GTK, as the C was.

use crate::formats::side_diff::{SideDiffDoc, SideDiffRow, SideDiffSpan};
use crate::gettext::tr;
use crate::glib::{GArray, GPtrArray, Gboolean};
use crate::markup::html_tags::{tag_make, TagVal};
use gtk4::glib::translate::from_glib_none;
use crate::theme::palette::{palette_rgb, PAL_BG_BLOCK, PAL_BG_VIEW, PAL_DIFF_ADDED_BG, PAL_DIFF_REMOVED_BG,
                            PAL_FG_SUBTLE, PAL_GUTTER_ADDED, PAL_GUTTER_DELETED, PAL_GUTTER_MODIFIED};
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

extern "C" {
    fn pango_cairo_show_layout(cr: *mut c_void, layout: *mut c_void);
    fn g_array_set_size(array: *mut GArray, length: c_uint) -> *mut GArray;
    fn g_array_append_vals(array: *mut GArray, data: *const c_void, len: c_uint) -> *mut GArray;
}

const DIFF_UNIFIED_CTX: c_uint = 3;
const GUTTER_PAD_LEFT: c_int = 8;
const GUTTER_PAD_RIGHT: c_int = 8;
const GUTTER_BAR_WIDTH: c_int = 3;
const GUTTER_MIN_DIGITS: c_int = 2;

use crate::formats::side_diff::{SIDE_DIFF_ADDED, SIDE_DIFF_EQUAL, SIDE_DIFF_MODIFIED, SIDE_DIFF_REMOVED};

/// DiffGutterPane of the header
#[repr(C)]
pub struct DiffGutterPane {
    /// Points to the owner's SideDiffDoc*
    pub doc_ptr: *const *mut SideDiffDoc,
    pub is_right: Gboolean,
    pub area: *mut gtk::GtkWidget,
    pub view: *mut gtk::GtkWidget,
    pub buf: *mut gtk::GtkTextBuffer,
    pub vadj: *mut gtk::GtkAdjustment,
    pub width: c_int,
}

unsafe fn rows<'a>(doc: *mut SideDiffDoc) -> &'a [*mut SideDiffRow] {
    let a = (*doc).rows as *mut GPtrArray;
    if a.is_null() || (*a).len == 0 {
        return &[];
    }
    std::slice::from_raw_parts((*a).pdata as *const *mut SideDiffRow, (*a).len as usize)
}

unsafe fn array<'a, T>(a: *mut GArray) -> &'a [T] {
    if a.is_null() || (*a).len == 0 {
        return &[];
    }
    std::slice::from_raw_parts((*a).data as *const T, (*a).len as usize)
}

unsafe fn append<T>(a: *mut GArray, v: T) {
    g_array_append_vals(a, (&v as *const T).cast(), 1);
}

// ---------------------------------------------------------------------------
// Custom source line-number + diff bar gutter
// ---------------------------------------------------------------------------

unsafe fn gutter_wanted_width(gp: *mut DiffGutterPane) -> c_int {
    let mut max_line = 1;
    let doc = if (*gp).doc_ptr.is_null() { null_mut() } else { *(*gp).doc_ptr };
    if !doc.is_null() {
        for &r in rows(doc).iter().rev() {
            let n = if (*gp).is_right != 0 { (*r).right_line } else { (*r).left_line };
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
    let layout = gtk::gtk_widget_create_pango_layout((*gp).view, c"0".as_ptr());
    let mut digit_w = 0;
    pango::pango_layout_get_pixel_size(layout, &mut digit_w, null_mut());
    gobject::g_object_unref(layout.cast());
    GUTTER_PAD_LEFT + digits * digit_w.max(6) + GUTTER_PAD_RIGHT + GUTTER_BAR_WIDTH
}

/// # Safety
/// `gp` NULL or a pane of diff_gutter_pane_init().
pub unsafe extern "C" fn diff_gutter_pane_refresh(gp: *mut DiffGutterPane) {
    if gp.is_null() || (*gp).area.is_null() || (*gp).view.is_null() {
        return;
    }
    let w = gutter_wanted_width(gp);
    if w != (*gp).width {
        (*gp).width = w;
        gtk::gtk_drawing_area_set_content_width((*gp).area.cast(), w);
        gtk::gtk_widget_set_size_request((*gp).area, w, -1);
    }
    gtk::gtk_widget_queue_draw((*gp).area);
}

unsafe fn source_role(cr: *mut cairo::cairo_t, role: usize) {
    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
    palette_rgb(role as c_int, &mut r, &mut g, &mut b);
    cairo::cairo_set_source_rgb(cr, r, g, b);
}

unsafe fn fill_row(cr: *mut cairo::cairo_t, role: usize, x: f64, y: c_int, w: f64, h: c_int) {
    source_role(cr, role);
    cairo::cairo_rectangle(cr, x, y as f64, w, h as f64);
    cairo::cairo_fill(cr);
}

unsafe extern "C" fn gutter_draw(_area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, width: c_int, height: c_int,
                                 data: *mut c_void) {
    let gp = data as *mut DiffGutterPane;
    if gp.is_null() || (*gp).view.is_null() {
        return;
    }
    source_role(cr, PAL_BG_VIEW);
    cairo::cairo_paint(cr);

    let doc = if (*gp).doc_ptr.is_null() { null_mut() } else { *(*gp).doc_ptr };
    if doc.is_null() || rows(doc).is_empty() {
        return;
    }
    let all = rows(doc);
    let view = (*gp).view as *mut gtk::GtkTextView;

    let mut vis: gtk4::gdk::ffi::GdkRectangle = std::mem::zeroed();
    gtk::gtk_text_view_get_visible_rect(view, &mut vis);
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_view_get_line_at_y(view, &mut it, vis.y, null_mut());
    let first = gtk::gtk_text_iter_get_line(&it);
    let bottom = vis.y + vis.height;

    let layout = gtk::gtk_widget_create_pango_layout((*gp).view, c"".as_ptr());
    let (mut fg_r, mut fg_g, mut fg_b) = (0.0, 0.0, 0.0);
    palette_rgb(PAL_FG_SUBTLE as c_int, &mut fg_r, &mut fg_g, &mut fg_b);

    let is_right = (*gp).is_right != 0;
    let mut line = first;
    while line < all.len() as c_int {
        gtk::gtk_text_buffer_get_iter_at_line((*gp).buf, &mut it, line);
        let (mut y, mut lh) = (0, 0);
        gtk::gtk_text_view_get_line_yrange(view, &it, &mut y, &mut lh);
        if y > bottom {
            break;
        }
        let mut wy = 0;
        gtk::gtk_text_view_buffer_to_window_coords(view, gtk::GTK_TEXT_WINDOW_LEFT, 0, y, null_mut(), &mut wy);
        if wy + lh < 0 || wy > height {
            line += 1;
            continue;
        }

        let row = &*all[line as usize];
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
            let num = crate::glib::cstring(src_line.to_string().as_bytes());
            pango::pango_layout_set_text(layout, num.as_ptr(), -1);
            let (mut tw, mut th) = (0, 0);
            pango::pango_layout_get_pixel_size(layout, &mut tw, &mut th);
            cairo::cairo_set_source_rgb(cr, fg_r, fg_g, fg_b);
            cairo::cairo_move_to(cr, (width - GUTTER_BAR_WIDTH - GUTTER_PAD_RIGHT - tw) as f64,
                                 wy as f64 + (lh - th) as f64 / 2.0);
            pango_cairo_show_layout(cr.cast(), layout.cast());
        }
        line += 1;
    }
    gobject::g_object_unref(layout.cast());
}

unsafe extern "C" fn on_gutter_vadj_changed(_adj: *mut gtk::GtkAdjustment, data: *mut c_void) {
    let gp = data as *mut DiffGutterPane;
    if !gp.is_null() && !(*gp).area.is_null() {
        gtk::gtk_widget_queue_draw((*gp).area);
    }
}

unsafe fn connect(object: *mut c_void, signal: &CStr, data: *mut c_void) {
    let handler = std::mem::transmute::<unsafe extern "C" fn(*mut gtk::GtkAdjustment, *mut c_void), unsafe extern "C" fn()>(
        on_gutter_vadj_changed,
    );
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

/// # Safety
/// `gp` a pane to fill; view a GtkTextView, buf its buffer, scroll its
/// GtkScrolledWindow; doc_ptr outlives the pane.
pub unsafe extern "C" fn diff_gutter_pane_init(gp: *mut DiffGutterPane, doc_ptr: *const *mut SideDiffDoc,
                                               view: *mut gtk::GtkWidget, buf: *mut gtk::GtkTextBuffer,
                                               scroll: *mut gtk::GtkWidget, is_right: Gboolean) {
    (*gp).doc_ptr = doc_ptr;
    (*gp).is_right = is_right;
    (*gp).view = view;
    (*gp).buf = buf;
    (*gp).area = gtk::gtk_drawing_area_new();
    gtk::gtk_drawing_area_set_draw_func((*gp).area.cast(), Some(gutter_draw), gp.cast(), None);
    gtk::gtk_text_view_set_gutter(view.cast(), gtk::GTK_TEXT_WINDOW_LEFT, (*gp).area);
    (*gp).vadj = gtk::gtk_scrolled_window_get_vadjustment(scroll.cast());
    connect((*gp).vadj.cast(), c"value-changed", gp.cast());
    connect((*gp).vadj.cast(), c"changed", gp.cast());
    diff_gutter_pane_refresh(gp);
}

// ---------------------------------------------------------------------------
// Split & Unified buffer rendering
// ---------------------------------------------------------------------------

unsafe fn ensure_diff_tags(buf: *mut gtk::GtkTextBuffer) {
    use TagVal::{I, S};
    const BOLD: i32 = 700; // PANGO_WEIGHT_BOLD
    use gtk4::pango::ffi::PANGO_UNDERLINE_SINGLE as UNDERLINE_SINGLE;
    tag_make(&from_glib_none(buf), c"diff-added", true, &[(c"paragraph-background", S(c"@diff_added_bg"))]);
    tag_make(&from_glib_none(buf), c"diff-removed", true, &[(c"paragraph-background", S(c"@diff_removed_bg"))]);
    tag_make(&from_glib_none(buf), c"diff-filler", true, &[(c"paragraph-background", S(c"@bg_block"))]);
    tag_make(&from_glib_none(buf), c"diff-added-word", true,
             &[(c"foreground", S(c"@diff_added_fg")), (c"weight", I(BOLD)), (c"underline", I(UNDERLINE_SINGLE))]);
    tag_make(&from_glib_none(buf), c"diff-removed-word", true,
             &[(c"foreground", S(c"@diff_removed_fg")), (c"weight", I(BOLD)), (c"underline", I(UNDERLINE_SINGLE))]);
    tag_make(&from_glib_none(buf), c"diff-hunk", true,
             &[(c"foreground", S(c"@diff_hunk_fg")), (c"paragraph-background", S(c"@diff_hunk_bg")),
               (c"weight", I(BOLD))]);
    tag_make(&from_glib_none(buf), c"diff-subtle", true, &[(c"foreground", S(c"@fg_subtle"))]);
}

unsafe fn apply_line_tag(buf: *mut gtk::GtkTextBuffer, tag: &CStr, line: c_int) {
    let mut s: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_line(buf, &mut s, line);
    let mut e = s;
    if gtk::gtk_text_iter_ends_line(&e) == 0 {
        gtk::gtk_text_iter_forward_to_line_end(&mut e);
    }
    if gtk::gtk_text_iter_is_end(&e) == 0 {
        gtk::gtk_text_iter_forward_char(&mut e);
    }
    gtk::gtk_text_buffer_apply_tag_by_name(buf, tag.as_ptr(), &s, &e);
}

unsafe fn apply_byte_spans(buf: *mut gtk::GtkTextBuffer, tag: &CStr, line: c_int, line_text: *const c_char,
                           spans: *mut GArray) {
    if spans.is_null() || (*spans).len == 0 {
        return;
    }
    let line_len = libc::strlen(line_text);
    for sp in array::<SideDiffSpan>(spans) {
        if sp.start >= sp.end || sp.end as usize > line_len {
            continue;
        }
        let cstart = glib::g_utf8_pointer_to_offset(line_text, line_text.add(sp.start as usize));
        let cend = glib::g_utf8_pointer_to_offset(line_text, line_text.add(sp.end as usize));
        let mut s: gtk::GtkTextIter = std::mem::zeroed();
        let mut e: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_iter_at_line_offset(buf, &mut s, line, cstart as c_int);
        gtk::gtk_text_buffer_get_iter_at_line_offset(buf, &mut e, line, cend as c_int);
        gtk::gtk_text_buffer_apply_tag_by_name(buf, tag.as_ptr(), &s, &e);
    }
}

unsafe fn set_text(buf: *mut gtk::GtkTextBuffer, text: &[u8]) {
    gtk::gtk_text_buffer_set_text(buf, text.as_ptr().cast(), text.len() as c_int);
}

/// # Safety
/// `doc` a SideDiffDoc; buffers of GTK; gutters NULL or initialized panes.
pub unsafe extern "C" fn diff_render_split(doc: *mut SideDiffDoc, left_buf: *mut gtk::GtkTextBuffer,
                                           right_buf: *mut gtk::GtkTextBuffer, left_gutter: *mut DiffGutterPane,
                                           right_gutter: *mut DiffGutterPane) {
    let mut ls: Vec<u8> = Vec::with_capacity(4096);
    let mut rs: Vec<u8> = Vec::with_capacity(4096);
    for (i, &r) in rows(doc).iter().enumerate() {
        if i > 0 {
            ls.push(b'\n');
            rs.push(b'\n');
        }
        ls.extend_from_slice(CStr::from_ptr((*r).left_text).to_bytes());
        rs.extend_from_slice(CStr::from_ptr((*r).right_text).to_bytes());
    }
    set_text(left_buf, &ls);
    set_text(right_buf, &rs);

    ensure_diff_tags(left_buf);
    ensure_diff_tags(right_buf);
    for (i, &r) in rows(doc).iter().enumerate() {
        let r = &*r;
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
            apply_byte_spans(left_buf, c"diff-removed-word", i, r.left_text, r.left_spans);
            apply_byte_spans(right_buf, c"diff-added-word", i, r.right_text, r.right_spans);
        }
    }
    diff_gutter_pane_refresh(left_gutter);
    diff_gutter_pane_refresh(right_gutter);
}

/// "%5d" of printf
fn pad5(n: c_int) -> String {
    format!("{n:5}")
}

/// # Safety
/// `doc` a SideDiffDoc; a buffer of GTK; three GArrays of guint, gint and
/// gboolean.
pub unsafe extern "C" fn diff_render_unified(doc: *mut SideDiffDoc, unified_buf: *mut gtk::GtkTextBuffer,
                                             unified_hunks: *mut GArray, unified_src_lines: *mut GArray,
                                             unified_src_right: *mut GArray) {
    g_array_set_size(unified_hunks, 0);
    g_array_set_size(unified_src_lines, 0);
    g_array_set_size(unified_src_right, 0);

    ensure_diff_tags(unified_buf);
    let hunks = array::<c_uint>((*doc).hunks);
    if hunks.is_empty() {
        let text = tr("Files are identical.");
        gtk::gtk_text_buffer_set_text(unified_buf, text.as_ptr(), -1);
        apply_line_tag(unified_buf, c"diff-subtle", 0);
        return;
    }

    let all = rows(doc);
    let mut out: Vec<u8> = Vec::with_capacity(4096);
    let mut line_tags: Vec<c_int> = Vec::new();
    let n = all.len() as c_uint;
    let kind = |i: c_uint| (*all[i as usize]).kind;
    let text = |p: *mut c_char| CStr::from_ptr(p).to_bytes();
    // One unified line: its tag and its source line
    let push = |line_tags: &mut Vec<c_int>, k: c_int, sl: c_int, sr: Gboolean| {
        line_tags.push(k);
        append(unified_src_lines, sl);
        append(unified_src_right, sr);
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
        let win_start = if start > DIFF_UNIFIED_CTX { start - DIFF_UNIFIED_CTX } else { 0 };
        let win_end = n.min(end.wrapping_add(DIFF_UNIFIED_CTX));

        let (mut l_first, mut r_first) = (0, 0);
        let (mut l_cnt, mut r_cnt) = (0u32, 0u32);
        for i in win_start..win_end {
            let r = &*all[i as usize];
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

        append(unified_hunks, line_tags.len() as c_uint);

        if !out.is_empty() {
            out.push(b'\n');
        }
        out.extend_from_slice(format!("@@ -{l_first},{l_cnt} +{r_first},{r_cnt} @@").as_bytes());
        let zero_line = if r_first > 0 { r_first } else { l_first };
        push(&mut line_tags, 1, zero_line, (r_first > 0) as Gboolean);

        let mut i = win_start;
        while i < win_end {
            let r = &*all[i as usize];
            if r.kind == SIDE_DIFF_EQUAL {
                out.extend_from_slice(format!("\n{} {}   ", pad5(r.left_line), pad5(r.right_line)).as_bytes());
                out.extend_from_slice(text(r.right_text));
                push(&mut line_tags, 0, r.right_line, 1);
                i += 1;
            } else {
                let b_start = i;
                while i < win_end && kind(i) != SIDE_DIFF_EQUAL {
                    i += 1;
                }
                for j in b_start..i {
                    let cr = &*all[j as usize];
                    if cr.left_line > 0 {
                        out.extend_from_slice(format!("\n{}       - ", pad5(cr.left_line)).as_bytes());
                        out.extend_from_slice(text(cr.left_text));
                        push(&mut line_tags, 2, cr.left_line, 0);
                    }
                }
                for j in b_start..i {
                    let cr = &*all[j as usize];
                    if cr.right_line > 0 {
                        out.extend_from_slice(format!("\n      {} + ", pad5(cr.right_line)).as_bytes());
                        out.extend_from_slice(text(cr.right_text));
                        push(&mut line_tags, 3, cr.right_line, 1);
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
}
