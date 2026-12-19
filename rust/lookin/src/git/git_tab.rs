//! The Git tab of the preview panel (git/git_tab.rs): its five views
//! (Changes, History, Statistics, Repository, Stashes & Tags) behind linked
//! toggle buttons (v: the next one), on the repository of the current
//! folder; hidden outside a repository and in the Bookmarks, Notes and
//! Remote views. A remote machine's repository is shown from a copy of its
//! .git (git_mirror), synced on a worker thread; its Changes run git there.
//!
//! Written with gtk4-rs; its state is reached through app->git (step 6).

use crate::core::app_events::app_notice;
use crate::core::app_types::AppData;
use crate::core::app_types::{SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_NOTES, SIDEBAR_VIEW_REMOTE};
use crate::core::vfs::vfs_is_remote;
use crate::gettext::tr;
use crate::git::git_changes::{git_changes_cancel, git_changes_new, git_changes_set_root, git_changes_set_written,
                              git_changes_widget, GitChanges};
use crate::git::git_history::{git_history_cancel, git_history_new, git_history_set_path, git_history_set_root,
                              git_history_widget, GitHistory};
use crate::git::git_mirror::{git_mirror_root, git_mirror_sync};
use crate::git::git_remote::git_remote_top;
use crate::git::git_repo_view::{git_repo_view_cancel, git_repo_view_new, git_repo_view_set_root,
                                git_repo_view_widget, GitRepoView};
use crate::git::git_stash_view::{git_stash_view_cancel, git_stash_view_new, git_stash_view_set_root,
                                 git_stash_view_widget, GitStashView};
use crate::git::git_stats_view::{git_stats_view_cancel, git_stats_view_new, git_stats_view_set_root,
                                 git_stats_view_widget, GitStatsView};
use crate::git::git_utils::{find_git_root, git_relative_path};
use crate::glib::{printf, Arg};
use crate::theme::icons::icon_label;
use crate::theme::theme::theme_add_css_str;
use crate::widgets::focus_route::focus_route_focus_page;
use gtk4::glib::translate::from_glib_borrow;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use std::cell::RefCell;
use std::ffi::c_char;
use std::ptr::null_mut;

/// The views of the Git tab, in the order of their buttons
const GIT_VIEW_CHANGES: usize = 0;
const GIT_VIEW_HISTORY: usize = 1;
const GIT_VIEW_COUNT: usize = 5;

const VIEW_NAMES: [&str; GIT_VIEW_COUNT] = ["changes", "history", "statistics", "repository", "stashes-tags"];

/// What changes while the tab lives
#[derive(Default)]
struct State {
    /// repository shown
    current_root: Option<Vec<u8>>,
    /// a remote machine's folder shown (its .git copied)
    remote_dir: Option<Vec<u8>>,
    /// the top of its work tree (as seen here)
    remote_top: Option<Vec<u8>>,
    /// the last sync asked: older ones are dropped
    remote_serial: u32,
}

/// Git tab state (app->git), created by git_tab_init(): the notebook page
/// and its views
struct GitTab {
    app: *mut AppData,
    /// notebook page of the tab
    page: gtk4::Box,
    /// the views
    stack: gtk4::Stack,
    /// linked toggle buttons choosing them
    buttons: Vec<gtk4::ToggleButton>,
    changes: GitChanges,
    history: GitHistory,
    stats: GitStatsView,
    repo: GitRepoView,
    stash_tags: GitStashView,
    state: RefCell<State>,
}

fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

fn tab_of<'a>(app: *mut AppData) -> Option<&'a GitTab> {
    // SAFETY: the application's data (step 6): app->git is NULL or the
    // GitTab of git_tab_init(), alive until git_tab_cleanup()
    unsafe {
        if app.is_null() || (*app).git.is_null() {
            None
        } else {
            Some(&*((*app).git as *const GitTab))
        }
    }
}

fn notice(app: *mut AppData, text: &[u8]) {
    let msg = crate::glib::cstring(text);
    // SAFETY: the application (step 6), a C string
    unsafe { app_notice(app, msg.as_ptr(), 0) };
}

fn focus_page(app: *mut AppData, page: &gtk4::Box) {
    // SAFETY: the application (step 6), a live widget
    unsafe { focus_route_focus_page(app, page.upcast_ref::<gtk4::Widget>().as_ptr()) };
}

/// What the sync of a remote machine's repository found off the interface
/// thread: its top, and the copy of its .git (git_mirror) or the error
#[derive(Default)]
struct RemoteSync {
    top: Option<Vec<u8>>,
    mirror: Option<Vec<u8>>,
    error: Option<String>,
}

fn remote_sync(dir: &[u8]) -> RemoteSync {
    let mut r = RemoteSync { top: git_remote_top(dir, None), ..RemoteSync::default() };
    let Some(top) = r.top.as_deref() else { return r }; // in no repository
    let mut copied = 0;
    match git_mirror_sync(top, None, &mut copied) {
        Ok(()) => r.mirror = Some(git_mirror_root(top)),
        Err(e) => r.error = Some(e.message().to_owned()),
    }
    r
}

/// The sync of the serial-th folder asked is done
fn on_remote_synced(app: *mut AppData, serial: u32, r: RemoteSync) {
    let Some(g) = tab_of(app) else { return };
    if serial != g.state.borrow().remote_serial {
        return; // another folder since
    }
    if let Some(error) = &r.error {
        let format = tr("The Git history of the machine could not be read: %s");
        notice(app, &printf(&format, &[Arg::S(error.as_bytes())]));
    }
    g.state.borrow_mut().remote_top = if r.mirror.is_none() { None } else { r.top };
    g.page.set_visible(r.mirror.is_some());
    set_views(g, r.mirror.as_deref(), true);
}

/// Show the repository of dir, a remote machine's folder: its .git copied
/// first (only what changed after the first time)
fn update_remote(g: &GitTab, dir: &[u8], reload: bool) {
    let same = g.state.borrow().remote_dir.as_deref() == Some(dir);
    if !reload && same {
        // the same: the history read again on reload only
        let top = g.state.borrow().remote_top.clone();
        if top.is_some() {
            git_changes_set_root(&g.changes, top.as_deref()); // the changes, each time
        }
        return;
    }
    let serial = {
        let mut st = g.state.borrow_mut();
        st.remote_dir = Some(dir.to_vec());
        st.remote_serial = st.remote_serial.wrapping_add(1);
        st.remote_serial
    };
    let app = g.app;
    let dir = dir.to_vec();
    let job = gio::spawn_blocking(move || remote_sync(&dir));
    glib::MainContext::default().spawn_local(async move {
        if let Ok(r) = job.await {
            on_remote_synced(app, serial, r);
        }
    });
}

/// The views on the repository at root (None: none); for a remote machine,
/// root is the copy of its .git (git_mirror)
fn set_views(g: &GitTab, root: Option<&[u8]>, reload: bool) {
    // Files may have changed with each update: the Changes view reads again
    // (on a remote machine, the work tree there: git run on it)
    let changes_root = {
        let mut st = g.state.borrow_mut();
        st.current_root = root.map(<[u8]>::to_vec);
        if st.remote_dir.is_none() {
            root.map(<[u8]>::to_vec)
        } else if root.is_none() {
            None
        } else {
            st.remote_top.clone()
        }
    };
    git_changes_set_root(&g.changes, changes_root.as_deref());
    git_history_set_root(&g.history, root, reload);
    git_stats_view_set_root(&g.stats, root, reload);
    git_repo_view_set_root(&g.repo, root, reload);
    git_stash_view_set_root(&g.stash_tags, root);
}

/// Show the repository holding dir; reload: read it again even when the
/// repository is the same
fn update_root(app: *mut AppData, dir: Option<&[u8]>, reload: bool) {
    let Some(g) = tab_of(app) else { return };

    // No Git tab in the Bookmarks, Notes or Remote view
    // SAFETY: the application's data (step 6)
    let view = unsafe { (*app).sidebar_view };
    if view == SIDEBAR_VIEW_BOOKMARKS || view == SIDEBAR_VIEW_NOTES || view == SIDEBAR_VIEW_REMOTE {
        g.page.set_visible(false);
        return;
    }

    if let Some(dir) = dir.filter(|d| vfs_is_remote(d)) {
        update_remote(g, dir, reload);
        return;
    }
    {
        let mut st = g.state.borrow_mut();
        st.remote_dir = None;
        st.remote_top = None;
        st.remote_serial = st.remote_serial.wrapping_add(1); // a remote sync running is for another folder
    }
    let root = find_git_root(dir.unwrap_or_default());
    g.page.set_visible(root.is_some());
    set_views(g, root.as_deref(), reload);
}

/// Reload the history of the current repository (after .git changed)
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn git_tab_reload(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let dir = crate::glib::cstr((*app).base_dir).map(<[u8]>::to_vec);
    update_root(app, dir.as_deref(), true);
}

/// Show the Git tab for dir's repository; reloads the history only when the
/// repository changes
///
/// # Safety
/// `app` is NULL or the application's data; `dir` NULL or a C string.
pub unsafe extern "C" fn git_tab_update(app: *mut AppData, dir: *const c_char) {
    update_root(app, crate::glib::cstr(dir), false);
}

/// v in the tab (not in a text field): the next view, with the focus in it
fn on_page_key(app: *mut AppData, page: &gtk4::Widget, keyval: gdk::Key, state: gdk::ModifierType)
               -> glib::Propagation {
    use gdk::ModifierType as M;
    if state.intersects(M::CONTROL_MASK | M::ALT_MASK | M::SHIFT_MASK) || keyval != gdk::Key::v {
        return glib::Propagation::Proceed;
    }
    let focus = page.root().and_then(|r| r.focus());
    if focus.is_some_and(|f| f.is::<gtk4::Editable>() || f.is::<gtk4::TextView>()) {
        return glib::Propagation::Proceed;
    }
    let Some(g) = tab_of(app) else { return glib::Propagation::Proceed };
    let shown = g.stack.visible_child_name();
    let mut next = 0;
    for (i, name) in VIEW_NAMES.iter().enumerate() {
        if shown.as_deref() == Some(*name) {
            next = (i + 1) % GIT_VIEW_COUNT;
        }
    }
    g.buttons[next].set_active(true);
    focus_page(app, &g.page);
    glib::Propagation::Stop
}

/// Initialize the Git tab in the preview panel notebook
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn git_tab_init(app: *mut AppData) {
    if app.is_null() || (*app).notebook.is_null() {
        return;
    }
    let notebook: glib::translate::Borrowed<gtk4::Notebook> = from_glib_borrow((*app).notebook.cast());
    theme_add_css_str(c".git-switcher { margin: 4px 8px 2px 8px; }");

    let switcher = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    switcher.add_css_class("linked");
    switcher.add_css_class("git-switcher");
    switcher.set_halign(gtk4::Align::Start);
    let stack = gtk4::Stack::new();
    stack.set_vexpand(true);
    // TRANSLATORS: the views of the Git tab; v shows the next one
    let buttons = [
        (tr_text("Changes"), tr_text("Uncommitted Changes: Staged, Not Staged, Untracked (v: Next View)")),
        (tr_text("History"), tr_text("The Commits, Newest First (v: Next View)")),
        (tr_text("Statistics"), tr_text("Commits by Day, Hour, Month and Author, Files by Language (v: Next View)")),
        (tr_text("Repository"), tr_text("Identity, Remotes, Branches and Configuration (v: Next View)")),
        (tr_text("Stashes & Tags"), tr_text("The Stashes and the Tags, Newest First (v: Next View)")),
    ];
    let mut toggles: Vec<gtk4::ToggleButton> = Vec::with_capacity(GIT_VIEW_COUNT);
    for (view, (label, tip)) in buttons.iter().enumerate() {
        let b = gtk4::ToggleButton::with_label(label);
        b.set_tooltip_text(Some(tip));
        b.set_focus_on_click(false);
        if view > 0 {
            b.set_group(Some(&toggles[0]));
        }
        b.connect_toggled(glib::clone!(#[weak] stack, move |b| {
            if b.is_active() {
                stack.set_visible_child_name(VIEW_NAMES[view]);
            }
        }));
        switcher.append(&b);
        toggles.push(b);
    }

    // The Changes button says how many files are changed, when known
    let changes_button = toggles[GIT_VIEW_CHANGES].downgrade();
    let changes = git_changes_new(app, move |n| {
        let Some(b) = changes_button.upgrade() else { return };
        let text = if n > 0 && n != u32::MAX {
            String::from_utf8_lossy(&printf(&tr("Changes (%u)"), &[Arg::U(n)])).into_owned()
        } else {
            tr_text("Changes")
        };
        b.set_label(&text);
    });
    // A commit or a write in the Changes view: the history and the other
    // views read again (a remote machine has no watch of its .git)
    // SAFETY: the application's data (step 6), alive as long as the view
    git_changes_set_written(&changes, move || unsafe { git_tab_reload(app) });
    let history = git_history_new(app);
    let stats = git_stats_view_new();
    let repo = git_repo_view_new(app);
    let stash_tags = git_stash_view_new(app);

    let views = [git_changes_widget(&changes), git_history_widget(&history), git_stats_view_widget(&stats),
                 git_repo_view_widget(&repo), git_stash_view_widget(&stash_tags)];
    for (i, w) in views.iter().enumerate() {
        stack.add_named(w, Some(VIEW_NAMES[i]));
    }
    toggles[GIT_VIEW_HISTORY].set_active(true); // the view shown first

    let tab_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    tab_box.set_hexpand(true);
    tab_box.set_vexpand(true);
    // The buttons scroll sideways in a narrow panel instead of widening it
    let switcher_scroll = gtk4::ScrolledWindow::new();
    switcher_scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Never);
    switcher_scroll.set_propagate_natural_width(true);
    switcher_scroll.set_propagate_natural_height(true);
    switcher_scroll.set_child(Some(&switcher));
    tab_box.append(&switcher_scroll);
    tab_box.append(&stack);

    let g = Box::new(GitTab {
        app, page: tab_box.clone(), stack, buttons: toggles, changes, history, stats, repo, stash_tags,
        state: RefCell::new(State::default()),
    });
    (*app).git = Box::into_raw(g).cast();

    let keys = gtk4::EventControllerKey::new();
    keys.connect_key_pressed(move |ctrl, keyval, _, state| match ctrl.widget() {
        Some(page) => on_page_key(app, &page, keyval, state),
        None => glib::Propagation::Proceed,
    });
    tab_box.add_controller(keys);

    let tab_label = icon_label(c"document-open-recent", Some(&tr("Git")));
    notebook.append_page(&tab_box, Some(&tab_label));

    git_tab_update(app, (*app).base_dir);
}

/// The Git tab in front of its notebook, on the History view, with the
/// focus in it
fn show_history_view(g: &GitTab) {
    g.buttons[GIT_VIEW_HISTORY].set_active(true);
    if let Some(nb) = g.page.ancestor(gtk4::Notebook::static_type()).and_downcast::<gtk4::Notebook>() {
        if let Some(num) = nb.page_num(&g.page) {
            nb.set_current_page(Some(num));
        }
    }
    focus_page(g.app, &g.page);
}

/// The History view of the Git tab in front, with only the commits that
/// changed path (a file or a folder of the repository shown)
///
/// # Safety
/// `app` is NULL or the application's data; `path` NULL or a C string.
pub unsafe extern "C" fn git_tab_show_history(app: *mut AppData, path: *const c_char) {
    let Some(g) = tab_of(app) else { return };
    let Some(path) = crate::glib::cstr(path) else { return };
    let not_here = tr("Not in the repository of the current folder");
    let full = crate::glib::canonicalize_filename(path, None);
    let (remote_dir, remote_top, current_root) = {
        let st = g.state.borrow();
        (st.remote_dir.is_some(), st.remote_top.clone(), st.current_root.clone())
    };
    if remote_dir {
        // a remote machine's repository: its path below the top shown
        let top = remote_top.unwrap_or_default();
        let n = top.len();
        let after = full.get(n).copied().unwrap_or(0);
        if n == 0 || !g.page.is_visible() || !full.starts_with(&top) || (after != 0 && after != b'/') {
            notice(app, not_here.to_bytes());
        } else {
            git_history_set_path(&g.history, if after == b'/' { Some(&full[n + 1..]) } else { None });
            show_history_view(g);
        }
        return;
    }
    let start = if crate::glib::path_from_bytes(&full).is_dir() { full.clone() } else { crate::glib::dirname(&full) };
    match (find_git_root(&start), git_relative_path(&full)) {
        (Some(root), Some(rel)) if g.page.is_visible() && current_root.as_deref() == Some(root.as_slice()) => {
            git_history_set_path(&g.history, if rel == b"." { None } else { Some(&rel) });
            show_history_view(g);
        }
        // The Git tab shows the repository of the current folder only
        _ => notice(app, not_here.to_bytes()),
    }
}

/// Notebook page of the Git tab, or NULL before git_tab_init()
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn git_tab_page(app: *mut AppData) -> *mut gtk4::ffi::GtkWidget {
    match tab_of(app) {
        Some(g) => g.page.upcast_ref::<gtk4::Widget>().as_ptr(),
        None => null_mut(),
    }
}

/// Cancel the pending tasks and free the Git tab state (at exit)
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn git_tab_cleanup(app: *mut AppData) {
    let Some(g) = tab_of(app) else { return };
    // The views stay with their widgets until the window goes; their reads
    // stop now
    git_changes_cancel(&g.changes);
    git_history_cancel(&g.history);
    git_stats_view_cancel(&g.stats);
    git_repo_view_cancel(&g.repo);
    git_stash_view_cancel(&g.stash_tags);
    drop(Box::from_raw((*app).git as *mut GitTab));
    (*app).git = null_mut();
}
