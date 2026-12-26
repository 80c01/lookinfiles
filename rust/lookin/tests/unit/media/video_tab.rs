//! Unit tests of video_tab (rust/lookin/src/media/video_tab.rs) in a window
//! made by hand with the real editor panel (editor_notebooks): a video
//! opened in a tab of the editor panel (its label: icon, name, path as a
//! tooltip; its bar: the path, the track menu, an error line; the page's
//! file), played once prepared while the preview's player pauses (not when
//! out of sight by then), the focus on its player, the same file shown
//! again; its keys (play / pause, the seeks, the tracks, modifiers and other
//! keys left); a playback error; closed by Ctrl+W (focus, else the preview
//! notebook's page shown and in sight), a middle click, its page destroyed;
//! paused out of sight; a tab put in a notebook paused (video_tab_open_in:
//! not a video, moved); the workspaces (hidden, shown, removed, with the
//! editor panel detached and attached; a tab of another workspace moved
//! here); the API on NULL. Needs a display and GStreamer (silent:
//! support/media_test_files.rs): skipped without them.

use crate::support::app::{app_new, keep, new_notebook, notebook, spin};
use crate::support::display::no_display;
use crate::support::gui::{
    ancestor, click_of, controller, first, focus_in, has_class, is, key_to, label_text, last, named, next, release, to,
    tooltip, visible, window,
};
use crate::support::media_test_files::{media_test_init, media_test_make, MediaTestKind};
use crate::support::{poll, setenv, skip, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{pango, Entry, Label, MediaFile, Notebook, Orientation, Widget};
use lookin::core::app_types::{App, VirtualLayout};
use lookin::editor::editor::{attach_tabs, detach_tabs};
use lookin::editor::editor_notebooks::{page_file as file_of_page, panel_notebooks};
use lookin::media::media_player::MediaTrack;
use lookin::media::media_player::{media_player_get_track, media_player_track_labels};
use lookin::media::video::{render_video_preview, video_preview_free, video_preview_init, video_preview_toggle_play};
use lookin::media::video_tab::{
    video_tab_close_shown, video_tab_open, video_tab_open_in, video_tab_workspace_hidden, video_tab_workspace_removed,
    video_tab_workspace_shown,
};
use lookin::preview::preview_state::preview_state_free;
use std::cell::{Cell, RefCell};
use std::path::Path;

pub const SUITE: Suite = Suite {
    name: "video_tab",
    display: true,
    cases: &[
        ("open", || run(open)),
        ("keys", || run(keys)),
        ("error", || run(error)),
        ("close", || run(close)),
        ("workspaces", || run(workspaces)),
        ("null", null_case),
    ],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static DIR: RefCell<String> = const { RefCell::new(String::new()) };
    static MADE: Cell<bool> = const { Cell::new(false) };
}

fn init() {
    setenv("LANGUAGE", "C");
    media_test_init(); // a silent GStreamer, when there is one
    let dir = tmp_dir("test-video-tab-XXXXXX").to_str().unwrap().to_string();
    // (the C ignored a failure here)
    let _ = std::fs::write(format!("{dir}/notes.mkv"), "These are notes, not a video.\n");
    DIR.set(dir);
}

fn fini() {
    let dir = DIR.with_borrow(|d| d.clone());
    let ok = std::process::Command::new("rm").args(["-rf", &dir]).status().map(|s| s.success()).unwrap_or(false);
    if !ok {
        eprintln!("{dir} not removed");
    }
}

/// cond(data) within 10 s, the main loop running
fn poll_until(cond: impl Fn(&MediaFile) -> bool, s: &MediaFile) -> bool {
    poll(|| cond(s))
}

fn path_of(name: &str) -> String {
    DIR.with_borrow(|d| format!("{d}/{name}"))
}

fn notebook_of(page: &Widget) -> Option<Notebook> {
    page.parent().and_then(ancestor::<Notebook>).filter(|nb| nb.page_num(page).is_some())
}

/// The first notebook of the editor panel shown, or NULL
fn editor_nb(app: App) -> Option<Notebook> {
    panel_notebooks(app).into_iter().next()
}

/// The one there is
fn editor(app: App) -> Notebook {
    editor_nb(app).expect("an editor notebook")
}

fn n_pages(nb: Option<Notebook>) -> u32 {
    nb.map_or(0, |nb| nb.n_pages())
}

/// The current page of nb
fn current(nb: &Notebook) -> Widget {
    nb.nth_page(nb.current_page()).expect("a page")
}

fn stream_of(root: &Widget) -> MediaFile {
    to::<gtk4::Video>(first(root)).media_stream().and_downcast().expect("a media file")
}

fn is_playing(s: &MediaFile) -> bool {
    s.is_playing()
}

fn is_ended(s: &MediaFile) -> bool {
    s.is_ended()
}

fn is_prepared(s: &MediaFile) -> bool {
    s.is_prepared() && !s.is_seeking()
}

fn has_error(s: &MediaFile) -> bool {
    s.error().is_some()
}

fn has_tracks(s: &MediaFile) -> bool {
    media_player_track_labels(s.upcast_ref(), MediaTrack::Audio).is_some_and(|l| l.len() == 2)
}

fn track(s: &MediaFile, kind: MediaTrack) -> Option<i32> {
    media_player_get_track(s.upcast_ref(), kind)
}

fn page_file(page: &Widget) -> Option<String> {
    file_of_page(page).map(|p| String::from_utf8(p).unwrap())
}

struct Fixture {
    app: App,
    win: gtk4::Window,
    entry: Entry,
}

/// The window of the application, by hand: the explorer, the preview box
/// (the preview notebook: the preview's stack) and the editor panel in a
/// paned, an entry; the preview's player set up
fn fixture_init() -> Fixture {
    let app = app_new();
    app.workspaces.count.set(2);
    let root = gtk4::Box::new(Orientation::Horizontal, 0);
    let left = gtk4::Box::new(Orientation::Vertical, 0);
    let tree = gtk4::Button::with_label("tree");
    left.append(&tree);
    root.append(&left);
    app.explorer.panel.set(Some(left.upcast_ref()));
    app.explorer.tree_view.set(Some(tree.upcast_ref()));
    let viewer = gtk4::Box::new(Orientation::Vertical, 0);
    let nb = new_notebook(app);
    nb.set_scrollable(true);
    nb.set_vexpand(true);
    viewer.append(&nb);
    app.preview.panel.set(Some(viewer.upcast_ref()));
    let stack = gtk4::Stack::new();
    let view = gtk4::TextView::new();
    stack.add_named(&view, Some("text"));
    nb.append_page(&stack, Some(&Label::new(Some("Preview"))));
    app.preview.stack.set(Some(&stack));
    app.preview.text_view.set(Some(&view));
    app.preview.buffer.set(Some(&keep(view.buffer())));
    let editor = gtk4::Box::new(Orientation::Vertical, 0);
    editor.set_hexpand(true);
    app.editors.panel.set(Some(editor.upcast_ref()));
    let paned = gtk4::Paned::builder()
        .start_child(&viewer)
        .end_child(&editor)
        .shrink_start_child(false)
        .shrink_end_child(false)
        .position(450)
        .hexpand(true)
        .build();
    root.append(&paned);
    app.editors.paned.set(Some(&paned));
    let entry = Entry::new();
    root.append(&entry);
    video_preview_init(app);
    root.set_size_request(1000, 400);
    let win = window(&root);
    app.frame.window.set(Some(&win));
    spin(50);
    Fixture { app, win, entry }
}

fn fixture_free(f: Fixture) {
    let app = f.app;
    for ws in &app.workspaces.layouts[..2] {
        ws.video_pages.clear();
        ws.editor_panel.clear();
    }
    video_preview_free(app);
    spin(50);
    app.preview.cancellable.clear();
    preview_state_free(app);
    f.win.destroy();
    drop(f); // the window goes with its last reference
    spin(20);
    // Every tab gone with its page (app is kept: an idle of the editor panel
    // may still hold it)
    assert!(app.pages.video.is_empty());
}

/// key to the tab (its capture controller); TRUE if taken
fn key(root: &Widget, keyval: i32, state: gdk::GdkModifierType) -> bool {
    let keys: gtk4::EventControllerKey = controller(root);
    assert_eq!(keys.propagation_phase(), gtk4::PropagationPhase::Capture);
    key_to(&keys, keyval, state)
}

/// A case in its fixture, whose pages go with it: the case holds none by then
fn run(case: fn(&Fixture)) {
    if setup() {
        let f = fixture_init();
        case(&f);
        fixture_free(f);
    }
}

fn setup() -> bool {
    if no_display() {
        return false;
    }
    if !media_test_init() {
        skip("no GStreamer or no plugins to make the media files");
        return false;
    }
    if MADE.get() {
        return true;
    }
    for k in [MediaTestKind::Movie, MediaTestKind::Clip] {
        if DIR.with_borrow(|d| media_test_make(d, k)).is_none() {
            skip("the media files could not be made");
            return false;
        }
    }
    MADE.set(true);
    true
}

fn tab_open(app: App, name: &str, path: &str) {
    video_tab_open(app, name.as_bytes(), path.as_bytes());
}

fn open_in(app: App, path: &str, nb: &Notebook) -> Option<Widget> {
    video_tab_open_in(app, path.as_bytes(), nb)
}

fn close_shown(app: App) -> bool {
    video_tab_close_shown(app)
}

/// The video pages of the app, or of its workspace k
fn video_pages(app: App) -> Vec<Widget> {
    app.pages.video.snapshot()
}

fn open(f: &Fixture) {
    let app = f.app;
    // The preview's player playing: paused by the tab
    let clip = path_of("clip.mkv");
    render_video_preview(app, b"clip.mkv", clip.as_bytes());
    let player = named(app.preview.stack.get().unwrap(), "video-player").unwrap();
    let pv: &MediaFile = &to::<gtk4::Video>(player).media_stream().and_downcast().unwrap();
    assert!(poll_until(is_prepared, pv));
    video_preview_toggle_play(app);
    assert!(is_playing(pv));

    let movie = path_of("movie.mkv");
    tab_open(app, "a long name for the movie file.mkv", &movie);
    let nb = editor(app);
    assert_eq!(nb.n_pages(), 1);
    assert_eq!(notebook(app).n_pages(), 1);
    let root = current(&nb);
    assert_eq!(page_file(&root).as_deref(), Some(movie.as_str()));
    assert!(has_class(&root, "video-tab"));
    assert!(root.hexpands() && root.vexpands());
    assert!(video_pages(app) == [root.clone()]);
    assert!(nb.tab_is_reorderable(&root));
    // Its player: the focus, its own stream (the preview keeps its file),
    // no autoplay of its own
    let video: gtk4::Video = to(first(&root));
    assert!(!video.is_autoplay());
    assert!(video.is_focusable());
    assert!(focus_in(&f.win, &video));
    let s = &stream_of(&root);
    assert!(s != pv);
    assert_eq!(s.type_().name(), "MediaPlayer");
    assert_eq!(s.file().unwrap().basename().as_deref(), Some(Path::new("movie.mkv")));
    // The label: the icon, the name (24 characters at most), the path
    let label = nb.tab_label(&root).unwrap();
    assert_eq!(tooltip(&label).as_deref(), Some(movie.as_str()));
    let icon = first(&label);
    assert!(is::<gtk4::Image>(&icon));
    let text: Label = to(next(icon));
    assert_eq!(text.text(), "a long name for the movie file.mkv");
    assert_eq!((text.width_chars(), text.max_width_chars()), (24, 24));
    assert_eq!(text.ellipsize(), pango::EllipsizeMode::End);
    click_of(&label, gdk::GDK_BUTTON_MIDDLE);
    click_of(&label, gdk::GDK_BUTTON_SECONDARY);
    // The bar: the path, the track menu, the error line hidden
    let bar = next(&video);
    assert!(has_class(&bar, "video-tab-bar"));
    let path: Label = to(first(&bar));
    assert_eq!(path.text(), movie);
    assert_eq!(path.ellipsize(), pango::EllipsizeMode::Start);
    assert_eq!(
        tooltip(&path).as_deref(),
        Some("Space: play / pause; Left / Right: 5 s back / forward; Home: start; a: next audio track; s: next subtitles")
    );
    let status = last(&bar);
    assert!(is::<Label>(&status));
    assert!(!visible(&status));
    assert!(next(&path) != status); // the track menu between

    // The preview's player paused; the tab played once prepared
    assert!(!is_playing(pv));
    assert!(poll_until(is_playing, s));
    assert!(!visible(&status));

    // Another file: a tab of its own (a short name keeps its width); the
    // first one out of sight: paused
    f.entry.grab_focus();
    tab_open(app, "clip.mkv", &clip);
    let root2 = current(&nb);
    assert!(root2 != root);
    let text2: Label = to(next(first(nb.tab_label(&root2).unwrap())));
    assert_eq!(text2.width_chars(), 8);
    assert!(poll_until(is_playing, &stream_of(&root2)));
    assert!(!is_playing(s));
    // The same file again: shown (another name), not opened again nor
    // played
    tab_open(app, "other name.mkv", &movie);
    assert!(current(&nb) == root);
    assert_eq!(nb.n_pages(), 2);
    assert_eq!(video_pages(app).len(), 2);
    assert_eq!(label_text(&text), "a long name for the movie file.mkv");
    assert!(focus_in(&f.win, &video));
    spin(200);
    assert!(!is_playing(s));
    // Two opened at once: the first out of sight before it is ready, not
    // played once ready
    let notes = path_of("notes.mkv");
    while let Some(page) = video_pages(app).first() {
        // each closed, its player focused
        first(page).grab_focus();
        assert!(close_shown(app));
    }
    tab_open(app, "movie.mkv", &movie);
    let first_tab = current(&editor(app));
    tab_open(app, "notes.mkv", &notes);
    let s1 = &stream_of(&first_tab);
    assert!(poll_until(is_prepared, s1));
    spin(200);
    assert!(!is_playing(s1));
}

/// The stream's timestamp once a seek lands on it (at most 10 s): the seek
/// runs on, and prepared stays TRUE through it
fn timestamp_after_seek(s: &MediaFile, want: i64) -> i64 {
    poll(|| !s.is_seeking() && s.timestamp() == want);
    s.timestamp()
}

fn keys(f: &Fixture) {
    let movie = path_of("movie.mkv");
    tab_open(f.app, "movie.mkv", &movie);
    let root = &current(&editor(f.app));
    let s = &stream_of(root);
    assert!(poll_until(is_playing, s));
    // Space and k: pause, play (other state bits allowed)
    assert!(key(root, gdk::GDK_KEY_space, 0));
    assert!(!is_playing(s));
    assert!(key(root, gdk::GDK_KEY_k, gdk::GDK_BUTTON1_MASK | gdk::GDK_LOCK_MASK));
    assert!(is_playing(s));
    assert!(key(root, gdk::GDK_KEY_k, 0));
    assert!(!is_playing(s));
    // Seeks: 5 s held to the end, back to the start, Home
    assert!(poll_until(is_prepared, s));
    assert!(key(root, gdk::GDK_KEY_Right, 0));
    assert_eq!(timestamp_after_seek(s, 4000000), 4000000);
    assert!(key(root, gdk::GDK_KEY_Left, 0));
    assert_eq!(timestamp_after_seek(s, 0), 0);
    assert!(key(root, gdk::GDK_KEY_Right, 0));
    assert!(poll_until(is_prepared, s));
    assert!(key(root, gdk::GDK_KEY_Home, 0));
    assert_eq!(timestamp_after_seek(s, 0), 0);
    // Ended: Space plays from the start
    s.seek(3800000);
    assert!(poll_until(is_prepared, s));
    s.play();
    assert!(poll_until(is_ended, s));
    assert!(key(root, gdk::GDK_KEY_space, 0));
    assert!(is_playing(s));
    assert!(!is_ended(s));
    // The tracks (while playing): the next audio track, the subtitles
    assert!(poll_until(has_tracks, s));
    let audio = track(s, MediaTrack::Audio);
    assert!(key(root, gdk::GDK_KEY_a, 0));
    assert_eq!(track(s, MediaTrack::Audio), audio.map(|a| (a + 1) % 2));
    let sub_before = track(s, MediaTrack::Subtitle);
    assert!(key(root, gdk::GDK_KEY_s, 0));
    assert!(poll_until(|s| track(s, MediaTrack::Subtitle) != sub_before, s));
    spin(800);
    // Left to the window: modifiers, other keys. Not stopped by them nor by
    // the tracks (the 4 s may have ended by themselves under load)
    assert!(is_playing(s) || is_ended(s));
    assert!(!key(root, gdk::GDK_KEY_space, gdk::GDK_CONTROL_MASK));
    assert!(!key(root, gdk::GDK_KEY_space, gdk::GDK_ALT_MASK));
    assert!(!key(root, gdk::GDK_KEY_space, gdk::GDK_SHIFT_MASK));
    assert!(!key(root, gdk::GDK_KEY_space, gdk::GDK_SUPER_MASK));
    assert!(!key(root, gdk::GDK_KEY_w, 0));
    assert!(!key(root, gdk::GDK_KEY_Up, 0));
    assert!(is_playing(s) || is_ended(s));
    s.pause();
}

fn error(f: &Fixture) {
    let notes = path_of("notes.mkv");
    tab_open(f.app, "notes.mkv", &notes);
    let root = &current(&editor(f.app));
    let s = &stream_of(root);
    assert!(poll_until(has_error, s));
    spin(50);
    let status = last(last(root));
    assert!(visible(&status));
    let text = label_text(&status);
    assert!(text.starts_with("Playback error: "));
    let message = s.error().unwrap().message().to_string();
    assert_eq!(&text["Playback error: ".len()..], message);
    assert!(!is_playing(s));
    // Keys on a stream that cannot seek: taken, nothing moves
    assert!(key(root, gdk::GDK_KEY_Right, 0));
    assert!(key(root, gdk::GDK_KEY_Home, 0));
    assert_eq!(s.timestamp(), 0);
}

fn close(f: &Fixture) {
    let app = f.app;
    let movie = path_of("movie.mkv");
    let clip = path_of("clip.mkv");
    let pnb = &notebook(app);
    // Nothing to close
    assert!(!close_shown(app));
    // The tab with the focus: stopped (the pipeline gone), forgotten
    tab_open(app, "movie.mkv", &movie);
    let s = stream_of(&current(&editor(app)));
    assert!(poll_until(is_playing, &s));
    assert!(close_shown(app));
    assert!(!is_playing(&s));
    assert!(s.file().is_none());
    assert_eq!(video_pages(app).len(), 0);
    assert_eq!(n_pages(editor_nb(app)), 0);
    assert!(!close_shown(app));
    // Without the focus: not the editor panel's; the preview notebook's
    // page shown
    tab_open(app, "movie.mkv", &movie);
    let nb = editor(app);
    let root = current(&nb);
    f.entry.grab_focus();
    assert!(!close_shown(app));
    let in_preview = open_in(app, &clip, pnb).unwrap();
    assert!(notebook_of(&in_preview).as_ref() == Some(pnb));
    drop(in_preview);
    assert_eq!(pnb.current_page(), Some(1));
    pnb.set_current_page(Some(0));
    spin(50);
    assert!(!close_shown(app)); // not the page shown
    pnb.set_current_page(Some(1));
    let viewer = app.preview.panel.get().unwrap();
    viewer.set_visible(false);
    assert!(!close_shown(app)); // shown, but out of sight
    viewer.set_visible(true);
    spin(50);
    assert!(close_shown(app));
    assert_eq!(pnb.n_pages(), 1);
    assert_eq!(nb.n_pages(), 1);
    assert_eq!(video_pages(app).len(), 1);
    // A middle click on its label
    let label = nb.tab_label(&root).unwrap();
    drop(root);
    release(&click_of(label, gdk::GDK_BUTTON_MIDDLE), 1, 2.0, 2.0);
    assert_eq!(video_pages(app).len(), 0);
    assert_eq!(n_pages(editor_nb(app)), 0);
    // Its page taken out of the notebook (destroyed): forgotten, stopped
    let root = open_in(app, &clip, pnb).unwrap();
    let s = stream_of(&root);
    assert!(poll_until(is_prepared, &s));
    s.play();
    assert_eq!(video_pages(app).len(), 1);
    let gone = root.downgrade();
    drop(root);
    pnb.remove_page(Some(1));
    assert!(gone.upgrade().is_none());
    assert_eq!(video_pages(app).len(), 0);
    assert!(!is_playing(&s));
    assert!(s.file().is_none());
}

fn ws(app: App, i: usize) -> &'static VirtualLayout {
    &app.workspaces.layouts[i]
}

/// The other workspace shown, as workspace.c does
fn switch_ws(f: &Fixture) {
    let app = f.app;
    let cur = app.workspaces.current.get() as usize;
    video_tab_workspace_hidden(&app.frame.notebook, ws(app, cur));
    ws(app, cur).editor_panel.set(detach_tabs(app));
    app.workspaces.current.set((1 - cur) as i32);
    let panel = ws(app, 1 - cur).editor_panel.get();
    ws(app, 1 - cur).editor_panel.clear();
    attach_tabs(app, Vec::new(), panel);
    video_tab_workspace_shown(&app.frame.notebook, ws(app, 1 - cur));
}

fn workspaces(f: &Fixture) {
    let app = f.app;
    let movie = path_of("movie.mkv");
    let clip = path_of("clip.mkv");
    let notes = path_of("notes.mkv");
    let dir = DIR.with_borrow(|d| d.clone());
    let pnb = &notebook(app);
    // open_in: not a video; a tab paused, movable
    assert!(open_in(app, &dir, pnb).is_none());
    assert!(video_pages(app).is_empty());
    let page = open_in(app, &movie, pnb).unwrap();
    let a = &page;
    assert!(notebook_of(a).as_ref() == Some(pnb));
    assert_eq!(page_file(a).as_deref(), Some(movie.as_str()));
    assert!(pnb.tab_is_reorderable(a));
    let b = open_in(app, &clip, pnb).unwrap();
    let sa = &stream_of(a);
    pnb.set_current_page(Some(1));
    assert!(poll_until(is_prepared, sa));
    spin(100);
    assert!(!is_playing(sa));
    // Again: the same tab, moved to the notebook asked
    assert!(open_in(app, &movie, pnb).as_ref() == Some(a));
    assert_eq!(pnb.n_pages(), 3);
    tab_open(app, "notes.mkv", &notes); // the editor panel's notebook
    let enb = &editor(app);
    assert_eq!(page_file(&current(enb)).as_deref(), Some(notes.as_str()));
    assert!(open_in(app, &movie, enb).as_ref() == Some(a));
    assert!(notebook_of(a).as_ref() == Some(enb));
    assert_eq!(pnb.n_pages(), 2);
    assert!(open_in(app, &movie, pnb).as_ref() == Some(a));
    assert!(notebook_of(a).as_ref() == Some(pnb));
    assert_eq!(video_pages(app).len(), 3);
    // Hidden with the workspace: out of the notebook (paused), kept in
    // order; the editor panel's go with the panel
    pnb.set_current_page(Some(2));
    spin(50);
    sa.play();
    assert!(is_playing(sa));
    switch_ws(f);
    assert!(!is_playing(sa));
    assert_eq!(pnb.n_pages(), 1);
    // (no reference kept: it would keep the page alive)
    assert!(ws(app, 0).video_pages.snapshot() == [b, a.clone()]);
    assert!(ws(app, 0).editor_panel.is_set());
    assert!(editor_nb(app).is_none());
    assert_eq!(video_pages(app).len(), 3);
    // Opened while its workspace is hidden: a new tab here, the kept one
    // closed
    let c = open_in(app, &clip, pnb).unwrap();
    assert!(notebook_of(&c).as_ref() == Some(pnb));
    drop(c);
    assert_eq!(ws(app, 0).video_pages.len(), 1);
    assert_eq!(video_pages(app).len(), 3);
    // A tab of a hidden editor panel: video_tab_open closes it there and
    // opens it here
    tab_open(app, "notes.mkv", &notes);
    assert!(notebook_of(&current(&editor(app))) == editor_nb(app));
    assert_eq!(enb.n_pages(), 0);
    assert_eq!(video_pages(app).len(), 3); // a, c, the notes
                                           // Shown again: the kept tabs appended, movable
    switch_ws(f);
    assert!(ws(app, 0).video_pages.is_empty());
    assert_eq!(pnb.n_pages(), 2);
    assert!(pnb.nth_page(Some(1)).as_ref() == Some(a));
    assert!(pnb.tab_is_reorderable(a));
    assert!(pnb.tab_is_detachable(a));
    assert!(pnb.tab_label(a).is_some());
    assert_eq!(ws(app, 1).video_pages.len(), 1); // c
                                                 // Removed: the shown workspace's preview tabs closed with it
    drop(page);
    video_tab_workspace_removed(app, ws(app, 0));
    assert!(ws(app, 0).video_pages.is_empty());
    assert_eq!(pnb.n_pages(), 1);
    assert_eq!(video_pages(app).len(), 2); // c, the notes
                                           // Another one's: its kept tabs dropped
    video_tab_workspace_removed(app, ws(app, 1));
    assert!(ws(app, 1).video_pages.is_empty());
    assert_eq!(video_pages(app).len(), 1); // the notes, in their panel
    video_tab_workspace_removed(app, ws(app, 1));
    ws(app, 1).editor_panel.clear();
    assert_eq!(video_pages(app).len(), 0);
}

fn null_case() {
    if no_display() {
        return;
    }
    // No notebook: nothing opened
    let bare = app_new();
    tab_open(bare, "a.mkv", "/a.mkv");
    assert!(video_pages(bare).is_empty());
    assert!(!close_shown(bare));
    video_tab_workspace_hidden(&bare.frame.notebook, ws(bare, 0));
    video_tab_workspace_shown(&bare.frame.notebook, ws(bare, 0));
    video_tab_workspace_removed(bare, ws(bare, 0));
    assert!(ws(bare, 0).video_pages.is_empty());
}
