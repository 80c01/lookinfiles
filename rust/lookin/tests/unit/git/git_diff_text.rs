//! git_diff_text: a text cut after its lines with the note of how many are
//! left out (a last line without a line break counted, nothing cut when it
//! fits, NULL), and a patch laid out with the tags of its lines (the +/-
//! lines of a commit message plain, the tags made once). Needs a display for
//! the text buffer.

use crate::support::display::no_display;
use crate::support::{cstr, owned, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkTextBuffer;
use lookin::git::git_diff_text::{git_diff_text_cut, git_diff_text_show};
use std::ffi::c_char;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "git_diff_text",
    display: true,
    cases: &[("cut", cut), ("show", show)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn cut_of(text: &str, max: u32) -> Option<String> {
    let t = cstr(text);
    // SAFETY: a g_malloc'd copy handed over; the result is handed back
    unsafe { owned(git_diff_text_cut(glib::ffi::g_strdup(t.as_ptr()), max)) }
}

fn cut() {
    // SAFETY: NULL is allowed
    assert!(unsafe { git_diff_text_cut(null_mut(), 3) }.is_null());
    assert_eq!(cut_of("a\nb\nc\n", 3).as_deref(), Some("a\nb\nc\n"));
    assert_eq!(cut_of("a\nb", 5).as_deref(), Some("a\nb"));
    assert_eq!(cut_of("a\nb\nc\nd\n", 2).as_deref(), Some("a\nb\n\n… 2 more lines not shown\n"));
    assert_eq!(cut_of("a\nb\nc", 2).as_deref(), Some("a\nb\n\n… 1 more line not shown\n"));
    // the last line without break: not counted
    assert_eq!(cut_of("a\nb\nc\nd", 2).as_deref(), Some("a\nb\n\n… 1 more line not shown\n"));
    assert_eq!(cut_of("x\n", 0).as_deref(), Some("\n… 1 more line not shown\n"));
    assert_eq!(cut_of("", 0).as_deref(), Some(""));
}

/// The name of the tag on line n ("" for none)
fn tag_of_line(buf: *mut GtkTextBuffer, n: i32) -> String {
    // SAFETY: a live buffer; the list is freed, the name handed over
    unsafe {
        let mut it = std::mem::zeroed();
        g::gtk_text_buffer_get_iter_at_line(buf, &mut it, n);
        let tags = g::gtk_text_iter_get_tags(&it);
        let mut name: *mut c_char = null_mut();
        if !tags.is_null() {
            glib::gobject_ffi::g_object_get((*tags).data.cast(), c"name".as_ptr(), &mut name as *mut *mut c_char, null::<c_char>());
        }
        assert!(tags.is_null() || (*tags).next.is_null());
        glib::ffi::g_slist_free(tags);
        owned(name).unwrap_or_default()
    }
}

fn show_text(buf: *mut GtkTextBuffer, text: Option<&str>) {
    let t = text.map(cstr);
    // SAFETY: a live buffer; NULL or a C string
    unsafe { git_diff_text_show(buf.cast(), t.as_ref().map_or(null(), |t| t.as_ptr())) };
}

fn chars(buf: *mut GtkTextBuffer) -> i32 {
    // SAFETY: a live buffer
    unsafe { g::gtk_text_buffer_get_char_count(buf) }
}

fn show() {
    if no_display() {
        return;
    }
    // SAFETY: GTK initialized; the buffer is dropped at the end
    unsafe {
        let buf = g::gtk_text_buffer_new(null_mut());
        let patch = "commit 123\nAuthor: Ann\nDate:   today\n\n    +not added\n -x\n\
diff --git a/f b/f\nindex 1..2\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n+new\n-old\n same";
        show_text(buf, Some(patch));
        const WANT: [&str; 14] = [
            "diff_header", "diff_header", "diff_header", "", "", "", "diff_dim", "diff_dim", "diff_dim", "diff_dim",
            "diff_hunk", "diff_add", "diff_del", "",
        ];
        for (i, want) in WANT.iter().enumerate() {
            assert_eq!(tag_of_line(buf, i as i32), *want);
        }
        let (mut start, mut end) = (std::mem::zeroed(), std::mem::zeroed());
        g::gtk_text_buffer_get_bounds(buf, &mut start, &mut end);
        let text = owned(g::gtk_text_buffer_get_text(buf, &start, &end, 0)).unwrap();
        assert_eq!(text, format!("{patch}\n"));
        let table = g::gtk_text_buffer_get_tag_table(buf);
        assert_eq!(g::gtk_text_tag_table_get_size(table), 5);
        let mut weight: i32 = 0;
        glib::gobject_ffi::g_object_get(
            g::gtk_text_tag_table_lookup(table, c"diff_header".as_ptr()).cast(),
            c"weight".as_ptr(),
            &mut weight as *mut i32,
            null::<c_char>(),
        );
        assert_eq!(weight, gtk4::pango::ffi::PANGO_WEIGHT_BOLD);
        // Again: the same tags, the text replaced
        show_text(buf, Some("+x"));
        assert_eq!(g::gtk_text_tag_table_get_size(table), 5);
        assert_eq!(chars(buf), 3);
        assert_eq!(tag_of_line(buf, 0), ""); // no diff yet: plain
        show_text(buf, None);
        assert_eq!(chars(buf), 0);
        show_text(buf, Some("x"));
        show_text(buf, Some(""));
        assert_eq!(chars(buf), 0);
        glib::gobject_ffi::g_object_unref(buf.cast());
    }
}
