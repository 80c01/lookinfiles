//! canvas_media: what the clipboard holds, a picture saved under the note's
//! media/ folder, and dropped files (pictures copied there with their
//! extension, the others skipped, a picture named as text too, each new
//! picture called back at its place).

use crate::support::display::no_display;
use crate::support::gui::{file_list, pixbuf};
use crate::support::{set_contents, setenv, tmp_dir, Suite};
use gtk4::gdk::prelude::*;
use gtk4::gdk::{ContentProvider, Display, Texture};
use gtk4::glib::Value;
use lookin::canvas::canvas_media::*;
use std::cell::RefCell;
use std::path::Path;

pub const SUITE: Suite = Suite {
    name: "canvas_media",
    display: true,
    cases: &[("clipboard", clipboard), ("save", save), ("drop", drop_)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn calls() -> String {
    CALLS.with_borrow(String::clone)
}

fn on_picture(src: &str, x: i32, y: i32, w: i32, h: i32) {
    CALLS.with_borrow_mut(|c| c.push_str(&format!("{src} {x},{y} {w}x{h};")));
}

fn texture_new(w: i32, h: i32) -> Texture {
    Texture::for_pixbuf(&pixbuf(w, h, false, 0x336699ff))
}

fn save_png(path: &Path, w: i32, h: i32) {
    pixbuf(w, h, true, 0x11223344).savev(path, "png", &[]).expect("saved");
}

fn clipboard() {
    if no_display() {
        return;
    }
    let clip = &Display::default().unwrap().clipboard();
    let has = |clip| (canvas_media_clipboard_has_picture(clip), canvas_media_clipboard_has_text(clip));
    assert_eq!(has(None), (false, false));
    clip.set_text("words");
    assert_eq!(has(Some(clip)), (false, true));
    clip.set_texture(&texture_new(4, 3));
    assert_eq!(has(Some(clip)), (true, false));
    clip.set_content(None::<&ContentProvider>).unwrap();
    assert!(!canvas_media_clipboard_has_picture(Some(clip)));
}

fn save() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("canvas-media-XXXXXX");
    let t = texture_new(5, 7);
    let t = Some(&t);
    assert_eq!(canvas_media_save_texture(None, Some(&dir)), None);
    assert_eq!(canvas_media_save_texture(t, None), None);
    // media/ made, numbered after the highest there
    let src = canvas_media_save_texture(t, Some(&dir));
    assert_eq!(src.as_deref(), Some("media/0001.png"));
    let back = Texture::from_filename(dir.join(src.unwrap())).expect("a picture");
    assert_eq!((back.width(), back.height()), (5, 7));
    assert_eq!(canvas_media_save_texture(t, Some(&dir)).as_deref(), Some("media/0002.png"));
    // media/ cannot be made (a file in its way): NULL
    let other = dir.join("other");
    std::fs::create_dir(&other).unwrap();
    set_contents(other.join("media"), "x");
    assert_eq!(canvas_media_save_texture(t, Some(&other)), None);
    let _ = std::fs::remove_dir_all(&dir);
}

fn drop_files(v: &Value, dir: Option<&Path>, x: i32, y: i32, step: i32, cb: bool) -> bool {
    canvas_media_drop_files(v, dir, x, y, step, if cb { Some(&on_picture) } else { None })
}

fn drop_() {
    if no_display() {
        return;
    }
    CALLS.with_borrow_mut(String::clear);
    let dir = tmp_dir("canvas-media-XXXXXX");
    let note = dir.join("note");
    std::fs::create_dir(&note).unwrap();
    let a = dir.join("a.PNG");
    let text = dir.join("t.txt");
    let fake = dir.join("fake.png");
    let noext = dir.join("plain");
    let missing = dir.join("missing.png");
    save_png(&a, 3, 2);
    save_png(&noext, 6, 4);
    set_contents(&text, "text");
    std::fs::write(&fake, b"\x89PNG broken").unwrap();
    let v = file_list(&[&text, &a, &missing, &fake, &noext]);
    assert!(!drop_files(&v, None, 0, 0, 10, true));
    assert_eq!(calls(), "");
    // The two pictures, the second one step further; the extension kept
    // (png without one)
    assert!(drop_files(&v, Some(&note), 40, 50, 24, true));
    assert_eq!(calls(), "media/0001.PNG 40,50 3x2;media/0002.png 64,74 6x4;");
    let copy = note.join("media").join("0002.png");
    assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(&noext).unwrap());
    // No callback: copied all the same
    CALLS.with_borrow_mut(String::clear);
    assert!(drop_files(&v, Some(&note), 0, 0, 5, false));
    assert!(note.join("media").join("0004.png").exists());
    // Only files that are not pictures (a picture named as text is not one);
    // a value of another type
    let astxt = dir.join("shot.txt");
    save_png(&astxt, 2, 2);
    let v = file_list(&[&text, &astxt]);
    assert!(!drop_files(&v, Some(&note), 0, 0, 5, true));
    // A name ending with a dot: png
    let dot = dir.join("dot.");
    save_png(&dot, 2, 3);
    let v = file_list(&[&dot]);
    assert!(drop_files(&v, Some(&note), 1, 2, 5, true));
    assert_eq!(calls(), "media/0005.png 1,2 2x3;");
    CALLS.with_borrow_mut(String::clear);
    assert!(!drop_files(&a.to_str().unwrap().to_value(), Some(&note), 0, 0, 5, true));
    assert_eq!(calls(), "");
    let _ = std::fs::remove_dir_all(&dir);
}
