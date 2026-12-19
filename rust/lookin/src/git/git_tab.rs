//! The Git tab of the preview panel (git/git_tab.rs): its five views
//! (Changes, History, Statistics, Repository, Stashes & Tags) behind linked
//! toggle buttons (v: the next one), on the repository of the current
//! folder; hidden outside a repository and in the Bookmarks, Notes and
//! Remote views. A remote machine's repository is shown from a copy of its
//! .git (git_mirror), synced on a worker thread; its Changes run git there.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_events::app_notice;
use crate::core::app_types::AppData;
use crate::core::vfs::vfs_is_remote;
use crate::gettext::{tr, tr_static};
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
use crate::theme::icons::icon_label_new;
use crate::theme::theme::theme_add_css;
use crate::widgets::focus_route::focus_route_focus_page;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

use crate::core::app_types::{SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_NOTES, SIDEBAR_VIEW_REMOTE};

/// The views of the Git tab, in the order of their buttons
const GIT_VIEW_CHANGES: usize = 0;
const GIT_VIEW_HISTORY: usize = 1;
const GIT_VIEW_STATS: usize = 2;
const GIT_VIEW_REPO: usize = 3;
const GIT_VIEW_STASH_TAGS: usize = 4;
const GIT_VIEW_COUNT: usize = 5;

const VIEW_NAMES: [&CStr; GIT_VIEW_COUNT] = [c"changes", c"history", c"statistics", c"repository", c"stashes-tags"];

/// Git tab state (app->git), created by git_tab_init(): the notebook page
/// and its views
pub struct GitTab {
    app: *mut AppData,
    /// notebook page of the tab
    page: *mut Widget,
    /// the views
    stack: *mut Widget,
    /// linked toggle buttons choosing them
    buttons: [*mut Widget; GIT_VIEW_COUNT],
    /// the views (freed with their widgets)
    changes: Option<GitChanges>,
    history: Option<GitHistory>,
    stats: Option<GitStatsView>,
    repo: Option<GitRepoView>,
    stash_tags: Option<GitStashView>,
    /// repository shown, or NULL
    current_root: *mut c_char,
    /// a remote machine's folder shown (its .git copied), or NULL
    remote_dir: *mut c_char,
    /// the top of its work tree (as seen here), or NULL
    remote_top: *mut c_char,
    /// the last sync asked: older ones are dropped
    remote_serial: c_uint,
}

unsafe fn tab_of<'a>(app: *mut AppData) -> Option<&'a mut GitTab> {
    if app.is_null() || (*app).git.is_null() {
        None
    } else {
        Some(&mut *((*app).git as *mut GitTab))
    }
}

/// g_signal_connect() of a handler of any signature
unsafe fn connect<F>(object: *mut c_void, signal: &CStr, handler: F, data: *mut c_void) {
    let handler: unsafe extern "C" fn() = std::mem::transmute_copy(&handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

unsafe fn set_str(p: &mut *mut c_char, s: *const c_char) {
    let old = *p;
    *p = glib::g_strdup(s);
    glib::g_free(old.cast());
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
fn on_remote_synced(app: *mut AppData, serial: c_uint, r: RemoteSync) {
    // SAFETY: the application's data (step 6); its Git tab while it has one
    unsafe {
        let Some(g) = tab_of(app) else { return };
        if serial != g.remote_serial {
            return; // another folder since
        }
        if let Some(error) = &r.error {
            let format = tr("The Git history of the machine could not be read: %s");
            let msg = crate::glib::cstring(&crate::glib::printf_s(&format, error.as_bytes()));
            app_notice(app, msg.as_ptr(), FALSE);
        }
        let top = r.top.map(|t| crate::glib::cstring(&t));
        let mirror = r.mirror.map(|m| crate::glib::cstring(&m));
        set_str(&mut g.remote_top, if mirror.is_none() { null() } else { top.as_ref().map_or(null(), |t| t.as_ptr()) });
        gtk::gtk_widget_set_visible(g.page, mirror.is_some() as Gboolean);
        set_views(g, mirror.as_ref().map_or(null(), |m| m.as_ptr()), TRUE);
    }
}

/// Show the repository of dir, a remote machine's folder: its .git copied
/// first (only what changed after the first time)
unsafe fn update_remote(g: &mut GitTab, dir: *const c_char, reload: Gboolean) {
    if reload == FALSE && glib::g_strcmp0(g.remote_dir, dir) == 0 {
        // the same: the history read again on reload only
        if let (false, Some(changes)) = (g.remote_top.is_null(), &g.changes) {
            git_changes_set_root(changes, crate::glib::cstr(g.remote_top)); // the changes, each time
        }
        return;
    }
    set_str(&mut g.remote_dir, dir);
    g.remote_serial = g.remote_serial.wrapping_add(1);
    let (app, serial) = (g.app, g.remote_serial);
    let dir = crate::glib::cstr(dir).unwrap_or_default().to_vec();
    let job = gtk4::gio::spawn_blocking(move || remote_sync(&dir));
    gtk4::glib::MainContext::default().spawn_local(async move {
        if let Ok(r) = job.await {
            on_remote_synced(app, serial, r);
        }
    });
}

/// The views on the repository at root (NULL: none); for a remote machine,
/// root is the copy of its .git (git_mirror)
unsafe fn set_views(g: &mut GitTab, root: *const c_char, reload: Gboolean) {
    set_str(&mut g.current_root, root);
    // Files may have changed with each update: the Changes view reads again
    // (on a remote machine, the work tree there: git run on it)
    let changes_root = if g.remote_dir.is_null() {
        root
    } else if root.is_null() {
        null()
    } else {
        g.remote_top
    };
    if let Some(changes) = &g.changes {
        git_changes_set_root(changes, crate::glib::cstr(changes_root));
    }
    if let Some(history) = &g.history {
        git_history_set_root(history, crate::glib::cstr(root), reload != FALSE);
    }
    if let Some(stats) = &g.stats {
        git_stats_view_set_root(stats, crate::glib::cstr(root), reload != FALSE);
    }
    if let Some(repo) = &g.repo {
        git_repo_view_set_root(repo, crate::glib::cstr(root), reload != FALSE);
    }
    if let Some(stash_tags) = &g.stash_tags {
        git_stash_view_set_root(stash_tags, crate::glib::cstr(root));
    }
}

/// Show the repository holding dir; reload: read it again even when the
/// repository is the same
unsafe fn update_root(app: *mut AppData, dir: *const c_char, reload: Gboolean) {
    let Some(g) = tab_of(app) else { return };

    // No Git tab in the Bookmarks, Notes or Remote view
    let view = (*app).sidebar_view;
    if view == SIDEBAR_VIEW_BOOKMARKS || view == SIDEBAR_VIEW_NOTES || view == SIDEBAR_VIEW_REMOTE {
        gtk::gtk_widget_set_visible(g.page, FALSE);
        return;
    }

    if !dir.is_null() && vfs_is_remote(crate::glib::cstr(dir).unwrap_or_default()) {
        update_remote(g, dir, reload);
        return;
    }
    set_str(&mut g.remote_dir, null());
    set_str(&mut g.remote_top, null());
    g.remote_serial = g.remote_serial.wrapping_add(1); // a remote sync running is for another folder
    let root = find_git_root(crate::glib::cstr(dir).unwrap_or_default()).map_or(std::ptr::null_mut(), |r| crate::glib::strdup(&r));
    gtk::gtk_widget_set_visible(g.page, (!root.is_null()) as Gboolean);
    set_views(g, root, reload);
    glib::g_free(root.cast());
}

/// Reload the history of the current repository (after .git changed)
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn git_tab_reload(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    update_root(app, (*app).base_dir, TRUE);
}

/// Show the Git tab for dir's repository; reloads the history only when the
/// repository changes
///
/// # Safety
/// `app` is NULL or the application's data; `dir` NULL or a C string.
pub unsafe extern "C" fn git_tab_update(app: *mut AppData, dir: *const c_char) {
    update_root(app, dir, FALSE);
}

/// A commit or a write in the Changes view: the history and the other views
/// read again (a remote machine has no watch of its .git)
unsafe fn on_changes_written(data: *mut c_void) {
    git_tab_reload((*(data as *const GitTab)).app);
}

/// The Changes button says how many files are changed, when known
unsafe fn on_changes_counted(n: c_uint, data: *mut c_void) {
    let g = &*(data as *const GitTab);
    let text = if n > 0 && n != c_uint::MAX {
        let format = tr("Changes (%u)");
        glib::g_strdup_printf(format.as_ptr(), n)
    } else {
        glib::g_strdup(tr_static("Changes"))
    };
    gtk::gtk_button_set_label(g.buttons[GIT_VIEW_CHANGES].cast(), text);
    glib::g_free(text.cast());
}

unsafe extern "C" fn on_view_toggled(button: *mut gtk::GtkToggleButton, data: *mut c_void) {
    let g = &*(data as *const GitTab);
    if gtk::gtk_toggle_button_get_active(button) == FALSE {
        return;
    }
    for i in 0..GIT_VIEW_COUNT {
        if g.buttons[i] == button.cast() {
            gtk::gtk_stack_set_visible_child_name(g.stack.cast(), VIEW_NAMES[i].as_ptr());
        }
    }
}

unsafe fn view_button(g: &mut GitTab, view: usize, label: *const c_char, tooltip: *const c_char) -> *mut Widget {
    let b = gtk::gtk_toggle_button_new_with_label(label);
    gtk::gtk_widget_set_tooltip_text(b, tooltip);
    gtk::gtk_widget_set_focus_on_click(b, FALSE);
    if view > 0 {
        gtk::gtk_toggle_button_set_group(b.cast(), g.buttons[0].cast());
    }
    connect(b.cast(), c"toggled", on_view_toggled as unsafe extern "C" fn(_, _), (g as *mut GitTab).cast());
    g.buttons[view] = b;
    b
}

/// v in the tab (not in a text field): the next view, with the focus in it
unsafe extern "C" fn on_page_key(ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                 state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let g = &*(data as *const GitTab);
    if (state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK)) != 0
        || keyval != gdk::GDK_KEY_v as c_uint
    {
        return FALSE;
    }
    let page = gtk::gtk_event_controller_get_widget(ctrl.cast());
    let focus = gtk::gtk_root_get_focus(gtk::gtk_widget_get_root(page));
    if !focus.is_null()
        && (gobject::g_type_check_instance_is_a(focus.cast(), gtk::gtk_editable_get_type()) != FALSE
            || gobject::g_type_check_instance_is_a(focus.cast(), gtk::gtk_text_view_get_type()) != FALSE)
    {
        return FALSE;
    }
    let shown = gtk::gtk_stack_get_visible_child_name(g.stack.cast());
    let mut next = 0;
    for (i, name) in VIEW_NAMES.iter().enumerate() {
        if glib::g_strcmp0(shown, name.as_ptr()) == 0 {
            next = (i + 1) % GIT_VIEW_COUNT;
        }
    }
    gtk::gtk_toggle_button_set_active(g.buttons[next].cast(), TRUE);
    focus_route_focus_page(g.app, g.page);
    TRUE
}

/// Initialize the Git tab in the preview panel notebook
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn git_tab_init(app: *mut AppData) {
    if app.is_null() || (*app).notebook.is_null() {
        return;
    }
    let g = Box::into_raw(Box::new(GitTab {
        app, page: null_mut(), stack: null_mut(), buttons: [null_mut(); GIT_VIEW_COUNT], changes: None,
        history: None, stats: None, repo: None, stash_tags: None, current_root: null_mut(),
        remote_dir: null_mut(), remote_top: null_mut(), remote_serial: 0,
    }));
    (*app).git = g.cast();
    let gp: *mut c_void = g.cast();
    let g = &mut *g;
    // SAFETY (the callbacks): the tab outlives its views
    let changes = git_changes_new(app, move |n| unsafe { on_changes_counted(n, gp) });
    git_changes_set_written(&changes, move || unsafe { on_changes_written(gp) });
    g.changes = Some(changes);
    g.history = Some(git_history_new(app));
    g.stats = Some(git_stats_view_new());
    g.repo = Some(git_repo_view_new(app));
    g.stash_tags = Some(git_stash_view_new(app));
    theme_add_css(c".git-switcher { margin: 4px 8px 2px 8px; }".as_ptr());

    let switcher = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 0);
    gtk::gtk_widget_add_css_class(switcher, c"linked".as_ptr());
    gtk::gtk_widget_add_css_class(switcher, c"git-switcher".as_ptr());
    gtk::gtk_widget_set_halign(switcher, gtk::GTK_ALIGN_START);
    // TRANSLATORS: the views of the Git tab; v shows the next one
    let buttons = [
        (GIT_VIEW_CHANGES, tr_static("Changes"),
         tr_static("Uncommitted Changes: Staged, Not Staged, Untracked (v: Next View)")),
        (GIT_VIEW_HISTORY, tr_static("History"), tr_static("The Commits, Newest First (v: Next View)")),
        (GIT_VIEW_STATS, tr_static("Statistics"),
         tr_static("Commits by Day, Hour, Month and Author, Files by Language (v: Next View)")),
        (GIT_VIEW_REPO, tr_static("Repository"),
         tr_static("Identity, Remotes, Branches and Configuration (v: Next View)")),
        (GIT_VIEW_STASH_TAGS, tr_static("Stashes & Tags"),
         tr_static("The Stashes and the Tags, Newest First (v: Next View)")),
    ];
    for (view, label, tip) in buttons {
        let b = view_button(g, view, label, tip);
        gtk::gtk_box_append(switcher.cast(), b);
    }

    g.stack = gtk::gtk_stack_new();
    gtk::gtk_widget_set_vexpand(g.stack, TRUE);
    let views = [g.changes.as_ref().map_or(null_mut(), |c| gtk4::glib::prelude::ObjectType::as_ptr(&git_changes_widget(c))), g.history.as_ref().map_or(null_mut(), |h| gtk4::glib::prelude::ObjectType::as_ptr(&git_history_widget(h))), g.stats.as_ref().map_or(null_mut(), |s| gtk4::glib::prelude::ObjectType::as_ptr(&git_stats_view_widget(s))),
                 g.repo.as_ref().map_or(null_mut(), |r| gtk4::glib::prelude::ObjectType::as_ptr(&git_repo_view_widget(r))), g.stash_tags.as_ref().map_or(null_mut(), |s| gtk4::glib::prelude::ObjectType::as_ptr(&git_stash_view_widget(s)))];
    for (i, w) in views.into_iter().enumerate() {
        gtk::gtk_stack_add_named(g.stack.cast(), w, VIEW_NAMES[i].as_ptr());
    }
    gtk::gtk_toggle_button_set_active(g.buttons[GIT_VIEW_HISTORY].cast(), TRUE); // the view shown first

    let tab_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_hexpand(tab_box, TRUE);
    gtk::gtk_widget_set_vexpand(tab_box, TRUE);
    // The buttons scroll sideways in a narrow panel instead of widening it
    let switcher_scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(switcher_scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_NEVER);
    gtk::gtk_scrolled_window_set_propagate_natural_width(switcher_scroll.cast(), TRUE);
    gtk::gtk_scrolled_window_set_propagate_natural_height(switcher_scroll.cast(), TRUE);
    gtk::gtk_scrolled_window_set_child(switcher_scroll.cast(), switcher);
    gtk::gtk_box_append(tab_box.cast(), switcher_scroll);
    gtk::gtk_box_append(tab_box.cast(), g.stack);
    g.page = tab_box;
    let keys = gtk::gtk_event_controller_key_new();
    connect(keys.cast(), c"key-pressed", on_page_key as unsafe extern "C" fn(_, _, _, _, _) -> _, gp);
    gtk::gtk_widget_add_controller(tab_box, keys);

    let tab_label = icon_label_new(c"document-open-recent".as_ptr(), tr_static("Git"));
    gtk::gtk_notebook_append_page((*app).notebook.cast(), tab_box, tab_label);

    git_tab_update(app, (*app).base_dir);
}

/// The Git tab in front of its notebook, on view, with the focus in it
unsafe fn show_view(g: &GitTab, view: usize) {
    gtk::gtk_toggle_button_set_active(g.buttons[view].cast(), TRUE);
    let nb = gtk::gtk_widget_get_ancestor(g.page, gtk::gtk_notebook_get_type());
    if !nb.is_null() {
        let num = gtk::gtk_notebook_page_num(nb.cast(), g.page);
        if num >= 0 {
            gtk::gtk_notebook_set_current_page(nb.cast(), num);
        }
    }
    focus_route_focus_page(g.app, g.page);
}

/// The History view of the Git tab in front, with only the commits that
/// changed path (a file or a folder of the repository shown)
///
/// # Safety
/// `app` is NULL or the application's data; `path` NULL or a C string.
pub unsafe extern "C" fn git_tab_show_history(app: *mut AppData, path: *const c_char) {
    let Some(g) = tab_of(app) else { return };
    if path.is_null() {
        return;
    }
    let full = glib::g_canonicalize_filename(path, null());
    if !g.remote_dir.is_null() {
        // a remote machine's repository: its path below the top shown
        let n = if g.remote_top.is_null() { 0 } else { libc::strlen(g.remote_top) };
        let after = *full.add(n.min(libc::strlen(full)));
        if n == 0 || gtk::gtk_widget_get_visible(g.page) == FALSE || libc::strncmp(full, g.remote_top, n) != 0
            || (after != 0 && after != b'/' as c_char)
        {
            app_notice(app, tr_static("Not in the repository of the current folder"), FALSE);
        } else {
            if let Some(history) = &g.history {
                git_history_set_path(history, if after == b'/' as c_char { crate::glib::cstr(full.add(n + 1)) } else { None });
            }
            show_view(g, GIT_VIEW_HISTORY);
        }
        glib::g_free(full.cast());
        return;
    }
    let start = if glib::g_file_test(full, glib::G_FILE_TEST_IS_DIR) != FALSE {
        glib::g_strdup(full)
    } else {
        glib::g_path_get_dirname(full)
    };
    let root = find_git_root(crate::glib::cstr(start).unwrap_or_default()).map_or(std::ptr::null_mut(), |r| crate::glib::strdup(&r));
    let rel = git_relative_path(crate::glib::cstr(full).unwrap_or_default()).map_or(std::ptr::null_mut(), |r| crate::glib::strdup(&r));
    if root.is_null() || rel.is_null() || gtk::gtk_widget_get_visible(g.page) == FALSE
        || glib::g_strcmp0(root, g.current_root) != 0
    {
        // The Git tab shows the repository of the current folder only
        app_notice(app, tr_static("Not in the repository of the current folder"), FALSE);
    } else {
        if let Some(history) = &g.history {
            git_history_set_path(history, if glib::g_strcmp0(rel, c".".as_ptr()) == 0 { None } else { crate::glib::cstr(rel) });
        }
        show_view(g, GIT_VIEW_HISTORY);
    }
    glib::g_free(rel.cast());
    glib::g_free(root.cast());
    glib::g_free(start.cast());
    glib::g_free(full.cast());
}

/// Notebook page of the Git tab, or NULL before git_tab_init()
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn git_tab_page(app: *mut AppData) -> *mut Widget {
    match tab_of(app) {
        Some(g) => g.page,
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
    if let Some(changes) = &g.changes {
        git_changes_cancel(changes);
    }
    if let Some(history) = &g.history {
        git_history_cancel(history);
    }
    if let Some(stats) = &g.stats {
        git_stats_view_cancel(stats);
    }
    if let Some(repo) = &g.repo {
        git_repo_view_cancel(repo);
    }
    if let Some(stash_tags) = &g.stash_tags {
        git_stash_view_cancel(stash_tags);
    }
    let g = Box::from_raw((*app).git as *mut GitTab);
    (*app).git = null_mut();
    glib::g_free(g.current_root.cast());
    glib::g_free(g.remote_dir.cast());
    glib::g_free(g.remote_top.cast());
}
