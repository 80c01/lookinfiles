//! editor_dunnet, on the real editor: the *dungeon* buffer tab opened
//! (Emacs mode, the game's opening and its prompt, no line numbers, word
//! wrap), opened again (the same tab, the game kept); a command typed and
//! run with Return (the reply and a new prompt, the history), the prompt
//! protected from Backspace and Delete, Home and C-a stopping after the
//! prompt, Up / M-p and Down / M-n walking the history, typing in the
//! transcript jumping to the prompt, a finished game restarted by opening
//! again. Needs a display: skipped without one.

use lookin::core::app_types::app_static;
use crate::support::display::{self, no_display};
use crate::support::{cstr, owned, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::{GtkTextIter, GtkWidget};
use gtk4::gdk::ffi as gdk;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor_defs::EDITOR_MODE_EMACS;
use lookin::games::editor_dunnet::*;
use std::ffi::c_int;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "editor_dunnet",
    display: true,
    cases: &[("open", open), ("command", command), ("history", history), ("restart", restart)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

struct World {
    app: *mut AppData,
    win: *mut GtkWidget,
}

fn spin(ms: u64) {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    while std::time::Instant::now() < end {
        if !crate::support::iterate(false) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

fn world_init() -> World {
    // SAFETY: a zeroed AppData (as g_new0) with its notebook; GTK initialized
    unsafe {
        let app = crate::support::app::app_new();
        crate::support::app::with_notebook(app);
        g::gtk_widget_set_size_request((*app).notebook.ptr(), 600, 400);
        g::gtk_notebook_append_page((*app).notebook.ptr().cast(), g::gtk_label_new(c"preview".as_ptr()), g::gtk_label_new(c"Preview".as_ptr()));
        let win = display::window((*app).notebook.ptr());
        (*app).window.set_ptr(win.cast());
        World { app, win }
    }
}

fn world_free(w: &World) {
    // SAFETY: the window of the world
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    spin(50);
    // app and its tabs kept: the editor's closures may still hold them
}

fn iter() -> GtkTextIter {
    // SAFETY: a text iterator is plain data, set by GTK before use
    unsafe { std::mem::zeroed() }
}

fn all_text(tab: *mut EditorTab) -> String {
    let (mut a, mut b) = (iter(), iter());
    // SAFETY: a live tab's buffer; the text is handed over
    unsafe {
        g::gtk_text_buffer_get_bounds((*tab).buffer.ptr(), &mut a, &mut b);
        owned(g::gtk_text_buffer_get_text((*tab).buffer.ptr(), &a, &b, 1)).unwrap()
    }
}

fn cursor(tab: *mut EditorTab) -> c_int {
    let mut it = iter();
    // SAFETY: a live tab's buffer
    unsafe {
        g::gtk_text_buffer_get_iter_at_mark((*tab).buffer.ptr(), &mut it, g::gtk_text_buffer_get_insert((*tab).buffer.ptr()));
        g::gtk_text_iter_get_offset(&it)
    }
}

fn prompt_at(tab: *mut EditorTab) -> c_int {
    let mut it = iter();
    // SAFETY: a live tab's buffer and its mark
    unsafe {
        g::gtk_text_buffer_get_iter_at_mark((*tab).buffer.ptr(), &mut it, g::gtk_text_buffer_get_mark((*tab).buffer.ptr(), c"dunnet_prompt".as_ptr()));
        g::gtk_text_iter_get_offset(&it)
    }
}

fn input(tab: *mut EditorTab) -> String {
    let (mut a, mut b) = (iter(), iter());
    // SAFETY: a live tab's buffer and its mark; the text is handed over
    unsafe {
        g::gtk_text_buffer_get_iter_at_mark((*tab).buffer.ptr(), &mut a, g::gtk_text_buffer_get_mark((*tab).buffer.ptr(), c"dunnet_prompt".as_ptr()));
        g::gtk_text_buffer_get_end_iter((*tab).buffer.ptr(), &mut b);
        owned(g::gtk_text_buffer_get_text((*tab).buffer.ptr(), &a, &b, 1)).unwrap()
    }
}

fn insert(tab: *mut EditorTab, text: &str) {
    let t = cstr(text);
    // SAFETY: a live tab's buffer, a C string
    unsafe { g::gtk_text_buffer_insert_at_cursor((*tab).buffer.ptr(), t.as_ptr(), -1) };
}

fn key(tab: *mut EditorTab, keyval: c_int, state: u32) -> bool {
    editor_dunnet_handle_key(&crate::support::editor::tab_rc(tab), keyval as u32, state) != 0
}

fn run_command(tab: *mut EditorTab, cmd: &str) {
    insert(tab, cmd);
    assert!(key(tab, gdk::GDK_KEY_Return, 0));
}

fn place(tab: *mut EditorTab, offset: c_int) {
    let mut it = iter();
    // SAFETY: a live tab's buffer
    unsafe {
        g::gtk_text_buffer_get_iter_at_offset((*tab).buffer.ptr(), &mut it, offset);
        g::gtk_text_buffer_place_cursor((*tab).buffer.ptr(), &it);
    }
}

fn chars(text: &str) -> c_int {
    text.chars().count() as c_int
}

fn char_count(tab: *mut EditorTab) -> c_int {
    // SAFETY: a live tab's buffer
    unsafe { g::gtk_text_buffer_get_char_count((*tab).buffer.ptr()) }
}

fn modified(tab: *mut EditorTab) -> bool {
    // SAFETY: a live tab's buffer
    unsafe { g::gtk_text_buffer_get_modified((*tab).buffer.ptr()) != 0 }
}

fn open() {
    if no_display() {
        return;
    }
    let w = world_init();
    // SAFETY (the calls of the case): the world's AppData, the tabs
    unsafe {
        let tab = crate::support::editor::raw(editor_dunnet_open(app_static(w.app)));
        assert!(!tab.is_null());
        assert!(editor_dunnet_is_dungeon(&crate::support::editor::tab_rc(tab)) != 0);
        assert_eq!(crate::support::text(&(*tab).name).as_deref(), Some("*dungeon*"));
        assert_eq!((*tab).mode.get(), EDITOR_MODE_EMACS);
        assert_eq!(g::gtk_text_view_get_wrap_mode((*tab).view.ptr().cast()), g::GTK_WRAP_WORD_CHAR);
        let text = all_text(tab);
        assert!(text.starts_with("Dead end\n"));
        assert!(text.ends_with("\n>"));
        assert_eq!(prompt_at(tab), chars(&text));
        assert_eq!(cursor(tab), prompt_at(tab));
        assert!(!modified(tab));
        // Again: the same tab, the game going on
        run_command(tab, "get shovel");
        let before = all_text(tab);
        assert!(crate::support::editor::raw(editor_dunnet_open(app_static(w.app))) == tab);
        let after = all_text(tab);
        assert_eq!(before, after);
        // Another buffer is not the dungeon
        let other = EditorTab::new_tab();
        other.buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        assert!(editor_dunnet_is_dungeon(&other) == 0);
        assert!(!key(EditorTab::as_raw(&other), gdk::GDK_KEY_Return, 0));
        glib::gobject_ffi::g_object_unref(other.buffer.ptr().cast());
    }
    world_free(&w);
}

fn command() {
    if no_display() {
        return;
    }
    let w = world_init();
    // SAFETY: the world's AppData
    let tab = unsafe { crate::support::editor::raw(editor_dunnet_open(app_static(w.app))) };
    let prompt = prompt_at(tab);
    run_command(tab, "get shovel");
    let text = all_text(tab);
    assert!(text.contains(">get shovel\nTaken.\n>"));
    assert!(text.ends_with("Taken.\n>"));
    assert_eq!(prompt_at(tab), chars(&text));
    assert!(prompt_at(tab) > prompt);
    assert_eq!(cursor(tab), prompt_at(tab));
    assert!(!modified(tab));
    // Backspace and Delete stop at the prompt; after it, the editor's
    assert!(key(tab, gdk::GDK_KEY_BackSpace, 0));
    insert(tab, "ab");
    assert!(!key(tab, gdk::GDK_KEY_BackSpace, 0));
    place(tab, prompt_at(tab) - 1);
    assert!(key(tab, gdk::GDK_KEY_Delete, 0));
    assert!(key(tab, gdk::GDK_KEY_d, gdk::GDK_CONTROL_MASK));
    assert!(key(tab, gdk::GDK_KEY_k, gdk::GDK_CONTROL_MASK));
    assert!(key(tab, gdk::GDK_KEY_d, gdk::GDK_ALT_MASK));
    place(tab, prompt_at(tab));
    assert!(!key(tab, gdk::GDK_KEY_Delete, 0));
    // A selection reaching into the transcript
    let (mut a, mut b) = (iter(), iter());
    // SAFETY: the tab's buffer
    unsafe {
        g::gtk_text_buffer_get_iter_at_offset((*tab).buffer.ptr(), &mut a, prompt_at(tab) - 3);
        g::gtk_text_buffer_get_end_iter((*tab).buffer.ptr(), &mut b);
        g::gtk_text_buffer_select_range((*tab).buffer.ptr(), &a, &b);
    }
    assert!(key(tab, gdk::GDK_KEY_BackSpace, 0));
    assert!(key(tab, gdk::GDK_KEY_w, gdk::GDK_CONTROL_MASK));
    // Home and C-a: after the prompt on its line, the editor's elsewhere
    place(tab, char_count(tab));
    assert!(key(tab, gdk::GDK_KEY_Home, 0));
    assert_eq!(cursor(tab), prompt_at(tab));
    place(tab, char_count(tab));
    assert!(key(tab, gdk::GDK_KEY_A, gdk::GDK_CONTROL_MASK));
    assert_eq!(cursor(tab), prompt_at(tab));
    place(tab, 2);
    assert!(!key(tab, gdk::GDK_KEY_Home, 0));
    assert_eq!(cursor(tab), 2);
    // Typing in the transcript jumps to the end
    assert!(!key(tab, gdk::GDK_KEY_x, 0));
    assert_eq!(cursor(tab), char_count(tab));
    place(tab, 2);
    assert!(!key(tab, gdk::GDK_KEY_y, gdk::GDK_CONTROL_MASK));
    assert_eq!(cursor(tab), char_count(tab));
    place(tab, 2);
    assert!(!key(tab, gdk::GDK_KEY_Left, 0));
    assert_eq!(cursor(tab), 2);
    world_free(&w);
}

fn history() {
    if no_display() {
        return;
    }
    let w = world_init();
    // SAFETY: the world's AppData
    let tab = unsafe { crate::support::editor::raw(editor_dunnet_open(app_static(w.app))) };
    run_command(tab, "look");
    run_command(tab, "look");
    run_command(tab, "get shovel");
    run_command(tab, "");
    assert!(key(tab, gdk::GDK_KEY_Up, 0));
    assert_eq!(input(tab), "get shovel");
    assert!(key(tab, gdk::GDK_KEY_p, gdk::GDK_ALT_MASK));
    assert_eq!(input(tab), "look"); // the same command twice in a row: once
    assert!(key(tab, gdk::GDK_KEY_Up, 0));
    assert_eq!(input(tab), "look");
    assert!(key(tab, gdk::GDK_KEY_n, gdk::GDK_ALT_MASK));
    assert_eq!(input(tab), "get shovel");
    assert!(key(tab, gdk::GDK_KEY_Down, 0));
    assert_eq!(input(tab), "");
    insert(tab, "typed");
    assert!(key(tab, gdk::GDK_KEY_Down, 0));
    assert_eq!(input(tab), "typed"); // past the end: unchanged
    world_free(&w);
}

fn restart() {
    if no_display() {
        return;
    }
    let w = world_init();
    // SAFETY: the world's AppData
    let tab = unsafe { crate::support::editor::raw(editor_dunnet_open(app_static(w.app))) };
    run_command(tab, "get shovel");
    run_command(tab, "quit");
    let text = all_text(tab);
    assert!(text.contains(">quit\n"));
    // Over: opening again starts a new game
    // SAFETY: the world's AppData
    assert!(unsafe { crate::support::editor::raw(editor_dunnet_open(app_static(w.app))) } == tab);
    let text = all_text(tab);
    assert!(!text.contains("quit"));
    assert!(text.starts_with("Dead end\n"));
    assert_eq!(prompt_at(tab), chars(&text));
    world_free(&w);
}
