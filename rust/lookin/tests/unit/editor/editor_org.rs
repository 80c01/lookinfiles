//! editor_org: which tabs are Org, folding (startup, TAB on headings and
//! drawers, Shift+TAB, show all, the cursor revealing a fold), structure
//! editing (promote, demote, moves with their folds, new headings and
//! items), TODO keywords, priorities, tags, checkboxes and cookies, tables,
//! timestamps, templates, the prompts (dates, tags, links, regexps), links
//! opened, navigation, the C-c prefixes and their messages, the keys
//! claimed, the M-x names, the tab label updated (the real
//! editor_tab_label_update()). The files opened are seen by the editor's
//! open hook, the URI launcher and the clock go through their hooks, the
//! Emacs minibuffer is real; Vim tabs have a real engine (Insert mode
//! unless set otherwise).

use crate::support::app::app_new;
use crate::support::display::no_display;
use crate::support::editor::tab_new;
use crate::support::gui::{buffer_text, emit, first, label_text, last, tags_at};
use crate::support::mode_state::Planted;
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gd;
use gtk4::prelude::*;
use gtk4::{Label, TextBuffer, TextView, Window};
use lookin::core::app_types::{App, Tab};
use lookin::editor::editor::editor_set_open_hook;
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use lookin::editor::editor_emacs::emacs_build_ui;
use lookin::editor::editor_modes_private::{
    mode_state_take, ModeState, EMACS_MINI_CALLBACK, EMACS_PREFIX_CTRL_X, EMACS_PREFIX_NONE,
};
use lookin::editor::editor_org::{
    orgmode_editor_add_command_names, orgmode_editor_claims_key, orgmode_editor_command, orgmode_editor_handle_key,
    orgmode_editor_init, orgmode_editor_is_org, orgmode_editor_reset_visibility,
};
use lookin::test_hooks;
use lookin::vim::vim_engine::{feed as vim_feed, reset as vim_reset, VimEngine};
use std::cell::RefCell;
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "editor_org",
    display: true,
    cases: &[
        ("is_org", is_org),
        ("folding", folding),
        ("structure", structure),
        ("todo_priority_tags", todo_priority_tags),
        ("dates", dates),
        ("tables_templates", tables_templates),
        ("links_navigation", links_navigation),
        ("sparse_prefixes", sparse_prefixes),
    ],
    init: Some(init),
    ..Suite::BASE
};

thread_local! {
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
    /// The mode state of the world open
    static CUR: RefCell<Option<ModeState>> = const { RefCell::new(None) };
}

fn init() {
    setenv("LANGUAGE", "C");
    editor_set_open_hook(Some(on_open));
    test_hooks::URI_LAUNCHER_LAUNCH.set(Some(uri_launch));
    test_hooks::NOW_LOCAL.set(Some(now_local));
}

fn events_push(s: &str) {
    EVENTS.with(|e| e.borrow_mut().push_str(s));
}

fn events_clear() {
    EVENTS.with(|e| e.borrow_mut().clear());
}

fn on_open(_app: App, name: Option<&[u8]>, full: &[u8], _dedicated: bool) -> bool {
    let name = name.map_or("(null)".into(), String::from_utf8_lossy);
    let full = String::from_utf8_lossy(full);
    events_push(&format!("[open {name} {}]", full.rsplit('/').next().unwrap()));
    true
}

fn uri_launch(uri: &str) {
    let last = &uri[uri.rfind('/').unwrap_or(0)..];
    events_push(&format!("[launch {}]", if uri.starts_with("file://") { &last[1..] } else { uri }));
}

fn now_local() -> gtk4::glib::DateTime {
    gtk4::glib::DateTime::from_local(2026, 11, 4, 10, 7, 30.0).unwrap()
}

// ---------------------------------------------------------------------------

struct World {
    app: App,
    tab: Tab,
    st: Planted,
    buffer: TextBuffer,
    win: Window,
    _tab_label: gtk4::Box,
}

fn set_inserting(w: &World, on: bool) {
    if w.st.state().borrow().vim.is_none() {
        w.st.edit(|s| s.vim = Some(VimEngine::new(&w.buffer, None)));
    }
    let e = w.st.vim.clone().unwrap();
    let at = w.buffer.iter_at_mark(&w.buffer.get_insert()).offset();
    vim_reset(&e);
    if on {
        vim_feed(&e, 'i' as u32);
    }
    w.buffer.place_cursor(&w.buffer.iter_at_offset(at));
}

/// The mode state of the world open
fn cur() -> ModeState {
    CUR.with_borrow(Clone::clone).expect("a world")
}

fn echo_label() -> Label {
    cur().borrow().emacs_mb_echo.clone().expect("the echo area")
}

fn echo_now() -> String {
    label_text(echo_label())
}

fn echo_clear() {
    echo_label().set_text("");
}

fn flush_prompt() {
    let Some(st) = CUR.with_borrow(Clone::clone) else { return };
    let prompt = st.borrow().emacs_mb_prompt.clone().expect("the prompt");
    let text = prompt.text();
    if st.borrow().emacs_mini_mode != EMACS_MINI_CALLBACK || text.is_empty() {
        return;
    }
    {
        let st = st.borrow();
        events_push(&format!(
            "[prompt '{}' '{}' {}]",
            text,
            st.emacs_mb_entry.as_ref().unwrap().text(),
            st.emacs_prompt_data.as_deref().unwrap_or("-")
        ));
        if let Some(completions) = &st.emacs_completions {
            events_push(&format!("[completions {}", st.emacs_complete_word));
            for c in completions {
                events_push(&format!(" {c}"));
            }
            events_push("]");
        }
    }
    prompt.set_text("");
}

fn label_was(w: &World, text: &str) {
    let tab_label = w.tab.tab_label.get().unwrap();
    let label = last(&tab_label).downcast::<Label>().unwrap();
    assert_eq!(label.text(), text);
    let icon = first(&tab_label).downcast::<gtk4::Image>().unwrap();
    assert_ne!(icon.storage_type(), gtk4::ImageType::Empty);
    label.set_text("-");
}

fn events_now() -> String {
    flush_prompt();
    EVENTS.with(|e| e.borrow().clone())
}

fn world_new(name: &str, mode: c_int, text: &str) -> World {
    let app = app_new();
    let win = Window::new();
    app.window.set(Some(&win));
    let (tab, st) = (tab_new(app, None), Planted::new());
    tab.name.set(Some(name.as_bytes()));
    tab.mode.set(mode);
    st.plant(&tab);
    let buffer = TextBuffer::new(None);
    buffer.set_text(text);
    buffer.place_cursor(&buffer.start_iter());
    tab.buffer.set(Some(&buffer));
    let view = TextView::with_buffer(&buffer);
    tab.view.set(Some(view.upcast_ref()));
    win.set_child(Some(&view));
    let tab_label = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    tab_label.append(&gtk4::Image::new());
    tab_label.append(&Label::new(Some("-")));
    tab.tab_label.set(Some(tab_label.upcast_ref()));
    st.edit(|s| {
        s.tab = std::rc::Rc::downgrade(&tab);
        s.np_status_label = Some(Label::new(None));
        s.vim_cl_echo = Some(Label::new(None));
        emacs_build_ui(&tab, s);
    });
    CUR.set(Some(st.state()));
    events_clear();
    let w = World { app, tab, st, buffer, win, _tab_label: tab_label };
    if mode == EDITOR_MODE_VIM {
        set_inserting(&w, true);
    }
    w
}

fn world_free(w: &World) {
    w.win.destroy();
    w.st.edit(|s| {
        s.vim = None; // the engine goes
        s.emacs_prompt_data = None;
        s.emacs_completions = None;
    });
    CUR.set(None);
}

fn text_of(w: &World) -> String {
    buffer_text(&w.buffer, true)
}

fn assert_text(w: &World, expected: &str) {
    assert_eq!(text_of(w), expected);
}

fn hidden_of(w: &World) -> String {
    let start = |line| w.buffer.iter_at_line(line).unwrap().offset();
    let folded = |line| tags_at(&w.buffer, start(line)).iter().any(|t| t == "org_folded");
    (0..w.buffer.line_count()).map(|line| if folded(line) { '1' } else { '0' }).collect()
}

fn assert_hidden(w: &World, expected: &str) {
    assert_eq!(hidden_of(w), expected);
}

fn cursor_at(w: &World, line: i32, col: i32) {
    w.buffer.place_cursor(&w.buffer.iter_at_line_offset(line, col).expect("a place"));
}

#[track_caller]
fn cursor_is(w: &World, line: i32, col: i32) {
    let it = w.buffer.iter_at_mark(&w.buffer.get_insert());
    assert_eq!((it.line(), it.line_offset()), (line, col));
}

fn key(w: &World, keyval: i32, mods: gd::GdkModifierType) -> bool {
    orgmode_editor_handle_key(w.app, &w.tab, keyval as u32, mods) != 0
}

fn claims(w: &World, keyval: i32, mods: gd::GdkModifierType) -> bool {
    orgmode_editor_claims_key(&w.tab, keyval as u32, mods) != 0
}

fn command(w: &World, name: &str) -> bool {
    orgmode_editor_command(&w.tab, name)
}

/// C-c then a key (with Ctrl or not)
fn cc(w: &World, keyval: i32, ctrl: bool) {
    assert!(key(w, gd::GDK_KEY_c, gd::GDK_CONTROL_MASK));
    assert_eq!(echo_now(), "C-c-");
    assert!(key(w, keyval, if ctrl { gd::GDK_CONTROL_MASK } else { 0 }));
}

fn echo_is(expected: &str) {
    assert_eq!(echo_now(), expected);
}

fn events_are(expected: &str) {
    flush_prompt();
    EVENTS.with(|e| {
        assert_eq!(*e.borrow(), expected);
        e.borrow_mut().clear();
    });
}

fn answer(text: &str) {
    flush_prompt();
    let st = cur();
    assert_eq!(st.borrow().emacs_mini_mode, EMACS_MINI_CALLBACK);
    assert!(st.borrow().emacs_prompt_cb.is_some());
    let entry = st.borrow().emacs_mb_entry.clone().unwrap();
    entry.set_text(text);
    emit(&entry, "activate");
}

fn set_text(w: &World, text: &str) {
    w.buffer.set_text(text);
}

// ---------------------------------------------------------------------------

fn is_org() {
    if no_display() {
        return;
    }
    let w = &world_new("a.org", EDITOR_MODE_NOTEPAD, "");
    assert_ne!(orgmode_editor_is_org(&w.tab), 0);
    w.tab.text_mode.set(true);
    assert_eq!(orgmode_editor_is_org(&w.tab), 0);
    w.tab.mode.set(EDITOR_MODE_ORGMODE);
    assert_ne!(orgmode_editor_is_org(&w.tab), 0);
    w.tab.mode.set(EDITOR_MODE_EMACS);
    w.tab.text_mode.set(false);
    w.tab.name.set(Some(b"a.txt"));
    assert_eq!(orgmode_editor_is_org(&w.tab), 0);
    w.tab.name.clear();
    assert_eq!(orgmode_editor_is_org(&w.tab), 0);
    // Not Org: keys, commands and names are not taken
    assert!(!key(w, gd::GDK_KEY_Tab, 0));
    assert!(!command(w, "org-cycle"));
    let mut names: Vec<String> = Vec::new();
    orgmode_editor_add_command_names(&w.tab, &mut names);
    assert_eq!(names.len(), 0);
    w.tab.mode.set(EDITOR_MODE_ORGMODE);
    orgmode_editor_add_command_names(&w.tab, &mut names);
    assert_eq!(names.len(), 44);
    let name = |i: usize| Some(names[i].as_str());
    assert_eq!(name(0), Some("org-cycle"));
    assert_eq!(name(2), Some("org-shifttab"));
    assert_eq!(name(43), Some("org-table-align"));
    assert!(!command(w, "org-nothing"));
    // No mode state: no key
    mode_state_take(&w.tab);
    assert!(!key(w, gd::GDK_KEY_Tab, 0));
    assert!(!claims(w, gd::GDK_KEY_Left, gd::GDK_ALT_MASK));
    world_free(w);
}

const DOC: &str = concat!(
    "#+STARTUP: overview\n",
    "* One\n",
    "text one\n",
    "** Two\n",
    "text two\n",
    "* Three\n",
    ":PROPERTIES:\n",
    ":ID: 1\n",
    ":END:\n",
    "body"
);

fn folding() {
    if no_display() {
        return;
    }
    let w = &world_new("a.org", EDITOR_MODE_ORGMODE, DOC);
    cursor_at(w, 4, 0);
    orgmode_editor_init(&w.tab);
    assert_hidden(w, "0011101111");
    cursor_is(w, 1, 0); // the cursor left the hidden lines
                        // TAB on a folded heading: its children, then the subtree, then folded
    assert!(key(w, gd::GDK_KEY_Tab, 0));
    echo_is("CHILDREN");
    assert_hidden(w, "0000101111");
    assert!(key(w, gd::GDK_KEY_Tab, 0));
    echo_is("SUBTREE");
    assert_hidden(w, "0000001111");
    assert!(key(w, gd::GDK_KEY_Tab, 0));
    echo_is("FOLDED");
    assert_hidden(w, "0011101111");
    // A heading without children: its drawer stays folded
    cursor_at(w, 5, 0);
    assert!(key(w, gd::GDK_KEY_Tab, 0));
    echo_is("SUBTREE (NO CHILDREN)");
    assert_hidden(w, "0011100110");
    // A drawer shows and folds
    cursor_at(w, 6, 0);
    assert!(key(w, gd::GDK_KEY_Tab, 0));
    echo_is("Shown");
    assert_hidden(w, "0011100000");
    assert!(key(w, gd::GDK_KEY_Tab, 0));
    echo_is("Folded");
    assert_hidden(w, "0011100110");
    // Nothing to fold: TAB not taken, the command says so
    cursor_at(w, 0, 0);
    assert!(!key(w, gd::GDK_KEY_Tab, 0));
    assert!(command(w, "org-cycle"));
    echo_is("Nothing to fold here");
    // Global cycling: OVERVIEW -> CONTENTS -> SHOW ALL -> OVERVIEW
    assert!(key(w, gd::GDK_KEY_ISO_Left_Tab, gd::GDK_SHIFT_MASK));
    echo_is("CONTENTS");
    assert_hidden(w, "0010101111");
    assert!(key(w, gd::GDK_KEY_Tab, gd::GDK_SHIFT_MASK));
    echo_is("SHOW ALL");
    assert_hidden(w, "0000000000");
    assert!(command(w, "org-global-cycle"));
    echo_is("OVERVIEW");
    assert_hidden(w, "0011101111");
    // The cursor moved into a fold reveals the entry and its parents
    cursor_at(w, 4, 2);
    assert_hidden(w, "0010001111");
    // Show all
    assert!(command(w, "org-show-all"));
    echo_is("SHOW ALL");
    assert_hidden(w, "0000000000");
    assert!(key(w, gd::GDK_KEY_ISO_Left_Tab, 0));
    echo_is("OVERVIEW");
    // Text mode: reset shows everything
    w.tab.text_mode.set(true);
    w.tab.mode.set(EDITOR_MODE_EMACS);
    orgmode_editor_reset_visibility(&w.tab);
    assert_hidden(w, "0000000000");
    world_free(w);

    // An empty heading, #+STARTUP: content, Vim and Notepad messages
    let w = &world_new("a.org", EDITOR_MODE_VIM, "#+STARTUP: content\n* A\n* B\nx\n** C\ny");
    orgmode_editor_init(&w.tab);
    assert_hidden(w, "000101");
    cursor_at(w, 1, 0);
    assert!(key(w, gd::GDK_KEY_Tab, 0));
    assert_eq!(label_text(w.st.vim_cl_echo.as_ref().unwrap()), "EMPTY ENTRY"); // vim_echo
    w.tab.mode.set(EDITOR_MODE_NOTEPAD);
    cursor_at(w, 2, 0);
    assert!(key(w, gd::GDK_KEY_Tab, 0));
    assert_eq!(w.st.np_status_label.as_ref().unwrap().label(), "CHILDREN");
    world_free(w);

    // OVERVIEW folds only the level-1 subtrees; the cursor in a deep fold
    // reveals every parent
    let w = &world_new("a.org", EDITOR_MODE_ORGMODE, "#+STARTUP: overview\n** X\nx\n* A\n** B\n*** C\nc");
    orgmode_editor_init(&w.tab);
    assert_hidden(w, "0000111");
    cursor_at(w, 6, 0);
    assert_hidden(w, "0000000");
    world_free(w);
}

fn structure() {
    if no_display() {
        return;
    }
    let alt = gd::GDK_ALT_MASK;
    let shift = gd::GDK_SHIFT_MASK;
    let ctrl = gd::GDK_CONTROL_MASK;
    let w = &world_new("a.org", EDITOR_MODE_ORGMODE, "* A\na\n** B\n* C\nc");
    orgmode_editor_reset_visibility(&w.tab);
    command(w, "org-show-all");
    // Demote a heading, then its subtree
    cursor_at(w, 0, 2);
    assert!(claims(w, gd::GDK_KEY_Right, alt));
    assert!(!claims(w, gd::GDK_KEY_Right, alt | ctrl));
    assert!(!claims(w, gd::GDK_KEY_Up, alt));
    assert!(key(w, gd::GDK_KEY_Right, alt));
    assert_text(w, "** A\na\n** B\n* C\nc");
    events_are("");
    label_was(w, "a.org  \u{2022}");
    w.buffer.set_modified(false);
    assert!(key(w, gd::GDK_KEY_Left, alt));
    assert!(key(w, gd::GDK_KEY_Right, alt | shift));
    assert_text(w, "** A\na\n*** B\n* C\nc");
    assert!(key(w, gd::GDK_KEY_Left, alt | shift));
    assert_text(w, "* A\na\n** B\n* C\nc");
    // Move the subtree down: folds travel with it
    cursor_at(w, 3, 0);
    key(w, gd::GDK_KEY_Tab, 0);
    assert_hidden(w, "00001");
    cursor_at(w, 0, 0);
    assert!(key(w, gd::GDK_KEY_Down, alt));
    assert_text(w, "* C\nc\n* A\na\n** B");
    assert_hidden(w, "01000");
    cursor_is(w, 2, 0);
    assert!(!key(w, gd::GDK_KEY_Down, alt | shift));
    assert!(key(w, gd::GDK_KEY_Up, alt));
    assert_text(w, "* A\na\n** B\n* C\nc");
    assert_hidden(w, "00001");
    command(w, "org-show-all");
    // New headings: M-RET, M-S-RET (TODO), C-RET after the subtree
    cursor_at(w, 0, 3);
    assert!(key(w, gd::GDK_KEY_Return, alt));
    assert_text(w, "* A\na\n** B\n* \n* C\nc");
    assert!(key(w, gd::GDK_KEY_Return, alt | shift));
    assert_text(w, "* A\na\n** B\n* \n* TODO \n* C\nc");
    cursor_at(w, 0, 0);
    assert!(key(w, gd::GDK_KEY_Return, ctrl));
    assert_text(w, "* A\na\n** B\n* \n* \n* TODO \n* C\nc");
    assert!(key(w, gd::GDK_KEY_Return, ctrl | shift));
    assert_text(w, "* A\na\n** B\n* \n* TODO \n* \n* TODO \n* C\nc");
    world_free(w);

    // Lists: M-RET new item (checkbox with Shift), indent, move, bullets
    let w = &world_new("a.org", EDITOR_MODE_EMACS, "- one\n- two");
    cursor_at(w, 0, 5);
    assert!(claims(w, gd::GDK_KEY_Left, alt));
    assert!(key(w, gd::GDK_KEY_Return, alt));
    assert_text(w, "- one\n- \n- two");
    assert!(key(w, gd::GDK_KEY_Return, alt | shift));
    assert_text(w, "- one\n- \n- [ ] \n- two");
    cursor_at(w, 3, 2);
    assert!(key(w, gd::GDK_KEY_Up, alt));
    assert_text(w, "- one\n- \n- two\n- [ ] ");
    assert!(!key(w, gd::GDK_KEY_Up, alt | shift));
    cursor_at(w, 2, 0);
    assert!(key(w, gd::GDK_KEY_Right, alt));
    assert_text(w, "- one\n- \n  - two\n- [ ] ");
    assert!(key(w, gd::GDK_KEY_Right, shift));
    assert_text(w, "- one\n- \n  + two\n- [ ] ");
    assert!(!key(w, gd::GDK_KEY_Up, shift));
    // A full item: TAB leaves it; an empty item: TAB indents it
    cursor_at(w, 0, 5);
    assert!(!key(w, gd::GDK_KEY_Tab, 0));
    cursor_at(w, 1, 2);
    assert!(key(w, gd::GDK_KEY_Tab, 0));
    assert_text(w, "- one\n  - \n    + two\n- [ ] ");
    // Ctrl+Space on a checkbox toggles it; elsewhere it is not taken
    cursor_at(w, 3, 0);
    assert!(key(w, gd::GDK_KEY_space, ctrl));
    assert_text(w, "- one\n  - \n    + two\n- [X] ");
    cursor_at(w, 0, 0);
    assert!(!key(w, gd::GDK_KEY_space, ctrl));
    // C-c * makes a heading
    cc(w, gd::GDK_KEY_asterisk, false);
    assert_text(w, "* one\n  - \n    + two\n- [X] ");
    world_free(w);
    // M-Left/Right is taken on the next lines of an item
    let w = &world_new("a.org", EDITOR_MODE_EMACS, "- one\n  more\n- two");
    cursor_at(w, 2, 5);
    assert!(!key(w, gd::GDK_KEY_Tab, 0)); // a full item that could be indented
    assert_text(w, "- one\n  more\n- two");
    cursor_at(w, 1, 1);
    assert!(claims(w, gd::GDK_KEY_Left, alt));
    world_free(w);
}

fn todo_priority_tags() {
    if no_display() {
        return;
    }
    let shift = gd::GDK_SHIFT_MASK;
    let w = &world_new("a.org", EDITOR_MODE_ORGMODE, "intro\n* Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    // Before the first heading
    cc(w, gd::GDK_KEY_t, false);
    echo_is("Before first heading");
    cursor_at(w, 1, 3);
    assert!(key(w, gd::GDK_KEY_Right, shift));
    assert_text(w, "intro\n* TODO Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    cc(w, gd::GDK_KEY_t, false);
    assert_text(w, "intro\n* DONE Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    assert!(key(w, gd::GDK_KEY_Left, shift));
    assert_text(w, "intro\n* TODO Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    // Priorities: Shift+Up, C-c , letter, C-c , space
    assert!(key(w, gd::GDK_KEY_Up, shift));
    assert_text(w, "intro\n* TODO [#A] Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    assert!(key(w, gd::GDK_KEY_Down, shift));
    assert_text(w, "intro\n* TODO [#B] Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    cc(w, gd::GDK_KEY_comma, false);
    echo_is("Priority A-C (SPC removes it): ");
    assert!(claims(w, gd::GDK_KEY_a, 0));
    assert!(key(w, gd::GDK_KEY_c, 0));
    assert_text(w, "intro\n* TODO [#C] Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    cc(w, gd::GDK_KEY_comma, false);
    assert!(key(w, gd::GDK_KEY_a, 0));
    assert_text(w, "intro\n* TODO [#A] Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    cc(w, gd::GDK_KEY_comma, false);
    assert!(key(w, gd::GDK_KEY_space, 0));
    assert_text(w, "intro\n* TODO Task\n* Sum [1/2]\n- [ ] a\n- [X] b");
    cc(w, gd::GDK_KEY_comma, false);
    assert!(key(w, gd::GDK_KEY_1, 0));
    echo_is("Priority must be a letter (SPC removes it)");
    // Tags: the prompt with the current ones and the file's
    events_clear();
    cc(w, gd::GDK_KEY_q, false);
    events_are("[prompt 'Tags (a:b or a b): ' '' -][completions 1]");
    answer("work home");
    let t = text_of(w);
    assert!(t.starts_with("intro\n* TODO Task "));
    assert!(t.ends_with(" :work:home:\n* Sum [1/2]\n- [ ] a\n- [X] b"));
    events_are("");
    label_was(w, "a.org  \u{2022}");
    cc(w, gd::GDK_KEY_q, false);
    events_are("[prompt 'Tags (a:b or a b): ' 'work:home' -][completions 1 home work]");
    answer("");
    // C-c C-c on a heading: tags; on a checkbox: toggled with the cookies
    cc(w, gd::GDK_KEY_c, true);
    assert!(events_now().contains("[prompt 'Tags"));
    events_clear();
    cursor_at(w, 3, 0);
    cc(w, gd::GDK_KEY_c, true);
    assert_text(w, "intro\n* TODO Task\n* Sum [2/2]\n- [X] a\n- [X] b");
    // C-c C-c sees only an empty cookie ([/] or [%]): a filled one is a heading
    cursor_at(w, 2, 0);
    events_clear();
    cc(w, gd::GDK_KEY_c, true);
    events_are("[prompt 'Tags (a:b or a b): ' '' -][completions 1]"); // the empty answer removed the tags
    set_text(w, "intro\n* Sum [/]\n- [X] a");
    cursor_at(w, 1, 0);
    cc(w, gd::GDK_KEY_c, true);
    echo_is("Statistics cookies updated");
    assert_text(w, "intro\n* Sum [1/1]\n- [X] a");
    set_text(w, "intro\n* Sum [%]\n- [X] a");
    cursor_at(w, 1, 0);
    cc(w, gd::GDK_KEY_c, true);
    assert_text(w, "intro\n* Sum [100%]\n- [X] a");
    cc(w, gd::GDK_KEY_numbersign, false);
    echo_is("Statistics cookies are up to date");
    cursor_at(w, 0, 0);
    cc(w, gd::GDK_KEY_c, true);
    echo_is("C-c C-c can do nothing useful here");
    // Not Emacs: commands asking a question refuse
    w.tab.mode.set(EDITOR_MODE_NOTEPAD);
    w.tab.name.set(Some(b"b.org"));
    assert!(command(w, "org-set-tags-command"));
    assert_eq!(
        w.st.np_status_label.as_ref().unwrap().label(),
        "This Org command asks a question: use the Emacs or Org-mode editor mode"
    );
    // Not Emacs: C-c is not a prefix
    assert!(!key(w, gd::GDK_KEY_c, gd::GDK_CONTROL_MASK));
    world_free(w);
}

fn dates() {
    if no_display() {
        return;
    }
    let shift = gd::GDK_SHIFT_MASK;
    let w = &world_new("a.org", EDITOR_MODE_EMACS, "* Task\nAt <2026-11-02 Mon 10:00> ok");
    cursor_at(w, 0, 0);
    cc(w, gd::GDK_KEY_s, false);
    events_are("[prompt 'Scheduled (today, +3, +2w, mon, 2026-11-02 10:00, none): ' '' SCHEDULED]");
    answer("+3");
    assert_text(w, "* Task\nSCHEDULED: <2026-11-07 Sat>\nAt <2026-11-02 Mon 10:00> ok");
    echo_is("SCHEDULED <2026-11-07 Sat>");
    cc(w, gd::GDK_KEY_s, false);
    answer("none");
    assert_text(w, "* Task\nAt <2026-11-02 Mon 10:00> ok");
    echo_is("SCHEDULED removed");
    cc(w, gd::GDK_KEY_d, false);
    answer("nonsense");
    echo_is("Cannot read the date \"nonsense\"");
    // Timestamps at the cursor: active, inactive, with the time (C-u)
    cursor_at(w, 0, 6);
    events_clear();
    cc(w, gd::GDK_KEY_period, false);
    events_are("[prompt 'Date (today, +3, +2w, mon, 2026-11-02 10:00): ' '' <]");
    answer("today");
    assert_text(w, "* Task<2026-11-04 Wed>\nAt <2026-11-02 Mon 10:00> ok");
    w.st.edit(|s| s.emacs_universal_arg = 1);
    cc(w, gd::GDK_KEY_exclam, false);
    assert!(events_now().contains("'Date and time (now, +3, +2w, mon, 2026-11-02 10:00): ' '' @["));
    answer("today"); // the cursor is on the new timestamp: replaced
    assert_text(w, "* Task[2026-11-04 Wed 10:07]\nAt <2026-11-02 Mon 10:00> ok");
    // On a timestamp: replaced
    cursor_at(w, 1, 6);
    cc(w, gd::GDK_KEY_period, false);
    answer("2026-12-25");
    assert_text(w, "* Task[2026-11-04 Wed 10:07]\nAt <2026-12-25 Fri 10:07> ok");
    w.st.edit(|s| s.emacs_universal_arg = 0);
    // Shift+arrows on a timestamp: the day, the field under the cursor, minutes by 5
    cursor_at(w, 1, 6);
    assert!(key(w, gd::GDK_KEY_Right, shift));
    assert_text(w, "* Task[2026-11-04 Wed 10:07]\nAt <2026-12-26 Sat 10:07> ok");
    assert!(key(w, gd::GDK_KEY_Up, shift));
    assert_text(w, "* Task[2026-11-04 Wed 10:07]\nAt <2027-12-26 Sun 10:07> ok");
    cursor_at(w, 1, 24);
    assert!(key(w, gd::GDK_KEY_Down, shift));
    assert_text(w, "* Task[2026-11-04 Wed 10:07]\nAt <2027-12-26 Sun 10:02> ok");
    // A selection: Shift+arrows are not taken
    let start = w.buffer.iter_at_line(1).unwrap();
    w.buffer.select_range(&start, &w.buffer.iter_at_line_offset(1, 3).unwrap());
    assert!(!key(w, gd::GDK_KEY_Right, shift));
    // Clocking
    cursor_at(w, 0, 0);
    cc(w, gd::GDK_KEY_x, true);
    echo_is("C-c C-x-");
    assert!(key(w, gd::GDK_KEY_i, 0));
    assert_text(
        w,
        "* Task[2026-11-04 Wed 10:07]\n:LOGBOOK:\nCLOCK: [2026-11-04 Wed 10:07]\n:END:\n\
                    At <2027-12-26 Sun 10:02> ok",
    );
    cc(w, gd::GDK_KEY_x, true);
    assert!(key(w, gd::GDK_KEY_o, 0));
    assert_text(
        w,
        "* Task[2026-11-04 Wed 10:07]\n:LOGBOOK:\n\
                    CLOCK: [2026-11-04 Wed 10:07]--[2026-11-04 Wed 10:07] =>  0:00\n:END:\n\
                    At <2027-12-26 Sun 10:02> ok",
    );
    cc(w, gd::GDK_KEY_x, true);
    assert!(key(w, gd::GDK_KEY_z, 0));
    echo_is("C-c C-x z is undefined");
    world_free(w);
}

fn line_count(w: &World) -> i32 {
    w.buffer.line_count()
}

fn tables_templates() {
    if no_display() {
        return;
    }
    let alt = gd::GDK_ALT_MASK;
    let shift = gd::GDK_SHIFT_MASK;
    let w = &world_new("a.org", EDITOR_MODE_EMACS, "| a | bb |\n|-\n| ccc | d |\n<s");
    cursor_at(w, 0, 2);
    assert!(claims(w, gd::GDK_KEY_Right, alt));
    assert!(key(w, gd::GDK_KEY_Tab, 0));
    assert_text(w, "| a   | bb |\n|-----+----|\n| ccc | d  |\n<s");
    cursor_is(w, 0, 8);
    assert!(key(w, gd::GDK_KEY_ISO_Left_Tab, shift));
    cursor_is(w, 0, 2);
    assert!(key(w, gd::GDK_KEY_Right, alt));
    assert_text(w, "| bb | a   |\n|----+-----|\n| d  | ccc |\n<s");
    assert!(key(w, gd::GDK_KEY_Right, alt | shift));
    assert!(key(w, gd::GDK_KEY_Left, alt | shift));
    assert!(key(w, gd::GDK_KEY_Down, alt));
    assert!(key(w, gd::GDK_KEY_Down, alt | shift));
    assert!(key(w, gd::GDK_KEY_Up, alt | shift));
    cc(w, gd::GDK_KEY_minus, false);
    assert!(key(w, gd::GDK_KEY_Return, 0));
    assert!(text_of(w).ends_with("\n<s"));
    assert!(command(w, "org-table-align"));
    // Outside a table
    cursor_at(w, line_count(w) - 1, 2);
    assert!(command(w, "org-table-align"));
    echo_is("Not in a table");
    assert!(!key(w, gd::GDK_KEY_Return, 0));
    // RET in a table in Vim's normal mode: not taken
    w.tab.mode.set(EDITOR_MODE_VIM);
    set_inserting(w, false);
    cursor_at(w, 0, 2);
    assert!(!key(w, gd::GDK_KEY_Return, 0));
    cursor_at(w, line_count(w) - 1, 2);
    // The template: TAB expands it (not in Vim's normal mode)
    w.tab.mode.set(EDITOR_MODE_VIM);
    set_inserting(w, false);
    assert!(!key(w, gd::GDK_KEY_Tab, 0));
    set_inserting(w, true);
    assert!(key(w, gd::GDK_KEY_Tab, 0));
    assert!(text_of(w).ends_with("\n#+begin_src \n\n#+end_src"));
    world_free(w);
}

fn links_navigation() {
    if no_display() {
        return;
    }
    let dir = tmp_dir("editor-org-XXXXXX");
    std::fs::write(dir.join("other.org"), "* x\n").expect("written");
    std::fs::write(dir.join("pic.png"), b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").expect("written");
    std::fs::create_dir(dir.join("sub")).expect("made");
    let w = &world_new(
        "a.org",
        EDITOR_MODE_ORGMODE,
        "* Top\n[[https://e.org][site]] [[*Sub]] [[file:other.org::x]] [[pic.png]] [[file:sub]] \
                       [[./gone.txt]] [[*None]] [[*Top]]\n** Sub\n*** Deep\n** Sub2\nend",
    );
    w.tab.path.set(dir.join("a.org").to_str().map(str::as_bytes));
    let links: [(i32, &str, Option<&str>); 8] = [
        (3, "[launch https://e.org]", Some("https://e.org")),
        (24, "", None),
        (33, "[open other.org other.org]", None),
        (55, "[launch pic.png]", None),
        (68, "[launch sub]", None),
        (81, "", Some("No match for link \"./gone.txt\"")),
        (98, "", Some("No match for link \"*None\"")),
        (-1, "", Some("No link under the cursor")),
    ];
    for (col, ev, echo) in links {
        if col < 0 {
            cursor_at(w, 5, 1);
        } else {
            cursor_at(w, 1, col);
        }
        echo_clear();
        cc(w, gd::GDK_KEY_o, false);
        events_are(ev);
        if let Some(e) = echo {
            echo_is(e);
        }
    }
    cursor_at(w, 1, 110);
    cc(w, gd::GDK_KEY_o, false);
    cursor_is(w, 0, 0); // to the first line
    cursor_at(w, 1, 24);
    cc(w, gd::GDK_KEY_o, false);
    cursor_is(w, 2, 0); // the internal link
                        // Navigation
    cc(w, gd::GDK_KEY_n, false);
    cursor_is(w, 3, 0);
    cc(w, gd::GDK_KEY_u, false);
    cursor_is(w, 2, 0);
    cc(w, gd::GDK_KEY_f, false);
    cursor_is(w, 4, 0);
    cc(w, gd::GDK_KEY_b, false);
    cursor_is(w, 2, 0);
    cc(w, gd::GDK_KEY_p, false);
    cursor_is(w, 0, 0);
    cc(w, gd::GDK_KEY_p, false);
    echo_is("No more headings");
    cc(w, gd::GDK_KEY_u, false);
    echo_is("Already at top level of the outline");
    // Insert a link: target, then its description
    cursor_at(w, 5, 3);
    cc(w, gd::GDK_KEY_l, false);
    events_are("[prompt 'Link (URL, file:path, *Heading): ' '' -][completions 0 *Top *Sub *Deep *Sub2]");
    answer("  ");
    echo_is("No link inserted");
    cc(w, gd::GDK_KEY_l, false);
    answer(" https://x.org ");
    events_clear();
    answer("X");
    assert!(text_of(w).ends_with("\nend[[https://x.org][X]]"));
    world_free(w);
    let _ = std::fs::remove_dir_all(&dir);
}

fn sparse_prefixes() {
    if no_display() {
        return;
    }
    let w = &world_new("a.org", EDITOR_MODE_ORGMODE, "head\n* TODO A\nx\n* DONE B\n* C\nfoo\n** TODO D\n");
    cc(w, gd::GDK_KEY_slash, false);
    echo_is("Sparse tree: [t]odo entries, [/] regexp");
    assert!(key(w, gd::GDK_KEY_t, 0));
    echo_is("2 TODO entries found");
    assert_hidden(w, "00110100");
    cc(w, gd::GDK_KEY_slash, false);
    assert!(key(w, gd::GDK_KEY_r, 0));
    events_are("[prompt 'Regexp: ' '' -]");
    answer("FOO");
    echo_is("1 match found");
    assert_hidden(w, "01110010");
    assert!(command(w, "org-occur"));
    answer("[");
    assert_ne!(echo_now(), "");
    assert!(command(w, "org-sparse-tree"));
    answer("TODO|DONE");
    echo_is("3 matches found");
    echo_clear();
    assert!(command(w, "org-sparse-tree"));
    answer("");
    assert_eq!(echo_now(), "");
    cc(w, gd::GDK_KEY_slash, false);
    assert!(key(w, gd::GDK_KEY_x, 0));
    echo_is("C-c / x is undefined");
    // C-g and Escape quit a prefix; unknown second keys
    cc(w, gd::GDK_KEY_g, true);
    echo_is("Quit");
    assert!(key(w, gd::GDK_KEY_c, gd::GDK_CONTROL_MASK));
    assert!(key(w, gd::GDK_KEY_Escape, 0));
    echo_is("Quit");
    cc(w, gd::GDK_KEY_c, false);
    echo_is("C-c c is undefined");
    cc(w, gd::GDK_KEY_z, true);
    echo_is("C-c C-z is undefined");
    assert!(!claims(w, gd::GDK_KEY_a, 0));
    // Modifier keys and an Emacs prefix are left alone
    assert!(key(w, gd::GDK_KEY_c, gd::GDK_CONTROL_MASK));
    assert!(!key(w, gd::GDK_KEY_Shift_L, gd::GDK_SHIFT_MASK));
    assert!(!key(w, gd::GDK_KEY_ISO_Level3_Shift, 0));
    assert!(!key(w, gd::GDK_KEY_Num_Lock, 0));
    assert!(key(w, gd::GDK_KEY_t, 0)); // the prefix stayed
    w.st.edit(|s| s.emacs_prefix = EMACS_PREFIX_CTRL_X);
    assert!(!key(w, gd::GDK_KEY_c, gd::GDK_CONTROL_MASK));
    w.st.edit(|s| s.emacs_prefix = EMACS_PREFIX_NONE);
    // C-c C-c on #+ lines
    set_text(w, "#+TITLE: x");
    cc(w, gd::GDK_KEY_c, true);
    echo_is("Local setup has been refreshed");
    world_free(w);
}
