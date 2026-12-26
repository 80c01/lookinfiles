//! git_stash_view: the stashes and tags read on a worker thread when the view
//! is on screen (two groups, their counts, annotated and lightweight tags),
//! the content of the entry selected, folding (Enter, Left, Right; a read
//! folds the groups again, as the C does), Ctrl+C copying the name with a
//! notice, no stash and no tag, a folder that is no repository.
//! Needs a display and git.

use crate::support::gui::{buffer_text, controllers, key_to, nth, to, window};
use gtk4::prelude::*;
use crate::support::app::notice;
use crate::support::display::no_display;
use crate::support::git_view as gv;
use crate::support::{wait_for, Suite};
use gtk4::gdk::ffi as gdk;
use lookin::core::app_events::app_events_free;
use lookin::git::git_stash_view::*;
use std::time::Duration;

pub const SUITE: Suite = Suite { name: "git_stash_view", display: true, cases: &[("view", view)], ..Suite::BASE };

/// A key sent to the list's own controller, after focus_route's
fn key(list: &gtk4::ListView, keyval: i32, mods: u32) -> bool {
    key_to(&controllers::<gtk4::EventControllerKey>(list)[1], keyval, mods)
}

fn set_root(v: &GitStashView, root: &std::path::Path) {
    git_stash_view_set_root(v, Some(root.to_str().unwrap().as_bytes()));
}

fn n_items(sel: &gtk4::SingleSelection) -> u32 {
    sel.n_items()
}

fn selected(sel: &gtk4::SingleSelection) -> u32 {
    sel.selected()
}

fn view() {
    if no_display() || gv::no_git() {
        return;
    }
    let root = gv::repo("repo");
    gv::commit(&root, "a.txt", "one\n", "First");
    gv::git(&root, &["tag", "v1"]);
    gv::git(&root, &["tag", "-a", "v2", "-m", "Release two"]);
    gv::write(&root, "a.txt", "two\n");
    gv::git(&root, &["stash", "push", "-q", "-m", "Work kept"]);
    let bare = gv::repo("bare");
    gv::commit(&bare, "b.txt", "b\n", "Only");
    let none = gv::tmp().join("none");
    std::fs::create_dir_all(&none).unwrap();
    let app = crate::support::app::app_new();
    let v = git_stash_view_new(app);
    let w = &git_stash_view_widget(&v);
    w.set_size_request(700, 600);
    let win = window(w);
    app.window.set(Some(win.upcast_ref()));
    let list = &nth::<gtk4::ListView>(w, 0);
    let sel: &gtk4::SingleSelection = &to::<gtk4::ListView>(&list).model().and_downcast().unwrap();
    set_root(&v, &root);
    assert!(gv::wait_label(w, "|Stashes (1)|"));
    assert!(gv::has_label(w, "|Tags (2)|"));
    assert!(gv::has_label(w, "|stash@{0}|On main: Work kept|"));
    assert_eq!(n_items(sel), 5);
    // The first entry selected, its content shown
    assert_eq!(selected(sel), 1);
    assert!(gv::wait_label(w, "stash@{0}  •  On main: Work kept  ("));
    let buf = nth::<gtk4::TextView>(w, 0).buffer();
    wait_for(Duration::from_secs(5), || buf.char_count() > 0);
    assert!(buf.char_count() > 0);
    // Ctrl+C copies the name
    assert!(key(list, gdk::GDK_KEY_c, gdk::GDK_CONTROL_MASK));
    assert_eq!(notice(app).as_deref(), Some("Copied “stash@{0}”"));
    assert!(!key(list, gdk::GDK_KEY_x, 0));
    // Left on an entry: its group; Left again folds it, Right unfolds
    assert!(key(list, gdk::GDK_KEY_Left, 0));
    assert_eq!(selected(sel), 0);
    assert_eq!(buffer_text(&buf, false), "Enter or a click folds or unfolds the group.");
    assert!(key(list, gdk::GDK_KEY_Left, 0));
    assert_eq!(n_items(sel), 4);
    assert!(key(list, gdk::GDK_KEY_Right, 0));
    assert_eq!(n_items(sel), 5);
    list.emit_by_name::<()>("activate", &[&0u32]); // Enter folds
    assert_eq!(n_items(sel), 4);
    // Read again: the groups' rows replaced, whose removal GTK notifies
    // as folding: the unfolded Tags group comes back folded (as in the C)
    sel.set_selected(3);
    set_root(&v, &root);
    gv::spin(300);
    assert_eq!(n_items(sel), 2);
    assert_eq!(selected(sel), 0);
    set_root(&v, &bare);
    assert!(gv::wait_label(w, "No stash and no tag in this repository"));
    set_root(&v, &none);
    assert!(gv::wait_label(w, "The stashes and tags of this repository cannot be read."));
    git_stash_view_cancel(&v);
    win.destroy();
    gv::spin(50);
    app_events_free(app);
    gv::done();
}
