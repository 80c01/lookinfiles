//! git_history: the commits read on a worker thread when the view is on
//! screen (the count, the newest selected with its header and diff), the
//! next page read at the end of the list, the filter, a path filter with
//! its chip, All Branches (the a key), Ctrl+C copying the hash, an empty
//! repository, a folder that is no repository. Needs a display and git.

use crate::support::gui::{click, emit, key, nth, to, window};
use gtk4::prelude::*;
use gtk4::Widget;
use crate::support::app::notice;
use crate::support::display::no_display;
use crate::support::git_view as gv;
use crate::support::Suite;
use gtk4::gdk::ffi as gdk;
use lookin::core::app_events::app_events_free;
use lookin::git::git_history::*;

pub const SUITE: Suite = Suite { name: "git_history", display: true, cases: &[("view", view)], ..Suite::BASE };

fn filter(w: &Widget, text: &str) {
    let entry = nth::<gtk4::SearchEntry>(w, 0);
    entry.set_text(text);
    emit(&entry, "search-changed");
}

fn set_root(h: &GitHistory, root: Option<&std::path::Path>, reload: bool) {
    git_history_set_root(&h, root.map(|r| r.to_str().unwrap().as_bytes()), reload);
}

fn set_path(h: &GitHistory, path: &str) {
    git_history_set_path(&h, Some(path.as_bytes()));
}

fn view() {
    if no_display() || gv::no_git() {
        return;
    }
    let root = gv::repo("repo");
    gv::commit(&root, "a.txt", "one\n", "Add a");
    gv::commit(&root, "b.txt", "two\n", "Add b");
    gv::git(&root, &["tag", "v1"]);
    gv::git(&root, &["checkout", "-q", "-b", "side"]);
    gv::commit(&root, "c.txt", "three\n", "On the side");
    gv::git(&root, &["checkout", "-q", "main"]);
    for _ in 0..120 {
        gv::git(&root, &["commit", "-q", "--allow-empty", "-m", "Filler"]);
    }
    let empty = gv::repo("empty");
    let none = gv::tmp().join("none");
    std::fs::create_dir_all(&none).unwrap();
    let app = crate::support::app::app_new();
    let h = git_history_new(app);
    let w = &git_history_widget(&h);
    w.set_size_request(900, 600);
    let win = window(w);
    app.window.set(Some(win.upcast_ref()));
    let cv = &nth::<gtk4::ColumnView>(w, 0);
    let sel: &gtk4::SingleSelection = &to::<gtk4::ColumnView>(&cv).model().and_downcast().unwrap();
    assert!(gv::has_label(w, "Select a commit to view diff"));
    set_root(&h, Some(&root), false);
    assert!(gv::wait_label(w, "|The last 100 commits|"));
    assert_eq!(sel.selected(), 0);
    assert!(gv::wait_label(w, "] Filler  •  Ann Lee  ("));
    // The last commit listed selected: the next page
    sel.set_selected(99);
    assert!(gv::wait_label(w, "|122 commits|"));
    assert_eq!(sel.n_items(), 122);
    // Ctrl+C copies the hash of the commit selected
    sel.set_selected(121);
    assert!(key(cv, gdk::GDK_KEY_c, gdk::GDK_CONTROL_MASK));
    assert!(notice(app).as_deref().unwrap().starts_with("Copied “"));
    assert!(gv::wait_label(w, "] Add a  •  Ann Lee"));
    // All Branches with a (not in the filter)
    cv.grab_focus();
    assert!(key(w, gdk::GDK_KEY_a, 0));
    let all = &nth::<gtk4::ToggleButton>(w, 0);
    assert!(to::<gtk4::ToggleButton>(&all).is_active());
    assert!(gv::wait_label(w, "|The last 100 commits|"));
    sel.set_selected(99); // read again: the next page, with the side branch
    assert!(gv::wait_label(w, "|123 commits|"));
    assert!(!key(w, gdk::GDK_KEY_a, gdk::GDK_SHIFT_MASK));
    filter(w, "add");
    assert!(gv::wait_label(w, "|2 matching commits|"));
    filter(w, "nothing-matches-this");
    assert!(gv::wait_label(w, "|No commit matches|"));
    assert!(gv::has_label(w, "No commit matches the filter."));
    filter(w, "");
    assert!(gv::wait_label(w, "|The last 100 commits|"));
    set_path(&h, "b.txt");
    assert!(gv::wait_label(w, "|1 matching commit|"));
    assert!(gv::has_label(w, "|History of|b.txt|"));
    click(nth::<gtk4::Button>(w, 0)); // the chip's cross
    assert!(gv::wait_label(w, "|The last 100 commits|"));
    assert!(!gv::has_label(w, "|History of|"));
    set_path(&h, "missing.txt");
    assert!(gv::wait_label(w, "No commit changed this file."));
    set_path(&h, "");
    assert!(gv::wait_label(w, "|The last 100 commits|"));
    set_root(&h, Some(&empty), false);
    assert!(gv::wait_label(w, "No commits in this repository."));
    set_root(&h, Some(&none), false);
    assert!(gv::wait_label(w, "The history of this repository cannot be read."));
    // Hidden: read when shown
    w.set_visible(false);
    set_root(&h, Some(&root), false);
    w.set_visible(true);
    assert!(gv::wait_label(w, "|The last 100 commits|"));
    set_root(&h, None, false);
    git_history_cancel(&h);
    win.destroy();
    gv::spin(50);
    app_events_free(app);
    gv::done();
}
