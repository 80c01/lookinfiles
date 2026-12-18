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

use crate::support::app::app_new;
use crate::support::display::{no_display, window};
use crate::support::media_test_files::{media_test_init, media_test_make, MediaTestKind};
use crate::support::{borrowed, cstr, iterate, owned, setenv, skip, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_types::{AppData, VirtualLayout};
use lookin::editor::editor::{editor_attach_tabs, editor_detach_tabs};
use lookin::editor::editor_notebooks::{editor_get_all_notebooks, editor_page_file};
use lookin::media::media_player::{media_player_get_track, media_player_track_labels, MEDIA_TRACK_AUDIO,
                                  MEDIA_TRACK_SUBTITLE};
use lookin::media::video::{render_video_preview, video_preview_free, video_preview_init, video_preview_toggle_play};
use lookin::media::video_tab::{video_tab_close_shown, video_tab_open, video_tab_open_in, video_tab_workspace_hidden,
                               video_tab_workspace_removed, video_tab_workspace_shown};
use lookin::preview::preview_state::preview_state_free;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint, c_void};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "video_tab",
    display: true,
    cases: &[
        ("open", open),
        ("keys", keys),
        ("error", error),
        ("close", close),
        ("workspaces", workspaces),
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

type W = *mut g::GtkWidget;
type S = *mut g::GtkMediaStream;

fn now() -> i64 {
    // SAFETY: a plain GLib call
    unsafe { glib::g_get_monotonic_time() }
}

fn idle() {
    if !iterate(false) {
        // SAFETY: a plain GLib call
        unsafe { glib::g_usleep(1000) };
    }
}

fn spin(ms: i64) {
    let end = now() + ms * 1000;
    while now() < end {
        idle();
    }
}

/// cond(data) within 10 s, the main loop running
fn poll_until<T: Copy>(cond: impl Fn(T) -> bool, data: T) -> bool {
    let end = now() + 10_000_000;
    while !cond(data) {
        if now() > end {
            return false;
        }
        idle();
    }
    true
}

fn is_a(o: *mut c_void, t: glib::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(o.cast(), t) != 0 }
}

fn find_named(root: W, name: &str) -> W {
    if root.is_null() {
        return null_mut();
    }
    // SAFETY: a live widget tree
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

fn path_of(name: &str) -> String {
    DIR.with_borrow(|d| format!("{d}/{name}"))
}

fn notebook_of(page: W) -> *mut g::GtkNotebook {
    // SAFETY: a live widget
    unsafe {
        let p = g::gtk_widget_get_parent(page);
        let nb = if p.is_null() { null_mut() } else { g::gtk_widget_get_ancestor(p, g::gtk_notebook_get_type()) };
        if !nb.is_null() && g::gtk_notebook_page_num(nb.cast(), page) >= 0 {
            nb.cast()
        } else {
            null_mut()
        }
    }
}

/// Item i of a GPtrArray
fn nth(a: *mut glib::GPtrArray, i: usize) -> *mut c_void {
    // SAFETY: a live array, i checked
    unsafe {
        assert!(i < (*a).len as usize);
        *(*a).pdata.add(i)
    }
}

fn len(a: *mut glib::GPtrArray) -> u32 {
    // SAFETY: a live array
    unsafe { (*a).len }
}

/// The first notebook of the editor panel shown, or NULL
fn editor_nb(app: *mut AppData) -> W {
    // SAFETY: the app; the array released here
    unsafe {
        let nbs = editor_get_all_notebooks(app);
        let nb = if (*nbs).len > 0 { nth(nbs.cast(), 0) as W } else { null_mut() };
        glib::g_ptr_array_unref(nbs.cast());
        nb
    }
}

fn n_pages(nb: W) -> c_int {
    // SAFETY: NULL or a notebook
    if nb.is_null() { 0 } else { unsafe { g::gtk_notebook_get_n_pages(nb.cast()) } }
}

/// The current page of nb
fn current(nb: W) -> W {
    // SAFETY: a notebook
    unsafe { g::gtk_notebook_get_nth_page(nb.cast(), g::gtk_notebook_get_current_page(nb.cast())) }
}

fn first_child(w: W) -> W {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_first_child(w) }
}

fn last_child(w: W) -> W {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_last_child(w) }
}

fn next(w: W) -> W {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_next_sibling(w) }
}

fn stream_of(root: W) -> S {
    // SAFETY: the tab's GtkVideo
    unsafe { g::gtk_video_get_media_stream(first_child(root).cast()) }
}

fn is_playing(s: S) -> bool {
    // SAFETY: a live stream
    unsafe { g::gtk_media_stream_get_playing(s) != 0 }
}

fn is_ended(s: S) -> bool {
    // SAFETY: a live stream
    unsafe { g::gtk_media_stream_get_ended(s) != 0 }
}

fn is_prepared(s: S) -> bool {
    // SAFETY: a live stream
    unsafe { g::gtk_media_stream_is_prepared(s) != 0 && g::gtk_media_stream_is_seeking(s) == 0 }
}

fn has_error(s: S) -> bool {
    // SAFETY: a live stream
    unsafe { !g::gtk_media_stream_get_error(s).is_null() }
}

fn has_tracks(s: S) -> bool {
    // SAFETY: a stream; the labels freed here
    unsafe {
        let labels = media_player_track_labels(s, MEDIA_TRACK_AUDIO);
        let two = !labels.is_null() && glib::g_strv_length(labels) == 2;
        glib::g_strfreev(labels);
        two
    }
}

fn track(s: S, kind: c_int) -> c_int {
    // SAFETY: a stream
    unsafe { media_player_get_track(s, kind) }
}

fn file_name(s: S) -> Option<String> {
    // SAFETY: a GtkMediaFile; the name handed over
    unsafe {
        let f = g::gtk_media_file_get_file(s.cast());
        if f.is_null() { None } else { owned(gio::g_file_get_basename(f)) }
    }
}

fn media_file(s: S) -> *mut gio::GFile {
    // SAFETY: a GtkMediaFile
    unsafe { g::gtk_media_file_get_file(s.cast()) }
}

fn page_file(page: W) -> Option<String> {
    // SAFETY: a page of a notebook
    unsafe { borrowed(editor_page_file(page)).map(str::to_string) }
}

fn label_text(w: W) -> Option<String> {
    // SAFETY: a label
    unsafe { borrowed(g::gtk_label_get_label(w.cast())).map(str::to_string) }
}

fn tooltip(w: W) -> Option<String> {
    // SAFETY: a live widget
    unsafe { borrowed(g::gtk_widget_get_tooltip_text(w)).map(str::to_string) }
}

fn visible(w: W) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn focus_in(win: W, w: W) -> bool {
    // SAFETY: the window and a widget
    unsafe {
        let focus = g::gtk_window_get_focus(win.cast());
        focus == w || g::gtk_widget_is_ancestor(focus, w) != 0
    }
}

fn grab_focus(w: W) {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_grab_focus(w) };
}

struct Fixture {
    app: *mut AppData,
    win: W,
    entry: W,
}

/// The window of the application, by hand: the explorer, the preview box
/// (the preview notebook: the preview's stack) and the editor panel in a
/// paned, an entry; the preview's player set up
fn fixture_init() -> Fixture {
    let app = app_new();
    // SAFETY: a zeroed AppData given its widgets, GTK started
    unsafe {
        (*app).num_workspaces = 2;
        let root = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        (*app).left_vbox = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        (*app).tree_view = g::gtk_button_new_with_label(c"tree".as_ptr());
        g::gtk_box_append((*app).left_vbox.cast(), (*app).tree_view);
        g::gtk_box_append(root.cast(), (*app).left_vbox);
        (*app).editor_paned = g::gtk_paned_new(g::GTK_ORIENTATION_HORIZONTAL);
        g::gtk_widget_set_hexpand((*app).editor_paned, 1);
        g::gtk_box_append(root.cast(), (*app).editor_paned);
        (*app).viewer_box = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        (*app).notebook = g::gtk_notebook_new();
        g::gtk_notebook_set_scrollable((*app).notebook.cast(), 1);
        g::gtk_widget_set_vexpand((*app).notebook, 1);
        (*app).preview_stack = g::gtk_stack_new();
        (*app).text_view = g::gtk_text_view_new();
        g::gtk_stack_add_named((*app).preview_stack.cast(), (*app).text_view, c"text".as_ptr());
        (*app).buffer = g::gtk_text_view_get_buffer((*app).text_view.cast()).cast();
        g::gtk_notebook_append_page((*app).notebook.cast(), (*app).preview_stack, g::gtk_label_new(c"Preview".as_ptr()));
        g::gtk_box_append((*app).viewer_box.cast(), (*app).notebook);
        (*app).editor_box = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_widget_set_hexpand((*app).editor_box, 1);
        g::gtk_paned_set_start_child((*app).editor_paned.cast(), (*app).viewer_box);
        g::gtk_paned_set_end_child((*app).editor_paned.cast(), (*app).editor_box);
        g::gtk_paned_set_shrink_start_child((*app).editor_paned.cast(), 0);
        g::gtk_paned_set_shrink_end_child((*app).editor_paned.cast(), 0);
        g::gtk_paned_set_position((*app).editor_paned.cast(), 450);
        let entry = g::gtk_entry_new();
        g::gtk_box_append(root.cast(), entry);
        video_preview_init(app);
        g::gtk_widget_set_size_request(root, 1000, 400);
        let win = window(root);
        (*app).window = win.cast();
        spin(50);
        Fixture { app, win, entry }
    }
}

fn fixture_free(f: &Fixture) {
    // SAFETY: the fixture's app and window
    unsafe {
        let app = f.app;
        for i in 0..2 {
            let ws = &mut (&mut (*app).workspaces)[i];
            if !ws.video_pages.is_null() {
                glib::g_ptr_array_unref(ws.video_pages);
                ws.video_pages = null_mut();
            }
            if !ws.editor_panel.is_null() {
                gobject::g_object_unref(ws.editor_panel.cast());
                ws.editor_panel = null_mut();
            }
        }
        video_preview_free(app);
        spin(50);
        if !(*app).preview_cancellable.is_null() {
            gobject::g_object_unref((*app).preview_cancellable.cast());
            (*app).preview_cancellable = null_mut();
        }
        preview_state_free(app);
        g::gtk_window_destroy(f.win.cast());
        spin(20);
        // Every tab gone with its page
        assert!((*app).video_pages.is_null() || (*(*app).video_pages).len == 0);
        if !(*app).video_pages.is_null() {
            glib::g_ptr_array_unref((*app).video_pages);
            (*app).video_pages = null_mut();
        }
        // app leaks: an idle of the editor panel may still hold it
    }
}

fn controllers(w: W) -> Vec<*mut g::GtkEventController> {
    let mut out = Vec::new();
    // SAFETY: a live widget; the list and items released here, the
    // controllers kept by the widget
    unsafe {
        let list = g::gtk_widget_observe_controllers(w);
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i);
            out.push(c.cast());
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(list.cast());
    }
    out
}

/// key to the tab (its capture controller); TRUE if taken
fn key(root: W, keyval: c_int, state: gdk::GdkModifierType) -> bool {
    let mut ret: glib::gboolean = 0;
    let mut found = 0;
    // SAFETY: a plain GType getter
    let t = unsafe { g::gtk_event_controller_key_get_type() };
    for c in controllers(root) {
        if is_a(c.cast(), t) {
            // SAFETY: a live key controller; its signal's arguments and return place
            unsafe {
                assert_eq!(g::gtk_event_controller_get_propagation_phase(c), g::GTK_PHASE_CAPTURE);
                gobject::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint,
                                               state, &mut ret as *mut glib::gboolean);
            }
            found += 1;
        }
    }
    assert_eq!(found, 1);
    ret != 0
}

/// The label's gesture of that button
fn gesture(label: W, button: c_int) -> *mut g::GtkGesture {
    let mut found = null_mut();
    // SAFETY: a plain GType getter
    let t = unsafe { g::gtk_gesture_click_get_type() };
    for c in controllers(label) {
        // SAFETY: a click gesture is a single gesture
        if is_a(c.cast(), t) && unsafe { g::gtk_gesture_single_get_button(c.cast()) } == button as c_uint {
            found = c.cast();
        }
    }
    found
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

fn tab_open(app: *mut AppData, name: Option<&str>, path: Option<&str>) {
    let (n, p) = (name.map(cstr), path.map(cstr));
    // SAFETY: app NULL or an AppData; the strings NULL or live
    unsafe {
        video_tab_open(app, n.as_ref().map_or(null(), |c| c.as_ptr()), p.as_ref().map_or(null(), |c| c.as_ptr()))
    };
}

fn open_in(app: *mut AppData, path: Option<&str>, nb: *mut g::GtkNotebook) -> W {
    let p = path.map(cstr);
    // SAFETY: app NULL or an AppData; the path NULL or live; nb NULL or a notebook
    unsafe { video_tab_open_in(app, p.as_ref().map_or(null(), |c| c.as_ptr()), nb) }
}

fn close_shown(app: *mut AppData) -> bool {
    // SAFETY: app NULL or an AppData
    unsafe { video_tab_close_shown(app) != 0 }
}

fn video_pages(app: *mut AppData) -> *mut glib::GPtrArray {
    // SAFETY: the app
    unsafe { (*app).video_pages }
}

fn open() {
    if !setup() {
        return;
    }
    let f = fixture_init();
    let app = f.app;
    // The preview's player playing: paused by the tab
    let clip = path_of("clip.mkv");
    let (cn, cp) = (cstr("clip.mkv"), cstr(&clip));
    // SAFETY: the app
    let pv = unsafe {
        render_video_preview(app, cn.as_ptr(), cp.as_ptr());
        g::gtk_video_get_media_stream(find_named((*app).preview_stack, "video-player").cast())
    };
    assert!(poll_until(is_prepared, pv));
    // SAFETY: the app
    unsafe { video_preview_toggle_play(app) };
    assert!(is_playing(pv));

    let movie = path_of("movie.mkv");
    tab_open(app, Some("a long name for the movie file.mkv"), Some(&movie));
    let mut nb = editor_nb(app);
    assert!(!nb.is_null());
    assert_eq!(n_pages(nb), 1);
    // SAFETY: the app
    assert_eq!(n_pages(unsafe { (*app).notebook }), 1);
    let root = current(nb);
    assert_eq!(page_file(root).as_deref(), Some(movie.as_str()));
    // SAFETY: the tab's widgets
    unsafe {
        assert!(g::gtk_widget_has_css_class(root, c"video-tab".as_ptr()) != 0);
        assert!(g::gtk_widget_get_hexpand(root) != 0 && g::gtk_widget_get_vexpand(root) != 0);
        assert_eq!(len(video_pages(app)), 1);
        assert!(nth(video_pages(app), 0) as W == root);
        assert!(g::gtk_notebook_get_tab_reorderable(nb.cast(), root) != 0);
    }
    // Its player: the focus, its own stream (the preview keeps its file),
    // no autoplay of its own
    let video = first_child(root);
    // SAFETY: the tab's widgets
    unsafe {
        assert!(is_a(video.cast(), g::gtk_video_get_type()));
        assert!(g::gtk_video_get_autoplay(video.cast()) == 0);
        assert!(g::gtk_widget_get_focusable(video) != 0);
    }
    assert!(focus_in(f.win, video));
    let s = stream_of(root);
    assert!(s != pv);
    // SAFETY: a live object
    assert_eq!(unsafe { borrowed(gobject::g_type_name((*(*s.cast::<gobject::GTypeInstance>()).g_class).g_type)) },
               Some("MediaPlayer"));
    assert_eq!(file_name(s).as_deref(), Some("movie.mkv"));
    // The label: the icon, the name (24 characters at most), the path
    // SAFETY: the tab's label widgets
    let text = unsafe {
        let label = g::gtk_notebook_get_tab_label(nb.cast(), root);
        assert_eq!(tooltip(label).as_deref(), Some(movie.as_str()));
        let icon = first_child(label);
        assert!(is_a(icon.cast(), g::gtk_image_get_type()));
        let text = next(icon);
        assert_eq!(label_text(text).as_deref(), Some("a long name for the movie file.mkv"));
        assert_eq!(g::gtk_label_get_width_chars(text.cast()), 24);
        assert_eq!(g::gtk_label_get_max_width_chars(text.cast()), 24);
        assert_eq!(g::gtk_label_get_ellipsize(text.cast()), gtk4::pango::ffi::PANGO_ELLIPSIZE_END);
        assert!(!gesture(label, gdk::GDK_BUTTON_MIDDLE).is_null());
        assert!(!gesture(label, gdk::GDK_BUTTON_SECONDARY).is_null());
        text
    };
    // The bar: the path, the track menu, the error line hidden
    let bar = next(video);
    // SAFETY: the tab's bar widgets
    let status = unsafe {
        assert!(g::gtk_widget_has_css_class(bar, c"video-tab-bar".as_ptr()) != 0);
        let wh = first_child(bar);
        assert_eq!(label_text(wh).as_deref(), Some(movie.as_str()));
        assert_eq!(g::gtk_label_get_ellipsize(wh.cast()), gtk4::pango::ffi::PANGO_ELLIPSIZE_START);
        assert_eq!(
            tooltip(wh).as_deref(),
            Some("Space: play / pause; Left / Right: 5 s back / forward; Home: start; a: next audio track; s: next subtitles")
        );
        let status = last_child(bar);
        assert!(is_a(status.cast(), g::gtk_label_get_type()));
        assert!(!visible(status));
        assert!(g::gtk_widget_get_prev_sibling(status) != wh); // the track menu between
        status
    };

    // The preview's player paused; the tab played once prepared
    assert!(!is_playing(pv));
    assert!(poll_until(is_playing, s));
    assert!(!visible(status));

    // Another file: a tab of its own (a short name keeps its width); the
    // first one out of sight: paused
    grab_focus(f.entry);
    tab_open(app, Some("clip.mkv"), Some(&clip));
    let root2 = current(nb);
    assert!(root2 != root);
    // SAFETY: the tab's label widgets
    unsafe {
        let text2 = next(first_child(g::gtk_notebook_get_tab_label(nb.cast(), root2)));
        assert_eq!(g::gtk_label_get_width_chars(text2.cast()), 8);
    }
    assert!(poll_until(is_playing, stream_of(root2)));
    assert!(!is_playing(s));
    // The same file again: shown (another name), not opened again nor
    // played
    tab_open(app, Some("other name.mkv"), Some(&movie));
    assert!(current(nb) == root);
    assert_eq!(n_pages(nb), 2);
    assert_eq!(len(video_pages(app)), 2);
    assert_eq!(label_text(text).as_deref(), Some("a long name for the movie file.mkv"));
    assert!(focus_in(f.win, video));
    spin(200);
    assert!(!is_playing(s));
    // Two opened at once: the first out of sight before it is ready, not
    // played once ready
    let notes = path_of("notes.mkv");
    while len(video_pages(app)) > 0 {
        // each closed, its player focused
        grab_focus(first_child(nth(video_pages(app), 0) as W));
        assert!(close_shown(app));
    }
    tab_open(app, Some("movie.mkv"), Some(&movie));
    nb = editor_nb(app);
    let first = current(nb);
    tab_open(app, Some("notes.mkv"), Some(&notes));
    let s1 = stream_of(first);
    assert!(poll_until(is_prepared, s1));
    spin(200);
    assert!(!is_playing(s1));
    fixture_free(&f);
}

/// The stream's timestamp once a seek lands on it (at most 10 s): the seek
/// runs on, and prepared stays TRUE through it
fn timestamp_after_seek(s: S, want: i64) -> i64 {
    let end = now() + 10_000_000;
    // SAFETY: a live stream
    let ts = || unsafe { g::gtk_media_stream_get_timestamp(s) };
    // SAFETY: a live stream
    while (unsafe { g::gtk_media_stream_is_seeking(s) } != 0 || ts() != want) && now() < end {
        idle();
    }
    ts()
}

fn keys() {
    if !setup() {
        return;
    }
    let f = fixture_init();
    let movie = path_of("movie.mkv");
    tab_open(f.app, Some("movie.mkv"), Some(&movie));
    let root = current(editor_nb(f.app));
    let s = stream_of(root);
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
    // SAFETY: a live stream
    unsafe { g::gtk_media_stream_seek(s, 3800000) };
    assert!(poll_until(is_prepared, s));
    // SAFETY: a live stream
    unsafe { g::gtk_media_stream_play(s) };
    let end = now() + 10_000_000;
    while !is_ended(s) && now() < end {
        iterate(false);
    }
    assert!(is_ended(s));
    assert!(key(root, gdk::GDK_KEY_space, 0));
    assert!(is_playing(s));
    assert!(!is_ended(s));
    // The tracks (while playing): the next audio track, the subtitles
    assert!(poll_until(has_tracks, s));
    let audio = track(s, MEDIA_TRACK_AUDIO);
    assert!(key(root, gdk::GDK_KEY_a, 0));
    assert_eq!(track(s, MEDIA_TRACK_AUDIO), (audio + 1) % 2);
    let sub_before = track(s, MEDIA_TRACK_SUBTITLE);
    assert!(key(root, gdk::GDK_KEY_s, 0));
    assert!(poll_until(|s| track(s, MEDIA_TRACK_SUBTITLE) != sub_before, s));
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
    // SAFETY: a live stream
    unsafe { g::gtk_media_stream_pause(s) };
    fixture_free(&f);
}

fn error() {
    if !setup() {
        return;
    }
    let f = fixture_init();
    let notes = path_of("notes.mkv");
    tab_open(f.app, Some("notes.mkv"), Some(&notes));
    let root = current(editor_nb(f.app));
    let s = stream_of(root);
    assert!(poll_until(has_error, s));
    spin(50);
    let status = last_child(last_child(root));
    assert!(visible(status));
    let text = label_text(status).unwrap();
    assert!(text.starts_with("Playback error: "));
    // SAFETY: the stream's error
    let message = unsafe { borrowed((*g::gtk_media_stream_get_error(s)).message) }.unwrap();
    assert_eq!(&text["Playback error: ".len()..], message);
    assert!(!is_playing(s));
    // Keys on a stream that cannot seek: taken, nothing moves
    assert!(key(root, gdk::GDK_KEY_Right, 0));
    assert!(key(root, gdk::GDK_KEY_Home, 0));
    // SAFETY: a live stream
    assert_eq!(unsafe { g::gtk_media_stream_get_timestamp(s) }, 0);
    fixture_free(&f);
}

unsafe extern "C" fn on_gone(data: *mut c_void, _was: *mut gobject::GObject) {
    // SAFETY: data is the case's flag
    unsafe { *(data as *mut bool) = true };
}

fn close() {
    let mut gone = false;
    if !setup() {
        return;
    }
    let f = fixture_init();
    let app = f.app;
    let movie = path_of("movie.mkv");
    let clip = path_of("clip.mkv");
    // SAFETY: the app
    let pnb: *mut g::GtkNotebook = unsafe { (*app).notebook.cast() };
    // Nothing to close
    assert!(!close_shown(app));
    // The tab with the focus: stopped (the pipeline gone), forgotten
    tab_open(app, Some("movie.mkv"), Some(&movie));
    let mut nb = editor_nb(app);
    let mut root = current(nb);
    // SAFETY: our reference
    let mut s: S = unsafe { gobject::g_object_ref(stream_of(root).cast()).cast() };
    assert!(poll_until(is_playing, s));
    assert!(close_shown(app));
    assert!(!is_playing(s));
    assert!(media_file(s).is_null());
    // SAFETY: our reference
    unsafe { gobject::g_object_unref(s.cast()) };
    assert_eq!(len(video_pages(app)), 0);
    assert_eq!(n_pages(editor_nb(app)), 0);
    assert!(!close_shown(app));
    // Without the focus: not the editor panel's; the preview notebook's
    // page shown
    tab_open(app, Some("movie.mkv"), Some(&movie));
    nb = editor_nb(app);
    root = current(nb);
    grab_focus(f.entry);
    assert!(!close_shown(app));
    let in_preview = open_in(app, Some(&clip), pnb);
    assert!(notebook_of(in_preview) == pnb);
    // SAFETY: the app's widgets
    unsafe {
        assert_eq!(g::gtk_notebook_get_current_page(pnb), 1);
        g::gtk_notebook_set_current_page(pnb, 0);
        spin(50);
        assert!(!close_shown(app)); // not the page shown
        g::gtk_notebook_set_current_page(pnb, 1);
        g::gtk_widget_set_visible((*app).viewer_box, 0);
        assert!(!close_shown(app)); // shown, but out of sight
        g::gtk_widget_set_visible((*app).viewer_box, 1);
    }
    spin(50);
    assert!(close_shown(app));
    assert_eq!(n_pages(pnb.cast()), 1);
    assert_eq!(n_pages(nb), 1);
    assert_eq!(len(video_pages(app)), 1);
    // A middle click on its label
    // SAFETY: the tab's label and its gesture
    unsafe {
        let label = g::gtk_notebook_get_tab_label(nb.cast(), root);
        gobject::g_signal_emit_by_name(gesture(label, gdk::GDK_BUTTON_MIDDLE).cast(), c"released".as_ptr(), 1 as c_int,
                                       2.0f64, 2.0f64);
    }
    assert_eq!(len(video_pages(app)), 0);
    assert_eq!(n_pages(editor_nb(app)), 0);
    // Its page taken out of the notebook (destroyed): forgotten, stopped
    root = open_in(app, Some(&clip), pnb);
    // SAFETY: our reference
    s = unsafe { gobject::g_object_ref(stream_of(root).cast()).cast() };
    assert!(poll_until(is_prepared, s));
    // SAFETY: the stream, the page, the notebook; gone outlives the page
    unsafe {
        g::gtk_media_stream_play(s);
        assert_eq!(len(video_pages(app)), 1);
        gobject::g_object_weak_ref(root.cast(), Some(on_gone), (&mut gone as *mut bool).cast());
        g::gtk_notebook_remove_page(pnb, 1);
    }
    assert!(gone);
    assert_eq!(len(video_pages(app)), 0);
    assert!(!is_playing(s));
    assert!(media_file(s).is_null());
    // SAFETY: our reference
    unsafe { gobject::g_object_unref(s.cast()) };
    fixture_free(&f);
}

fn ws(app: *mut AppData, i: usize) -> *mut VirtualLayout {
    // SAFETY: the app's workspaces
    unsafe { std::ptr::addr_of_mut!((*app).workspaces[i]) }
}

/// The other workspace shown, as workspace.c does
fn switch_ws(f: &Fixture) {
    let app = f.app;
    // SAFETY: the app and its workspaces
    unsafe {
        let cur = (*app).current_ws as usize;
        video_tab_workspace_hidden(app, ws(app, cur));
        (*ws(app, cur)).editor_panel = editor_detach_tabs(app);
        (*app).current_ws = (1 - cur) as c_int;
        let panel = (*ws(app, 1 - cur)).editor_panel;
        (*ws(app, 1 - cur)).editor_panel = null_mut();
        editor_attach_tabs(app, null_mut(), panel);
        video_tab_workspace_shown(app, ws(app, 1 - cur));
    }
}

fn workspaces() {
    if !setup() {
        return;
    }
    let f = fixture_init();
    let app = f.app;
    let movie = path_of("movie.mkv");
    let clip = path_of("clip.mkv");
    let notes = path_of("notes.mkv");
    let dir = DIR.with_borrow(|d| d.clone());
    // SAFETY: the app
    let pnb: *mut g::GtkNotebook = unsafe { (*app).notebook.cast() };
    // open_in: not a video, no notebook; a tab paused, movable
    assert!(open_in(app, Some(&dir), pnb).is_null());
    assert!(open_in(app, Some(&movie), null_mut()).is_null());
    assert!(video_pages(app).is_null());
    let a = open_in(app, Some(&movie), pnb);
    assert!(!a.is_null());
    assert!(notebook_of(a) == pnb);
    assert_eq!(page_file(a).as_deref(), Some(movie.as_str()));
    // SAFETY: the notebook and its pages
    unsafe { assert!(g::gtk_notebook_get_tab_reorderable(pnb, a) != 0) };
    let b = open_in(app, Some(&clip), pnb);
    let sa = stream_of(a);
    // SAFETY: the notebook
    unsafe { g::gtk_notebook_set_current_page(pnb, 1) };
    assert!(poll_until(is_prepared, sa));
    spin(100);
    assert!(!is_playing(sa));
    // Again: the same tab, moved to the notebook asked
    assert!(open_in(app, Some(&movie), pnb) == a);
    assert_eq!(n_pages(pnb.cast()), 3);
    tab_open(app, Some("notes.mkv"), Some(&notes)); // the editor panel's notebook
    let enb = editor_nb(app);
    assert_eq!(page_file(current(enb)).as_deref(), Some(notes.as_str()));
    assert!(open_in(app, Some(&movie), enb.cast()) == a);
    assert!(notebook_of(a) == enb.cast());
    assert_eq!(n_pages(pnb.cast()), 2);
    assert!(open_in(app, Some(&movie), pnb) == a);
    assert!(notebook_of(a) == pnb);
    assert_eq!(len(video_pages(app)), 3);
    // Hidden with the workspace: out of the notebook (paused), kept in
    // order; the editor panel's go with the panel
    // SAFETY: the notebook, the stream
    unsafe {
        g::gtk_notebook_set_current_page(pnb, 2);
        spin(50);
        g::gtk_media_stream_play(sa);
    }
    assert!(is_playing(sa));
    switch_ws(&f);
    assert!(!is_playing(sa));
    assert_eq!(n_pages(pnb.cast()), 1);
    // SAFETY: the workspace
    let kept = unsafe { (*ws(app, 0)).video_pages };
    assert_eq!(len(kept), 2);
    assert!(nth(kept, 0) as W == b);
    assert!(nth(kept, 1) as W == a);
    // SAFETY: the workspace
    assert!(!unsafe { (*ws(app, 0)).editor_panel }.is_null());
    assert!(editor_nb(app).is_null());
    assert_eq!(len(video_pages(app)), 3);
    // Opened while its workspace is hidden: a new tab here, the kept one
    // closed
    let c = open_in(app, Some(&clip), pnb);
    assert!(notebook_of(c) == pnb); // (b freed: c may take its address)
    assert_eq!(len(kept), 1);
    assert_eq!(len(video_pages(app)), 3);
    // A tab of a hidden editor panel: video_tab_open closes it there and
    // opens it here
    tab_open(app, Some("notes.mkv"), Some(&notes));
    let d2 = current(editor_nb(app));
    assert!(notebook_of(d2) == editor_nb(app).cast());
    assert_eq!(n_pages(enb), 0);
    assert_eq!(len(video_pages(app)), 3); // a, c, d2
    // Shown again: the kept tabs appended, movable
    switch_ws(&f);
    // SAFETY: the app's workspaces and notebook
    unsafe {
        assert!((*ws(app, 0)).video_pages.is_null());
        assert_eq!(n_pages(pnb.cast()), 2);
        assert!(g::gtk_notebook_get_nth_page(pnb, 1) == a);
        assert!(g::gtk_notebook_get_tab_reorderable(pnb, a) != 0);
        assert!(g::gtk_notebook_get_tab_detachable(pnb, a) != 0);
        assert!(!g::gtk_notebook_get_tab_label(pnb, a).is_null());
        assert_eq!(len((*ws(app, 1)).video_pages), 1); // c
        // Removed: the shown workspace's preview tabs closed with it
        video_tab_workspace_removed(app, ws(app, 0));
        assert!((*ws(app, 0)).video_pages.is_null());
        assert_eq!(n_pages(pnb.cast()), 1);
        assert_eq!(len(video_pages(app)), 2); // c, d2
        // Another one's: its kept tabs dropped
        video_tab_workspace_removed(app, ws(app, 1));
        assert!((*ws(app, 1)).video_pages.is_null());
        assert_eq!(len(video_pages(app)), 1); // d2, in its panel
        video_tab_workspace_removed(app, ws(app, 1));
        if !(*ws(app, 1)).editor_panel.is_null() {
            gobject::g_object_unref((*ws(app, 1)).editor_panel.cast());
            (*ws(app, 1)).editor_panel = null_mut();
        }
    }
    assert_eq!(len(video_pages(app)), 0);
    fixture_free(&f);
}

fn null_case() {
    if no_display() {
        return;
    }
    tab_open(null_mut(), Some("a.mkv"), Some("/a.mkv"));
    assert!(open_in(null_mut(), Some("/a.mkv"), null_mut()).is_null());
    assert!(!close_shown(null_mut()));
    // SAFETY: NULL allowed
    unsafe {
        video_tab_workspace_hidden(null_mut(), null_mut());
        video_tab_workspace_shown(null_mut(), null_mut());
        video_tab_workspace_removed(null_mut(), null_mut());
    }
    // No notebook: nothing opened
    let bare = app_new();
    tab_open(bare, Some("a.mkv"), Some("/a.mkv"));
    assert!(video_pages(bare).is_null());
    assert!(!close_shown(bare));
    // SAFETY: a bare app and its workspaces
    unsafe {
        video_tab_workspace_hidden(bare, ws(bare, 0));
        video_tab_workspace_shown(bare, ws(bare, 0));
        video_tab_workspace_removed(bare, ws(bare, 0));
        assert!((*ws(bare, 0)).video_pages.is_null());
        (*bare).notebook = gobject::g_object_ref_sink(g::gtk_notebook_new().cast()).cast();
    }
    tab_open(bare, None, Some("/a.mkv"));
    tab_open(bare, Some("a.mkv"), None);
    assert!(video_pages(bare).is_null());
    // SAFETY: the bare app
    assert!(open_in(bare, None, unsafe { (*bare).notebook.cast() }).is_null());
    // SAFETY: our reference and the bare app
    unsafe {
        gobject::g_object_unref((*bare).notebook.cast());
        glib::g_free(bare.cast());
    }
}
