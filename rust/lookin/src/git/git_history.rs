//! The History view of the Git tab (git/git_history.rs): the commits,
//! newest first, a page at a time (the next page read when the end of the
//! list is near), with the graph of the branches (without a filter), their
//! branch and tag pills, a filter over the whole history, a path filter
//! (the commits that changed a file), every branch or HEAD only (a), and
//! below the diff of the commit selected. Read on worker threads only while
//! the view is on screen. Right click or Ctrl+C (y, M-w): copy.
//!
//! Written with gtk4-rs; the rows are `glib::BoxedAnyObject`s of
//! `CommitRow`.

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::core::nav_keys::NavStyle;
use crate::gettext::{ntr, tr};
use crate::git::git_diff_text::{git_diff_text_cut, git_diff_text_show, GIT_DIFF_MAX_LINES};
use crate::git::git_graph::{GitGraph, GitGraphRow};
use crate::git::git_graph_cell::{git_graph_cell_column_width, git_graph_cell_new, git_graph_cell_set_row};
use crate::git::git_log::{git_log_words, git_read_log};
use crate::git::git_refs::RefKind;
use crate::git::git_refs::{git_read_refs, GitRefInfo};
use crate::git::git_utils::{git_show_commit, GitCommitInfo};
use crate::glib::{printf, printf_strs, Arg};
use crate::theme::icons::icon_button;
use crate::theme::text_style::{view_monospace, view_text_padding, viewer_background};
use crate::widgets::focus_route;
use crate::widgets::panels::{nav_style, use_thin_handle};
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib, graphene, pango};
use std::cell::{Ref, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

const GIT_ROW_MAX_REFS: usize = 6;
/// Commits read at a time (the newest, or the newest that match the filter);
/// reaching the end of the list reads as many more
const GIT_LOG_PAGE: u32 = 100;
/// Rows from the end of the list that read the next page when scrolled to
const GIT_MORE_MARGIN_ROWS: f64 = 10.0;
const INVALID: u32 = gtk4::INVALID_LIST_POSITION;

/// One row of the commit list
struct CommitRow {
    info: GitCommitInfo,
    /// its branches and tags
    refs: Vec<GitRefInfo>,
    /// row of the graph, or None (a filter)
    graph: Option<GitGraphRow>,
}

fn text(c: &str) -> String {
    c.to_string()
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn commit_of(obj: Option<glib::Object>) -> Option<glib::BoxedAnyObject> {
    obj.and_downcast::<glib::BoxedAnyObject>()
}

fn row_ref(b: &glib::BoxedAnyObject) -> Ref<'_, CommitRow> {
    b.borrow::<CommitRow>()
}

/// What changes while the view lives
struct State {
    /// filter words (git_log_words()), None: every commit
    words: Option<Vec<Vec<u8>>>,
    /// only the commits that changed it (from the root)
    path: Option<Vec<u8>>,
    /// repository shown
    current_root: Option<Vec<u8>>,
    /// selected commit
    selected_hash: Option<Vec<u8>>,
    /// log and show reads of current_root
    cancellable: Option<gio::Cancellable>,
    /// diff of the selected commit being read
    show_cancellable: Option<gio::Cancellable>,
    /// current_root's history is read when the view is shown
    log_stale: bool,
    /// a read of the whole list is running
    reading: bool,
    /// a read of the next page is running
    reading_more: bool,
    /// the history goes on after the last commit listed
    more: bool,
    /// commits the next whole read lists (pages loaded)
    wanted: u32,
    /// lanes after the commits listed, None: no graph (a filter)
    graph: Option<GitGraph>,
    /// widest row of the graph
    graph_lanes: u32,
    /// the commits of every branch, not only HEAD's
    all_branches: bool,
}

struct Inner {
    app: App,
    /// the view
    widget: gtk4::Paned,
    /// commit list (CommitRow items)
    store: gio::ListStore,
    /// selection over store
    selection: gtk4::SingleSelection,
    selection_handler: RefCell<Option<glib::SignalHandlerId>>,
    /// how many commits are listed, beside the filter
    count_label: gtk4::Label,
    /// "History of path ×" beside the filter, shown with a path
    path_chip: gtk4::Box,
    /// its text
    path_label: gtk4::Label,
    /// branch/tag pills of the selected commit
    header_refs_box: gtk4::Box,
    /// summary of the selected commit
    header_label: gtk4::Label,
    /// diff of the selected commit
    detail_buf: gtk4::TextBuffer,
    /// the Graph column, shown without a filter
    graph_column: gtk4::ColumnViewColumn,
    /// toggle: the commits of every branch, not only HEAD's
    all_button: gtk4::ToggleButton,
    state: RefCell<State>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.cancel_reads();
    }
}

/// The History view (a handle: clones share it)
#[derive(Clone)]
pub struct GitHistory(Rc<Inner>);

/// What a read of the history brings back
struct LogRead {
    /// None: the repository could not be read
    commits: Option<Vec<GitCommitInfo>>,
    /// the history goes on after the commits read
    more: bool,
    /// sha -> its refs
    refs_map: Option<HashMap<Vec<u8>, Vec<GitRefInfo>>>,
}

impl RefKind {
    fn css_class(self) -> &'static str {
        match self {
            RefKind::Head => "git-ref-head",
            RefKind::Branch => "git-ref-branch",
            RefKind::Tag => "git-ref-tag",
            RefKind::Remote => "git-ref-remote",
        }
    }
}

impl GitRefInfo {
    fn tooltip(&self) -> String {
        let format = match self.kind {
            RefKind::Head => {
                if self.detached {
                    return tr("Detached HEAD");
                }
                tr("Current branch: %s")
            }
            RefKind::Branch => tr("Branch: %s"),
            RefKind::Tag => tr("Tag: %s"),
            RefKind::Remote => tr("Remote branch: %s"),
        };
        lossy(&printf(&format, &[Arg::S(&self.name)]))
    }
}

/// Fill bx with compact branch/tag pills (max_badges == 0 shows all)
fn populate_refs_box(bx: &gtk4::Box, refs: &[GitRefInfo], max_badges: usize) {
    while let Some(ch) = bx.first_child() {
        bx.remove(&ch);
    }
    if refs.is_empty() {
        bx.set_visible(false);
        return;
    }
    bx.set_visible(true);
    let len = refs.len();
    let limit = if max_badges > 0 && len > max_badges { max_badges } else { len };
    for r in &refs[..limit] {
        let pill = gtk4::Label::new(Some(&lossy(&r.display_name())));
        pill.add_css_class("git-ref");
        pill.add_css_class(r.kind.css_class());
        pill.set_valign(gtk4::Align::Center);
        pill.set_tooltip_text(Some(&r.tooltip()));
        bx.append(&pill);
    }
    if len > limit {
        let pill = gtk4::Label::new(Some(&format!("+{}", len - limit)));
        pill.add_css_class("git-ref");
        pill.add_css_class("git-ref-more");
        pill.set_valign(gtk4::Align::Center);
        let tip: Vec<String> = refs[limit..].iter().map(|r| lossy(&r.display_name())).collect();
        pill.set_tooltip_text(Some(&tip.join("\n")));
        bx.append(&pill);
    }
}

impl GitCommitInfo {
    /// The date of a commit in full, in the local time zone ("2026-11-21 08:19")
    fn exact_date(&self) -> String {
        glib::DateTime::from_unix_local(self.time)
            .ok()
            .and_then(|t| t.format("%Y-%m-%d %H:%M").ok())
            .map_or_else(String::new, |t| t.to_string())
    }
}

impl Inner {
    /// Cancel the diff being read for the selected commit, if any
    fn cancel_show(&self) {
        if let Some(c) = self.state.borrow_mut().show_cancellable.take() {
            c.cancel();
        }
    }

    /// Cancel every read of the view: the history and the diff
    fn cancel_reads(&self) {
        self.cancel_show();
        if let Some(c) = self.state.borrow_mut().cancellable.take() {
            c.cancel();
        }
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

    /// The hash of the commit at position i
    fn hash_at(&self, i: u32) -> Option<Vec<u8>> {
        commit_of(self.store.item(i)).map(|b| row_ref(&b).info.hash.as_bytes().to_vec())
    }

    /// Beside the filter: how many commits are listed (n, more when the
    /// history goes on after them)
    fn show_count(&self, n: u32, more: bool) {
        let filtered = {
            let st = self.state.borrow();
            st.words.is_some() || st.path.is_some()
        };
        let t = if filtered {
            if n == 0 {
                tr("No commit matches")
            } else if more {
                lossy(&printf(&tr("The first %u matching commits"), &[Arg::U(n)]))
            } else {
                lossy(&printf(&ntr("%u matching commit", "%u matching commits", n as u64), &[Arg::U(n)]))
            }
        } else if more {
            lossy(&printf(&tr("The last %u commits"), &[Arg::U(n)]))
        } else {
            lossy(&printf(&ntr("%u commit", "%u commits", n as u64), &[Arg::U(n)]))
        };
        self.count_label.set_text(&t);
    }

    /// Add the commits read to the end of the list
    fn store_commits(&self, commits: Vec<GitCommitInfo>, refs_map: &mut Option<HashMap<Vec<u8>, Vec<GitRefInfo>>>) {
        let (items, lanes) = {
            let mut st = self.state.borrow_mut();
            let mut items = Vec::with_capacity(commits.len());
            for ci in commits {
                let refs = refs_map.as_mut().and_then(|m| m.remove(ci.hash.as_bytes())).unwrap_or_default();
                let graph = st.graph.as_mut().map(|graph| {
                    let parents: Vec<&[u8]> = ci.parents.iter().map(Vec::as_slice).collect();
                    graph.add(ci.hash.as_bytes(), &parents)
                });
                if let Some(row) = &graph {
                    st.graph_lanes = st.graph_lanes.max(row.width);
                }
                items.push(glib::BoxedAnyObject::new(CommitRow { info: ci, refs, graph }));
            }
            (items, st.graph_lanes)
        };
        self.graph_column.set_fixed_width(git_graph_cell_column_width(lanes));
        // One items-changed for the whole page
        self.store.splice(self.store.n_items(), 0, &items);
    }
}

fn on_selection_changed(inner: &Rc<Inner>) {
    let Some(root) = inner.state.borrow().current_root.clone() else { return };
    let Some(b) = commit_of(inner.selection.selected_item()) else { return };
    let row = row_ref(&b);
    let ci = &row.info;
    let hash = ci.hash.as_bytes().to_vec();
    inner.state.borrow_mut().selected_hash = Some(hash.clone());
    // The keyboard reached the last commit listed: the next page
    if inner.selection.selected() + 1 >= inner.store.n_items() {
        read_more(inner);
    }

    populate_refs_box(&inner.header_refs_box, &row.refs, 0);
    // TRANSLATORS: above the diff of a commit: short hash, subject, author,
    // relative date ("2 days ago") and full date ("2026-11-21 08:19"), in
    // this order
    let format = tr("[%s] %s  •  %s  (%s, %s)");
    let when = ci.exact_date();
    let header = printf_strs(
        &format,
        &[ci.short_hash.as_bytes(), ci.subject.as_bytes(), ci.author.as_bytes(), ci.date.as_bytes(), when.as_bytes()],
    );
    inner.header_label.set_text(&lossy(&header));
    drop(row);

    // Moving fast in the list: the diff of the previous commit is not wanted
    inner.cancel_show();
    let c = gio::Cancellable::new();
    inner.state.borrow_mut().show_cancellable = Some(c.clone());
    let weak = Rc::downgrade(inner);
    let commit = hash.clone();
    glib::MainContext::default().spawn_local(async move {
        let cc = c.clone();
        let shown = gio::spawn_blocking(move || {
            if cc.is_cancelled() {
                return None;
            }
            let text = git_show_commit(&root, &commit);
            Some(match text {
                None => tr("(No diff available or git error)").into_bytes(),
                Some(text) => git_diff_text_cut(&text, GIT_DIFF_MAX_LINES),
            })
        })
        .await;
        // cancelled: another commit, repository or exit
        let (Ok(Some(diff)), false, Some(inner)) = (shown, c.is_cancelled(), weak.upgrade()) else { return };
        let current = inner.state.borrow().selected_hash.as_deref() == Some(hash.as_slice());
        if current {
            git_diff_text_show(&inner.detail_buf, &diff);
        }
    });
}

impl Inner {
    /// A next page was read: added after the commits listed
    fn append_page(&self, mut read: LogRead) {
        {
            let mut st = self.state.borrow_mut();
            st.reading_more = false;
            st.more = read.more;
        }
        if let Some(commits) = read.commits.take() {
            self.store_commits(commits, &mut read.refs_map);
        }
        let n = self.store.n_items();
        let more = {
            let mut st = self.state.borrow_mut();
            st.wanted = n.max(GIT_LOG_PAGE);
            st.more
        };
        self.show_count(n, more);
    }
}

fn on_log_read(inner: &Rc<Inner>, mut read: LogRead, filtered: bool) {
    let failed = read.commits.is_none();
    {
        let mut st = inner.state.borrow_mut();
        st.reading = false;
        st.more = read.more;
    }

    inner.block_selection(true);

    // Follow the newest commit unless an older one was selected on purpose
    let selected = inner.state.borrow().selected_hash.clone();
    let follow_head = match (&selected, inner.hash_at(0)) {
        (Some(sel), Some(first)) => *sel == first,
        _ => true,
    };

    inner.store.remove_all();
    // The graph of the whole history only: a filter leaves out commits
    {
        let mut st = inner.state.borrow_mut();
        st.graph = (!filtered).then(GitGraph::new);
        st.graph_lanes = 0;
    }
    inner.graph_column.set_visible(!filtered);
    inner.store_commits(read.commits.take().unwrap_or_default(), &mut read.refs_map);
    inner.selection.set_selected(INVALID);

    inner.block_selection(false);

    // Select the newest commit, or keep an older commit the user selected
    let n = inner.store.n_items();
    if failed {
        inner.count_label.set_text("");
    } else {
        inner.show_count(n, read.more);
    }
    if n > 0 {
        let mut target = 0;
        if let (false, Some(sel)) = (follow_head, &selected) {
            target = (0..n).find(|&i| inner.hash_at(i).as_ref() == Some(sel)).unwrap_or(0);
        }
        inner.selection.set_selected(target); // shows its diff
    } else {
        populate_refs_box(&inner.header_refs_box, &[], 0);
        let (has_path, has_words) = {
            let st = inner.state.borrow();
            (st.path.is_some(), st.words.is_some())
        };
        let t = if failed {
            tr("The history of this repository cannot be read.")
        } else if has_path {
            tr("No commit changed this file.")
        } else if has_words {
            tr("No commit matches the filter.")
        } else {
            tr("No commits in this repository.")
        };
        inner.header_label.set_text(&t);
        inner.detail_buf.set_text("");
    }
}

/// Read commits on a worker thread: max from skip, a next page (append)
/// or the whole list
fn run_log_read(inner: &Rc<Inner>, skip: u32, max: u32, append: bool) {
    let (root, words, path, all, cancellable) = {
        let st = inner.state.borrow();
        let (Some(root), Some(c)) = (st.current_root.clone(), st.cancellable.clone()) else { return };
        (root, st.words.clone(), st.path.clone(), st.all_branches, c)
    };
    let filtered = words.is_some() || path.is_some();
    let weak = Rc::downgrade(inner);
    glib::MainContext::default().spawn_local(async move {
        let c = cancellable.clone();
        let read = gio::spawn_blocking(move || {
            if c.is_cancelled() {
                return None;
            }
            let read = git_read_log(&root, skip, max, words.as_deref(), path.as_deref(), all, Some(&c));
            let more = read.as_ref().is_some_and(|r| r.1);
            let commits = read.map(|r| r.0);
            let mut refs_map = None;
            if !c.is_cancelled() && commits.as_ref().is_some_and(|c| !c.is_empty()) {
                refs_map = git_read_refs(&root);
            }
            if c.is_cancelled() {
                return None;
            }
            // None: the repository could not be read
            Some(LogRead { commits, more, refs_map })
        })
        .await;
        // cancelled: a newer read follows, or exit
        let (Ok(Some(read)), false, Some(inner)) = (read, cancellable.is_cancelled(), weak.upgrade()) else { return };
        if append {
            inner.append_page(read);
        } else {
            on_log_read(&inner, read, filtered);
        }
    });
}

/// Read the history of current_root on a worker thread: its first wanted
/// commits, replacing the list
fn start_log_read(inner: &Rc<Inner>) {
    inner.cancel_reads();
    let max = {
        let mut st = inner.state.borrow_mut();
        st.cancellable = Some(gio::Cancellable::new());
        st.reading = true;
        st.reading_more = false; // its read was cancelled with the cancellable
        st.wanted.max(GIT_LOG_PAGE)
    };
    // Filtered, the walk may go through the whole history
    inner.count_label.set_text(&tr("Reading the history…"));
    run_log_read(inner, 0, max, false);
}

/// Read the history now if the view is on screen, else when it is shown
/// (on map): nothing to do at start-up or on each commit while nobody
/// looks at it
fn read_when_shown(inner: &Rc<Inner>) {
    inner.cancel_reads();
    let stale = !inner.widget.is_mapped();
    inner.state.borrow_mut().log_stale = stale;
    if !stale {
        start_log_read(inner);
    }
}

impl GitHistory {
    /// Show the history of the repository at root (None: none); reload: read
    /// again even when root is the one shown
    pub fn set_root(&self, root: Option<&[u8]>, reload: bool) {
        let inner = &self.0;
        let Some(root) = root else {
            inner.cancel_reads();
            inner.state.borrow_mut().current_root = None;
            return;
        };
        let same = inner.state.borrow().current_root.as_deref() == Some(root);
        if same {
            if !reload {
                return;
            }
        } else {
            {
                let mut st = inner.state.borrow_mut();
                st.current_root = Some(root.to_vec());
                st.wanted = GIT_LOG_PAGE; // another repository: its first page
                st.path = None; // a path of the other one
            }
            inner.path_chip.set_visible(false);
        }
        read_when_shown(inner);
    }
}

/// The end of the list is near: read the next page of the history, unless
/// it is all listed or a read is running
fn read_more(inner: &Rc<Inner>) {
    {
        let mut st = inner.state.borrow_mut();
        if !st.more || st.reading || st.reading_more || st.current_root.is_none() || st.cancellable.is_none() {
            return;
        }
        st.reading_more = true;
    }
    inner.count_label.set_text(&tr("Reading more commits…"));
    // Cancelled with the whole list (another repository, filter or reload)
    run_log_read(inner, inner.store.n_items(), GIT_LOG_PAGE, true);
}

/// The list scrolled near its end: the next page
fn on_list_scrolled(inner: &Rc<Inner>, adj: &gtk4::Adjustment) {
    if !inner.state.borrow().more {
        return;
    }
    let n = inner.store.n_items();
    let upper = adj.upper();
    if n == 0 || upper <= 0.0 {
        return;
    }
    let margin = upper / n as f64 * GIT_MORE_MARGIN_ROWS;
    if adj.value() + adj.page_size() >= upper - margin {
        read_more(inner);
    }
}

/// What the menu of a commit copies
#[derive(Clone, Copy, PartialEq)]
enum Copy {
    Hash,
    ShortHash,
    Message,
}

/// Copy a field of commit to the clipboard, with a notice
fn copy_commit(app: App, on: &gtk4::Widget, commit: &CommitRow, kind: Copy) {
    let ci = &commit.info;
    let copied = match kind {
        Copy::Hash => &ci.hash,
        Copy::ShortHash => &ci.short_hash,
        Copy::Message => &ci.message,
    };
    if copied.is_empty() {
        return;
    }
    on.clipboard().set_text(&text(copied));
    let msg = if kind == Copy::Message {
        // TRANSLATORS: %s is a short commit hash
        printf(&tr("Copied the message of %s"), &[Arg::S(ci.short_hash.as_bytes())])
    } else {
        printf(&tr("Copied “%s”"), &[Arg::S(copied.as_bytes())])
    };
    crate::core::app_events::notice(app, Some(&msg), false);
}

/// The key that copies the hash in the current mode (shown in the menu)
fn copy_hash_key(app: App) -> &'static str {
    match nav_style(app) {
        NavStyle::Vim => "y",
        NavStyle::Emacs => "M-w",
        _ => "Ctrl+C",
    }
}

impl Inner {
    /// Ctrl+C (Notepad), y (Vim), M-w (Emacs) in the list: copy the hash of the
    /// selected commit. After the navigation keys (focus_route::attach_list()),
    /// which let these through.
    fn on_list_copy_key(&self, list: &gtk4::Widget, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
        use gdk::ModifierType as M;
        let mods = state & (M::CONTROL_MASK | M::ALT_MASK | M::SHIFT_MASK);
        let key = keyval.to_lower();
        let copy = match nav_style(self.app) {
            NavStyle::Vim => mods.is_empty() && keyval == gdk::Key::y,
            NavStyle::Emacs => mods == M::ALT_MASK && key == gdk::Key::w,
            _ => mods == M::CONTROL_MASK && key == gdk::Key::c,
        };
        if !copy {
            return glib::Propagation::Proceed;
        }
        if let Some(b) = commit_of(self.selection.selected_item()) {
            copy_commit(self.app, list, &row_ref(&b), Copy::Hash);
        }
        glib::Propagation::Stop
    }
}

fn menu_item(
    menu: &gtk4::Box,
    popover: &gtk4::Popover,
    label: &str,
    hint: Option<&str>,
    on_click: impl Fn() + 'static,
) {
    let btn = gtk4::Button::new();
    btn.set_has_frame(false);
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 24);
    let l = gtk4::Label::new(Some(label));
    l.set_xalign(0.0);
    l.set_hexpand(true);
    row.append(&l);
    if let Some(hint) = hint {
        let key = gtk4::Label::new(Some(hint));
        key.add_css_class("dim-label");
        row.append(&key);
    }
    btn.set_child(Some(&row));
    btn.connect_clicked(glib::clone!(
        #[weak]
        popover,
        move |_| {
            on_click();
            popover.popdown();
        }
    ));
    menu.append(&btn);
}

impl Inner {
    /// A right click on a commit: select it, then its menu
    fn on_cell_menu(&self, gesture: &gtk4::GestureClick, li: &gtk4::ListItem, x: f64, y: f64) {
        let Some(cell) = gesture.widget() else { return };
        let commit = commit_of(li.item());
        let view = cell.ancestor(gtk4::ColumnView::static_type());
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        let (Some(commit), Some(view)) = (commit, view) else { return };
        self.selection.set_selected(li.position());
        view.grab_focus();

        let at = cell
            .compute_point(&view, &graphene::Point::new(x as f32, y as f32))
            .unwrap_or(graphene::Point::new(0.0, 0.0));
        let popover = gtk4::Popover::new();
        popover.set_parent(&view);
        popover.set_has_arrow(false);
        popover.set_position(gtk4::PositionType::Bottom);
        popover.set_pointing_to(Some(&gdk::Rectangle::new(at.x() as i32, at.y() as i32, 1, 1)));
        popover.set_halign(gtk4::Align::Start);

        let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let app = self.app;
        let entries = [
            (tr("Copy Hash"), Some(copy_hash_key(app)), Copy::Hash),
            (tr("Copy Short Hash"), None, Copy::ShortHash),
            (tr("Copy Message"), None, Copy::Message),
        ];
        for (label, hint, kind) in entries {
            let (commit, view) = (commit.clone(), view.clone());
            menu_item(&bx, &popover, &label, hint, move || copy_commit(app, &view, &row_ref(&commit), kind));
        }
        popover.set_child(Some(&bx));
        popover.connect_closed(|popover| {
            let popover = popover.clone();
            glib::idle_add_local_once(move || popover.unparent());
        });
        popover.popup();
    }
}

/// Right click on the cell of a commit (child of li): its menu
fn attach_cell_menu(weak: &Weak<Inner>, child: &gtk4::Widget, li: &gtk4::ListItem) {
    let menu = gtk4::GestureClick::new();
    menu.set_button(gdk::BUTTON_SECONDARY);
    let (weak, li_weak) = (weak.clone(), li.downgrade());
    menu.connect_pressed(move |gesture, _, x, y| {
        if let (Some(inner), Some(li)) = (weak.upgrade(), li_weak.upgrade()) {
            inner.on_cell_menu(gesture, &li, x, y);
        }
    });
    child.add_controller(menu);
}

/// The text columns: which field of the commit they show
#[derive(Clone, Copy, PartialEq)]
enum Field {
    ShortHash,
    Author,
    Date,
}

/// A column of the list from its factory's setup and bind
fn add_factory_column(
    view: &gtk4::ColumnView,
    title: &str,
    setup: impl Fn(&gtk4::ListItem) + 'static,
    bind: impl Fn(&gtk4::ListItem) + 'static,
    unbind: Option<Box<dyn Fn(&gtk4::ListItem)>>,
) -> gtk4::ColumnViewColumn {
    let factory = gtk4::SignalListItemFactory::new();
    factory.connect_setup(move |_, obj| {
        if let Some(li) = obj.downcast_ref::<gtk4::ListItem>() {
            setup(li);
        }
    });
    factory.connect_bind(move |_, obj| {
        if let Some(li) = obj.downcast_ref::<gtk4::ListItem>() {
            bind(li);
        }
    });
    if let Some(unbind) = unbind {
        factory.connect_unbind(move |_, obj| {
            if let Some(li) = obj.downcast_ref::<gtk4::ListItem>() {
                unbind(li);
            }
        });
    }
    let column = gtk4::ColumnViewColumn::new(Some(title), Some(factory));
    view.append_column(&column);
    column
}

/// Column cells: a label showing one GitCommitInfo string field
fn add_column(weak: &Weak<Inner>, view: &gtk4::ColumnView, title: &str, field: Field, css_class: &'static str) {
    let w = weak.clone();
    let column = add_factory_column(
        view,
        title,
        move |li| {
            let label = gtk4::Label::new(None);
            label.set_xalign(0.0);
            label.add_css_class(css_class);
            attach_cell_menu(&w, label.upcast_ref(), li);
            li.set_child(Some(&label));
        },
        move |li| {
            let Some(label) = li.child().and_downcast::<gtk4::Label>() else { return };
            let commit = commit_of(li.item());
            let row = commit.as_ref().map(row_ref);
            let info = row.as_ref().map(|r| &r.info);
            label.set_text(&info.map_or_else(String::new, |ci| {
                text(match field {
                    Field::ShortHash => &ci.short_hash,
                    Field::Author => &ci.author,
                    Field::Date => &ci.date,
                })
            }));
            // The Date column: the full date in its tooltip
            if field == Field::Date {
                label.set_tooltip_text(info.map(GitCommitInfo::exact_date).as_deref());
            }
        },
        None,
    );
    column.set_resizable(true);
    column.set_expand(false);
}

/// Message column: branch/tag pills followed by the commit subject
fn add_message_column(weak: &Weak<Inner>, view: &gtk4::ColumnView) {
    let w = weak.clone();
    let column = add_factory_column(
        view,
        &tr("Message"),
        move |li| {
            let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
            let refs = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
            refs.set_valign(gtk4::Align::Center);
            refs.set_visible(false);
            bx.append(&refs);
            let subject = gtk4::Label::new(None);
            subject.set_xalign(0.0);
            subject.set_ellipsize(pango::EllipsizeMode::End);
            subject.set_hexpand(true);
            subject.add_css_class("git-subject");
            bx.append(&subject);
            attach_cell_menu(&w, bx.upcast_ref(), li);
            li.set_child(Some(&bx));
        },
        |li| {
            let Some(bx) = li.child() else { return };
            let (Some(refs), Some(subject)) =
                (bx.first_child().and_downcast::<gtk4::Box>(), bx.last_child().and_downcast::<gtk4::Label>())
            else {
                return;
            };
            let commit = commit_of(li.item());
            let row = commit.as_ref().map(row_ref);
            populate_refs_box(&refs, row.as_ref().map_or(&[][..], |r| &r.refs[..]), GIT_ROW_MAX_REFS);
            subject.set_text(&row.as_ref().map_or_else(String::new, |r| text(&r.info.subject)));
        },
        Some(Box::new(|li: &gtk4::ListItem| {
            if let Some(refs) = li.child().and_then(|bx| bx.first_child()).and_downcast::<gtk4::Box>() {
                populate_refs_box(&refs, &[], 0);
            }
        })),
    );
    column.set_resizable(true);
    column.set_expand(true);
}

impl GitHistory {
    /// Only the commits that changed path (from the root; None or "": every
    /// commit), with a chip beside the filter
    pub fn set_path(&self, path: Option<&[u8]>) {
        set_path(&self.0, path);
    }
}

fn set_path(inner: &Rc<Inner>, path: Option<&[u8]>) {
    let path = path.filter(|p| !p.is_empty());
    inner.path_chip.set_visible(path.is_some());
    if let Some(p) = path {
        let p = lossy(p);
        inner.path_label.set_text(&p);
        inner.path_label.set_tooltip_text(Some(&p));
    }
    {
        let mut st = inner.state.borrow_mut();
        if st.path.as_deref() == path {
            return;
        }
        st.path = path.map(<[u8]>::to_vec);
        if st.current_root.is_none() {
            return;
        }
        st.wanted = GIT_LOG_PAGE;
    }
    read_when_shown(inner);
}

impl GitHistory {
    /// Cancel the reads running (at exit)
    pub fn cancel(&self) {
        self.0.cancel_reads();
    }

    /// The view's widget
    pub fn widget(&self) -> gtk4::Widget {
        self.0.widget.clone().upcast()
    }
}

impl Inner {
    /// The columns, the keys and the selection of the list of commits
    fn connect_list(
        self: &Rc<Self>,
        tree_view: &gtk4::ColumnView,
        tree_scroll: &gtk4::ScrolledWindow,
        graph_factory: &gtk4::SignalListItemFactory,
        copy_keys: &gtk4::EventControllerKey,
    ) {
        let weak = Rc::downgrade(self);

        let w = weak.clone();
        let id = self.selection.connect_selected_item_notify(move |_| {
            if let Some(inner) = w.upgrade() {
                on_selection_changed(&inner);
            }
        });
        self.selection_handler.replace(Some(id));

        let w = weak.clone();
        copy_keys.connect_key_pressed(move |ctrl, keyval, _, state| match (w.upgrade(), ctrl.widget()) {
            (Some(inner), Some(list)) => inner.on_list_copy_key(&list, keyval, state),
            _ => glib::Propagation::Proceed,
        });

        // Graph column: the lanes and the dot of the commit
        let w = weak.clone();
        graph_factory.connect_setup(move |_, obj| {
            if let Some(li) = obj.downcast_ref::<gtk4::ListItem>() {
                let cell = git_graph_cell_new();
                attach_cell_menu(&w, cell.upcast_ref(), li);
                li.set_child(Some(&cell));
            }
        });
        graph_factory.connect_bind(|_, obj| {
            let Some(li) = obj.downcast_ref::<gtk4::ListItem>() else { return };
            let Some(cell) = li.child() else { return };
            let commit = commit_of(li.item());
            let row = commit.as_ref().map(row_ref);
            git_graph_cell_set_row(&cell, row.as_ref().and_then(|r| r.graph.as_ref()));
        });
        add_column(&weak, tree_view, &tr("Commit"), Field::ShortHash, "git-hash");
        add_message_column(&weak, tree_view);
        add_column(&weak, tree_view, &tr("Author"), Field::Author, "git-author");
        add_column(&weak, tree_view, &tr("Date"), Field::Date, "cell-muted");

        let w = weak.clone();
        tree_scroll.vadjustment().connect_value_changed(move |adj| {
            if let Some(inner) = w.upgrade() {
                on_list_scrolled(&inner, adj);
            }
        });
    }

    /// The path chip, the filter and the All Branches button above the list
    fn connect_head(self: &Rc<Self>, chip_clear: &gtk4::Button, filter: &gtk4::SearchEntry) {
        let weak = Rc::downgrade(self);
        // The cross of the path chip: every commit again
        let w = weak.clone();
        chip_clear.connect_clicked(move |_| {
            if let Some(inner) = w.upgrade() {
                set_path(&inner, None);
            }
        });

        // The All Branches button: the history of every branch, or of HEAD only
        let w = weak.clone();
        self.all_button.connect_toggled(move |button| {
            let Some(inner) = w.upgrade() else { return };
            {
                let mut st = inner.state.borrow_mut();
                let all = button.is_active();
                if all == st.all_branches {
                    return;
                }
                st.all_branches = all;
                if st.current_root.is_none() {
                    return;
                }
                st.wanted = GIT_LOG_PAGE;
            }
            read_when_shown(&inner);
        });

        // The filter changed: read the history again with it (the whole history
        // when needed, on a worker thread)
        let w = weak.clone();
        filter.connect_search_changed(move |entry| {
            let Some(inner) = w.upgrade() else { return };
            let words = git_log_words(entry.text().as_bytes());
            {
                let mut st = inner.state.borrow_mut();
                let same = words == st.words;
                st.words = words;
                if same || st.current_root.is_none() {
                    return;
                }
                st.wanted = GIT_LOG_PAGE;
            }
            read_when_shown(&inner);
        });

        // The view comes on screen: read the history it waits for
        let w = weak.clone();
        self.widget.connect_map(move |_| {
            let Some(inner) = w.upgrade() else { return };
            let read = {
                let mut st = inner.state.borrow_mut();
                let read = st.log_stale && st.current_root.is_some();
                if read {
                    st.log_stale = false;
                }
                read
            };
            if read {
                start_log_read(&inner);
            }
        });

        // a in the view (not in the filter field): every branch or HEAD only
        let keys = gtk4::EventControllerKey::new();
        let w = weak.clone();
        keys.connect_key_pressed(move |ctrl, keyval, _, state| {
            use gdk::ModifierType as M;
            if state.intersects(M::CONTROL_MASK | M::ALT_MASK | M::SHIFT_MASK) || keyval != gdk::Key::a {
                return glib::Propagation::Proceed;
            }
            let focus = ctrl.widget().and_then(|v| v.root()).and_then(|r| r.focus());
            if focus.is_some_and(|f| f.is::<gtk4::Editable>() || f.is::<gtk4::TextView>()) {
                return glib::Propagation::Proceed;
            }
            let Some(inner) = w.upgrade() else { return glib::Propagation::Proceed };
            let all = inner.state.borrow().all_branches;
            inner.all_button.set_active(!all);
            glib::Propagation::Stop
        });
        self.widget.add_controller(keys);
    }
}

/// The path filter: only the commits that changed a file or a folder
fn path_chip_new() -> (gtk4::Box, gtk4::Label, gtk4::Button) {
    let path_chip = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    path_chip.add_css_class("git-path-chip");
    path_chip.set_valign(gtk4::Align::Center);
    path_chip.set_visible(false);
    // TRANSLATORS: before the path whose history the Git tab shows
    let chip_title = gtk4::Label::new(Some(&tr("History of")));
    chip_title.add_css_class("cell-muted");
    path_chip.append(&chip_title);
    let path_label = gtk4::Label::new(None);
    path_label.set_ellipsize(pango::EllipsizeMode::Start);
    path_label.set_max_width_chars(40);
    path_chip.append(&path_label);
    let chip_clear = icon_button("edit-clear", Some(&tr("Show Every Commit")));
    chip_clear.set_has_frame(false);
    chip_clear.set_focus_on_click(false);
    path_chip.append(&chip_clear);
    (path_chip, path_label, chip_clear)
}

/// A new view (`app` the application's data)
pub fn git_history_new(app: App) -> GitHistory {
    // Commit list: newest first, one row per commit
    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let selection = gtk4::SingleSelection::new(Some(store.clone()));
    selection.set_autoselect(false);
    selection.set_selected(INVALID);

    let tree_view = gtk4::ColumnView::new(Some(selection.clone()));
    focus_route::attach_list(app, &tree_view, &selection);
    let copy_keys = gtk4::EventControllerKey::new();
    tree_view.add_controller(copy_keys.clone());
    tree_view.set_widget_name("git-tree");
    tree_view.add_css_class("data-table");
    tree_view.set_show_column_separators(false);

    // TRANSLATORS: the column of the History view drawing the branches and merges
    let graph_title = tr("Graph");
    let graph_factory = gtk4::SignalListItemFactory::new();
    let graph_column = gtk4::ColumnViewColumn::new(Some(&graph_title), Some(graph_factory.clone()));
    graph_column.set_fixed_width(git_graph_cell_column_width(1));
    tree_view.append_column(&graph_column);

    let tree_scroll = gtk4::ScrolledWindow::new();
    tree_scroll.set_hexpand(true);
    tree_scroll.set_vexpand(true);
    tree_scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
    tree_scroll.set_child(Some(&tree_view));
    tree_scroll.set_size_request(-1, 120);

    // Above the list: how many commits, and the filter
    let list_head = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let count_label = gtk4::Label::new(None);
    count_label.set_xalign(0.0);
    count_label.set_ellipsize(pango::EllipsizeMode::End);
    count_label.set_hexpand(true);
    count_label.set_margin_start(12);
    count_label.add_css_class("cell-muted");
    list_head.append(&count_label);
    let (path_chip, path_label, chip_clear) = path_chip_new();
    list_head.append(&path_chip);

    // TRANSLATORS: button of the History view; a toggles it
    let all_button = gtk4::ToggleButton::with_label(&tr("All Branches"));
    all_button
        .set_tooltip_text(Some(&tr("The commits of every branch and tag, not only those of the current branch (a)")));
    all_button.set_focus_on_click(false);
    all_button.set_valign(gtk4::Align::Center);
    list_head.append(&all_button);

    let filter = gtk4::SearchEntry::new();
    filter.set_search_delay(250);
    filter.set_placeholder_text(Some(&tr("Filter the commits")));
    filter.set_tooltip_text(Some(&tr(
        "Only the commits whose message, author or hash hold every word, in the whole history",
    )));
    filter.set_width_chars(24);
    filter.set_margin_top(4);
    filter.set_margin_end(12);
    filter.set_margin_bottom(4);
    focus_route::list_search(app, &tree_view, Some(filter.upcast_ref()));
    list_head.append(&filter);

    let list_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    list_box.append(&list_head);
    list_box.append(&tree_scroll);

    // Bottom: Commit header & diff viewer
    let detail_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    detail_box.set_hexpand(true);
    detail_box.set_vexpand(true);

    let header_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    header_bar.set_widget_name("git-header-bar");
    let header_refs_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    header_refs_box.set_valign(gtk4::Align::Center);
    header_refs_box.set_visible(false);
    header_bar.append(&header_refs_box);
    let header_label = gtk4::Label::new(Some(&tr("Select a commit to view diff")));
    header_label.set_xalign(0.0);
    header_label.set_ellipsize(pango::EllipsizeMode::End);
    header_label.set_hexpand(true);
    header_bar.append(&header_label);

    let detail_buf = gtk4::TextBuffer::new(None);
    let detail_view = gtk4::TextView::with_buffer(&detail_buf);
    detail_view.set_editable(false);
    detail_view.set_cursor_visible(false);
    let paned = gtk4::Paned::new(gtk4::Orientation::Vertical);
    view_text_padding(&detail_view);
    view_monospace(&detail_view, true);
    viewer_background(&detail_view);
    use_thin_handle(&paned);

    let detail_scroll = gtk4::ScrolledWindow::new();
    detail_scroll.set_hexpand(true);
    detail_scroll.set_vexpand(true);
    detail_scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
    detail_scroll.set_child(Some(&detail_view));

    detail_box.append(&header_bar);
    detail_box.append(&detail_scroll);

    // Paned dividing commits table and commit diff
    paned.set_hexpand(true);
    paned.set_vexpand(true);
    paned.set_start_child(Some(&list_box));
    paned.set_resize_start_child(true);
    paned.set_shrink_start_child(false);
    paned.set_end_child(Some(&detail_box));
    paned.set_resize_end_child(true);
    paned.set_shrink_end_child(false);
    paned.set_position(220);

    let inner = Rc::new(Inner {
        app,
        widget: paned.clone(),
        store,
        selection: selection.clone(),
        selection_handler: RefCell::new(None),
        count_label,
        path_chip,
        path_label,
        header_refs_box,
        header_label,
        detail_buf,
        graph_column,
        all_button: all_button.clone(),
        state: RefCell::new(State {
            words: None,
            path: None,
            current_root: None,
            selected_hash: None,
            cancellable: None,
            show_cancellable: None,
            log_stale: false,
            reading: false,
            reading_more: false,
            more: false,
            wanted: GIT_LOG_PAGE,
            graph: None,
            graph_lanes: 0,
            all_branches: false,
        }),
    });
    inner.connect_list(&tree_view, &tree_scroll, &graph_factory, &copy_keys);
    inner.connect_head(&chip_clear, &filter);
    GitHistory(inner)
}
