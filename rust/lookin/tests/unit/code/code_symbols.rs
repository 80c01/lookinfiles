//! code_symbols, with the built-in scanner (the real code_intel, no
//! language server: support::fake_lsp turns them all off) and the real
//! editor_open_at (the cursor put in the tab): the picker of a C file lists
//! its symbols with kind and line, the one at or before the cursor
//! selected, the note counting them; the filter keeps the names holding
//! the text (any case), the kind drop-down counts and filters; Down / Page
//! Up move the selection, Enter jumps and closes, Escape closes; a Markdown
//! file lists its headings without the drop-down; a text file gets a
//! message.

use crate::support::app::{app_new, keep, spin};
use crate::support::display::no_display;
use crate::support::editor::{buffer_tab, cursor, cursor_at_line, is_tab, list_set};
use crate::support::gui::{all_of, ancestor, capture_key, children, emit, find, has_label, label_text, strings};
use crate::support::{fake_lsp, setenv, text, wait_for, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{DropDown, Label, ListView, SearchEntry, SingleSelection, Widget, Window};
use lookin::code::code_intel::code_intel_shutdown;
use lookin::code::code_nav::code_nav_back;
use lookin::code::code_symbols::code_symbols_show;
use lookin::core::app_types::{App, Tab};
use lookin::widgets::dialog::{dismiss_top, window_overlay_new, AppDialog};
use std::cell::RefCell;
use std::ffi::CStr;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "code_symbols",
    display: true,
    cases: &[("c_file", c_file), ("markdown", markdown), ("not_code", not_code)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static MESSAGES: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    setenv("LANGUAGE", "C");
    fake_lsp::init(None, None);
}

fn fini() {
    fake_lsp::cleanup();
}

fn messages() -> String {
    MESSAGES.with_borrow(String::clone)
}

/// The real code_nav_jump() opens the destination with editor_open_at():
/// where editor_open_at put the cursor ("line:index") when it took the tab
/// (the last focused one), else ""; the tab not focused any more
fn jumped(w: &World) -> String {
    if !is_tab(w.app.last_focused(), &w.tab) {
        return String::new();
    }
    w.app.set_last_focused(None);
    let (line, index) = cursor(&w.tab);
    format!("{line}:{index}")
}

fn on_message(tab: &Tab, message: &CStr) {
    let s = format!("{}: {};", text(&tab.name).unwrap(), message.to_str().unwrap());
    MESSAGES.with_borrow_mut(|m| m.push_str(&s));
}

struct World {
    app: App,
    tab: Tab,
    win: Window,
}

fn world_new(path: &str, content: &str, cursor_line: i32) -> World {
    let app = app_new();
    let tab = buffer_tab(None, path, content);
    cursor_at_line(&tab, cursor_line, 0);
    list_set(&app.editors, std::slice::from_ref(&tab));
    let win = keep(Window::new());
    win.set_default_size(800, 600);
    win.set_child(Some(&window_overlay_new(Some(Label::new(Some("editor")).upcast_ref()))));
    app.window.set(Some(&win));
    win.present();
    MESSAGES.with_borrow_mut(String::clear);
    World { app, tab, win }
}

fn world_free(w: World) {
    code_intel_shutdown(w.app);
    dismiss_top(&w.win);
    spin(20);
    w.win.destroy();
    spin(20);
    w.app.editors.borrow_mut().clear();
}

fn dialog_of(w: &World) -> Option<AppDialog> {
    find(w.win.child().unwrap())
}

/// Until the scanner's answer opened the dialog
fn wait_dialog(w: &World) -> Option<AppDialog> {
    wait_for(Duration::from_secs(3), || dialog_of(w).is_some());
    dialog_of(w)
}

/// What the dialog shows of type T, the rows of the drop-down's popover left out
#[track_caller]
fn part<T: IsA<Widget>>(d: &AppDialog) -> T {
    all_of::<T>(d).into_iter().find(|w| ancestor::<DropDown>(w).is_none()).expect("a part of the dialog")
}

fn selection_of(d: &AppDialog) -> SingleSelection {
    part::<ListView>(d).model().and_downcast().unwrap()
}

/// The text of the label of the selected row
fn selected_text(d: &AppDialog) -> String {
    let row = &children(part::<ListView>(d))[selection_of(d).selected() as usize];
    label_text(find::<Label>(row).unwrap())
}

const C_TEXT: &str = concat!(
    "#define MAX_LEN 10\n",
    "struct node { int value; };\n",
    "static int count;\n",
    "int node_count(void) {\n",
    "    return count;\n",
    "}\n",
    "void node_free(struct node* n) {\n",
    "}\n",
    "int main(void) {\n",
    "    return 0;\n",
    "}\n"
);

fn show(w: &World) {
    code_symbols_show(w.app, &w.tab, Some(on_message));
}

fn c_file() {
    if no_display() {
        return;
    }
    let w = world_new("/nowhere/proj/list.c", C_TEXT, 6);
    show(&w);
    let d = &wait_dialog(&w).expect("the dialog");
    spin(50);
    let sel = selection_of(d);
    let n = sel.n_items();
    assert!(n >= 5);
    // node_free, on the cursor's line 6, is the last at or before it
    let dump = selected_text(d);
    assert!(dump.starts_with("node_free  function"));
    assert!(dump.ends_with(" · 7"));
    // The note and the title
    assert!(has_label(d, &format!("{n} symbols (built-in scanner)")));
    assert!(has_label(d, "Symbols of list.c"));

    // Filtered by name, any case
    let entry: SearchEntry = part(d);
    entry.set_text("NODE_");
    wait_for(Duration::from_secs(1), || sel.n_items() == 2);
    assert_eq!(sel.n_items(), 2);
    assert_eq!(sel.selected(), 0);
    // The drop-down counts what matches: two functions
    let drop: DropDown = find(d).unwrap();
    let rows = strings(&drop.model().unwrap());
    assert_eq!(rows[0], "All kinds (2)");
    assert_eq!(rows[1], "Functions (2)");
    // Macros only: none of them
    drop.set_selected(3);
    assert_eq!(sel.n_items(), 0);
    assert!(capture_key(&entry, gdk::GDK_KEY_Down, 0));
    drop.set_selected(0);
    assert_eq!(sel.n_items(), 2);
    // Keys move the selection
    assert!(capture_key(&entry, gdk::GDK_KEY_Down, 0));
    assert_eq!(sel.selected(), 1);
    assert!(capture_key(&entry, gdk::GDK_KEY_Page_Up, 0));
    assert_eq!(sel.selected(), 0);
    assert!(capture_key(&entry, gdk::GDK_KEY_Page_Down, 0));
    assert_eq!(sel.selected(), 1);
    assert!(!capture_key(&entry, gdk::GDK_KEY_a, 0));
    // Alt+K: functions (the next kind with matches)
    assert!(capture_key(&entry, gdk::GDK_KEY_k, gdk::GDK_ALT_MASK));
    assert_eq!(drop.selected(), 1);
    drop.set_selected(0);
    // Enter jumps to the one selected, and closes
    emit(&entry, "activate");
    spin(20);
    assert!(dialog_of(&w).is_none());
    assert_ne!(jumped(&w), "");
    assert_eq!(messages(), "");

    // Escape closes without a jump; the kind is remembered
    show(&w);
    let d = &wait_dialog(&w).expect("the dialog");
    let entry: SearchEntry = part(d);
    assert!(capture_key(&entry, gdk::GDK_KEY_Escape, 0));
    spin(20);
    assert!(dialog_of(&w).is_none());
    assert_eq!(jumped(&w), "");
    world_free(w);
}

fn markdown() {
    if no_display() {
        return;
    }
    let w = world_new("/nowhere/notes.md", "# Intro\n\ntext\n\n## Usage\n\nmore\n", 0);
    show(&w);
    let d = &wait_dialog(&w).expect("the dialog");
    spin(50);
    assert!(find::<DropDown>(d).is_none());
    let sel = selection_of(d);
    assert_eq!(sel.n_items(), 2);
    assert_eq!(selected_text(d), "Intro  heading · 1");
    // A double click (activate) on the second heading
    part::<ListView>(d).emit_by_name::<()>("activate", &[&1u32]);
    spin(20);
    assert!(dialog_of(&w).is_none());
    assert_eq!(jumped(&w), "4:3");
    // The jump was remembered: once the cursor moved (the
    // destination), Back returns to the cursor it started from
    cursor_at_line(&w.tab, 4, 0);
    MESSAGES.with_borrow_mut(String::clear);
    assert!(code_nav_back(w.app, &w.tab, Some(on_message)));
    assert_eq!(jumped(&w), "0:0");
    assert_eq!(messages(), "notes.md: Back to notes.md:1;");
    world_free(w);
}

fn not_code() {
    if no_display() {
        return;
    }
    let w = world_new("/nowhere/notes.txt", "plain\n", 0);
    show(&w);
    spin(30);
    assert!(dialog_of(&w).is_none());
    assert_eq!(messages(), "notes.txt: No code navigation for this file type;");
    world_free(w);
    // A C file without any symbol
    let w = world_new("/nowhere/empty.c", "/* nothing */\n", 0);
    show(&w);
    wait_for(Duration::from_secs(3), || !messages().is_empty());
    assert_eq!(messages(), "empty.c: No symbols found in this file;");
    assert!(dialog_of(&w).is_none());
    world_free(w);
}
