//! The outputs of a notebook's code cells (jupyter/ipynb_output.rs): the
//! widget showing an output (ipynb_doc_cell_outputs()): text or an error,
//! an image, a formula, HTML (its tables as grids of cells, as JupyterLab
//! shows a DataFrame, the rest rendered as rich text) or Markdown. Wide
//! tables scroll sideways; the vertical wheel goes on to the cells'
//! scrolled window.
//!
//! Written on the C API of GTK, as the C was.

use crate::gettext::{ntr, tr_static};
use crate::glib::Gboolean;
use crate::markup::html_grid::{html_grid_split, HtmlGrid, HtmlGridPart};
use crate::theme::fonts::fonts_size;
use crate::theme::text_style::set_view_monospace;
use crate::theme::theme::theme_add_css;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gl;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CString};
use std::mem::MaybeUninit;
use crate::markup::html::render_html_to_buffer;
use crate::markup::html_tags::ensure_html_tags;
use gtk4::glib::translate::from_glib_none;
use crate::markup::markdown::{ensure_markdown_tags, render_markdown_to_buffer};
use crate::markup::math_paintable::math_paintable_new;

type Widget = gtk::GtkWidget;

const IMAGE_MAX_HEIGHT: c_int = 480;
const TABLE_MAX_ROWS: c_uint = 200; // of a table's body; pandas shows 60 at most by default
const CELL_MAX_CHARS: std::ffi::c_long = 60; // a longer cell is cut (whole in its tooltip)

use crate::theme::fonts::FONT_UI;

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

unsafe fn ensure_css() {
    if CSS_DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    theme_add_css(concat!(
        ".ipynb-tab .ipynb-table label { padding: 3px 10px; color: @fg_text; font-family: @font_ui;",
        " font-size: @size_bar; }",
        ".ipynb-tab .ipynb-table label.ipynb-th { font-weight: bold; }",
        ".ipynb-tab .ipynb-table label.ipynb-thead-end { border-bottom: 1px solid @border_strong; }",
        ".ipynb-tab .ipynb-table label.ipynb-row-alt { background-color: @bg_block; }",
        ".ipynb-tab .ipynb-table-note { color: @fg_muted; font-size: @size_bar; }",
        ".ipynb-tab .ipynb-rich-output, .ipynb-tab .ipynb-rich-output text { background-color: @bg_view;",
        " color: @fg_text; }\0"
    )
    .as_ptr()
    .cast());
}

unsafe fn output_label(text: *const c_char, error: bool) -> *mut Widget {
    let valid = gl::g_utf8_make_valid(text, -1);
    let label = gtk::gtk_label_new(valid);
    gl::g_free(valid.cast());
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_label_set_selectable(label.cast(), 1);
    gtk::gtk_label_set_wrap(label.cast(), 1);
    gtk::gtk_label_set_wrap_mode(label.cast(), gtk4::pango::ffi::PANGO_WRAP_WORD_CHAR);
    gtk::gtk_widget_set_focusable(label, 0);
    gtk::gtk_widget_add_css_class(label, c"ipynb-output".as_ptr());
    if error {
        gtk::gtk_widget_add_css_class(label, c"ipynb-error".as_ptr());
    }
    label
}

unsafe fn output_image(o: *const IpynbOutput) -> *mut Widget {
    let texture = gdk::gdk_texture_new_from_bytes((*o).image, std::ptr::null_mut());
    if texture.is_null() {
        return output_label(tr_static("(image not shown)"), false);
    }
    let picture = gtk::gtk_picture_new_for_paintable(texture.cast());
    gtk::gtk_picture_set_can_shrink(picture.cast(), 1);
    gtk::gtk_picture_set_content_fit(picture.cast(), gtk::GTK_CONTENT_FIT_SCALE_DOWN);
    gtk::gtk_widget_set_halign(picture, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_set_size_request(picture, -1, gdk::gdk_texture_get_height(texture).min(IMAGE_MAX_HEIGHT));
    gobject::g_object_unref(texture.cast());
    picture
}

/// A formula output, scaled down to the cell's width
unsafe fn output_math(o: *const IpynbOutput, context: *mut Widget) -> *mut Widget {
    let pc: Option<gtk4::pango::Context> = from_glib_none(gtk::gtk_widget_get_pango_context(context));
    let tex = if (*o).text.is_null() { &b""[..] } else { std::ffi::CStr::from_ptr((*o).text).to_bytes() };
    let (math, _) = math_paintable_new(pc.as_ref(), tex, true, fonts_size(FONT_UI) as c_double);
    let math = gtk4::glib::translate::IntoGlibPtr::into_glib_ptr(math);
    let picture = gtk::gtk_picture_new_for_paintable(math);
    gtk::gtk_picture_set_can_shrink(picture.cast(), 1);
    gtk::gtk_picture_set_content_fit(picture.cast(), gtk::GTK_CONTENT_FIT_SCALE_DOWN);
    gtk::gtk_widget_set_halign(picture, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_set_size_request(picture, -1, gdk::gdk_paintable_get_intrinsic_height(math));
    gtk::gtk_widget_set_tooltip_text(picture, (*o).text);
    gobject::g_object_unref(math.cast());
    picture
}

// --- Frames scrolling sideways ---

/// The vertical wheel over a frame that scrolls only sideways goes to the
/// scrolled window of the cells (it would take it for itself); Shift+wheel
/// scrolls the frame
unsafe extern "C" fn on_frame_scroll(ctrl: *mut gtk::GtkEventControllerScroll, _dx: c_double, dy: c_double,
                                     _data: *mut c_void) -> Gboolean {
    let frame = gtk::gtk_event_controller_get_widget(ctrl.cast());
    let state = gtk::gtk_event_controller_get_current_event_state(ctrl.cast());
    let parent = gtk::gtk_widget_get_parent(frame);
    let outer = if !parent.is_null() {
        gtk::gtk_widget_get_ancestor(parent, gtk::gtk_scrolled_window_get_type())
    } else {
        std::ptr::null_mut()
    };
    if dy == 0.0 || outer.is_null() || state & gdk::GDK_SHIFT_MASK != 0 {
        return 0;
    }
    let adj = gtk::gtk_scrolled_window_get_vadjustment(outer.cast());
    let page = gtk::gtk_adjustment_get_page_size(adj);
    // As GtkScrolledWindow does: a wheel step scrolls page^(2/3)
    let step = if gtk::gtk_event_controller_scroll_get_unit(ctrl) == gdk::GDK_SCROLL_UNIT_WHEEL {
        page.powf(2.0 / 3.0)
    } else {
        1.0
    };
    gtk::gtk_adjustment_set_value(adj, gtk::gtk_adjustment_get_value(adj) + dy * step);
    1
}

/// child in a frame as tall as it is, scrolling sideways (policy: EXTERNAL
/// for a text view that wraps to its width, AUTOMATIC for a grid)
unsafe fn sideways_frame(child: *mut Widget, policy: gtk::GtkPolicyType) -> *mut Widget {
    let frame = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(frame.cast(), policy, gtk::GTK_POLICY_NEVER);
    gtk::gtk_scrolled_window_set_propagate_natural_height(frame.cast(), 1);
    gtk::gtk_scrolled_window_set_child(frame.cast(), child);
    let wheel = gtk::gtk_event_controller_scroll_new(gtk::GTK_EVENT_CONTROLLER_SCROLL_VERTICAL);
    gtk::gtk_event_controller_set_propagation_phase(wheel, gtk::GTK_PHASE_CAPTURE);
    type Scroll = unsafe extern "C" fn(*mut gtk::GtkEventControllerScroll, c_double, c_double, *mut c_void) -> Gboolean;
    let h = std::mem::transmute::<Scroll, unsafe extern "C" fn()>(on_frame_scroll as Scroll);
    gobject::g_signal_connect_data(wheel.cast(), c"scroll".as_ptr(), Some(h), std::ptr::null_mut(), None, 0);
    gtk::gtk_widget_add_controller(frame, wheel);
    frame
}

// --- Rich text: HTML and Markdown ---

/// A read-only view of HTML (html TRUE) or Markdown text
unsafe fn output_rich(text: *const c_char, html: bool, doc_path: *const c_char) -> *mut Widget {
    let view = gtk::gtk_text_view_new();
    gtk::gtk_widget_add_css_class(view, c"ipynb-rich-output".as_ptr());
    gtk::gtk_text_view_set_editable(view.cast(), 0);
    gtk::gtk_text_view_set_cursor_visible(view.cast(), 0);
    gtk::gtk_text_view_set_wrap_mode(view.cast(), gtk::GTK_WRAP_WORD_CHAR);
    gtk::gtk_widget_set_focusable(view, 0);
    set_view_monospace(view, 0);
    let buffer = gtk::gtk_text_view_get_buffer(view.cast());
    let valid = gl::g_utf8_make_valid(text, -1);
    if html {
        ensure_html_tags(&from_glib_none(buffer));
        render_html_to_buffer(&from_glib_none(buffer), Option::as_ref(&*gtk4::glib::translate::from_glib_borrow::<_, Option<gtk4::TextView>>(view.cast::<gtk::GtkTextView>())),
                              crate::glib::cstr(valid).unwrap_or_default(), crate::glib::cstr(doc_path), false, None, 0);
    } else {
        ensure_markdown_tags(&gtk4::glib::translate::from_glib_none(buffer));
        render_markdown_to_buffer(&gtk4::glib::translate::from_glib_none(buffer), Option::as_ref(&*gtk4::glib::translate::from_glib_borrow::<_, Option<gtk4::TextView>>(view.cast::<gtk::GtkTextView>())),
                                  crate::glib::cstr(valid).unwrap_or_default(), crate::glib::cstr(doc_path), false, None, 0);
    }
    gl::g_free(valid.cast());
    // Without the blank lines the renderers leave at the end
    let mut end = MaybeUninit::<gtk::GtkTextIter>::zeroed();
    gtk::gtk_text_buffer_get_end_iter(buffer, end.as_mut_ptr());
    let mut start = end;
    while gtk::gtk_text_iter_backward_char(start.as_mut_ptr()) != 0
        && gtk::gtk_text_iter_get_char(start.as_ptr()) == '\n' as u32
    {}
    if gtk::gtk_text_iter_get_char(start.as_ptr()) != '\n' as u32 {
        gtk::gtk_text_iter_forward_char(start.as_mut_ptr());
    }
    gtk::gtk_text_buffer_delete(buffer, start.as_mut_ptr(), end.as_mut_ptr());
    sideways_frame(view, gtk::GTK_POLICY_EXTERNAL)
}

// --- Tables ---

unsafe fn table_note(text: *const c_char) -> *mut Widget {
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_label_set_wrap(label.cast(), 1);
    gtk::gtk_widget_add_css_class(label, c"ipynb-table-note".as_ptr());
    label
}

/// A cell of the grid at row: the look of its row
unsafe fn grid_cell(t: &HtmlGrid, text: &[u8], row: c_uint, rows: c_uint, header: bool) -> *mut Widget {
    let text = CString::new(crate::glib::until_nul(text)).unwrap_or_default();
    let valid = gl::g_utf8_make_valid(text.as_ptr(), -1);
    // One line as wide as its text, so that a wide table scrolls (a label
    // that wraps or ellipsizes would be measured narrow, and tall); a long
    // text is cut, whole in the tooltip
    let label;
    if gl::g_utf8_strlen(valid, -1) > CELL_MAX_CHARS {
        let cut = gl::g_utf8_substring(valid, 0, CELL_MAX_CHARS - 1);
        let shown = gl::g_strconcat(cut, c"…".as_ptr(), std::ptr::null::<c_char>());
        label = gtk::gtk_label_new(shown);
        gtk::gtk_widget_set_tooltip_text(label, valid);
        gl::g_free(shown.cast());
        gl::g_free(cut.cast());
    } else {
        label = gtk::gtk_label_new(valid);
    }
    gtk::gtk_label_set_selectable(label.cast(), (*valid != 0) as Gboolean);
    gl::g_free(valid.cast());
    // Right-aligned at the top, as JupyterLab shows a DataFrame
    gtk::gtk_label_set_xalign(label.cast(), 1.0);
    gtk::gtk_label_set_yalign(label.cast(), 0.0);
    gtk::gtk_widget_set_focusable(label, 0);
    let n_head = t.n_head;
    if header || row < n_head {
        gtk::gtk_widget_add_css_class(label, c"ipynb-th".as_ptr());
    }
    if row < n_head && row.wrapping_add(rows) == n_head {
        gtk::gtk_widget_add_css_class(label, c"ipynb-thead-end".as_ptr());
    }
    if row >= n_head && (row - n_head) % 2 == 1 {
        gtk::gtk_widget_add_css_class(label, c"ipynb-row-alt".as_ptr());
    }
    label
}

unsafe fn output_table(t: &HtmlGrid) -> *mut Widget {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 4);
    if let Some(caption) = &t.caption {
        let caption = CString::new(crate::glib::until_nul(caption)).unwrap_or_default();
        gtk::gtk_box_append(bx.cast(), table_note(caption.as_ptr()));
    }
    let grid = gtk::gtk_grid_new();
    gtk::gtk_widget_add_css_class(grid, c"ipynb-table".as_ptr());
    gtk::gtk_widget_set_halign(grid, gtk::GTK_ALIGN_START);
    // Every place of the grid gets a cell, so that the rows are striped
    // across (short rows, the places under a span)
    let (n_rows, n_cols) = (t.n_rows, t.n_cols);
    let mut taken = vec![false; n_rows as usize * n_cols as usize];
    for c in &t.cells {
        let rows = c.rows.min(n_rows.wrapping_sub(c.row));
        let cols = c.cols.min(n_cols.wrapping_sub(c.col));
        gtk::gtk_grid_attach(grid.cast(), grid_cell(t, &c.text, c.row, rows, c.header), c.col as c_int,
                             c.row as c_int, cols as c_int, rows as c_int);
        for r in c.row..c.row.wrapping_add(rows) {
            for k in c.col..c.col.wrapping_add(cols) {
                taken[(r * n_cols + k) as usize] = true;
            }
        }
    }
    for r in 0..n_rows {
        for k in 0..n_cols {
            if !taken[(r * n_cols + k) as usize] {
                gtk::gtk_grid_attach(grid.cast(), grid_cell(t, b"", r, 1, false), k as c_int, r as c_int, 1, 1);
            }
        }
    }
    let frame = sideways_frame(grid, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_propagate_natural_width(frame.cast(), 1);
    gtk::gtk_widget_set_halign(frame, gtk::GTK_ALIGN_START);
    gtk::gtk_box_append(bx.cast(), frame);
    if t.more_rows > 0 {
        let n = t.more_rows;
        let format = ntr("… (%u more row not shown)", "… (%u more rows not shown)", n as u64);
        let more = CString::new(crate::glib::printf_u(&format, &[n])).unwrap_or_default();
        gtk::gtk_box_append(bx.cast(), table_note(more.as_ptr()));
    }
    bx
}

/// An HTML output: its tables as grids, the rest as rich text
unsafe fn output_html(html: *const c_char, doc_path: *const c_char) -> *mut Widget {
    let parts = if html.is_null() { Vec::new() } else { html_grid_split(std::ffi::CStr::from_ptr(html).to_bytes(), TABLE_MAX_ROWS) };
    let shown;
    if parts.len() == 1 && matches!(parts[0], HtmlGridPart::Html(_)) {
        shown = output_rich(html, true, doc_path); // no table: as written, styles too
    } else {
        shown = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 6);
        for part in &parts {
            let w = match part {
                HtmlGridPart::Table(t) => output_table(t),
                HtmlGridPart::Html(h) => {
                    let h = CString::new(crate::glib::until_nul(h)).unwrap_or_default();
                    output_rich(h.as_ptr(), true, doc_path)
                }
            };
            gtk::gtk_box_append(shown.cast(), w);
        }
    }
    shown
}

/// The widget showing an output of a notebook's code cell; pictures with a
/// relative path are read next to doc_path (the notebook, or NULL)
///
/// # Safety
/// `o` an IpynbOutput, `context` a widget, `doc_path` NULL or a C string.
pub unsafe extern "C" fn ipynb_output_new(o: *const IpynbOutput, context: *mut Widget, doc_path: *const c_char) -> *mut Widget {
    ensure_css();
    match (*o).kind {
        IPYNB_OUTPUT_IMAGE => output_image(o),
        IPYNB_OUTPUT_MATH => output_math(o, context),
        IPYNB_OUTPUT_HTML => output_html((*o).text, doc_path),
        IPYNB_OUTPUT_MARKDOWN => output_rich((*o).text, false, doc_path),
        IPYNB_OUTPUT_ERROR => output_label((*o).text, true),
        IPYNB_OUTPUT_TEXT | _ => output_label((*o).text, false),
    }
}
