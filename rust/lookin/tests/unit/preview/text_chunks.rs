//! Unit tests of text_chunks (rust/lookin/src/preview/text_chunks.rs): a
//! large file's next chunks appended as the view scrolls to its end, cut at
//! line ends, a character cut by a chunk skipped at the next one's start,
//! the file's final line break dropped, the "Load Whole File" bar updated,
//! the stop past 8 MB with its note, line numbers (from the first line
//! given) and the colour column shown again after a chunk when asked,
//! nothing once stopped or for a file that cannot be read. Waits poll.
//! Needs a display: skipped without one.

use lookin::core::app_types::app_static;
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, iterate, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_types::AppData;
use lookin::preview::preview_full::{preview_full_update, preview_full_wrap};
use lookin::preview::text_chunks::{text_chunks_attach, text_chunks_start, text_chunks_stop};
use lookin::widgets::color_column::{color_column_get, color_column_set, color_column_wrap};
use lookin::widgets::diff_gutter::{diff_gutter_attach, diff_gutter_get_line_numbers, diff_gutter_set_line_numbers};
use std::ffi::{c_int, CStr};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "text_chunks",
    display: true,
    cases: &[
        ("chunks", chunks),
        ("cut_char", cut_char),
        ("limit", limit),
        ("cuts", cuts),
        ("scroll_place", scroll_place),
        ("stopped", stopped),
        ("line_numbers", line_numbers),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

type W = *mut g::GtkWidget;

struct Fixture {
    app: *mut AppData,
    win: W,
    wrap: W,
    dir: String,
}

fn setup() -> Fixture {
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave (kept, as the C test did)
    unsafe {
        let app: *mut AppData = crate::support::app::app_new();
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 500, 300);
        (*app).text_view.set_ptr(g::gtk_text_view_new());
        (*app).buffer.set_ptr(g::gtk_text_view_get_buffer((*app).text_view.ptr().cast()));
        let sw = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(sw.cast(), (*app).text_view.ptr());
        // As the viewer: line numbers and the colour column dropped by any
        // change of the buffer
        diff_gutter_attach((*app).text_view.ptr(), 0);
        let overlay = color_column_wrap(sw, (*app).text_view.ptr());
        let view = gtk4::prelude::Cast::downcast::<gtk4::TextView>(lookin::gtk_glue::borrow_c((*app).text_view.ptr()).clone()).expect("a text view");
        lookin::widgets::color_column::hide_on_change(&view);
        (*app).settings_update(|s| s.color_column = 80);
        let wrap = lookin::gtk_glue::to_c(preview_full_wrap(app_static(app), &lookin::gtk_glue::borrow_c(overlay)));
        g::gtk_window_set_child(win.cast(), wrap);
        g::gtk_window_present(win.cast());
        text_chunks_attach(app_static(app));
        let dir = tmp_dir("test-text-chunks-XXXXXX").to_str().unwrap().to_owned();
        Fixture { app, win, wrap, dir }
    }
}

fn teardown(f: Fixture) {
    // SAFETY: the fixture's app and window
    unsafe {
        text_chunks_stop(app_static(f.app));
        // The scroll handler stays on the adjustment: the view kept
        gobject::g_object_ref((*f.app).text_view.ptr().cast());
        g::gtk_window_destroy(f.win.cast());
    }
    let _ = std::fs::remove_dir_all(&f.dir);
}

fn write_file(f: &Fixture, name: &str, data: &[u8]) -> String {
    let path = format!("{}/{name}", f.dir);
    std::fs::write(&path, data).unwrap();
    path
}

fn all_text(f: &Fixture) -> Vec<u8> {
    // SAFETY: the app's buffer; the text freed here
    unsafe {
        let b = (*f.app).buffer.ptr();
        let mut s: g::GtkTextIter = std::mem::zeroed();
        let mut e: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_bounds(b, &mut s, &mut e);
        let t = g::gtk_text_buffer_get_text(b, &s, &e, 1);
        let out = CStr::from_ptr(t).to_bytes().to_vec();
        glib::g_free(t.cast());
        out
    }
}

fn chars(f: &Fixture) -> c_int {
    // SAFETY: the app's buffer
    unsafe { g::gtk_text_buffer_get_char_count((*f.app).buffer.ptr()) }
}

fn set_text(f: &Fixture, data: &[u8], len: usize) {
    // SAFETY: the app's buffer; len bytes of data (valid UTF-8 there)
    unsafe { g::gtk_text_buffer_set_text((*f.app).buffer.ptr(), data.as_ptr().cast(), len as c_int) };
}

fn vadj(f: &Fixture) -> *mut g::GtkAdjustment {
    // SAFETY: the app's view
    unsafe { g::gtk_scrollable_get_vadjustment((*f.app).text_view.ptr().cast()) }
}

fn scroll_end(f: &Fixture) {
    let adj = vadj(f);
    for _ in 0..50 {
        iterate(false);
    }
    // SAFETY: the view's adjustment
    unsafe {
        let to = g::gtk_adjustment_get_upper(adj) - g::gtk_adjustment_get_page_size(adj);
        g::gtk_adjustment_set_value(adj, to.max(0.0));
        // Emitted even when it was there already (an empty view)
        gobject::g_signal_emit_by_name(adj.cast(), c"value-changed".as_ptr());
    }
}

/// The view scrolled so that its bottom is from_end pages above the end
fn scroll_to(f: &Fixture, from_end: f64) {
    let adj = vadj(f);
    // The lines measured: the range the same for 200 ms
    let cap = Instant::now() + Duration::from_secs(5);
    let mut upper = -1.0;
    let mut since = Instant::now();
    while since.elapsed() < Duration::from_millis(200) && Instant::now() < cap {
        iterate(false);
        std::thread::sleep(Duration::from_millis(1));
        // SAFETY: the view's adjustment
        let u = unsafe { g::gtk_adjustment_get_upper(adj) };
        if u != upper {
            upper = u;
            since = Instant::now();
        }
    }
    // SAFETY: the view's adjustment
    unsafe {
        let page = g::gtk_adjustment_get_page_size(adj);
        g::gtk_adjustment_set_value(adj, (g::gtk_adjustment_get_upper(adj) - page - from_end * page).max(0.0));
        gobject::g_signal_emit_by_name(adj.cast(), c"value-changed".as_ptr());
    }
}

/// Run the loop until the buffer holds more than before (10 s at most)
fn wait_more(f: &Fixture, before: c_int) -> bool {
    let cap = Instant::now() + Duration::from_secs(10);
    while chars(f) <= before && Instant::now() < cap {
        iterate(false);
        std::thread::sleep(Duration::from_millis(1));
    }
    chars(f) > before
}

/// Run the loop until the buffer holds want characters (10 s at most)
fn wait_chars(f: &Fixture, want: c_int) -> bool {
    let cap = Instant::now() + Duration::from_secs(10);
    while chars(f) != want && Instant::now() < cap {
        iterate(false);
        std::thread::sleep(Duration::from_millis(1));
    }
    chars(f) == want
}

/// The loop run while the buffer keeps its length for 300 ms (to see that
/// nothing comes)
fn settle(f: &Fixture) {
    let mut last = chars(f);
    let mut since = Instant::now();
    while since.elapsed() < Duration::from_millis(300) {
        iterate(false);
        std::thread::sleep(Duration::from_millis(1));
        let now = chars(f);
        if now != last {
            last = now;
            since = Instant::now();
        }
    }
}

fn bar_text(f: &Fixture) -> Option<String> {
    // SAFETY: the wrap's bar and its label
    unsafe {
        let bar = g::gtk_widget_get_first_child(f.wrap);
        if g::gtk_widget_get_visible(bar) != 0 {
            borrowed(g::gtk_label_get_text(g::gtk_widget_get_first_child(bar).cast())).map(str::to_owned)
        } else {
            None
        }
    }
}

fn start(f: &Fixture, path: &str, offset: i64, size: i64, first_line: c_int, numbers: bool) {
    let p = cstr(path);
    // SAFETY: the app; a C string
    unsafe { text_chunks_start(app_static(f.app), p.as_ptr(), offset, size, first_line, numbers as c_int) };
}

fn stop(f: &Fixture) {
    text_chunks_stop(app_static(f.app));
}

fn chunks() {
    if no_display() {
        return;
    }
    let f = setup();
    // 3 chunks and a bit, in lines of 17 bytes, a two-byte character across
    // the first chunk's end (in a line the next chunk starts with)
    let mut s = Vec::new();
    let mut n = 0u32;
    while s.len() < 3 * 65536 + 5000 {
        s.extend_from_slice(format!("line {n:08} ok\n").as_bytes());
        n += 1;
    }
    let cut = 2 * 65536 - 1;
    s[cut] = 0xc3;
    s[cut + 1] = 0xa9;
    let path = write_file(&f, "big.txt", &s);
    // The first 64 KB shown, as the viewer does
    set_text(&f, &s, 65536);
    preview_full_update(app_static(f.app), Some(std::path::Path::new(&path)), 65536, s.len() as i64);
    start(&f, &path, 65536, s.len() as i64, 1, false);
    // Each scroll to the end: one chunk more
    scroll_end(&f);
    assert!(wait_more(&f, 65536));
    settle(&f);
    let t = all_text(&f);
    let len1 = t.len();
    // Cut at the last line end of the chunk
    assert_eq!(t[len1 - 1], b'\n');
    assert!(len1 <= 2 * 65536);
    assert!(len1 > 2 * 65536 - 32);
    assert!(bar_text(&f).unwrap().starts_with("Partial preview: "));
    let mut i = 0;
    while i < 10 && bar_text(&f).is_some() {
        let before = chars(&f);
        scroll_end(&f);
        assert!(wait_more(&f, before));
        i += 1;
    }
    // Nothing more once whole
    let whole = chars(&f);
    scroll_end(&f);
    settle(&f);
    assert_eq!(chars(&f), whole);
    let t = all_text(&f);
    // The whole file, its final line break dropped, the é kept whole
    assert_eq!(t.len(), s.len() - 1);
    assert!(t[..] == s[..s.len() - 1]);
    assert_eq!(bar_text(&f), None);
    teardown(f);
}

fn cut_char() {
    if no_display() {
        return;
    }
    let f = setup();
    // The first chunk ends inside a 3-byte character (one long line, no
    // break to cut at): the next one skips its rest
    let mut s = vec![b'a'; 65536 - 1];
    s.extend_from_slice("€".as_bytes()); // bytes 65535..65537
    s.extend_from_slice(&[b'b'; 100]);
    let path = write_file(&f, "cut.txt", &s);
    set_text(&f, b"", 0);
    start(&f, &path, 0, s.len() as i64, 1, false);
    scroll_end(&f);
    assert!(wait_more(&f, 0));
    let first = chars(&f);
    scroll_end(&f);
    assert!(wait_more(&f, first));
    // The b only: never the two continuation bytes
    assert_eq!(chars(&f), first + 100);
    assert!(all_text(&f).ends_with(b"bbbb"));
    // The whole file read: its bar hidden
    assert_eq!(bar_text(&f), None);

    // A 4-byte character cut after its first byte: its three other bytes skipped
    let mut s = vec![b'a'; 65536 - 1];
    s.extend_from_slice(b"\xf0\x9f\x98\x80");
    s.extend_from_slice(&[b'b'; 100]);
    let path = write_file(&f, "cut4.txt", &s);
    set_text(&f, b"", 0);
    start(&f, &path, 0, s.len() as i64, 1, false);
    scroll_end(&f);
    assert!(wait_more(&f, 0));
    let first = chars(&f);
    scroll_end(&f);
    assert!(wait_more(&f, first));
    assert_eq!(chars(&f), first + 100);
    teardown(f);
}

fn cuts() {
    if no_display() {
        return;
    }
    let f = setup();
    // A last chunk shorter than 64 KB: whole, even after its last break
    let mut s = Vec::new();
    while s.len() < 65536 + 1000 {
        s.extend_from_slice(b"0123456789abcde\n");
    }
    s.extend_from_slice(b"no break at the end");
    let path = write_file(&f, "tail.txt", &s);
    set_text(&f, &s, 65536);
    start(&f, &path, 65536, s.len() as i64, 1, false);
    scroll_end(&f);
    assert!(wait_more(&f, 65536));
    settle(&f);
    assert!(all_text(&f).ends_with(b"\nno break at the end"));
    assert_eq!(bar_text(&f), None);

    // A NUL byte in a full chunk: cut at the last break before it (where
    // the C's search stopped)
    let mut s = b"line\n".to_vec();
    s.push(0);
    while s.len() < 3 * 65536 {
        s.extend_from_slice(b"after the nul\n");
    }
    let path = write_file(&f, "nul.txt", &s);
    set_text(&f, b"", 0);
    start(&f, &path, 0, s.len() as i64, 1, false);
    scroll_end(&f);
    assert!(wait_more(&f, 0));
    settle(&f);
    assert_eq!(chars(&f), 5);
    scroll_end(&f);
    assert!(wait_more(&f, 5));
    settle(&f);
    // The next chunk read from the NUL on, not from the first chunk's last
    // break (whole lines of "after the nul" would follow)
    let t = all_text(&f);
    assert!(t.starts_with(b"line\n"));
    assert!(!t.starts_with(b"line\nafter the nul\n"));
    assert!(chars(&f) > 5);
    teardown(f);
}

fn scroll_place() {
    if no_display() {
        return;
    }
    let f = setup();
    let mut s = Vec::new();
    while s.len() < 200000 {
        s.extend_from_slice(b"0123456789\n");
    }
    let path = write_file(&f, "p.txt", &s);
    set_text(&f, &s, 65536);
    start(&f, &path, 65536, s.len() as i64, 1, false);
    // More than a page above the end: nothing
    scroll_to(&f, 3.0);
    settle(&f);
    assert_eq!(chars(&f), 65536);
    // Less than a page above it: the next chunk
    scroll_to(&f, 0.5);
    assert!(wait_more(&f, 65536));
    teardown(f);
}

fn limit() {
    if no_display() {
        return;
    }
    let f = setup();
    // Past 8 MB: the note, then nothing more
    let size = 8 * 1024 * 1024 + 300000;
    let data: Vec<u8> = (0..size).map(|i| if i % 64 == 63 { b'\n' } else { b'x' }).collect();
    let path = write_file(&f, "huge.txt", &data);
    set_text(&f, &data, 65536);
    start(&f, &path, 8 * 1024 * 1024 - 65536, size as i64, 1, false);
    scroll_end(&f);
    assert!(wait_more(&f, 65536));
    settle(&f);
    let t = String::from_utf8(all_text(&f)).unwrap();
    assert!(t.contains("[ Showing the first 8.4\u{a0}MB: the preview stops here;"));
    let n = chars(&f);
    scroll_end(&f);
    settle(&f);
    assert_eq!(chars(&f), n);
    teardown(f);
}

fn gutter_width(f: &Fixture) -> c_int {
    // SAFETY: the app's view and its gutter
    unsafe {
        let gutter = g::gtk_text_view_get_gutter((*f.app).text_view.ptr().cast(), g::GTK_TEXT_WINDOW_LEFT);
        let mut w = -1;
        g::gtk_widget_measure(gutter, g::GTK_ORIENTATION_HORIZONTAL, -1, &mut w, std::ptr::null_mut(),
                              std::ptr::null_mut(), std::ptr::null_mut());
        w
    }
}

fn view(f: &Fixture) -> W {
    // SAFETY: the app
    unsafe { (*f.app).text_view.ptr() }
}

fn line_numbers() {
    if no_display() {
        return;
    }
    let f = setup();
    let mut s = Vec::new();
    while s.len() < 70000 {
        s.extend_from_slice(b"0123456789\n");
    }
    let path = write_file(&f, "n.txt", &s);
    set_text(&f, &s, 65536);
    // SAFETY: the app's view
    unsafe {
        diff_gutter_set_line_numbers(view(&f), 99990);
        color_column_set(view(&f), 80);
    }
    // Shown again after the chunk, from the first line given
    start(&f, &path, 65536, s.len() as i64, 99990, true);
    scroll_end(&f);
    assert!(wait_more(&f, 65536));
    // SAFETY: the app's view
    unsafe {
        assert!(diff_gutter_get_line_numbers(view(&f)) != 0);
        assert_eq!(color_column_get(view(&f)), 80);
    }
    let wide = gutter_width(&f);
    // SAFETY: the app's view
    unsafe { diff_gutter_set_line_numbers(view(&f), 1) };
    assert_ne!(gutter_width(&f), wide);
    // Not asked: left dropped
    set_text(&f, &s, 65536);
    // SAFETY: the app's view
    unsafe {
        diff_gutter_set_line_numbers(view(&f), 1);
        color_column_set(view(&f), 80);
    }
    start(&f, &path, 65536, s.len() as i64, 1, false);
    scroll_end(&f);
    assert!(wait_more(&f, 65536));
    // SAFETY: the app's view
    unsafe {
        assert_eq!(diff_gutter_get_line_numbers(view(&f)), 0);
        assert_eq!(color_column_get(view(&f)), 0);
    }
    teardown(f);
}

fn stopped() {
    if no_display() {
        return;
    }
    let f = setup();
    let mut s = Vec::new();
    while s.len() < 70000 {
        s.extend_from_slice(b"0123456789\n");
    }
    let len = s.len() as i64;
    let path = write_file(&f, "s.txt", &s);
    set_text(&f, &s, 65536);
    let shown = chars(&f);
    // Stopped: nothing
    start(&f, &path, 65536, len, 1, false);
    stop(&f);
    scroll_end(&f);
    settle(&f);
    assert_eq!(chars(&f), shown);
    // Stopped while it reads: dropped
    start(&f, &path, 65536, len, 1, false);
    scroll_end(&f);
    stop(&f);
    settle(&f);
    assert_eq!(chars(&f), shown);
    // Stopped while it reads, started again at once from an earlier
    // offset: the chunk read before never comes
    start(&f, &path, 65536, len, 1, false);
    scroll_end(&f);
    stop(&f);
    set_text(&f, &s, 60000);
    start(&f, &path, 60000, len, 1, false);
    scroll_end(&f);
    assert!(wait_more(&f, 60000));
    settle(&f);
    let t = all_text(&f);
    assert_eq!(t.len(), s.len() - 1);
    assert!(t[..] == s[..s.len() - 1]);
    set_text(&f, &s, 65536);
    // Whole already: nothing
    start(&f, &path, len, len, 1, false);
    scroll_end(&f);
    settle(&f);
    assert_eq!(chars(&f), shown);
    // Gone: nothing, and no more tries
    let gone = format!("{}/gone.txt", f.dir);
    start(&f, &gone, 10, 100000, 1, false);
    scroll_end(&f);
    settle(&f);
    assert_eq!(chars(&f), shown);
    // Whole when started, then grown: nothing more
    let grown = format!("{}/grown.txt", f.dir);
    std::fs::write(&grown, "small\n").unwrap();
    start(&f, &grown, 6, 6, 1, false);
    std::fs::write(&grown, "small\nand more now\n").unwrap();
    scroll_end(&f);
    settle(&f);
    assert_eq!(chars(&f), shown);
    // Shortened under it: nothing read, and nothing once it grows again
    start(&f, &grown, 30, 100000, 1, false);
    scroll_end(&f);
    settle(&f);
    let mut big = Vec::new();
    while big.len() < 100000 {
        big.extend_from_slice(b"grown again\n");
    }
    std::fs::write(&grown, &big).unwrap();
    scroll_end(&f);
    settle(&f);
    assert_eq!(chars(&f), shown);
    let _ = std::fs::remove_file(&grown);
    // Read again from where it was: the rest appended
    start(&f, &path, 65536, len, 1, false);
    scroll_end(&f);
    assert!(wait_chars(&f, s.len() as c_int - 1));
    teardown(f);
}
