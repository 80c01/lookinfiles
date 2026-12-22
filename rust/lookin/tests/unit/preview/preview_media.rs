//! Unit tests of preview_media (rust/lookin/src/preview/preview_media.rs):
//! audio stops the video and plays its file, video stops the audio and
//! plays its file, a PDF or an image shows the text page and stops both
//! players; an image is decoded into the buffer and its neighbours in the
//! explorer are decoded ahead; leaving the players shows the text page and
//! stops both. The PDF preview is the real one, on a missing file: the text
//! page shown when it starts, its message in the buffer (cannot open it, or
//! no poppler) after. The players are seen on their streams (the file they
//! hold), the neighbours decoded ahead on the named pipes they open. Waits
//! poll. Needs a display: skipped without one.

use lookin::core::app_types::app_static;
use crate::support::display::no_display;
use crate::support::media_test_files::media_test_init;
use crate::support::{borrowed, cstr, iterate, owned, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::gdk_pixbuf::ffi as px;
use gtk4::gio::ffi as gio;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_types::AppData;
use lookin::explorer::explorer_row::{explorer_row_append, ExplorerRow};
use lookin::explorer::explorer_tree::{explorer_tree_get_root, explorer_tree_new, explorer_tree_select};
use lookin::media::audio::{audio_preview_free, audio_preview_init};
use lookin::media::video::{video_preview_free, video_preview_init};
use lookin::preview::preview_media::{preview_media_leave_players, preview_media_show};
use lookin::preview::preview_state::preview_state_free;
use std::collections::HashSet;
use std::ffi::c_int;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "preview_media",
    display: true,
    cases: &[("players", players), ("image", image)],
    ..Suite::BASE
};

use lookin::core::file_types::{FILE_KIND_AUDIO, FILE_KIND_IMAGE, FILE_KIND_PDF, FILE_KIND_VIDEO};

type W = *mut g::GtkWidget;

fn page(app: *mut AppData) -> String {
    // SAFETY: the app and its stack
    unsafe {
        if (*app).preview_stack.ptr().is_null() {
            "-".to_owned()
        } else {
            borrowed(g::gtk_stack_get_visible_child_name((*app).preview_stack.ptr().cast())).unwrap_or("(null)").to_owned()
        }
    }
}

struct Fixture {
    app: *mut AppData,
    win: W,
}

fn find_named(root: W, name: &str) -> W {
    if root.is_null() {
        return null_mut();
    }
    // SAFETY: a live widget and its children
    unsafe {
        if borrowed(g::gtk_widget_get_name(root)) == Some(name) {
            return root;
        }
        let mut c = g::gtk_widget_get_first_child(root);
        while !c.is_null() {
            let f = find_named(c, name);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

/// The file a player's stream holds ("-": none)
fn playing_file(f: &Fixture, video: bool) -> String {
    // SAFETY: the app's stack and its players
    unsafe {
        let w = find_named((*f.app).preview_stack.ptr(), if video { "video-player" } else { "audio-controls" });
        let st = if video {
            g::gtk_video_get_media_stream(w.cast())
        } else {
            g::gtk_media_controls_get_media_stream(w.cast())
        };
        let file = if st.is_null() { null_mut() } else { g::gtk_media_file_get_file(st.cast()) };
        if file.is_null() {
            "-".to_owned()
        } else {
            owned(gio::g_file_get_basename(file)).unwrap()
        }
    }
}

fn assert_files(f: &Fixture, audio: &str, video: &str) {
    assert_eq!(playing_file(f, false), audio);
    assert_eq!(playing_file(f, true), video);
}

fn setup() -> Fixture {
    media_test_init(); // a silent GStreamer, when there is one (after g_test_init(), as in C: once)
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave
    unsafe {
        let app: *mut AppData = crate::support::app::app_new();
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 400, 300);
        let view = g::gtk_text_view_new();
        (*app).text_view.set_ptr(view);
        (*app).buffer.set_ptr(g::gtk_text_view_get_buffer(view.cast()));
        let stack = g::gtk_stack_new();
        g::gtk_stack_add_named(stack.cast(), view, c"text".as_ptr());
        g::gtk_window_set_child(win.cast(), stack);
        (*app).preview_stack.set_ptr(stack);
        (*app).window.set_ptr(win.cast());
        audio_preview_init(app_static(app));
        video_preview_init(app_static(app));
        g::gtk_window_present(win.cast());
        Fixture { app, win }
    }
}

fn teardown(f: Fixture) {
    // SAFETY: the fixture's app and window
    unsafe {
        let app = f.app;
        audio_preview_free(app_static(app));
        video_preview_free(app_static(app));
        preview_state_free(app_static(app));
        if !(*app).preview_cancellable.ptr().is_null() {
            gio::g_cancellable_cancel((*app).preview_cancellable.ptr());
            (*app).preview_cancellable.clear();
            (*app).preview_cancellable.clear();
        }
        g::gtk_window_destroy(f.win.cast());
    }
}

fn label_text(f: &Fixture, name: &str) -> String {
    // SAFETY: the app's stack; a label
    unsafe { borrowed(g::gtk_label_get_text(find_named((*f.app).preview_stack.ptr(), name).cast())).unwrap().to_owned() }
}

fn buffer_text(app: *mut AppData) -> String {
    // SAFETY: the app's buffer
    unsafe {
        let mut a: g::GtkTextIter = std::mem::zeroed();
        let mut b: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_bounds((*app).buffer.ptr(), &mut a, &mut b);
        owned(g::gtk_text_buffer_get_text((*app).buffer.ptr(), &a, &b, 0)).unwrap()
    }
}

/// The PDF preview's message about name: cannot open it (a missing file),
/// or no poppler (10 s at most)
fn pdf_message(app: *mut AppData, name: &str) -> bool {
    let open = format!("[ Cannot open PDF: {name} (");
    let disabled = format!("[ PDF preview disabled for {name}:");
    let end = Instant::now() + Duration::from_secs(10);
    let mut found = false;
    while !found && Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let text = buffer_text(app);
        found = text.starts_with(&open) || text.starts_with(&disabled);
    }
    found
}

/// No PDF message about name in the next 300 ms (an absence: a bounded wait)
fn no_pdf_message(app: *mut AppData, name: &str) {
    let end = Instant::now() + Duration::from_millis(300);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(!buffer_text(app).contains(name));
    }
}

fn show(f: &Fixture, kind: c_int, name: &str, full: &str) {
    let (n, p) = (cstr(name), cstr(full));
    // SAFETY: the app; C strings
    unsafe { preview_media_show(app_static(f.app), kind, n.as_ptr(), p.as_ptr()) };
}

fn leave(f: &Fixture) {
    preview_media_leave_players(app_static(f.app));
}

fn players() {
    if no_display() {
        return;
    }
    let f = setup();
    let dir = tmp_dir("preview_media-XXXXXX").to_str().unwrap().to_owned();
    let a = format!("{dir}/a.ogg");
    let v = format!("{dir}/v.mkv");
    std::fs::write(&a, "not audio").unwrap();
    std::fs::write(&v, "not video").unwrap();
    // Audio: the video stopped, the audio page
    show(&f, FILE_KIND_VIDEO, "v.mkv", &v);
    assert_files(&f, "-", "v.mkv");
    show(&f, FILE_KIND_AUDIO, "Song.ogg", &a);
    assert_files(&f, "a.ogg", "-");
    assert_eq!(page(f.app), "audio");
    // The name shown, the file played
    assert_eq!(label_text(&f, "audio-title"), "Song.ogg");
    // Video: the audio stopped
    show(&f, FILE_KIND_VIDEO, "Movie.mkv", &v);
    assert_files(&f, "-", "v.mkv");
    assert_eq!(page(f.app), "video");
    assert_eq!(label_text(&f, "video-title"), "Movie.mkv");
    // PDF: the text page shown, both stopped, then the PDF
    show(&f, FILE_KIND_AUDIO, "a.ogg", &a);
    show(&f, FILE_KIND_PDF, "Doc.pdf", "/x/d.pdf");
    assert_eq!(page(f.app), "text");
    assert_files(&f, "-", "-");
    assert!(pdf_message(f.app, "Doc.pdf"));
    // SAFETY: the app's buffer
    unsafe { g::gtk_text_buffer_set_text((*f.app).buffer.ptr(), c"".as_ptr(), -1) };
    // Leaving: the text page, both stopped
    show(&f, FILE_KIND_VIDEO, "v.mkv", &v);
    leave(&f);
    assert_eq!(page(f.app), "text");
    assert_files(&f, "-", "-");
    show(&f, FILE_KIND_AUDIO, "a.ogg", &a);
    leave(&f);
    assert_eq!(page(f.app), "text");
    assert_files(&f, "-", "-");
    no_pdf_message(f.app, "Doc.pdf"); // the PDF not previewed again
    // Without a stack: the players stop all the same
    show(&f, FILE_KIND_VIDEO, "v.mkv", &v);
    // SAFETY: the app
    unsafe {
        let stack = (*f.app).preview_stack.ptr();
        (*f.app).preview_stack.clear();
        preview_media_leave_players(app_static(f.app));
        (*f.app).preview_stack.set_ptr(stack);
    }
    assert_files(&f, "-", "-");
    assert_eq!(page(f.app), "video");
    let _ = std::fs::remove_file(&a);
    let _ = std::fs::remove_file(&v);
    let _ = std::fs::remove_dir(&dir);
    teardown(f);
}

/// The pipe at path opened by a reader (a write end opens)
fn pipe_opened(path: &str) -> bool {
    let p = cstr(path);
    // SAFETY: a C string; the descriptor closed here
    unsafe {
        let fd = libc::open(p.as_ptr(), libc::O_WRONLY | libc::O_NONBLOCK);
        if fd >= 0 {
            libc::close(fd);
            true
        } else {
            false
        }
    }
}

fn image() {
    if no_display() {
        return;
    }
    let f = setup();
    let dir = tmp_dir("preview_media-XXXXXX").to_str().unwrap().to_owned();
    let png = format!("{dir}/pic.png");
    let pc = cstr(&png);
    // SAFETY: a new pixbuf, released here
    unsafe {
        let pb = px::gdk_pixbuf_new(px::GDK_COLORSPACE_RGB, 0, 8, 30, 20);
        px::gdk_pixbuf_fill(pb, 0x336699ff);
        assert!(px::gdk_pixbuf_save(pb, pc.as_ptr(), c"png".as_ptr(), null_mut(), std::ptr::null::<std::ffi::c_char>()) != 0);
        gobject::g_object_unref(pb.cast());
    }
    // The explorer: the image selected between two images, then a text
    // file; the neighbours are pipes (their opening is a decoding ahead)
    let names = ["up.png", "pic.png", "down.png", "down2.png"];
    let paths: Vec<String> = names.iter().enumerate()
        .map(|(i, n)| if i == 1 { png.clone() } else { format!("{dir}/{n}") }).collect();
    // SAFETY: a new tree, released below; the app
    let tree = unsafe {
        let tree = explorer_tree_new();
        (*f.app).tree.set_ptr(tree.cast());
        let root = explorer_tree_get_root(tree);
        let mut rows: Vec<*mut ExplorerRow> = Vec::new();
        for (i, n) in names.iter().enumerate() {
            let p = cstr(&paths[i]);
            if i != 1 {
                assert_eq!(libc::mkfifo(p.as_ptr(), 0o600), 0);
            }
            let nc = cstr(n);
            rows.push(explorer_row_append(root, c"file".as_ptr(), nc.as_ptr(), nc.as_ptr(), p.as_ptr()));
        }
        explorer_tree_select(tree, rows[1]);
        tree
    };

    // A PDF: nothing decoded ahead (no neighbour opened in half a second:
    // an absence, so a bounded wait)
    show(&f, FILE_KIND_PDF, "d.pdf", "/x/d.pdf");
    let quiet = Instant::now() + Duration::from_millis(500);
    while Instant::now() < quiet {
        iterate(false);
        for (i, p) in paths.iter().enumerate() {
            if i == 1 {
                continue;
            }
            assert!(!pipe_opened(p));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(pdf_message(f.app, "d.pdf"));

    let a = format!("{dir}/a.ogg");
    std::fs::write(&a, "not audio").unwrap();
    show(&f, FILE_KIND_AUDIO, "a.ogg", &a);
    assert_eq!(page(f.app), "audio");
    show(&f, FILE_KIND_IMAGE, "Shown Picture.png", &png);
    assert_eq!(page(f.app), "text");
    assert_files(&f, "-", "-");
    let _ = std::fs::remove_file(&a);
    // Each neighbour opened, the image shown with its name
    let mut opened = HashSet::new();
    let cap = Instant::now() + Duration::from_secs(10);
    let mut text = String::new();
    while Instant::now() < cap {
        while iterate(false) {}
        for (i, p) in paths.iter().enumerate() {
            if i != 1 && pipe_opened(p) {
                opened.insert(names[i]);
            }
        }
        text = buffer_text(f.app);
        if opened.len() == 3 && text.contains("Shown Picture.png") {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(opened.len(), 3);
    assert!(text.contains("Shown Picture.png"));
    assert!(text.contains("30"));

    for p in &paths {
        let _ = std::fs::remove_file(p);
    }
    // SAFETY: the tree, released here; the app
    unsafe {
        gobject::g_object_unref(tree.cast());
        (*f.app).tree.clear();
    }
    teardown(f);
    let _ = std::fs::remove_dir(&dir);
}
