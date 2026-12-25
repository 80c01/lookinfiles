//! Unit tests of explorer_keys (rust/lookin/src/explorer/explorer_keys.rs)
//! on a folder of the test in the files view: the navigation keys of the
//! modes (down, into a folder and out, C-l's turns, a prefix and the key
//! after it), the view's keys (hidden files, sort, parent, Ctrl+Enter,
//! history, new file / rename / trash / bookmark dialogs, undo, disk usage
//! and deep search of the selected folder, the dedicated editor, e on a
//! text file only), the preview's (play and a video's seek: the real
//! audio and video players, raw, zoom: the real preview_state), help,
//! fullscreen, the key after the game mode's unlock, the other views' keys;
//! the search bar opened, its text and n / N (the real search). The window
//! manager's fullscreen is replaced (the hooks test_hooks::WINDOW_*); the
//! files opened are seen by the editor's open hook.
//! Needs a display: skipped without one.

use crate::support::app::{
    app_new, keep, label_page, new_window, notebook, notice, spin, text_view, viewer_box, with_tree,
};
use crate::support::display::no_display;
use crate::support::gui::{all_of, ancestor, first, focus_in, label_text, named, nth, to, visible};
use crate::support::{setenv, text, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{
    glib, Entry, Label, MediaControls, MediaFile, MediaStream, Orientation, ScrolledWindow, Stack, Video, Widget,
    Window,
};
use lookin::chrome::help::create_help_panel;
use lookin::core::app_events::{
    app_events_subscribe, APP_EVENT_CLOSE_TAB, APP_EVENT_FOCUS_NEXT_PANEL, APP_EVENT_LAYOUT_CHANGED,
    APP_EVENT_PREVIEW_STALE, APP_EVENT_STATUS_CHANGED,
};
use lookin::core::app_types::{
    App, EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM, SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_FILES,
    SIDEBAR_VIEW_NOTES, SIDEBAR_VIEW_REMOTE,
};
use lookin::core::file_types::{
    FILE_KIND_AUDIO, FILE_KIND_BINARY, FILE_KIND_IMAGE, FILE_KIND_MARKDOWN, FILE_KIND_TEXT, FILE_KIND_VIDEO,
};
use lookin::editor::editor::editor_set_open_hook;
use lookin::explorer::bookmarks::{bookmarks_add_fixed_at, bookmarks_init};
use lookin::explorer::explorer_keys::on_tree_key_press;
use lookin::explorer::explorer_row::RowObj;
use lookin::explorer::file_list::on_tree_row_toggled;
use lookin::explorer::file_list_nav::reload_directory;
use lookin::explorer::file_moves::file_moves_rename;
use lookin::explorer::nav_keys::NAV_PREFIX_CTRL_W;
use lookin::explorer::tree_nav::{explorer_set_view, tree_nav_select, tree_nav_selected_row, tree_nav_tree};
use lookin::media::audio::{audio_preview_free, audio_preview_init, render_audio_preview};
use lookin::media::video::{render_video_preview, video_preview_free, video_preview_init, video_preview_stop};
use lookin::notes::notes::notes_init;
use lookin::preview::preview_state;
use lookin::search::search::{hide_search, search_bar_new, search_init};
use lookin::test_hooks::{WINDOW_IS_FULLSCREEN, WINDOW_SET_FULLSCREEN};
use lookin::widgets::dialog::{window_overlay_new, AppDialog, APP_RESPONSE_CANCEL};
use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "explorer_keys",
    display: true,
    cases: &[
        ("navigation", navigation),
        ("view_keys", view_keys),
        ("preview_keys", preview_keys),
        ("unlock_and_views", unlock_and_views),
    ],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

const SHIFT: u32 = gdk::GDK_SHIFT_MASK;
const CTRL: u32 = gdk::GDK_CONTROL_MASK;
const ALT: u32 = gdk::GDK_ALT_MASK;

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    /// the folder of the test
    static ROOT: RefCell<String> = const { RefCell::new(String::new()) };
    static FULLSCREEN: Cell<bool> = const { Cell::new(false) };
    static APP: Cell<Option<App>> = const { Cell::new(None) };
    /// the explorer's search bar (search.rs, real)
    static SEARCH_BAR: RefCell<Option<gtk4::Box>> = const { RefCell::new(None) };
    /// In the side panel, the focus first given to a decoy: key() then
    /// tells whether the editor gave it back to the tree (C-o keeps the
    /// focus) or left it ("focus": the editor takes it)
    static SIDE_OPEN: Cell<bool> = const { Cell::new(false) };
}

fn init() {
    setenv("LANGUAGE", "C");
    let root = tmp_dir("explorer_keys-XXXXXX").to_str().unwrap().to_string();
    setenv("HOME", &root);
    let data = format!("{root}/.data");
    setenv("XDG_DATA_HOME", &data);
    setenv("XDG_CONFIG_HOME", &data);
    setenv("PATH", "/usr/bin:/bin");
    ROOT.set(root);
    write_file("a.txt", b"text\n");
    write_file("b.md", b"# b\n");
    write_file("pic.png", b"\x89PNG\r\n\x1a\n");
    write_file("movie.mp4", b"m");
    write_file("song.mp3", b"ID3");
    write_file(".hidden.txt", b"h\n");
    for i in 0..14 {
        write_file(&format!("f{i:02}.txt"), b"f\n");
    }
    write_file("sub/s.txt", b"s\n");
    write_file("sub/deep/d.txt", b"d\n");
    write_file("other/o.txt", b"o\n");
    // An empty archive
    let mut empty_zip = [0u8; 22];
    empty_zip[..4].copy_from_slice(b"PK\x05\x06");
    let _ = std::fs::write(at("arch.zip"), empty_zip);
    WINDOW_SET_FULLSCREEN.set(Some(fake_set_fullscreen));
    WINDOW_IS_FULLSCREEN.set(Some(fake_is_fullscreen));
}

fn fini() {
    WINDOW_SET_FULLSCREEN.set(None);
    WINDOW_IS_FULLSCREEN.set(None);
    let root = ROOT.with_borrow(String::clone);
    let _ = std::process::Command::new("rm").args(["-rf", &root]).status();
}

fn fake_set_fullscreen(full: bool) {
    calls_push(if full { "[fullscreen]" } else { "[unfullscreen]" });
    FULLSCREEN.set(full);
}

fn fake_is_fullscreen() -> bool {
    FULLSCREEN.get()
}

fn calls() -> String {
    CALLS.with_borrow(String::clone)
}

fn calls_push(s: &str) {
    CALLS.with_borrow_mut(|c| c.push_str(s));
}

fn calls_clear() {
    CALLS.with_borrow_mut(String::clear);
}

fn app() -> App {
    APP.get().expect("the application")
}

fn root() -> String {
    ROOT.with_borrow(String::clone)
}

fn at(r: &str) -> String {
    if r.is_empty() {
        root()
    } else {
        format!("{}/{r}", root())
    }
}

/// The editor's open hook (a file without a tab): the file opened, as a
/// page of its own
fn on_open(_app: App, name: Option<&[u8]>, _full: &[u8], dedicated: bool) -> bool {
    let name = name.map_or("(null)".into(), String::from_utf8_lossy);
    if dedicated {
        calls_push(&format!("[side {name}"));
        to::<Entry>(named(win(), "decoy").unwrap()).grab_focus();
        SIDE_OPEN.set(true);
    } else {
        calls_push(&format!("[editor {name}]"));
    }
    true
}

/// What the preview shows (the real preview_state): path named name, of kind
fn shows(path: Option<&str>, name: Option<&str>, kind: c_int) {
    preview_state::set_file(app(), path.map(str::as_bytes), name.map(str::as_bytes));
    set_kind(kind);
}

fn set_kind(kind: c_int) {
    preview_state::set_detected(app(), kind, None, None);
}

fn on_status(app: App) {
    calls_push(&format!("[notice {}]", notice(app).as_deref().unwrap_or("(null)")));
}

fn on_layout(_a: App) {
    calls_push("[layout]");
}

fn on_stale(_a: App) {
    calls_push("[stale]");
}

fn on_next(_a: App) {
    calls_push("[next panel]");
}

fn on_close(_a: App) {
    calls_push("[close tab]");
}

/// A dialog shown: its title noted, cancelled
fn answer(win: &Window) {
    for dialog in all_of::<AppDialog>(win).into_iter().filter(|d| visible(d)) {
        calls_push(&format!("[dialog {}]", nth::<Label>(&dialog, 0).text()));
        dialog.response(APP_RESPONSE_CANCEL);
    }
}

fn write_file(rel: &str, text: &[u8]) {
    let p = at(rel);
    // (the C ignored failures here)
    use std::os::unix::fs::DirBuilderExt;
    let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(std::path::Path::new(&p).parent().unwrap());
    let _ = std::fs::write(&p, text);
}

fn show(rel: &str) {
    reload_directory(app(), at(rel).as_bytes());
    // The listing done (slow under a loaded machine), then drawn
    let mut i = 0;
    while i < 100 && (app().dir_cancellable.is_set() || app().dir_scan_pending.get()) {
        spin(50);
        i += 1;
    }
    spin(80);
}

fn setup() {
    if APP.get().is_none() {
        let app = app_new();
        APP.set(Some(app));
        app.num_workspaces.set(1);
        with_tree(app);
        tree_nav_tree(app)
            .expect("a tree")
            .connect_row_toggled(move |_, row, open| on_tree_row_toggled(app, row, open));
        let viewer = viewer_box(app);
        keep(text_view(app));
        label_page(&notebook(app), "p", "Preview");
        label_page(&notebook(app), "2", "Two");
        viewer.append(&create_help_panel(app)); // the real cheat sheet
        search_init(app);
        let search_bar = search_bar_new(app, false);
        let left = gtk4::Box::new(Orientation::Vertical, 0);
        left.append(&ScrolledWindow::builder().width_request(300).vexpand(true).child(&tree_view()).build());
        left.append(&search_bar);
        SEARCH_BAR.set(Some(search_bar));
        let bx = gtk4::Box::new(Orientation::Horizontal, 0);
        bx.append(&left);
        bx.append(&viewer);
        bx.append(&Entry::builder().name("decoy").build());
        editor_set_open_hook(Some(on_open));
        let win = new_window(app);
        win.set_default_size(700, 600);
        win.set_child(Some(&window_overlay_new(Some(bx.upcast_ref()))));
        win.present();
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, Some(on_status));
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
        app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, Some(on_stale));
        app_events_subscribe(app, APP_EVENT_FOCUS_NEXT_PANEL, Some(on_next));
        app_events_subscribe(app, APP_EVENT_CLOSE_TAB, Some(on_close));
        bookmarks_init(app);
        notes_init(app);
        glib::timeout_add_local(Duration::from_millis(20), move || {
            answer(&win);
            glib::ControlFlow::Continue
        });
    }
    let app = app();
    explorer_set_view(app, SIDEBAR_VIEW_FILES);
    app.show_hidden.set(false);
    app.sort_mode.set(0);
    app.nav_prefix.set(0);
    app.nav_recenter_step.set(0);
    app.default_editor_mode.set(EDITOR_MODE_NOTEPAD);
    preview_state::preview_state_free(app); // nothing shown, rendered, zoom 1
    app.help_window.get().unwrap().set_visible(false);
    show("");
    calls_clear();
}

/// The folder field of the Deep Search tab (the real deep_search_tab),
/// relative to the test's folder; "-" without the tab
fn deep_folder() -> String {
    let Some(page) = app().deep_search_page.get() else { return "-".to_string() };
    let text = nth::<Entry>(page, 0).text();
    text.strip_prefix(root().as_str()).unwrap_or(&text).to_string()
}

/// The real audio and video players in a preview stack of their own, muted
struct Media {
    /// held (a Slot of AppData is weak)
    _stack: Stack,
    audio: MediaStream,
    video: MediaStream,
}

fn media_begin() -> Media {
    let app = app();
    let stack = Stack::new();
    stack.add_named(&Label::new(Some("text")), Some("text"));
    app.preview_stack.set(Some(stack.upcast_ref()));
    audio_preview_init(app);
    video_preview_init(app);
    let controls: MediaControls = to(named(&stack, "audio-controls").unwrap());
    let player: Video = to(named(&stack, "video-player").unwrap());
    let (audio, video) = (controls.media_stream().unwrap(), player.media_stream().unwrap());
    audio.set_muted(true);
    video.set_muted(true);
    Media { _stack: stack, audio, video }
}

fn media_end(media: Media) {
    let app = app();
    audio_preview_free(app);
    video_preview_free(app);
    media.video.downcast_ref::<MediaFile>().unwrap().clear();
    if let Some(running) = app.preview_cancellable.get() {
        running.cancel();
    }
    spin(50);
    app.preview_cancellable.clear();
    app.preview_stack.clear();
}

fn win() -> Window {
    app().window.get().unwrap()
}

fn tree_view() -> Widget {
    app().tree_view.get().unwrap()
}

fn press(keyval: i32, state: u32) -> bool {
    on_tree_key_press(app(), keyval as u32, state) != 0
}

fn key(keyval: i32, state: u32) -> bool {
    let taken = press(keyval, state);
    spin(40);
    if SIDE_OPEN.take() {
        calls_push(if focus_in(&win(), tree_view()) { " tree]" } else { " focus]" });
    }
    taken
}

fn selected() -> String {
    tree_nav_selected_row(app()).map_or("-".to_string(), |row| row.name())
}

fn search_bar() -> gtk4::Box {
    SEARCH_BAR.with_borrow(Clone::clone).unwrap()
}

/// The prompt of the explorer's search bar
fn search_prompt() -> String {
    label_text(first(first(search_bar())))
}

fn root_row() -> RowObj {
    tree_nav_tree(app()).expect("a tree").root()
}

fn select_name(name: &str) {
    let row = root_row().children().into_iter().find(|c| c.name() == name);
    tree_nav_select(app(), &row.unwrap_or_else(|| unreachable!("no row {name}")));
}

/// The row named name anywhere in the tree
fn find_row(parent: &RowObj, name: &str) -> Option<RowObj> {
    parent.find(&mut |c| c.name() == name)
}

/// The rows of an expanded folder read (its placeholder gone), up to 5 s
fn wait_children(row: &RowObj) {
    for _ in 0..100 {
        if row.child(0).is_some_and(|first| !first.name().is_empty()) {
            break;
        }
        spin(50);
    }
    spin(50);
}

fn scroll_value() -> f64 {
    ancestor::<ScrolledWindow>(tree_view()).unwrap().vadjustment().value()
}

fn sel_expanded() -> bool {
    let tree = tree_nav_tree(app()).expect("a tree");
    tree.selected().is_some_and(|row| tree.is_expanded(&row))
}

fn help_visible() -> bool {
    visible(app().help_window.get().unwrap())
}

fn set_mode(mode: c_int) {
    app().default_editor_mode.set(mode);
}

fn nav_prefix() -> c_int {
    app().nav_prefix.get()
}

fn set_nav_prefix(p: c_int) {
    app().nav_prefix.set(p);
}

fn recenter_step() -> c_int {
    app().nav_recenter_step.get()
}

fn base_dir() -> String {
    text(&app().base_dir).unwrap_or_else(|| "(null)".to_string())
}

fn show_hidden() -> bool {
    app().show_hidden.get()
}

fn sidebar_view() -> c_int {
    app().sidebar_view.get()
}

fn set_default_size(w: c_int, h: c_int) {
    win().set_default_size(w, h);
}

fn n_pages() -> u32 {
    notebook(app()).n_pages()
}

fn hide_search_bar() {
    hide_search(app());
}

fn navigation() {
    if no_display() {
        return;
    }
    setup();
    // Notepad: Home, Down, Right into a folder, Right to its first child, Left out
    assert!(key(gdk::GDK_KEY_Home, 0));
    assert_eq!(selected(), "other");
    assert!(key(gdk::GDK_KEY_Down, 0));
    assert_eq!(selected(), "sub");
    assert!(key(gdk::GDK_KEY_Right, 0));
    assert!(sel_expanded());
    wait_children(&tree_nav_selected_row(app()).expect("a selection")); // its rows read
    assert!(key(gdk::GDK_KEY_Right, 0));
    assert_eq!(selected(), "deep");
    assert!(key(gdk::GDK_KEY_Left, 0));
    assert_eq!(selected(), "sub");
    assert!(key(gdk::GDK_KEY_Left, 0));
    assert!(!sel_expanded());
    // Space: a folder expanded and collapsed
    assert!(key(gdk::GDK_KEY_space, 0));
    assert!(sel_expanded());
    assert!(key(gdk::GDK_KEY_space, 0));
    assert!(!sel_expanded());
    assert!(key(gdk::GDK_KEY_End, 0));
    assert_eq!(selected(), "song.mp3");
    // Vim: j, k, gg, G; t the dedicated editor (focus), C-w w the next panel
    set_mode(EDITOR_MODE_VIM);
    assert!(key(gdk::GDK_KEY_k, 0));
    assert_eq!(selected(), "pic.png");
    assert!(key(gdk::GDK_KEY_g, 0));
    assert_ne!(nav_prefix(), 0);
    assert!(key(gdk::GDK_KEY_g, 0));
    assert_eq!(selected(), "other");
    assert_eq!(nav_prefix(), 0);
    assert!(key(gdk::GDK_KEY_G, SHIFT));
    assert_eq!(selected(), "song.mp3");
    assert!(key(gdk::GDK_KEY_k, 0));
    assert!(key(gdk::GDK_KEY_k, 0));
    assert!(key(gdk::GDK_KEY_k, 0));
    assert_eq!(selected(), "f13.txt");
    calls_clear();
    assert!(key(gdk::GDK_KEY_t, 0));
    assert_eq!(calls(), "[side f13.txt focus]");
    calls_clear();
    assert!(key(gdk::GDK_KEY_w, CTRL));
    assert!(key(gdk::GDK_KEY_w, 0));
    assert_eq!(calls(), "[next panel]");
    calls_clear();
    assert!(key(gdk::GDK_KEY_w, CTRL));
    assert!(key(gdk::GDK_KEY_c, 0));
    assert_eq!(calls(), "[close tab]");
    // gt: the next tab of the notebook
    assert!(key(gdk::GDK_KEY_g, 0));
    assert!(key(gdk::GDK_KEY_t, 0));
    assert_eq!(notebook(app()).current_page(), Some(1));
    // / and n: the search bar opens (Vim's), its text selects, n and N move
    calls_clear();
    assert!(key(gdk::GDK_KEY_slash, 0));
    assert!(visible(search_bar()));
    assert_eq!(search_prompt(), "/");
    nth::<Entry>(search_bar(), 0).set_text("mp");
    assert_eq!(selected(), "movie.mp4");
    assert!(key(gdk::GDK_KEY_n, 0));
    assert_eq!(selected(), "song.mp3");
    assert!(key(gdk::GDK_KEY_N, SHIFT));
    assert_eq!(selected(), "movie.mp4");
    hide_search_bar();
    select_name("f13.txt");
    assert!(key(gdk::GDK_KEY_question, SHIFT)); // ? the help, not a search
    assert!(help_visible());
    assert!(!visible(search_bar()));
    assert!(key(gdk::GDK_KEY_question, SHIFT));
    // Emacs: C-o the dedicated editor, the focus kept; C-l in turns; C-x o
    set_mode(EDITOR_MODE_EMACS);
    calls_clear();
    assert!(key(gdk::GDK_KEY_o, CTRL));
    assert_eq!(calls(), "[side f13.txt tree]");
    calls_clear();
    assert!(key(gdk::GDK_KEY_r, CTRL));
    assert!(visible(search_bar()));
    assert_eq!(search_prompt(), "I-search backward: ");
    hide_search_bar();
    assert!(key(gdk::GDK_KEY_l, CTRL));
    assert_eq!(recenter_step(), 1);
    assert!(key(gdk::GDK_KEY_l, CTRL));
    assert_eq!(recenter_step(), 2);
    assert!(key(gdk::GDK_KEY_l, CTRL));
    assert_eq!(recenter_step(), 0);
    assert!(key(gdk::GDK_KEY_l, CTRL));
    assert!(key(gdk::GDK_KEY_n, CTRL));
    assert_eq!(recenter_step(), 0);
    assert_eq!(selected(), "movie.mp4");
    calls_clear();
    assert!(key(gdk::GDK_KEY_x, CTRL));
    assert!(key(gdk::GDK_KEY_q, 0)); // the key after C-x is the prefix's
    assert_eq!(calls(), "");
    assert_eq!(nav_prefix(), 0);
    assert!(key(gdk::GDK_KEY_x, CTRL));
    assert!(key(gdk::GDK_KEY_o, 0));
    assert_eq!(calls(), "[next panel]");
    // C-v / M-v pages, M-g as a prefix
    assert!(key(gdk::GDK_KEY_less, ALT | SHIFT));
    assert_eq!(selected(), "other");
    assert!(key(gdk::GDK_KEY_v, CTRL));
    assert_ne!(selected(), "other");
    // C-l's turns where the rows scroll: center, top, bottom
    set_default_size(700, 160);
    spin(300);
    select_name("f05.txt");
    app().nav_recenter_step.set(0);
    assert!(key(gdk::GDK_KEY_l, CTRL));
    spin(200);
    let center = scroll_value();
    assert!(key(gdk::GDK_KEY_l, CTRL));
    spin(200);
    let top = scroll_value();
    assert!(key(gdk::GDK_KEY_l, CTRL));
    spin(200);
    let bottom = scroll_value();
    assert!(top > center, "{top} > {center}");
    assert!(bottom < center, "{bottom} < {center}");
    set_default_size(700, 600);
    spin(300);
}

fn view_keys() {
    if no_display() {
        return;
    }
    setup();
    // Hidden files, the sort
    assert!(key(gdk::GDK_KEY_i, 0));
    assert!(show_hidden());
    assert!(key(gdk::GDK_KEY_I, SHIFT));
    assert!(!show_hidden());
    assert!(key(gdk::GDK_KEY_o, 0));
    assert_eq!(app().sort_mode.get(), 1);
    // Dialogs: a, A, r, F2, d, Delete, Ctrl+D (cancelled)
    select_name("a.txt");
    calls_clear();
    const DIALOG_KEYS: [c_int; 7] = [
        gdk::GDK_KEY_a,
        gdk::GDK_KEY_A,
        gdk::GDK_KEY_r,
        gdk::GDK_KEY_F2,
        gdk::GDK_KEY_d,
        gdk::GDK_KEY_Delete,
        gdk::GDK_KEY_KP_Delete,
    ];
    const DIALOGS: [&str; 7] = [
        "[dialog New File]",
        "[dialog New Folder]",
        "[dialog Rename File]",
        "[dialog Rename File]",
        "[dialog Delete File]",
        "[dialog Delete File]",
        "[dialog Delete File]",
    ];
    for (k, d) in DIALOG_KEYS.iter().zip(DIALOGS) {
        calls_clear();
        assert!(key(*k, 0));
        spin(60);
        assert_eq!(calls(), d);
    }
    calls_clear();
    assert!(key(gdk::GDK_KEY_d, CTRL));
    spin(60);
    assert_eq!(calls(), "[dialog Add Bookmark]");
    assert!(!key(gdk::GDK_KEY_D, SHIFT));
    // R and U: not rename, not undo
    calls_clear();
    assert!(!key(gdk::GDK_KEY_R, SHIFT));
    assert!(!key(gdk::GDK_KEY_U, SHIFT));
    spin(60);
    assert_eq!(calls(), "");
    // Ctrl+Enter on a file: nothing
    let shown = base_dir();
    assert!(key(gdk::GDK_KEY_Return, CTRL));
    spin(100);
    assert_eq!(base_dir(), shown);
    assert_eq!(calls(), "");
    assert!(key(gdk::GDK_KEY_r, CTRL)); // the notes' key: nothing here
                                        // e: a text file in the editor; not a picture
    calls_clear();
    assert!(key(gdk::GDK_KEY_e, 0));
    assert_eq!(calls(), "[editor a.txt]");
    assert!(!key(gdk::GDK_KEY_e, CTRL));
    select_name("pic.png");
    assert!(!key(gdk::GDK_KEY_e, 0));
    // The preview's kind when it shows the row
    let pic = at("pic.png");
    shows(Some(&pic), Some("pic.png"), FILE_KIND_TEXT);
    calls_clear();
    assert!(key(gdk::GDK_KEY_e, 0));
    assert_eq!(calls(), "[editor pic.png]"); // no seek: no video shown
    shows(None, None, FILE_KIND_TEXT);
    // Not a folder
    select_name("other");
    calls_clear();
    assert!(!key(gdk::GDK_KEY_e, 0));
    assert_eq!(calls(), "");
    // Space on an archive: its contents
    select_name("arch.zip");
    assert!(key(gdk::GDK_KEY_space, 0));
    assert!(sel_expanded());
    assert!(key(gdk::GDK_KEY_space, 0));
    // F on a file of a folder expanded: that folder
    select_name("other");
    assert!(key(gdk::GDK_KEY_space, 0));
    wait_children(&tree_nav_selected_row(app()).expect("a selection"));
    let o = find_row(&root_row(), "o.txt").expect("the row of o.txt");
    tree_nav_select(app(), &o);
    calls_clear();
    assert!(key(gdk::GDK_KEY_F, SHIFT));
    assert_eq!(calls(), "");
    assert_eq!(deep_folder(), "/other");
    assert!(!key(gdk::GDK_KEY_F, SHIFT | ALT));
    // Enter: open; on a folder Ctrl+Enter shows it
    select_name("sub");
    assert!(key(gdk::GDK_KEY_Return, CTRL));
    assert!(base_dir().ends_with("/sub"));
    // S and F: the selected folder or the file's, else the folder shown
    select_name("s.txt");
    calls_clear();
    assert!(key(gdk::GDK_KEY_F, SHIFT));
    assert_eq!(calls(), "");
    assert_eq!(deep_folder(), "/sub");
    assert!(!key(gdk::GDK_KEY_F, SHIFT | CTRL));
    let pages = n_pages();
    assert!(key(gdk::GDK_KEY_S, SHIFT));
    assert_eq!(n_pages(), pages + 1);
    assert!(!key(gdk::GDK_KEY_S, SHIFT | ALT));
    select_name("deep");
    calls_clear();
    assert!(key(gdk::GDK_KEY_F, SHIFT));
    assert_eq!(calls(), "");
    assert_eq!(deep_folder(), "/sub/deep");
    // BackSpace and Alt+Up: the parent; H and L: the history
    assert!(key(gdk::GDK_KEY_BackSpace, 0));
    assert_eq!(base_dir(), root());
    assert!(key(gdk::GDK_KEY_H, SHIFT));
    assert!(base_dir().ends_with("/sub"));
    assert!(key(gdk::GDK_KEY_L, SHIFT));
    assert_eq!(base_dir(), root());
    assert!(!key(gdk::GDK_KEY_L, SHIFT | CTRL));
    show("sub");
    assert!(key(gdk::GDK_KEY_Up, ALT));
    assert_eq!(base_dir(), root());
    assert!(!key(gdk::GDK_KEY_Up, ALT | CTRL));
    // u: undo
    let (from, to) = (at("m1"), at("m2"));
    // (the C ignored the result)
    let _ = std::fs::write(&from, "m");
    assert!(file_moves_rename(app(), from.as_bytes(), to.as_bytes()).is_ok());
    calls_clear();
    assert!(key(gdk::GDK_KEY_u, 0));
    assert!(calls().starts_with("[notice Renamed back to “m1”]"), "{}", calls());
    let _ = std::fs::remove_file(&from);
    // ?, Escape: the help; f: fullscreen
    assert!(key(gdk::GDK_KEY_question, 0));
    assert!(help_visible());
    assert!(!key(gdk::GDK_KEY_question, CTRL));
    assert!(key(gdk::GDK_KEY_Escape, 0));
    assert!(!help_visible());
    assert!(!key(gdk::GDK_KEY_Escape, 0));
    assert!(key(gdk::GDK_KEY_f, 0));
    assert!(FULLSCREEN.get());
    assert!(key(gdk::GDK_KEY_f, 0));
    assert!(!FULLSCREEN.get());
    // Ctrl+F, Ctrl+Alt+F: never fullscreen, in any mode
    for mode in [EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM, EDITOR_MODE_EMACS] {
        set_mode(mode);
        key(gdk::GDK_KEY_f, CTRL);
        set_nav_prefix(0);
        assert!(!FULLSCREEN.get());
        assert!(!key(gdk::GDK_KEY_f, CTRL | ALT)); // no navigation key: let through
        set_nav_prefix(0);
        assert!(!FULLSCREEN.get());
    }
    set_mode(EDITOR_MODE_NOTEPAD);
    // The key after Vim's Ctrl+W is the prefix's: i does not show the hidden files
    set_nav_prefix(NAV_PREFIX_CTRL_W);
    assert!(key(gdk::GDK_KEY_i, 0));
    assert!(!show_hidden());
    // The view switched: Ctrl+A bookmarks, Ctrl+U notes
    assert!(key(gdk::GDK_KEY_a, CTRL));
    assert_eq!(sidebar_view(), SIDEBAR_VIEW_BOOKMARKS);
    assert!(key(gdk::GDK_KEY_a, CTRL));
    assert_eq!(sidebar_view(), SIDEBAR_VIEW_FILES);
    assert!(key(gdk::GDK_KEY_u, CTRL));
    assert_eq!(sidebar_view(), SIDEBAR_VIEW_NOTES);
    // Not the files view: no file keys
    assert!(key(gdk::GDK_KEY_i, 0));
    assert!(!show_hidden());
    assert!(!key(gdk::GDK_KEY_H, SHIFT));
    assert!(!key(gdk::GDK_KEY_S, SHIFT));
    assert!(key(gdk::GDK_KEY_u, CTRL));
    assert_eq!(sidebar_view(), SIDEBAR_VIEW_FILES);
    assert!(!key(gdk::GDK_KEY_y, 0));
}

fn playing(s: &MediaStream) -> bool {
    s.is_playing()
}

/// The stream plays: only built with GStreamer (the program's own player);
/// GTK's own streams in the tests (GTK_MEDIA=none) never do
fn assert_plays(s: &MediaStream) {
    #[cfg(have_gstreamer)]
    assert!(playing(s));
    #[cfg(not(have_gstreamer))]
    let _ = s;
}

fn preview_keys() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    select_name("movie.mp4");
    let media = media_begin();
    // A video shown: space and p play it and pause it (no main loop in
    // between: the stream's own news, an error on this file, comes later);
    // not raw, not without a name
    let shown = at("movie.mp4");
    shows(Some(&at("movie.mp4")), Some("movie.mp4"), FILE_KIND_VIDEO);
    render_video_preview(app, b"movie.mp4", shown.as_bytes());
    assert!(press(gdk::GDK_KEY_space, 0));
    assert_plays(&media.video);
    assert!(press(gdk::GDK_KEY_p, 0));
    assert!(!playing(&media.video));
    assert!(press(gdk::GDK_KEY_P, SHIFT));
    assert_plays(&media.video);
    media.video.pause();
    assert_eq!(calls(), "");
    set_kind(FILE_KIND_AUDIO);
    // The audio player: no file loaded, nothing to play
    assert!(key(gdk::GDK_KEY_p, 0));
    assert!(!playing(&media.audio));
    // A file loaded: p plays it, then pauses it (no main loop in between:
    // the stream's own news, an error on this text, comes later)
    let song = at("song.ogg");
    // (the C ignored the result)
    let _ = std::fs::write(&song, "not a song");
    render_audio_preview(app, b"song.ogg", song.as_bytes());
    assert!(press(gdk::GDK_KEY_p, 0));
    assert_plays(&media.audio);
    assert!(press(gdk::GDK_KEY_p, 0));
    assert!(!playing(&media.audio));
    assert!(!playing(&media.video));
    assert_eq!(calls(), "");
    media_end(media);
    let _ = std::fs::remove_file(&song);
    preview_state::preview_state_set_raw(app, 1);
    assert!(!key(gdk::GDK_KEY_p, 0));
    preview_state::preview_state_set_raw(app, 0);
    shows(Some("/x/song.ogg"), None, FILE_KIND_AUDIO); // no name
    assert!(!key(gdk::GDK_KEY_p, 0));
    assert!(key(gdk::GDK_KEY_space, 0)); // taken all the same
                                         // m: raw, on a renderable kind only, the preview rendered again
    shows(Some("/x/b.md"), Some("b.md"), FILE_KIND_MARKDOWN);
    calls_clear();
    assert!(key(gdk::GDK_KEY_m, 0));
    assert_eq!(calls(), "[layout][stale]");
    assert!(preview_state::preview_state_raw(app) != 0);
    calls_clear();
    assert!(key(gdk::GDK_KEY_M, SHIFT));
    assert_eq!(calls(), "[layout][stale]");
    assert_eq!(preview_state::preview_state_raw(app), 0);
    shows(Some("/x/b.md"), None, FILE_KIND_MARKDOWN); // no name
    assert!(!key(gdk::GDK_KEY_m, 0));
    shows(Some("/x/b.bin"), Some("b.bin"), FILE_KIND_BINARY);
    assert!(!key(gdk::GDK_KEY_m, 0));
    assert_eq!(preview_state::preview_state_raw(app), 0);
    // + on a picture: its zoom
    set_kind(FILE_KIND_IMAGE);
    calls_clear();
    set_nav_prefix(1);
    assert!(key(gdk::GDK_KEY_plus, 0));
    assert_eq!(calls(), "[stale]");
    assert_eq!(preview_state::preview_state_zoom(app), 1.25);
    assert_eq!(nav_prefix(), 0);
    assert!(!key(gdk::GDK_KEY_plus, CTRL));
    // After Vim's Ctrl+W, + is the prefix's: no zoom
    set_mode(EDITOR_MODE_VIM);
    set_nav_prefix(NAV_PREFIX_CTRL_W);
    calls_clear();
    assert!(key(gdk::GDK_KEY_plus, 0));
    assert_eq!(calls(), "");
    assert_eq!(preview_state::preview_state_zoom(app), 1.25);
    set_mode(EDITOR_MODE_NOTEPAD);
    // Left on the video shown, the selected row's (sub/s.txt, a video for
    // the preview): a seek, taken by the real player with the file loaded
    // (seekable or not); without it, Left goes up to the folder
    let movie = at("movie.mp4");
    select_name("sub");
    assert!(key(gdk::GDK_KEY_Right, 0));
    wait_children(&tree_nav_selected_row(app).expect("a selection"));
    assert!(key(gdk::GDK_KEY_Right, 0));
    assert!(key(gdk::GDK_KEY_Down, 0));
    assert_eq!(selected(), "s.txt");
    let nested = at("sub/s.txt");
    shows(Some(&nested), Some("s.txt"), FILE_KIND_VIDEO);
    let media = media_begin();
    render_video_preview(app, b"s.txt", nested.as_bytes());
    calls_clear();
    assert!(key(gdk::GDK_KEY_Left, 0));
    assert_eq!(selected(), "s.txt");
    video_preview_stop(app); // no file: not taken
    assert!(key(gdk::GDK_KEY_Left, 0));
    assert_eq!(selected(), "sub");
    assert_eq!(calls(), "");
    assert!(key(gdk::GDK_KEY_Left, 0)); // folded again
    assert!(!sel_expanded());
    media_end(media);
    shows(Some(&movie), Some("movie.mp4"), FILE_KIND_VIDEO);
    // Not the row shown, or a prefix pending: no seek
    select_name("a.txt");
    calls_clear();
    assert!(key(gdk::GDK_KEY_Right, 0));
    assert_eq!(calls(), "");
    shows(None, None, FILE_KIND_TEXT);
}

fn unlock_and_views() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    select_name("sub");
    // After the game mode's unlock, Return or Space is eaten once
    app.game_mode_just_unlocked.set(true);
    assert!(key(gdk::GDK_KEY_space, 0));
    assert!(!app.game_mode_just_unlocked.get());
    assert!(!sel_expanded());
    app.game_mode_just_unlocked.set(true);
    assert!(key(gdk::GDK_KEY_Down, 0));
    assert!(!app.game_mode_just_unlocked.get());
    assert_ne!(selected(), "sub");
    // The bookmarks view's keys go to it; o sorts it
    explorer_set_view(app, SIDEBAR_VIEW_BOOKMARKS);
    calls_clear();
    assert!(key(gdk::GDK_KEY_a, 0));
    spin(60);
    assert_eq!(calls(), "[dialog Add Bookmark]");
    assert!(key(gdk::GDK_KEY_o, 0));
    // Ctrl+Enter on a bookmark of a folder: no folder row, nothing
    bookmarks_add_fixed_at(app, b"Sub", at("sub").as_bytes(), 0);
    assert_eq!(selected(), "Sub");
    let shown = base_dir();
    assert!(key(gdk::GDK_KEY_Return, CTRL));
    spin(100);
    assert_eq!(base_dir(), shown);
    // The notes view: r edits the note, F2 too
    explorer_set_view(app, SIDEBAR_VIEW_NOTES);
    assert!(key(gdk::GDK_KEY_F2, 0));
    assert!(key(gdk::GDK_KEY_o, 0));
    // The machines view: t its terminal
    explorer_set_view(app, SIDEBAR_VIEW_REMOTE);
    assert!(key(gdk::GDK_KEY_F5, 0));
}
