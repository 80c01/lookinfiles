//! frame_watch: with LOOKIN_PROFILE set, the frames of the watched window
//! are logged, the first one marked "first frame", then "startup done"; a
//! slow paint names its phase. Needs a display.

use gtk4::prelude::*;
use crate::support::display::no_display;
use crate::support::{tmp_dir, Suite};
use lookin::core::profile;
use lookin::widgets::frame_watch;
use std::cell::Cell;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite { name: "frame_watch", display: true, cases: &[("frames", frames)], ..Suite::BASE };

thread_local! {
    static SLOW: Cell<bool> = const { Cell::new(false) };
    static FRAMES: Cell<i32> = const { Cell::new(0) };
}

fn on_draw(_area: &gtk4::DrawingArea, cr: &gtk4::cairo::Context, w: i32, h: i32) {
    cr.rectangle(0.0, 0.0, w as f64, h as f64);
    let _ = cr.fill();
    if SLOW.get() {
        SLOW.set(false);
        let end = Instant::now() + Duration::from_millis(40);
        while Instant::now() < end {}
    }
}

fn rest() {
    let end = Instant::now() + Duration::from_secs(3);
    let mut quiet = Instant::now();
    let mut seen = FRAMES.get();
    while quiet.elapsed() < Duration::from_millis(200) && Instant::now() < end {
        crate::support::iterate(false);
        if FRAMES.get() != seen {
            seen = FRAMES.get();
            quiet = Instant::now();
        }
    }
}

/// The number after `key` in s (g_ascii_strtod)
fn number_after(s: &str, key: &str) -> f64 {
    let rest = &s[s.find(key).unwrap() + key.len()..];
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
    rest[..end].parse().unwrap()
}

fn frames() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("test_frame_watch_XXXXXX");
    let path = dir.join("p.log");
    profile::init_file(Some(path.as_os_str()));
    let win = gtk4::Window::new();
    let area = gtk4::DrawingArea::new();
    area.set_content_width(50);
    area.set_content_height(50);
    area.set_draw_func(on_draw);
    win.set_child(Some(&area));
    frame_watch::attach(&win);
    win.present();
    win.frame_clock().unwrap().connect_after_paint(|_| FRAMES.set(FRAMES.get() + 1));
    rest();
    assert!(FRAMES.get() > 0);
    SLOW.set(true);
    area.queue_draw();
    rest();
    let text = std::fs::read_to_string(&path).unwrap();
    // The first frame, then its mark, then the start-up over
    let first = text.find("profile: frame ");
    let mark = text.find(" first frame\n");
    let done = text.find(" startup done\n");
    assert!(first.is_some());
    assert!(mark.is_some());
    assert!(done.is_some());
    let (first, mark, done) = (first.unwrap(), mark.unwrap(), done.unwrap());
    assert!(first < mark && mark < done);
    assert!(!text[mark + 1..].contains(" first frame\n"));
    // The slow frame: paint over 25 ms, update and layout not
    let detail = text[done..].find(" slow (update ").map(|d| &text[done + d..]);
    assert!(detail.is_some());
    let detail = detail.unwrap();
    let update = number_after(detail, "update ");
    let layout = number_after(detail, "layout ");
    let paint = number_after(detail, "paint ");
    assert!(paint > 25.0);
    assert!(update < 25.0);
    assert!(layout < 25.0);
    win.destroy();
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}
