//! Unit tests of markdown_table (rust/lookin/src/markup/markdown_table.rs):
//! rows split into trimmed cells (border pipes, escaped pipes, a trailing
//! pipe), a text table with box-drawing borders and its tags (inline
//! Markdown removed from the cells), a grid anchored in a text view (header
//! and body classes, alignments, markup of code, bold, italic, strike and
//! links, width in characters, a link of a cell followed when the view's
//! links are on), its frame fitted to the view's width. Needs a display:
//! skipped without one.

use crate::support::display::{no_display, window};
use crate::support::md_out::{span_tag, Out};
use crate::support::{borrowed, cstr, iterate, setenv, Suite};
use glib::ffi::GPtrArray;
use gtk4::ffi as g;
use gtk4::glib::gobject_ffi as gobject;
use lookin::markup::markdown_link::markdown_link_attach;
use lookin::markup::markdown_table::*;
use lookin::markup::md_out::md_out_new;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::mem::MaybeUninit;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "markdown_table",
    display: true,
    cases: &[("split", split), ("text", text), ("grid", grid)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

/// The strings of a GPtrArray of C strings
fn items(a: *mut GPtrArray) -> Vec<String> {
    // SAFETY: a live GPtrArray of C strings
    unsafe {
        (0..(*a).len as usize)
            .map(|i| CStr::from_ptr(*(*a).pdata.add(i) as *const c_char).to_str().unwrap().to_string())
            .collect()
    }
}

fn joined(cells: *mut GPtrArray) -> String {
    items(cells).iter().map(|c| format!("{{{c}}}")).collect()
}

#[track_caller]
fn check_split(row: &str, expected: &str) {
    let r = cstr(row);
    // SAFETY: a C string; the array is handed over
    let cells = unsafe { markdown_table_split_row(r.as_ptr()) }.cast::<GPtrArray>();
    assert_eq!(joined(cells), expected);
    // SAFETY: the array handed over
    unsafe { glib::ffi::g_ptr_array_unref(cells) };
}

fn split() {
    check_split("| a | b |", "{a}{b}");
    check_split("  |a|b|c", "{a}{b}{c}");
    check_split("a | b", "{a}{b}");
    check_split("| x \\| y | z |  ", "{x | y}{z}");
    check_split("|  |", "{}");
    check_split("", "");
    check_split("| `c` | **b** ", "{`c`}{**b**}");
}

unsafe extern "C" fn unref_array(p: *mut c_void) {
    // SAFETY: a GPtrArray of rows_of()
    unsafe { glib::ffi::g_ptr_array_unref(p.cast()) };
}

fn rows_of(rows: &[&[&str]]) -> *mut GPtrArray {
    // SAFETY: new arrays owning g_strdup'd strings
    unsafe {
        let out = glib::ffi::g_ptr_array_new_with_free_func(Some(unref_array));
        for r in rows {
            let cells = glib::ffi::g_ptr_array_new_with_free_func(Some(glib::ffi::g_free));
            for c in *r {
                let c = cstr(c);
                glib::ffi::g_ptr_array_add(cells, glib::ffi::g_strdup(c.as_ptr()).cast());
            }
            glib::ffi::g_ptr_array_add(out, cells.cast());
        }
        out
    }
}

fn text() {
    let rs = rows_of(&[&["Name", "`Size`"], &["**big** file", "[a link](x.md)"], &["\\*x"]]);
    let md = Out(md_out_new());
    // SAFETY: a live MdOut and rows
    unsafe { markdown_table_append_text(md.0, rs.cast(), 2) };
    assert_eq!(
        md.text(),
        concat!(
            "┌──────────┬────────┐\n",
            "│ Name     │ Size   │\n",
            "├──────────┼────────┤\n",
            "│ big file │ a link │\n",
            "│ *x       │        │\n",
            "└──────────┴────────┘\n"
        )
    );
    assert_eq!(md.spans().len(), 6);
    let sp = &md.spans()[1];
    assert_eq!(span_tag(sp), "md_table_header");
    assert_eq!(sp.start, 22);
    assert_eq!(sp.end, 44);
    assert_eq!(span_tag(&md.spans()[2]), "md_table_border");
    assert_eq!(span_tag(&md.spans()[3]), "md_table");
    // The cells are now plain
    // SAFETY: row 1 of rs is a GPtrArray of C strings
    let row1 = unsafe { *(*rs).pdata.add(1) } as *mut GPtrArray;
    assert_eq!(items(row1)[0], "big file");
    drop(md);
    // No column: nothing
    let md = Out(md_out_new());
    // SAFETY: a live MdOut and rows
    unsafe { markdown_table_append_text(md.0, rs.cast(), 0) };
    assert_eq!(md.n_chars(), 0);
    drop(md);
    // SAFETY: the rows of rows_of()
    unsafe { glib::ffi::g_ptr_array_unref(rs) };
}

thread_local! {
    static FOLLOWED: RefCell<String> = const { RefCell::new(String::new()) };
}

unsafe extern "C" fn on_link(_view: *mut g::GtkTextView, url: *const c_char, _data: *mut c_void) {
    // SAFETY: a C string
    let u = unsafe { CStr::from_ptr(url) }.to_str().unwrap().to_string();
    FOLLOWED.with_borrow_mut(|f| f.push_str(&u));
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn is_a(w: *mut g::GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: NULL or a GObject
    !w.is_null() && unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) } != 0
}

fn has_class(w: *mut g::GtkWidget, class: &str) -> bool {
    let c = cstr(class);
    // SAFETY: a live widget, a C string
    unsafe { g::gtk_widget_has_css_class(w, c.as_ptr()) != 0 }
}

fn label_of(l: *mut g::GtkWidget) -> &'static str {
    // SAFETY: l is a GtkLabel; its text lives while the grid does
    unsafe { borrowed(g::gtk_label_get_label(l.cast())) }.unwrap()
}

fn grid() {
    if no_display() {
        return;
    }
    FOLLOWED.with_borrow_mut(String::clear);
    // SAFETY: GTK is started; the widgets go into the test's window
    let (view, win) = unsafe {
        let sw = g::gtk_scrolled_window_new();
        g::gtk_widget_set_size_request(sw, 400, 300);
        let view = g::gtk_text_view_new().cast::<g::GtkTextView>();
        g::gtk_scrolled_window_set_child(sw.cast(), view.cast());
        let win = window(sw);
        markdown_link_attach(view, Some(on_link), null_mut());
        (view, win)
    };
    // SAFETY: a live view
    let buf = unsafe { g::gtk_text_view_get_buffer(view) };
    // SAFETY: a live buffer, a C string
    unsafe { g::gtk_text_buffer_set_text(buf, c"before\nafter\n".as_ptr(), -1) };
    let rs = rows_of(&[&["H1", "H2", "H3"], &["`code`", "**b** _i_", "[go](target.md)"], &["~~s~~"]]);
    // SAFETY: new arrays owning g_strdup'd strings
    let aligns = unsafe {
        let a = glib::ffi::g_ptr_array_new_with_free_func(Some(glib::ffi::g_free));
        for s in [c":--", c"--:", c":-:"] {
            glib::ffi::g_ptr_array_add(a, glib::ffi::g_strdup(s.as_ptr()).cast());
        }
        a
    };
    // SAFETY: the view's buffer and iterators; the grid's widgets live in
    // the window
    unsafe {
        let mut it = MaybeUninit::<g::GtkTextIter>::uninit();
        g::gtk_text_buffer_get_iter_at_line(buf, it.as_mut_ptr(), 1);
        markdown_table_insert_grid(buf, view, it.as_mut_ptr(), rs.cast(), aligns.cast(), 3);
        let mut at = MaybeUninit::<g::GtkTextIter>::uninit();
        g::gtk_text_buffer_get_iter_at_offset(buf, at.as_mut_ptr(), 7);
        let anchor = g::gtk_text_iter_get_child_anchor(at.as_ptr());
        assert!(!anchor.is_null());
        let mut n: u32 = 0;
        let ws = g::gtk_text_child_anchor_get_widgets(anchor, &mut n);
        assert_eq!(n, 1);
        let frame = *ws;
        glib::ffi::g_free(ws.cast());
        assert!(is_a(frame, g::gtk_scrolled_window_get_type()));
        assert!(has_class(frame, "md-table-frame"));
        let grid = g::gtk_widget_get_first_child(g::gtk_scrolled_window_get_child(frame.cast()));
        assert!(is_a(grid, g::gtk_grid_get_type()));
        assert!(has_class(grid, "md-table"));
        let at = |col: c_int, row: c_int| g::gtk_grid_get_child_at(grid.cast(), col, row);
        let h2 = at(1, 0);
        assert!(has_class(h2, "md-th"));
        assert_eq!(g::gtk_label_get_xalign(h2.cast()), 1.0f32);
        assert_eq!(g::gtk_label_get_width_chars(h2.cast()), 3);
        assert_eq!(g::gtk_label_get_max_width_chars(h2.cast()), 48);
        let b = at(1, 1);
        assert_eq!(label_of(b), "<b>b</b> <i>i</i>");
        assert!(has_class(b, "md-td"));
        assert!(!has_class(b, "md-td-sep"));
        let code = at(0, 1);
        assert!(label_of(code).starts_with("<span font_family="));
        assert!(label_of(code).ends_with(">code</span>"));
        let link = at(2, 1);
        assert!(label_of(link).starts_with("<a href=\"target.md\"><span foreground="));
        assert_eq!(g::gtk_label_get_xalign(link.cast()), 0.5f32);
        let s = at(0, 2);
        assert_eq!(label_of(s), "<s>s</s>");
        assert!(has_class(s, "md-td-sep"));
        let empty = at(2, 2);
        assert_eq!(label_of(empty), "");
        let mut handled: c_int = 0;
        gobject::g_signal_emit_by_name(link.cast(), c"activate-link".as_ptr(), c"target.md".as_ptr(), &mut handled as *mut c_int);
        assert!(handled != 0);
        assert_eq!(FOLLOWED.with_borrow(String::clone), "target.md");
        // Fitted at the next frame: at most the text's width
        let (mut w, mut h) = (-1, -1);
        let mut i = 0;
        while i < 100 && w <= 0 {
            spin(10);
            g::gtk_widget_get_size_request(frame, &mut w, &mut h);
            i += 1;
        }
        assert!(w > 0);
        assert!(w <= 400);
        assert!(h > 0);
        g::gtk_window_destroy(win.cast());
        glib::ffi::g_ptr_array_unref(rs);
        glib::ffi::g_ptr_array_unref(aligns);
    }
}
