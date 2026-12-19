//! The Stashes & Tags view of the Git tab (git/git_stash_view.rs): a
//! list in two foldable groups, the stashes (name, message, date) and the
//! tags (name, subject, short hash, date; a tooltip says annotated or
//! lightweight), and below the content of the entry selected (a stash's
//! patch, a tag's message and commit: git_diff_text). Read on a worker
//! thread each time the view comes on screen, and on a reload while shown.
//! Right click: copy the name, hash or message.
//!
//! Written with gtk4-rs; the rows are `glib::BoxedAnyObject`s of `Item`.

use crate::core::app_events::app_notice;
use crate::core::app_types::AppData;
use crate::gettext::tr;
use crate::git::git_diff_text::{git_diff_text_cut, git_diff_text_show, GIT_DIFF_MAX_LINES};
use crate::git::git_stash_tags::{git_read_stashes, git_read_tags, git_show_stash, git_show_tag, GitStashInfo,
                                 GitTagInfo};
use crate::git::git_utils::git_relative_date;
use crate::glib::printf_strs;
use crate::theme::text_style::{apply_viewer_background, set_view_monospace, set_view_text_padding};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::focus_route::focus_route_attach_list;
use crate::widgets::panels::{app_nav_style, paned_use_thin_handle, NAV_STYLE_EMACS, NAV_STYLE_VIM};
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib, graphene, pango};
use std::cell::{Cell, Ref, RefCell};
use std::rc::{Rc, Weak};

const INVALID: u32 = gtk4::INVALID_LIST_POSITION;

/// The groups of the list, in their order
const GROUP_STASHES: usize = 0;
const GROUP_TAGS: usize = 1;
const GROUP_COUNT: usize = 2;

/// A row: a group (its entries in children), a stash or a tag
enum Item {
    Group { group: usize, children: gio::ListStore },
    Stash(GitStashInfo),
    Tag(GitTagInfo),
}

impl Item {
    fn group(&self) -> usize {
        match self {
            Item::Group { group, .. } => *group,
            Item::Stash(_) => GROUP_STASHES,
            Item::Tag(_) => GROUP_TAGS,
        }
    }

    fn is_group(&self) -> bool {
        matches!(self, Item::Group { .. })
    }

    /// The name of an entry ("stash@{0}", "v1.0")
    fn name(&self) -> Option<String> {
        match self {
            Item::Group { .. } => None,
            Item::Stash(s) => Some(s.name.to_string_lossy().into_owned()),
            Item::Tag(t) => Some(t.name.to_string_lossy().into_owned()),
        }
    }
}

fn text(c: &std::ffi::CStr) -> String {
    c.to_string_lossy().into_owned()
}

fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// The row object of a list position or a tree row
fn boxed_of(row: &gtk4::TreeListRow) -> Option<glib::BoxedAnyObject> {
    row.item().and_downcast::<glib::BoxedAnyObject>()
}

fn item_ref(b: &glib::BoxedAnyObject) -> Ref<'_, Item> {
    b.borrow::<Item>()
}

fn group_title(group: usize) -> String {
    // TRANSLATORS: the groups of the Stashes & Tags view of the Git tab
    if group == GROUP_STASHES {
        tr_text("Stashes")
    } else {
        tr_text("Tags")
    }
}

/// The Stashes & Tags view (a handle: clones share it)
#[derive(Clone)]
pub struct GitStashView(Rc<Inner>);

struct Inner {
    app: *mut AppData,
    /// the view
    widget: gtk4::Paned,
    /// rows of each group holding entries, their entries below
    groups: gio::ListStore,
    /// the groups and, unfolded, their entries
    tree: gtk4::TreeListModel,
    /// over tree (GtkTreeListRow items)
    selection: gtk4::SingleSelection,
    selection_handler: RefCell<Option<glib::SignalHandlerId>>,
    /// each group's state, kept across reads
    unfolded: Cell<[bool; GROUP_COUNT]>,
    /// "notify::expanded" of the group rows bound, disconnected at unbind
    expanded_handlers: RefCell<Vec<(glib::WeakRef<gtk4::TreeListRow>, glib::SignalHandlerId)>>,
    /// above the list when it has something to say: reading, none, unreadable
    summary_label: gtk4::Label,
    /// the entry whose content is shown
    header_label: gtk4::Label,
    /// its content
    detail_buf: gtk4::TextBuffer,
    /// repository shown
    root: RefCell<Option<Vec<u8>>>,
    /// entry selected (kept across reads)
    selected_name: RefCell<Option<String>>,
    selected_group: Cell<usize>,
    /// the read of the lists
    cancellable: RefCell<Option<gio::Cancellable>>,
    /// the content of the selected entry
    show_cancellable: RefCell<Option<gio::Cancellable>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.cancel_reads();
    }
}

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css_str(CSS);
}

/// Age of time, as in the History ("3 days ago")
fn relative_date(time: i64) -> String {
    if time > 0 {
        text(&git_relative_date(glib::real_time() / 1_000_000 - time))
    } else {
        String::new()
    }
}

/// time in full, in the local time zone ("2026-11-21 08:19")
fn exact_date(time: i64) -> String {
    if time <= 0 {
        return String::new();
    }
    glib::DateTime::from_unix_local(time)
        .ok()
        .and_then(|t| t.format("%Y-%m-%d %H:%M").ok())
        .map_or_else(String::new, |t| t.to_string())
}

fn nav_style(app: *mut AppData) -> i32 {
    // SAFETY: the application (step 6)
    unsafe { app_nav_style(app) }
}

impl Inner {
    fn cancel_show(&self) {
        if let Some(c) = self.show_cancellable.take() {
            c.cancel();
        }
    }

    fn cancel_reads(&self) {
        self.cancel_show();
        if let Some(c) = self.cancellable.take() {
            c.cancel();
        }
    }

    /// Above the list, only when the list does not say it; None hides the
    /// line
    fn show_summary(&self, text: Option<&str>) {
        self.summary_label.set_text(text.unwrap_or(""));
        self.summary_label.set_visible(text.is_some());
    }

    /// The tree row at position
    fn row_at(&self, position: u32) -> Option<gtk4::TreeListRow> {
        self.selection.item(position).and_downcast::<gtk4::TreeListRow>()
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

    /// Above the content: the name, the message and the dates of item
    fn show_header(&self, item: &Item) {
        let (message, time) = match item {
            Item::Stash(s) => (&s.message, s.time),
            Item::Tag(t) => (&t.subject, t.time),
            Item::Group { .. } => return,
        };
        // TRANSLATORS: above the content of a stash or a tag: its name, its
        // message, the relative date ("2 days ago") and the full date
        // ("2026-11-21 08:19")
        let format = tr("%s  •  %s  (%s, %s)");
        let name = item.name().unwrap_or_default();
        let t = printf_strs(&format, &[name.as_bytes(), message.to_bytes(), relative_date(time).as_bytes(),
                                       exact_date(time).as_bytes()]);
        self.header_label.set_text(&String::from_utf8_lossy(&t));
    }

    /// The row to select after a read: the entry selected before if still
    /// shown, else the first entry shown, else the first group
    fn row_to_select(&self) -> u32 {
        let n = self.selection.n_items();
        let selected_name = self.selected_name.borrow().clone();
        let mut first_entry = INVALID;
        for i in 0..n {
            let Some(b) = self.row_at(i).and_then(|r| boxed_of(&r)) else { continue };
            let item = item_ref(&b);
            let entry = !item.is_group();
            if entry && item.group() == self.selected_group.get() && item.name() == selected_name {
                return i;
            }
            if entry && first_entry == INVALID {
                first_entry = i;
            }
        }
        if first_entry != INVALID {
            first_entry
        } else if n > 0 {
            0
        } else {
            INVALID
        }
    }

    /// Unfold or fold each group as it was
    fn restore_folding(&self) {
        for i in 0..self.groups.n_items() {
            let Some(row) = self.tree.child_row(i) else { continue };
            if let Some(b) = boxed_of(&row) {
                let group = item_ref(&b).group();
                row.set_expanded(self.unfolded.get()[group]);
            }
        }
    }

    fn clear_detail(&self) {
        self.header_label.set_text("");
        self.detail_buf.set_text("");
    }
}

fn on_selection_changed(inner: &Rc<Inner>) {
    let b = inner.selection.selected_item().and_downcast::<gtk4::TreeListRow>().and_then(|r| boxed_of(&r));
    inner.cancel_show();
    let Some(b) = b else { return };
    let Some(root) = inner.root.borrow().clone() else { return };
    let item = item_ref(&b);
    if let Item::Group { group, .. } = &*item {
        // A group: its title, and what Enter does on it
        inner.header_label.set_text(&group_title(*group));
        inner.detail_buf.set_text(&tr_text("Enter or a click folds or unfolds the group."));
        return;
    }
    inner.selected_name.replace(item.name());
    inner.selected_group.set(item.group());
    inner.show_header(&item);

    enum Show {
        Stash(Vec<u8>, Option<Vec<u8>>),
        Tag(Vec<u8>),
    }
    let what = match &*item {
        Item::Stash(st) => Show::Stash(st.hash.to_bytes().to_vec(), st.untracked_hash.as_ref().map(|u| u.to_bytes().to_vec())),
        Item::Tag(t) => Show::Tag(t.name.to_bytes().to_vec()),
        Item::Group { .. } => return,
    };
    drop(item);
    let c = gio::Cancellable::new();
    inner.show_cancellable.replace(Some(c.clone()));
    let weak = Rc::downgrade(inner);
    glib::MainContext::default().spawn_local(async move {
        let shown = gio::spawn_blocking(move || {
            let text = match what {
                Show::Tag(name) => git_show_tag(&root, &name),
                Show::Stash(hash, untracked) => git_show_stash(&root, &hash, untracked.as_deref()),
            };
            text.map(|t| git_diff_text_cut(&t, GIT_DIFF_MAX_LINES))
        })
        .await;
        // cancelled: another entry, a new read or exit
        let (Ok(text), false, Some(inner)) = (shown, c.is_cancelled(), weak.upgrade()) else { return };
        match text {
            None => inner.detail_buf.set_text(&tr_text("This entry cannot be read.")),
            Some(t) => git_diff_text_show(&inner.detail_buf, &t),
        }
    });
}

/// A group holding entries, None when there are none
fn group_of(group: usize, entries: Vec<Item>) -> Option<glib::BoxedAnyObject> {
    if entries.is_empty() {
        return None;
    }
    let children = gio::ListStore::new::<glib::BoxedAnyObject>();
    for e in entries {
        children.append(&glib::BoxedAnyObject::new(e));
    }
    Some(glib::BoxedAnyObject::new(Item::Group { group, children }))
}

fn on_read_done(inner: &Rc<Inner>, stashes: Option<Vec<GitStashInfo>>, tags: Option<Vec<GitTagInfo>>) {
    let readable = stashes.is_some() && tags.is_some();
    let none = readable && stashes.as_ref().is_some_and(Vec::is_empty) && tags.as_ref().is_some_and(Vec::is_empty);
    let items: Vec<glib::BoxedAnyObject> = [
        group_of(GROUP_STASHES, stashes.unwrap_or_default().into_iter().map(Item::Stash).collect()),
        group_of(GROUP_TAGS, tags.unwrap_or_default().into_iter().map(Item::Tag).collect()),
    ]
    .into_iter()
    .flatten()
    .collect();

    inner.block_selection(true);
    inner.groups.splice(0, inner.groups.n_items(), &items);
    inner.restore_folding();
    inner.selection.set_selected(INVALID);
    inner.block_selection(false);

    inner.show_summary(if !readable {
        Some(tr_text("The stashes and tags of this repository cannot be read."))
    } else if none {
        Some(tr_text("No stash and no tag in this repository"))
    } else {
        None
    }
    .as_deref());
    let row = inner.row_to_select();
    if row != INVALID {
        inner.selection.set_selected(row); // shows its content
    } else {
        inner.selected_name.replace(None);
        inner.clear_detail();
    }
}

fn start_read(inner: &Rc<Inner>) {
    inner.cancel_reads();
    let Some(root) = inner.root.borrow().clone() else { return };
    let c = gio::Cancellable::new();
    inner.cancellable.replace(Some(c.clone()));
    if inner.groups.n_items() == 0 {
        inner.show_summary(Some(&tr_text("Reading the stashes and tags…")));
    }
    let weak = Rc::downgrade(inner);
    glib::MainContext::default().spawn_local(async move {
        let read = gio::spawn_blocking(move || (git_read_stashes(&root), git_read_tags(&root))).await;
        // cancelled: a newer read, or exit
        let (Ok((stashes, tags)), false, Some(inner)) = (read, c.is_cancelled(), weak.upgrade()) else { return };
        on_read_done(&inner, stashes, tags);
    });
}

/// Show the stashes and tags of the repository at root (None: none); read
/// again when shown
pub fn git_stash_view_set_root(v: &GitStashView, root: Option<&[u8]>) {
    let inner = &v.0;
    let changed = inner.root.borrow().as_deref() != root;
    if changed {
        inner.cancel_reads();
        inner.root.replace(root.map(<[u8]>::to_vec));
        inner.selected_name.replace(None);
        inner.groups.remove_all();
        inner.clear_detail();
    }
    // Hidden: read when it comes on screen
    if root.is_some() && inner.widget.is_mapped() {
        start_read(inner);
    }
}

// --- Folding

/// Fold or unfold the group of row (unfold: 1, 0; -1: the other way)
fn fold(row: &gtk4::TreeListRow, unfold: i32) {
    if !row.is_expandable() {
        return;
    }
    row.set_expanded(if unfold < 0 { !row.is_expanded() } else { unfold != 0 });
}

// --- Copying

#[derive(Clone, Copy, PartialEq)]
enum Copy {
    Name,
    Hash,
    Message,
}

/// Copy a field of item to the clipboard, with a notice
fn copy_item(app: *mut AppData, on: &gtk4::Widget, item: &Item, kind: Copy) {
    let (hash, message) = match item {
        Item::Stash(s) => (Some(text(&s.hash)), text(&s.message)),
        Item::Tag(t) => (t.hash.as_deref().map(text), text(&t.message)),
        Item::Group { .. } => return,
    };
    let name = item.name().unwrap_or_default();
    let copied = match kind {
        Copy::Name => Some(name.clone()),
        Copy::Hash => hash,
        Copy::Message => Some(message),
    };
    let Some(copied) = copied.filter(|t| !t.is_empty()) else { return };
    on.clipboard().set_text(&copied);
    let msg = if kind == Copy::Message {
        // TRANSLATORS: %s is the name of a stash or a tag
        let format = tr("Copied the message of %s");
        printf_strs(&format, &[name.as_bytes()])
    } else {
        let format = tr("Copied “%s”");
        printf_strs(&format, &[copied.as_bytes()])
    };
    let msg = crate::glib::cstring(&msg);
    // SAFETY: the application (step 6), a C string
    unsafe { app_notice(app, msg.as_ptr(), 0) };
}

/// The key that copies the name in the current mode (shown in the menu)
fn copy_key(app: *mut AppData) -> &'static str {
    match nav_style(app) {
        NAV_STYLE_VIM => "y",
        NAV_STYLE_EMACS => "M-w",
        _ => "Ctrl+C",
    }
}

/// The selected entry, None for none or a group
fn selected_entry(inner: &Inner) -> Option<glib::BoxedAnyObject> {
    let b = inner.selection.selected_item().and_downcast::<gtk4::TreeListRow>().and_then(|r| boxed_of(&r))?;
    let group = item_ref(&b).is_group();
    (!group).then_some(b)
}

/// In the list, after the navigation keys (focus_route_attach_list()), which
/// leave these to it: Left folds the group (on an entry: goes to its group),
/// Right unfolds it (h / l in Vim mode, C-b / C-f in Emacs mode); Ctrl+C
/// (y, M-w) copies the name of the entry
fn on_list_key(inner: &Inner, list: &gtk4::Widget, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    use gdk::ModifierType as M;
    let mods = state & (M::CONTROL_MASK | M::ALT_MASK | M::SHIFT_MASK);
    let key = keyval.to_lower();
    let none = mods.is_empty();
    let mut dir = 0; // -1: fold, 1: unfold
    if none && (keyval == gdk::Key::Left || keyval == gdk::Key::KP_Left) {
        dir = -1;
    }
    if none && (keyval == gdk::Key::Right || keyval == gdk::Key::KP_Right) {
        dir = 1;
    }
    let copy;
    match nav_style(inner.app) {
        NAV_STYLE_VIM => {
            if none && keyval == gdk::Key::h {
                dir = -1;
            }
            if none && keyval == gdk::Key::l {
                dir = 1;
            }
            copy = none && keyval == gdk::Key::y;
        }
        NAV_STYLE_EMACS => {
            if mods == M::CONTROL_MASK && key == gdk::Key::b {
                dir = -1;
            }
            if mods == M::CONTROL_MASK && key == gdk::Key::f {
                dir = 1;
            }
            copy = mods == M::ALT_MASK && key == gdk::Key::w;
        }
        _ => copy = mods == M::CONTROL_MASK && key == gdk::Key::c,
    }
    if copy {
        if let Some(b) = selected_entry(inner) {
            copy_item(inner.app, list, &item_ref(&b), Copy::Name);
        }
        return glib::Propagation::Stop;
    }
    if dir == 0 {
        return glib::Propagation::Proceed;
    }
    let Some(row) = inner.selection.selected_item().and_downcast::<gtk4::TreeListRow>() else {
        return glib::Propagation::Stop;
    };
    if row.is_expandable() {
        fold(&row, (dir > 0) as i32);
    } else if dir < 0 {
        if let Some(parent) = row.parent() {
            // the entry's group
            inner.selection.set_selected(parent.position());
        }
    }
    glib::Propagation::Stop
}

fn menu_item(menu: &gtk4::Box, popover: &gtk4::Popover, label: &str, hint: Option<&str>,
             on_click: impl Fn() + 'static) {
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
    btn.connect_clicked(glib::clone!(#[weak] popover, move |_| {
        on_click();
        popover.popdown();
    }));
    menu.append(&btn);
}

/// A right click on an entry: select it, then its menu
fn on_row_menu(inner: &Inner, gesture: &gtk4::GestureClick, li: &gtk4::ListItem, x: f64, y: f64) {
    let Some(bx) = gesture.widget() else { return };
    let list = bx.ancestor(gtk4::ListView::static_type());
    let b = li.item().and_downcast::<gtk4::TreeListRow>().and_then(|r| boxed_of(&r));
    gesture.set_state(gtk4::EventSequenceState::Claimed);
    let (Some(b), Some(list)) = (b, list) else { return };
    if item_ref(&b).is_group() {
        return;
    }
    inner.selection.set_selected(li.position());
    list.grab_focus();

    let at = bx.compute_point(&list, &graphene::Point::new(x as f32, y as f32)).unwrap_or(graphene::Point::new(0.0, 0.0));
    let popover = gtk4::Popover::new();
    popover.set_parent(&list);
    popover.set_has_arrow(false);
    popover.set_position(gtk4::PositionType::Bottom);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(at.x() as i32, at.y() as i32, 1, 1)));
    popover.set_halign(gtk4::Align::Start);

    let menu = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    let app = inner.app;
    let entries = [(tr_text("Copy Name"), Some(copy_key(app)), Copy::Name), (tr_text("Copy Hash"), None, Copy::Hash),
                   (tr_text("Copy Message"), None, Copy::Message)];
    for (label, hint, kind) in entries {
        let (b, list) = (b.clone(), list.clone());
        menu_item(&menu, &popover, &label, hint, move || copy_item(app, &list, &item_ref(&b), kind));
    }
    popover.set_child(Some(&menu));
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    });
    popover.popup();
}

// --- Rows: name, message, short hash (a tag), date

fn row_label(bx: &gtk4::Box, css_class: Option<&str>) -> gtk4::Label {
    let label = gtk4::Label::new(None);
    label.set_xalign(0.0);
    if let Some(css_class) = css_class {
        label.add_css_class(css_class);
    }
    bx.append(&label);
    label
}

fn on_row_setup(weak: &Weak<Inner>, li: &gtk4::ListItem) {
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 10);
    bx.set_hexpand(true); // the whole row takes the click, even a group's
    let click = gtk4::GestureClick::new();
    click.set_button(gdk::BUTTON_PRIMARY);
    // Before the row's own click, which would only select the group
    click.set_propagation_phase(gtk4::PropagationPhase::Capture);
    // A click on a group row folds or unfolds it (the press is the row's: a
    // double click does not fold it back)
    let li_weak = li.downgrade();
    click.connect_pressed(move |gesture, n_press, _, _| {
        let row = li_weak.upgrade().and_then(|li| li.item()).and_downcast::<gtk4::TreeListRow>();
        let Some(row) = row.filter(|r| r.is_expandable()) else { return }; // an entry: the list selects it
        gesture.set_state(gtk4::EventSequenceState::Claimed);
        if n_press == 1 {
            fold(&row, -1);
        }
    });
    bx.add_controller(click);
    let menu = gtk4::GestureClick::new();
    menu.set_button(gdk::BUTTON_SECONDARY);
    let (weak, li_weak) = (weak.clone(), li.downgrade());
    menu.connect_pressed(move |gesture, _, x, y| {
        if let (Some(inner), Some(li)) = (weak.upgrade(), li_weak.upgrade()) {
            on_row_menu(&inner, gesture, &li, x, y);
        }
    });
    bx.add_controller(menu);
    row_label(&bx, Some("git-name"));
    let message = row_label(&bx, None);
    message.set_ellipsize(pango::EllipsizeMode::End);
    message.set_hexpand(true);
    row_label(&bx, Some("git-hash"));
    row_label(&bx, Some("git-dim"));
    let expander = gtk4::TreeExpander::new();
    expander.set_hexpand(true);
    expander.set_indent_for_icon(true);
    expander.set_child(Some(&bx));
    li.set_child(Some(&expander));
}

fn on_row_bind(weak: &Weak<Inner>, li: &gtk4::ListItem) {
    let Some(row) = li.item().and_downcast::<gtk4::TreeListRow>() else { return };
    let Some(expander) = li.child().and_downcast::<gtk4::TreeExpander>() else { return };
    expander.set_list_row(Some(&row));
    let labels: Vec<gtk4::Label> = {
        let mut out = Vec::new();
        let mut w = expander.child().and_then(|bx| bx.first_child());
        while let Some(c) = w {
            w = c.next_sibling();
            out.extend(c.downcast::<gtk4::Label>().ok());
        }
        out
    };
    let [name, message, hash, date] = labels.as_slice() else { return };
    let Some(b) = boxed_of(&row) else { return };
    let item = item_ref(&b);

    let group = item.is_group();
    message.set_visible(!group);
    date.set_visible(!group);
    hash.set_visible(matches!(&*item, Item::Tag(t) if t.short_hash.is_some()));
    match &*item {
        Item::Group { group, children } => {
            // A group: its title and how many entries, folded or unfolded
            name.remove_css_class("git-name");
            name.add_css_class("git-group");
            name.set_tooltip_text(Some(&tr_text("Click or Enter: fold or unfold")));
            name.set_text(&format!("{} ({})", group_title(*group), children.n_items()));
            // A group folded or unfolded (arrow, click, keys): kept for the next reads
            let w = weak.clone();
            let id = row.connect_notify_local(Some("expanded"), move |row, _| {
                let Some(inner) = w.upgrade() else { return };
                if let Some(b) = boxed_of(row) {
                    let item = item_ref(&b);
                    if item.is_group() {
                        let mut u = inner.unfolded.get();
                        u[item.group()] = row.is_expanded();
                        inner.unfolded.set(u);
                    }
                }
            });
            if let Some(inner) = weak.upgrade() {
                inner.expanded_handlers.borrow_mut().push((row.downgrade(), id));
            }
            return;
        }
        Item::Stash(s) => {
            name.set_tooltip_text(None);
            message.set_text(&text(&s.message));
            message.set_tooltip_text(Some(&text(&s.message)));
        }
        Item::Tag(t) => {
            name.set_tooltip_text(Some(&if t.annotated { tr_text("Annotated tag") } else { tr_text("Lightweight tag") }));
            message.set_text(&text(&t.subject));
            message.set_tooltip_text(Some(&text(&t.message)));
            hash.set_text(&t.short_hash.as_deref().map(text).unwrap_or_default());
        }
    }
    name.remove_css_class("git-group");
    name.add_css_class("git-name");
    name.set_text(&item.name().unwrap_or_default());
    let time = match &*item {
        Item::Stash(s) => s.time,
        Item::Tag(t) => t.time,
        Item::Group { .. } => return,
    };
    date.set_text(&relative_date(time));
    date.set_tooltip_text(Some(&exact_date(time)));
}

fn on_row_unbind(weak: &Weak<Inner>, li: &gtk4::ListItem) {
    if let (Some(row), Some(inner)) = (li.item().and_downcast::<gtk4::TreeListRow>(), weak.upgrade()) {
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
    if let Some(expander) = li.child().and_downcast::<gtk4::TreeExpander>() {
        expander.set_list_row(None);
    }
}

/// Cancel the reads running (at exit)
pub fn git_stash_view_cancel(v: &GitStashView) {
    v.0.cancel_reads();
}

/// The view's widget
pub fn git_stash_view_widget(v: &GitStashView) -> gtk4::Widget {
    v.0.widget.clone().upcast()
}

/// A new view (`app` the application's data)
pub fn git_stash_view_new(app: *mut AppData) -> GitStashView {
    ensure_css();
    let groups = gio::ListStore::new::<glib::BoxedAnyObject>();
    // the entries of a group, none below an entry
    let tree = gtk4::TreeListModel::new(groups.clone(), false, false, |obj| {
        let b = obj.downcast_ref::<glib::BoxedAnyObject>()?;
        match &*item_ref(b) {
            Item::Group { children, .. } => Some(children.clone().upcast()),
            _ => None,
        }
    });
    let selection = gtk4::SingleSelection::new(Some(tree.clone()));
    selection.set_autoselect(false);
    selection.set_can_unselect(true);

    let list = gtk4::ListView::new(Some(selection.clone()), None::<gtk4::ListItemFactory>);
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

    // Below: the entry and its content
    let header_bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    header_bar.set_widget_name("git-header-bar");
    let header_label = gtk4::Label::new(None);
    header_label.set_xalign(0.0);
    header_label.set_ellipsize(pango::EllipsizeMode::End);
    header_label.set_hexpand(true);
    header_bar.append(&header_label);

    let detail_buf = gtk4::TextBuffer::new(None);
    let detail_view = gtk4::TextView::with_buffer(&detail_buf);
    detail_view.set_editable(false);
    detail_view.set_cursor_visible(false);
    let detail_scroll = gtk4::ScrolledWindow::new();
    detail_scroll.set_vexpand(true);
    detail_scroll.set_policy(gtk4::PolicyType::Automatic, gtk4::PolicyType::Automatic);
    detail_scroll.set_child(Some(&detail_view));

    let detail_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    detail_box.append(&header_bar);
    detail_box.append(&detail_scroll);

    let paned = gtk4::Paned::new(gtk4::Orientation::Vertical);
    // SAFETY: live widgets
    unsafe {
        let view: *mut gtk4::ffi::GtkWidget = detail_view.upcast_ref::<gtk4::Widget>().as_ptr();
        set_view_text_padding(view);
        set_view_monospace(view, 1);
        apply_viewer_background(view);
        paned_use_thin_handle(paned.upcast_ref::<gtk4::Widget>().as_ptr());
    }
    paned.set_hexpand(true);
    paned.set_vexpand(true);
    paned.set_start_child(Some(&list_box));
    paned.set_shrink_start_child(false);
    paned.set_end_child(Some(&detail_box));
    paned.set_shrink_end_child(false);
    paned.set_position(220);

    let inner = Rc::new(Inner {
        app,
        widget: paned.clone(),
        groups,
        tree,
        selection: selection.clone(),
        selection_handler: RefCell::new(None),
        unfolded: Cell::new([true; GROUP_COUNT]),
        expanded_handlers: RefCell::new(Vec::new()),
        summary_label,
        header_label,
        detail_buf,
        root: RefCell::new(None),
        selected_name: RefCell::new(None),
        selected_group: Cell::new(GROUP_STASHES),
        cancellable: RefCell::new(None),
        show_cancellable: RefCell::new(None),
    });
    let weak = Rc::downgrade(&inner);

    let w = weak.clone();
    let id = selection.connect_selected_item_notify(move |_| {
        if let Some(inner) = w.upgrade() {
            on_selection_changed(&inner);
        }
    });
    inner.selection_handler.replace(Some(id));

    let factory = gtk4::SignalListItemFactory::new();
    let w = weak.clone();
    factory.connect_setup(move |_, obj| {
        if let Some(li) = obj.downcast_ref::<gtk4::ListItem>() {
            on_row_setup(&w, li);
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
    list.set_factory(Some(&factory));
    let keys = gtk4::EventControllerKey::new();
    let w = weak.clone();
    keys.connect_key_pressed(move |ctrl, keyval, _, state| match (w.upgrade(), ctrl.widget()) {
        (Some(inner), Some(list)) => on_list_key(&inner, &list, keyval, state),
        _ => glib::Propagation::Proceed,
    });
    list.add_controller(keys);
    list.set_widget_name("git-stash-tags");
    list.set_tooltip_text(Some(&tr_text("Enter: fold or unfold the group; right click: copy")));
    // Enter or a double click on a group: fold or unfold it
    let w = weak.clone();
    list.connect_activate(move |_, position| {
        if let Some(row) = w.upgrade().and_then(|inner| inner.row_at(position)) {
            fold(&row, -1);
        }
    });
    // SAFETY: the application (step 6); a live list and its selection
    unsafe {
        use gtk4::glib::translate::ToGlibPtr;
        focus_route_attach_list(app, list.upcast_ref::<gtk4::Widget>().as_ptr(), selection.to_glib_none().0);
    }

    // The view comes on screen: a stash or a tag may have been made in a
    // terminal, read again
    let w = weak.clone();
    paned.connect_map(move |_| {
        if let Some(inner) = w.upgrade() {
            if inner.root.borrow().is_some() {
                start_read(&inner);
            }
        }
    });
    GitStashView(inner)
}

const CSS: &std::ffi::CStr = c"#git-stash-tags label.git-name { color: @fg_strong; font-family: @font_code; }#git-stash-tags label.git-dim { color: @fg_subtle; }#git-stash-tags label.git-hash { color: @fg_subtle; font-family: @font_code; }#git-stash-tags label.git-group { color: @fg_strong; font-weight: 600; }#git-stash-tags > row { padding: 1px 10px 1px 4px; }#git-stash-tags { background-color: @bg_view; color: @fg; }#git-stash-tags > row:hover { background-color: @bg_hover; }#git-stash-tags > row:selected { background-color: @bg_selected; color: @fg_bright; }#git-stash-tags > row:selected:backdrop { background-color: @bg_selected_inactive; }#git-stash-tags > row:selected label { color: @fg_bright; }";
