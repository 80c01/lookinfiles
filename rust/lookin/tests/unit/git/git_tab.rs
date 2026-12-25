//! git_tab: the tab added to the notebook, shown in a repository and hidden
//! outside one and in the Bookmarks view, the History in front first, the
//! view buttons and the v key, the Changes count on its button,
//! git_tab_show_history() (a file: the History filtered; outside: a notice),
//! the cleanup. Needs a display and git.

use crate::support::app::{new_notebook, notice};
use crate::support::display::no_display;
use crate::support::git_view as gv;
use crate::support::gui::{key, nth, window};
use crate::support::{wait_for, Suite};
use gtk4::prelude::*;
use lookin::core::app_events::app_events_free;
use lookin::git::git_tab::*;
use std::time::Duration;

pub const SUITE: Suite = Suite { name: "git_tab", display: true, cases: &[("tab", tab)], ..Suite::BASE };

// core/app_types.rs
use lookin::core::app_types::{SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_FILES};

fn visible_child(stack: &gtk4::Stack) -> String {
    stack.visible_child_name().unwrap().into()
}

fn label(b: &gtk4::ToggleButton) -> String {
    b.label().unwrap().into()
}

fn tab() {
    if no_display() || gv::no_git() {
        return;
    }
    let root = gv::repo("repo");
    gv::commit(&root, "src/a.c", "one\n", "First");
    gv::write(&root, "src/a.c", "two\n");
    let none = gv::tmp().join("none");
    std::fs::create_dir_all(&none).unwrap();
    let bytes = |p: &std::path::Path| p.to_str().unwrap().as_bytes().to_vec();
    let (root_b, none_b) = (&bytes(&root)[..], &bytes(&none)[..]);
    let app = crate::support::app::app_new();
    assert!(git_tab_page(app).is_none());
    git_tab_init(app); // no notebook: nothing
    assert!(git_tab_page(app).is_none());
    let notebook = &new_notebook(app);
    app.base_dir.set(Some(root_b));
    let win = window(notebook);
    app.window.set(Some(win.upcast_ref()));
    git_tab_init(app);
    let page = &git_tab_page(app).unwrap();
    assert_eq!(notebook.n_pages(), 1);
    assert!(page.get_visible());
    let stack = &nth::<gtk4::Stack>(page, 0);
    assert_eq!(visible_child(stack), "history");
    assert!(gv::has_label(notebook.tab_label(page).unwrap(), "Git"));

    // The Changes count, once the view read them
    let changes = &nth::<gtk4::ToggleButton>(page, 0);
    changes.set_active(true);
    assert_eq!(visible_child(stack), "changes");
    wait_for(Duration::from_secs(5), || label(changes) == "Changes (1)");
    assert_eq!(label(changes), "Changes (1)");

    // v: the next view, round the end
    changes.grab_focus();
    assert!(key(page, gtk4::gdk::ffi::GDK_KEY_v, 0));
    assert_eq!(visible_child(stack), "history");
    assert!(!key(page, gtk4::gdk::ffi::GDK_KEY_v, gtk4::gdk::ffi::GDK_CONTROL_MASK));
    nth::<gtk4::ToggleButton>(page, 4).set_active(true);
    changes.grab_focus();
    assert!(key(page, gtk4::gdk::ffi::GDK_KEY_v, 0));
    assert_eq!(visible_child(stack), "changes");

    // The History of a file
    let file = bytes(&root.join("src/a.c"));
    git_tab_show_history(app, &file);
    assert_eq!(visible_child(stack), "history");
    assert!(gv::has_label(page, "|History of|src/a.c|"));
    git_tab_show_history(app, none_b);
    assert_eq!(notice(app).as_deref(), Some("Not in the repository of the current folder"));

    // Outside a repository, in the Bookmarks view: hidden
    git_tab_update(app, Some(none_b));
    assert!(!page.get_visible());
    git_tab_update(app, Some(root_b));
    assert!(page.get_visible());
    app.sidebar_view.set(SIDEBAR_VIEW_BOOKMARKS);
    git_tab_reload(app);
    assert!(!page.get_visible());
    app.sidebar_view.set(SIDEBAR_VIEW_FILES);
    git_tab_reload(app);
    assert!(page.get_visible());
    git_tab_cleanup(app);
    assert!(!git_tab_made(app));
    assert!(git_tab_page(app).is_none());
    git_tab_cleanup(app);
    git_tab_update(app, Some(root_b)); // after the cleanup: nothing
    win.destroy();
    gv::spin(50);
    app_events_free(app);
    app.base_dir.clear();
    gv::done();
}
