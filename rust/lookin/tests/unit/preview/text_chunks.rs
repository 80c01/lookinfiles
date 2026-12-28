//! Unit tests of text_chunks (rust/lookin/src/preview/text_chunks.rs): a
//! large file's next chunks appended as the view scrolls to its end, cut at
//! line ends, a character cut by a chunk skipped at the next one's start,
//! the file's final line break dropped, the "Load Whole File" bar updated,
//! the stop past 8 MB with its note, line numbers (from the first line
//! given) and the colour column shown again after a chunk when asked,
//! nothing once stopped or for a file that cannot be read. Waits poll.
//! Needs a display: skipped without one.

use crate::support::app::{app_new, text_view};
use crate::support::display::no_display;
use crate::support::gui::{emit, first, label_text, visible};
use crate::support::{iterate, setenv, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::{Adjustment, Orientation, ScrolledWindow, TextView, TextWindowType, Widget, Window};
use lookin::core::app_types::App;
use lookin::preview::preview_full::preview_full_wrap;
use lookin::preview::text_chunks::text_chunks_attach;
use lookin::widgets::{color_column, diff_gutter};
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

struct Fixture {
    app: App,
    win: Window,
    wrap: Widget,
    view: TextView,
    dir: String,
}

fn setup() -> Fixture {
    let app = app_new();
    let win = Window::new();
    win.set_default_size(500, 300);
    let view = text_view(app);
    let sw = ScrolledWindow::new();
    sw.set_child(Some(&view));
    // As the viewer: line numbers and the colour column dropped by any
    // change of the buffer
    diff_gutter::attach(&view, false);
    let overlay = color_column::wrap(&sw, &view);
    color_column::hide_on_change(&view);
    app.settings_update(|s| s.color_column = 80);
    let wrap = preview_full_wrap(app, overlay.upcast_ref());
    win.set_child(Some(&wrap));
    win.present();
    text_chunks_attach(app);
    let dir = tmp_dir("test-text-chunks-XXXXXX").to_str().unwrap().to_owned();
    Fixture { app, win, wrap, view, dir }
}

fn teardown(f: Fixture) {
    f.app.preview.text_chunks_stop();
    // The scroll handler stays on the adjustment: the view kept
    crate::support::app::keep(f.view.clone());
    f.win.destroy();
    let _ = std::fs::remove_dir_all(&f.dir);
}

fn write_file(f: &Fixture, name: &str, data: &[u8]) -> String {
    let path = format!("{}/{name}", f.dir);
    std::fs::write(&path, data).unwrap();
    path
}

fn all_text(f: &Fixture) -> Vec<u8> {
    crate::support::gui::buffer_text(&f.view.buffer(), true).into_bytes()
}

fn chars(f: &Fixture) -> i32 {
    f.view.buffer().char_count()
}

fn set_text(f: &Fixture, data: &[u8], len: usize) {
    f.view.buffer().set_text(std::str::from_utf8(&data[..len]).unwrap());
}

fn vadj(f: &Fixture) -> Adjustment {
    f.view.vadjustment().unwrap()
}

fn scroll_end(f: &Fixture) {
    let adj = vadj(f);
    for _ in 0..50 {
        iterate(false);
    }
    adj.set_value((adj.upper() - adj.page_size()).max(0.0));
    // Emitted even when it was there already (an empty view)
    emit(&adj, "value-changed");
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
        let u = adj.upper();
        if u != upper {
            upper = u;
            since = Instant::now();
        }
    }
    let page = adj.page_size();
    adj.set_value((adj.upper() - page - from_end * page).max(0.0));
    emit(&adj, "value-changed");
}

/// Run the loop until the buffer holds more than before (10 s at most)
fn wait_more(f: &Fixture, before: i32) -> bool {
    let cap = Instant::now() + Duration::from_secs(10);
    while chars(f) <= before && Instant::now() < cap {
        iterate(false);
        std::thread::sleep(Duration::from_millis(1));
    }
    chars(f) > before
}

/// Run the loop until the buffer holds want characters (10 s at most)
fn wait_chars(f: &Fixture, want: i32) -> bool {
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
    let bar = first(&f.wrap);
    visible(&bar).then(|| label_text(first(&bar)))
}

fn start(f: &Fixture, path: &str, offset: i64, size: i64, first_line: i32, numbers: bool) {
    f.app.preview.text_chunks_start(path.as_bytes(), offset, size, first_line, numbers);
}

fn stop(f: &Fixture) {
    f.app.preview.text_chunks_stop();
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
    f.app.preview.full_update(Some(std::path::Path::new(&path)), 65536, s.len() as i64);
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
    scroll_end(&f);
    assert!(wait_more(&f, 5));
    settle(&f);
    // The next chunk read from the NUL on, not from the first chunk's last
    // break (whole lines of "after the nul" would follow)
    let t = all_text(&f);
    assert!(t.starts_with(b"line\n"));
    assert!(!t.starts_with(b"line\nafter the nul\n"));
    assert!(chars(&f) > 5);

    // A chunk that starts with the NUL has nothing to show: the next one
    // comes without another scroll (none would be emitted: nothing grew)
    set_text(&f, b"line\n", 5);
    start(&f, &path, 5, s.len() as i64, 1, false);
    emit(&vadj(&f), "value-changed");
    assert!(wait_more(&f, 5));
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

fn gutter_width(f: &Fixture) -> i32 {
    f.view.gutter(TextWindowType::Left).unwrap().measure(Orientation::Horizontal, -1).0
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
    diff_gutter::set_line_numbers(&f.view, 99990);
    color_column::set(&f.view, 80);
    // Shown again after the chunk, from the first line given
    start(&f, &path, 65536, s.len() as i64, 99990, true);
    scroll_end(&f);
    assert!(wait_more(&f, 65536));
    assert!(diff_gutter::line_numbers(&f.view));
    assert_eq!(color_column::get(&f.view), 80);
    let wide = gutter_width(&f);
    diff_gutter::set_line_numbers(&f.view, 1);
    assert_ne!(gutter_width(&f), wide);
    // Not asked: left dropped
    set_text(&f, &s, 65536);
    diff_gutter::set_line_numbers(&f.view, 1);
    color_column::set(&f.view, 80);
    start(&f, &path, 65536, s.len() as i64, 1, false);
    scroll_end(&f);
    assert!(wait_more(&f, 65536));
    assert!(!diff_gutter::line_numbers(&f.view));
    assert_eq!(color_column::get(&f.view), 0);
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
    assert!(wait_chars(&f, s.len() as i32 - 1));
    teardown(f);
}
