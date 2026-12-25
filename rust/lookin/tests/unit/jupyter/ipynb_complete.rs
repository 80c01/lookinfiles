//! ipynb_complete: completion by the kernel in a tab made by hand
//! (support/ipynb_test_tab.rs), with a real kernel (ipynb_kernel) whose
//! bridge says it is idle and reads the requests without answering: the
//! test answers in its place. Tab and Ctrl+Space, where they ask and where
//! not; one match put in at once, several in a list filtered as you type,
//! the keys of the list, the kinds' tags; answers to an old request, no
//! match, code erased while waiting. Needs a display.

use crate::support::display::no_display;
use crate::support::gui::{all_of, buffer_text, children, has_class, label_text, visible};
use crate::support::ipynb_test_tab::{root, spin, tab, view_of};
use crate::support::{setenv, Suite};
use gtk4::gdk::{Key, ModifierType};
use gtk4::prelude::*;
use gtk4::{Label, Popover, TextBuffer, Window};
use lookin::jupyter::ipynb_complete::{
    ipynb_complete_attach, ipynb_complete_hide, ipynb_complete_key, ipynb_complete_release, ipynb_complete_reply,
};
use lookin::jupyter::ipynb_kernel::KernelState;
use lookin::jupyter::ipynb_kernel::{IpynbKernel, IpynbKernelCallbacks};
use lookin::jupyter::ipynb_tab_private::IpynbTab;
use std::ffi::c_int;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "ipynb_complete",
    display: true,
    cases: &[
        ("list", list),
        ("one_match", one_match),
        ("where_it_asks", where_it_asks),
        ("answers_dropped", answers_dropped),
    ],
    ..Suite::BASE
};

// IPYNB_KERNEL_IDLE of jupyter/ipynb_kernel.rs

const DOC: &str = concat!(
    "{\"cells\": [{\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [],",
    " \"source\": \"x = 1\\npr\"}, {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": \"pr\"}],",
    " \"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 5}"
);

/// A kernel whose bridge says it is idle (idle: else it says nothing)
fn kernel_new(idle: bool) -> Option<std::rc::Rc<IpynbKernel>> {
    let k = IpynbKernel::new(IpynbKernelCallbacks::default());
    let script = if idle {
        "printf '%s\\n' '{\"ev\": \"status\", \"state\": \"idle\"}'; cat > /dev/null"
    } else {
        "cat > /dev/null"
    };
    let tmp = glib::tmp_dir();
    assert!(k.start(&[b"sh", b"-c", script.as_bytes()], None, b"", tmp.to_str().unwrap().as_bytes()).is_ok());
    let end = Instant::now() + Duration::from_secs(10);
    while idle && k.state() != KernelState::Idle && Instant::now() < end {
        glib::MainContext::default().iteration(true);
    }
    Some(std::rc::Rc::new(k))
}

/// The state of the tab's kernel
fn kernel_state(t: &IpynbTab) -> KernelState {
    t.kernel.borrow().as_ref().expect("a kernel").state()
}

const NONE: ModifierType = ModifierType::empty();
const CTRL: ModifierType = ModifierType::CONTROL_MASK;
const SHIFT: ModifierType = ModifierType::SHIFT_MASK;

fn setup(kernel: bool) -> (Rc<IpynbTab>, Window) {
    setenv("LANGUAGE", "C");
    let (t, win) = tab(Some(DOC));
    ipynb_complete_attach(&t, &view_of(&t, 0));
    if kernel {
        t.kernel.replace(kernel_new(true));
        assert_eq!(kernel_state(&t), KernelState::Idle);
    }
    spin(30);
    (t, win)
}

fn teardown(t: &IpynbTab, win: &Window) {
    ipynb_complete_release(t);
    assert!(t.complete.borrow().is_none());
    spin(10);
    t.kernel.take();
    win.destroy();
    spin(20);
}

fn buffer_of(t: &IpynbTab, index: u32) -> TextBuffer {
    view_of(t, index).buffer()
}

/// Focus the view at index, the cursor at offset (-1: the end)
fn focus_at(t: &IpynbTab, index: u32, offset: c_int) {
    view_of(t, index).grab_focus();
    let b = buffer_of(t, index);
    b.place_cursor(&b.iter_at_offset(offset)); // (-1: the end)
    spin(10);
}

#[track_caller]
fn assert_text(t: &IpynbTab, index: u32, expected: &str) {
    assert_eq!(buffer_text(&buffer_of(t, index), true), expected);
}

fn set_text(t: &IpynbTab, index: u32, text: &str) {
    buffer_of(t, index).set_text(text);
}

fn insert(t: &IpynbTab, index: u32, text: &str) {
    buffer_of(t, index).insert_at_cursor(text);
}

/// The list's popover on the tab's root, or None
fn list_popover(t: &IpynbTab) -> Option<Popover> {
    let mut popovers = children(root(t)).into_iter().filter_map(|c| c.downcast::<Popover>().ok());
    popovers.find(|p| has_class(p, "ipynb-complete"))
}

fn list_shown(t: &IpynbTab) -> bool {
    list_popover(t).is_some_and(visible)
}

/// The labels of the list's rows with class, joined by spaces
#[track_caller]
fn assert_rows(t: &IpynbTab, class: &str, expected: &str) {
    spin(60);
    let labels = all_of::<Label>(list_popover(t).expect("the list")).into_iter();
    let shown: Vec<String> = labels.filter(|l| has_class(l, class) && visible(l)).map(label_text).collect();
    assert_eq!(shown.join(" "), expected);
}

/// Strings as the kernel gives them
fn strv(a: &[&str]) -> Vec<Vec<u8>> {
    a.iter().map(|s| s.as_bytes().to_vec()).collect()
}

fn matches() -> Vec<Vec<u8>> {
    strv(&["print", "property", "Pr_x"])
}

fn kinds() -> Vec<Vec<u8>> {
    strv(&["function", "property", ""])
}

fn reply(t: &IpynbTab, request: u32, m: &[Vec<u8>], k: &[Vec<u8>], start: c_int, end: c_int) {
    ipynb_complete_reply(t, request, m, k, start, end);
}

fn key(t: &IpynbTab, key: Key, mods: ModifierType) -> bool {
    ipynb_complete_key(t, key, mods)
}

fn status(t: &IpynbTab) -> String {
    label_text(t.status.w())
}

fn list() {
    if no_display() {
        return;
    }
    let (m, k) = (matches(), kinds());
    let (t, win) = setup(true);
    focus_at(&t, 0, -1);
    assert!(key(&t, Key::Tab, NONE));
    // Nothing typed since: every match, under the word
    reply(&t, 1, &m, &k, 6, 8);
    assert!(list_shown(&t));
    assert_rows(&t, "ipynb-complete-name", "print property Pr_x");
    assert_rows(&t, "ipynb-complete-kind", "fn prop");
    // Down, then Enter puts the match in place of the word
    assert!(key(&t, Key::Down, NONE));
    assert!(key(&t, Key::Return, NONE));
    assert!(!list_shown(&t));
    assert_text(&t, 0, "x = 1\nproperty");

    // Typing filters the list (case folded); Page Down stops at the last
    set_text(&t, 0, "x = 1\npr");
    focus_at(&t, 0, -1);
    assert!(key(&t, Key::space, CTRL));
    reply(&t, 2, &m, &k, 6, 8);
    assert!(list_shown(&t));
    insert(&t, 0, "_");
    spin(20);
    assert_rows(&t, "ipynb-complete-name", "Pr_x");
    assert!(key(&t, Key::Page_Down, NONE));
    assert!(key(&t, Key::Tab, NONE));
    assert_text(&t, 0, "x = 1\nPr_x");

    // A space typed, Escape, Left: the list goes
    set_text(&t, 0, "pr");
    focus_at(&t, 0, -1);
    assert!(key(&t, Key::Tab, NONE));
    reply(&t, 3, &m, &k, 0, 2);
    assert!(list_shown(&t));
    insert(&t, 0, " ");
    spin(20);
    assert!(!list_shown(&t));
    assert!(key(&t, Key::space, CTRL));
    reply(&t, 4, &m, &k, 3, 3);
    assert!(list_shown(&t));
    assert!(key(&t, Key::Escape, NONE));
    assert!(!list_shown(&t));
    assert!(key(&t, Key::space, CTRL));
    reply(&t, 5, &m, &k, 3, 3);
    // A capital typed keeps it, Left and Shift+Enter hide it, not taken
    assert!(!key(&t, Key::P, SHIFT));
    assert!(list_shown(&t));
    assert!(!key(&t, Key::Left, NONE));
    assert!(!list_shown(&t));
    assert!(key(&t, Key::space, CTRL));
    reply(&t, 6, &m, &k, 3, 3);
    assert!(list_shown(&t));
    assert!(!key(&t, Key::Return, SHIFT));
    assert!(!list_shown(&t));
    assert_text(&t, 0, "pr ");

    // Capitals typed filter case folded too; a space ends the word even
    // when a match goes on with one
    let spaced = strv(&["PRint", "pr all", "pr any"]);
    let no_kinds = strv(&["", "", ""]);
    set_text(&t, 0, "PR");
    focus_at(&t, 0, -1);
    assert!(key(&t, Key::space, CTRL));
    reply(&t, 7, &spaced, &no_kinds, 0, 2);
    assert_rows(&t, "ipynb-complete-name", "PRint pr all pr any");
    insert(&t, 0, "I");
    spin(20);
    assert!(list_shown(&t));
    assert_rows(&t, "ipynb-complete-name", "PRint");
    set_text(&t, 0, "pr");
    focus_at(&t, 0, -1);
    assert!(key(&t, Key::space, CTRL));
    reply(&t, 8, &spaced, &no_kinds, 0, 2);
    assert!(list_shown(&t));
    insert(&t, 0, " ");
    spin(20);
    assert!(!list_shown(&t));
    teardown(&t, &win);
}

fn one_match() {
    if no_display() {
        return;
    }
    let (t, win) = setup(true);
    focus_at(&t, 0, -1);
    let one = strv(&["print"]);
    let one_kind = strv(&["function"]);
    assert!(key(&t, Key::Tab, NONE));
    reply(&t, 1, &one, &one_kind, 6, 8);
    assert!(!list_shown(&t));
    assert_text(&t, 0, "x = 1\nprint");
    // Typed since the request: shown in the list, not put in
    set_text(&t, 0, "x = 1\npr");
    focus_at(&t, 0, -1);
    assert!(key(&t, Key::Tab, NONE));
    insert(&t, 0, "i");
    reply(&t, 2, &one, &one_kind, 6, 8);
    assert!(list_shown(&t));
    assert_text(&t, 0, "x = 1\npri");
    // Enter: the word and what was typed since replaced
    assert!(key(&t, Key::KP_Enter, NONE));
    assert_text(&t, 0, "x = 1\nprint");
    teardown(&t, &win);
}

fn where_it_asks() {
    if no_display() {
        return;
    }
    let (t, win) = setup(false);
    // No kernel: Tab indents, Ctrl+Space says why
    focus_at(&t, 0, -1);
    assert!(!key(&t, Key::Tab, NONE));
    assert!(key(&t, Key::space, CTRL));
    assert_eq!(status(&t), "Completion asks the kernel: run a cell to start it");
    // A kernel starting: not yet
    t.kernel.replace(kernel_new(false));
    t.status.w().set_text("");
    assert!(key(&t, Key::space, CTRL));
    assert_eq!(status(&t), "Completion asks the kernel: run a cell to start it");
    t.kernel.take();
    t.kernel.replace(kernel_new(true));
    // Tab at the start of a line, after a space, with a selection: indents
    focus_at(&t, 0, 0);
    assert!(!key(&t, Key::Tab, NONE));
    focus_at(&t, 0, 2);
    assert!(!key(&t, Key::Tab, NONE));
    let b = buffer_of(&t, 0);
    b.select_range(&b.iter_at_offset(7), &b.iter_at_offset(8));
    assert!(!key(&t, Key::Tab, NONE));
    // Not in a Markdown cell, nor with another modifier
    focus_at(&t, 1, -1);
    assert!(!key(&t, Key::Tab, NONE));
    assert!(!key(&t, Key::space, CTRL));
    focus_at(&t, 0, -1);
    assert!(!key(&t, Key::Tab, CTRL));
    assert!(!key(&t, Key::space, NONE));
    assert!(key(&t, Key::Tab, NONE));
    teardown(&t, &win);
}

fn answers_dropped() {
    if no_display() {
        return;
    }
    let (m, k) = (matches(), kinds());
    let (t, win) = setup(true);
    focus_at(&t, 0, -1);
    assert!(key(&t, Key::Tab, NONE));
    assert!(key(&t, Key::Tab, NONE));
    // The first request: replaced by the second
    reply(&t, 1, &m, &k, 6, 8);
    assert!(!list_shown(&t));
    reply(&t, 0, &m, &k, 6, 8);
    assert!(!list_shown(&t));
    // No match: said so
    let none = strv(&[]);
    reply(&t, 2, &none, &none, 6, 8);
    assert_eq!(status(&t), "No completions");
    // Answered once only
    reply(&t, 2, &m, &k, 6, 8);
    assert!(!list_shown(&t));
    // Code erased while waiting: the answer is for other code
    assert!(key(&t, Key::Tab, NONE));
    let b = buffer_of(&t, 0);
    b.backspace(&mut b.end_iter(), true, true);
    reply(&t, 3, &m, &k, 6, 7);
    assert!(!list_shown(&t));
    assert_text(&t, 0, "x = 1\np");
    // The view lost the focus: dropped too
    assert!(key(&t, Key::Tab, NONE));
    focus_at(&t, 1, -1);
    reply(&t, 4, &m, &k, 6, 7);
    assert!(!list_shown(&t));
    // Hidden while waiting: dropped
    focus_at(&t, 0, -1);
    assert!(key(&t, Key::Tab, NONE));
    ipynb_complete_hide(&t);
    reply(&t, 5, &m, &k, 6, 7);
    assert!(!list_shown(&t));
    // The list goes when the view loses the focus
    assert!(key(&t, Key::Tab, NONE));
    reply(&t, 6, &m, &k, 6, 7);
    assert!(list_shown(&t));
    focus_at(&t, 1, -1);
    assert!(!list_shown(&t));
    teardown(&t, &win);
}
