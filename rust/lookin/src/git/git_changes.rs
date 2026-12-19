//! The Changes view of the Git tab (git/git_changes.rs): the changed
//! files of the work tree in three foldable groups (Staged, Changes,
//! Untracked), with their status letter, folder and lines added and
//! removed; below, the patch of the file selected. s stages, u unstages,
//! d discards (after a confirmation), c goes to the commit box
//! (git_commit_box) above the list; Enter previews a file. Read on a
//! worker thread each time the view comes on screen (while hidden, only the
//! count, for the button of the Git tab); a new read keeps the rows that
//! did not change. Remote work trees go through git_worktree_remote.
//!
//! Written on the C API of GTK, as the C was; the rows are a GObject of
//! glib-rs (GitChangeRow).

use crate::core::app_events::app_emit;
use crate::core::app_types::AppData;
use crate::core::vfs::vfs_is_remote;
use crate::gettext::{ntr, tr, tr_static};
use crate::git::git_commit_box::{git_commit_box_focus, git_commit_box_new, git_commit_box_set_root,
                                 git_commit_box_set_staged, git_commit_box_show_error, git_commit_box_widget,
                                 GitCommitBox};
use crate::git::git_diff_text::{git_diff_text_cut, git_diff_text_show};
use crate::git::git_stage::git_write_async;
use crate::git::git_worktree::{git_change_group_title, git_change_patch, git_count_changes, git_read_changes,
                               GitChange};
use crate::git::git_worktree_remote::{git_remote_change_patch, git_remote_count_changes, git_remote_read_changes};
use crate::theme::text_style::{apply_viewer_background, set_view_monospace, set_view_text_padding};
use crate::theme::theme::theme_add_css;
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area,
                             app_dialog_get_widget_for_response, app_dialog_new_empty, app_dialog_run,
                             app_dialog_set_default_response};
use crate::widgets::focus_route::focus_route_attach_list;
use crate::widgets::panels::{app_nav_style, paned_use_thin_handle};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::translate::{from_glib_borrow, from_glib_none, Borrowed, IntoGlib, IntoGlibPtr};
use gtk4::graphene::ffi as graphene;
use gtk4::pango::ffi as pango;
use std::cell::{Cell, UnsafeCell};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};
use crate::core::app_events::{APP_EVENT_GIT_STATUS_CHANGED, APP_EVENT_PREVIEW_PATH, APP_EVENT_PREVIEW_STALE};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

/// Files listed at most: a huge untracked folder is not read file by file
const GIT_CHANGES_MAX: c_uint = 2000;
/// Data of the view's widget: the GitChanges, freed with it
const GIT_CHANGES_KEY: &CStr = c"lookin-git-changes";
use crate::git::git_diff_text::GIT_DIFF_MAX_LINES;
const INVALID: c_uint = gtk::GTK_INVALID_LIST_POSITION;

use crate::widgets::panels::{NAV_STYLE_EMACS, NAV_STYLE_VIM};

use crate::git::git_worktree::{GIT_CHANGE_GROUPS, GIT_CHANGE_STAGED, GIT_CHANGE_UNSTAGED,
                               GIT_CHANGE_UNTRACKED};

use crate::git::git_stage::{GIT_WRITE_COMMIT, GIT_WRITE_DISCARD, GIT_WRITE_STAGE, GIT_WRITE_UNSTAGE};

use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK};

/// After a read: how many files changed (G_MAXUINT: unknown)
pub type GitChangesCountFunc = Option<unsafe extern "C" fn(n: c_uint, data: *mut c_void)>;
/// After a stage, unstage, discard or commit
pub type GitChangesWrittenFunc = Option<unsafe extern "C" fn(data: *mut c_void)>;

/// The work tree of a remote machine: git run there (git_worktree_remote)
/// A GCancellable of the C API (borrowed)
unsafe fn cancellable_of(cancel: *mut gio::GCancellable) -> Option<gtk4::gio::Cancellable> {
    (!cancel.is_null()).then(|| from_glib_none(cancel))
}

unsafe fn read_changes(root: *const c_char, max: c_uint, cancel: *mut gio::GCancellable)
                       -> Option<(Vec<GitChange>, bool)> {
    let cancel = cancellable_of(cancel);
    let r = crate::glib::cstr(root)?;
    if vfs_is_remote(r) {
        git_remote_read_changes(r, max, cancel.as_ref())
    } else {
        git_read_changes(r, max, cancel.as_ref())
    }
}

unsafe fn count_changes(root: *const c_char, cancel: *mut gio::GCancellable) -> c_int {
    let cancel = cancellable_of(cancel);
    let Some(r) = crate::glib::cstr(root) else { return -1 };
    if vfs_is_remote(r) {
        git_remote_count_changes(r, cancel.as_ref())
    } else {
        git_count_changes(r, cancel.as_ref())
    }
}

unsafe fn change_patch(root: *const c_char, path: *const c_char, group: c_int) -> *mut c_char {
    let (Some(r), Some(p)) = (crate::glib::cstr(root), crate::glib::cstr(path)) else { return null_mut() };
    let patch = if vfs_is_remote(r) {
        git_remote_change_patch(r, p, group)
    } else {
        git_change_patch(r, p, group)
    };
    patch.map_or(null_mut(), |t| crate::glib::strdup(&t))
}

/// A C string of an optional one (NULL for none)
fn opt_ptr(s: &Option<std::ffi::CString>) -> *const c_char {
    s.as_ref().map_or(null(), |s| s.as_ptr())
}

pub struct GitChanges {
    app: *mut AppData,
    /// the view (owns this struct)
    widget: *mut Widget,
    /// rows of each group holding files, their files below
    groups: *mut gio::GListStore,
    /// the groups and, unfolded, their files
    tree: *mut gtk::GtkTreeListModel,
    /// over tree (GtkTreeListRow items)
    selection: *mut gtk::GtkSingleSelection,
    /// each group's state, kept across reads
    unfolded: [bool; GIT_CHANGE_GROUPS],
    /// above the list when it has something to say: reading, clean,
    /// unreadable, cut
    summary_label: *mut Widget,
    /// the file whose patch is shown
    header_label: *mut Widget,
    /// its patch
    detail_buf: *mut gtk::GtkTextBuffer,
    /// the patch in detail_buf, NULL: another text (a new read that finds
    /// the same patch leaves the view as it is)
    shown_patch: *mut c_char,
    /// work tree shown, or NULL
    root: *mut c_char,
    /// file selected (kept across reads), or NULL
    selected_path: *mut c_char,
    selected_group: c_int,
    /// the read of the changes
    cancellable: *mut gio::GCancellable,
    /// the patch of the selected file
    patch_cancellable: *mut gio::GCancellable,
    /// the count of the changes while hidden
    count_cancellable: *mut gio::GCancellable,
    /// read again when the view is shown
    stale: bool,
    counted: GitChangesCountFunc,
    counted_data: *mut c_void,
    /// the GtkListView
    list: *mut Widget,
    /// above the list (freed with its widget)
    commit_box: Option<GitCommitBox>,
    /// a stage, unstage or discard on its way
    write_cancellable: *mut gio::GCancellable,
    written: GitChangesWrittenFunc,
    written_data: *mut c_void,
}

// --- One row of the list: a group (change NULL, its files in children) or
// a changed file

pub struct ItemData {
    /// owned, NULL for a group
    change: *mut GitChange,
    group: c_int,
    /// a group: its files, owned
    children: *mut gio::GListStore,
}

impl Default for ItemData {
    fn default() -> Self {
        ItemData { change: null_mut(), group: 0, children: null_mut() }
    }
}

impl Drop for ItemData {
    fn drop(&mut self) {
        // SAFETY: owned
        unsafe {
            if !self.change.is_null() {
                drop(Box::from_raw(self.change));
            }
            if !self.children.is_null() {
                gobject::g_object_unref(self.children.cast());
            }
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct GitChangeRow {
        pub(super) d: UnsafeCell<ItemData>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GitChangeRow {
        const NAME: &'static str = "LookinGitChangeRow";
        type Type = super::GitChangeRow;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for GitChangeRow {}
}

glib::wrapper! {
    pub struct GitChangeRow(ObjectSubclass<imp::GitChangeRow>);
}

type Item = *mut gobject::GObject;

/// The data of an item (alive as long as it)
unsafe fn item_data<'a>(r: Item) -> &'a mut ItemData {
    let obj: Borrowed<GitChangeRow> = from_glib_borrow(r as *mut <GitChangeRow as glib::object::ObjectType>::GlibType);
    &mut *obj.imp().d.get()
}

fn item_type() -> gffi::GType {
    use glib::prelude::StaticType;
    GitChangeRow::static_type().into_glib()
}

unsafe fn object_new() -> Item {
    let obj: GitChangeRow = glib::Object::new();
    IntoGlibPtr::<*mut <GitChangeRow as glib::object::ObjectType>::GlibType>::into_glib_ptr(obj).cast()
}

unsafe fn item_new(change: GitChange) -> Item {
    let r = object_new();
    let d = item_data(r);
    d.group = change.group;
    d.change = Box::into_raw(Box::new(change));
    r
}

unsafe fn group_new(group: c_int) -> Item {
    let r = object_new();
    let d = item_data(r);
    d.group = group;
    d.children = gio::g_list_store_new(item_type());
    r
}

/// GtkTreeListModel: the files of a group, none below a file
unsafe extern "C" fn children_of(item: *mut gobject::GObject, _data: *mut c_void) -> *mut gio::GListModel {
    let it = item_data(item);
    if it.children.is_null() {
        null_mut()
    } else {
        gobject::g_object_ref(it.children.cast()).cast()
    }
}

/// The row at position (new reference), NULL out of range
unsafe fn row_at(c: &GitChanges, position: c_uint) -> *mut gtk::GtkTreeListRow {
    gio::g_list_model_get_item(c.selection.cast(), position).cast()
}

/// The item of row (new reference)
unsafe fn item_of(row: *mut gtk::GtkTreeListRow) -> Item {
    if row.is_null() {
        null_mut()
    } else {
        gtk::gtk_tree_list_row_get_item(row).cast()
    }
}

unsafe fn clear_object<T>(p: &mut *mut T) {
    if !p.is_null() {
        gobject::g_object_unref((*p).cast());
        *p = null_mut();
    }
}

unsafe extern "C" fn unref(p: *mut c_void) {
    gobject::g_object_unref(p.cast());
}

/// g_signal_connect() of a handler of any signature
unsafe fn connect<F>(object: *mut c_void, signal: &CStr, handler: F, data: *mut c_void) {
    let handler: unsafe extern "C" fn() = std::mem::transmute_copy(&handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

/// g_signal_handlers_disconnect_by_func(), block or unblock by func
unsafe fn handlers(instance: *mut c_void, func: *mut c_void, data: *mut c_void, what: u8) {
    let mask = gobject::G_SIGNAL_MATCH_FUNC | gobject::G_SIGNAL_MATCH_DATA;
    match what {
        b'd' => gobject::g_signal_handlers_disconnect_matched(instance.cast(), mask, 0, 0, null_mut(), func, data),
        b'b' => gobject::g_signal_handlers_block_matched(instance.cast(), mask, 0, 0, null_mut(), func, data),
        _ => gobject::g_signal_handlers_unblock_matched(instance.cast(), mask, 0, 0, null_mut(), func, data),
    };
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
        theme_add_css(c"#git-changes label.git-status { font-weight: bold; font-family: @font_code; }#git-changes label.git-st-modified { color: @git_modified; }#git-changes label.git-st-added { color: @git_added; }#git-changes label.git-st-deleted { color: @git_deleted; }#git-changes label.git-st-renamed { color: @git_renamed; }#git-changes label.git-st-conflict { color: @git_conflict; }#git-changes label.git-dir { color: @fg_subtle; }#git-changes label.git-group { color: @fg_strong; font-weight: 600; }#git-changes label.git-added { color: @git_added; font-feature-settings: \"tnum\"; }#git-changes label.git-removed { color: @git_deleted; font-feature-settings: \"tnum\"; }#git-changes > row { padding: 1px 10px 1px 4px; }#git-changes { background-color: @bg_view; color: @fg; }#git-changes > row:hover { background-color: @bg_hover; }#git-changes > row:selected { background-color: @bg_selected; color: @fg_bright; }#git-changes > row:selected:backdrop { background-color: @bg_selected_inactive; }#git-changes > row:selected label { color: @fg_bright; }".as_ptr());
    }
}

// --- Reading the changes

struct ReadTask {
    root: *mut c_char,
    /// None: the work tree cannot be read
    changes: Option<Vec<GitChange>>,
    /// some were left out (GIT_CHANGES_MAX)
    more: bool,
    /// how many changes in all (git_count_changes()), -1: unknown
    total: c_int,
}

unsafe extern "C" fn read_task_free(data: *mut c_void) {
    let td = Box::from_raw(data as *mut ReadTask);
    gffi::g_free(td.root.cast());
}

unsafe extern "C" fn read_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                 cancellable: *mut gio::GCancellable) {
    let td = &mut *(data as *mut ReadTask);
    let read = read_changes(td.root, GIT_CHANGES_MAX, cancellable);
    td.more = read.as_ref().is_some_and(|r| r.1);
    td.changes = read.map(|r| r.0);
    // The list is cut: the button still says how many there are
    td.total = match &td.changes {
        None => -1,
        Some(_) if td.more => count_changes(td.root, cancellable),
        Some(changes) => changes.len() as c_int,
    };
    if gio::g_task_return_error_if_cancelled(task) != FALSE {
        return;
    }
    gio::g_task_return_boolean(task, TRUE);
}

struct PatchTask {
    root: *mut c_char,
    path: *mut c_char,
    group: c_int,
    patch: *mut c_char,
}

unsafe extern "C" fn patch_task_free(data: *mut c_void) {
    let td = Box::from_raw(data as *mut PatchTask);
    gffi::g_free(td.root.cast());
    gffi::g_free(td.path.cast());
    gffi::g_free(td.patch.cast());
}

unsafe extern "C" fn patch_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                  _cancellable: *mut gio::GCancellable) {
    let td = &mut *(data as *mut PatchTask);
    let text = change_patch(td.root, td.path, td.group);
    if gio::g_task_return_error_if_cancelled(task) != FALSE {
        gffi::g_free(text.cast());
        return;
    }
    td.patch = if text.is_null() {
        null_mut()
    } else {
        let cut = crate::glib::strdup(&git_diff_text_cut(CStr::from_ptr(text).to_bytes(), GIT_DIFF_MAX_LINES));
        gffi::g_free(text.cast());
        cut
    };
    gio::g_task_return_boolean(task, TRUE);
}

unsafe fn cancel(p: &mut *mut gio::GCancellable) {
    if !p.is_null() {
        gio::g_cancellable_cancel(*p);
        clear_object(p);
    }
}

unsafe fn cancel_reads(c: &mut GitChanges) {
    cancel(&mut c.patch_cancellable);
    cancel(&mut c.count_cancellable);
    cancel(&mut c.cancellable);
}

/// The tasks reach their GitChanges through their callback data: they are
/// cancelled before it is freed, and a cancelled task's callback returns
/// before touching it
unsafe extern "C" fn on_patch_ready(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, data: *mut c_void) {
    let task: *mut gio::GTask = res.cast();
    if gio::g_task_propagate_boolean(task, null_mut()) == FALSE {
        return; // cancelled: another file, a new read or exit
    }
    let c = &mut *(data as *mut GitChanges);
    let td = &*(gio::g_task_get_task_data(task) as *const PatchTask);
    if !td.patch.is_null() && gffi::g_strcmp0(td.patch, c.shown_patch) == 0 {
        return; // scroll kept
    }
    gffi::g_free(c.shown_patch.cast());
    c.shown_patch = null_mut();
    if td.patch.is_null() {
        gtk::gtk_text_buffer_set_text(c.detail_buf, tr_static("The changes of this file cannot be read."), -1);
    } else if *td.patch == 0 {
        gtk::gtk_text_buffer_set_text(c.detail_buf, tr_static("No change left in this file."), -1);
    } else {
        git_diff_text_show(&gtk4::glib::translate::from_glib_borrow(c.detail_buf), CStr::from_ptr(td.patch).to_bytes());
        c.shown_patch = gffi::g_strdup(td.patch);
    }
}

/// Below the list, a text that is not a patch
unsafe fn show_detail_text(c: &mut GitChanges, text: *const c_char) {
    gffi::g_free(c.shown_patch.cast());
    c.shown_patch = null_mut();
    gtk::gtk_text_buffer_set_text(c.detail_buf, text, -1);
}

/// Above the patch: the file and its group, with its old name when renamed
unsafe fn show_file_header(c: &GitChanges, ch: &GitChange) {
    let group = git_change_group_title(ch.group).as_ptr();
    let text = if ch.old_path.is_some() {
        // TRANSLATORS: above the patch of a renamed file: old name, new name, group
        // ("Staged")
        let format = tr("%s → %s  •  %s");
        gffi::g_strdup_printf(format.as_ptr(), opt_ptr(&ch.old_path), ch.path.as_ptr(), group)
    } else {
        // TRANSLATORS: above the patch of a file: its path, its group ("Staged")
        let format = tr("%s  •  %s");
        gffi::g_strdup_printf(format.as_ptr(), ch.path.as_ptr(), group)
    };
    gtk::gtk_label_set_text(c.header_label.cast(), text);
    gffi::g_free(text.cast());
}

unsafe extern "C" fn on_selection_changed(sel: *mut gtk::GtkSingleSelection, _pspec: *mut c_void, data: *mut c_void) {
    let c = &mut *(data as *mut GitChanges);
    let item = item_of(gtk::gtk_single_selection_get_selected_item(sel).cast());
    cancel(&mut c.patch_cancellable);
    if item.is_null() || c.root.is_null() {
        if !item.is_null() {
            gobject::g_object_unref(item.cast());
        }
        return;
    }
    let d = item_data(item);
    if d.change.is_null() {
        // A group: its title, and what Enter does on it
        gtk::gtk_label_set_text(c.header_label.cast(), git_change_group_title(d.group).as_ptr());
        show_detail_text(c, tr_static("Enter or a click folds or unfolds the group."));
        gobject::g_object_unref(item.cast());
        return;
    }
    gffi::g_free(c.selected_path.cast());
    c.selected_path = gffi::g_strdup((*d.change).path.as_ptr());
    c.selected_group = d.group;
    show_file_header(c, &*d.change);

    let td = Box::new(PatchTask { root: gffi::g_strdup(c.root), path: gffi::g_strdup((*d.change).path.as_ptr()),
                                  group: d.group, patch: null_mut() });
    c.patch_cancellable = gio::g_cancellable_new();
    let task = gio::g_task_new(null_mut(), c.patch_cancellable, Some(on_patch_ready), data);
    gio::g_task_set_task_data(task, Box::into_raw(td).cast(), Some(patch_task_free));
    gio::g_task_run_in_thread(task, Some(patch_thread));
    gobject::g_object_unref(task.cast());
    gobject::g_object_unref(item.cast());
}

/// Above the list, only when the list does not say it (its group rows count
/// the files): nothing to commit, the files left out; text NULL hides the
/// line
unsafe fn show_summary(c: &GitChanges, text: *const c_char) {
    gtk::gtk_label_set_text(c.summary_label.cast(), if text.is_null() { c"".as_ptr() } else { text });
    gtk::gtk_widget_set_visible(c.summary_label, (!text.is_null()) as Gboolean);
}

/// The row to select after a read: the file selected before if still shown,
/// else the first file shown, else the first group
unsafe fn row_to_select(c: &GitChanges) -> c_uint {
    let n = gio::g_list_model_get_n_items(c.selection.cast());
    let mut first_file = INVALID;
    for i in 0..n {
        let row = row_at(c, i);
        let item = item_of(row);
        let d = item_data(item);
        let file = !d.change.is_null();
        let same = file && d.group == c.selected_group && gffi::g_strcmp0((*d.change).path.as_ptr(), c.selected_path) == 0;
        gobject::g_object_unref(item.cast());
        gobject::g_object_unref(row.cast());
        if same {
            return i;
        }
        if file && first_file == INVALID {
            first_file = i;
        }
    }
    if first_file != INVALID {
        first_file
    } else if n > 0 {
        0
    } else {
        INVALID
    }
}

/// Unfold or fold each group as it was
unsafe fn restore_folding(c: &GitChanges) {
    let n = gio::g_list_model_get_n_items(c.groups.cast());
    for i in 0..n {
        let row = gtk::gtk_tree_list_model_get_child_row(c.tree, i);
        let item = item_of(row);
        if !row.is_null() && !item.is_null() {
            gtk::gtk_tree_list_row_set_expanded(row, c.unfolded[item_data(item).group as usize] as Gboolean);
        }
        if !item.is_null() {
            gobject::g_object_unref(item.cast());
        }
        if !row.is_null() {
            gobject::g_object_unref(row.cast());
        }
    }
}

fn same_change(a: &GitChange, b: &GitChange) -> bool {
    a == b
}

/// Whether the files at i of old and j of now are the same change
unsafe fn same_at(old: *mut gio::GListModel, i: c_uint, now: *mut gio::GListModel, j: c_uint) -> bool {
    let a: Item = gio::g_list_model_get_item(old, i).cast();
    let b: Item = gio::g_list_model_get_item(now, j).cast();
    let same = same_change(&*item_data(a).change, &*item_data(b).change);
    gobject::g_object_unref(a.cast());
    gobject::g_object_unref(b.cast());
    same
}

/// The files of group become those of fresh: only the rows that changed are
/// replaced, the others stay (selection, scroll)
unsafe fn merge_files(group: Item, fresh: Item) {
    let old: *mut gio::GListModel = item_data(group).children.cast();
    let now: *mut gio::GListModel = item_data(fresh).children.cast();
    let n = gio::g_list_model_get_n_items(old);
    let m = gio::g_list_model_get_n_items(now);
    let mut start = 0; // the rows alike at the start and at the end are kept
    while start < n && start < m {
        if !same_at(old, start, now, start) {
            break;
        }
        start += 1;
    }
    let mut end = 0;
    while end < n - start && end < m - start {
        if !same_at(old, n - 1 - end, now, m - 1 - end) {
            break;
        }
        end += 1;
    }
    if start == n && start == m {
        return;
    }
    let added = m - start - end;
    let mut rows: Vec<*mut c_void> = (0..added).map(|i| gio::g_list_model_get_item(now, start + i).cast()).collect();
    gio::g_list_store_splice(item_data(group).children, start, n - start - end, rows.as_mut_ptr().cast(), added);
    for r in rows {
        gobject::g_object_unref(r.cast());
    }
}

/// The groups become items (fresh groups, in group order): a group already
/// shown keeps its row, folded or unfolded, and only its changed files are
/// replaced, so a new read does not fold the list nor move it
unsafe fn merge_groups(c: &GitChanges, items: &[Item]) {
    let mut pos = 0; // in c.groups
    let mut next = 0; // in items
    for g in 0..GIT_CHANGE_GROUPS as c_int {
        let mut fresh = if next < items.len() { items[next] } else { null_mut() };
        if !fresh.is_null() && item_data(fresh).group != g {
            fresh = null_mut();
        }
        let mut shown: Item = gio::g_list_model_get_item(c.groups.cast(), pos).cast();
        if !shown.is_null() && item_data(shown).group != g {
            clear_object(&mut shown);
        }
        if !shown.is_null() && !fresh.is_null() {
            merge_files(shown, fresh);
            pos += 1;
        } else if !shown.is_null() {
            gio::g_list_store_remove(c.groups, pos);
        } else if !fresh.is_null() {
            gio::g_list_store_insert(c.groups, pos, fresh.cast());
            pos += 1;
        }
        if !fresh.is_null() {
            next += 1;
        }
        clear_object(&mut shown);
    }
}

unsafe extern "C" fn on_read_ready(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, data: *mut c_void) {
    let task: *mut gio::GTask = res.cast();
    if gio::g_task_propagate_boolean(task, null_mut()) == FALSE {
        return; // cancelled: a newer read, or exit
    }
    let c = &mut *(data as *mut GitChanges);
    let td = &mut *(gio::g_task_get_task_data(task) as *mut ReadTask);

    let mut counts = [0u32; GIT_CHANGE_GROUPS];
    let mut items: Vec<Item> = Vec::new();
    let read = td.changes.is_some();
    if let Some(changes) = td.changes.take() {
        for ch in &changes {
            counts[ch.group as usize] += 1;
        }
        let mut group: Item = null_mut();
        for ch in changes {
            if group.is_null() || item_data(group).group != ch.group {
                // the changes come group by group
                group = group_new(ch.group);
                items.push(group);
            }
            let file = item_new(ch); // the items take them over
            gio::g_list_store_append(item_data(group).children, file.cast());
            gobject::g_object_unref(file.cast());
        }
    }

    let func = on_selection_changed as unsafe extern "C" fn(_, _, _) as *mut c_void;
    handlers(c.selection.cast(), func, data, b'b');
    merge_groups(c, &items);
    restore_folding(c);
    handlers(c.selection.cast(), func, data, b'u');
    for item in items {
        gobject::g_object_unref(item.cast());
    }

    let files = counts[GIT_CHANGE_STAGED as usize] + counts[GIT_CHANGE_UNSTAGED as usize]
        + counts[GIT_CHANGE_UNTRACKED as usize];
    let cut = if td.more {
        let format = tr("Only the first %u files are listed.");
        gffi::g_strdup_printf(format.as_ptr(), GIT_CHANGES_MAX)
    } else {
        null_mut()
    };
    show_summary(c, if !read {
        tr_static("The changes of this work tree cannot be read.")
    } else if files == 0 {
        tr_static("Nothing to commit: the work tree is clean")
    } else {
        cut
    });
    gffi::g_free(cut.cast());
    if let Some(counted) = c.counted {
        counted(if td.total >= 0 { td.total as c_uint } else { files }, c.counted_data);
    }
    if let Some(b) = &c.commit_box {
        git_commit_box_set_staged(b, counts[GIT_CHANGE_STAGED as usize]);
    }

    let row = row_to_select(c);
    if row == INVALID {
        gffi::g_free(c.selected_path.cast());
        c.selected_path = null_mut();
        gtk::gtk_label_set_text(c.header_label.cast(), c"".as_ptr());
        show_detail_text(c, c"".as_ptr());
    } else if row == gtk::gtk_single_selection_get_selected(c.selection) {
        on_selection_changed(c.selection, null_mut(), data); // the same row: its patch read again
    } else {
        gtk::gtk_single_selection_set_selected(c.selection, row); // shows its patch
    }
}

// --- The count alone, while the view is hidden (for its button)

struct CountTask {
    root: *mut c_char,
    count: c_int,
}

unsafe extern "C" fn count_task_free(data: *mut c_void) {
    let td = Box::from_raw(data as *mut CountTask);
    gffi::g_free(td.root.cast());
}

unsafe extern "C" fn count_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                  cancellable: *mut gio::GCancellable) {
    let td = &mut *(data as *mut CountTask);
    td.count = count_changes(td.root, cancellable);
    if gio::g_task_return_error_if_cancelled(task) != FALSE {
        return;
    }
    gio::g_task_return_boolean(task, TRUE);
}

unsafe extern "C" fn on_count_ready(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, data: *mut c_void) {
    let task: *mut gio::GTask = res.cast();
    if gio::g_task_propagate_boolean(task, null_mut()) == FALSE {
        return; // cancelled: a newer count or read, or exit
    }
    let c = &*(data as *const GitChanges);
    let td = &*(gio::g_task_get_task_data(task) as *const CountTask);
    if let Some(counted) = c.counted {
        counted(if td.count >= 0 { td.count as c_uint } else { c_uint::MAX }, c.counted_data);
    }
}

unsafe fn start_count(c: &mut GitChanges) {
    cancel(&mut c.count_cancellable);
    c.count_cancellable = gio::g_cancellable_new();
    let td = Box::new(CountTask { root: gffi::g_strdup(c.root), count: 0 });
    let task = gio::g_task_new(null_mut(), c.count_cancellable, Some(on_count_ready), (c as *mut GitChanges).cast());
    gio::g_task_set_task_data(task, Box::into_raw(td).cast(), Some(count_task_free));
    gio::g_task_run_in_thread(task, Some(count_thread));
    gobject::g_object_unref(task.cast());
}

unsafe fn start_read(c: &mut GitChanges) {
    cancel_reads(c);
    c.stale = false;
    c.cancellable = gio::g_cancellable_new();
    let td = Box::new(ReadTask { root: gffi::g_strdup(c.root), changes: None, more: false, total: 0 });
    if gio::g_list_model_get_n_items(c.groups.cast()) == 0 {
        show_summary(c, tr_static("Reading the changes…"));
    }
    let task = gio::g_task_new(null_mut(), c.cancellable, Some(on_read_ready), (c as *mut GitChanges).cast());
    gio::g_task_set_task_data(task, Box::into_raw(td).cast(), Some(read_task_free));
    gio::g_task_run_in_thread(task, Some(read_thread));
    gobject::g_object_unref(task.cast());
}

/// Show the changes of the work tree at root (NULL: none); hidden, only
/// their count
///
/// # Safety
/// `c` is NULL or a view; `root` NULL or a C string.
pub unsafe extern "C" fn git_changes_set_root(c: *mut GitChanges, root: *const c_char) {
    if c.is_null() {
        return;
    }
    let c = &mut *c;
    if gffi::g_strcmp0(c.root, root) != 0 {
        cancel_reads(c);
        gffi::g_free(c.root.cast());
        c.root = gffi::g_strdup(root);
        gffi::g_free(c.selected_path.cast());
        c.selected_path = null_mut();
        gio::g_list_store_remove_all(c.groups);
        gtk::gtk_label_set_text(c.header_label.cast(), c"".as_ptr());
        show_detail_text(c, c"".as_ptr());
        if let Some(b) = &c.commit_box {
            git_commit_box_set_root(b, crate::glib::cstr(root));
            git_commit_box_set_staged(b, 0);
        }
    }
    if c.root.is_null() {
        return;
    }
    c.stale = gtk::gtk_widget_get_mapped(c.widget) == FALSE;
    if !c.stale {
        start_read(c);
    } else {
        start_count(c); // hidden: the count only, for the button
    }
}

/// The view comes on screen: the work tree may have changed anywhere below
/// the folder watched, read it again
unsafe extern "C" fn on_view_map(_widget: *mut Widget, data: *mut c_void) {
    let c = &mut *(data as *mut GitChanges);
    if !c.root.is_null() {
        start_read(c);
    }
}

/// Fold or unfold the group of row (unfold: 1, 0; -1: the other way)
unsafe fn fold(row: *mut gtk::GtkTreeListRow, unfold: c_int) {
    if row.is_null() || gtk::gtk_tree_list_row_is_expandable(row) == FALSE {
        return;
    }
    let expanded = if unfold < 0 { (gtk::gtk_tree_list_row_get_expanded(row) == FALSE) as Gboolean } else { unfold };
    gtk::gtk_tree_list_row_set_expanded(row, expanded);
}

/// Enter or a double click: on a file, preview it (the Preview tab in
/// front); on a group, fold or unfold it
unsafe extern "C" fn on_activate(_view: *mut gtk::GtkListView, position: c_uint, data: *mut c_void) {
    let c = &*(data as *const GitChanges);
    let row = row_at(c, position);
    let item = item_of(row);
    if item.is_null() {
        if !row.is_null() {
            gobject::g_object_unref(row.cast());
        }
        return;
    }
    let d = item_data(item);
    if d.change.is_null() {
        fold(row, -1);
    } else if (*d.change).status != b'D' && !c.root.is_null() {
        let app = &mut *c.app;
        gffi::g_free(app.preview_request_path.cast());
        app.preview_request_path = gffi::g_build_filename(c.root, (*d.change).path.as_ptr(), null::<c_char>());
        app.preview_request_line = -1;
        app_emit(app, APP_EVENT_PREVIEW_PATH);
        let app = &mut *c.app;
        gffi::g_free(app.preview_request_path.cast()); // not taken: nothing subscribed
        app.preview_request_path = null_mut();
    }
    gobject::g_object_unref(item.cast());
    gobject::g_object_unref(row.cast());
}

// --- Stage, unstage, discard, commit

/// The paths of item a write of op takes: the file (a rename: both of its
/// names, to unstage it), or every file of a group; only from the groups op
/// acts on (stage: unstaged and untracked; unstage: staged; discard:
/// unstaged)
unsafe fn add_paths(paths: &mut Vec<*mut c_char>, item: Item, op: c_int) {
    let d = item_data(item);
    let takes = if op == GIT_WRITE_STAGE {
        d.group != GIT_CHANGE_STAGED
    } else if op == GIT_WRITE_UNSTAGE {
        d.group == GIT_CHANGE_STAGED
    } else {
        d.group == GIT_CHANGE_UNSTAGED
    };
    if !takes {
        return;
    }
    if d.change.is_null() {
        let n = gio::g_list_model_get_n_items(d.children.cast());
        for i in 0..n {
            let file: Item = gio::g_list_model_get_item(d.children.cast(), i).cast();
            add_paths(paths, file, op);
            gobject::g_object_unref(file.cast());
        }
        return;
    }
    paths.push(gffi::g_strdup((*d.change).path.as_ptr()));
    if let Some(old) = &(*d.change).old_path {
        paths.push(gffi::g_strdup(old.as_ptr()));
    }
}

unsafe fn on_written(result: Result<Vec<u8>, gtk4::glib::Error>, c: *mut GitChanges) {
    if let Err(e) = &result {
        if e.matches(gtk4::gio::IOErrorEnum::Cancelled) {
            return; // the view may be gone
        }
    }
    let c = &mut *c;
    clear_object(&mut c.write_cancellable);
    match result {
        Err(e) => show_commit_error(c, Some(e.message())),
        Ok(_) => show_commit_error(c, None),
    }
    after_write(c);
}

/// Discard: the files lose their changes, so ask first (Cancel by default)
unsafe fn confirm_discard(c: &GitChanges, paths: &[*mut c_char]) -> bool {
    let root = gtk::gtk_widget_get_root(c.widget);
    let title = if paths.len() == 1 {
        let format = tr("Discard the changes of %s?");
        gffi::g_strdup_printf(format.as_ptr(), paths[0])
    } else {
        let n = paths.len() as c_uint;
        let format = ntr("Discard the changes of %u file?", "Discard the changes of %u files?", n as u64);
        gffi::g_strdup_printf(format.as_ptr(), n)
    };
    let window = if !root.is_null() && gobject::g_type_check_instance_is_a(root.cast(), gtk::gtk_window_get_type()) != FALSE
    {
        root.cast()
    } else {
        null_mut()
    };
    let dlg = app_dialog_new_empty(title, window);
    app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    app_dialog_add_button(dlg.cast(), tr_static("_Discard Changes"), APP_RESPONSE_OK);
    gffi::g_free(title.cast());
    let text = gtk::gtk_label_new(tr_static("The files go back to what is staged, or committed. This cannot be undone."));
    gtk::gtk_label_set_wrap(text.cast(), TRUE);
    gtk::gtk_label_set_xalign(text.cast(), 0.0);
    gtk::gtk_box_append(app_dialog_get_content_area(dlg.cast()).cast(), text);
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_CANCEL);
    let resp = app_dialog_run(dlg.cast(), app_dialog_get_widget_for_response(dlg.cast(), APP_RESPONSE_CANCEL));
    app_dialog_destroy(dlg.cast());
    resp == APP_RESPONSE_OK
}

unsafe fn free_paths(paths: Vec<*mut c_char>) {
    for p in paths {
        gffi::g_free(p.cast());
    }
}

/// Run op on the selected file or group
unsafe fn write_selected(c: &mut GitChanges, op: c_int) {
    if c.root.is_null() || !c.write_cancellable.is_null() {
        return; // one write at a time
    }
    let row: *mut gtk::GtkTreeListRow = gtk::gtk_single_selection_get_selected_item(c.selection).cast();
    let item = item_of(row);
    if item.is_null() {
        return;
    }
    let mut paths: Vec<*mut c_char> = Vec::new();
    add_paths(&mut paths, item, op);
    let untracked = item_data(item).group == GIT_CHANGE_UNTRACKED;
    gobject::g_object_unref(item.cast());
    if paths.is_empty() {
        show_commit_error_c(c, if op == GIT_WRITE_STAGE {
            tr_static("Already staged")
        } else if op == GIT_WRITE_UNSTAGE {
            tr_static("Not staged")
        } else if untracked {
            tr_static("Untracked files have no changes to discard: delete them instead")
        } else {
            tr_static("Only changes that are not staged are discarded: unstage them first")
        });
        return;
    }
    if op == GIT_WRITE_DISCARD && !confirm_discard(c, &paths) {
        free_paths(paths);
        return;
    }
    let list: Vec<Vec<u8>> = paths.iter().map(|&p| crate::glib::cstr(p).unwrap_or_default().to_vec()).collect();
    free_paths(paths);
    c.write_cancellable = gio::g_cancellable_new();
    let cancel: gtk4::gio::Cancellable = gtk4::glib::translate::from_glib_none(c.write_cancellable);
    let cp = c as *mut GitChanges;
    git_write_async(crate::glib::cstr(c.root).unwrap_or_default(), op, &list, None, Some(&cancel),
                    move |result| on_written(result, cp));
}

/// After a write: the changes read again, the explorer's badges, the
/// editors and the preview of a file discarded, and the owner told
unsafe fn after_write(c: &mut GitChanges) {
    if !c.root.is_null() {
        start_read(c);
    }
    app_emit(c.app, APP_EVENT_GIT_STATUS_CHANGED);
    app_emit(c.app, APP_EVENT_PREVIEW_STALE);
    if let Some(written) = c.written {
        written(c.written_data);
    }
}

unsafe fn on_committed(data: *mut c_void) {
    after_write(&mut *(data as *mut GitChanges));
}

unsafe fn on_commit_leave(data: *mut c_void) {
    gtk::gtk_widget_grab_focus((*(data as *const GitChanges)).list);
}

/// git_commit_box_show_error() of the commit box of c
fn show_commit_error(c: &GitChanges, text: Option<&str>) {
    if let Some(b) = &c.commit_box {
        git_commit_box_show_error(b, text);
    }
}

/// show_commit_error() of a C string
unsafe fn show_commit_error_c(c: &GitChanges, text: *const c_char) {
    let text = crate::glib::cstr(text).map(String::from_utf8_lossy);
    show_commit_error(c, text.as_deref());
}

/// The context menu of a row
unsafe extern "C" fn on_menu_item(button: *mut gtk::GtkButton, data: *mut c_void) {
    let popover: *mut gobject::GObject = data.cast();
    let c = &mut *(gobject::g_object_get_data(popover, c"changes".as_ptr()) as *mut GitChanges);
    let op = gobject::g_object_get_data(button.cast(), c"op".as_ptr()) as isize as c_int;
    gtk::gtk_popover_popdown(data.cast());
    if op == GIT_WRITE_COMMIT {
        if let Some(b) = &c.commit_box {
            git_commit_box_focus(b);
        }
    } else {
        write_selected(c, op);
    }
}

unsafe fn menu_item(bx: *mut Widget, popover: *mut Widget, text: *const c_char, hint: &CStr, op: c_int,
                    sensitive: bool) {
    let btn = gtk::gtk_button_new();
    gtk::gtk_button_set_has_frame(btn.cast(), FALSE);
    let row = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 24);
    let label = gtk::gtk_label_new(text);
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_widget_set_hexpand(label, TRUE);
    gtk::gtk_box_append(row.cast(), label);
    let key = gtk::gtk_label_new(hint.as_ptr());
    gtk::gtk_widget_add_css_class(key, c"dim-label".as_ptr());
    gtk::gtk_box_append(row.cast(), key);
    gtk::gtk_button_set_child(btn.cast(), row);
    gtk::gtk_widget_set_sensitive(btn, sensitive as Gboolean);
    gobject::g_object_set_data(btn.cast(), c"op".as_ptr(), op as isize as *mut c_void);
    connect(btn.cast(), c"clicked", on_menu_item as unsafe extern "C" fn(_, _), popover.cast());
    gtk::gtk_box_append(bx.cast(), btn);
}

unsafe extern "C" fn unparent_idle(data: *mut c_void) -> Gboolean {
    gtk::gtk_widget_unparent(data.cast());
    gobject::g_object_unref(data.cast());
    gffi::G_SOURCE_REMOVE
}

unsafe extern "C" fn on_popover_closed(popover: *mut gtk::GtkPopover, _data: *mut c_void) {
    gffi::g_idle_add(Some(unparent_idle), gobject::g_object_ref(popover.cast()).cast());
}

/// A right click on a row: select it, then its menu
unsafe extern "C" fn on_row_menu(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, x: f64, y: f64,
                                 data: *mut c_void) {
    let c = &*(data as *const GitChanges);
    let bx = gtk::gtk_event_controller_get_widget(gesture.cast());
    let li: *mut gtk::GtkListItem = gobject::g_object_get_data(bx.cast(), c"list-item".as_ptr()).cast();
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    if li.is_null() || gtk::gtk_list_item_get_item(li).is_null() {
        return;
    }
    gtk::gtk_single_selection_set_selected(c.selection, gtk::gtk_list_item_get_position(li));
    gtk::gtk_widget_grab_focus(c.list);
    let item = item_of(gtk::gtk_list_item_get_item(li).cast());
    if item.is_null() {
        return;
    }
    let group = item_data(item).group;
    gobject::g_object_unref(item.cast());

    let point = graphene::graphene_point_t { x: x as f32, y: y as f32 };
    let mut at = graphene::graphene_point_t { x: 0.0, y: 0.0 };
    if gtk::gtk_widget_compute_point(bx, c.list, &point, &mut at) == FALSE {
        at = graphene::graphene_point_t { x: 0.0, y: 0.0 };
    }
    let popover = gtk::gtk_popover_new();
    gtk::gtk_widget_set_parent(popover, c.list);
    gtk::gtk_popover_set_has_arrow(popover.cast(), FALSE);
    gtk::gtk_popover_set_position(popover.cast(), gtk::GTK_POS_BOTTOM);
    let rect = gdk::GdkRectangle { x: at.x as c_int, y: at.y as c_int, width: 1, height: 1 };
    gtk::gtk_popover_set_pointing_to(popover.cast(), &rect);
    gtk::gtk_widget_set_halign(popover, gtk::GTK_ALIGN_START);
    gobject::g_object_set_data(popover.cast(), c"changes".as_ptr(), data);
    let menu = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    menu_item(menu, popover, tr_static("Stage"), c"s", GIT_WRITE_STAGE, group != GIT_CHANGE_STAGED);
    menu_item(menu, popover, tr_static("Unstage"), c"u", GIT_WRITE_UNSTAGE, group == GIT_CHANGE_STAGED);
    menu_item(menu, popover, tr_static("Discard Changes…"), c"d", GIT_WRITE_DISCARD, group == GIT_CHANGE_UNSTAGED);
    menu_item(menu, popover, tr_static("Commit…"), c"c", GIT_WRITE_COMMIT, true);
    gtk::gtk_popover_set_child(popover.cast(), menu);
    connect(popover.cast(), c"closed", on_popover_closed as unsafe extern "C" fn(_, _), null_mut());
    gtk::gtk_popover_popup(popover.cast());
}

/// Told after each stage, unstage, discard or commit
///
/// # Safety
/// `c` is NULL or a view.
pub unsafe extern "C" fn git_changes_set_written(c: *mut GitChanges, written: GitChangesWrittenFunc,
                                                 data: *mut c_void) {
    if c.is_null() {
        return;
    }
    (*c).written = written;
    (*c).written_data = data;
}

/// Left folds the group (on a file: goes to its group), Right unfolds it;
/// h / l in Vim mode, C-b / C-f in Emacs mode. After the navigation keys
/// (focus_route_attach_list()), which leave these to the list.
unsafe extern "C" fn on_list_key(_ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                 state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let c = &mut *(data as *mut GitChanges);
    let mods = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SHIFT_MASK);
    if mods == 0 {
        match keyval as c_int {
            gdk::GDK_KEY_s => {
                write_selected(c, GIT_WRITE_STAGE);
                return TRUE;
            }
            gdk::GDK_KEY_u => {
                write_selected(c, GIT_WRITE_UNSTAGE);
                return TRUE;
            }
            gdk::GDK_KEY_d | gdk::GDK_KEY_Delete | gdk::GDK_KEY_KP_Delete => {
                write_selected(c, GIT_WRITE_DISCARD);
                return TRUE;
            }
            gdk::GDK_KEY_c => {
                if let Some(b) = &c.commit_box {
                    git_commit_box_focus(b);
                }
                return TRUE;
            }
            _ => {}
        }
    }
    let mut dir = 0; // -1: fold, 1: unfold
    if mods == 0 && (keyval == gdk::GDK_KEY_Left as c_uint || keyval == gdk::GDK_KEY_KP_Left as c_uint) {
        dir = -1;
    }
    if mods == 0 && (keyval == gdk::GDK_KEY_Right as c_uint || keyval == gdk::GDK_KEY_KP_Right as c_uint) {
        dir = 1;
    }
    match app_nav_style(c.app) {
        NAV_STYLE_VIM => {
            if mods == 0 && keyval == gdk::GDK_KEY_h as c_uint {
                dir = -1;
            }
            if mods == 0 && keyval == gdk::GDK_KEY_l as c_uint {
                dir = 1;
            }
        }
        NAV_STYLE_EMACS => {
            if mods == gdk::GDK_CONTROL_MASK && gdk::gdk_keyval_to_lower(keyval) == gdk::GDK_KEY_b as c_uint {
                dir = -1;
            }
            if mods == gdk::GDK_CONTROL_MASK && gdk::gdk_keyval_to_lower(keyval) == gdk::GDK_KEY_f as c_uint {
                dir = 1;
            }
        }
        _ => {}
    }
    if dir == 0 {
        return FALSE;
    }
    let row: *mut gtk::GtkTreeListRow = gtk::gtk_single_selection_get_selected_item(c.selection).cast();
    if row.is_null() {
        return TRUE;
    }
    if gtk::gtk_tree_list_row_is_expandable(row) != FALSE {
        fold(row, (dir > 0) as c_int);
    } else if dir < 0 {
        let parent = gtk::gtk_tree_list_row_get_parent(row); // the file's group
        if !parent.is_null() {
            gtk::gtk_single_selection_set_selected(c.selection, gtk::gtk_tree_list_row_get_position(parent));
            gobject::g_object_unref(parent.cast());
        }
    }
    TRUE
}

/// A click on a group row folds or unfolds it (the press is the row's: a
/// double click does not fold it back)
unsafe extern "C" fn on_group_pressed(gesture: *mut gtk::GtkGestureClick, n_press: c_int, _x: f64, _y: f64,
                                      _data: *mut c_void) {
    let bx = gtk::gtk_event_controller_get_widget(gesture.cast());
    let li: *mut gtk::GtkListItem = gobject::g_object_get_data(bx.cast(), c"list-item".as_ptr()).cast();
    let row: *mut gtk::GtkTreeListRow = if li.is_null() { null_mut() } else { gtk::gtk_list_item_get_item(li).cast() };
    if row.is_null() || gtk::gtk_tree_list_row_is_expandable(row) == FALSE {
        return; // a file: the list selects it
    }
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    if n_press == 1 {
        fold(row, -1);
    }
}

// --- Rows: status letter, file name, its folder, lines added / removed

unsafe fn row_label(bx: *mut Widget, css_class: Option<&CStr>) -> *mut Widget {
    let label = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    if let Some(css_class) = css_class {
        gtk::gtk_widget_add_css_class(label, css_class.as_ptr());
    }
    gtk::gtk_box_append(bx.cast(), label);
    label
}

unsafe extern "C" fn on_row_setup(_factory: *mut gtk::GtkSignalListItemFactory, li: *mut gtk::GtkListItem,
                                  data: *mut c_void) {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    gtk::gtk_widget_set_hexpand(bx, TRUE); // the whole row takes the click, even a group's (no folder label)
    gobject::g_object_set_data(bx.cast(), c"list-item".as_ptr(), li.cast());
    let click = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(click.cast(), gdk::GDK_BUTTON_PRIMARY as c_uint);
    // Before the row's own click, which would only select the group
    gtk::gtk_event_controller_set_propagation_phase(click.cast(), gtk::GTK_PHASE_CAPTURE);
    connect(click.cast(), c"pressed", on_group_pressed as unsafe extern "C" fn(_, _, _, _, _), null_mut());
    gtk::gtk_widget_add_controller(bx, click.cast());
    let menu = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(menu.cast(), gdk::GDK_BUTTON_SECONDARY as c_uint);
    connect(menu.cast(), c"pressed", on_row_menu as unsafe extern "C" fn(_, _, _, _, _), data);
    gtk::gtk_widget_add_controller(bx, menu.cast());
    let status = row_label(bx, Some(c"git-status"));
    gtk::gtk_label_set_width_chars(status.cast(), 1);
    let name = row_label(bx, None);
    gtk::gtk_label_set_ellipsize(name.cast(), pango::PANGO_ELLIPSIZE_END);
    let dir = row_label(bx, Some(c"git-dir"));
    gtk::gtk_label_set_ellipsize(dir.cast(), pango::PANGO_ELLIPSIZE_START);
    gtk::gtk_widget_set_hexpand(dir, TRUE);
    row_label(bx, Some(c"git-added"));
    row_label(bx, Some(c"git-removed"));
    let expander = gtk::gtk_tree_expander_new();
    gtk::gtk_widget_set_hexpand(expander, TRUE);
    gtk::gtk_tree_expander_set_indent_for_icon(expander.cast(), TRUE);
    gtk::gtk_tree_expander_set_child(expander.cast(), bx);
    gtk::gtk_list_item_set_child(li, expander);
}

const STATUS_CLASSES: [&CStr; 5] = [c"git-st-modified", c"git-st-added", c"git-st-deleted", c"git-st-renamed",
                                    c"git-st-conflict"];

fn status_class(status: u8) -> &'static CStr {
    match status {
        b'A' | b'U' => c"git-st-added",
        b'D' => c"git-st-deleted",
        b'R' => c"git-st-renamed",
        b'!' => c"git-st-conflict",
        _ => c"git-st-modified",
    }
}

/// The title of a group row and how many files it holds
unsafe fn show_group_title(name: *mut Widget, group: Item) {
    let d = item_data(group);
    let text = gffi::g_strdup_printf(c"%s (%u)".as_ptr(), git_change_group_title(d.group).as_ptr(),
                                     gio::g_list_model_get_n_items(d.children.cast()));
    gtk::gtk_label_set_text(name.cast(), text);
    gffi::g_free(text.cast());
}

unsafe extern "C" fn on_group_files_changed(_files: *mut gio::GListModel, _pos: c_uint, _removed: c_uint,
                                            _added: c_uint, data: *mut c_void) {
    let name: *mut Widget = data.cast();
    let group: Item = gobject::g_object_get_data(name.cast(), c"git-group".as_ptr()).cast();
    if !group.is_null() {
        show_group_title(name, group);
    }
}

/// The name label of a row shows group (NULL: a file row) and follows its
/// count: a new read changes the files of a group in place
unsafe fn watch_group_files(name: *mut Widget, group: Item) {
    let old: Item = gobject::g_object_get_data(name.cast(), c"git-group".as_ptr()).cast();
    if !old.is_null() {
        let func = on_group_files_changed as unsafe extern "C" fn(_, _, _, _, _) as *mut c_void;
        handlers(item_data(old).children.cast(), func, name.cast(), b'd');
    }
    if group.is_null() {
        gobject::g_object_set_data_full(name.cast(), c"git-group".as_ptr(), null_mut(), None);
        return;
    }
    gobject::g_object_set_data_full(name.cast(), c"git-group".as_ptr(), gobject::g_object_ref(group.cast()).cast(),
                                    Some(unref));
    connect(item_data(group).children.cast(), c"items-changed",
            on_group_files_changed as unsafe extern "C" fn(_, _, _, _, _), name.cast());
    show_group_title(name, group);
}

/// A group folded or unfolded (arrow, click, keys): kept for the next reads
unsafe extern "C" fn on_row_expanded(row: *mut gtk::GtkTreeListRow, _pspec: *mut c_void, data: *mut c_void) {
    let c = &mut *(data as *mut GitChanges);
    let item = item_of(row);
    if !item.is_null() {
        let d = item_data(item);
        if d.change.is_null() {
            c.unfolded[d.group as usize] = gtk::gtk_tree_list_row_get_expanded(row) != FALSE;
        }
        gobject::g_object_unref(item.cast());
    }
}

unsafe extern "C" fn on_row_bind(_factory: *mut gtk::GtkSignalListItemFactory, li: *mut gtk::GtkListItem,
                                 data: *mut c_void) {
    let row: *mut gtk::GtkTreeListRow = gtk::gtk_list_item_get_item(li).cast();
    let expander = gtk::gtk_list_item_get_child(li);
    gtk::gtk_tree_expander_set_list_row(expander.cast(), row);
    let item = item_of(row);
    let status = gtk::gtk_widget_get_first_child(gtk::gtk_tree_expander_get_child(expander.cast()));
    let name = gtk::gtk_widget_get_next_sibling(status);
    let dir = gtk::gtk_widget_get_next_sibling(name);
    let added = gtk::gtk_widget_get_next_sibling(dir);
    let removed = gtk::gtk_widget_get_next_sibling(added);
    for class in STATUS_CLASSES {
        gtk::gtk_widget_remove_css_class(status, class.as_ptr());
    }
    gobject::g_object_unref(item.cast()); // the row keeps it

    let ch = item_data(item).change;
    let file = !ch.is_null();
    gtk::gtk_widget_set_visible(status, file as Gboolean);
    gtk::gtk_widget_set_visible(added, file as Gboolean);
    gtk::gtk_widget_set_visible(removed, file as Gboolean);
    gtk::gtk_widget_set_visible(dir, file as Gboolean);
    if !file {
        // A group: its title and how many files, folded or unfolded
        gtk::gtk_widget_add_css_class(name, c"git-group".as_ptr());
        gtk::gtk_widget_set_tooltip_text(name, tr_static("Click or Enter: fold or unfold"));
        watch_group_files(name, item);
        connect(row.cast(), c"notify::expanded", on_row_expanded as unsafe extern "C" fn(_, _, _), data);
        return;
    }
    let ch = &*ch;
    gtk::gtk_widget_remove_css_class(name, c"git-group".as_ptr());
    watch_group_files(name, null_mut());
    gtk::gtk_widget_set_tooltip_text(name, ch.path.as_ptr());
    let letter = [ch.status as c_char, 0];
    gtk::gtk_label_set_text(status.cast(), letter.as_ptr());
    gtk::gtk_widget_add_css_class(status, status_class(ch.status).as_ptr());
    let base = gffi::g_path_get_basename(ch.path.as_ptr());
    gtk::gtk_label_set_text(name.cast(), base);
    gffi::g_free(base.cast());
    let folder = gffi::g_path_get_dirname(ch.path.as_ptr());
    let where_ = if ch.old_path.is_some() {
        // TRANSLATORS: after the name of a renamed file in the Changes view
        let format = tr("renamed from %s");
        gffi::g_strdup_printf(format.as_ptr(), opt_ptr(&ch.old_path))
    } else if gffi::g_strcmp0(folder, c".".as_ptr()) == 0 {
        gffi::g_strdup(c"".as_ptr())
    } else {
        gffi::g_strdup(folder)
    };
    gtk::gtk_label_set_text(dir.cast(), where_);
    gffi::g_free(where_.cast());
    gffi::g_free(folder.cast());
    if ch.added < 0 {
        gtk::gtk_label_set_text(added.cast(), tr_static("binary"));
        gtk::gtk_widget_set_visible(removed, FALSE);
        return;
    }
    let plus = gffi::g_strdup_printf(c"+%d".as_ptr(), ch.added);
    let minus = gffi::g_strdup_printf(c"−%d".as_ptr(), ch.removed);
    gtk::gtk_label_set_text(added.cast(), plus);
    gtk::gtk_label_set_text(removed.cast(), minus);
    gffi::g_free(plus.cast());
    gffi::g_free(minus.cast());
}

unsafe extern "C" fn on_row_unbind(_factory: *mut gtk::GtkSignalListItemFactory, li: *mut gtk::GtkListItem,
                                   data: *mut c_void) {
    let row = gtk::gtk_list_item_get_item(li);
    if !row.is_null() {
        let func = on_row_expanded as unsafe extern "C" fn(_, _, _) as *mut c_void;
        handlers(row.cast(), func, data, b'd');
    }
    let expander = gtk::gtk_list_item_get_child(li);
    let status = gtk::gtk_widget_get_first_child(gtk::gtk_tree_expander_get_child(expander.cast()));
    watch_group_files(gtk::gtk_widget_get_next_sibling(status), null_mut());
    gtk::gtk_tree_expander_set_list_row(expander.cast(), null_mut());
}

/// Cancel the reads running (at exit)
///
/// # Safety
/// `c` is NULL or a view.
pub unsafe extern "C" fn git_changes_cancel(c: *mut GitChanges) {
    if !c.is_null() {
        cancel_reads(&mut *c);
    }
}

/// With the view's widget
unsafe extern "C" fn git_changes_free(data: *mut c_void) {
    let mut c = Box::from_raw(data as *mut GitChanges);
    cancel_reads(&mut c);
    cancel(&mut c.write_cancellable);
    clear_object(&mut c.groups);
    clear_object(&mut c.detail_buf);
    gffi::g_free(c.root.cast());
    gffi::g_free(c.selected_path.cast());
    gffi::g_free(c.shown_patch.cast());
}

/// A new view; counted is told how many files changed after each read (or
/// count, while hidden); freed with its widget
///
/// # Safety
/// `app` is the application's data.
pub unsafe extern "C" fn git_changes_new(app: *mut AppData, counted: GitChangesCountFunc, data: *mut c_void)
                                         -> *mut GitChanges {
    ensure_css();
    let c = Box::into_raw(Box::new(GitChanges {
        app, widget: null_mut(), groups: null_mut(), tree: null_mut(), selection: null_mut(),
        unfolded: [true; GIT_CHANGE_GROUPS], summary_label: null_mut(), header_label: null_mut(),
        detail_buf: null_mut(), shown_patch: null_mut(), root: null_mut(), selected_path: null_mut(),
        selected_group: GIT_CHANGE_STAGED, cancellable: null_mut(), patch_cancellable: null_mut(),
        count_cancellable: null_mut(), stale: false, counted, counted_data: data, list: null_mut(),
        commit_box: None, write_cancellable: null_mut(), written: None, written_data: null_mut(),
    }));
    let cp: *mut c_void = c.cast();
    let c = &mut *c;

    c.groups = gio::g_list_store_new(item_type());
    c.tree = gtk::gtk_tree_list_model_new(gobject::g_object_ref(c.groups.cast()).cast(), FALSE, FALSE,
                                          Some(children_of), null_mut(), None);
    c.selection = gtk::gtk_single_selection_new(c.tree.cast());
    gtk::gtk_single_selection_set_autoselect(c.selection, FALSE);
    gtk::gtk_single_selection_set_can_unselect(c.selection, TRUE);
    connect(c.selection.cast(), c"notify::selected-item", on_selection_changed as unsafe extern "C" fn(_, _, _), cp);

    let factory = gtk::gtk_signal_list_item_factory_new();
    connect(factory.cast(), c"setup", on_row_setup as unsafe extern "C" fn(_, _, _), cp);
    connect(factory.cast(), c"bind", on_row_bind as unsafe extern "C" fn(_, _, _), cp);
    connect(factory.cast(), c"unbind", on_row_unbind as unsafe extern "C" fn(_, _, _), cp);
    let list = gtk::gtk_list_view_new(c.selection.cast(), factory);
    let keys = gtk::gtk_event_controller_key_new();
    connect(keys.cast(), c"key-pressed", on_list_key as unsafe extern "C" fn(_, _, _, _, _) -> _, cp);
    gtk::gtk_widget_add_controller(list, keys);
    gtk::gtk_widget_set_name(list, c"git-changes".as_ptr());
    gtk::gtk_widget_set_tooltip_text(list, tr_static("Enter: preview the file, fold or unfold the group; s: stage, u: unstage, d: discard changes, c: commit"));
    c.list = list;
    connect(list.cast(), c"activate", on_activate as unsafe extern "C" fn(_, _, _), cp);
    focus_route_attach_list(app, list, c.selection);

    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_widget_set_vexpand(scroll, TRUE);
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), list);
    gtk::gtk_widget_set_size_request(scroll, -1, 120);

    c.summary_label = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(c.summary_label.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(c.summary_label.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_add_css_class(c.summary_label, c"cell-muted".as_ptr());
    gtk::gtk_widget_set_margin_start(c.summary_label, 12);
    gtk::gtk_widget_set_margin_top(c.summary_label, 6);
    gtk::gtk_widget_set_margin_bottom(c.summary_label, 6);
    gtk::gtk_widget_set_visible(c.summary_label, FALSE);

    // SAFETY (the callbacks): the box lives in c, so c outlives it
    let commit_box = git_commit_box_new(move |_short_id| unsafe { on_committed(cp) }, move || unsafe { on_commit_leave(cp) });
    let list_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_box_append(list_box.cast(), c.summary_label);
    gtk::gtk_box_append(list_box.cast(), scroll);
    gtk::gtk_box_append(list_box.cast(), gtk4::glib::prelude::ObjectType::as_ptr(&git_commit_box_widget(&commit_box)));
    c.commit_box = Some(commit_box);

    // Below: the file and its patch
    let header_bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_set_name(header_bar, c"git-header-bar".as_ptr());
    c.header_label = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(c.header_label.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(c.header_label.cast(), pango::PANGO_ELLIPSIZE_MIDDLE);
    gtk::gtk_widget_set_hexpand(c.header_label, TRUE);
    gtk::gtk_box_append(header_bar.cast(), c.header_label);

    c.detail_buf = gtk::gtk_text_buffer_new(null_mut());
    let detail_view = gtk::gtk_text_view_new_with_buffer(c.detail_buf);
    gtk::gtk_text_view_set_editable(detail_view.cast(), FALSE);
    gtk::gtk_text_view_set_cursor_visible(detail_view.cast(), FALSE);
    set_view_text_padding(detail_view);
    set_view_monospace(detail_view, TRUE);
    apply_viewer_background(detail_view);
    let detail_scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_widget_set_vexpand(detail_scroll, TRUE);
    gtk::gtk_scrolled_window_set_policy(detail_scroll.cast(), gtk::GTK_POLICY_AUTOMATIC, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_child(detail_scroll.cast(), detail_view);

    let detail_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_box_append(detail_box.cast(), header_bar);
    gtk::gtk_box_append(detail_box.cast(), detail_scroll);

    let paned = gtk::gtk_paned_new(gtk::GTK_ORIENTATION_VERTICAL);
    paned_use_thin_handle(paned);
    gtk::gtk_widget_set_hexpand(paned, TRUE);
    gtk::gtk_widget_set_vexpand(paned, TRUE);
    gtk::gtk_paned_set_start_child(paned.cast(), list_box);
    gtk::gtk_paned_set_shrink_start_child(paned.cast(), FALSE);
    gtk::gtk_paned_set_end_child(paned.cast(), detail_box);
    gtk::gtk_paned_set_shrink_end_child(paned.cast(), FALSE);
    gtk::gtk_paned_set_position(paned.cast(), 220);

    c.widget = paned;
    gobject::g_object_set_data_full(paned.cast(), GIT_CHANGES_KEY.as_ptr(), cp, Some(git_changes_free));
    connect(paned.cast(), c"map", on_view_map as unsafe extern "C" fn(_, _), cp);
    c
}

/// # Safety
/// `c` is NULL or a view.
pub unsafe extern "C" fn git_changes_widget(c: *mut GitChanges) -> *mut Widget {
    if c.is_null() {
        null_mut()
    } else {
        (*c).widget
    }
}
