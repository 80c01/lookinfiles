//! ipynb_output: the widgets of a notebook's outputs: text and errors (made
//! valid UTF-8), images (their height capped, bytes that are not one), a
//! formula, HTML without a table (rich text without its trailing blank
//! lines) and with tables (the grid's cells, their classes, a long cell
//! cut, the places left empty filled, a caption, the rows not shown),
//! Markdown, the wheel over a frame going to the outer scrolled window.
//! Needs a display.

use crate::support::display::no_display;
use crate::support::{cstr, owned, setenv, Suite};
use gio::ffi as gi;
use glib::ffi as gl;
use glib::gobject_ffi as go;
use gtk4::gdk::ffi as gd;
use gtk4::ffi as g;
use glib::prelude::ObjectType;
use glib::translate::IntoGlibPtr;
use lookin::jupyter::ipynb_output::{ipynb_output_new, IpynbOutput};
use std::ffi::{c_char, c_int, CStr};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "ipynb_output",
    display: true,
    init: Some(init),
    cases: &[("text", text), ("image_math", image_math), ("rich", rich), ("table", table), ("wheel", wheel)],
    ..Suite::BASE
};

// IpynbOutputKind of jupyter/ipynb_doc.rs
use lookin::jupyter::ipynb_doc::{IPYNB_OUTPUT_ERROR, IPYNB_OUTPUT_HTML, IPYNB_OUTPUT_IMAGE,
                                 IPYNB_OUTPUT_MARKDOWN, IPYNB_OUTPUT_MATH, IPYNB_OUTPUT_TEXT};

fn init() {
    setenv("LANGUAGE", "C");
}

fn s<'a>(p: *const c_char) -> Option<&'a str> {
    if p.is_null() {
        return None;
    }
    // SAFETY: a NUL-terminated string kept by its widget
    Some(unsafe { CStr::from_ptr(p) }.to_str().expect("UTF-8"))
}

fn is_a(w: *mut g::GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: a live widget
    unsafe { go::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn has_class(w: *mut g::GtkWidget, c: &CStr) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_has_css_class(w, c.as_ptr()) != 0 }
}

fn label<'a>(w: *mut g::GtkWidget) -> Option<&'a str> {
    // SAFETY: a live label
    s(unsafe { g::gtk_label_get_text(w.cast()) })
}

unsafe fn window_box() -> (*mut g::GtkWidget, *mut g::GtkWidget, *mut g::GtkWidget) {
    unsafe {
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 400, 200);
        let outer = g::gtk_scrolled_window_new();
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_scrolled_window_set_child(outer.cast(), bx);
        g::gtk_window_set_child(win.cast(), outer);
        g::gtk_window_present(win.cast());
        (win, outer, bx)
    }
}

/// An output of kind with the C string text (NULL: none) or the image
/// (NULL: none, borrowed)
unsafe fn output(kind: c_int, text: *mut c_char, image: *mut gl::GBytes) -> IpynbOutput {
    unsafe {
        let text = (!text.is_null()).then(|| CStr::from_ptr(text).to_bytes().to_vec());
        IpynbOutput { kind, result: false, text, image: glib::translate::from_glib_none(image), mime: None }
    }
}

unsafe fn make(bx: *mut g::GtkWidget, kind: c_int, text: &str) -> *mut g::GtkWidget {
    unsafe {
        let t = cstr(text);
        let o = output(kind, t.as_ptr().cast_mut(), null_mut());
        let w = ipynb_output_new(&o, &glib::translate::from_glib_none(bx), None);
        g::gtk_box_append(bx.cast(), w.as_ptr().cast());
        w.as_ptr().cast() // held by bx
    }
}

unsafe fn view_text(frame: *mut g::GtkWidget) -> String {
    unsafe {
        assert!(is_a(frame, g::gtk_scrolled_window_get_type()));
        let view = g::gtk_scrolled_window_get_child(frame.cast());
        assert!(is_a(view, g::gtk_text_view_get_type()));
        let b = g::gtk_text_view_get_buffer(view.cast());
        let (mut a, mut z): (g::GtkTextIter, g::GtkTextIter) = (std::mem::zeroed(), std::mem::zeroed());
        g::gtk_text_buffer_get_bounds(b, &mut a, &mut z);
        owned(g::gtk_text_buffer_get_text(b, &a, &z, 0)).unwrap()
    }
}

fn text() {
    if no_display() {
        return;
    }
    // SAFETY: GTK initialized; the widgets of the case
    unsafe {
        let (win, _outer, bx) = window_box();
        let l = make(bx, IPYNB_OUTPUT_TEXT, "a\nb");
        assert!(is_a(l, g::gtk_label_get_type()));
        assert_eq!(label(l), Some("a\nb"));
        assert!(has_class(l, c"ipynb-output"));
        assert!(!has_class(l, c"ipynb-error"));
        assert!(g::gtk_label_get_selectable(l.cast()) != 0);
        assert!(g::gtk_label_get_wrap(l.cast()) != 0);
        assert_eq!(g::gtk_label_get_wrap_mode(l.cast()), gtk4::pango::ffi::PANGO_WRAP_WORD_CHAR);
        assert_eq!(g::gtk_widget_get_focusable(l), 0);
        assert_eq!(g::gtk_label_get_xalign(l.cast()), 0.0f32);
        // "bad \xff": not UTF-8
        let bad = b"bad \xff\0";
        let o = output(IPYNB_OUTPUT_ERROR, bad.as_ptr().cast_mut().cast(), null_mut());
        let l = ipynb_output_new(&o, &glib::translate::from_glib_none(bx), None);
        g::gtk_box_append(bx.cast(), l.as_ptr().cast());
        let l = l.as_ptr().cast(); // held by bx
        assert!(has_class(l, c"ipynb-error"));
        let p = g::gtk_label_get_text(l.cast());
        assert!(gl::g_utf8_validate(p.cast(), -1, null_mut()) != 0);
        assert!(s(p).unwrap().starts_with("bad "));
        g::gtk_window_destroy(win.cast());
    }
}

unsafe fn png(w: i32, h: i32) -> *mut gl::GBytes {
    unsafe {
        let n = (w * h * 4) as usize;
        let pixels = gl::g_malloc0(n);
        let data = gl::g_bytes_new_take(pixels, n);
        let tex = gd::gdk_memory_texture_new(w, h, gd::GDK_MEMORY_R8G8B8A8, data, (w * 4) as usize);
        gl::g_bytes_unref(data);
        let bytes = gd::gdk_texture_save_to_png_bytes(tex.cast());
        go::g_object_unref(tex.cast());
        bytes
    }
}

unsafe fn size_request(w: *mut g::GtkWidget) -> (i32, i32) {
    let (mut a, mut b) = (0, 0);
    unsafe { g::gtk_widget_get_size_request(w, &mut a, &mut b) };
    (a, b)
}

unsafe fn image_of(bx: *mut g::GtkWidget, image: *mut gl::GBytes) -> *mut g::GtkWidget {
    unsafe {
        let o = output(IPYNB_OUTPUT_IMAGE, null_mut(), image);
        let p = ipynb_output_new(&o, &glib::translate::from_glib_none(bx), None);
        gl::g_bytes_unref(image);
        p.into_glib_ptr() // a full ref
    }
}

unsafe fn drop_widget(p: *mut g::GtkWidget) {
    unsafe {
        go::g_object_unref(p.cast());
    }
}

fn image_math() {
    if no_display() {
        return;
    }
    // SAFETY: as in text()
    unsafe {
        let (win, _outer, bx) = window_box();
        let p = image_of(bx, png(10, 30));
        assert!(is_a(p, g::gtk_picture_get_type()));
        assert_eq!(size_request(p).1, 30);
        assert_eq!(g::gtk_picture_get_content_fit(p.cast()), g::GTK_CONTENT_FIT_SCALE_DOWN);
        assert!(g::gtk_picture_get_can_shrink(p.cast()) != 0);
        assert_eq!(g::gtk_widget_get_halign(p), g::GTK_ALIGN_START);
        drop_widget(p);
        let p = image_of(bx, png(4, 900));
        assert_eq!(size_request(p).1, 480);
        drop_widget(p);
        let p = image_of(bx, gl::g_bytes_new_static(c"nope".as_ptr().cast(), 4));
        assert!(is_a(p, g::gtk_label_get_type()));
        assert_eq!(label(p), Some("(image not shown)"));
        drop_widget(p);
        let p = make(bx, IPYNB_OUTPUT_MATH, "x^2");
        assert!(is_a(p, g::gtk_picture_get_type()));
        assert_eq!(s(g::gtk_widget_get_tooltip_text(p)), Some("x^2"));
        let h = size_request(p).1;
        assert_eq!(h, gd::gdk_paintable_get_intrinsic_height(g::gtk_picture_get_paintable(p.cast())));
        assert!(h > 0);
        g::gtk_window_destroy(win.cast());
    }
}

unsafe fn policy(f: *mut g::GtkWidget) -> (g::GtkPolicyType, g::GtkPolicyType) {
    let (mut h, mut v) = (0, 0);
    unsafe { g::gtk_scrolled_window_get_policy(f.cast(), &mut h, &mut v) };
    (h, v)
}

fn rich() {
    if no_display() {
        return;
    }
    // SAFETY: as in text()
    unsafe {
        let (win, _outer, bx) = window_box();
        let f = make(bx, IPYNB_OUTPUT_HTML, "<p>Hello <b>world</b></p>\n\n<p>Two</p>\n\n\n");
        let (hp, vp) = policy(f);
        assert_eq!(hp, g::GTK_POLICY_EXTERNAL);
        assert_eq!(vp, g::GTK_POLICY_NEVER);
        let text = view_text(f);
        assert!(text.starts_with("Hello world"), "{text}");
        assert!(text.ends_with("Two"), "{text}");
        let view = g::gtk_scrolled_window_get_child(f.cast());
        assert!(has_class(view, c"ipynb-rich-output"));
        assert_eq!(g::gtk_text_view_get_editable(view.cast()), 0);
        assert_eq!(g::gtk_widget_get_focusable(view), 0);
        let f = make(bx, IPYNB_OUTPUT_MARKDOWN, "# Title\n\nsome *text*\n\n");
        assert!(view_text(f).ends_with("some text"));
        g::gtk_window_destroy(win.cast());
    }
}

/// The label at col, row of grid
unsafe fn at(grid: *mut g::GtkWidget, col: i32, row: i32) -> *mut g::GtkWidget {
    unsafe {
        let w = g::gtk_grid_get_child_at(grid.cast(), col, row);
        assert!(is_a(w, g::gtk_label_get_type()));
        w
    }
}

fn table() {
    if no_display() {
        return;
    }
    // SAFETY: as in text()
    unsafe {
        let (win, _outer, bx) = window_box();
        let mut html = String::from("<p>before</p><table><caption>Cap</caption><thead><tr><th></th><th>a</th><th>b</th></tr></thead><tbody>");
        html += "<tr><th>0</th><td>x</td></tr>";
        html += "<tr><th>1</th><td>this cell is far longer than sixty characters, so the grid cuts it</td><td>z</td></tr>";
        for i in 2..205 {
            html += &format!("<tr><th>{i}</th><td>1</td><td>2</td></tr>");
        }
        html += "</tbody></table>";
        let shown = make(bx, IPYNB_OUTPUT_HTML, &html);
        assert!(is_a(shown, g::gtk_box_get_type()));
        let rich = g::gtk_widget_get_first_child(shown);
        assert_eq!(view_text(rich), "before");
        let tbox = g::gtk_widget_get_next_sibling(rich);
        let caption = g::gtk_widget_get_first_child(tbox);
        assert_eq!(label(caption), Some("Cap"));
        assert!(has_class(caption, c"ipynb-table-note"));
        let frame = g::gtk_widget_get_next_sibling(caption);
        let (hp, _vp) = policy(frame);
        assert_eq!(hp, g::GTK_POLICY_AUTOMATIC);
        assert!(g::gtk_scrolled_window_get_propagate_natural_width(frame.cast()) != 0);
        let mut grid = g::gtk_scrolled_window_get_child(frame.cast());
        if is_a(grid, g::gtk_viewport_get_type()) {
            grid = g::gtk_viewport_get_child(grid.cast());
        }
        assert!(has_class(grid, c"ipynb-table"));
        // The head row
        let a = at(grid, 1, 0);
        assert_eq!(label(a), Some("a"));
        assert!(has_class(a, c"ipynb-th"));
        assert!(has_class(a, c"ipynb-thead-end"));
        assert_eq!(g::gtk_label_get_selectable(at(grid, 0, 0).cast()), 0);
        assert_eq!(g::gtk_label_get_xalign(a.cast()), 1.0f32);
        // Body rows: striped from the second, the place left in row 1 filled
        assert!(!has_class(at(grid, 1, 1), c"ipynb-row-alt"));
        assert!(!has_class(at(grid, 1, 1), c"ipynb-th"));
        assert!(has_class(at(grid, 0, 1), c"ipynb-th"));
        let filler = at(grid, 2, 1);
        assert_eq!(label(filler), Some(""));
        assert!(has_class(at(grid, 1, 2), c"ipynb-row-alt"));
        let cut = at(grid, 1, 2);
        assert_eq!(label(cut).unwrap().chars().count(), 60);
        assert!(label(cut).unwrap().ends_with('…'));
        assert_eq!(s(g::gtk_widget_get_tooltip_text(cut)), Some("this cell is far longer than sixty characters, so the grid cuts it"));
        // 200 rows shown, the rest said
        let more = g::gtk_widget_get_last_child(tbox);
        assert_eq!(label(more), Some("… (5 more rows not shown)"));
        g::gtk_window_destroy(win.cast());
    }
}

fn wheel() {
    if no_display() {
        return;
    }
    // SAFETY: as in text()
    unsafe {
        let (win, outer, bx) = window_box();
        for _ in 0..20 {
            make(bx, IPYNB_OUTPUT_TEXT, "line\nline\nline");
        }
        let f = make(bx, IPYNB_OUTPUT_MARKDOWN, "text");
        for _ in 0..20 {
            make(bx, IPYNB_OUTPUT_TEXT, "line\nline\nline");
        }
        for _ in 0..20 {
            gl::g_main_context_iteration(null_mut(), 0);
        }
        let end = Instant::now() + Duration::from_micros(500000);
        while Instant::now() < end {
            gl::g_main_context_iteration(null_mut(), 0);
        }
        let mut wheel: *mut g::GtkEventController = null_mut();
        let ctl = g::gtk_widget_observe_controllers(f);
        for i in 0..gi::g_list_model_get_n_items(ctl) {
            let c = gi::g_list_model_get_item(ctl, i) as *mut g::GtkEventController;
            // Its own: vertical only, in the capture phase (not the scrolled window's)
            if go::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_scroll_get_type()) != 0
                && g::gtk_event_controller_get_propagation_phase(c) == g::GTK_PHASE_CAPTURE
                && g::gtk_event_controller_scroll_get_flags(c.cast()) == g::GTK_EVENT_CONTROLLER_SCROLL_VERTICAL
            {
                wheel = c;
            }
            go::g_object_unref(c.cast());
        }
        go::g_object_unref(ctl.cast());
        assert!(!wheel.is_null());
        let adj = g::gtk_scrolled_window_get_vadjustment(outer.cast());
        assert_eq!(g::gtk_adjustment_get_value(adj), 0.0);
        let mut handled: gl::gboolean = 0;
        go::g_signal_emit_by_name(wheel.cast(), c"scroll".as_ptr(), 0.0f64, 2.0f64, &mut handled as *mut gl::gboolean);
        assert!(handled != 0);
        assert!(g::gtk_adjustment_get_value(adj) > 0.0);
        handled = 1;
        go::g_signal_emit_by_name(wheel.cast(), c"scroll".as_ptr(), 0.0f64, 0.0f64, &mut handled as *mut gl::gboolean);
        assert_eq!(handled, 0);
        g::gtk_window_destroy(win.cast());
    }
}
