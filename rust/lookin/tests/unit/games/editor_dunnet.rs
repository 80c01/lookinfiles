//! editor_dunnet, on the real editor: the *dungeon* buffer tab opened
//! (Emacs mode, the game's opening and its prompt, no line numbers, word
//! wrap), opened again (the same tab, the game kept); a command typed and
//! run with Return (the reply and a new prompt, the history), the prompt
//! protected from Backspace and Delete, Home and C-a stopping after the
//! prompt, Up / M-p and Down / M-n walking the history, typing in the
//! transcript jumping to the prompt, a finished game restarted by opening
//! again. Needs a display: skipped without one.

use crate::support::app::{new_notebook, spin};
use crate::support::display::no_display;
use crate::support::gui::{buffer_text, to, window};
use crate::support::{gdk_key, gdk_mods};
use crate::support::{setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use lookin::core::app_types::App;
use lookin::core::app_types::EditorTab;
use lookin::core::app_types::Tab;
use lookin::core::view_modes::EditorMode;
use lookin::games::editor_dunnet::*;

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
    app: App,
    win: gtk4::Window,
}

fn world_init() -> World {
    let app = crate::support::app::app_new();
    let nb = new_notebook(app);
    nb.set_size_request(600, 400);
    nb.append_page(&gtk4::Label::new(Some("preview")), Some(&gtk4::Label::new(Some("Preview"))));
    let win = window(&nb);
    app.window.set(Some(win.upcast_ref()));
    World { app, win }
}

fn world_free(w: &World) {
    w.win.destroy();
    spin(50);
    // app and its tabs kept: the editor's closures may still hold them
}

fn buffer(tab: &Tab) -> gtk4::TextBuffer {
    tab.buffer.get().unwrap()
}

fn all_text(tab: &Tab) -> String {
    buffer_text(&buffer(tab), true)
}

fn cursor(tab: &Tab) -> i32 {
    buffer(tab).cursor_position()
}

fn prompt_at(tab: &Tab) -> i32 {
    let buf = buffer(tab);
    buf.iter_at_mark(&buf.mark("dunnet_prompt").unwrap()).offset()
}

fn input(tab: &Tab) -> String {
    let buf = buffer(tab);
    buf.text(&buf.iter_at_offset(prompt_at(tab)), &buf.end_iter(), true).into()
}

fn insert(tab: &Tab, text: &str) {
    buffer(tab).insert_at_cursor(text);
}

fn key(tab: &Tab, keyval: i32, state: u32) -> bool {
    editor_dunnet_handle_key(tab, gdk_key(keyval as u32), gdk_mods(state))
}

fn run_command(tab: &Tab, cmd: &str) {
    insert(tab, cmd);
    assert!(key(tab, gdk::GDK_KEY_Return, 0));
}

fn place(tab: &Tab, offset: i32) {
    let buf = buffer(tab);
    buf.place_cursor(&buf.iter_at_offset(offset));
}

fn chars(text: &str) -> i32 {
    text.chars().count() as i32
}

fn char_count(tab: &Tab) -> i32 {
    tab.buffer.get().unwrap().char_count()
}

fn modified(tab: &Tab) -> bool {
    tab.buffer.get().unwrap().is_modified()
}

fn open() {
    if no_display() {
        return;
    }
    let w = world_init();
    let tab = editor_dunnet_open(w.app).expect("a tab");
    assert!(editor_dunnet_is_dungeon(&tab));
    assert_eq!(crate::support::text(&tab.name).as_deref(), Some("*dungeon*"));
    assert_eq!(tab.mode.get(), EditorMode::Emacs);
    assert_eq!(to::<gtk4::TextView>(tab.view.get().unwrap()).wrap_mode(), gtk4::WrapMode::WordChar);
    let text = all_text(&tab);
    assert!(text.starts_with("Dead end\n"));
    assert!(text.ends_with("\n>"));
    assert_eq!(prompt_at(&tab), chars(&text));
    assert_eq!(cursor(&tab), prompt_at(&tab));
    assert!(!modified(&tab));
    // Again: the same tab, the game going on
    run_command(&tab, "get shovel");
    let before = all_text(&tab);
    assert!(crate::support::editor::is_tab(editor_dunnet_open(w.app), &tab));
    let after = all_text(&tab);
    assert_eq!(before, after);
    // Another buffer is not the dungeon
    let other = EditorTab::new_tab();
    let empty = gtk4::TextBuffer::new(None);
    other.buffer.set(Some(&empty));
    assert!(!editor_dunnet_is_dungeon(&other));
    assert!(!key(&other.clone(), gdk::GDK_KEY_Return, 0));
    world_free(&w);
}

fn command() {
    if no_display() {
        return;
    }
    let w = world_init();
    let tab = editor_dunnet_open(w.app).expect("a tab");
    let prompt = prompt_at(&tab);
    run_command(&tab, "get shovel");
    let text = all_text(&tab);
    assert!(text.contains(">get shovel\nTaken.\n>"));
    assert!(text.ends_with("Taken.\n>"));
    assert_eq!(prompt_at(&tab), chars(&text));
    assert!(prompt_at(&tab) > prompt);
    assert_eq!(cursor(&tab), prompt_at(&tab));
    assert!(!modified(&tab));
    // Backspace and Delete stop at the prompt; after it, the editor's
    assert!(key(&tab, gdk::GDK_KEY_BackSpace, 0));
    insert(&tab, "ab");
    assert!(!key(&tab, gdk::GDK_KEY_BackSpace, 0));
    place(&tab, prompt_at(&tab) - 1);
    assert!(key(&tab, gdk::GDK_KEY_Delete, 0));
    assert!(key(&tab, gdk::GDK_KEY_d, gdk::GDK_CONTROL_MASK));
    assert!(key(&tab, gdk::GDK_KEY_k, gdk::GDK_CONTROL_MASK));
    assert!(key(&tab, gdk::GDK_KEY_d, gdk::GDK_ALT_MASK));
    place(&tab, prompt_at(&tab));
    assert!(!key(&tab, gdk::GDK_KEY_Delete, 0));
    // A selection reaching into the transcript
    let buf = buffer(&tab);
    buf.select_range(&buf.iter_at_offset(prompt_at(&tab) - 3), &buf.end_iter());
    assert!(key(&tab, gdk::GDK_KEY_BackSpace, 0));
    assert!(key(&tab, gdk::GDK_KEY_w, gdk::GDK_CONTROL_MASK));
    // Home and C-a: after the prompt on its line, the editor's elsewhere
    place(&tab, char_count(&tab));
    assert!(key(&tab, gdk::GDK_KEY_Home, 0));
    assert_eq!(cursor(&tab), prompt_at(&tab));
    place(&tab, char_count(&tab));
    assert!(key(&tab, gdk::GDK_KEY_A, gdk::GDK_CONTROL_MASK));
    assert_eq!(cursor(&tab), prompt_at(&tab));
    place(&tab, 2);
    assert!(!key(&tab, gdk::GDK_KEY_Home, 0));
    assert_eq!(cursor(&tab), 2);
    // Typing in the transcript jumps to the end
    assert!(!key(&tab, gdk::GDK_KEY_x, 0));
    assert_eq!(cursor(&tab), char_count(&tab));
    place(&tab, 2);
    assert!(!key(&tab, gdk::GDK_KEY_y, gdk::GDK_CONTROL_MASK));
    assert_eq!(cursor(&tab), char_count(&tab));
    place(&tab, 2);
    assert!(!key(&tab, gdk::GDK_KEY_Left, 0));
    assert_eq!(cursor(&tab), 2);
    world_free(&w);
}

fn history() {
    if no_display() {
        return;
    }
    let w = world_init();
    let tab = editor_dunnet_open(w.app).expect("a tab");
    run_command(&tab, "look");
    run_command(&tab, "look");
    run_command(&tab, "get shovel");
    run_command(&tab, "");
    assert!(key(&tab, gdk::GDK_KEY_Up, 0));
    assert_eq!(input(&tab), "get shovel");
    assert!(key(&tab, gdk::GDK_KEY_p, gdk::GDK_ALT_MASK));
    assert_eq!(input(&tab), "look"); // the same command twice in a row: once
    assert!(key(&tab, gdk::GDK_KEY_Up, 0));
    assert_eq!(input(&tab), "look");
    assert!(key(&tab, gdk::GDK_KEY_n, gdk::GDK_ALT_MASK));
    assert_eq!(input(&tab), "get shovel");
    assert!(key(&tab, gdk::GDK_KEY_Down, 0));
    assert_eq!(input(&tab), "");
    insert(&tab, "typed");
    assert!(key(&tab, gdk::GDK_KEY_Down, 0));
    assert_eq!(input(&tab), "typed"); // past the end: unchanged
    world_free(&w);
}

fn restart() {
    if no_display() {
        return;
    }
    let w = world_init();
    let tab = editor_dunnet_open(w.app).expect("a tab");
    run_command(&tab, "get shovel");
    run_command(&tab, "quit");
    let text = all_text(&tab);
    assert!(text.contains(">quit\n"));
    // Over: opening again starts a new game
    assert!(std::rc::Rc::ptr_eq(&editor_dunnet_open(w.app).expect("a tab"), &tab));
    let text = all_text(&tab);
    assert!(!text.contains("quit"));
    assert!(text.starts_with("Dead end\n"));
    assert_eq!(prompt_at(&tab), chars(&text));
    world_free(&w);
}
