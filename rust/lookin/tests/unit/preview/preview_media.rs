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

use crate::support::app::{app_new, new_tree, text_view};
use crate::support::display::no_display;
use crate::support::gui::{buffer_text, label_text, named, pixbuf, to};
use crate::support::media_test_files::media_test_init;
use crate::support::{iterate, make_pipe, pipe_opened, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::{MediaControls, MediaFile, Stack, Video, Window};
use lookin::core::app_types::App;
use lookin::core::file_types::FileKind;
use lookin::explorer::explorer_row::RowObj;
use lookin::media::audio::{audio_preview_free, audio_preview_init};
use lookin::media::video::{video_preview_free, video_preview_init};
use lookin::preview::preview_media::{preview_media_leave_players, preview_media_show};
use lookin::preview::preview_state::preview_state_free;
use std::collections::HashSet;
use std::time::{Duration, Instant};

pub const SUITE: Suite =
    Suite { name: "preview_media", display: true, cases: &[("players", players), ("image", image)], ..Suite::BASE };

fn page(app: App) -> String {
    app.preview
        .stack
        .get()
        .map_or("-".into(), |s| to::<Stack>(s).visible_child_name().map_or("(null)".into(), String::from))
}

struct Fixture {
    app: App,
    win: Window,
}

/// The file a player's stream holds ("-": none)
fn playing_file(f: &Fixture, video: bool) -> String {
    let stack = f.app.preview.stack.get().unwrap();
    let w = named(stack, if video { "video-player" } else { "audio-controls" }).expect("the player");
    let stream = if video { to::<Video>(w).media_stream() } else { to::<MediaControls>(w).media_stream() };
    let file = stream.and_downcast::<MediaFile>().and_then(|m| m.file());
    file.map_or("-".into(), |f| f.basename().unwrap().to_str().unwrap().to_owned())
}

fn assert_files(f: &Fixture, audio: &str, video: &str) {
    assert_eq!(playing_file(f, false), audio);
    assert_eq!(playing_file(f, true), video);
}

fn setup() -> Fixture {
    media_test_init(); // a silent GStreamer, when there is one
    let app = app_new();
    let win = Window::new();
    win.set_default_size(400, 300);
    let stack = Stack::new();
    stack.add_named(&text_view(app), Some("text"));
    win.set_child(Some(&stack));
    app.preview.stack.set(Some(&stack));
    app.frame.window.set(Some(&win));
    audio_preview_init(app);
    video_preview_init(app);
    win.present();
    Fixture { app, win }
}

fn teardown(f: Fixture) {
    let app = f.app;
    audio_preview_free(app);
    video_preview_free(app);
    preview_state_free(app);
    if let Some(job) = app.preview.cancellable.take() {
        job.cancel();
    }
    f.win.destroy();
}

fn label(f: &Fixture, name: &str) -> String {
    label_text(named(f.app.preview.stack.get().unwrap(), name).expect("a label"))
}

fn text_of(app: App) -> String {
    buffer_text(&app.preview.buffer.get().unwrap(), false)
}

/// The PDF preview's message about name: cannot open it (a missing file),
/// or no poppler (10 s at most)
fn pdf_message(app: App, name: &str) -> bool {
    let open = format!("[ Cannot open PDF: {name} (");
    let disabled = format!("[ PDF preview disabled for {name}:");
    let end = Instant::now() + Duration::from_secs(10);
    let mut found = false;
    while !found && Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let text = text_of(app);
        found = text.starts_with(&open) || text.starts_with(&disabled);
    }
    found
}

/// No PDF message about name in the next 300 ms (an absence: a bounded wait)
fn no_pdf_message(app: App, name: &str) {
    let end = Instant::now() + Duration::from_millis(300);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(!text_of(app).contains(name));
    }
}

fn show(f: &Fixture, kind: FileKind, name: &str, full: &str) {
    preview_media_show(f.app, kind, name.as_bytes(), full.as_bytes());
}

fn leave(f: &Fixture) {
    preview_media_leave_players(f.app);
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
    show(&f, FileKind::Video, "v.mkv", &v);
    assert_files(&f, "-", "v.mkv");
    show(&f, FileKind::Audio, "Song.ogg", &a);
    assert_files(&f, "a.ogg", "-");
    assert_eq!(page(f.app), "audio");
    // The name shown, the file played
    assert_eq!(label(&f, "audio-title"), "Song.ogg");
    // Video: the audio stopped
    show(&f, FileKind::Video, "Movie.mkv", &v);
    assert_files(&f, "-", "v.mkv");
    assert_eq!(page(f.app), "video");
    assert_eq!(label(&f, "video-title"), "Movie.mkv");
    // PDF: the text page shown, both stopped, then the PDF
    show(&f, FileKind::Audio, "a.ogg", &a);
    show(&f, FileKind::Pdf, "Doc.pdf", "/x/d.pdf");
    assert_eq!(page(f.app), "text");
    assert_files(&f, "-", "-");
    assert!(pdf_message(f.app, "Doc.pdf"));
    f.app.preview.buffer.get().unwrap().set_text("");
    // Leaving: the text page, both stopped
    show(&f, FileKind::Video, "v.mkv", &v);
    leave(&f);
    assert_eq!(page(f.app), "text");
    assert_files(&f, "-", "-");
    show(&f, FileKind::Audio, "a.ogg", &a);
    leave(&f);
    assert_eq!(page(f.app), "text");
    assert_files(&f, "-", "-");
    no_pdf_message(f.app, "Doc.pdf"); // the PDF not previewed again
                                      // Without a stack: the players stop all the same
    show(&f, FileKind::Video, "v.mkv", &v);
    let stack = f.app.preview.stack.get();
    f.app.preview.stack.clear();
    preview_media_leave_players(f.app);
    f.app.preview.stack.set(stack.as_ref());
    assert_files(&f, "-", "-");
    assert_eq!(page(f.app), "video");
    let _ = std::fs::remove_file(&a);
    let _ = std::fs::remove_file(&v);
    let _ = std::fs::remove_dir(&dir);
    teardown(f);
}

fn image() {
    if no_display() {
        return;
    }
    let f = setup();
    let dir = tmp_dir("preview_media-XXXXXX").to_str().unwrap().to_owned();
    let png = format!("{dir}/pic.png");
    pixbuf(30, 20, false, 0x336699ff).savev(&png, "png", &[]).unwrap();
    // The explorer: the image selected between two images, then a text
    // file; the neighbours are pipes (their opening is a decoding ahead)
    let names = ["up.png", "pic.png", "down.png", "down2.png"];
    let paths: Vec<String> =
        names.iter().enumerate().map(|(i, n)| if i == 1 { png.clone() } else { format!("{dir}/{n}") }).collect();
    let tree = new_tree(f.app);
    let root = tree.root();
    let mut rows: Vec<RowObj> = Vec::new();
    for (i, n) in names.iter().enumerate() {
        if i != 1 {
            make_pipe(&paths[i]);
        }
        rows.push(root.append("file", n, n, &paths[i]).expect("a container"));
    }
    tree.select(&rows[1]);

    // A PDF: nothing decoded ahead (no neighbour opened in half a second:
    // an absence, so a bounded wait)
    show(&f, FileKind::Pdf, "d.pdf", "/x/d.pdf");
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
    show(&f, FileKind::Audio, "a.ogg", &a);
    assert_eq!(page(f.app), "audio");
    show(&f, FileKind::Image, "Shown Picture.png", &png);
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
        text = text_of(f.app);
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
    f.app.explorer.tree.clear();
    teardown(f);
    let _ = std::fs::remove_dir(&dir);
}
