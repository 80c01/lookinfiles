//! canvas_media: what the clipboard holds, a picture saved under the note's
//! media/ folder, and dropped files (pictures copied there with their
//! extension, the others skipped, a picture named as text too, each new
//! picture called back at its place).

use crate::support::display::no_display;
use crate::support::{cstr, owned, set_contents, setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::gdk_pixbuf::ffi as px;
use lookin::canvas::canvas_media::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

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

unsafe extern "C" fn on_picture(p: *mut c_void, src: *const c_char, x: c_int, y: c_int, w: c_int, h: c_int) {
    // SAFETY: the module passes a C string
    let src = unsafe { CStr::from_ptr(src) }.to_str().unwrap();
    CALLS.with_borrow_mut(|c| c.push_str(&format!("{src} {x},{y} {w}x{h} {:p};", p)));
}

fn texture_new(w: i32, h: i32) -> *mut gdk::GdkTexture {
    // SAFETY: a new pixbuf, given to the texture
    unsafe {
        let pb = px::gdk_pixbuf_new(px::GDK_COLORSPACE_RGB, 0, 8, w, h);
        px::gdk_pixbuf_fill(pb, 0x336699ff);
        let t = gdk::gdk_texture_new_for_pixbuf(pb);
        glib::gobject_ffi::g_object_unref(pb.cast());
        t
    }
}

fn save_png(path: &Path, w: i32, h: i32) {
    let p = cstr(path.to_str().unwrap());
    // SAFETY: a new pixbuf, saved and dropped
    unsafe {
        let pb = px::gdk_pixbuf_new(px::GDK_COLORSPACE_RGB, 1, 8, w, h);
        px::gdk_pixbuf_fill(pb, 0x11223344);
        assert!(px::gdk_pixbuf_save(pb, p.as_ptr(), c"png".as_ptr(), null_mut(), null::<c_char>()) != 0);
        glib::gobject_ffi::g_object_unref(pb.cast());
    }
}

fn clipboard() {
    if no_display() {
        return;
    }
    // SAFETY: GTK started; the default display's clipboard
    unsafe {
        let clip = gdk::gdk_display_get_clipboard(gdk::gdk_display_get_default());
        assert_eq!(canvas_media_clipboard_has_picture(null_mut()), 0);
        assert_eq!(canvas_media_clipboard_has_text(null_mut()), 0);
        gdk::gdk_clipboard_set_text(clip, c"words".as_ptr());
        assert_eq!(canvas_media_clipboard_has_picture(clip), 0);
        assert_ne!(canvas_media_clipboard_has_text(clip), 0);
        let t = texture_new(4, 3);
        gdk::gdk_clipboard_set_texture(clip, t);
        assert_ne!(canvas_media_clipboard_has_picture(clip), 0);
        assert_eq!(canvas_media_clipboard_has_text(clip), 0);
        gdk::gdk_clipboard_set_content(clip, null_mut());
        assert_eq!(canvas_media_clipboard_has_picture(clip), 0);
        glib::gobject_ffi::g_object_unref(t.cast());
    }
}

fn save_texture(t: *mut gdk::GdkTexture, dir: Option<&Path>) -> Option<String> {
    let d = dir.map(|d| cstr(d.to_str().unwrap()));
    // SAFETY: NULL or a texture, NULL or a C string; the result handed over
    unsafe { owned(canvas_media_save_texture(t, d.as_ref().map_or(null(), |d| d.as_ptr()))) }
}

fn save() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("canvas-media-XXXXXX");
    let t = texture_new(5, 7);
    assert_eq!(save_texture(null_mut(), Some(&dir)), None);
    assert_eq!(save_texture(t, None), None);
    // media/ made, numbered after the highest there
    let src = save_texture(t, Some(&dir));
    assert_eq!(src.as_deref(), Some("media/0001.png"));
    let full = cstr(dir.join(src.unwrap()).to_str().unwrap());
    // SAFETY: a C string; the texture read back is dropped
    unsafe {
        let back = gdk::gdk_texture_new_from_filename(full.as_ptr(), null_mut());
        assert!(!back.is_null());
        assert_eq!(gdk::gdk_texture_get_width(back), 5);
        assert_eq!(gdk::gdk_texture_get_height(back), 7);
        glib::gobject_ffi::g_object_unref(back.cast());
    }
    assert_eq!(save_texture(t, Some(&dir)).as_deref(), Some("media/0002.png"));
    // media/ cannot be made (a file in its way): NULL
    let other = dir.join("other");
    std::fs::create_dir(&other).unwrap();
    set_contents(other.join("media"), "x");
    assert_eq!(save_texture(t, Some(&other)), None);
    // SAFETY: the case's texture
    unsafe { glib::gobject_ffi::g_object_unref(t.cast()) };
    let _ = std::fs::remove_dir_all(&dir);
}

/// A GValue holding the files of paths (a GdkFileList; unset it)
fn file_list(paths: &[&PathBuf]) -> glib::gobject_ffi::GValue {
    // SAFETY: a GValue initialized for GdkFileList, the files handed to it
    unsafe {
        let mut v: glib::gobject_ffi::GValue = std::mem::zeroed();
        glib::gobject_ffi::g_value_init(&mut v, gdk::gdk_file_list_get_type());
        let mut list: *mut glib::ffi::GSList = null_mut();
        for p in paths {
            let c = cstr(p.to_str().unwrap());
            list = glib::ffi::g_slist_append(list, gtk4::gio::ffi::g_file_new_for_path(c.as_ptr()).cast());
        }
        glib::gobject_ffi::g_value_take_boxed(&mut v, gdk::gdk_file_list_new_from_list(list).cast());
        glib::ffi::g_slist_free_full(list, Some(std::mem::transmute::<unsafe extern "C" fn(*mut glib::gobject_ffi::GObject), unsafe extern "C" fn(glib::ffi::gpointer)>(glib::gobject_ffi::g_object_unref)));
        v
    }
}

fn drop_files(v: &glib::gobject_ffi::GValue, dir: Option<&Path>, x: i32, y: i32, step: i32, cb: bool, page: *mut c_void) -> bool {
    let d = dir.map(|d| cstr(d.to_str().unwrap()));
    // SAFETY: a GValue, NULL or a C string, the callback
    unsafe {
        canvas_media_drop_files(v, d.as_ref().map_or(null(), |d| d.as_ptr()), x, y, step, if cb { Some(on_picture) } else { None }, page)
            != 0
    }
}

fn unset(v: &mut glib::gobject_ffi::GValue) {
    // SAFETY: an initialized GValue
    unsafe { glib::gobject_ffi::g_value_unset(v) };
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
    let mut v = file_list(&[&text, &a, &missing, &fake, &noext]);
    let page = 0x10 as *mut c_void;
    assert!(!drop_files(&v, None, 0, 0, 10, true, page));
    assert_eq!(calls(), "");
    // The two pictures, the second one step further; the extension kept
    // (png without one)
    assert!(drop_files(&v, Some(&note), 40, 50, 24, true, page));
    assert_eq!(calls(), "media/0001.PNG 40,50 3x2 0x10;media/0002.png 64,74 6x4 0x10;");
    let copy = note.join("media").join("0002.png");
    assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(&noext).unwrap());
    // No callback: copied all the same
    CALLS.with_borrow_mut(String::clear);
    assert!(drop_files(&v, Some(&note), 0, 0, 5, false, page));
    assert!(note.join("media").join("0004.png").exists());
    unset(&mut v);
    // Only files that are not pictures (a picture named as text is not one);
    // a value of another type
    let astxt = dir.join("shot.txt");
    save_png(&astxt, 2, 2);
    let mut v = file_list(&[&text, &astxt]);
    assert!(!drop_files(&v, Some(&note), 0, 0, 5, true, page));
    unset(&mut v);
    // A name ending with a dot: png
    let dot = dir.join("dot.");
    save_png(&dot, 2, 3);
    let mut v = file_list(&[&dot]);
    assert!(drop_files(&v, Some(&note), 1, 2, 5, true, page));
    assert_eq!(calls(), "media/0005.png 1,2 2x3 0x10;");
    CALLS.with_borrow_mut(String::clear);
    unset(&mut v);
    let a_c = cstr(a.to_str().unwrap());
    // SAFETY: a GValue of a string
    unsafe {
        let mut v: glib::gobject_ffi::GValue = std::mem::zeroed();
        glib::gobject_ffi::g_value_init(&mut v, glib::gobject_ffi::G_TYPE_STRING);
        glib::gobject_ffi::g_value_set_string(&mut v, a_c.as_ptr());
        assert!(!drop_files(&v, Some(&note), 0, 0, 5, true, page));
        unset(&mut v);
    }
    assert_eq!(calls(), "");
    let _ = std::fs::remove_dir_all(&dir);
}
