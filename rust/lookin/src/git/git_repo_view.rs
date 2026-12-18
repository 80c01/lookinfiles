//! The Repository view of the Git tab (src/git/git_repo_view.h): the
//! identity commits are made with (and the level it comes from), the
//! remotes, the local branches with their upstream and how far ahead or
//! behind, and the whole configuration with a filter and the level of each
//! entry (git_repo_info; secrets masked). Read only; buttons open
//! .git/config and the global config in an editor tab
//! (APP_EVENT_EDIT_PATH). Read on a worker thread each time the view comes
//! on screen, and on a reload while shown.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_events::app_emit;
use crate::core::app_types::AppData;
use crate::gettext::{ntr, tr, tr_static};
use crate::git::git_repo_info::{git_config_level_title, git_repo_info_free, git_repo_info_read, GitBranchState,
                                GitConfigItem, GitRemoteInfo, GitRepoInfo};
use crate::glib::ptr_array_items;
use crate::theme::icons::{icon_button_new, icon_button_set_content};
use crate::theme::theme::theme_add_css;
use crate::widgets::focus_route::focus_route_mark_focus;
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{null, null_mut};
use crate::core::app_events::APP_EVENT_EDIT_PATH;

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

/// Data of the view's widget: the GitRepoView, freed with it
const REPO_VIEW_KEY: &CStr = c"lookin-git-repo-view";

pub struct GitRepoView {
    app: *mut AppData,
    /// the view (owns this struct)
    widget: *mut Widget,
    /// reading, unreadable
    status: *mut Widget,
    /// GtkGrid
    identity: *mut Widget,
    remotes: *mut Widget,
    branches: *mut Widget,
    config: *mut Widget,
    /// search entry over the configuration
    filter: *mut Widget,
    /// button opening the global config file
    edit_global: *mut Widget,
    /// shown, or NULL
    info: *mut GitRepoInfo,
    root: *mut c_char,
    cancellable: *mut gio::GCancellable,
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    // SAFETY: a C string
    unsafe {
        theme_add_css(c".git-repo { padding: 6px 14px 14px 14px; }.git-repo .git-repo-title { color: @fg_strong; font-weight: 600; margin-top: 14px; }.git-repo .git-repo-key { color: @fg_subtle; }.git-repo .git-repo-value { color: @fg_text; }.git-repo .git-repo-code { color: @fg_text; font-family: @font_code; }.git-repo .git-repo-level { color: @fg_subtle; }.git-repo .git-repo-head { color: @fg_strong; font-weight: 600; }.git-repo .git-repo-ahead { color: @git_added; }.git-repo .git-repo-behind { color: @git_modified; }.git-repo .git-repo-warn { color: @git_deleted; }.git-repo .git-repo-dim, .git-repo .git-repo-dim label { color: @fg_subtle; }.git-repo .git-repo-overridden { color: @fg_subtle; text-decoration-line: line-through; }".as_ptr());
    }
}

/// g_signal_connect() of a handler of any signature
unsafe fn connect<F>(object: *mut c_void, signal: &CStr, handler: F, data: *mut c_void) {
    let handler: unsafe extern "C" fn() = std::mem::transmute_copy(&handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

unsafe fn clear_grid(grid: *mut Widget) {
    loop {
        let child = gtk::gtk_widget_get_first_child(grid);
        if child.is_null() {
            break;
        }
        gtk::gtk_grid_remove(grid.cast(), child);
    }
}

/// A label in grid at col, row; selectable values can be copied
unsafe fn cell(grid: *mut Widget, text: *const c_char, css_class: Option<&CStr>, col: c_int, row: c_int,
               selectable: bool) -> *mut Widget {
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_label_set_selectable(label.cast(), selectable as Gboolean);
    // Wrapped: a long setting or message never widens the preview panel (a
    // notebook is as wide as its widest page)
    gtk::gtk_label_set_wrap(label.cast(), TRUE);
    gtk::gtk_label_set_wrap_mode(label.cast(), pango::PANGO_WRAP_WORD_CHAR);
    gtk::gtk_widget_set_focusable(label, FALSE); // selectable labels would take the Tab key
    if let Some(css_class) = css_class {
        gtk::gtk_widget_add_css_class(label, css_class.as_ptr());
    }
    gtk::gtk_grid_attach(grid.cast(), label, col, row, 1, 1);
    label
}

unsafe fn new_grid() -> *mut Widget {
    let grid = gtk::gtk_grid_new();
    gtk::gtk_grid_set_column_spacing(grid.cast(), 16);
    gtk::gtk_grid_set_row_spacing(grid.cast(), 3);
    grid
}

/// "(Global)": where a setting comes from
unsafe fn level_note(level: c_int) -> *mut c_char {
    glib::g_strdup_printf(c"(%s)".as_ptr(), git_config_level_title(level))
}

unsafe fn identity_row(v: &GitRepoView, row: c_int, key: *const c_char, value: *const c_char, level: c_int) {
    cell(v.identity, key, Some(c"git-repo-key"), 0, row, false);
    if value.is_null() {
        // TRANSLATORS: an identity setting of Git (user.name, user.email) missing
        cell(v.identity, tr_static("Not set"), Some(c"git-repo-warn"), 1, row, false);
        return;
    }
    cell(v.identity, value, Some(c"git-repo-value"), 1, row, true);
    let note = level_note(level);
    cell(v.identity, note, Some(c"git-repo-level"), 2, row, false);
    glib::g_free(note.cast());
}

unsafe fn show_identity(v: &GitRepoView) {
    clear_grid(v.identity);
    if v.info.is_null() {
        return;
    }
    let info = &*v.info;
    identity_row(v, 0, tr_static("Name"), info.user_name, info.user_name_level);
    identity_row(v, 1, tr_static("Email"), info.user_email, info.user_email_level);
    if info.signs != FALSE {
        cell(v.identity, tr_static("Signing"), Some(c"git-repo-key"), 0, 2, false);
        let text = if info.signing_key.is_null() {
            glib::g_strdup(tr_static("Commits are signed"))
        } else {
            let format = tr("Commits are signed with %s");
            glib::g_strdup_printf(format.as_ptr(), info.signing_key)
        };
        cell(v.identity, text, Some(c"git-repo-value"), 1, 2, true);
        glib::g_free(text.cast());
    }
}

unsafe fn show_remotes(v: &GitRepoView) {
    clear_grid(v.remotes);
    if v.info.is_null() {
        return;
    }
    let remotes = ptr_array_items::<GitRemoteInfo>((*v.info).remotes);
    if remotes.is_empty() {
        cell(v.remotes, tr_static("No remote: this repository is not pushed anywhere."), Some(c"git-repo-dim"), 0, 0,
             false);
        return;
    }
    let mut row = 0;
    for &r in remotes {
        let r = &*r;
        cell(v.remotes, r.name, Some(c"git-repo-head"), 0, row, true);
        cell(v.remotes, r.url, Some(c"git-repo-code"), 1, row, true);
        if !r.push_url.is_null() {
            // TRANSLATORS: the URL this remote fetches from
            cell(v.remotes, tr_static("fetch"), Some(c"git-repo-level"), 2, row, false);
            row += 1;
            cell(v.remotes, r.push_url, Some(c"git-repo-code"), 1, row, true);
            // TRANSLATORS: the URL this remote pushes to, when it differs
            cell(v.remotes, tr_static("push"), Some(c"git-repo-level"), 2, row, false);
        }
        row += 1;
    }
}

/// "↑3" or "↓3" with its tooltip, in bx
unsafe fn count_label(bx: *mut Widget, arrow: &CStr, n: u32, css_class: &CStr, tip_format: std::ffi::CString) {
    let fmt = [arrow.to_bytes(), b"%u\0"].concat();
    let text = glib::g_strdup_printf(fmt.as_ptr() as *const c_char, n);
    let l = gtk::gtk_label_new(text);
    glib::g_free(text.cast());
    gtk::gtk_widget_add_css_class(l, css_class.as_ptr());
    let tip = glib::g_strdup_printf(tip_format.as_ptr(), n);
    gtk::gtk_widget_set_tooltip_text(l, tip);
    glib::g_free(tip.cast());
    gtk::gtk_box_append(bx.cast(), l);
}

unsafe fn show_branches(v: &GitRepoView) {
    clear_grid(v.branches);
    if v.info.is_null() {
        return;
    }
    let branches = ptr_array_items::<GitBranchState>((*v.info).branches);
    if branches.is_empty() {
        cell(v.branches, tr_static("No branch yet: nothing is committed."), Some(c"git-repo-dim"), 0, 0, false);
        return;
    }
    for (i, &b) in branches.iter().enumerate() {
        let b = &*b;
        let row = i as c_int;
        let head = b.is_head != FALSE;
        let name = cell(v.branches, b.name, Some(if head { c"git-repo-head" } else { c"git-repo-value" }), 0, row, true);
        if head {
            gtk::gtk_widget_set_tooltip_text(name, tr_static("Checked out"));
        }
        if b.upstream.is_null() {
            cell(v.branches, tr_static("no upstream"), Some(c"git-repo-dim"), 1, row, false);
            continue;
        }
        cell(v.branches, b.upstream, Some(c"git-repo-code"), 1, row, true);
        if b.gone != FALSE {
            cell(v.branches, tr_static("upstream gone"), Some(c"git-repo-warn"), 2, row, false);
        } else if b.ahead == 0 && b.behind == 0 {
            cell(v.branches, tr_static("up to date"), Some(c"git-repo-dim"), 2, row, false);
        } else {
            let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
            if b.ahead > 0 {
                count_label(bx, c"↑", b.ahead, c"git-repo-ahead",
                            ntr("%u commit to push", "%u commits to push", b.ahead as u64));
            }
            if b.behind > 0 {
                count_label(bx, c"↓", b.behind, c"git-repo-behind",
                            ntr("%u commit to pull", "%u commits to pull", b.behind as u64));
            }
            gtk::gtk_grid_attach(v.branches.cast(), bx, 2, row, 1, 1);
        }
    }
}

/// item matches every word of the filter (key or value, any case)
unsafe fn config_matches(item: &GitConfigItem, words: *mut *mut c_char) -> bool {
    if words.is_null() {
        return true;
    }
    let text = glib::g_strdup_printf(c"%s %s".as_ptr(), item.key, item.value);
    let folded = glib::g_utf8_casefold(text, -1);
    let mut all = true;
    let mut w = words;
    while !(*w).is_null() && all {
        all = !libc::strstr(folded, *w).is_null();
        w = w.add(1);
    }
    glib::g_free(folded.cast());
    glib::g_free(text.cast());
    all
}

unsafe fn show_config(v: &GitRepoView) {
    clear_grid(v.config);
    if v.info.is_null() {
        return;
    }
    let folded = glib::g_utf8_casefold(gtk::gtk_editable_get_text(v.filter.cast()), -1);
    let mut words = glib::g_strsplit_set(glib::g_strchomp(glib::g_strchug(folded)), c" \t".as_ptr(), -1);
    if (*words).is_null() || **words == 0 {
        glib::g_strfreev(words);
        words = null_mut();
    }
    let mut row = 0;
    for &item in ptr_array_items::<GitConfigItem>((*v.info).config) {
        let item = &*item;
        if !config_matches(item, words) {
            continue;
        }
        let look = if item.overridden != FALSE { c"git-repo-overridden" } else { c"git-repo-code" };
        let key = cell(v.config, item.key, Some(look), 0, row, true);
        let value = cell(v.config, item.value, Some(look), 1, row, true);
        gtk::gtk_widget_set_hexpand(value, TRUE);
        cell(v.config, git_config_level_title(item.level), Some(c"git-repo-level"), 2, row, false);
        if item.overridden != FALSE {
            let tip = tr_static("Not in effect: set again at a closer level");
            gtk::gtk_widget_set_tooltip_text(key, tip);
            gtk::gtk_widget_set_tooltip_text(value, tip);
        }
        row += 1;
    }
    if row == 0 {
        cell(v.config,
             if words.is_null() { tr_static("No setting.") } else { tr_static("No setting matches the filter.") },
             Some(c"git-repo-dim"), 0, 0, false);
    }
    glib::g_strfreev(words);
    glib::g_free(folded.cast());
}

unsafe fn show_info(v: &mut GitRepoView, info: *mut GitRepoInfo) {
    git_repo_info_free(v.info);
    v.info = info;
    gtk::gtk_widget_set_visible(v.status, FALSE);
    gtk::gtk_widget_set_sensitive(v.edit_global, (!info.is_null() && !(*info).global_config.is_null()) as Gboolean);
    show_identity(v);
    show_remotes(v);
    show_branches(v);
    show_config(v);
}

unsafe extern "C" fn on_filter_changed(_entry: *mut gtk::GtkSearchEntry, data: *mut c_void) {
    show_config(&*(data as *const GitRepoView));
}

/// Open a config file in an editor tab, through the event bus
unsafe fn edit_file(v: &GitRepoView, path: *const c_char) {
    if path.is_null() {
        return;
    }
    let app = &mut *v.app;
    glib::g_free(app.edit_request_path.cast());
    app.edit_request_path = glib::g_strdup(path);
    app_emit(app, APP_EVENT_EDIT_PATH);
    let app = &mut *v.app;
    glib::g_free(app.edit_request_path.cast()); // not taken: nothing subscribed
    app.edit_request_path = null_mut();
}

unsafe extern "C" fn on_edit_repo(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let v = &*(data as *const GitRepoView);
    if !v.info.is_null() {
        edit_file(v, (*v.info).repo_config);
    }
}

unsafe extern "C" fn on_edit_global(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let v = &*(data as *const GitRepoView);
    if !v.info.is_null() {
        edit_file(v, (*v.info).global_config);
    }
}

// --- Reading

struct ReadTask {
    root: *mut c_char,
    info: *mut GitRepoInfo,
}

unsafe extern "C" fn read_task_free(data: *mut c_void) {
    let td = Box::from_raw(data as *mut ReadTask);
    glib::g_free(td.root.cast());
    git_repo_info_free(td.info);
}

unsafe extern "C" fn read_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                 _cancellable: *mut gio::GCancellable) {
    let td = &mut *(data as *mut ReadTask);
    td.info = git_repo_info_read(td.root);
    if gio::g_task_return_error_if_cancelled(task) != FALSE {
        return;
    }
    gio::g_task_return_boolean(task, TRUE);
}

/// The task reaches its view through its callback data: it is cancelled
/// before the view is freed, and a cancelled task's callback returns first
unsafe extern "C" fn on_read_ready(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, data: *mut c_void) {
    let task: *mut gio::GTask = res.cast();
    if gio::g_task_propagate_boolean(task, null_mut()) == FALSE {
        return; // cancelled: a newer read, or exit
    }
    let v = &mut *(data as *mut GitRepoView);
    let td = &mut *(gio::g_task_get_task_data(task) as *mut ReadTask);
    if td.info.is_null() {
        show_info(v, null_mut());
        gtk::gtk_label_set_text(v.status.cast(), tr_static("This repository cannot be read."));
        gtk::gtk_widget_set_visible(v.status, TRUE);
        return;
    }
    let info = std::mem::replace(&mut td.info, null_mut());
    show_info(v, info);
}

unsafe fn cancel_read(v: &mut GitRepoView) {
    if !v.cancellable.is_null() {
        gio::g_cancellable_cancel(v.cancellable);
        gobject::g_object_unref(v.cancellable.cast());
        v.cancellable = null_mut();
    }
}

unsafe fn start_read(v: &mut GitRepoView) {
    cancel_read(v);
    v.cancellable = gio::g_cancellable_new();
    let td = Box::into_raw(Box::new(ReadTask { root: glib::g_strdup(v.root), info: null_mut() }));
    if v.info.is_null() {
        gtk::gtk_label_set_text(v.status.cast(), tr_static("Reading the repository…"));
        gtk::gtk_widget_set_visible(v.status, TRUE);
    }
    let task = gio::g_task_new(null_mut(), v.cancellable, Some(on_read_ready), (v as *mut GitRepoView).cast());
    gio::g_task_set_task_data(task, td.cast(), Some(read_task_free));
    gio::g_task_run_in_thread(task, Some(read_thread));
    gobject::g_object_unref(task.cast());
}

/// Show the repository at root (NULL: none); reload: read again even when
/// root is the one shown (.git changed)
///
/// # Safety
/// `v` is NULL or a view; `root` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn git_repo_view_set_root(v: *mut GitRepoView, root: *const c_char, reload: Gboolean) {
    if v.is_null() {
        return;
    }
    let v = &mut *v;
    if glib::g_strcmp0(v.root, root) != 0 {
        cancel_read(v);
        glib::g_free(v.root.cast());
        v.root = glib::g_strdup(root);
        show_info(v, null_mut());
    } else if reload == FALSE {
        return;
    }
    if !v.root.is_null() && gtk::gtk_widget_get_mapped(v.widget) != FALSE {
        start_read(v);
    }
}

/// The view comes on screen: read again (the global config is not watched)
unsafe extern "C" fn on_view_map(_widget: *mut Widget, data: *mut c_void) {
    let v = &mut *(data as *mut GitRepoView);
    if !v.root.is_null() {
        start_read(v);
    }
}

/// Cancel the read running (at exit)
///
/// # Safety
/// `v` is NULL or a view.
#[no_mangle]
pub unsafe extern "C" fn git_repo_view_cancel(v: *mut GitRepoView) {
    if !v.is_null() {
        cancel_read(&mut *v);
    }
}

unsafe extern "C" fn git_repo_view_free(data: *mut c_void) {
    let mut v = Box::from_raw(data as *mut GitRepoView);
    cancel_read(&mut v);
    git_repo_info_free(v.info);
    glib::g_free(v.root.cast());
}

unsafe fn section(bx: *mut Widget, title: *const c_char, content: *mut Widget) -> *mut Widget {
    let label = gtk::gtk_label_new(title);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_add_css_class(label, c"git-repo-title".as_ptr());
    gtk::gtk_box_append(bx.cast(), label);
    if !content.is_null() {
        gtk::gtk_box_append(bx.cast(), content);
    }
    label
}

/// A new view; freed with its widget
///
/// # Safety
/// `app` is the application's data.
#[no_mangle]
pub unsafe extern "C" fn git_repo_view_new(app: *mut AppData) -> *mut GitRepoView {
    ensure_css();
    let v = Box::into_raw(Box::new(GitRepoView { app, widget: null_mut(), status: null_mut(), identity: null_mut(),
                                                 remotes: null_mut(), branches: null_mut(), config: null_mut(),
                                                 filter: null_mut(), edit_global: null_mut(), info: null_mut(),
                                                 root: null_mut(), cancellable: null_mut() }));
    let vp: *mut c_void = v.cast();
    let v = &mut *v;

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 6);
    gtk::gtk_widget_add_css_class(bx, c"git-repo".as_ptr());
    v.status = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(v.status.cast(), 0.0);
    gtk::gtk_widget_add_css_class(v.status, c"git-repo-dim".as_ptr());
    gtk::gtk_widget_set_visible(v.status, FALSE);
    gtk::gtk_box_append(bx.cast(), v.status);

    v.identity = new_grid();
    v.remotes = new_grid();
    v.branches = new_grid();
    v.config = new_grid();
    // TRANSLATORS: the name and email commits are made with
    section(bx, tr_static("Identity"), v.identity);
    section(bx, tr_static("Remotes"), v.remotes);
    section(bx, tr_static("Branches"), v.branches);
    section(bx, tr_static("Configuration"), null_mut());

    // Above the configuration: its filter, then the files to edit (on two
    // rows: on one, they would make the preview panel wide)
    let bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    v.filter = gtk::gtk_search_entry_new();
    gtk::gtk_search_entry_set_placeholder_text(v.filter.cast(), tr_static("Filter the settings"));
    gtk::gtk_widget_set_tooltip_text(v.filter, tr_static("Only the settings whose name or value hold every word"));
    gtk::gtk_editable_set_width_chars(v.filter.cast(), 24);
    gtk::gtk_widget_set_halign(v.filter, gtk::GTK_ALIGN_START);
    connect(v.filter.cast(), c"search-changed", on_filter_changed as unsafe extern "C" fn(_, _), vp);
    gtk::gtk_box_append(bx.cast(), v.filter);
    let edit_repo = icon_button_new(c"document-edit".as_ptr(), tr_static("Open .git/config in an Editor Tab"));
    icon_button_set_content(edit_repo, c"document-edit".as_ptr(), tr_static("Edit .git/config"));
    connect(edit_repo.cast(), c"clicked", on_edit_repo as unsafe extern "C" fn(_, _), vp);
    gtk::gtk_box_append(bar.cast(), edit_repo);
    v.edit_global = icon_button_new(c"document-edit".as_ptr(), tr_static("Open the Global Config File in an Editor Tab"));
    icon_button_set_content(v.edit_global, c"document-edit".as_ptr(), tr_static("Edit Global Config"));
    connect(v.edit_global.cast(), c"clicked", on_edit_global as unsafe extern "C" fn(_, _), vp);
    gtk::gtk_box_append(bar.cast(), v.edit_global);
    gtk::gtk_box_append(bx.cast(), bar);
    gtk::gtk_box_append(bx.cast(), v.config);

    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_widget_set_hexpand(scroll, TRUE);
    gtk::gtk_widget_set_vexpand(scroll, TRUE);
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), bx);
    focus_route_mark_focus(scroll);

    v.widget = scroll;
    gobject::g_object_set_data_full(scroll.cast(), REPO_VIEW_KEY.as_ptr(), vp, Some(git_repo_view_free));
    connect(scroll.cast(), c"map", on_view_map as unsafe extern "C" fn(_, _), vp);
    v
}

/// # Safety
/// `v` is NULL or a view.
#[no_mangle]
pub unsafe extern "C" fn git_repo_view_widget(v: *mut GitRepoView) -> *mut Widget {
    if v.is_null() {
        null_mut()
    } else {
        (*v).widget
    }
}
