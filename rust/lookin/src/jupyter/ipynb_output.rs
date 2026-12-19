//! The outputs of a notebook's code cells (jupyter/ipynb_output.rs): the
//! widget showing an output (ipynb_doc_cell_outputs()): text or an error,
//! an image, a formula, HTML (its tables as grids of cells, as JupyterLab
//! shows a DataFrame, the rest rendered as rich text) or Markdown. Wide
//! tables scroll sideways; the vertical wheel goes on to the cells'
//! scrolled window.
//!
//! Written on the C API of GTK, as the C was.

use crate::gettext::{ntr, tr};
use crate::glib::Gboolean;
use crate::markup::html::render_html_to_buffer;
use crate::markup::html_grid::{html_grid_split, HtmlGrid, HtmlGridPart};
use crate::markup::html_tags::ensure_html_tags;
use crate::markup::markdown::{ensure_markdown_tags, render_markdown_to_buffer};
use crate::markup::math_paintable::math_paintable_new;
use crate::theme::fonts::{fonts_size, FONT_UI};
use crate::theme::text_style::set_view_monospace;
use crate::theme::theme::theme_add_css_str;
use gtk4::gdk;
use gtk4::glib::ffi as gl;
use gtk4::glib::translate::{from_glib_borrow, from_glib_none, Borrowed};
use gtk4::glib::{self, Propagation};
use gtk4::prelude::*;
use std::ffi::{c_char, c_int, c_uint};

type Widget = gtk4::ffi::GtkWidget;

const IMAGE_MAX_HEIGHT: c_int = 480;
const TABLE_MAX_ROWS: c_uint = 200; // of a table's body; pandas shows 60 at most by default
const CELL_MAX_CHARS: usize = 60; // a longer cell is cut (whole in its tooltip)

// IpynbOutputKind (ipynb_doc.rs)
use crate::jupyter::ipynb_doc::{IPYNB_OUTPUT_ERROR, IPYNB_OUTPUT_HTML, IPYNB_OUTPUT_IMAGE,
                                IPYNB_OUTPUT_MARKDOWN, IPYNB_OUTPUT_MATH, IPYNB_OUTPUT_TEXT};

/// IpynbOutput (ipynb_doc.rs): field for field
#[repr(C)]
pub struct IpynbOutput {
    pub kind: c_int,
    pub result: Gboolean,
    pub text: *mut c_char,
    pub image: *mut gl::GBytes,
    pub mime: *mut c_char,
}

static CSS_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn ensure_css() {
    if CSS_DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    theme_add_css_str(c".ipynb-tab .ipynb-table label { padding: 3px 10px; color: @fg_text; font-family: @font_ui; \
font-size: @size_bar; }\
.ipynb-tab .ipynb-table label.ipynb-th { font-weight: bold; }\
.ipynb-tab .ipynb-table label.ipynb-thead-end { border-bottom: 1px solid @border_strong; }\
.ipynb-tab .ipynb-table label.ipynb-row-alt { background-color: @bg_block; }\
.ipynb-tab .ipynb-table-note { color: @fg_muted; font-size: @size_bar; }\
.ipynb-tab .ipynb-rich-output, .ipynb-tab .ipynb-rich-output text { background-color: @bg_view; \
color: @fg_text; }");
}

/// Text as valid UTF-8 (g_utf8_make_valid())
fn valid(text: &[u8]) -> String {
    String::from_utf8_lossy(crate::glib::until_nul(text)).into_owned()
}

fn output_label(text: &[u8], error: bool) -> gtk4::Widget {
    let label = gtk4::Label::new(Some(&valid(text)));
    label.set_xalign(0.0);
    label.set_selectable(true);
    label.set_wrap(true);
    label.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
    label.set_focusable(false);
    label.add_css_class("ipynb-output");
    if error {
        label.add_css_class("ipynb-error");
    }
    label.upcast()
}

fn output_image(image: Option<&glib::Bytes>) -> gtk4::Widget {
    let Some(texture) = image.and_then(|b| gdk::Texture::from_bytes(b).ok()) else {
        return output_label(tr("(image not shown)").to_bytes(), false);
    };
    let picture = gtk4::Picture::for_paintable(&texture);
    picture.set_can_shrink(true);
    picture.set_content_fit(gtk4::ContentFit::ScaleDown);
    picture.set_halign(gtk4::Align::Start);
    picture.set_size_request(-1, texture.height().min(IMAGE_MAX_HEIGHT));
    picture.upcast()
}

/// A formula output, scaled down to the cell's width
fn output_math(tex: &[u8], context: &gtk4::Widget) -> gtk4::Widget {
    let pc = context.pango_context();
    let (math, _) = math_paintable_new(Some(&pc), tex, true, fonts_size(FONT_UI) as f64);
    let picture = gtk4::Picture::for_paintable(&math);
    picture.set_can_shrink(true);
    picture.set_content_fit(gtk4::ContentFit::ScaleDown);
    picture.set_halign(gtk4::Align::Start);
    picture.set_size_request(-1, math.intrinsic_height());
    picture.set_tooltip_text(Some(&valid(tex)));
    picture.upcast()
}

// --- Frames scrolling sideways ---

/// The vertical wheel over a frame that scrolls only sideways goes to the
/// scrolled window of the cells (it would take it for itself); Shift+wheel
/// scrolls the frame
fn on_frame_scroll(ctrl: &gtk4::EventControllerScroll, dy: f64) -> Propagation {
    let state = ctrl.current_event_state();
    let outer = ctrl.widget().and_then(|f| f.parent()).and_then(|p| p.ancestor(gtk4::ScrolledWindow::static_type()))
        .and_downcast::<gtk4::ScrolledWindow>();
    let Some(outer) = outer.filter(|_| dy != 0.0 && !state.contains(gdk::ModifierType::SHIFT_MASK)) else {
        return Propagation::Proceed;
    };
    let adj = outer.vadjustment();
    let page = adj.page_size();
    // As GtkScrolledWindow does: a wheel step scrolls page^(2/3)
    let step = if ctrl.unit() == gdk::ScrollUnit::Wheel { page.powf(2.0 / 3.0) } else { 1.0 };
    adj.set_value(adj.value() + dy * step);
    Propagation::Stop
}

/// child in a frame as tall as it is, scrolling sideways (policy: External
/// for a text view that wraps to its width, Automatic for a grid)
fn sideways_frame(child: &impl IsA<gtk4::Widget>, policy: gtk4::PolicyType) -> gtk4::ScrolledWindow {
    let frame = gtk4::ScrolledWindow::new();
    frame.set_policy(policy, gtk4::PolicyType::Never);
    frame.set_propagate_natural_height(true);
    frame.set_child(Some(child));
    let wheel = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::VERTICAL);
    wheel.set_propagation_phase(gtk4::PropagationPhase::Capture);
    wheel.connect_scroll(|ctrl, _dx, dy| on_frame_scroll(ctrl, dy));
    frame.add_controller(wheel);
    frame
}

// --- Rich text: HTML and Markdown ---

/// A read-only view of HTML (html true) or Markdown text
fn output_rich(text: &[u8], html: bool, doc_path: Option<&[u8]>) -> gtk4::Widget {
    let view = gtk4::TextView::new();
    view.add_css_class("ipynb-rich-output");
    view.set_editable(false);
    view.set_cursor_visible(false);
    view.set_wrap_mode(gtk4::WrapMode::WordChar);
    view.set_focusable(false);
    // SAFETY: a live text view
    unsafe { set_view_monospace(view.upcast_ref::<gtk4::Widget>().as_ptr().cast(), 0) };
    let buffer = view.buffer();
    let text = valid(text);
    if html {
        ensure_html_tags(&buffer);
        render_html_to_buffer(&buffer, Some(&view), text.as_bytes(), doc_path, false, None, 0);
    } else {
        ensure_markdown_tags(&buffer);
        render_markdown_to_buffer(&buffer, Some(&view), text.as_bytes(), doc_path, false, None, 0);
    }
    // Without the blank lines the renderers leave at the end
    let mut end = buffer.end_iter();
    let mut start = end;
    while start.backward_char() && start.char() == '\n' {}
    if start.char() != '\n' {
        start.forward_char();
    }
    buffer.delete(&mut start, &mut end);
    sideways_frame(&view, gtk4::PolicyType::External).upcast()
}

// --- Tables ---

fn table_note(text: &str) -> gtk4::Label {
    let label = gtk4::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.add_css_class("ipynb-table-note");
    label
}

/// A cell of the grid at row: the look of its row
fn grid_cell(t: &HtmlGrid, text: &[u8], row: c_uint, rows: c_uint, header: bool) -> gtk4::Label {
    let text = valid(text);
    // One line as wide as its text, so that a wide table scrolls (a label
    // that wraps or ellipsizes would be measured narrow, and tall); a long
    // text is cut, whole in the tooltip
    let label;
    if text.chars().count() > CELL_MAX_CHARS {
        let cut: String = text.chars().take(CELL_MAX_CHARS - 1).collect();
        label = gtk4::Label::new(Some(&format!("{cut}…")));
        label.set_tooltip_text(Some(&text));
    } else {
        label = gtk4::Label::new(Some(&text));
    }
    label.set_selectable(!text.is_empty());
    // Right-aligned at the top, as JupyterLab shows a DataFrame
    label.set_xalign(1.0);
    label.set_yalign(0.0);
    label.set_focusable(false);
    let n_head = t.n_head;
    if header || row < n_head {
        label.add_css_class("ipynb-th");
    }
    if row < n_head && row.wrapping_add(rows) == n_head {
        label.add_css_class("ipynb-thead-end");
    }
    if row >= n_head && (row - n_head) % 2 == 1 {
        label.add_css_class("ipynb-row-alt");
    }
    label
}

fn output_table(t: &HtmlGrid) -> gtk4::Widget {
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    if let Some(caption) = &t.caption {
        bx.append(&table_note(&valid(caption)));
    }
    let grid = gtk4::Grid::new();
    grid.add_css_class("ipynb-table");
    grid.set_halign(gtk4::Align::Start);
    // Every place of the grid gets a cell, so that the rows are striped
    // across (short rows, the places under a span)
    let (n_rows, n_cols) = (t.n_rows, t.n_cols);
    let mut taken = vec![false; n_rows as usize * n_cols as usize];
    for c in &t.cells {
        let rows = c.rows.min(n_rows.wrapping_sub(c.row));
        let cols = c.cols.min(n_cols.wrapping_sub(c.col));
        grid.attach(&grid_cell(t, &c.text, c.row, rows, c.header), c.col as c_int, c.row as c_int, cols as c_int,
                    rows as c_int);
        for r in c.row..c.row.wrapping_add(rows) {
            for k in c.col..c.col.wrapping_add(cols) {
                taken[(r * n_cols + k) as usize] = true;
            }
        }
    }
    for r in 0..n_rows {
        for k in 0..n_cols {
            if !taken[(r * n_cols + k) as usize] {
                grid.attach(&grid_cell(t, b"", r, 1, false), k as c_int, r as c_int, 1, 1);
            }
        }
    }
    let frame = sideways_frame(&grid, gtk4::PolicyType::Automatic);
    frame.set_propagate_natural_width(true);
    frame.set_halign(gtk4::Align::Start);
    bx.append(&frame);
    if t.more_rows > 0 {
        let n = t.more_rows;
        let format = ntr("… (%u more row not shown)", "… (%u more rows not shown)", n as u64);
        bx.append(&table_note(&valid(&crate::glib::printf_u(&format, &[n]))));
    }
    bx.upcast()
}

/// An HTML output: its tables as grids, the rest as rich text
fn output_html(html: &[u8], doc_path: Option<&[u8]>) -> gtk4::Widget {
    let parts = html_grid_split(html, TABLE_MAX_ROWS);
    if parts.len() == 1 && matches!(parts[0], HtmlGridPart::Html(_)) {
        return output_rich(html, true, doc_path); // no table: as written, styles too
    }
    let shown = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    for part in &parts {
        let w = match part {
            HtmlGridPart::Table(t) => output_table(t),
            HtmlGridPart::Html(h) => output_rich(h, true, doc_path),
        };
        shown.append(&w);
    }
    shown.upcast()
}

/// The widget showing an output of a notebook's code cell; pictures with a
/// relative path are read next to doc_path (the notebook, or NULL)
///
/// # Safety
/// `o` an IpynbOutput, `context` a widget, `doc_path` NULL or a C string.
pub unsafe fn ipynb_output_new(o: *const IpynbOutput, context: *mut Widget, doc_path: *const c_char) -> gtk4::Widget {
    ensure_css();
    let o = &*o;
    let text = crate::glib::cstr(o.text).unwrap_or(b"");
    let doc_path = crate::glib::cstr(doc_path);
    match o.kind {
        IPYNB_OUTPUT_IMAGE => {
            let image: Option<glib::Bytes> = from_glib_none(o.image);
            output_image(image.as_ref())
        }
        IPYNB_OUTPUT_MATH => {
            let context: Borrowed<gtk4::Widget> = from_glib_borrow(context);
            output_math(text, &context)
        }
        IPYNB_OUTPUT_HTML => output_html(text, doc_path),
        IPYNB_OUTPUT_MARKDOWN => output_rich(text, false, doc_path),
        IPYNB_OUTPUT_ERROR => output_label(text, true),
        IPYNB_OUTPUT_TEXT | _ => output_label(text, false),
    }
}
