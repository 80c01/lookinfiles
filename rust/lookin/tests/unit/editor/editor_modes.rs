//! editor_modes: the state and the three bars made for a tab (the old
//! status line hidden), the mode applied (the bar shown, Emacs overwrite
//! off, Vim's engine), the state freed; the text commands (alignments with
//! and without a width, fill paragraph, the case changes, indent /
//! unindent, find forward and backward with and without wrapping, replace
//! one and all, go to a line, the wrapping toggled); save as (relative to
//! the file or to the base folder, absolute, empty, a folder that is
//! missing with its message per mode, the tab renamed and its label); the
//! file's text (a final break, Vim's fixeol given to every view of the
//! buffer); the status bars of each mode and their refresh; the keys (C-u
//! in Emacs and not in Vim, the tab keys of Notepad and Vim stepping the
//! notebook, modifiers keeping C-u, Ctrl+Q left alone, no state), the keys
//! claimed (only with the focus in the view), the pending prefixes
//! cancelled, messages per mode, the tab label (modified, a buffer), the
//! bars' clip and shrinkable labels, the watch's hooks (auto reload per
//! mode, notices).

// Without GtkSourceView, the helpers of its cases are left unused
#![cfg_attr(not(have_gsv), allow(unused_imports, dead_code))]

use crate::support::app::{app_new, notice};
use crate::support::display::no_display;
use crate::support::editor::{buffer, list_push, list_remove, list_set, source_buffer, tag_ranges, view};
use crate::support::gui::{buffer_text, first, has_class, label_text, last, visible};
use crate::support::mode_state::Planted;
use crate::support::{set_contents, set_mtime, setenv, text, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::gdk::ffi as gd;
use gtk4::pango::EllipsizeMode;
use gtk4::prelude::*;
use gtk4::{
    Image, ImageType, Justification, Label, Notebook, Orientation, PolicyType, ScrolledWindow, TextBuffer, TextView,
    Widget, Window, WrapMode,
};
use lookin::core::app_events::{app_events_subscribe, APP_EVENT_FILES_CHANGED, APP_EVENT_STATUS_CHANGED};
use lookin::core::app_types::{App, EditorTab, Tab};
use lookin::editor::editor_defs::{
    CASE_CAPITALIZE, CASE_LOWER, CASE_TOGGLE, CASE_UPPER, EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE,
    EDITOR_MODE_VIM,
};
use lookin::editor::editor_fold::{editor_fold_attach, editor_fold_release};
use lookin::editor::editor_modes::*;
use lookin::editor::editor_modes_private::{
    mode_state, mode_state_put, mode_state_take, EMACS_MINI_GOTO_LINE, EMACS_MINI_NONE, EMACS_PREFIX_CTRL_X,
    EMACS_PREFIX_NONE, ORG_PREFIX_C_C, ORG_PREFIX_NONE,
};
use lookin::editor::editor_watch::{editor_watch_check_tab, editor_watch_free, editor_watch_record};
use lookin::vim::vim_engine::VimOptions;
use std::cell::RefCell;
use std::ffi::c_int;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::SystemTime;

pub const SUITE: Suite = Suite {
    name: "editor_modes",
    display: true,
    cases: &[
        ("init_apply_free", init_apply_free),
        ("align", align),
        ("case_indent", case_indent),
        ("find_replace", find_replace),
        ("goto_wrap", goto_wrap),
        ("save_as", save_as_case),
        ("file_text", file_text_case),
        ("status", status),
        ("keys", keys),
        ("attached_keys", attached_keys),
        ("claims_cancel", claims_cancel),
        ("message_label", message_label),
        ("bars", bars),
        ("watch_hooks", watch_hooks),
    ],
    init: Some(init),
    ..Suite::BASE
};

thread_local! {
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
}

/// A spare app, nothing subscribed: its events go nowhere
fn no_events() -> App {
    app_new()
}

fn init() {
    setenv("LANGUAGE", "C");
}

fn events_now() -> String {
    EVENTS.with(|e| e.borrow().clone())
}

fn events_clear() {
    EVENTS.with(|e| e.borrow_mut().clear());
}

fn on_files(_a: App) {
    EVENTS.with(|e| e.borrow_mut().push_str("[files]"));
}

fn on_status(_a: App) {
    EVENTS.with(|e| e.borrow_mut().push_str("[status]"));
}

struct World {
    app: App,
    tab: Tab,
    win: Window,
    nb: Notebook,
    /// held for the tab
    _tab_label: gtk4::Box,
    dir: PathBuf,
}

fn wait_ms(ms: u64) {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    while std::time::Instant::now() < end {
        crate::support::iterate(false);
    }
}

fn world_new(name: &str, mode: c_int, text: &str) -> World {
    let dir = tmp_dir("test-editor-modes-XXXXXX");
    let app = app_new();
    app.base_dir.set(dir.to_str().map(str::as_bytes));
    app_events_subscribe(app, APP_EVENT_FILES_CHANGED, Some(on_files));
    app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, Some(on_status));
    let win = Window::new();
    win.set_default_size(600, 300);
    app.window.set(Some(&win));
    let nb = Notebook::new();
    win.set_child(Some(&nb));
    let t = crate::support::editor::tab_new(app, None);
    t.name.set(Some(name.as_bytes()));
    t.mode.set(mode);
    let b = source_buffer();
    b.set_text(text);
    b.set_modified(false);
    b.place_cursor(&b.start_iter());
    t.buffer.set(Some(&b));
    let view = TextView::with_buffer(&b);
    t.view.set(Some(view.upcast_ref()));
    let scroll = ScrolledWindow::new();
    scroll.set_child(Some(&view));
    scroll.set_vexpand(true);
    t.scroll.set(Some(scroll.upcast_ref()));
    let container = gtk4::Box::new(Orientation::Vertical, 0);
    container.append(&scroll);
    t.container.set(Some(container.upcast_ref()));
    let status = gtk4::Box::new(Orientation::Horizontal, 0);
    container.append(&status);
    t.status_bar.set(Some(status.upcast_ref()));
    let tab_label = gtk4::Box::new(Orientation::Horizontal, 0);
    tab_label.append(&Image::new());
    tab_label.append(&Label::new(Some("-")));
    t.tab_label.set(Some(tab_label.upcast_ref()));
    nb.append_page(&Label::new(Some("first")), None::<&Widget>);
    nb.append_page(&container, Some(&tab_label));
    nb.append_page(&Label::new(Some("third")), None::<&Widget>);
    t.nb.set(Some(nb.upcast_ref()));
    list_set(&app.editors, std::slice::from_ref(&t));
    editor_modes_init_watch_hooks();
    editor_modes_init_tab(app, &t);
    win.present();
    nb.set_current_page(Some(1));
    wait_ms(30);
    events_clear();
    World { app, tab: t, win, nb, _tab_label: tab_label, dir }
}

fn world_free(w: World) {
    editor_watch_free(w.app);
    editor_modes_free_tab(&w.tab);
    w.win.destroy();
    wait_ms(10);
    w.tab.path.clear();
    w.tab.name.clear();
    w.app.editors.borrow_mut().clear();
    w.app.base_dir.clear();
    let _ = std::fs::remove_dir_all(&w.dir);
}

fn st_of(w: &World) -> Planted {
    Planted::of(&w.tab)
}

fn buf(w: &World) -> TextBuffer {
    buffer(&w.tab)
}

fn text_of(w: &World) -> String {
    buffer_text(&buf(w), true)
}

#[track_caller]
fn assert_text(w: &World, expected: &str) {
    assert_eq!(text_of(w), expected);
}

fn set_text(w: &World, text: &str) {
    buf(w).set_text(text);
}

fn select_range(w: &World, ins: i32, bound: i32) {
    let b = buf(w);
    b.select_range(&b.iter_at_offset(ins), &b.iter_at_offset(bound));
}

fn cursor_at(w: &World, offset: c_int) {
    select_range(w, offset, offset);
}

fn selection(w: &World) -> String {
    let b = buf(w);
    format!("{}-{}", b.iter_at_mark(&b.get_insert()).offset(), b.iter_at_mark(&b.selection_bound()).offset())
}

#[track_caller]
fn assert_selection(w: &World, expected: &str) {
    assert_eq!(selection(w), expected);
}

fn label(l: &Option<Label>) -> String {
    label_text(l.as_ref().expect("a label"))
}

fn shown(w: &Option<impl IsA<Widget>>) -> bool {
    w.as_ref().expect("a widget").get_visible()
}

fn set_label(l: &Option<Label>, text: &str) {
    l.as_ref().expect("a label").set_text(text);
}

fn tab_title(w: &World) -> String {
    label_text(last(w.tab.tab_label.get().unwrap()))
}

#[track_caller]
fn assert_tag(w: &World, name: &str, expected: &str) {
    assert_eq!(tag_ranges(&buf(w), name), expected);
}

fn file_text(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn key(w: &World, keyval: i32, state: gd::GdkModifierType) -> bool {
    editor_modes_handle_key(w.app, &w.tab, keyval as u32, 0, state) != 0
}

fn find(w: &World, q: &str, forward: bool, wrap: bool) -> bool {
    mode_find_next(&w.tab, q, forward, wrap)
}

fn replace(w: &World, q: &str, r: &str, all: bool) -> c_int {
    editor_mode_replace(&w.tab, q, r, all)
}

fn save_as(app: App, t: &Tab, path: &str) -> bool {
    editor_save_tab_as(app, t, path.as_bytes())
}

fn file_text_of(t: &Tab) -> String {
    String::from_utf8(editor_tab_file_text(t)).unwrap()
}

// ---------------------------------------------------------------------------

fn init_apply_free() {
    if no_display() {
        return;
    }
    let w = world_new("notes.txt", EDITOR_MODE_NOTEPAD, "one\ntwo");
    let t = w.tab.clone();
    let st = st_of(&w);
    assert!(st.tab.as_ptr() == Rc::as_ptr(&t));
    assert!(st.app.is_some_and(|a| std::ptr::eq(a, w.app)));
    // The three bars after the old status line, hidden; Notepad's shown
    assert!(!visible(t.status_bar.get().unwrap()));
    assert_eq!(t.status_bar.get().unwrap().next_sibling(), st.np_box.clone().and_upcast());
    assert_eq!(st.np_box.as_ref().unwrap().next_sibling(), st.emacs_box.clone().and_upcast());
    assert_eq!(st.emacs_box.as_ref().unwrap().next_sibling(), st.vim_box.clone().and_upcast());
    assert!(shown(&st.np_box));
    assert!(!shown(&st.emacs_box));
    assert!(!shown(&st.vim_box));
    // The alignment tags made
    let table = buf(&w).tag_table();
    let tags: [(&str, Justification); 4] = [
        ("align-left", Justification::Left),
        ("align-center", Justification::Center),
        ("align-right", Justification::Right),
        ("align-fill", Justification::Fill),
    ];
    for (name, just) in tags {
        assert_eq!(table.lookup(name).expect("a tag").justification(), just);
    }
    // Emacs: Notepad's find bar closed, its bar, overwrite off, the status
    // event
    assert!(key(&w, gd::GDK_KEY_f, gd::GDK_CONTROL_MASK));
    assert!(shown(&st.np_find_bar));
    events_clear();
    view(&t).set_overwrite(true);
    editor_modes_apply_mode(w.app, &t, EDITOR_MODE_EMACS);
    assert_eq!(t.mode.get(), EDITOR_MODE_EMACS);
    assert!(!shown(&st.np_box));
    assert!(shown(&st.emacs_box));
    assert!(!view(&t).overwrites());
    assert!(!shown(&st.np_find_bar));
    assert_eq!(events_now(), "[status]");
    assert_eq!(label(&st.emacs_ml_bufname), "notes.txt");
    // Vim, without app: no event
    events_clear();
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_VIM);
    assert!(shown(&st.vim_box));
    assert!(!shown(&st.emacs_box));
    assert_eq!(label(&st.vim_sl_mode), "NORMAL");
    assert_eq!(events_now(), "");
    // Org-mode: text mode off
    t.text_mode.set(true);
    editor_modes_apply_mode(w.app, &t, EDITOR_MODE_ORGMODE);
    assert!(!t.text_mode.get());
    assert!(shown(&st.emacs_box));
    assert!(!shown(&st.vim_box));
    // Back to Notepad
    view(&t).set_overwrite(true);
    editor_modes_apply_mode(w.app, &t, EDITOR_MODE_NOTEPAD);
    assert!(shown(&st.np_box));
    assert!(!view(&t).overwrites());
    // Freed: the state gone, twice is nothing
    editor_modes_free_tab(&t);
    assert!(mode_state(&t).is_none());
    editor_modes_free_tab(&t);
    editor_modes_apply_mode(w.app, &t, EDITOR_MODE_VIM);
    assert_eq!(t.mode.get(), EDITOR_MODE_NOTEPAD);
    world_free(w);
}

fn align_text(w: &World, just: g::GtkJustification, width: c_int) {
    editor_mode_align_text(&w.tab, just, width);
}

fn align() {
    if no_display() {
        return;
    }
    let w = world_new("a.txt", EDITOR_MODE_NOTEPAD, "  ab  \ncd\n\nef");
    // No width: the tag only, on the cursor's line
    cursor_at(&w, 3);
    align_text(&w, g::GTK_JUSTIFY_CENTER, 0);
    assert_text(&w, "  ab  \ncd\n\nef");
    assert_tag(&w, "align-center", "[0 6]");
    align_text(&w, g::GTK_JUSTIFY_RIGHT, -1);
    assert_tag(&w, "align-center", "");
    assert_tag(&w, "align-right", "[0 6]");
    // A width: centred / right / left by spaces, the text stripped
    align_text(&w, g::GTK_JUSTIFY_CENTER, 10);
    assert_text(&w, "    ab\ncd\n\nef");
    align_text(&w, g::GTK_JUSTIFY_RIGHT, 10);
    assert_text(&w, "        ab\ncd\n\nef");
    align_text(&w, g::GTK_JUSTIFY_LEFT, 10);
    assert_text(&w, "ab\ncd\n\nef");
    // Wider than the width: no padding
    align_text(&w, g::GTK_JUSTIFY_RIGHT, 1);
    assert_text(&w, "ab\ncd\n\nef");
    // Fill: the tag, the text kept
    align_text(&w, g::GTK_JUSTIFY_FILL, 10);
    assert_text(&w, "ab\ncd\n\nef");
    assert_tag(&w, "align-fill", "[0 2]");
    // A selection over lines (the empty one kept empty), to the end of its
    // last line
    select_range(&w, 0, 4);
    align_text(&w, g::GTK_JUSTIFY_RIGHT, 4);
    assert_text(&w, "  ab\n  cd\n\nef");
    // A selection from an empty line (as the C did: the empty line's end
    // is the next line's end, the two lines become one)
    select_range(&w, 10, 11);
    align_text(&w, g::GTK_JUSTIFY_CENTER, 6);
    assert_text(&w, "  ab\n  cd\n  ef");
    // A selection ending at a line start: to the end of that line
    select_range(&w, 0, 5);
    align_text(&w, g::GTK_JUSTIFY_LEFT, 6);
    assert_text(&w, "ab\ncd\n  ef");
    // An odd room: the half rounded down
    set_text(&w, "abc");
    cursor_at(&w, 0);
    align_text(&w, g::GTK_JUSTIFY_CENTER, 10);
    assert_text(&w, "   abc");
    align_text(&w, g::GTK_JUSTIFY_RIGHT, 10);
    assert_text(&w, "       abc");
    align_text(&w, g::GTK_JUSTIFY_RIGHT, 3); // just fits
    assert_text(&w, "abc");
    // An empty line stays empty
    set_text(&w, "ab\n");
    cursor_at(&w, 3);
    align_text(&w, g::GTK_JUSTIFY_CENTER, 10);
    assert_text(&w, "ab\n");
    assert_tag(&w, "align-center", "");
    world_free(w);
}

fn change_case(w: &World, mode: c_int) {
    editor_mode_change_case(&w.tab, mode);
}

fn indent(w: &World, unindent: bool) {
    editor_mode_indent_selection(&w.tab, unindent as c_int);
}

fn case_indent() {
    if no_display() {
        return;
    }
    let w = world_new("a.txt", EDITOR_MODE_NOTEPAD, "héllo wörld\nsecond line");
    // No selection: to the end of the word
    cursor_at(&w, 0);
    change_case(&w, CASE_UPPER);
    assert_text(&w, "HÉLLO wörld\nsecond line");
    cursor_at(&w, 2);
    change_case(&w, CASE_LOWER);
    assert_text(&w, "HÉllo wörld\nsecond line");
    // A selection
    select_range(&w, 0, 11);
    change_case(&w, CASE_TOGGLE);
    assert_text(&w, "héLLO WÖRLD\nsecond line");
    select_range(&w, 0, 23);
    change_case(&w, CASE_CAPITALIZE);
    assert_text(&w, "Héllo Wörld\nSecond Line");
    // Nothing to change: at the end
    cursor_at(&w, 23);
    change_case(&w, CASE_UPPER);
    assert_text(&w, "Héllo Wörld\nSecond Line");
    // Indent the cursor's line, then the selected lines; unindent by up to
    // four spaces or one tab
    cursor_at(&w, 13);
    indent(&w, false);
    assert_text(&w, "Héllo Wörld\n    Second Line");
    select_range(&w, 20, 2);
    indent(&w, false);
    assert_text(&w, "    Héllo Wörld\n        Second Line");
    set_text(&w, "      six\n\ttab\n  two\nnone\n\t\tx");
    select_range(&w, 0, 30);
    indent(&w, true);
    assert_text(&w, "  six\ntab\ntwo\nnone\n\tx");
    world_free(w);
}

fn find_replace() {
    if no_display() {
        return;
    }
    let w = world_new("a.txt", EDITOR_MODE_NOTEPAD, "foo bar foo\nFoo baz foo");
    // Forward from the cursor, the match selected; again from its end
    cursor_at(&w, 1);
    assert!(find(&w, "foo", true, false));
    assert_selection(&w, "8-11");
    assert!(find(&w, "foo", true, false));
    assert_selection(&w, "20-23"); // case matters
    assert!(!find(&w, "foo", true, false));
    assert_selection(&w, "20-23");
    assert!(find(&w, "foo", true, true)); // wrapped
    assert_selection(&w, "0-3");
    // Backward from the selection's start
    assert!(!find(&w, "foo", false, false));
    assert!(find(&w, "foo", false, true));
    assert_selection(&w, "20-23");
    assert!(find(&w, "foo", false, false));
    assert_selection(&w, "8-11");
    cursor_at(&w, 9);
    assert!(find(&w, "o", false, false));
    assert_selection(&w, "2-3");
    // Wrapping stops at the cursor: a match across it is not found
    set_text(&w, "xx foo");
    cursor_at(&w, 4);
    assert!(!find(&w, "foo", true, true));
    cursor_at(&w, 4);
    assert!(!find(&w, "foo", false, true));
    set_text(&w, "foo bar foo\nFoo baz foo");
    // The match scrolled to
    let mut lines = String::new();
    for i in 0..300 {
        lines.push_str(&format!("line {i}\n"));
    }
    lines.push_str("target");
    set_text(&w, &lines);
    cursor_at(&w, 0);
    wait_ms(50);
    let v = view(&w.tab).vadjustment().unwrap();
    assert_eq!(v.value(), 0.0);
    assert!(find(&w, "target", true, false));
    wait_ms(100);
    assert!(v.value() > 0.0);
    set_text(&w, "foo bar foo\nFoo baz foo");
    // Not found, empty
    assert!(!find(&w, "zzz", true, true));
    assert!(!find(&w, "", true, true));
    // Replace one: the selected match, then the next one selected
    select_range(&w, 8, 11);
    assert_eq!(replace(&w, "foo", "X", false), 1);
    assert_text(&w, "foo bar X\nFoo baz foo");
    assert_selection(&w, "18-21");
    // A selection that is not the query: the next match
    select_range(&w, 0, 2);
    assert_eq!(replace(&w, "foo", "Y", false), 1);
    assert_text(&w, "foo bar X\nFoo baz Y");
    assert_selection(&w, "0-3"); // the next (wrapped)
    assert_eq!(replace(&w, "nope", "Y", false), 0);
    // All, an empty replacement; the replacement holding the query
    assert_eq!(replace(&w, "o", "oo", true), 4);
    assert_text(&w, "foooo bar X\nFoooo baz Y");
    assert_eq!(replace(&w, "oo", "", true), 4);
    assert_text(&w, "f bar X\nF baz Y");
    // One undo step
    buf(&w).undo();
    assert_text(&w, "foooo bar X\nFoooo baz Y");
    // The text ending with the query
    set_text(&w, "ab");
    assert_eq!(replace(&w, "b", "", true), 1);
    assert_text(&w, "a");
    assert_eq!(replace(&w, "", "x", true), 0);
    world_free(w);
}

fn goto(w: &World, line: c_int) {
    editor_mode_goto_line(&w.tab, line);
}

fn goto_wrap() {
    if no_display() {
        return;
    }
    let w = world_new("a.txt", EDITOR_MODE_NOTEPAD, "one\ntwo\nthree");
    let st = st_of(&w);
    goto(&w, 2);
    assert_selection(&w, "4-4");
    assert!(st.np_info_label.is_some());
    goto(&w, 99);
    assert_selection(&w, "8-8");
    goto(&w, -3);
    assert_selection(&w, "0-0");
    goto(&w, 3);
    goto(&w, 0);
    assert_selection(&w, "0-0");
    // The bars refreshed even with the cursor already there
    set_label(&st.np_info_label, "-");
    goto(&w, 1);
    assert_ne!(label(&st.np_info_label), "-");
    // Wrap
    let t = w.tab.clone();
    assert_eq!(editor_mode_get_wrap(&t), 0);
    assert_ne!(editor_mode_toggle_wrap(&t), 0);
    assert_eq!(view(&t).wrap_mode(), WrapMode::WordChar);
    assert_ne!(editor_mode_get_wrap(&t), 0);
    view(&t).set_wrap_mode(WrapMode::Char);
    assert_ne!(editor_mode_get_wrap(&t), 0);
    assert_eq!(editor_mode_toggle_wrap(&t), 0);
    assert_eq!(view(&t).wrap_mode(), WrapMode::None);
    world_free(w);
}

fn save_as_case() {
    if no_display() {
        return;
    }
    let w = world_new("doc.txt", EDITOR_MODE_EMACS, "body");
    let t = w.tab.clone();
    let st = st_of(&w);
    let d = |p: &[&str]| -> String {
        let mut b = w.dir.clone();
        for x in p {
            b.push(x);
        }
        b.to_string_lossy().into_owned()
    };
    buffer(&t).set_modified(true);
    // Relative without a path: as the C did, by the base folder taken as a
    // file (in its parent folder)
    w.app.base_dir.set(Some(d(&["base"]).as_bytes()));
    assert!(save_as(w.app, &t, "a.txt"));
    let a = d(&["a.txt"]);
    assert_eq!(file_text(&a).as_deref(), Some("body"));
    assert_eq!(text(&t.path).as_deref(), Some(a.as_str()));
    assert_eq!(text(&t.name).as_deref(), Some("a.txt"));
    assert!(!buffer(&t).is_modified());
    assert_eq!(tab_title(&w), "a.txt");
    assert_eq!(events_now(), "[files][status]");
    let wrote = format!("Wrote {a}");
    assert_eq!(label(&st.emacs_mb_echo), wrote);
    // Relative to the file's folder
    let sub = d(&["sub"]);
    std::fs::create_dir(&sub).expect("made");
    let abs = d(&["sub", "b.txt"]);
    assert!(save_as(w.app, &t, &abs)); // absolute
    assert_eq!(text(&t.path).as_deref(), Some(abs.as_str()));
    assert!(save_as(w.app, &t, "c.txt")); // relative
    let c = d(&["sub", "c.txt"]);
    assert_eq!(text(&t.path).as_deref(), Some(c.as_str()));
    assert_eq!(file_text(&c).as_deref(), Some("body"));
    // A missing folder: FALSE, the message, the tab unchanged
    events_clear();
    let missing = d(&["no", "x.txt"]);
    buffer(&t).set_modified(true);
    assert!(!save_as(w.app, &t, &missing));
    assert_eq!(text(&t.path).as_deref(), Some(c.as_str()));
    assert!(buffer(&t).is_modified());
    assert!(label(&st.emacs_mb_echo).starts_with("Cannot save to "));
    assert_eq!(events_now(), "");
    // Vim: its message, written as Vim says
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_VIM);
    assert!(!save_as(w.app, &t, &missing));
    assert!(label(&st.vim_cl_echo).starts_with("Cannot save to "));
    let dd = d(&["sub", "d.txt"]);
    assert!(save_as(w.app, &t, &dd));
    assert_eq!(label(&st.vim_cl_echo), "\"d.txt\" 1L, 4B written"); // (the buffer's count)
    assert_eq!(file_text(&dd).as_deref(), Some("body\n")); // fixeol
                                                           // Empty: refused
    assert!(!save_as(w.app, &t, ""));
    assert_eq!(text(&t.path).as_deref(), Some(dd.as_str()));
    world_free(w);
}

fn file_text_case() {
    if no_display() {
        return;
    }
    let w = world_new("a.txt", EDITOR_MODE_NOTEPAD, "x\ny");
    let t = w.tab.clone();
    assert_eq!(file_text_of(&t), "x\ny");
    t.final_break.set(Some(c"\r\n"));
    assert_eq!(file_text_of(&t), "x\ny\r\n");
    // Vim's fixeol: a break of the line ending, for every view
    let other = EditorTab::new_tab();
    other.buffer.set(Some(&buffer(&t)));
    let stranger = EditorTab::new_tab();
    let strange = TextBuffer::new(None);
    stranger.buffer.set(Some(&strange));
    let po: Tab = other.clone();
    let ps: Tab = stranger.clone();
    list_push(&w.app.editors, &po);
    list_push(&w.app.editors, &ps);
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_VIM);
    t.final_break.set(Some(c""));
    t.line_ending.set(Some(c"Windows (CRLF)"));
    assert_eq!(file_text_of(&t), "x\ny\r\n");
    assert_eq!(t.final_break.get().map(|c| c.to_str().unwrap()), Some("\r\n"));
    assert_eq!(po.final_break.get().map(|c| c.to_str().unwrap()), Some("\r\n"));
    assert!(ps.final_break.get().is_none());
    // An empty text: no break added
    t.final_break.set(None);
    set_text(&w, "");
    assert_eq!(file_text_of(&t), "");
    assert!(t.final_break.get().is_none());
    list_remove(&w.app.editors, &po);
    list_remove(&w.app.editors, &ps);
    world_free(w);
}

fn status() {
    if no_display() {
        return;
    }
    let w = world_new("notes.txt", EDITOR_MODE_NOTEPAD, "one\ntwo\nthree");
    let t = w.tab.clone();
    let st = st_of(&w);
    t.line_ending.set(Some(c"Windows (CRLF)"));
    cursor_at(&w, 5);
    editor_modes_update_status(&t);
    assert_eq!(label(&st.np_file_label), "notes.txt");
    assert!(label(&st.np_info_label).contains("Ln 2, Col 2"));
    assert!(label(&st.np_info_label).contains("Windows (CRLF)"));
    assert_eq!(label(&st.emacs_ml_linecol), "L2 C2");
    assert_eq!(label(&st.emacs_ml_bufname), "notes.txt");
    assert_eq!(label(&st.emacs_ml_status), "-U\\--- "); // \\ : DOS
    assert!(label(&st.vim_sl_info).contains("dos"));
    // Modified: each bar says so
    buffer(&t).set_modified(true);
    assert_eq!(label(&st.emacs_ml_status), "-U\\**- ");
    assert!(label(&st.vim_sl_file).contains("[+]"));
    // The labels follow the cursor and edits
    cursor_at(&w, 0);
    assert_eq!(label(&st.emacs_ml_linecol), "L1 C1");
    // Refresh: every tab
    set_label(&st.emacs_ml_linecol, "-");
    editor_modes_refresh_bars(w.app);
    assert_eq!(label(&st.emacs_ml_linecol), "L1 C1");
    set_label(&st.emacs_ml_linecol, "-");
    editor_modes_refresh_git(w.app); // the Git facts forgotten, the bars refreshed
    assert_eq!(label(&st.emacs_ml_linecol), "L1 C1");
    // Emacs' position: Top on the first line of more than 100, Bot on the
    // last, All between
    assert_eq!(label(&st.emacs_ml_pos), "All (33%)");
    set_text(&w, &"x\n".repeat(150));
    cursor_at(&w, 0);
    assert_eq!(label(&st.emacs_ml_pos), "Top (0%)");
    cursor_at(&w, 300);
    assert_eq!(label(&st.emacs_ml_pos), "Bot (100%)");
    set_text(&w, "one\ntwo\nthree");
    // A diagnostic shown, none on the line now: cleared ("Ready" in
    // Notepad), unless a prompt, a prefix, a chord or a sticky message
    // holds the place
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_NOTEPAD);
    st.edit(|s| s.diag_shown = 1);
    st.edit(|s| s.np_chord_k = 1);
    set_label(&st.np_status_label, "chord");
    editor_modes_update_status(&t);
    assert_eq!(label(&st.np_status_label), "chord");
    st.edit(|s| s.np_chord_k = 0);
    editor_modes_update_status(&t);
    assert_eq!(label(&st.np_status_label), "Ready");
    assert_eq!(st.diag_shown, 0);
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_EMACS);
    st.edit(|s| s.diag_shown = 1);
    st.edit(|s| s.emacs_mini_mode = EMACS_MINI_GOTO_LINE);
    set_label(&st.emacs_mb_echo, "held");
    editor_modes_update_status(&t);
    assert_eq!(label(&st.emacs_mb_echo), "held");
    st.edit(|s| s.emacs_mini_mode = EMACS_MINI_NONE);
    st.edit(|s| s.org_prefix = ORG_PREFIX_C_C);
    editor_modes_update_status(&t);
    assert_eq!(label(&st.emacs_mb_echo), "held");
    st.edit(|s| s.org_prefix = ORG_PREFIX_NONE);
    st.edit(|s| s.emacs_prefix = EMACS_PREFIX_CTRL_X);
    editor_modes_update_status(&t);
    assert_eq!(label(&st.emacs_mb_echo), "held");
    st.edit(|s| s.emacs_prefix = EMACS_PREFIX_NONE);
    editor_modes_update_status(&t);
    assert_eq!(label(&st.emacs_mb_echo), "");
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_VIM);
    st.edit(|s| s.diag_shown = 1);
    set_label(&st.vim_cl_echo, "held");
    st.edit(|s| s.vim_echo_sticky = 1);
    editor_modes_update_status(&t);
    assert_eq!(label(&st.vim_cl_echo), "held");
    st.edit(|s| s.vim_echo_sticky = 0);
    st.edit(|s| s.vim_ctrl_w = 1);
    editor_modes_update_status(&t);
    assert_eq!(label(&st.vim_cl_echo), "held");
    st.edit(|s| s.vim_ctrl_w = 0);
    editor_modes_update_status(&t);
    assert_eq!(label(&st.vim_cl_echo), "");
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_EMACS);
    // No name: the facts kept until Git's refresh forgets them (an empty
    // path then, never *scratch* nor [No Name]); Vim's info: the word, the
    // type, the line ending
    let name = t.name.take();
    editor_modes_update_status(&t);
    assert_eq!(label(&st.emacs_ml_bufname), "notes.txt"); // the facts kept
    editor_modes_refresh_git(w.app); // forgotten, read again
    assert_eq!(label(&st.emacs_ml_bufname), ""); // (an empty path, never *scratch*)
    assert_eq!(label(&st.vim_sl_file), " [+]"); // (never [No Name])
    t.name.set(Some(b"a.py"));
    editor_modes_refresh_git(w.app);
    assert_eq!(label(&st.vim_sl_info), "three  py  utf-8[dos]"); // word, type, line ending
    t.name.set(name.as_deref());
    #[cfg(have_gsv)]
    {
        // The highlighting by the path's name, not the tab's; Python's "python3"
        // shown "python"
        let real = t.path.get();
        t.path.set(w.dir.join("a.py").to_str().map(str::as_bytes));
        editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_VIM);
        let lang = crate::support::gui::prop::<gtk4::glib::Object>(&buffer(&t), "language");
        assert_eq!(crate::support::gui::prop::<String>(&lang, "id"), "python3");
        editor_modes_refresh_git(w.app);
        assert!(label(&st.vim_sl_info).contains("  python  "));
        t.path.clear();
        t.path.set(real.as_deref());
        editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_EMACS);
        editor_modes_refresh_git(w.app);
    }
    // Vim's Visual mode, either way: the column of Vim's cursor
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_VIM);
    cursor_at(&w, 0);
    key(&w, gd::GDK_KEY_v, 0);
    key(&w, gd::GDK_KEY_l, 0);
    assert_eq!(label(&st.vim_sl_mode), "VISUAL");
    assert!(label(&st.vim_sl_ruler).ends_with(":  2"));
    key(&w, gd::GDK_KEY_Escape, 0);
    cursor_at(&w, 2);
    key(&w, gd::GDK_KEY_v, 0);
    key(&w, gd::GDK_KEY_h, 0);
    assert!(label(&st.vim_sl_ruler).ends_with(":  2"));
    // A passive view: the cursor it keeps
    key(&w, gd::GDK_KEY_Escape, 0);
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_EMACS);
    let b = buffer(&t);
    t.view_insert.set(Some(&b.create_mark(None, &b.iter_at_offset(9), false)));
    t.view_passive.set(true);
    cursor_at(&w, 0);
    assert_eq!(label(&st.emacs_ml_linecol), "L3 C2");
    t.view_passive.set(false);
    editor_modes_update_status(&t);
    assert_eq!(label(&st.emacs_ml_linecol), "L1 C1");
    world_free(w);
}

fn page(w: &World) -> u32 {
    w.nb.current_page().expect("a page")
}

fn keys() {
    if no_display() {
        return;
    }
    let w = world_new("notes.txt", EDITOR_MODE_EMACS, "one two");
    let t = w.tab.clone();
    let st = st_of(&w);
    let ctrl = gd::GDK_CONTROL_MASK;
    // C-u: the argument, kept by modifiers, cleared by a command
    assert!(key(&w, gd::GDK_KEY_u, ctrl));
    assert_ne!(st.emacs_universal_arg, 0);
    assert_eq!(label(&st.emacs_mb_echo), "C-u-");
    key(&w, gd::GDK_KEY_Shift_L, gd::GDK_SHIFT_MASK);
    assert_ne!(st.emacs_universal_arg, 0);
    key(&w, gd::GDK_KEY_f, ctrl);
    assert_eq!(st.emacs_universal_arg, 0);
    // C-M-u is not C-u
    key(&w, gd::GDK_KEY_u, ctrl | gd::GDK_ALT_MASK);
    assert_eq!(st.emacs_universal_arg, 0);
    // Under a prefix, C-u belongs to it
    assert!(key(&w, gd::GDK_KEY_x, ctrl));
    assert_ne!(st.emacs_prefix, EMACS_PREFIX_NONE);
    key(&w, gd::GDK_KEY_u, ctrl);
    assert_eq!(st.emacs_universal_arg, 0);
    st.edit(|s| s.emacs_prefix = EMACS_PREFIX_NONE);
    st.edit(|s| s.org_prefix = ORG_PREFIX_C_C); // an Org prefix: neither
    key(&w, gd::GDK_KEY_u, ctrl);
    assert_eq!(st.emacs_universal_arg, 0);
    st.edit(|s| s.org_prefix = ORG_PREFIX_NONE);
    // C-SPC C-SPC and C-@ C-@ (the mark toggled when pressed in a row)
    key(&w, gd::GDK_KEY_g, ctrl);
    key(&w, gd::GDK_KEY_space, ctrl);
    key(&w, gd::GDK_KEY_space, ctrl);
    let twice = label(&st.emacs_mb_echo);
    key(&w, gd::GDK_KEY_g, ctrl);
    key(&w, gd::GDK_KEY_at, ctrl);
    key(&w, gd::GDK_KEY_at, ctrl);
    assert_eq!(label(&st.emacs_mb_echo), twice);
    key(&w, gd::GDK_KEY_g, ctrl);
    key(&w, gd::GDK_KEY_at, ctrl);
    assert_ne!(label(&st.emacs_mb_echo), twice);
    // The C-l cycle restarts on another key, not on a modifier
    st.edit(|s| s.emacs_recenter_step = 2);
    key(&w, gd::GDK_KEY_Control_L, ctrl);
    assert_eq!(st.emacs_recenter_step, 2);
    key(&w, gd::GDK_KEY_Caps_Lock, 0);
    key(&w, gd::GDK_KEY_ISO_Level3_Shift, 0);
    assert_eq!(st.emacs_recenter_step, 2);
    key(&w, gd::GDK_KEY_l, 0); // l alone: another key
    assert_eq!(st.emacs_recenter_step, 0);
    st.edit(|s| s.emacs_recenter_step = 2);
    key(&w, gd::GDK_KEY_b, ctrl);
    assert_eq!(st.emacs_recenter_step, 0);
    st.edit(|s| s.emacs_last_set_mark = 1);
    key(&w, gd::GDK_KEY_Alt_L, gd::GDK_ALT_MASK);
    assert_ne!(st.emacs_last_set_mark, 0);
    key(&w, gd::GDK_KEY_b, ctrl);
    assert_eq!(st.emacs_last_set_mark, 0);
    // Vim: C-u is not the argument
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_VIM);
    key(&w, gd::GDK_KEY_u, ctrl);
    assert_eq!(st.emacs_universal_arg, 0);
    // The tab keys: Notepad / Vim Ctrl+PgDn steps the notebook
    assert_eq!(page(&w), 1);
    assert!(key(&w, gd::GDK_KEY_Page_Down, ctrl));
    assert_eq!(page(&w), 2);
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_NOTEPAD);
    assert!(key(&w, gd::GDK_KEY_Page_Up, ctrl));
    assert_eq!(page(&w), 1);
    assert!(key(&w, gd::GDK_KEY_Tab, ctrl));
    assert_eq!(page(&w), 2);
    // Emacs: not those
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_EMACS);
    key(&w, gd::GDK_KEY_Page_Down, ctrl);
    assert_eq!(page(&w), 2);
    // Ctrl+Q never; no state, no tab
    assert!(!key(&w, gd::GDK_KEY_q, ctrl));
    // step_tab: the notebook holding the page; the tab's nb; none
    w.nb.set_current_page(Some(1));
    editor_modes_step_tab(&t, -1);
    assert_eq!(page(&w), 0);
    t.nb.clear(); // the notebook holding the page, whatever tab->nb says
    editor_modes_step_tab(&t, -1); // around
    assert_eq!(page(&w), 2);
    t.nb.set(Some(w.nb.upcast_ref()));
    let loose = Label::new(Some("loose"));
    let container = t.container.get();
    t.container.set(Some(loose.upcast_ref()));
    editor_modes_step_tab(&t, 1);
    assert_eq!(page(&w), 0);
    t.nb.clear();
    editor_modes_step_tab(&t, 1);
    assert_eq!(page(&w), 0);
    t.container.clear();
    editor_modes_step_tab(&t, 1);
    t.container.set(container.as_ref());
    t.nb.set(Some(w.nb.upcast_ref()));
    w.nb.set_current_page(Some(1));
    // Without a state
    let saved = mode_state_take(&t).expect("a state");
    assert!(!key(&w, gd::GDK_KEY_u, ctrl));
    mode_state_put(&t, saved);
    world_free(w);
}

/// The keys of the modules attached go first: LaTeX's (by the path), the
/// folds'
fn attached_keys() {
    if no_display() {
        return;
    }
    let w = world_new("a.tex", EDITOR_MODE_NOTEPAD, "");
    w.tab.path.set(w.dir.join("a.tex").to_str().map(str::as_bytes));
    assert!(key(&w, gd::GDK_KEY_b, gd::GDK_CONTROL_MASK));
    assert_text(&w, "\\textbf{}");
    world_free(w);
    let w = world_new("main.c", EDITOR_MODE_NOTEPAD, "x");
    w.tab.path.set(w.dir.join("main.c").to_str().map(str::as_bytes));
    editor_fold_attach(w.app, &w.tab);
    assert!(key(&w, gd::GDK_KEY_bracketright, gd::GDK_CONTROL_MASK | gd::GDK_SHIFT_MASK));
    assert_eq!(label(&st_of(&w).np_status_label), "No fold here");
    editor_fold_release(&w.tab);
    world_free(w);
}

fn claims(w: &World, keyval: i32, state: gd::GdkModifierType) -> bool {
    editor_modes_claims_key(w.app, keyval as u32, state) != 0
}

fn claims_cancel() {
    if no_display() {
        return;
    }
    let w = world_new("todo.org", EDITOR_MODE_ORGMODE, "* A\nx");
    let t = w.tab.clone();
    let st = st_of(&w);
    let alt = gd::GDK_ALT_MASK;
    // Claimed: Org's M-Right, with the focus in the view
    w.app.set_last_focused(Some(&t));
    view(&t).grab_focus();
    wait_ms(20);
    assert!(claims(&w, gd::GDK_KEY_Right, alt));
    assert!(!claims(&w, gd::GDK_KEY_a, 0));
    // Focus elsewhere, no tab, no window, no app, no state
    GtkWindowExt::set_focus(&w.win, None::<&Widget>);
    assert!(!claims(&w, gd::GDK_KEY_Right, alt));
    view(&t).grab_focus();
    w.app.set_last_focused(None);
    assert!(!claims(&w, gd::GDK_KEY_Right, alt));
    w.app.set_last_focused(Some(&t));
    let taken = mode_state_take(&t).expect("a state");
    assert!(!claims(&w, gd::GDK_KEY_Right, alt));
    mode_state_put(&t, taken);
    w.app.window.clear();
    assert!(!claims(&w, gd::GDK_KEY_Right, alt));
    w.app.window.set(Some(&w.win));
    // Vim's keys (Ctrl+R: redo): claimed in Vim only
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_VIM);
    assert!(claims(&w, gd::GDK_KEY_r, gd::GDK_CONTROL_MASK));
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_NOTEPAD);
    assert!(!claims(&w, gd::GDK_KEY_r, gd::GDK_CONTROL_MASK));
    // Cancel: the prefixes and C-u gone, the message cleared
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_EMACS);
    st.edit(|s| s.emacs_prefix = EMACS_PREFIX_CTRL_X);
    st.edit(|s| s.org_prefix = ORG_PREFIX_C_C);
    st.edit(|s| s.emacs_universal_arg = 1);
    set_label(&st.emacs_mb_echo, "C-x-");
    editor_modes_cancel_pending(&t);
    assert_eq!(st.emacs_prefix, EMACS_PREFIX_NONE);
    assert_eq!(st.org_prefix, ORG_PREFIX_NONE);
    assert_eq!(st.emacs_universal_arg, 0);
    assert_eq!(label(&st.emacs_mb_echo), "");
    // Nothing pending: the message stays
    set_label(&st.emacs_mb_echo, "kept");
    editor_modes_cancel_pending(&t);
    assert_eq!(label(&st.emacs_mb_echo), "kept");
    st.edit(|s| s.emacs_universal_arg = 1);
    editor_modes_cancel_pending(&t);
    assert_eq!(label(&st.emacs_mb_echo), "");
    st.edit(|s| s.org_prefix = ORG_PREFIX_C_C);
    set_label(&st.emacs_mb_echo, "C-c-");
    editor_modes_cancel_pending(&t);
    assert_eq!(label(&st.emacs_mb_echo), "");
    // Vim: its pending keys cancelled (its command line cleared)
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_VIM);
    key(&w, gd::GDK_KEY_d, 0);
    st.edit(|s| s.emacs_universal_arg = 1);
    set_label(&st.vim_cl_echo, "x");
    editor_modes_cancel_pending(&t);
    assert_eq!(st.emacs_universal_arg, 0);
    assert_eq!(label(&st.vim_cl_echo), "");
    world_free(w);
}

fn message(t: &Tab, msg: &str) {
    message_str(t, msg);
}

fn message_label() {
    if no_display() {
        return;
    }
    let w = world_new("notes.txt", EDITOR_MODE_NOTEPAD, "x");
    let t = w.tab.clone();
    let st = st_of(&w);
    // The labels of the Notepad bar shrink with an ellipsis
    for (l, at) in [
        (&st.np_file_label, EllipsizeMode::Start),
        (&st.np_status_label, EllipsizeMode::End),
        (&st.np_info_label, EllipsizeMode::End),
    ] {
        assert_eq!(l.as_ref().unwrap().ellipsize(), at);
    }
    // Each mode its own place, the diagnostic flag cleared
    st.edit(|s| s.diag_shown = 1);
    st.np_status_label.as_ref().unwrap().add_css_class("editor-diag-error");
    message(&t, "np");
    assert_eq!(label(&st.np_status_label), "np");
    assert_eq!(st.diag_shown, 0);
    assert!(!has_class(st.np_status_label.as_ref().unwrap(), "editor-diag-error"));
    message(&t, "");
    assert_eq!(label(&st.np_status_label), "");
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_EMACS);
    message(&t, "em");
    assert_eq!(label(&st.emacs_mb_echo), "em");
    assert_eq!(label(&st.np_status_label), "");
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_ORGMODE);
    message(&t, "org");
    assert_eq!(label(&st.emacs_mb_echo), "org");
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_VIM);
    st.edit(|s| s.diag_shown = 1);
    message(&t, "vi");
    assert_eq!(label(&st.vim_cl_echo), "vi");
    assert_eq!(st.diag_shown, 0);
    // The tab label: the name, a dot when modified (not for a buffer), the
    // icon
    editor_tab_label_update(&t);
    assert_eq!(tab_title(&w), "notes.txt");
    let icon = first(t.tab_label.get().unwrap()).downcast::<Image>().unwrap();
    assert_ne!(icon.storage_type(), ImageType::Empty);
    buffer(&t).set_modified(true);
    editor_tab_label_update(&t);
    assert_eq!(tab_title(&w), "notes.txt  \u{2022}");
    t.is_buffer.set(true);
    editor_tab_label_update(&t);
    assert_eq!(tab_title(&w), "notes.txt"); // no file
    t.path.set(Some(b"/n/notes.txt"));
    editor_tab_label_update(&t);
    assert_eq!(tab_title(&w), "notes.txt  \u{2022}"); // a note not saved
    t.path.clear();
    world_free(w);
}

fn bars() {
    if no_display() {
        return;
    }
    // The clip takes the child's hexpand, never the pointer
    let l = Label::new(Some("text"));
    l.set_hexpand(true);
    let clip = bar_clip(l.upcast_ref()).downcast::<ScrolledWindow>().expect("a scrolled window");
    assert!(!clip.can_target());
    assert_eq!(l.parent(), clip.child()); // (in a viewport)
    assert_eq!(clip.policy(), (PolicyType::External, PolicyType::Never));
    assert!(clip.hexpands());
    assert!(clip.propagates_natural_height());
    assert!(!bar_clip(Label::new(Some("x")).upcast_ref()).hexpands());
    // The CSS loaded once (twice is nothing)
    editor_modes_load_css();
    editor_modes_load_css();
}

fn watch_hooks() {
    if no_display() {
        return;
    }
    let w = world_new("f.txt", EDITOR_MODE_NOTEPAD, "old\n");
    let t = w.tab.clone();
    let st = st_of(&w);
    let path = w.dir.join("f.txt").to_string_lossy().into_owned();
    t.path.set(Some(path.as_bytes()));
    set_contents(&path, "old\n");
    editor_watch_record(&t);
    // Changed on disk: Notepad reloads, with a notice
    set_contents(&path, "new\n");
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs();
    set_mtime(&path, now + 10);
    editor_watch_check_tab(w.app, &t, false);
    assert_text(&w, "new"); // (the final break apart)
    assert!(notice(w.app).is_some());
    // Emacs: not reloaded without auto-revert, said in the echo area
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_EMACS);
    set_contents(&path, "newer\n");
    set_mtime(&path, now + 20);
    set_label(&st.emacs_mb_echo, "-");
    editor_watch_check_tab(w.app, &t, true);
    assert_text(&w, "new"); // (the final break apart)
    assert_ne!(label(&st.emacs_mb_echo), "-");
    // Modified in Notepad: not reloaded, the conflict banner (first in the
    // page) shown; hidden in Emacs, shown again back in Notepad
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_NOTEPAD);
    buffer(&t).set_modified(true);
    set_mtime(&path, now + 25);
    editor_watch_check_tab(w.app, &t, false);
    assert_text(&w, "new");
    let banner = &first(t.container.get().unwrap());
    assert_ne!(Some(banner), t.scroll.get().as_ref());
    assert!(visible(banner));
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_EMACS);
    assert!(!visible(banner));
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_NOTEPAD);
    assert!(visible(banner));
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_EMACS);
    buffer(&t).set_modified(false);
    // With auto-revert: reloaded
    st.edit(|s| s.emacs_auto_revert = 1);
    set_mtime(&path, now + 30);
    editor_watch_check_tab(w.app, &t, false);
    assert_text(&w, "newer");
    // Vim with 'noautoread': not reloaded, said on its command line; with
    // 'autoread': reloaded
    editor_modes_apply_mode(no_events(), &t, EDITOR_MODE_VIM);
    let vim = st.vim.clone().unwrap();
    let o = &vim.opt;
    o.set(VimOptions { autoread: 0, ..o.get() });
    set_contents(&path, "newest\n");
    set_mtime(&path, now + 40);
    set_label(&st.vim_cl_echo, "-");
    editor_watch_check_tab(w.app, &t, true);
    assert_text(&w, "newer");
    assert_ne!(label(&st.vim_cl_echo), "-");
    o.set(VimOptions { autoread: 1, ..o.get() });
    set_mtime(&path, now + 50);
    editor_watch_check_tab(w.app, &t, false);
    assert_text(&w, "newest");
    world_free(w);
}
