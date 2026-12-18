//! vt_screen: terminal screen model.

use crate::support::{borrowed, owned, Suite};
use lookin::terminal::vt_screen::{
    vt_screen_cols, vt_screen_cursor, vt_screen_feed, vt_screen_free, vt_screen_line, vt_screen_line_wrapped, vt_screen_modes, vt_screen_new,
    vt_screen_resize, vt_screen_rows, vt_screen_scrollback, vt_screen_scrolled, vt_screen_take_reply, vt_screen_text, vt_screen_title, VtScreen,
};
use std::ffi::{c_int, c_uint};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "vt_screen",
    display: false,
    cases: &[
        ("text_and_newlines", text_and_newlines),
        ("wrap_and_scrollback", wrap_and_scrollback),
        ("pending_wrap", pending_wrap),
        ("cursor_moves_and_erase", cursor_moves_and_erase),
        ("insert_delete_chars", insert_delete_chars),
        ("sgr_colors", sgr_colors),
        ("scroll_region", scroll_region),
        ("insert_delete_lines", insert_delete_lines),
        ("alternate_screen", alternate_screen),
        ("modes", modes),
        ("title", title),
        ("replies", replies),
        ("utf8_split_and_wide", utf8_split_and_wide),
        ("line_drawing_charset", line_drawing_charset),
        ("tabs_and_backspace", tabs_and_backspace),
        ("resize", resize),
        ("scrollback_limit", scrollback_limit),
        ("unknown_sequences_ignored", unknown_sequences_ignored),
    ],
    ..Suite::BASE
};

// src/terminal/vt_screen.h
const VT_COLOR_DEFAULT: u32 = 0;
const fn vt_color_indexed(i: u32) -> u32 {
    0x01000000 | i
}
const fn vt_color_rgb(r: u32, g: u32, b: u32) -> u32 {
    0x02000000 | (r << 16) | (g << 8) | b
}
const VT_ATTR_BOLD: u16 = 1 << 0;
const VT_ATTR_INVERSE: u16 = 1 << 5;
const VT_ATTR_WIDE_TAIL: u16 = 1 << 8;
const VT_MODE_APP_CURSOR: c_uint = 1 << 0;
const VT_MODE_BRACKETED_PASTE: c_uint = 1 << 1;
const VT_MODE_ALT_SCREEN: c_uint = 1 << 2;
const VT_MODE_CURSOR_HIDDEN: c_uint = 1 << 3;
const VT_MODE_FOCUS_EVENTS: c_uint = 1 << 4;
const VT_CHANGE_TITLE: c_uint = 1 << 0;

/// VtCell of src/terminal/vt_screen.h (the Rust keeps its fields private)
#[repr(C)]
struct VtCell {
    ch: u32, // 0: blank
    fg: u32,
    bg: u32,
    attrs: u16,
}

/// A screen, freed with it
struct Screen(*mut VtScreen);

impl Drop for Screen {
    fn drop(&mut self) {
        // SAFETY: a screen of vt_screen_new(), freed once
        unsafe { vt_screen_free(self.0) };
    }
}

fn new(cols: c_int, rows: c_int, scrollback: c_int) -> Screen {
    Screen(vt_screen_new(cols, rows, scrollback))
}

fn feed_bytes(s: &Screen, data: &[u8]) -> c_uint {
    // SAFETY: a live screen; len bytes
    unsafe { vt_screen_feed(s.0, data.as_ptr().cast(), data.len()) }
}

fn feed(s: &Screen, text: &str) {
    feed_bytes(s, text.as_bytes());
}

fn text(s: &Screen, row0: c_int, col0: c_int, row1: c_int, col1: c_int) -> String {
    // SAFETY: a live screen; the text handed over
    unsafe { owned(vt_screen_text(s.0, row0, col0, row1, col1)) }.unwrap()
}

fn cols(s: &Screen) -> c_int {
    // SAFETY: a live screen
    unsafe { vt_screen_cols(s.0) }
}

/// Row of the screen as text (trailing blanks dropped)
fn row_text(s: &Screen, row: c_int) -> String {
    text(s, row, 0, row, cols(s))
}

fn assert_row(s: &Screen, row: c_int, expected: &str) {
    assert_eq!(row_text(s, row), expected, "row {row}");
}

fn assert_cursor(s: &Screen, row: c_int, col: c_int) {
    let (mut r, mut c) = (0, 0);
    // SAFETY: a live screen; outputs of ours
    unsafe { vt_screen_cursor(s.0, &mut r, &mut c) };
    assert_eq!(r, row);
    assert_eq!(c, col);
}

/// The cells of a row (None: no such row)
fn line(s: &Screen, row: c_int) -> Option<&[VtCell]> {
    let mut len = 0;
    // SAFETY: a live screen; the cells it keeps, of the header's layout
    unsafe {
        let p = vt_screen_line(s.0, row, &mut len) as *const VtCell;
        (!p.is_null()).then(|| std::slice::from_raw_parts(p, len as usize))
    }
}

fn scrollback(s: &Screen) -> c_int {
    // SAFETY: a live screen
    unsafe { vt_screen_scrollback(s.0) }
}

fn modes_of(s: &Screen) -> c_uint {
    // SAFETY: a live screen
    unsafe { vt_screen_modes(s.0) }
}

fn title_of(s: &Screen) -> Option<String> {
    // SAFETY: a live screen; its title copied
    unsafe { borrowed(vt_screen_title(s.0)) }.map(str::to_string)
}

fn text_and_newlines() {
    let s = new(20, 5, 100);
    feed(&s, "hello\r\nworld");
    assert_row(&s, 0, "hello");
    assert_row(&s, 1, "world");
    assert_cursor(&s, 1, 5);
    feed(&s, "\rW");
    assert_row(&s, 1, "World");
}

fn wrap_and_scrollback() {
    let s = new(4, 2, 100);
    feed(&s, "abcdef");
    assert_row(&s, 0, "abcd");
    assert_row(&s, 1, "ef");
    // SAFETY: a live screen
    assert!(unsafe { vt_screen_line_wrapped(s.0, 0) } != 0);
    assert_eq!(text(&s, 0, 0, 1, 4), "abcdef");
    feed(&s, "\r\nxy");
    assert_eq!(scrollback(&s), 1);
    // SAFETY: a live screen
    assert_eq!(unsafe { vt_screen_scrolled(s.0) }, 1);
    assert_row(&s, -1, "abcd");
    assert_row(&s, 0, "ef");
    assert_row(&s, 1, "xy");
}

fn pending_wrap() {
    // The last column keeps the cursor there until the next character
    let s = new(3, 2, 0);
    feed(&s, "abc");
    assert_cursor(&s, 0, 2);
    feed(&s, "\r\n");
    assert_cursor(&s, 1, 0);
    assert_row(&s, 1, "");
}

fn cursor_moves_and_erase() {
    let s = new(10, 3, 0);
    feed(&s, "0123456789\x1b[2;3Hxy");
    assert_row(&s, 1, "  xy");
    feed(&s, "\x1b[1;5H\x1b[K");
    assert_row(&s, 0, "0123");
    feed(&s, "\x1b[1;2H\x1b[1K");
    assert_row(&s, 0, "  23");
    feed(&s, "\x1b[2J");
    assert_row(&s, 0, "");
    assert_row(&s, 1, "");
    feed(&s, "\x1b[3;10H\x1b[2D\x1b[Aq");
    assert_row(&s, 1, "       q");
}

fn insert_delete_chars() {
    let s = new(10, 2, 0);
    feed(&s, "abcdef\x1b[1;3H\x1b[2@");
    assert_row(&s, 0, "ab  cdef");
    feed(&s, "\x1b[3P");
    assert_row(&s, 0, "abdef");
    feed(&s, "\x1b[2X");
    assert_row(&s, 0, "ab  f");
}

fn sgr_colors() {
    let s = new(10, 2, 0);
    feed(&s, "\x1b[1;31ma\x1b[38;5;200mb\x1b[48;2;1;2;3mc\x1b[0md");
    let cells = line(&s, 0).unwrap();
    assert_eq!(cells[0].fg, vt_color_indexed(1));
    assert!(cells[0].attrs & VT_ATTR_BOLD != 0);
    assert_eq!(cells[1].fg, vt_color_indexed(200));
    assert_eq!(cells[2].bg, vt_color_rgb(1, 2, 3));
    assert_eq!(cells[3].fg, VT_COLOR_DEFAULT);
    assert_eq!(cells[3].attrs, 0);
    feed(&s, "\x1b[94m\x1b[7mx");
    let cells = line(&s, 0).unwrap();
    assert_eq!(cells[4].fg, vt_color_indexed(12));
    assert!(cells[4].attrs & VT_ATTR_INVERSE != 0);
}

fn scroll_region() {
    let s = new(5, 4, 100);
    feed(&s, "a\r\nb\r\nc\r\nd");
    feed(&s, "\x1b[2;3r\x1b[3;1H\n");
    assert_row(&s, 0, "a");
    assert_row(&s, 1, "c");
    assert_row(&s, 2, "");
    assert_row(&s, 3, "d");
    assert_eq!(scrollback(&s), 0); // not the full screen
    feed(&s, "\x1b[2;1H\x1bM");
    assert_row(&s, 1, "");
    assert_row(&s, 2, "c");
}

fn insert_delete_lines() {
    let s = new(5, 3, 100);
    feed(&s, "a\r\nb\r\nc\x1b[1;1H\x1b[L");
    assert_row(&s, 0, "");
    assert_row(&s, 1, "a");
    assert_row(&s, 2, "b");
    feed(&s, "\x1b[2M");
    assert_row(&s, 0, "b");
    assert_row(&s, 1, "");
    assert_eq!(scrollback(&s), 0);
}

fn alternate_screen() {
    let s = new(10, 3, 100);
    feed(&s, "shell\x1b[?1049h");
    assert!(modes_of(&s) & VT_MODE_ALT_SCREEN != 0);
    assert_row(&s, 0, "");
    feed(&s, "\x1b[Hvim");
    assert_row(&s, 0, "vim");
    feed(&s, "\x1b[?1049l");
    assert!(modes_of(&s) & VT_MODE_ALT_SCREEN == 0);
    assert_row(&s, 0, "shell");
    assert_cursor(&s, 0, 5);
}

fn modes() {
    let s = new(10, 3, 0);
    feed(&s, "\x1b[?1h\x1b[?2004h\x1b[?25l");
    let m = modes_of(&s);
    assert!(m & VT_MODE_APP_CURSOR != 0);
    assert!(m & VT_MODE_BRACKETED_PASTE != 0);
    assert!(m & VT_MODE_CURSOR_HIDDEN != 0);
    feed(&s, "\x1b[?1l\x1b[?25h");
    let m = modes_of(&s);
    assert!(m & VT_MODE_APP_CURSOR == 0);
    assert!(m & VT_MODE_CURSOR_HIDDEN == 0);
}

fn title() {
    let s = new(10, 3, 0);
    let changes = feed_bytes(&s, &b"\x1b]0;my title\x07x"[..14]);
    assert!(changes & VT_CHANGE_TITLE != 0);
    assert_eq!(title_of(&s).as_deref(), Some("my title"));
    feed(&s, "\x1b]2;other\x1b\\");
    assert_eq!(title_of(&s).as_deref(), Some("other"));
    assert_row(&s, 0, "x");
    assert!(feed_bytes(&s, &b"\x1b]2;other\x07"[..10]) & VT_CHANGE_TITLE == 0);
}

fn replies() {
    let s = new(10, 5, 0);
    feed(&s, "\x1b[3;4H\x1b[6n");
    let mut len = 0usize;
    // SAFETY: a live screen; the reply handed over
    let reply = unsafe { owned(vt_screen_take_reply(s.0, &mut len)) };
    assert_eq!(reply.as_deref(), Some("\x1b[3;4R"));
    assert_eq!(len, 6);
    // SAFETY: as above
    assert!(unsafe { owned(vt_screen_take_reply(s.0, null_mut())) }.is_none());
    feed(&s, "\x1b[c");
    // SAFETY: as above
    let reply = unsafe { owned(vt_screen_take_reply(s.0, null_mut())) };
    assert!(reply.as_ref().unwrap().starts_with("\x1b[?"));
}

fn utf8_split_and_wide() {
    let s = new(10, 2, 0);
    let e = "\u{e9}".as_bytes(); // é
    feed_bytes(&s, &e[..1]);
    feed_bytes(&s, &e[1..2]);
    feed(&s, "\u{65e5}x"); // 日 (double width) then x
    assert_row(&s, 0, "\u{e9}\u{65e5}x");
    let cells = line(&s, 0).unwrap();
    assert_eq!(cells[1].ch, 0x65e5);
    assert!(cells[2].attrs & VT_ATTR_WIDE_TAIL != 0);
    assert_eq!(cells[3].ch, 'x' as u32);
    assert_cursor(&s, 0, 4);
}

fn line_drawing_charset() {
    let s = new(10, 2, 0);
    feed(&s, "\x1b(0lqk\x1b(Bq");
    assert_row(&s, 0, "\u{250c}\u{2500}\u{2510}q");
}

fn tabs_and_backspace() {
    let s = new(20, 2, 0);
    feed(&s, "a\tb\x08c");
    assert_row(&s, 0, "a       c");
}

fn resize() {
    let s = new(10, 4, 100);
    feed(&s, "1\r\n2\r\n3\r\n4");
    // SAFETY: a live screen
    unsafe { vt_screen_resize(s.0, 5, 2) };
    // SAFETY: a live screen
    assert_eq!(unsafe { vt_screen_rows(s.0) }, 2);
    assert_row(&s, 0, "3");
    assert_row(&s, 1, "4");
    assert_cursor(&s, 1, 1);
    assert_eq!(scrollback(&s), 2);
    // SAFETY: a live screen
    unsafe { vt_screen_resize(s.0, 5, 4) };
    assert_row(&s, 0, "1");
    assert_row(&s, 3, "4");
    assert_cursor(&s, 3, 1);
    assert_eq!(scrollback(&s), 0);
}

fn scrollback_limit() {
    let s = new(5, 1, 3);
    feed(&s, "a\r\nb\r\nc\r\nd\r\ne");
    assert_eq!(scrollback(&s), 3);
    assert_row(&s, -3, "b");
    assert_row(&s, -1, "d");
    assert_row(&s, 0, "e");
    // SAFETY: a live screen; NULL len allowed
    assert!(unsafe { vt_screen_line(s.0, -4, null_mut()) }.is_null());
    feed(&s, "\x1b[3J");
    assert_eq!(scrollback(&s), 0);
}

fn unknown_sequences_ignored() {
    let s = new(10, 2, 0);
    feed(&s, "\x1b[?9001h\x1b[?1004h\x1bP1$r\x1b\\\x1b[2 qok\x1b[>4;1m");
    assert_row(&s, 0, "ok");
    assert!(modes_of(&s) & VT_MODE_FOCUS_EVENTS != 0);
}
