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
//! Written with gtk4-rs; the rows are `glib::BoxedAnyObject`s of `Item`.

use crate::core::app_events::app_emit;
use crate::core::app_events::{APP_EVENT_GIT_STATUS_CHANGED, APP_EVENT_PREVIEW_PATH, APP_EVENT_PREVIEW_STALE};
use crate::core::app_types::AppData;
use crate::core::vfs::vfs_is_remote;
use crate::gettext::{ntr, tr};
use crate::git::git_commit_box::{git_commit_box_focus, git_commit_box_new, git_commit_box_set_root,
                                 git_commit_box_set_staged, git_commit_box_show_error, git_commit_box_widget,
                                 GitCommitBox};
use crate::git::git_changes_rows::{clear_status, ensure_css, fold, row_labels, row_setup, show_file_row,
                                   show_group_row, show_group_title};
use crate::git::git_diff_text::{git_diff_text_cut, git_diff_text_show, GIT_DIFF_MAX_LINES};
use crate::git::git_stage::git_write_async;
use crate::git::git_stage::{GIT_WRITE_COMMIT, GIT_WRITE_DISCARD, GIT_WRITE_STAGE, GIT_WRITE_UNSTAGE};
use crate::git::git_worktree::{git_change_group_title, git_change_patch, git_count_changes, git_read_changes,
                               GitChange};
use crate::git::git_worktree::{GIT_CHANGE_GROUPS, GIT_CHANGE_STAGED, GIT_CHANGE_UNSTAGED, GIT_CHANGE_UNTRACKED};
use crate::git::git_worktree_remote::{git_remote_change_patch, git_remote_count_changes, git_remote_read_changes};
use crate::glib::{printf, printf_strs, Arg};
use crate::theme::text_style::{view_monospace, view_text_padding, viewer_background};
use crate::widgets::dialog::AppDialog;
use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK};
use crate::widgets::focus_route::focus_route_attach_list;
use crate::widgets::panels::{app_nav_style, paned_use_thin_handle, NAV_STYLE_EMACS, NAV_STYLE_VIM};
use gtk4::glib::translate::ToGlibPtr;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib, graphene, pango};
use std::cell::{Ref, RefCell};
use std::rc::{Rc, Weak};

/// Files listed at most: a huge untracked folder is not read file by file
const GIT_CHANGES_MAX: u32 = 2000;
const INVALID: u32 = gtk4::INVALID_LIST_POSITION;

/// One row of the list: a group (its files below) or a changed file
enum Item {
    Group { group: i32, children: gio::ListStore },
    File(GitChange),
}

impl Item {
    fn group(&self) -> i32 {
        match self {
            Item::Group { group, .. } => *group,
            Item::File(ch) => ch.group,
        }
    }
}

fn item_ref(b: &glib::BoxedAnyObject) -> Ref<'_, Item> {
    b.borrow::<Item>()
}

/// The item of a GtkTreeListRow
fn item_of(row: Option<glib::Object>) -> Option<glib::BoxedAnyObject> {
    row.and_downcast::<gtk4::TreeListRow>()?.item().and_downcast::<glib::BoxedAnyObject>()
}

fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn group_title(group: i32) -> String {
    git_change_group_title(group).to_string_lossy().into_owned()
}

fn emit(app: *mut AppData, event: i32) {
    // SAFETY: the application's data (step 6)
    unsafe { app_emit(app, event) };
}

fn nav_style(app: *mut AppData) -> i32 {
    // SAFETY: the application (step 6)
    unsafe { app_nav_style(app) }
}

fn read_changes(root: &[u8], max: u32, cancel: &gio::Cancellable) -> Option<(Vec<GitChange>, bool)> {
    if vfs_is_remote(root) {
        git_remote_read_changes(root, max, Some(cancel))
    } else {
        git_read_changes(root, max, Some(cancel))
    }
}

fn count_changes(root: &[u8], cancel: &gio::Cancellable) -> i32 {
    if vfs_is_remote(root) {
        git_remote_count_changes(root, Some(cancel))
    } else {
        git_count_changes(root, Some(cancel))
    }
}

fn change_patch(root: &[u8], path: &[u8], group: i32) -> Option<Vec<u8>> {
    if vfs_is_remote(root) {
        git_remote_change_patch(root, path, group)
    } else {
        git_change_patch(root, path, group)
    }
}

/// What changes while the view lives
struct State {
    /// each group's state, kept across reads
    unfolded: [bool; GIT_CHANGE_GROUPS],
    /// the patch in detail_buf, None: another text (a new read that finds
    /// the same patch leaves the view as it is)
    shown_patch: Option<Vec<u8>>,
    /// work tree shown
    root: Option<Vec<u8>>,
    /// file selected (kept across reads)
    selected_path: Option<Vec<u8>>,
    selected_group: i32,
    /// the read of the changes
    cancellable: Option<gio::Cancellable>,
    /// the patch of the selected file
    patch_cancellable: Option<gio::Cancellable>,
    /// the count of the changes while hidden
    count_cancellable: Option<gio::Cancellable>,
    /// a stage, unstage or discard on its way
    write_cancellable: Option<gio::Cancellable>,
}

struct Inner {
    app: *mut AppData,
    /// the view
    widget: gtk4::Paned,
    /// rows of each group holding files, their files below
    groups: gio::ListStore,
    /// the groups and, unfolded, their files
    tree: gtk4::TreeListModel,
    /// over tree (GtkTreeListRow items)
    selection: gtk4::SingleSelection,
    selection_handler: RefCell<Option<glib::SignalHandlerId>>,
    /// above the list when it has something to say: reading, clean,
    /// unreadable, cut
    summary_label: gtk4::Label,
    /// the file whose patch is shown
    header_label: gtk4::Label,
    /// its patch
    detail_buf: gtk4::TextBuffer,
    list: gtk4::ListView,
    /// above the list
    commit_box: GitCommitBox,
    /// told how many files changed after each read (u32::MAX: unknown)
    counted: Box<dyn Fn(u32)>,
    /// told after a stage, unstage, discard or commit
    written: RefCell<Option<Rc<dyn Fn()>>>,
    /// the notify::expanded handlers of the group rows bound
    expanded_handlers: RefCell<Vec<(glib::WeakRef<gtk4::TreeListRow>, glib::SignalHandlerId)>>,
    /// the name labels of the group rows bound, following their files
    group_watches: RefCell<Vec<(glib::WeakRef<gtk4::Label>, gio::ListStore, glib::SignalHandlerId)>>,
    state: RefCell<State>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.cancel_reads();
        if let Some(c) = self.state.get_mut().write_cancellable.take() {
            c.cancel();
        }
    }
}

/// The Changes view (a handle: clones share it)
#[derive(Clone)]
pub struct GitChanges(Rc<Inner>);

fn cancel(c: Option<gio::Cancellable>) {
    if let Some(c) = c {
        c.cancel();
    }
}

impl Inner {
    fn cancel_patch(&self) {
        let c = self.state.borrow_mut().patch_cancellable.take();
        cancel(c);
    }

    fn cancel_reads(&self) {
        let (p, n, r) = {
            let mut st = self.state.borrow_mut();
            (st.patch_cancellable.take(), st.count_cancellable.take(), st.cancellable.take())
        };
        cancel(p);
        cancel(n);
        cancel(r);
    }

    fn block_selection(&self, block: bool) {
        if let Some(id) = &*self.selection_handler.borrow() {
            if block {
                self.selection.block_signal(id);
            } else {
                self.selection.unblock_signal(id);
            }
        }
    }

    /// Below the list, a text that is not a patch
    fn show_detail_text(&self, text: &str) {
        self.state.borrow_mut().shown_patch = None;
        self.detail_buf.set_text(text);
    }

    /// Above the list, only when the list does not say it (its group rows
    /// count the files): nothing to commit, the files left out; None hides
    /// the line
    fn show_summary(&self, text: Option<&str>) {
        self.summary_label.set_text(text.unwrap_or(""));
        self.summary_label.set_visible(text.is_some());
    }

    /// git_commit_box_show_error() of the commit box
    fn show_commit_error(&self, text: Option<&str>) {
        git_commit_box_show_error(&self.commit_box, text);
    }

    /// The row to select after a read: the file selected before if still
    /// shown, else the first file shown, else the first group
    fn row_to_select(&self) -> u32 {
        let (sel_path, sel_group) = {
            let st = self.state.borrow();
            (st.selected_path.clone(), st.selected_group)
        };
        let n = self.selection.n_items();
        let mut first_file = INVALID;
        for i in 0..n {
            let Some(b) = item_of(self.selection.item(i)) else { continue };
            let (file, same) = match &*item_ref(&b) {
                Item::File(ch) => (true, ch.group == sel_group && sel_path.as_deref() == Some(ch.path.to_bytes())),
                Item::Group { .. } => (false, false),
            };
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
    fn restore_folding(&self) {
        let unfolded = self.state.borrow().unfolded;
        for i in 0..self.groups.n_items() {
            let Some(row) = self.tree.child_row(i) else { continue };
            if let Some(b) = row.item().and_downcast::<glib::BoxedAnyObject>() {
                let group = item_ref(&b).group();
                row.set_expanded(unfolded[group as usize]);
            }
        }
    }

    /// The groups become items (fresh groups, in group order): a group
    /// already shown keeps its row, folded or unfolded, and only its changed
    /// files are replaced, so a new read does not fold the list nor move it
    fn merge_groups(&self, items: &[glib::BoxedAnyObject]) {
        let mut pos = 0; // in groups
        let mut next = 0; // in items
        for g in 0..GIT_CHANGE_GROUPS as i32 {
            let fresh = items.get(next).filter(|f| item_ref(f).group() == g);
            let shown = self.groups.item(pos).and_downcast::<glib::BoxedAnyObject>()
                .filter(|s| item_ref(s).group() == g);
            match (&shown, fresh) {
                (Some(shown), Some(fresh)) => {
                    merge_files(shown, fresh);
                    pos += 1;
                }
                (Some(_), None) => self.groups.remove(pos),
                (None, Some(fresh)) => {
                    self.groups.insert(pos, fresh);
                    pos += 1;
                }
                (None, None) => {}
            }
            if fresh.is_some() {
                next += 1;
            }
        }
    }
}

fn children_of(b: &glib::BoxedAnyObject) -> Option<gio::ListStore> {
    match &*item_ref(b) {
        Item::Group { children, .. } => Some(children.clone()),
        Item::File(_) => None,
    }
}

/// Whether the files at i of old and j of now are the same change
fn same_at(old: &gio::ListStore, i: u32, now: &gio::ListStore, j: u32) -> bool {
    let (Some(a), Some(b)) = (old.item(i).and_downcast::<glib::BoxedAnyObject>(),
                              now.item(j).and_downcast::<glib::BoxedAnyObject>()) else { return false };
    let same = match (&*item_ref(&a), &*item_ref(&b)) {
        (Item::File(x), Item::File(y)) => x == y,
        _ => false,
    };
    same
}

/// The files of group become those of fresh: only the rows that changed
/// are replaced, the others stay (selection, scroll)
fn merge_files(group: &glib::BoxedAnyObject, fresh: &glib::BoxedAnyObject) {
    let (Some(old), Some(now)) = (children_of(group), children_of(fresh)) else { return };
    let n = old.n_items();
    let m = now.n_items();
    let mut start = 0; // the rows alike at the start and at the end are kept
    while start < n && start < m && same_at(&old, start, &now, start) {
        start += 1;
    }
    let mut end = 0;
    while end < n - start && end < m - start && same_at(&old, n - 1 - end, &now, m - 1 - end) {
        end += 1;
    }
    if start == n && start == m {
        return;
    }
    let added = m - start - end;
    let rows: Vec<glib::Object> = (0..added).filter_map(|i| now.item(start + i)).collect();
    old.splice(start, n - start - end, &rows);
}

/// Above the patch: the file and its group, with its old name when renamed
fn show_file_header(inner: &Inner, ch: &GitChange) {
    let group = git_change_group_title(ch.group).to_bytes();
    let text = match &ch.old_path {
        // TRANSLATORS: above the patch of a renamed file: old name, new name, group
        // ("Staged")
        Some(old) => printf_strs(&tr("%s → %s  •  %s"), &[old.to_bytes(), ch.path.to_bytes(), group]),
        // TRANSLATORS: above the patch of a file: its path, its group ("Staged")
        None => printf_strs(&tr("%s  •  %s"), &[ch.path.to_bytes(), group]),
    };
    inner.header_label.set_text(&lossy(&text));
}

fn on_patch_ready(inner: &Inner, patch: Option<Vec<u8>>) {
    if patch.is_some() && patch == inner.state.borrow().shown_patch {
        return; // scroll kept
    }
    inner.state.borrow_mut().shown_patch = None;
    match patch {
        None => inner.detail_buf.set_text(&tr_text("The changes of this file cannot be read.")),
        Some(p) if p.is_empty() => inner.detail_buf.set_text(&tr_text("No change left in this file.")),
        Some(p) => {
            git_diff_text_show(&inner.detail_buf, &p);
            inner.state.borrow_mut().shown_patch = Some(p);
        }
    }
}

fn on_selection_changed(inner: &Rc<Inner>) {
    let item = item_of(inner.selection.selected_item());
    inner.cancel_patch();
    let root = inner.state.borrow().root.clone();
    let (Some(b), Some(root)) = (item, root) else { return };
    let ch = match &*item_ref(&b) {
        Item::Group { group, .. } => Err(*group),
        Item::File(ch) => Ok(ch.clone()),
    };
    let ch = match ch {
        Err(group) => {
            // A group: its title, and what Enter does on it
            inner.header_label.set_text(&group_title(group));
            inner.show_detail_text(&tr_text("Enter or a click folds or unfolds the group."));
            return;
        }
        Ok(ch) => ch,
    };
    {
        let mut st = inner.state.borrow_mut();
        st.selected_path = Some(ch.path.to_bytes().to_vec());
        st.selected_group = ch.group;
    }
    show_file_header(inner, &ch);

    let c = gio::Cancellable::new();
    inner.state.borrow_mut().patch_cancellable = Some(c.clone());
    let weak = Rc::downgrade(inner);
    let (path, group) = (ch.path.to_bytes().to_vec(), ch.group);
    glib::MainContext::default().spawn_local(async move {
        let patch = gio::spawn_blocking(move || {
            change_patch(&root, &path, group).map(|text| git_diff_text_cut(&text, GIT_DIFF_MAX_LINES))
        })
        .await;
        // cancelled: another file, a new read or exit
        let (Ok(patch), false, Some(inner)) = (patch, c.is_cancelled(), weak.upgrade()) else { return };
        on_patch_ready(&inner, patch);
    });
}

/// What a read of the changes brings back
struct ChangesRead {
    /// None: the work tree cannot be read
    changes: Option<Vec<GitChange>>,
    /// some were left out (GIT_CHANGES_MAX)
    more: bool,
    /// how many changes in all (git_count_changes()), -1: unknown
    total: i32,
}

fn read_thread(root: &[u8], cancel: &gio::Cancellable) -> ChangesRead {
    let read = read_changes(root, GIT_CHANGES_MAX, cancel);
    let more = read.as_ref().is_some_and(|r| r.1);
    let changes = read.map(|r| r.0);
    // The list is cut: the button still says how many there are
    let total = match &changes {
        None => -1,
        Some(_) if more => count_changes(root, cancel),
        Some(changes) => changes.len() as i32,
    };
    ChangesRead { changes, more, total }
}

fn on_read_ready(inner: &Rc<Inner>, read: ChangesRead) {
    let mut counts = [0u32; GIT_CHANGE_GROUPS];
    let mut items: Vec<glib::BoxedAnyObject> = Vec::new();
    let readable = read.changes.is_some();
    if let Some(changes) = read.changes {
        for ch in &changes {
            counts[ch.group as usize] += 1;
        }
        let mut files: Option<(i32, gio::ListStore)> = None;
        for ch in changes {
            if files.as_ref().is_none_or(|(g, _)| *g != ch.group) {
                // the changes come group by group
                let children = gio::ListStore::new::<glib::BoxedAnyObject>();
                items.push(glib::BoxedAnyObject::new(Item::Group { group: ch.group, children: children.clone() }));
                files = Some((ch.group, children));
            }
            if let Some((_, children)) = &files {
                children.append(&glib::BoxedAnyObject::new(Item::File(ch)));
            }
        }
    }

    inner.block_selection(true);
    inner.merge_groups(&items);
    inner.restore_folding();
    inner.block_selection(false);

    let files = counts[GIT_CHANGE_STAGED as usize] + counts[GIT_CHANGE_UNSTAGED as usize]
        + counts[GIT_CHANGE_UNTRACKED as usize];
    let summary = if !readable {
        Some(tr_text("The changes of this work tree cannot be read."))
    } else if files == 0 {
        Some(tr_text("Nothing to commit: the work tree is clean"))
    } else if read.more {
        Some(lossy(&printf(&tr("Only the first %u files are listed."), &[Arg::U(GIT_CHANGES_MAX)])))
    } else {
        None
    };
    inner.show_summary(summary.as_deref());
    (inner.counted)(if read.total >= 0 { read.total as u32 } else { files });
    git_commit_box_set_staged(&inner.commit_box, counts[GIT_CHANGE_STAGED as usize]);

    let row = inner.row_to_select();
    if row == INVALID {
        inner.state.borrow_mut().selected_path = None;
        inner.header_label.set_text("");
        inner.show_detail_text("");
    } else if row == inner.selection.selected() {
        on_selection_changed(inner); // the same row: its patch read again
    } else {
        inner.selection.set_selected(row); // shows its patch
    }
}

fn start_count(inner: &Rc<Inner>) {
    let Some(root) = inner.state.borrow().root.clone() else { return };
    let c = gio::Cancellable::new();
    let old = inner.state.borrow_mut().count_cancellable.replace(c.clone());
    cancel(old);
    let weak = Rc::downgrade(inner);
    glib::MainContext::default().spawn_local(async move {
        let cc = c.clone();
        let count = gio::spawn_blocking(move || count_changes(&root, &cc)).await;
        // cancelled: a newer count or read, or exit
        let (Ok(count), false, Some(inner)) = (count, c.is_cancelled(), weak.upgrade()) else { return };
        (inner.counted)(if count >= 0 { count as u32 } else { u32::MAX });
    });
}

fn start_read(inner: &Rc<Inner>) {
    inner.cancel_reads();
    let Some(root) = inner.state.borrow().root.clone() else { return };
    let c = gio::Cancellable::new();
    inner.state.borrow_mut().cancellable = Some(c.clone());
    if inner.groups.n_items() == 0 {
        inner.show_summary(Some(&tr_text("Reading the changes…")));
    }
    let weak = Rc::downgrade(inner);
    glib::MainContext::default().spawn_local(async move {
        let cc = c.clone();
        let read = gio::spawn_blocking(move || read_thread(&root, &cc)).await;
        // cancelled: a newer read, or exit
        let (Ok(read), false, Some(inner)) = (read, c.is_cancelled(), weak.upgrade()) else { return };
        on_read_ready(&inner, read);
    });
}

/// Show the changes of the work tree at root (None: none); hidden, only
/// their count
pub fn git_changes_set_root(c: &GitChanges, root: Option<&[u8]>) {
    let inner = &c.0;
    let changed = inner.state.borrow().root.as_deref() != root;
    if changed {
        inner.cancel_reads();
        {
            let mut st = inner.state.borrow_mut();
            st.root = root.map(<[u8]>::to_vec);
            st.selected_path = None;
        }
        inner.groups.remove_all();
        inner.header_label.set_text("");
        inner.show_detail_text("");
        git_commit_box_set_root(&inner.commit_box, root);
        git_commit_box_set_staged(&inner.commit_box, 0);
    }
    if root.is_none() {
        return;
    }
    if inner.widget.is_mapped() {
        start_read(inner);
    } else {
        start_count(inner); // hidden: the count only, for the button
    }
}

/// Enter or a double click: on a file, preview it (the Preview tab in
/// front); on a group, fold or unfold it
fn on_activate(inner: &Inner, position: u32) {
    let Some(row) = inner.selection.item(position).and_downcast::<gtk4::TreeListRow>() else { return };
    let Some(b) = row.item().and_downcast::<glib::BoxedAnyObject>() else { return };
    let path = match &*item_ref(&b) {
        Item::Group { .. } => None,
        Item::File(ch) => Some((ch.status, ch.path.to_bytes().to_vec())),
    };
    let Some((status, path)) = path else {
        fold(&row, None);
        return;
    };
    let Some(root) = inner.state.borrow().root.clone() else { return };
    if status == b'D' {
        return;
    }
    let full = crate::glib::strdup(&crate::glib::build_filename(&root, &path));
    let app = inner.app;
    // SAFETY: the application's data (step 6): its request path is a
    // g_malloc'd string or NULL
    unsafe {
        gtk4::glib::ffi::g_free((*app).preview_request_path.cast());
        (*app).preview_request_path = full;
        (*app).preview_request_line = -1;
    }
    emit(app, APP_EVENT_PREVIEW_PATH);
    // SAFETY: as above
    unsafe {
        gtk4::glib::ffi::g_free((*app).preview_request_path.cast()); // not taken: nothing subscribed
        (*app).preview_request_path = std::ptr::null_mut();
    }
}

// --- Stage, unstage, discard, commit

/// The paths of item a write of op takes: the file (a rename: both of its
/// names, to unstage it), or every file of a group; only from the groups op
/// acts on (stage: unstaged and untracked; unstage: staged; discard:
/// unstaged)
fn add_paths(paths: &mut Vec<Vec<u8>>, b: &glib::BoxedAnyObject, op: i32) {
    let item = item_ref(b);
    let group = item.group();
    let takes = if op == GIT_WRITE_STAGE {
        group != GIT_CHANGE_STAGED
    } else if op == GIT_WRITE_UNSTAGE {
        group == GIT_CHANGE_STAGED
    } else {
        group == GIT_CHANGE_UNSTAGED
    };
    if !takes {
        return;
    }
    match &*item {
        Item::Group { children, .. } => {
            for i in 0..children.n_items() {
                if let Some(file) = children.item(i).and_downcast::<glib::BoxedAnyObject>() {
                    add_paths(paths, &file, op);
                }
            }
        }
        Item::File(ch) => {
            paths.push(ch.path.to_bytes().to_vec());
            if let Some(old) = &ch.old_path {
                paths.push(old.to_bytes().to_vec());
            }
        }
    }
}

fn on_written(weak: &Weak<Inner>, result: Result<Vec<u8>, glib::Error>) {
    if let Err(e) = &result {
        if e.matches(gio::IOErrorEnum::Cancelled) {
            return; // the view may be gone
        }
    }
    let Some(inner) = weak.upgrade() else { return };
    inner.state.borrow_mut().write_cancellable = None;
    match result {
        Err(e) => inner.show_commit_error(Some(e.message())),
        Ok(_) => inner.show_commit_error(None),
    }
    after_write(&inner);
}

/// Discard: the files lose their changes, so ask first (Cancel by default)
fn confirm_discard(inner: &Inner, paths: &[Vec<u8>]) -> bool {
    let title = if paths.len() == 1 {
        printf(&tr("Discard the changes of %s?"), &[Arg::S(&paths[0])])
    } else {
        let n = paths.len() as u32;
        printf(&ntr("Discard the changes of %u file?", "Discard the changes of %u files?", n as u64), &[Arg::U(n)])
    };
    let window = inner.widget.root().and_downcast::<gtk4::Window>();
    let dlg = AppDialog::new(Some(&lossy(&title)), window.as_ref());
    dlg.add_button(&tr_text("_Cancel"), APP_RESPONSE_CANCEL);
    dlg.add_button(&tr_text("_Discard Changes"), APP_RESPONSE_OK);
    let text = gtk4::Label::new(Some(&tr_text("The files go back to what is staged, or committed. This cannot be undone.")));
    text.set_wrap(true);
    text.set_xalign(0.0);
    dlg.content_area().append(&text);
    dlg.set_default_response(APP_RESPONSE_CANCEL);
    let resp = dlg.run(dlg.widget_for_response(APP_RESPONSE_CANCEL).as_ref());
    dlg.destroy();
    resp == APP_RESPONSE_OK
}

/// Run op on the selected file or group
fn write_selected(inner: &Rc<Inner>, op: i32) {
    let root = {
        let st = inner.state.borrow();
        match (&st.root, &st.write_cancellable) {
            (Some(root), None) => root.clone(),
            _ => return, // one write at a time
        }
    };
    let Some(b) = item_of(inner.selection.selected_item()) else { return };
    let mut paths = Vec::new();
    add_paths(&mut paths, &b, op);
    let untracked = item_ref(&b).group() == GIT_CHANGE_UNTRACKED;
    if paths.is_empty() {
        inner.show_commit_error(Some(&if op == GIT_WRITE_STAGE {
            tr_text("Already staged")
        } else if op == GIT_WRITE_UNSTAGE {
            tr_text("Not staged")
        } else if untracked {
            tr_text("Untracked files have no changes to discard: delete them instead")
        } else {
            tr_text("Only changes that are not staged are discarded: unstage them first")
        }));
        return;
    }
    if op == GIT_WRITE_DISCARD && !confirm_discard(inner, &paths) {
        return;
    }
    let c = gio::Cancellable::new();
    inner.state.borrow_mut().write_cancellable = Some(c.clone());
    let weak = Rc::downgrade(inner);
    git_write_async(&root, op, &paths, None, Some(&c), move |result| on_written(&weak, result));
}

/// After a write: the changes read again, the explorer's badges, the
/// editors and the preview of a file discarded, and the owner told
fn after_write(inner: &Rc<Inner>) {
    if inner.state.borrow().root.is_some() {
        start_read(inner);
    }
    emit(inner.app, APP_EVENT_GIT_STATUS_CHANGED);
    emit(inner.app, APP_EVENT_PREVIEW_STALE);
    let written = inner.written.borrow().clone();
    if let Some(written) = written {
        written();
    }
}

fn menu_item(menu: &gtk4::Box, popover: &gtk4::Popover, text: &str, hint: &str, sensitive: bool,
             on_click: impl Fn() + 'static) {
    let btn = gtk4::Button::new();
    btn.set_has_frame(false);
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 24);
    let label = gtk4::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_hexpand(true);
    row.append(&label);
    let key = gtk4::Label::new(Some(hint));
    key.add_css_class("dim-label");
    row.append(&key);
    btn.set_child(Some(&row));
    btn.set_sensitive(sensitive);
    btn.connect_clicked(glib::clone!(#[weak] popover, move |_| {
        popover.popdown();
        on_click();
    }));
    menu.append(&btn);
}

/// A right click on a row: select it, then its menu
fn on_row_menu(inner: &Rc<Inner>, gesture: &gtk4::GestureClick, li: &gtk4::ListItem, x: f64, y: f64) {
    let Some(bx) = gesture.widget() else { return };
    gesture.set_state(gtk4::EventSequenceState::Claimed);
    if li.item().is_none() {
        return;
    }
    inner.selection.set_selected(li.position());
    inner.list.grab_focus();
    let Some(b) = item_of(li.item()) else { return };
    let group = item_ref(&b).group();

    let at = bx.compute_point(&inner.list, &graphene::Point::new(x as f32, y as f32))
        .unwrap_or(graphene::Point::new(0.0, 0.0));
    let popover = gtk4::Popover::new();
    popover.set_parent(&inner.list);
    popover.set_has_arrow(false);
    popover.set_position(gtk4::PositionType::Bottom);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(at.x() as i32, at.y() as i32, 1, 1)));
    popover.set_halign(gtk4::Align::Start);
    let menu = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let entries = [(tr_text("Stage"), "s", GIT_WRITE_STAGE, group != GIT_CHANGE_STAGED),
                   (tr_text("Unstage"), "u", GIT_WRITE_UNSTAGE, group == GIT_CHANGE_STAGED),
                   (tr_text("Discard Changes…"), "d", GIT_WRITE_DISCARD, group == GIT_CHANGE_UNSTAGED),
                   (tr_text("Commit…"), "c", GIT_WRITE_COMMIT, true)];
    for (text, hint, op, sensitive) in entries {
        let weak = Rc::downgrade(inner);
        menu_item(&menu, &popover, &text, hint, sensitive, move || {
            let Some(inner) = weak.upgrade() else { return };
            if op == GIT_WRITE_COMMIT {
                git_commit_box_focus(&inner.commit_box);
            } else {
                write_selected(&inner, op);
            }
        });
    }
    popover.set_child(Some(&menu));
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    });
    popover.popup();
}

/// Told after each stage, unstage, discard or commit
pub fn git_changes_set_written(c: &GitChanges, written: impl Fn() + 'static) {
    c.0.written.replace(Some(Rc::new(written)));
}

/// Left folds the group (on a file: goes to its group), Right unfolds it;
/// h / l in Vim mode, C-b / C-f in Emacs mode. After the navigation keys
/// (focus_route_attach_list()), which leave these to the list.
fn on_list_key(inner: &Rc<Inner>, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    use gdk::ModifierType as M;
    let mods = state & (M::CONTROL_MASK | M::ALT_MASK | M::SHIFT_MASK);
    if mods.is_empty() {
        match keyval {
            gdk::Key::s => {
                write_selected(inner, GIT_WRITE_STAGE);
                return glib::Propagation::Stop;
            }
            gdk::Key::u => {
                write_selected(inner, GIT_WRITE_UNSTAGE);
                return glib::Propagation::Stop;
            }
            gdk::Key::d | gdk::Key::Delete | gdk::Key::KP_Delete => {
                write_selected(inner, GIT_WRITE_DISCARD);
                return glib::Propagation::Stop;
            }
            gdk::Key::c => {
                git_commit_box_focus(&inner.commit_box);
                return glib::Propagation::Stop;
            }
            _ => {}
        }
    }
    let mut dir = 0; // -1: fold, 1: unfold
    if mods.is_empty() && (keyval == gdk::Key::Left || keyval == gdk::Key::KP_Left) {
        dir = -1;
    }
    if mods.is_empty() && (keyval == gdk::Key::Right || keyval == gdk::Key::KP_Right) {
        dir = 1;
    }
    match nav_style(inner.app) {
        NAV_STYLE_VIM => {
            if mods.is_empty() && keyval == gdk::Key::h {
                dir = -1;
            }
            if mods.is_empty() && keyval == gdk::Key::l {
                dir = 1;
            }
        }
        NAV_STYLE_EMACS => {
            if mods == M::CONTROL_MASK && keyval.to_lower() == gdk::Key::b {
                dir = -1;
            }
            if mods == M::CONTROL_MASK && keyval.to_lower() == gdk::Key::f {
                dir = 1;
            }
        }
        _ => {}
    }
    if dir == 0 {
        return glib::Propagation::Proceed;
    }
    let Some(row) = inner.selection.selected_item().and_downcast::<gtk4::TreeListRow>() else {
        return glib::Propagation::Stop;
    };
    if row.is_expandable() {
        fold(&row, Some(dir > 0));
    } else if dir < 0 {
        if let Some(parent) = row.parent() {
            // the file's group
            inner.selection.set_selected(parent.position());
        }
    }
    glib::Propagation::Stop
}

/// The name label of a row shows group (None: a file row) and follows its
/// count: a new read changes the files of a group in place
fn watch_group_files(inner: &Inner, name: &gtk4::Label, group: Option<(i32, gio::ListStore)>) {
    // the label's former watch (and those of labels gone)
    let old: Vec<_> = {
        let mut watches = inner.group_watches.borrow_mut();
        let (old, keep) = std::mem::take(&mut *watches)
            .into_iter()
            .partition(|(label, _, _)| label.upgrade().is_none_or(|l| l == *name));
        *watches = keep;
        old
    };
    for (_, files, id) in old {
        files.disconnect(id);
    }
    let Some((group, files)) = group else { return };
    let label = name.downgrade();
    let id = files.connect_items_changed(move |files, _, _, _| {
        if let Some(label) = label.upgrade() {
            show_group_title(&label, group, files);
        }
    });
    inner.group_watches.borrow_mut().push((name.downgrade(), files.clone(), id));
    show_group_title(name, group, &files);
}

fn on_row_bind(weak: &Weak<Inner>, li: &gtk4::ListItem) {
    let Some(inner) = weak.upgrade() else { return };
    let row = li.item().and_downcast::<gtk4::TreeListRow>();
    let Some(expander) = li.child().and_downcast::<gtk4::TreeExpander>() else { return };
    expander.set_list_row(row.as_ref());
    let Some(labels) = row_labels(&expander) else { return };
    clear_status(&labels);
    let (Some(row), Some(b)) = (row.clone(), item_of(row.map(|r| r.upcast()))) else { return };
    let item = item_ref(&b);
    let ch = match &*item {
        Item::Group { group, children } => {
            show_group_row(&labels);
            let (group, children) = (*group, children.clone());
            drop(item);
            watch_group_files(&inner, &labels[1], Some((group, children)));
            // A group folded or unfolded (arrow, click, keys): kept for the
            // next reads
            let w = weak.clone();
            let id = row.connect_expanded_notify(move |row| {
                if let Some(inner) = w.upgrade() {
                    inner.state.borrow_mut().unfolded[group as usize] = row.is_expanded();
                }
            });
            inner.expanded_handlers.borrow_mut().push((row.downgrade(), id));
            return;
        }
        Item::File(ch) => ch,
    };
    show_file_row(&labels, ch);
    watch_group_files(&inner, &labels[1], None);
}

fn on_row_unbind(weak: &Weak<Inner>, li: &gtk4::ListItem) {
    let Some(inner) = weak.upgrade() else { return };
    if let Some(row) = li.item().and_downcast::<gtk4::TreeListRow>() {
        let handlers = std::mem::take(&mut *inner.expanded_handlers.borrow_mut());
        let mut keep = Vec::new();
        for (wr, id) in handlers {
            match wr.upgrade() {
                Some(r) if r == row => r.disconnect(id),
                Some(_) => keep.push((wr, id)),
                None => {}
            }
        }
        inner.expanded_handlers.borrow_mut().extend(keep);
    }
    let Some(expander) = li.child().and_downcast::<gtk4::TreeExpander>() else { return };
    if let Some([_, name, ..]) = row_labels(&expander) {
        watch_group_files(&inner, &name, None);
    }
    expander.set_list_row(None);
}

/// Cancel the reads running (at exit)
pub fn git_changes_cancel(c: &GitChanges) {
    c.0.cancel_reads();
}

/// The view's widget
pub fn git_changes_widget(c: &GitChanges) -> gtk4::Widget {
    c.0.widget.clone().upcast()
}

/// A new view (`app` the application's data); counted is told how many
/// files changed after each read (or count, while hidden; u32::MAX:
/// unknown)
pub fn git_changes_new(app: *mut AppData, counted: impl Fn(u32) + 'static) -> GitChanges {
    ensure_css();
    let groups = gio::ListStore::new::<glib::BoxedAnyObject>();
    // the files of a group, none below a file
    let tree = gtk4::TreeListModel::new(groups.clone(), false, false, |obj| {
        children_of(obj.downcast_ref::<glib::BoxedAnyObject>()?).map(|c| c.upcast())
    });
    let selection = gtk4::SingleSelection::new(Some(tree.clone()));
    selection.set_autoselect(false);
    selection.set_can_unselect(true);

    let factory = gtk4::SignalListItemFactory::new();
    let list = gtk4::ListView::new(Some(selection.clone()), Some(factory.clone()));
    let keys = gtk4::EventControllerKey::new();
    list.add_controller(keys.clone());
    list.set_widget_name("git-changes");
    list.set_tooltip_text(Some(&tr_text("Enter: preview the file, fold or unfold the group; s: stage, u: unstage, d: discard changes, c: commit")));
    // SAFETY: the application (step 6); a live view and its selection
    unsafe { focus_route_attach_list(app, list.upcast_ref::<gtk4::Widget>().as_ptr(), selection.to_glib_none().0) };

    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_vexpand(true);
    scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
    scroll.set_child(Some(&list));
    scroll.set_size_request(-1, 120);

    let summary_label = gtk4::Label::new(None);
    summary_label.set_xalign(0.0);
    summary_label.set_ellipsize(pango::EllipsizeMode::End);
    summary_label.add_css_class("cell-muted");
    summary_label.set_margin_start(12);
    summary_label.set_margin_top(6);
    summary_label.set_margin_bottom(6);
    summary_label.set_visible(false);

    let list_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    list_box.append(&summary_label);
    list_box.append(&scroll);

    // Below: the file and its patch
    let header_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    header_bar.set_widget_name("git-header-bar");
    let header_label = gtk4::Label::new(None);
    header_label.set_xalign(0.0);
    header_label.set_ellipsize(pango::EllipsizeMode::Middle);
    header_label.set_hexpand(true);
    header_bar.append(&header_label);

    let detail_buf = gtk4::TextBuffer::new(None);
    let detail_view = gtk4::TextView::with_buffer(&detail_buf);
    detail_view.set_editable(false);
    detail_view.set_cursor_visible(false);
    view_text_padding(&detail_view);
    view_monospace(&detail_view, true);
    viewer_background(&detail_view);
    let detail_scroll = gtk4::ScrolledWindow::new();
    detail_scroll.set_vexpand(true);
    detail_scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
    detail_scroll.set_child(Some(&detail_view));

    let detail_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    detail_box.append(&header_bar);
    detail_box.append(&detail_scroll);

    let paned = gtk4::Paned::new(gtk4::Orientation::Vertical);
    // SAFETY: a live widget
    unsafe { paned_use_thin_handle(paned.upcast_ref::<gtk4::Widget>().as_ptr()) };
    paned.set_hexpand(true);
    paned.set_vexpand(true);
    paned.set_start_child(Some(&list_box));
    paned.set_shrink_start_child(false);
    paned.set_end_child(Some(&detail_box));
    paned.set_shrink_end_child(false);
    paned.set_position(220);

    let inner = Rc::new_cyclic(|weak: &Weak<Inner>| {
        let (w1, w2) = (weak.clone(), weak.clone());
        let commit_box = git_commit_box_new(move |_short_id| {
            if let Some(inner) = w1.upgrade() {
                after_write(&inner);
            }
        }, move || {
            if let Some(inner) = w2.upgrade() {
                inner.list.grab_focus();
            }
        });
        list_box.append(&git_commit_box_widget(&commit_box));
        Inner {
            app,
            widget: paned.clone(),
            groups,
            tree,
            selection: selection.clone(),
            selection_handler: RefCell::new(None),
            summary_label,
            header_label,
            detail_buf,
            list: list.clone(),
            commit_box,
            counted: Box::new(counted),
            written: RefCell::new(None),
            expanded_handlers: RefCell::new(Vec::new()),
            group_watches: RefCell::new(Vec::new()),
            state: RefCell::new(State {
                unfolded: [true; GIT_CHANGE_GROUPS], shown_patch: None, root: None, selected_path: None,
                selected_group: GIT_CHANGE_STAGED, cancellable: None, patch_cancellable: None,
                count_cancellable: None, write_cancellable: None,
            }),
        }
    });
    let weak = Rc::downgrade(&inner);

    let w = weak.clone();
    let id = selection.connect_selected_item_notify(move |_| {
        if let Some(inner) = w.upgrade() {
            on_selection_changed(&inner);
        }
    });
    inner.selection_handler.replace(Some(id));

    let w = weak.clone();
    factory.connect_setup(move |_, obj| {
        if let Some(li) = obj.downcast_ref::<gtk4::ListItem>() {
            let w = w.clone();
            row_setup(li, move |gesture, li, x, y| {
                if let Some(inner) = w.upgrade() {
                    on_row_menu(&inner, gesture, li, x, y);
                }
            });
        }
    });
    let w = weak.clone();
    factory.connect_bind(move |_, obj| {
        if let Some(li) = obj.downcast_ref::<gtk4::ListItem>() {
            on_row_bind(&w, li);
        }
    });
    let w = weak.clone();
    factory.connect_unbind(move |_, obj| {
        if let Some(li) = obj.downcast_ref::<gtk4::ListItem>() {
            on_row_unbind(&w, li);
        }
    });

    let w = weak.clone();
    keys.connect_key_pressed(move |_, keyval, _, state| match w.upgrade() {
        Some(inner) => on_list_key(&inner, keyval, state),
        None => glib::Propagation::Proceed,
    });

    let w = weak.clone();
    list.connect_activate(move |_, position| {
        if let Some(inner) = w.upgrade() {
            on_activate(&inner, position);
        }
    });

    // The view comes on screen: the work tree may have changed anywhere
    // below the folder watched, read it again
    let w = weak.clone();
    paned.connect_map(move |_| {
        let Some(inner) = w.upgrade() else { return };
        if inner.state.borrow().root.is_some() {
            start_read(&inner);
        }
    });
    GitChanges(inner)
}
