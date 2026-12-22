//! Explorer tree view (explorer/explorer_tree.rs): a GtkListView over a
//! GtkTreeListModel of ExplorerRow, its signals "selection-changed",
//! "row-toggled" and "row-activated". Row positions count visible rows
//! only. Returned rows are borrowed: they live as long as they stay in the
//! tree.
//!
//! The type ExplorerTree is a glib-rs subclass written on gtk4-rs, its data
//! in a RefCell; the `extern "C"` functions are thin wrappers over its safe
//! API, for the callers still holding raw pointers.

use crate::explorer::explorer_row::{explorer_row_get_type, ExplorerRow, RowObj};
use crate::theme::icons::{file_type_image, file_type_image_update, glyph_image_update};
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::subclass::Signal;
use gtk4::glib::translate::{from_glib, from_glib_none, IntoGlib, ToGlibPtr};
use gtk4::prelude::*;
use gtk4::{gdk, glib};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;
use std::sync::OnceLock;

type Gboolean = glib::ffi::gboolean;
type Row = *mut ExplorerRow;
const FALSE: Gboolean = 0;

/// The widgets of a list item (its GtkTreeExpander's content) and what it
/// shows now
struct Item {
    icon: gtk4::Image,
    name: gtk4::Label,
    badge: gtk4::Label,
    /// the row bound, and its "changed" handler
    row: Option<(RowObj, glib::SignalHandlerId)>,
    /// the list row bound, and its "notify::expanded" handler
    list_row: Option<(gtk4::TreeListRow, glib::SignalHandlerId)>,
}

#[derive(Default)]
struct TreeData {
    root: Option<RowObj>,
    /// owned by the selection too
    model: Option<gtk4::TreeListModel>,
    selection: Option<gtk4::SingleSelection>,
    selection_handler: Option<glib::SignalHandlerId>,
    /// GtkListView
    view: Option<gtk4::ListView>,
    /// restores the selection on collapse
    last_selected: Option<RowObj>,
    /// row expanded/collapsed by set_expanded()
    toggling: Option<RowObj>,
    /// held while a swapped-in scroll position waits for layout
    scroll_clock: Option<(gdk::FrameClock, glib::SignalHandlerId)>,
    pending_scroll: f64,
    /// the list items' widgets, by their expander
    items: HashMap<gtk4::TreeExpander, Item>,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct ExplorerTree {
        pub(super) d: RefCell<TreeData>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ExplorerTree {
        const NAME: &'static str = "ExplorerTree";
        type Type = super::ExplorerTreeObj;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for ExplorerTree {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                // SAFETY: the type of ExplorerRow, registered
                let row: glib::Type = unsafe { from_glib(explorer_row_get_type()) };
                vec![Signal::builder("selection-changed").run_last().build(),
                     Signal::builder("row-toggled").param_types([row, bool::static_type()]).run_last().build(),
                     Signal::builder("row-activated").param_types([row]).run_last().build()]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj().init();
        }

        fn dispose(&self) {
            self.obj().dispose_data();
        }
    }
}

glib::wrapper! {
    pub struct ExplorerTreeObj(ObjectSubclass<imp::ExplorerTree>);
}

/// An ExplorerTree as C sees it
pub type Tree = *mut c_void;

/// explorer_tree_get_type()
pub extern "C" fn explorer_tree_get_type() -> glib::ffi::GType {
    ExplorerTreeObj::static_type().into_glib()
}

// --- Row widgets -----------------------------------------------------------

/// CSS class colouring the name for a git status badge (theme.c), None for
/// the default colour. A class, not markup, so selected rows can turn white.
const GIT_CLASSES: [&str; 5] = ["git-modified", "git-added", "git-deleted", "git-conflict", "git-renamed"];

fn git_status_class(badge: &[u8]) -> Option<&'static str> {
    if badge.is_empty() {
        return None;
    }
    let has = |n: &[u8]| badge.windows(n.len()).any(|w| w == n);
    if has(b">M<") {
        return Some("git-modified");
    }
    if has(b">U<") {
        return Some("git-added"); // untracked
    }
    if has(b">A<") {
        return Some("git-added");
    }
    if has(b">D<") {
        return Some("git-deleted");
    }
    if has(b">!<") {
        return Some("git-conflict");
    }
    if has(b">R<") {
        return Some("git-renamed");
    }
    None
}

/// Rows whose badge (a target, an address) follows the name in its label
const INLINE_BADGE_TYPES: [&str; 7] = ["bookmark", "remote", "local_machine", "disk", "remote_disk", "wsl_distro", "container"];

/// Name (coloured by git status) and badge. Bookmarks and remote machines show
/// their target / address right after the name in the same label, so the name
/// keeps priority and the target uses all the remaining width; other badges
/// (git status, counts, note type) are short and drawn at the right.
fn render_row(icon: &gtk4::Image, name: &gtk4::Label, badge: &gtk4::Label, row: &RowObj) {
    let badge_text = row.badge();
    let has_badge = !badge_text.is_empty();
    let inline_badge = INLINE_BADGE_TYPES.iter().any(|t| row.is(t));

    // Files, notes and links to files show their VS Code file-type icon,
    // other rows a glyph in the same style (folder, trash, server...)
    let icon_name = row.icon_name_bytes();
    let glyph = row.glyph();
    let has_icon = !icon_name.is_empty() || !glyph.is_empty();
    icon.set_visible(has_icon);
    if !icon_name.is_empty() {
        file_type_image_update(icon, &crate::glib::cstring(&icon_name), false);
    } else if has_icon {
        glyph_image_update(icon, Some(glyph.as_bytes()));
    }

    let name_esc = glib::markup_escape_text(&row.label());
    if inline_badge && has_badge {
        // badge is markup
        name.set_markup(&format!("{name_esc}  {badge_text}"));
    } else {
        name.set_markup(&name_esc);
    }

    let git_class = if inline_badge { None } else { git_status_class(badge_text.as_bytes()) };
    for c in GIT_CLASSES {
        if Some(c) != git_class {
            name.remove_css_class(c);
        }
    }
    if let Some(c) = git_class {
        name.add_css_class(c);
    }

    let show_badge = has_badge && !inline_badge;
    badge.set_markup(if show_badge { badge_text.as_str() } else { "" });
    badge.set_visible(show_badge);
}

fn label(class: &str) -> gtk4::Label {
    let l = gtk4::Label::new(None);
    l.add_css_class(class);
    l.set_xalign(0.0);
    l.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    l
}

/// Rows, expansion, selection and scroll position of the tree, kept aside
pub struct ExplorerTreeState {
    root: Option<RowObj>,
    model: Option<gtk4::TreeListModel>,
    /// owns the model
    selection: Option<gtk4::SingleSelection>,
    last_selected: Option<RowObj>,
    scroll: f64,
}

/// Empty rows, model and selection (the content a state holds)
fn new_content() -> (RowObj, gtk4::TreeListModel, gtk4::SingleSelection) {
    let root = RowObj::new_root();
    let store = root.children_model().expect("a root has children");
    let model = gtk4::TreeListModel::new(store, false, false, |item| {
        item.downcast_ref::<RowObj>().and_then(RowObj::children_model).map(|s| s.upcast())
    });
    let selection = gtk4::SingleSelection::new(Some(model.clone()));
    selection.set_autoselect(false);
    selection.set_can_unselect(true);
    selection.set_selected(gtk4::INVALID_LIST_POSITION);
    (root, model, selection)
}

impl ExplorerTreeObj {
    fn data(&self) -> std::cell::Ref<'_, TreeData> {
        self.imp().d.borrow()
    }

    fn data_mut(&self) -> std::cell::RefMut<'_, TreeData> {
        self.imp().d.borrow_mut()
    }

    fn view(&self) -> Option<gtk4::ListView> {
        self.data().view.clone()
    }

    fn selection(&self) -> Option<gtk4::SingleSelection> {
        self.data().selection.clone()
    }

    fn model(&self) -> Option<gtk4::TreeListModel> {
        self.data().model.clone()
    }

    fn vadjustment(&self) -> Option<gtk4::Adjustment> {
        self.view()?.vadjustment()
    }

    fn init(&self) {
        let (root, model, selection) = new_content();
        let handler = self.connect_selection(&selection);

        let factory = gtk4::SignalListItemFactory::new();
        factory.connect_setup(glib::clone!(#[weak(rename_to = tree)] self, move |_, item| {
            if let Some(item) = item.downcast_ref::<gtk4::ListItem>() {
                tree.item_setup(item);
            }
        }));
        factory.connect_bind(glib::clone!(#[weak(rename_to = tree)] self, move |_, item| {
            if let Some(item) = item.downcast_ref::<gtk4::ListItem>() {
                tree.item_bind(item);
            }
        }));
        factory.connect_unbind(glib::clone!(#[weak(rename_to = tree)] self, move |_, item| {
            if let Some(item) = item.downcast_ref::<gtk4::ListItem>() {
                tree.item_unbind(item);
            }
        }));
        factory.connect_teardown(glib::clone!(#[weak(rename_to = tree)] self, move |_, item| {
            let expander = item.downcast_ref::<gtk4::ListItem>().and_then(|i| i.child()).and_downcast::<gtk4::TreeExpander>();
            if let Some(expander) = expander {
                let gone = tree.data_mut().items.remove(&expander);
                drop(gone);
            }
        }));

        let view = gtk4::ListView::new(Some(selection.clone()), Some(factory));
        view.connect_activate(glib::clone!(#[weak(rename_to = tree)] self, move |_, position| {
            tree.on_activate(position)
        }));
        let mut d = self.data_mut();
        d.root = Some(root);
        d.model = Some(model);
        d.selection = Some(selection);
        d.selection_handler = Some(handler);
        d.view = Some(view);
    }

    fn dispose_data(&self) {
        self.cancel_scroll_restore();
        let mut old = std::mem::take(&mut *self.data_mut());
        if let (Some(selection), Some(handler)) = (&old.selection, old.selection_handler.take()) {
            selection.disconnect(handler);
        }
        drop(old);
    }

    fn connect_selection(&self, selection: &gtk4::SingleSelection) -> glib::SignalHandlerId {
        selection.connect_selected_item_notify(glib::clone!(#[weak(rename_to = tree)] self, move |_| {
            tree.on_selected_item_changed()
        }))
    }

    fn item_setup(&self, item: &gtk4::ListItem) {
        let expander = gtk4::TreeExpander::new();
        // Leaves keep the room of the expander arrow: names line up at each level
        expander.set_indent_for_icon(true);
        let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);

        let icon = file_type_image();
        bx.append(&icon);

        let name = label("row-name");
        name.set_hexpand(true); // the name takes the free width
        bx.append(&name);

        // Short secondary text only (git badge, count, note type): capped and
        // ellipsized so it never squeezes the name
        let badge = label("row-badge");
        badge.set_max_width_chars(8);
        bx.append(&badge);

        expander.set_child(Some(&bx));
        item.set_child(Some(&expander));
        let old = self.data_mut().items.insert(expander, Item { icon, name, badge, row: None, list_row: None });
        drop(old);
    }

    fn item_bind(&self, item: &gtk4::ListItem) {
        let Some(list_row) = item.item().and_downcast::<gtk4::TreeListRow>() else { return };
        let Some(expander) = item.child().and_downcast::<gtk4::TreeExpander>() else { return };
        let row = list_row.item().and_downcast::<RowObj>();
        expander.set_list_row(Some(&list_row));
        let widgets = self.data().items.get(&expander).map(|i| (i.icon.clone(), i.name.clone(), i.badge.clone()));
        let Some((icon, name, badge)) = widgets else { return };
        let row = row.map(|row| {
            render_row(&icon, &name, &badge, &row);
            let handler = row.connect_changed(glib::clone!(#[weak] icon, #[weak] name, #[weak] badge, move |row| {
                render_row(&icon, &name, &badge, row)
            }));
            (row, handler)
        });
        let handler = list_row.connect_expanded_notify(glib::clone!(#[weak(rename_to = tree)] self, move |list_row| {
            tree.on_list_row_expanded(list_row)
        }));
        if let Some(it) = self.data_mut().items.get_mut(&expander) {
            it.row = row;
            it.list_row = Some((list_row, handler));
        }
    }

    fn item_unbind(&self, item: &gtk4::ListItem) {
        let Some(expander) = item.child().and_downcast::<gtk4::TreeExpander>() else { return };
        let bound = self.data_mut().items.get_mut(&expander).map(|it| (it.row.take(), it.list_row.take()));
        if let Some((row, list_row)) = bound {
            if let Some((row, handler)) = row {
                row.disconnect(handler);
            }
            if let Some((list_row, handler)) = list_row {
                list_row.disconnect(handler);
            }
        }
        expander.set_list_row(None);
    }

    /// The user clicked an expander. GTK also notifies "expanded" when it
    /// drops rows (tree cleared, parent collapsed): those rows are no longer
    /// shown and are ignored, they were not collapsed by the user.
    fn on_list_row_expanded(&self, list_row: &gtk4::TreeListRow) {
        let Some(row) = list_row.item().and_downcast::<RowObj>() else { return };
        if self.data().toggling.as_ref() == Some(&row) {
            return;
        }
        if self.list_row_for(&row).as_ref() == Some(list_row) {
            self.after_toggle(&row, list_row.is_expanded());
        }
    }

    /// GtkTreeListRow of a row, None when it is hidden
    fn list_row_for(&self, row: &RowObj) -> Option<gtk4::TreeListRow> {
        if row.is_root() {
            return None;
        }
        let parent = row.parent_or_root()?;
        let index = row.index()?;
        let (root, model) = {
            let d = self.data();
            (d.root.clone()?, d.model.clone()?)
        };
        if parent == root {
            return model.child_row(index);
        }
        self.list_row_for(&parent)?.child_row(index)
    }

    fn on_selected_item_changed(&self) {
        if let Some(row) = self.selected() {
            let old = {
                let mut d = self.data_mut();
                if d.last_selected.as_ref() != Some(&row) { d.last_selected.replace(row) } else { None }
            };
            drop(old);
        }
        self.emit_by_name::<()>("selection-changed", &[]);
    }

    /// GtkListView emits "activate" from the row's click gesture, then the
    /// row grabs the focus: emit once the click is done, so a handler that
    /// focuses another widget (the editor) keeps it
    fn on_activate(&self, position: c_uint) {
        if let Some(row) = self.visible_row(position) {
            let tree = self.clone();
            glib::idle_add_local_once(move || {
                if tree.view().is_some() {
                    tree.emit_by_name::<()>("row-activated", &[&row]);
                }
            });
        }
    }

    /// Collapsing a row drops its descendants from the list: if the selection
    /// was one of them, select the collapsed row instead (like GtkTreeView did)
    fn after_toggle(&self, row: &RowObj, expanded: bool) {
        let last = self.data().last_selected.clone();
        if !expanded && self.selected().is_none() && last.is_some_and(|l| l != *row && l.is_descendant(row)) {
            self.select(row);
        }
        self.emit_by_name::<()>("row-toggled", &[row, &expanded]);
    }

    fn cancel_scroll_restore(&self) {
        let clock = self.data_mut().scroll_clock.take();
        if let Some((clock, handler)) = clock {
            clock.disconnect(handler);
        }
    }

    /// First layout after a swap: the rows of the new model are measured, so
    /// the saved scroll offset now maps to the same rows; setting it queues
    /// another layout pass, which GDK runs before painting this frame
    fn on_layout_restore_scroll(&self) {
        self.cancel_scroll_restore();
        let value = self.data().pending_scroll;
        if let Some(vadj) = self.vadjustment() {
            vadj.set_value(value);
        }
    }

    /// Height of one row: rows all have the same height, so the list height
    /// divided by the row count
    fn row_height(&self, vadj: &gtk4::Adjustment) -> f64 {
        let n = self.n_visible();
        let upper = vadj.upper();
        if n > 0 && upper > 0.0 {
            upper / n as f64
        } else {
            0.0
        }
    }

    /// The row a list item's expander shows
    fn row_of_widget(&self, w: &gtk4::Widget) -> Option<RowObj> {
        let expander = w.downcast_ref::<gtk4::TreeExpander>()?;
        self.data().items.get(expander)?.row.as_ref().map(|(r, _)| r.clone())
    }

    // --- The safe API ------------------------------------------------------

    /// Call f on "selection-changed"
    pub fn connect_selection_changed<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("selection-changed", false, move |v| {
            if let Ok(tree) = v[0].get::<ExplorerTreeObj>() {
                f(&tree);
            }
            None
        })
    }

    /// Call f on "row-toggled": the row and whether it is now open
    pub fn connect_row_toggled<F: Fn(&Self, &RowObj, bool) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("row-toggled", false, move |v| {
            if let (Ok(tree), Ok(row), Ok(open)) = (v[0].get::<ExplorerTreeObj>(), v[1].get::<RowObj>(), v[2].get::<bool>()) {
                f(&tree, &row, open);
            }
            None
        })
    }

    /// Call f on "row-activated"
    pub fn connect_row_activated<F: Fn(&Self, &RowObj) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("row-activated", false, move |v| {
            if let (Ok(tree), Ok(row)) = (v[0].get::<ExplorerTreeObj>(), v[1].get::<RowObj>()) {
                f(&tree, &row);
            }
            None
        })
    }

    /// A new tree
    pub fn new() -> ExplorerTreeObj {
        glib::Object::new()
    }

    /// The tree behind a raw pointer (a new reference), None for NULL
    ///
    /// # Safety
    /// `tree` NULL or a live tree.
    pub unsafe fn from_raw(tree: Tree) -> Option<ExplorerTreeObj> {
        if tree.is_null() {
            None
        } else {
            Some(from_glib_none(tree as *mut <ExplorerTreeObj as ObjectType>::GlibType))
        }
    }

    /// The list view, to pack in a scrolled window
    pub fn widget(&self) -> gtk4::Widget {
        self.view().expect("the tree's view").upcast()
    }
    /// The invisible root: top-level rows are its children
    pub fn root(&self) -> RowObj {
        self.data().root.clone().expect("the tree's root")
    }
    /// Remove every row
    pub fn clear(&self) {
        let (last, root) = {
            let mut d = self.data_mut();
            (d.last_selected.take(), d.root.clone())
        };
        drop(last);
        if let Some(root) = root {
            root.remove_children();
        }
    }
    pub fn selected(&self) -> Option<RowObj> {
        let list_row = self.selection()?.selected_item().and_downcast::<gtk4::TreeListRow>()?;
        list_row.item().and_downcast::<RowObj>()
    }
    /// Select a visible row and scroll it into view. Selecting the selected
    /// row again emits "selection-changed" too. False if the row is not
    /// visible.
    pub fn select(&self, row: &RowObj) -> bool {
        let Some(pos) = self.position(row) else { return false };
        let (Some(selection), Some(view)) = (self.selection(), self.view()) else { return false };
        if selection.selected() == pos {
            // Selecting the same row again changes nothing: notify listeners
            // (the preview) explicitly so the action still refreshes them
            self.emit_by_name::<()>("selection-changed", &[]);
        } else {
            selection.set_selected(pos);
        }
        // Move the keyboard focus row along when the list has the focus
        let focused = view.state_flags().contains(gtk4::StateFlags::FOCUS_WITHIN);
        view.scroll_to(pos, if focused { gtk4::ListScrollFlags::FOCUS } else { gtk4::ListScrollFlags::NONE }, None);
        true
    }
    pub fn unselect_all(&self) {
        if let Some(selection) = self.selection() {
            selection.set_selected(gtk4::INVALID_LIST_POSITION);
        }
    }
    pub fn is_expanded(&self, row: &RowObj) -> bool {
        self.list_row_for(row).is_some_and(|l| l.is_expanded())
    }
    pub fn set_expanded(&self, row: &RowObj, expanded: bool) {
        if !row.is_container() {
            return;
        }
        let Some(list_row) = self.list_row_for(row) else { return };
        if list_row.is_expanded() == expanded {
            return;
        }
        let outer = self.data_mut().toggling.replace(row.clone());
        list_row.set_expanded(expanded);
        self.data_mut().toggling = outer;
        self.after_toggle(row, expanded);
    }
    pub fn toggle_expanded(&self, row: &RowObj) {
        self.set_expanded(row, !self.is_expanded(row));
    }
    /// Expand the rows above `row`. Expanding a row may rebuild rows
    /// (bookmarks, notes): each ancestor is held while its own ancestors
    /// expand, and skipped once detached.
    pub fn expand_to(&self, row: &RowObj) {
        if let Some(parent) = row.parent() {
            self.expand_to(&parent);
            if self.contains(&parent) {
                self.set_expanded(&parent, true);
            }
        }
    }
    /// The row is in the tree (not removed by a rebuild)
    pub fn contains(&self, row: &RowObj) -> bool {
        let mut r = Some(row.clone());
        while let Some(x) = r.clone() {
            if x.is_root() {
                break;
            }
            r = x.parent_or_root();
        }
        r.is_some_and(|x| self.data().root.as_ref() == Some(&x))
    }
    pub fn collapse_all(&self) {
        let root = self.root();
        let mut i = 0;
        while let Some(child) = root.child(i) {
            self.set_expanded(&child, false);
            i += 1;
        }
    }
    pub fn n_visible(&self) -> c_uint {
        self.model().map_or(0, |m| m.n_items())
    }
    pub fn visible_row(&self, position: c_uint) -> Option<RowObj> {
        self.model()?.row(position)?.item().and_downcast::<RowObj>()
    }
    /// Position among the visible rows, None when hidden
    pub fn position(&self, row: &RowObj) -> Option<c_uint> {
        self.list_row_for(row).map(|l| l.position())
    }
    /// Scroll so the row sits at `align` of the page (0 top, 0.5 center, 1
    /// bottom)
    pub fn scroll_to(&self, row: Option<&RowObj>, align: f64) {
        let pos = row.and_then(|r| self.position(r));
        let vadj = self.vadjustment();
        let h = vadj.as_ref().map_or(0.0, |v| self.row_height(v));
        let (Some(pos), Some(vadj)) = (pos, vadj) else { return };
        if h <= 0.0 {
            return;
        }
        let page = vadj.page_size();
        let value = pos as f64 * h - align * (page - h);
        let max = (vadj.upper() - page).max(0.0);
        vadj.set_value(if value > max { max } else if value < 0.0 { 0.0 } else { value });
    }
    /// Number of rows fitting in the visible page (at least 1)
    pub fn page_rows(&self) -> c_int {
        let vadj = self.vadjustment();
        let h = vadj.as_ref().map_or(0.0, |v| self.row_height(v));
        let Some(vadj) = vadj.filter(|_| h > 0.0) else { return 10 };
        ((vadj.page_size() / h) as c_int).max(1)
    }
    /// Row under widget coordinates (x, y) of the list view
    pub fn row_at(&self, x: f64, y: f64) -> Option<RowObj> {
        let view: gtk4::Widget = self.view()?.upcast();
        let mut w = view.pick(x, y, gtk4::PickFlags::DEFAULT);
        while let Some(cur) = w.filter(|c| *c != view) {
            if let Some(row) = self.row_of_widget(&cur) {
                return Some(row);
            }
            // The row widget around the expander: look at its child
            if let Some(child) = cur.first_child().filter(|_| cur.parent().as_ref() == Some(&view)) {
                if let Some(row) = self.row_of_widget(&child) {
                    return Some(row);
                }
            }
            w = cur.parent();
        }
        None
    }
    /// Show state's content in the tree (a new empty one if None) and return
    /// the content shown until now
    pub fn swap_state(&self, state: Option<ExplorerTreeState>) -> ExplorerTreeState {
        let vadj = self.vadjustment();
        let (out, handler) = {
            let mut d = self.data_mut();
            let out = ExplorerTreeState { root: d.root.take(), model: d.model.take(), selection: d.selection.take(),
                                          last_selected: d.last_selected.take(),
                                          scroll: vadj.as_ref().map_or(0.0, |v| v.value()) };
            (out, d.selection_handler.take())
        };
        if let (Some(selection), Some(handler)) = (&out.selection, handler) {
            selection.disconnect(handler);
        }

        let pending_scroll = state.as_ref().map_or(0.0, |s| s.scroll);
        let (root, model, selection, last_selected) = match state {
            Some(s) => (s.root, s.model, s.selection, s.last_selected),
            None => {
                let (root, model, selection) = new_content();
                (Some(root), Some(model), Some(selection), None)
            }
        };
        let handler = selection.as_ref().map(|s| self.connect_selection(s));
        {
            let mut d = self.data_mut();
            d.root = root;
            d.model = model;
            d.selection = selection.clone();
            d.last_selected = last_selected;
            d.selection_handler = handler;
        }
        let view = self.view();
        if let Some(view) = &view {
            view.set_model(selection.as_ref());
        }

        self.cancel_scroll_restore();
        self.data_mut().pending_scroll = pending_scroll;
        match view.and_then(|v| v.frame_clock()) {
            Some(clock) => {
                // Connected after the window's own layout handler: runs once
                // the rows are allocated
                let handler = clock.connect_layout(glib::clone!(#[weak(rename_to = tree)] self, move |_| {
                    tree.on_layout_restore_scroll()
                }));
                self.data_mut().scroll_clock = Some((clock, handler));
            }
            None => {
                if let Some(vadj) = vadj {
                    vadj.set_value(pending_scroll);
                }
            }
        }
        out
    }
}

impl Default for ExplorerTreeObj {
    fn default() -> Self {
        Self::new()
    }
}

// --- The C API ---------------------------------------------------------------

/// The tree behind a raw pointer, after g_return_val_if_fail
/// (EXPLORER_IS_TREE (tree))
fn tree_of(tree: Tree, function: &CStr) -> Option<ExplorerTreeObj> {
    // SAFETY: NULL or an instance (the callers' contract); a tree is
    // referenced only once checked
    let t = unsafe {
        if tree.is_null() || glib::gobject_ffi::g_type_check_instance_is_a(tree.cast(), explorer_tree_get_type()) == 0 {
            None
        } else {
            ExplorerTreeObj::from_raw(tree)
        }
    };
    if t.is_none() {
        crate::glib::return_if_fail_warning(function, c"EXPLORER_IS_TREE(tree)");
    }
    t
}

fn row_of(row: Row) -> Option<RowObj> {
    // SAFETY: NULL or a live row (the callers' contract)
    unsafe { RowObj::from_raw(row) }
}

/// A row of the tree as a borrowed pointer (the tree holds it)
fn raw_row(row: Option<RowObj>) -> Row {
    row.map_or(null_mut(), |r| r.as_raw())
}

/// # Safety
/// GTK initialised.
pub unsafe extern "C" fn explorer_tree_new() -> Tree {
    let tree = ExplorerTreeObj::new();
    let p: *mut <ExplorerTreeObj as ObjectType>::GlibType = tree.to_glib_full();
    p.cast()
}

/// The GtkListView, to pack in a scrolled window
///
/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_get_widget(tree: Tree) -> *mut gtk4::ffi::GtkWidget {
    // the view is held by the tree
    tree_of(tree, c"explorer_tree_get_widget").map_or(null_mut(), |t| t.widget().as_ptr())
}

/// Show state's content in the tree (a new empty one if state is NULL;
/// takes ownership of state) and return the content shown until now
///
/// # Safety
/// `tree` a tree, `state` NULL or a state of explorer_tree_swap_state().
pub unsafe extern "C" fn explorer_tree_swap_state(tree: Tree, state: *mut ExplorerTreeState) -> *mut ExplorerTreeState {
    let state = (!state.is_null()).then(|| *Box::from_raw(state));
    match tree_of(tree, c"explorer_tree_swap_state") {
        Some(t) => Box::into_raw(Box::new(t.swap_state(state))),
        None => null_mut(),
    }
}

/// # Safety
/// `state` NULL or a state of explorer_tree_swap_state().
pub unsafe extern "C" fn explorer_tree_state_free(state: *mut ExplorerTreeState) {
    if !state.is_null() {
        drop(Box::from_raw(state));
    }
}

/// Invisible root row: append top-level rows to it
///
/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_get_root(tree: Tree) -> Row {
    raw_row(tree_of(tree, c"explorer_tree_get_root").map(|t| t.root()))
}

/// Remove every row
///
/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_clear(tree: Tree) {
    if let Some(t) = tree_of(tree, c"explorer_tree_clear") {
        t.clear();
    }
}

/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_get_selected(tree: Tree) -> Row {
    raw_row(tree_of(tree, c"explorer_tree_get_selected").and_then(|t| t.selected()))
}

/// Select a visible row and scroll it into view. Selecting the selected row
/// again emits "selection-changed" too. FALSE if the row is not visible.
///
/// # Safety
/// `tree` a tree, `row` NULL or a row.
pub unsafe extern "C" fn explorer_tree_select(tree: Tree, row: Row) -> Gboolean {
    let Some(t) = tree_of(tree, c"explorer_tree_select") else { return FALSE };
    row_of(row).is_some_and(|r| t.select(&r)) as Gboolean
}

/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_unselect_all(tree: Tree) {
    if let Some(t) = tree_of(tree, c"explorer_tree_unselect_all") {
        t.unselect_all();
    }
}

/// # Safety
/// `tree` a tree, `row` NULL or a row.
pub unsafe extern "C" fn explorer_tree_is_expanded(tree: Tree, row: Row) -> Gboolean {
    let Some(t) = tree_of(tree, c"explorer_tree_is_expanded") else { return FALSE };
    row_of(row).is_some_and(|r| t.is_expanded(&r)) as Gboolean
}

/// # Safety
/// `tree` a tree, `row` NULL or a row.
pub unsafe extern "C" fn explorer_tree_set_expanded(tree: Tree, row: Row, expanded: Gboolean) {
    if let (Some(t), Some(r)) = (tree_of(tree, c"explorer_tree_set_expanded"), row_of(row)) {
        t.set_expanded(&r, expanded != FALSE);
    }
}

/// # Safety
/// `tree` a tree, `row` NULL or a row.
pub unsafe extern "C" fn explorer_tree_toggle_expanded(tree: Tree, row: Row) {
    if let (Some(t), Some(r)) = (tree_of(tree, c"explorer_tree_is_expanded"), row_of(row)) {
        t.toggle_expanded(&r);
    }
}

/// Expanding a row may rebuild rows (bookmarks, notes): each ancestor is
/// referenced while its own ancestors expand, and skipped once detached
///
/// # Safety
/// `tree` a tree, `row` NULL or a row.
pub unsafe extern "C" fn explorer_tree_expand_to(tree: Tree, row: Row) {
    if let Some(t) = tree_of(tree, c"explorer_tree_expand_to") {
        if let Some(r) = row_of(row) {
            t.expand_to(&r);
        }
    }
}

/// The row is in the tree (not removed by a rebuild)
///
/// # Safety
/// `tree` a tree, `row` NULL or a row.
pub unsafe extern "C" fn explorer_tree_contains(tree: Tree, row: Row) -> Gboolean {
    let Some(t) = tree_of(tree, c"explorer_tree_contains") else { return FALSE };
    row_of(row).is_some_and(|r| t.contains(&r)) as Gboolean
}

/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_collapse_all(tree: Tree) {
    if let Some(t) = tree_of(tree, c"explorer_tree_collapse_all") {
        t.collapse_all();
    }
}

/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_n_visible(tree: Tree) -> c_uint {
    tree_of(tree, c"explorer_tree_n_visible").map_or(0, |t| t.n_visible())
}

/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_visible_row(tree: Tree, position: c_uint) -> Row {
    raw_row(tree_of(tree, c"explorer_tree_visible_row").and_then(|t| t.visible_row(position)))
}

/// Position among visible rows, -1 if the row is hidden
///
/// # Safety
/// `tree` a tree, `row` NULL or a row.
pub unsafe extern "C" fn explorer_tree_position(tree: Tree, row: Row) -> c_int {
    let Some(t) = tree_of(tree, c"explorer_tree_position") else { return -1 };
    row_of(row).and_then(|r| t.position(&r)).map_or(-1, |p| p as c_int)
}

/// Scroll so the row sits at `align` of the page (0 top, 0.5 center, 1 bottom)
///
/// # Safety
/// `tree` a tree, `row` NULL or a row.
pub unsafe extern "C" fn explorer_tree_scroll_to(tree: Tree, row: Row, align: f64) {
    if let Some(t) = tree_of(tree, c"explorer_tree_scroll_to") {
        t.scroll_to(row_of(row).as_ref(), align);
    }
}

/// Number of rows fitting in the visible page (at least 1)
///
/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_page_rows(tree: Tree) -> c_int {
    tree_of(tree, c"explorer_tree_page_rows").map_or(1, |t| t.page_rows())
}

/// Row under widget coordinates (x, y) of the list view, NULL if none
///
/// # Safety
/// `tree` a tree.
pub unsafe extern "C" fn explorer_tree_row_at(tree: Tree, x: f64, y: f64) -> Row {
    raw_row(tree_of(tree, c"explorer_tree_row_at").and_then(|t| t.row_at(x, y)))
}

