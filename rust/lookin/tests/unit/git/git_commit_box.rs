//! git_commit_box: the button's label and sensitivity (staged count, empty
//! message, no root, Amend), the placeholder, a commit made with Ctrl+Enter
//! (the callback with the short hash, the message emptied, HEAD's subject),
//! nothing staged said, Amend offering HEAD's message, Esc leaving, an error
//! shown. Needs a display and git.

use crate::support::display::no_display;
use crate::support::git_view as gv;
use crate::support::gui::{buffer_text, controllers, key_to, nth, sensitive, window};
use crate::support::{wait_for, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use lookin::git::git_commit_box::*;
use std::cell::{Cell, RefCell};
use std::time::Duration;

pub const SUITE: Suite = Suite { name: "git_commit_box", display: true, cases: &[("box", box_case)], ..Suite::BASE };

thread_local! {
    static COMMITTED_ID: RefCell<Option<String>> = const { RefCell::new(None) };
    static LEAVES: Cell<i32> = const { Cell::new(0) };
}

fn on_committed(short_id: &[u8]) {
    let id = std::str::from_utf8(short_id).unwrap().to_string();
    COMMITTED_ID.set(Some(id));
}

fn on_leave() {
    LEAVES.set(LEAVES.get() + 1);
}

fn key(view: &gtk4::TextView, keyval: i32, mods: u32) -> bool {
    let keys = controllers::<gtk4::EventControllerKey>(view);
    let own = keys.iter().find(|k| k.propagation_phase() == gtk4::PropagationPhase::Capture).expect("the keys");
    key_to(own, keyval, mods)
}

fn label(b: &gtk4::Button) -> String {
    b.label().unwrap().into()
}

fn box_case() {
    if no_display() || gv::no_git() {
        return;
    }
    let root = gv::repo("repo");
    gv::commit(&root, "a.txt", "one\n", "First subject\n\nBody");
    let root_b = root.to_str().unwrap().as_bytes();
    let b = git_commit_box_new(on_committed, on_leave);
    let b = &b;
    let w = &git_commit_box_widget(b);
    assert_eq!(w.widget_name(), "git-commit-box");
    let win = window(w);
    let view = &nth::<gtk4::TextView>(w, 0);
    let buf = view.buffer();
    let button = &nth::<gtk4::Button>(w, 0);
    let amend = &nth::<gtk4::CheckButton>(w, 0);
    let placeholder = &nth::<gtk4::Label>(w, 0);
    assert_eq!(placeholder.text(), "Message (Ctrl+Enter to commit)");
    // No root: all insensitive
    assert!(!sensitive(w));
    assert!(!sensitive(button));
    assert_eq!(label(button), "_Commit");
    assert!(placeholder.get_visible());
    git_commit_box_set_root(b, Some(root_b));
    assert!(sensitive(w));
    assert!(!sensitive(button)); // nothing staged, no message
    git_commit_box_set_staged(b, 1);
    assert_eq!(label(button), "_Commit 1 File");
    git_commit_box_set_staged(b, 3);
    assert_eq!(label(button), "_Commit 3 Files");
    assert!(!sensitive(button)); // no message
    buf.set_text("  \n");
    assert!(!sensitive(button)); // blank
    assert!(!placeholder.get_visible());
    buf.set_text("Second");
    assert!(sensitive(button));
    // Nothing staged: Ctrl+Enter says so
    git_commit_box_set_staged(b, 0);
    assert!(!sensitive(button));
    assert!(key(view, gdk::GDK_KEY_Return, gdk::GDK_CONTROL_MASK));
    assert!(gv::has_label(w, "Nothing is staged to commit: stage files with s"));
    let status = &nth::<gtk4::Label>(w, 1);
    assert!(status.has_css_class("git-commit-error"));
    // A commit
    gv::write(&root, "b.txt", "two\n");
    gv::git(&root, &["add", "b.txt"]);
    git_commit_box_set_staged(b, 1);
    assert!(!key(view, gdk::GDK_KEY_a, 0));
    assert!(!key(view, gdk::GDK_KEY_Return, 0));
    assert!(key(view, gdk::GDK_KEY_KP_Enter, gdk::GDK_CONTROL_MASK));
    assert!(gv::wait_label(w, "Committed "));
    let id = COMMITTED_ID.with_borrow(Clone::clone);
    assert!(id.is_some());
    assert!(id.unwrap().len() >= 7);
    assert_eq!(gv::git_out(&root, &["log", "-1", "--format=%s"]).as_deref(), Some("Second\n"));
    assert!(status.has_css_class("git-commit-done"));
    assert!(!status.has_css_class("git-commit-error"));
    assert_eq!(buf.char_count(), 0);
    // Amend on an empty message: HEAD's message offered
    git_commit_box_set_staged(b, 0);
    amend.set_active(true);
    assert_eq!(label(button), "_Amend Last Commit");
    wait_for(Duration::from_secs(5), || buf.char_count() > 0);
    let text = buffer_text(&buf, false);
    assert!(text.starts_with("Second"));
    assert!(sensitive(button)); // amending needs nothing staged
    amend.set_active(false);
    assert!(!sensitive(button));
    // Esc leaves; other modifiers do not
    assert!(key(view, gdk::GDK_KEY_Escape, 0));
    assert_eq!(LEAVES.get(), 1);
    assert!(!key(view, gdk::GDK_KEY_Escape, gdk::GDK_SHIFT_MASK));
    assert_eq!(LEAVES.get(), 1);
    // Errors
    git_commit_box_show_error(b, Some("it failed"));
    assert!(status.get_visible());
    assert_eq!(status.text(), "it failed");
    git_commit_box_show_error(b, None);
    assert!(!status.get_visible());
    git_commit_box_show_error(b, Some(""));
    assert!(!status.get_visible());
    // Another root empties the message and unchecks Amend
    buf.set_text("draft");
    amend.set_active(true);
    git_commit_box_set_root(b, None);
    assert_eq!(buf.char_count(), 0);
    assert!(!amend.is_active());
    assert!(!sensitive(w));
    git_commit_box_focus(b);
    win.destroy();
    gv::spin(50);
    COMMITTED_ID.set(None);
    gv::done();
}
