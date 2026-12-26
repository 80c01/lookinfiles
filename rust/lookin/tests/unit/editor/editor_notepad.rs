//! editor_notepad: the bars built, find (typing, F3 / Shift+F3, around the
//! end, not found, the match tags, a selection as the query, closing
//! selects the match), replace and replace all, the keys of the entries, go
//! to line, save and save as, the Notepad keys (undo / redo, alignments,
//! the Ctrl+K chord, whole lines, code navigation messages, Escape),
//! notepad_reset. The editor and editor_modes are real: the modes'
//! messages in the status label, the alignment tags, the cursor of go to
//! line, the files written by save and save as.

use crate::support::app::{app_new, new_notebook};
use crate::support::display::no_display;
use crate::support::editor::{list_set, tab_new};
use crate::support::gui::{all_of, buffer_text, capture_key, click_of, label_text, last};
use crate::support::mode_state::{part, Planted};
use crate::support::{gdk_key, gdk_mods};
use crate::support::{set_contents, setenv, text, tmp_dir, Suite};
use gtk4::gdk::ffi as gd;
use gtk4::pango::EllipsizeMode;
use gtk4::prelude::*;
use gtk4::{Button, Entry, Image, InputPurpose, Label, Orientation, TextBuffer, TextIter, TextView, Widget, Window};
use lookin::core::app_events::app_events_subscribe;
use lookin::core::app_events::AppEvent;
use lookin::core::app_types::{App, Tab};
use lookin::core::view_modes::EditorMode;
use lookin::editor::editor_notepad::{
    notepad_build_ui, notepad_handle_key, notepad_hide_find, notepad_hide_save_as, notepad_reset, notepad_show_find,
    notepad_show_save_as,
};
use lookin::editor::editor_watch::{editor_watch_free, editor_watch_record};
use lookin::widgets::dialog::{dismiss_top, is_open, window_overlay_new};
use std::cell::RefCell;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "editor_notepad",
    display: true,
    cases: &[
        ("build", build),
        ("find", find),
        ("selection_query", selection_query),
        ("replace", replace),
        ("goto", goto),
        ("save", save),
        ("keys", keys),
    ],
    init: Some(init),
    ..Suite::BASE
};

thread_local! {
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    setenv("LANGUAGE", "C");
}

fn events_push(s: &str) {
    EVENTS.with(|e| e.borrow_mut().push_str(s));
}

fn on_next_panel(_app: App) {
    events_push("[next panel]");
}

fn on_prev_panel(_app: App) {
    events_push("[prev panel]");
}

struct World {
    app: App,
    tab: Tab,
    st: Planted,
    win: Window,
    buffer: TextBuffer,
    /// held for the tab
    _tab_label: gtk4::Box,
}

fn world_new(name: &str, path: Option<&str>, text: &str) -> World {
    // GtkText selects its text on focus by default: off, the bars select it
    gtk4::Settings::default().expect("the settings").set_property("gtk-entry-select-on-focus", false);
    let app = app_new();
    let win = Window::new();
    app.window.set(Some(&win));
    let tab = tab_new(app, path);
    tab.name.set(Some(name.as_bytes()));
    tab.mode.set(EditorMode::Notepad);
    let st = Planted::new();
    st.plant(&tab);
    let buffer = TextBuffer::new(None);
    buffer.set_text(text);
    buffer.place_cursor(&buffer.start_iter());
    tab.buffer.set(Some(&buffer));
    let view = TextView::with_buffer(&buffer);
    tab.view.set(Some(&view));
    let tab_label = gtk4::Box::new(Orientation::Horizontal, 0);
    tab_label.append(&Image::new());
    tab_label.append(&Label::new(None));
    tab.tab_label.set(Some(tab_label.upcast_ref()));
    st.edit(|s| {
        s.tab = Rc::downgrade(&tab);
        s.app = Some(app);
        notepad_build_ui(&tab, s);
    });
    let bx = gtk4::Box::new(Orientation::Vertical, 0);
    bx.append(&view);
    bx.append(&part!(st.np_box));
    win.set_child(Some(&window_overlay_new(Some(bx.upcast_ref()))));
    EVENTS.with(|e| e.borrow_mut().clear());
    World { app, tab, st, win, buffer, _tab_label: tab_label }
}

fn world_free(w: &World) {
    w.win.destroy();
}

fn buf(w: &World) -> &TextBuffer {
    &w.buffer
}

fn key(w: &World, keyval: i32, mods: gd::GdkModifierType) -> bool {
    notepad_handle_key(&w.tab, gdk_key(keyval as u32), gdk_mods(mods))
}

fn events_are(expected: &str) {
    EVENTS.with(|e| {
        assert_eq!(*e.borrow(), expected);
        e.borrow_mut().clear();
    });
}

fn label(l: Label) -> String {
    label_text(l)
}

fn status_is(w: &World, expected: &str) {
    let st = &w.st;
    assert_eq!(label(part!(st.np_status_label)), expected);
}

fn message_is(w: &World, expected: &str) {
    status_is(w, expected);
    let st = &w.st;
    part!(st.np_status_label).set_text("");
}

fn note_align(w: &World) {
    let b = buf(w);
    let mut start = b.iter_at_mark(&b.get_insert());
    start.set_line_offset(0);
    let mut end = start;
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    let line = start.text(&end);
    let pad = line.bytes().take_while(|&b| b == b' ').count();
    events_push(&format!("[{} {}", pad, &line[pad..]));
    for name in ["align-left", "align-center", "align-right", "align-fill"] {
        let Some(tag) = b.tag_table().lookup(name) else { continue };
        if (start.offset()..=end.offset()).any(|at| b.iter_at_offset(at).has_tag(&tag)) {
            events_push(&format!(" {name}"));
        }
    }
    events_push("]");
}

#[track_caller]
fn text_is(w: &World, expected: &str) {
    assert_eq!(buffer_text(buf(w), true), expected);
}

#[track_caller]
fn cursor_is(w: &World, insert: i32, bound: i32) {
    let at = |mark| buf(w).iter_at_mark(&mark).offset();
    assert_eq!((at(buf(w).get_insert()), at(buf(w).selection_bound())), (insert, bound));
}

fn place_cursor(w: &World, at: &TextIter) {
    buf(w).place_cursor(at);
}

fn select_range(w: &World, from: i32, to: i32) {
    buf(w).select_range(&buf(w).iter_at_offset(to), &buf(w).iter_at_offset(from));
}

fn ranges_of(w: &World, name: &str) -> String {
    let mut s = String::new();
    let Some(tag) = buf(w).tag_table().lookup(name) else { return s };
    let mut it = buf(w).start_iter();
    loop {
        if it.starts_tag(Some(&tag)) {
            s.push_str(&format!("[{}", it.offset()));
        }
        if it.ends_tag(Some(&tag)) {
            s.push_str(&format!(" {}]", it.offset()));
        }
        if !it.forward_to_tag_toggle(Some(&tag)) {
            return s;
        }
    }
}

fn assert_tags(w: &World, all: &str, current: &str) {
    assert_eq!(ranges_of(w, "np-search-match"), all);
    assert_eq!(ranges_of(w, "np-search-current"), current);
}

fn set_entry(e: Entry, text: &str) {
    e.set_text(text);
}

fn entry_text(e: Entry) -> String {
    e.text().into()
}

fn entry_key(entry: Entry, keyval: i32, mods: gd::GdkModifierType) -> bool {
    capture_key(entry, keyval, mods)
}

/// The button number n of a bar, in tree order
fn click(bar: gtk4::Box, n: usize) {
    all_of::<Button>(bar)[n].emit_clicked();
}

fn visible(w: impl IsA<Widget>) -> bool {
    w.get_visible()
}

fn has_class(w: impl IsA<Widget>, class: &str) -> bool {
    w.has_css_class(class)
}

fn tooltip(w: &impl IsA<Widget>) -> Option<String> {
    w.tooltip_text().map(String::from)
}

fn set_text(w: &World, text: &str) {
    buf(w).set_text(text);
}

fn activate(e: Entry) {
    e.emit_activate();
}

// ---------------------------------------------------------------------------

fn build() {
    if no_display() {
        return;
    }
    let w = &world_new("a.txt", None, "");
    let st = &w.st;
    assert_eq!(st.np_ms, -1);
    assert_eq!(st.np_me, -1);
    assert!(!visible(part!(st.np_find_bar)));
    assert!(!visible(part!(st.np_goto_bar)));
    assert!(!visible(part!(st.np_save_bar)));
    assert!(has_class(part!(st.np_find_bar), "notepad-bar"));
    assert!(has_class(part!(st.np_goto_bar), "notepad-bar"));
    assert!(has_class(part!(st.np_save_bar), "notepad-bar"));
    assert!(part!(st.np_replace_box).parent().is_some());
    status_is(w, "Ready");
    assert_eq!(label(part!(st.np_info_label)), "Ln 1, Col 1   |   100%   |   Unix (LF)   |   UTF-8");
    assert_eq!(tooltip(&part!(st.np_info_label)).as_deref(), Some("Click to open Problems panel (Ctrl+Shift+M)"));
    assert_eq!(label(part!(st.np_file_label)), "");
    assert_eq!(part!(st.np_file_label).ellipsize(), EllipsizeMode::Start);
    assert_eq!(part!(st.np_status_label).ellipsize(), EllipsizeMode::End);
    assert!(part!(st.np_status_label).hexpands());
    assert_eq!(part!(st.np_info_label).xalign(), 1.0);
    assert_eq!(part!(st.np_goto_entry).width_chars(), 8);
    assert_eq!(part!(st.np_goto_entry).input_purpose(), InputPurpose::Digits);
    assert!(part!(st.np_find_entry).hexpands());
    // The find bar: Find Next, Find Prev, close, Replace, Replace All, Left, Center, Right
    let b = all_of::<Button>(part!(st.np_find_bar));
    assert_eq!(b.len(), 8);
    assert_eq!(b[0].label().as_deref(), Some("Find Next"));
    assert_eq!(tooltip(&b[1]).as_deref(), Some("Find Previous (Shift+Enter / Shift+F3)"));
    assert_eq!(tooltip(&b[2]).as_deref(), Some("Close Find Bar (Esc)"));
    assert_eq!(b[7].label().as_deref(), Some("Right"));
    // The alignment buttons
    set_text(w, "ab");
    click(part!(st.np_find_bar), 5);
    note_align(w);
    click(part!(st.np_find_bar), 6);
    note_align(w);
    click(part!(st.np_find_bar), 7);
    note_align(w);
    events_are("[0 ab][39 ab][78 ab]"); // 80 columns
    world_free(w);
    // Tabs without a mode state
    let bare = tab_new(None, None);
    notepad_show_find(&bare, true);
    notepad_reset(&bare);
    notepad_show_save_as(&bare);
    Planted::new().plant(&bare);
    notepad_reset(&bare); // the bars not built: nothing
}

fn find() {
    if no_display() {
        return;
    }
    let w = &world_new("a.txt", None, "Foo bar\nfoo FOO x");
    let st = &w.st;
    cursor_is(w, 0, 0);
    assert!(key(w, gd::GDK_KEY_f, gd::GDK_CONTROL_MASK));
    assert!(visible(part!(st.np_find_bar)));
    assert!(!visible(part!(st.np_replace_box)));
    status_is(w, "");
    // Typing: the first match from where the search started, all tagged; a
    // status drops the diagnostic shown on the label
    st.edit(|s| s.diag_shown = true);
    part!(st.np_status_label).add_css_class("editor-diag-error");
    set_entry(part!(st.np_find_entry), "foo");
    assert!(!st.diag_shown);
    assert!(!has_class(part!(st.np_status_label), "editor-diag-error"));
    assert_eq!(st.np_ms, 0);
    assert_eq!(st.np_me, 3);
    assert_tags(w, "[0 3][8 11][12 15]", "[0 3]");
    cursor_is(w, 0, 0);
    // F3 and the buttons
    assert!(key(w, gd::GDK_KEY_F3, 0));
    assert_eq!(st.np_ms, 8);
    cursor_is(w, 8, 8);
    assert_tags(w, "[0 3][8 11][12 15]", "[8 11]");
    click(part!(st.np_find_bar), 0);
    assert_eq!(st.np_ms, 12);
    click(part!(st.np_find_bar), 0); // around the end
    assert_eq!(st.np_ms, 0);
    assert!(key(w, gd::GDK_KEY_F3, gd::GDK_SHIFT_MASK)); // around the start
    assert_eq!(st.np_ms, 12);
    click(part!(st.np_find_bar), 1);
    assert_eq!(st.np_ms, 8);
    // The entry's keys
    assert!(entry_key(part!(st.np_find_entry), gd::GDK_KEY_Return, 0));
    assert_eq!(st.np_ms, 12);
    assert!(entry_key(part!(st.np_find_entry), gd::GDK_KEY_KP_Enter, gd::GDK_SHIFT_MASK));
    assert_eq!(st.np_ms, 8);
    assert!(entry_key(part!(st.np_find_entry), gd::GDK_KEY_ISO_Enter, 0));
    assert_eq!(st.np_ms, 12);
    assert!(entry_key(part!(st.np_find_entry), gd::GDK_KEY_F3, gd::GDK_SHIFT_MASK));
    assert_eq!(st.np_ms, 8);
    assert!(!entry_key(part!(st.np_find_entry), gd::GDK_KEY_Return, gd::GDK_CONTROL_MASK));
    assert!(!entry_key(part!(st.np_find_entry), gd::GDK_KEY_a, 0));
    assert_eq!(st.np_ms, 8);
    // Typing in the view: the current match goes, the tags follow
    buf(w).insert(&mut buf(w).start_iter(), "foo ");
    assert_eq!(st.np_ms, -1);
    assert_tags(w, "[0 3][4 7][12 15][16 19]", "");
    // Not found: the cursor back where the search started
    set_entry(part!(st.np_find_entry), "zzz");
    status_is(w, "Cannot find \"zzz\"");
    assert_tags(w, "", "");
    cursor_is(w, 0, 0);
    assert!(key(w, gd::GDK_KEY_F3, 0));
    status_is(w, "Cannot find \"zzz\"");
    // An empty query: no tags, the cursor back
    set_entry(part!(st.np_find_entry), "bar");
    assert_eq!(st.np_ms, 8);
    part!(st.np_find_entry).insert_text("z", &mut -1); // "barz": one change
    status_is(w, "Cannot find \"barz\""); // not found: the current match goes
    assert_eq!(st.np_ms, -1);
    assert_tags(w, "", "");
    set_entry(part!(st.np_find_entry), "");
    assert_eq!(st.np_ms, -1);
    status_is(w, "");
    cursor_is(w, 0, 0);
    // F3 with nothing to find opens the bar
    notepad_hide_find(&w.tab);
    assert!(key(w, gd::GDK_KEY_F3, 0));
    assert!(visible(part!(st.np_find_bar)));
    // Escape in the entry closes the bar; the match becomes the selection
    set_entry(part!(st.np_find_entry), "bar");
    assert!(entry_key(part!(st.np_find_entry), gd::GDK_KEY_Escape, 0));
    assert!(!visible(part!(st.np_find_bar)));
    cursor_is(w, 11, 8);
    assert_tags(w, "", "");
    assert_eq!(st.np_ms, -1);
    // With the bar closed, F3 selects the next match (past the selection)
    assert!(key(w, gd::GDK_KEY_F3, 0));
    cursor_is(w, 11, 8); // the only one, found again around the end
    set_text(w, "bar bar");
    select_range(w, 0, 3);
    assert!(key(w, gd::GDK_KEY_F3, 0));
    cursor_is(w, 7, 4);
    assert!(key(w, gd::GDK_KEY_F3, gd::GDK_SHIFT_MASK));
    cursor_is(w, 3, 0);
    // Overlapping matches: tagged one after the other
    set_text(w, "aaa");
    notepad_show_find(&w.tab, false);
    set_entry(part!(st.np_find_entry), "aa");
    assert_tags(w, "[0 2]", "[0 2]");
    // A selection ending where the current match starts: found again
    set_text(w, "xbar bar");
    notepad_show_find(&w.tab, false);
    set_entry(part!(st.np_find_entry), "zz");
    set_entry(part!(st.np_find_entry), "bar");
    assert_eq!(st.np_ms, 1);
    select_range(w, 0, 1);
    assert!(key(w, gd::GDK_KEY_F3, 0));
    assert_eq!(st.np_ms, 1);
    notepad_hide_find(&w.tab);
    // Ctrl+Shift+F and Ctrl+F6 are not taken
    assert!(!key(w, gd::GDK_KEY_f, gd::GDK_CONTROL_MASK | gd::GDK_SHIFT_MASK));
    world_free(w);
}

fn selection_query() {
    if no_display() {
        return;
    }
    let w = &world_new("a.txt", None, "one two\nthree two");
    let st = &w.st;
    // A selection on one line becomes the query, the search from its start
    select_range(w, 4, 7);
    notepad_show_find(&w.tab, true);
    assert_eq!(entry_text(part!(st.np_find_entry)), "two");
    assert_eq!(st.np_origin, 4);
    assert_eq!(st.np_ms, -1); // set without a search
    assert_eq!(part!(st.np_find_entry).selection_bounds(), Some((0, 3)));
    assert!(visible(part!(st.np_replace_box)));
    assert_tags(w, "[4 7][14 17]", "");
    // Across lines: kept
    select_range(w, 2, 10);
    notepad_show_find(&w.tab, false);
    assert_eq!(entry_text(part!(st.np_find_entry)), "two");
    assert!(!visible(part!(st.np_replace_box)));
    assert_eq!(st.np_origin, 2);
    // Longer than 200 characters: kept
    set_text(w, &"a".repeat(201));
    select_range(w, 0, 201);
    notepad_show_find(&w.tab, false);
    assert_eq!(entry_text(part!(st.np_find_entry)), "two");
    select_range(w, 0, 200);
    notepad_show_find(&w.tab, false);
    assert_eq!(entry_text(part!(st.np_find_entry)).len(), 200);
    // The go to bar closes when the find bar opens
    part!(st.np_goto_bar).set_visible(true);
    notepad_show_find(&w.tab, false);
    assert!(!visible(part!(st.np_goto_bar)));
    world_free(w);
}

fn replace() {
    if no_display() {
        return;
    }
    let w = &world_new("a.txt", None, "a cat, a Cat, a dog");
    let st = &w.st;
    assert!(key(w, gd::GDK_KEY_h, gd::GDK_CONTROL_MASK));
    assert!(visible(part!(st.np_replace_box)));
    set_entry(part!(st.np_replace_entry), "lion");
    // Nothing to replace yet: Replace finds first
    set_entry(part!(st.np_find_entry), "zzz");
    set_entry(part!(st.np_find_entry), "");
    click(part!(st.np_find_bar), 3);
    text_is(w, "a cat, a Cat, a dog");
    set_entry(part!(st.np_find_entry), "cat");
    assert_eq!(st.np_ms, 2);
    click(part!(st.np_find_bar), 3);
    text_is(w, "a lion, a Cat, a dog");
    status_is(w, "Occurrence replaced");
    assert_eq!(st.np_ms, 10);
    cursor_is(w, 10, 10);
    // One undo step
    buf(w).undo();
    text_is(w, "a cat, a Cat, a dog");
    buf(w).redo();
    // The text changed: the match is dropped, Enter finds first
    assert_eq!(st.np_ms, -1);
    assert!(entry_key(part!(st.np_replace_entry), gd::GDK_KEY_Return, 0));
    text_is(w, "a lion, a Cat, a dog");
    assert_eq!(st.np_ms, 10);
    // Enter again replaces; the last one: not found after
    assert!(entry_key(part!(st.np_replace_entry), gd::GDK_KEY_Return, 0));
    text_is(w, "a lion, a lion, a dog");
    status_is(w, "Cannot find \"cat\"");
    // Shift+Enter in the replace entry: the previous match
    set_entry(part!(st.np_find_entry), "a");
    assert!(entry_key(part!(st.np_replace_entry), gd::GDK_KEY_Return, gd::GDK_SHIFT_MASK));
    text_is(w, "a lion, a lion, a dog");
    // A selection equal to the query is replaced
    notepad_hide_find(&w.tab);
    set_text(w, "x dog y");
    notepad_show_find(&w.tab, true);
    set_entry(part!(st.np_find_entry), "zz");
    set_entry(part!(st.np_find_entry), "DOG");
    st.edit(|s| s.np_ms = -1);
    st.edit(|s| s.np_me = -1);
    select_range(w, 2, 5);
    click(part!(st.np_find_bar), 3);
    text_is(w, "x lion y");
    // A selection that is not the query: found first
    set_entry(part!(st.np_find_entry), "zz");
    set_entry(part!(st.np_find_entry), "y");
    st.edit(|s| s.np_ms = -1);
    st.edit(|s| s.np_me = -1);
    select_range(w, 0, 3);
    click(part!(st.np_find_bar), 3);
    text_is(w, "x lion y");
    assert_eq!(st.np_ms, 7);
    // A selection longer than the match
    st.edit(|s| s.np_ms = -1);
    st.edit(|s| s.np_me = -1);
    select_range(w, 6, 8);
    click(part!(st.np_find_bar), 3);
    text_is(w, "x lion y");
    set_text(w, "x lion yy");
    st.edit(|s| s.np_ms = -1);
    st.edit(|s| s.np_me = -1);
    select_range(w, 7, 9); // starts with the match, longer
    click(part!(st.np_find_bar), 3);
    text_is(w, "x lion yy");
    // The cursor moved off the current match: replaced there, the cursor after
    set_text(w, "a cat, a dog");
    set_entry(part!(st.np_find_entry), "zz");
    set_entry(part!(st.np_find_entry), "cat");
    assert_eq!(st.np_ms, 2);
    place_cursor(w, &buf(w).iter_at_offset(10));
    click(part!(st.np_find_bar), 3);
    text_is(w, "a lion, a dog");
    status_is(w, "Cannot find \"cat\"");
    cursor_is(w, 6, 6);
    // Replace All
    set_text(w, "aaa Aa");
    set_entry(part!(st.np_find_entry), "a");
    set_entry(part!(st.np_replace_entry), "ab");
    click(part!(st.np_find_bar), 4);
    text_is(w, "ababab abab");
    status_is(w, "Replaced 5 occurrences");
    assert_tags(w, "[0 1][2 3][4 5][7 8][9 10]", ""); // the "a" in the new text
    buf(w).undo();
    text_is(w, "aaa Aa");
    set_entry(part!(st.np_find_entry), "aaa");
    click(part!(st.np_find_bar), 4);
    status_is(w, "Replaced 1 occurrence");
    set_entry(part!(st.np_find_entry), "q");
    click(part!(st.np_find_bar), 4);
    status_is(w, "Cannot find \"q\"");
    // An empty query: nothing
    set_entry(part!(st.np_find_entry), "");
    status_is(w, "");
    click(part!(st.np_find_bar), 4);
    click(part!(st.np_find_bar), 3);
    status_is(w, "");
    text_is(w, "ab Aa");
    // The close button
    click(part!(st.np_find_bar), 2);
    assert!(!visible(part!(st.np_find_bar)));
    world_free(w);
}

fn goto() {
    if no_display() {
        return;
    }
    let w = &world_new("a.txt", None, "one\ntwo\nthree");
    let st = &w.st;
    place_cursor(w, &buf(w).iter_at_line(1).unwrap());
    notepad_show_find(&w.tab, false);
    set_entry(part!(st.np_find_entry), "three");
    assert!(key(w, gd::GDK_KEY_g, gd::GDK_CONTROL_MASK));
    assert!(visible(part!(st.np_goto_bar)));
    assert!(!visible(part!(st.np_find_bar))); // closed, the match selected
    cursor_is(w, 13, 8);
    assert_eq!(entry_text(part!(st.np_goto_entry)), "3"); // the line of the cursor: the match
    assert_eq!(part!(st.np_goto_entry).selection_bounds(), Some((0, 1)));
    let bad: [(&str, &str); 7] = [
        ("abc", "Type a line number"),
        ("", "Type a line number"),
        ("0", "Type a line number"),
        ("-1", "Type a line number"),
        ("2x", "Type a line number"),
        ("4", "The file has 3 lines"),
        ("99", "The file has 3 lines"),
    ];
    for (text, status) in bad {
        set_entry(part!(st.np_goto_entry), text);
        activate(part!(st.np_goto_entry));
        status_is(w, status);
        assert!(visible(part!(st.np_goto_bar)));
    }
    events_are("");
    set_entry(part!(st.np_goto_entry), " 3 \t");
    click(part!(st.np_goto_bar), 0);
    events_are("");
    let cursor = buf(w).iter_at_mark(&buf(w).get_insert());
    assert!(cursor.line() == 2 && cursor.starts_line());
    status_is(w, "");
    assert!(!visible(part!(st.np_goto_bar)));
    // Escape in the entry, the close button
    assert!(key(w, gd::GDK_KEY_G, gd::GDK_CONTROL_MASK));
    assert!(!entry_key(part!(st.np_goto_entry), gd::GDK_KEY_a, 0));
    assert!(entry_key(part!(st.np_goto_entry), gd::GDK_KEY_Escape, 0));
    assert!(!visible(part!(st.np_goto_bar)));
    assert!(key(w, gd::GDK_KEY_g, gd::GDK_CONTROL_MASK));
    click(part!(st.np_goto_bar), 1);
    assert!(!visible(part!(st.np_goto_bar)));
    // One line
    set_text(w, "x");
    assert!(key(w, gd::GDK_KEY_g, gd::GDK_CONTROL_MASK));
    set_entry(part!(st.np_goto_entry), "2");
    activate(part!(st.np_goto_entry));
    status_is(w, "The file has 1 line");
    // notepad_reset closes it
    notepad_reset(&w.tab);
    assert!(!visible(part!(st.np_goto_bar)));
    world_free(w);
}

fn save() {
    if no_display() {
        return;
    }
    let w = &world_new("doc.txt", None, "x");
    let st = &w.st;
    // No path: Ctrl+S asks for one
    assert!(key(w, gd::GDK_KEY_s, gd::GDK_CONTROL_MASK));
    events_are("");
    assert!(visible(part!(st.np_save_bar)));
    assert_eq!(entry_text(part!(st.np_save_entry)), "doc.txt");
    set_entry(part!(st.np_save_entry), "");
    activate(part!(st.np_save_entry));
    events_are("");
    assert!(!visible(part!(st.np_save_bar)));
    notepad_show_save_as(&w.tab);
    let dir = tmp_dir("test-notepad-XXXXXX");
    let target = dir.join("new.txt").to_string_lossy().into_owned();
    set_entry(part!(st.np_save_entry), &target);
    click(part!(st.np_save_bar), 0);
    events_are("");
    // Written there; the tab now that file
    assert_eq!(std::fs::read_to_string(&target).expect("written"), "x");
    assert_eq!(text(&w.tab.path).as_deref(), Some(target.as_str()));
    assert_eq!(text(&w.tab.name).as_deref(), Some("new.txt"));
    assert_eq!(label_text(last(w.tab.tab_label.get().unwrap())), "new.txt");
    let _ = std::fs::remove_file(&target);
    let _ = std::fs::remove_dir(&dir);
    assert!(!visible(part!(st.np_save_bar)));
    // Cancel, Escape
    notepad_show_save_as(&w.tab);
    click(part!(st.np_save_bar), 1);
    assert!(!visible(part!(st.np_save_bar)));
    events_are("");
    notepad_show_save_as(&w.tab);
    assert!(entry_key(part!(st.np_save_entry), gd::GDK_KEY_Escape, 0));
    assert!(!visible(part!(st.np_save_bar)));
    // An empty path as no path; no name: untitled.txt
    w.tab.path.set(Some(b""));
    w.tab.name.clear();
    assert!(key(w, gd::GDK_KEY_S, gd::GDK_CONTROL_MASK));
    assert_eq!(entry_text(part!(st.np_save_entry)), "untitled.txt");
    notepad_hide_save_as(&w.tab);
    // A path: saved (the real editor_save_current(): the current tab
    // written over the file, unmodified); Ctrl+Shift+S asks
    let save_dir = tmp_dir("test_editor_notepad-XXXXXX");
    w.tab.path.clear();
    let path = save_dir.join("doc.txt");
    w.tab.path.set(path.to_str().map(str::as_bytes));
    w.tab.final_break.set(Some("\n"));
    w.tab.line_ending.set(Some("Unix (LF)"));
    list_set(&w.app.editors, std::slice::from_ref(&w.tab));
    set_contents(
        &path,
        "older text
",
    );
    editor_watch_record(&w.tab); // as opened from it: no conflict
    buf(w).set_modified(true);
    assert!(key(w, gd::GDK_KEY_s, gd::GDK_CONTROL_MASK));
    let want = buffer_text(buf(w), false);
    let want_file = format!("{want}\n");
    assert_eq!(std::fs::read_to_string(&path).expect("saved"), want_file);
    assert!(!buf(w).is_modified());
    editor_watch_free(w.app);
    w.app.editors.borrow_mut().clear();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&save_dir);
    events_are("");
    assert!(!visible(part!(st.np_save_bar)));
    assert!(key(w, gd::GDK_KEY_S, gd::GDK_CONTROL_MASK | gd::GDK_SHIFT_MASK));
    assert!(visible(part!(st.np_save_bar)));
    events_are("");
    // notepad_reset closes every bar
    part!(st.np_goto_bar).set_visible(true);
    notepad_show_find(&w.tab, false);
    notepad_reset(&w.tab);
    assert!(!visible(part!(st.np_find_bar)));
    assert!(!visible(part!(st.np_goto_bar)));
    assert!(!visible(part!(st.np_save_bar)));
    // Escape closes them too
    notepad_show_save_as(&w.tab);
    part!(st.np_goto_bar).set_visible(true);
    notepad_show_find(&w.tab, false);
    part!(st.np_goto_bar).set_visible(true);
    assert!(key(w, gd::GDK_KEY_Escape, 0));
    assert!(!visible(part!(st.np_find_bar)));
    assert!(!visible(part!(st.np_goto_bar)));
    assert!(!visible(part!(st.np_save_bar)));

    // Save As over another file asks first; a failure is said
    world_free(w);
    let dir = tmp_dir("test-notepad-XXXXXX");
    let (doc, other) = (dir.join("doc.txt"), dir.join("other.txt"));
    std::fs::write(&doc, "x").unwrap();
    std::fs::write(&other, "kept").unwrap();
    let w = &world_new("doc.txt", Some(&doc.to_string_lossy()), "x");
    let st = &w.st;
    let read = || std::fs::read_to_string(&other).unwrap();
    let win = &w.win;
    let asked = || is_open(win);
    let save = |name: &str| {
        notepad_show_save_as(&w.tab);
        set_entry(part!(st.np_save_entry), name);
        activate(part!(st.np_save_entry));
    };
    // No: nothing written, the bar still there for another name
    save("other.txt");
    assert!(asked());
    assert_eq!(read(), "kept");
    dismiss_top(win);
    assert!(!asked());
    assert_eq!(read(), "kept");
    assert!(visible(part!(st.np_save_bar)));
    assert_eq!(text(&w.tab.name).as_deref(), Some("doc.txt"));
    // Replace, the last button
    save("other.txt");
    all_of::<Button>(win).last().unwrap().emit_clicked();
    assert!(!asked());
    assert_eq!(read(), "x");
    assert!(!visible(part!(st.np_save_bar)));
    assert_eq!(text(&w.tab.name).as_deref(), Some("other.txt"));
    // Its own file: no question
    save("other.txt");
    assert!(!asked() && !visible(part!(st.np_save_bar)));
    // A folder that is not there: said, the bar stays
    save("none/a.txt");
    assert!(!asked() && visible(part!(st.np_save_bar)));
    let said = label(part!(st.np_status_label));
    assert!(said.starts_with("Cannot save to "), "{said}");
    // No file yet: the name is taken from the application's folder
    w.tab.path.clear();
    w.app.base_dir.set(Some(dir.to_string_lossy().as_bytes()));
    save("new.txt");
    assert_eq!(std::fs::read_to_string(dir.join("new.txt")).unwrap(), "x");
    let _ = std::fs::remove_dir_all(&dir);
    world_free(w);
}

fn keys() {
    if no_display() {
        return;
    }
    let w = &world_new("a.txt", None, "one\ntwo\nthree");
    let st = &w.st;
    let c = gd::GDK_CONTROL_MASK;
    // Undo, redo (Ctrl+Y, Ctrl+Shift+Z)
    buf(w).insert(&mut buf(w).end_iter(), "!");
    assert!(key(w, gd::GDK_KEY_z, c));
    text_is(w, "one\ntwo\nthree");
    assert!(key(w, gd::GDK_KEY_y, c));
    text_is(w, "one\ntwo\nthree!");
    assert!(key(w, gd::GDK_KEY_Z, c));
    assert!(key(w, gd::GDK_KEY_Z, c | gd::GDK_SHIFT_MASK));
    text_is(w, "one\ntwo\nthree!");
    // Alignments
    assert!(key(w, gd::GDK_KEY_l, c));
    note_align(w);
    assert!(key(w, gd::GDK_KEY_E, c));
    note_align(w);
    assert!(key(w, gd::GDK_KEY_r, c));
    note_align(w);
    assert!(key(w, gd::GDK_KEY_J, c));
    note_align(w);
    events_are("[0 three!][37 three!][74 three!][74 three! align-fill]"); // 80 columns; fill keeps the spaces
    assert!(!key(w, gd::GDK_KEY_l, c | gd::GDK_SHIFT_MASK));
    // The Ctrl+K chord
    assert!(key(w, gd::GDK_KEY_k, c));
    assert!(st.np_chord_k);
    status_is(w, "Ctrl+K was pressed: waiting for the second key");
    assert!(!key(w, gd::GDK_KEY_Control_L, c));
    assert!(!key(w, gd::GDK_KEY_ISO_Level3_Shift, 0));
    assert!(st.np_chord_k);
    assert!(key(w, gd::GDK_KEY_x, c));
    assert!(!st.np_chord_k);
    status_is(w, "Ctrl+K: no command for this key");
    assert!(key(w, gd::GDK_KEY_K, c));
    assert!(key(w, gd::GDK_KEY_o, 0));
    status_is(w, "Ctrl+K: no command for this key");
    assert!(key(w, gd::GDK_KEY_k, c));
    assert!(key(w, gd::GDK_KEY_I, c)); // no help card: nothing
    status_is(w, "");
    assert!(!key(w, gd::GDK_KEY_k, c | gd::GDK_ALT_MASK));
    // Ctrl+K Ctrl+R: rename (no language server here)
    assert!(key(w, gd::GDK_KEY_k, c));
    assert!(key(w, gd::GDK_KEY_r, c));
    assert!(!st.np_chord_k);
    events_are("");
    message_is(w, "No code navigation for this file type");
    // Whole lines
    set_text(w, "one\ntwo\nthree");
    place_cursor(w, &buf(w).iter_at_line(1).unwrap());
    assert!(key(w, gd::GDK_KEY_Up, gd::GDK_ALT_MASK));
    text_is(w, "two\none\nthree");
    assert!(key(w, gd::GDK_KEY_KP_Down, gd::GDK_ALT_MASK));
    text_is(w, "one\ntwo\nthree");
    assert!(key(w, gd::GDK_KEY_KP_Up, gd::GDK_ALT_MASK));
    text_is(w, "two\none\nthree");
    assert!(key(w, gd::GDK_KEY_Down, gd::GDK_ALT_MASK | gd::GDK_SHIFT_MASK));
    text_is(w, "two\ntwo\none\nthree");
    assert!(key(w, gd::GDK_KEY_K, c | gd::GDK_SHIFT_MASK));
    text_is(w, "two\none\nthree");
    assert!(!key(w, gd::GDK_KEY_Up, gd::GDK_ALT_MASK | c));
    // Comments: none known for a text file
    assert!(key(w, gd::GDK_KEY_slash, c));
    message_is(w, "No comments known for this file type");
    assert!(key(w, gd::GDK_KEY_KP_Divide, c));
    message_is(w, "No comments known for this file type");
    w.tab.name.set(Some(b"a.c"));
    assert!(key(w, gd::GDK_KEY_slash, c));
    events_are("");
    status_is(w, "");
    text_is(w, "two\n// one\nthree"); // the line of the cursor
                                      // Code navigation without a language server: messages
    assert!(key(w, gd::GDK_KEY_minus, c | gd::GDK_ALT_MASK));
    message_is(w, "No previous location");
    assert!(key(w, gd::GDK_KEY_minus, c | gd::GDK_SHIFT_MASK));
    message_is(w, "No next location");
    assert!(key(w, gd::GDK_KEY_underscore, c | gd::GDK_SHIFT_MASK));
    message_is(w, "No next location");
    assert!(key(w, gd::GDK_KEY_KP_Subtract, c | gd::GDK_ALT_MASK));
    message_is(w, "No previous location");
    events_are("");
    // F6: the panels; Ctrl+F6 not taken
    app_events_subscribe(w.app, AppEvent::FocusNextPanel, Some(on_next_panel));
    app_events_subscribe(w.app, AppEvent::FocusPrevPanel, Some(on_prev_panel));
    assert!(key(w, gd::GDK_KEY_F6, 0));
    assert!(key(w, gd::GDK_KEY_F6, gd::GDK_SHIFT_MASK));
    events_are("[next panel][prev panel]");
    assert!(!key(w, gd::GDK_KEY_F6, c));
    assert!(!key(w, gd::GDK_KEY_F3, c));
    // Other keys taken
    let taken: [(i32, gd::GdkModifierType); 6] = [
        (gd::GDK_KEY_space, c),
        (gd::GDK_KEY_space, c | gd::GDK_SHIFT_MASK),
        (gd::GDK_KEY_M, c | gd::GDK_SHIFT_MASK),
        (gd::GDK_KEY_period, c),
        (gd::GDK_KEY_F8, 0),
        (gd::GDK_KEY_F8, gd::GDK_SHIFT_MASK),
    ];
    for (k, m) in taken {
        assert!(key(w, k, m));
    }
    // Not taken
    assert!(!key(w, gd::GDK_KEY_a, 0));
    assert!(!key(w, gd::GDK_KEY_q, c));
    assert!(!key(w, gd::GDK_KEY_F8, c));
    assert!(!key(w, gd::GDK_KEY_F2, 0));
    assert!(!key(w, gd::GDK_KEY_period, c | gd::GDK_ALT_MASK));
    // A click on the info label opens the Problems panel (kept to the end:
    // the page stays)
    let nb = new_notebook(w.app);
    click_of(part!(st.np_info_label), 0).emit_by_name::<()>("released", &[&1i32, &1.0f64, &1.0f64]);
    assert_eq!(nb.n_pages(), 1);
    world_free(w);
}
