//! Bookmark manager (explorer/bookmarks.rs): named links to
//! directories, files or URLs, organized in user-defined virtual folders.
//! Persisted as XML in ~/.config/lookinfiles/bookmarks.xml (the legacy flat
//! "bookmarks" file is migrated on first start).
//!
//! The tree is a Rust tree of items; its nodes are addressed by the
//! positions from the top (`Pos`), the top level being the empty one. It
//! is in the application's Ext, borrowed only inside Explorer::bookmarks_with() (never
//! across a call out of the tree: a dialog, a save, a rebuild), and is
//! reached again after every call that may run a main loop.

#![forbid(unsafe_code)]

use crate::core::app_events::AppEvent;
use crate::core::app_types::{App, Explorer};
use crate::core::view_modes::SidebarView;
use crate::explorer::bookmark_dialog::{
    bookmark_default_name, bookmark_display_location, bookmark_item_dialog, bookmark_message, BookmarkDialogSpec,
};
use crate::explorer::explorer_row::RowObj;
use crate::explorer::explorer_tree::ExplorerTreeObj;
use crate::gettext::{ntr, tr, tr_static};
use crate::glib::{
    casefold, markup_escape, markup_parse, path_bytes, printf_s, printf_su, strip, utf8_collate, MarkupFlow,
    MarkupHandler,
};
use crate::notes::notebook_icons::{bookmark_folder_icon_normalize, BOOKMARK_FOLDER_ICON_DEFAULT};
use crate::search::deep_search_store::{deep_search_store_remove, deep_search_target_id};
use crate::theme::palette::{palette_color, PAL_FG_FAINT};
use crate::workspace::session_store::{session_snapshot_remove, session_target_id};
use gtk4::glib;
use gtk4::ResponseType;
use std::cell::RefCell;
use std::path::PathBuf;

/// One item of the bookmark tree
pub(crate) struct Item {
    pub(crate) id: u32,            // session-unique id, stored in ExplorerRow.bm_id
    pub(crate) folder: bool,       // virtual organizational folder
    pub(crate) name: Vec<u8>,      // user-visible name
    pub(crate) target: Vec<u8>,    // links only: absolute path or URI
    pub(crate) expanded: bool,     // folders only: expanded in the explorer panel
    pub(crate) icon: &'static str, // folders only: glyph from NOTEBOOK_ICONS
    pub(crate) children: Vec<Item>,
}

/// The bookmark tree and its counters (in the application's Ext)
pub(crate) struct Bookmarks {
    pub(crate) top: Vec<Item>, // the top level
    next_id: u32,              // last assigned item id
    last_folder_id: u32,       // folder last used when adding a bookmark (0 = top level)
    sort_desc: bool,           // Z–A after the last sort toggle
}

/// Positions from the top level down to an item; empty: the top level
pub(crate) type Pos = Vec<usize>;

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

// ---- Model helpers ------------------------------------------------------

impl Default for Bookmarks {
    fn default() -> Self {
        Bookmarks::new()
    }
}

impl Bookmarks {
    fn new() -> Bookmarks {
        Bookmarks { top: Vec::new(), next_id: 0, last_folder_id: 0, sort_desc: false }
    }

    pub(crate) fn children(&self, pos: &[usize]) -> &Vec<Item> {
        let mut list = &self.top;
        for &i in pos {
            list = &list[i].children;
        }
        list
    }

    pub(crate) fn children_mut(&mut self, pos: &[usize]) -> &mut Vec<Item> {
        let mut list = &mut self.top;
        for &i in pos {
            list = &mut list[i].children;
        }
        list
    }

    /// The item at pos (not the top level)
    pub(crate) fn item(&self, pos: &[usize]) -> &Item {
        &self.children(&pos[..pos.len() - 1])[pos[pos.len() - 1]]
    }

    pub(crate) fn item_mut(&mut self, pos: &[usize]) -> &mut Item {
        let (last, up) = pos.split_last().unwrap();
        &mut self.children_mut(up)[*last]
    }

    pub(crate) fn is_folder(&self, pos: &[usize]) -> bool {
        !pos.is_empty() && self.item(pos).folder
    }

    /// The id of a folder, 0 for the top level
    pub(crate) fn folder_id(&self, pos: &[usize]) -> u32 {
        if self.is_folder(pos) {
            self.item(pos).id
        } else {
            0
        }
    }

    pub(crate) fn new_item(&mut self, folder: bool, name: &[u8], target: &[u8]) -> Item {
        self.next_id += 1;
        Item {
            id: self.next_id,
            folder,
            name: name.to_vec(),
            target: if folder { Vec::new() } else { target.to_vec() },
            expanded: false,
            icon: BOOKMARK_FOLDER_ICON_DEFAULT,
            children: Vec::new(),
        }
    }

    /// Append an item to the folder at pos: its position
    pub(crate) fn append(&mut self, pos: &[usize], item: Item) -> Pos {
        let list = self.children_mut(pos);
        list.push(item);
        let mut at = pos.to_vec();
        at.push(list.len() - 1);
        at
    }

    /// The item with this id under pos (pos itself excluded), depth first
    pub(crate) fn find_by_id_under(&self, pos: &[usize], id: u32) -> Option<Pos> {
        if id == 0 {
            return None;
        }
        fn walk(list: &[Item], id: u32, at: &mut Pos) -> bool {
            for (i, c) in list.iter().enumerate() {
                at.push(i);
                if c.id == id || walk(&c.children, id, at) {
                    return true;
                }
                at.pop();
            }
            false
        }
        let mut at = pos.to_vec();
        walk(self.children(pos), id, &mut at).then_some(at)
    }

    pub(crate) fn find_by_id(&self, id: u32) -> Option<Pos> {
        self.find_by_id_under(&[], id)
    }

    /// The first link to target, depth first
    pub(crate) fn find_link_by_target(&self, target: &[u8]) -> Option<Pos> {
        fn walk(list: &[Item], target: &[u8], at: &mut Pos) -> bool {
            for (i, c) in list.iter().enumerate() {
                at.push(i);
                if (!c.folder && c.target == target) || walk(&c.children, target, at) {
                    return true;
                }
                at.pop();
            }
            false
        }
        let mut at = Pos::new();
        walk(&self.top, target, &mut at).then_some(at)
    }

    /// The folder (or the top level) of a folder id; the top level for 0
    pub(crate) fn folder_pos(&self, id: u32) -> Pos {
        self.find_by_id(id).unwrap_or_default()
    }
}

impl Explorer {
    /// f on the bookmarks (in the application's Ext), None before
    /// Explorer::bookmarks_init() or for a NULL app; f only reads or changes the tree
    /// (no call out of it: no dialog, save or rebuild)
    pub(crate) fn bookmarks_with<R>(&self, f: impl FnOnce(&mut Bookmarks) -> R) -> Option<R> {
        let cell = self.ext.get::<RefCell<Bookmarks>>()?;
        let r = f(&mut cell.borrow_mut());
        Some(r)
    }
}

fn emit(app: App, event: AppEvent) {
    crate::core::app_events::emit(app, event);
}

impl Explorer {
    fn view_is(&self, view: SidebarView) -> bool {
        self.view() == view
    }
}

// ---- Persistence (XML) --------------------------------------------------

fn bm_config_file(basename: &str) -> PathBuf {
    let dir = crate::core::app_paths::app_config_path();
    glib::mkdir_with_parents(&dir, 0o755);
    dir.join(basename)
}

fn bm_write_children(out: &mut Vec<u8>, list: &[Item], depth: usize) {
    for c in list {
        out.extend_from_slice("  ".repeat(depth).as_bytes());
        if c.folder {
            out.extend_from_slice(b"<folder name=\"");
            out.extend_from_slice(&markup_escape(&c.name));
            out.extend_from_slice(b"\" icon=\"");
            out.extend_from_slice(&markup_escape(c.icon.as_bytes()));
            out.extend_from_slice(if c.expanded { b"\" expanded=\"true\"" } else { b"\" expanded=\"false\"" });
            out.extend_from_slice(if c.children.is_empty() { b"/>\n" } else { b">\n" });
            if !c.children.is_empty() {
                bm_write_children(out, &c.children, depth + 1);
                out.extend_from_slice("  ".repeat(depth).as_bytes());
                out.extend_from_slice(b"</folder>\n");
            }
        } else {
            out.extend_from_slice(b"<bookmark name=\"");
            out.extend_from_slice(&markup_escape(&c.name));
            out.extend_from_slice(b"\" target=\"");
            out.extend_from_slice(&markup_escape(&c.target));
            out.extend_from_slice(b"\"/>\n");
        }
    }
}

impl Explorer {
    /// Write the bookmarks file (nothing before Explorer::bookmarks_init())
    pub fn bookmarks_save(&self) {
        let Some(mut out) = self.bookmarks_with(|b| {
            let mut out = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<bookmarks version=\"2\">\n".to_vec();
            bm_write_children(&mut out, &b.top, 1);
            out
        }) else {
            return;
        };
        out.extend_from_slice(b"</bookmarks>\n");
        let _ = glib::file_set_contents(bm_config_file("bookmarks.xml"), &out);
    }
}

/// Reads the bookmarks file into the tree
struct BmParser<'a> {
    b: &'a mut Bookmarks,
    current: Pos,
}

impl MarkupHandler for BmParser<'_> {
    fn start(&mut self, element: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        let attr = |n: &[u8]| attrs.iter().find(|(k, _)| *k == n).map(|(_, v)| *v);
        let (name, target) = (attr(b"name").filter(|n| !n.is_empty()), attr(b"target"));
        if element == b"folder" {
            let fallback = tr("Folder");
            let mut item = self.b.new_item(true, name.unwrap_or(fallback.as_bytes()), b"");
            item.expanded = attr(b"expanded") == Some(b"true");
            item.icon = bookmark_folder_icon_normalize(attr(b"icon"));
            self.current = self.b.append(&self.current, item);
        } else if element == b"bookmark" {
            if let Some(target) = target.filter(|t| !t.is_empty()) {
                let fallback = bookmark_default_name(Some(target));
                let item = self.b.new_item(false, name.unwrap_or(&fallback), target);
                self.b.append(&self.current, item);
            }
        }
        MarkupFlow::Go
    }

    fn end(&mut self, element: &[u8]) -> MarkupFlow {
        if element == b"folder" && !self.current.is_empty() {
            self.current.pop();
        }
        MarkupFlow::Go
    }
}

impl Bookmarks {
    /// Import the pre-v2 flat file: one path per line, "BM::name" for folders
    fn import_legacy(&mut self) -> bool {
        let Ok(content) = std::fs::read(bm_config_file("bookmarks")) else { return false };
        let mut imported = false;
        for line in content.split(|&c| c == b'\n') {
            let line = strip(line);
            if line.is_empty() {
                continue;
            }
            let item = if let Some(name) = line.strip_prefix(b"BM::") {
                Some(self.new_item(true, name, b""))
            } else if self.find_link_by_target(line).is_none() {
                let name = bookmark_default_name(Some(line));
                Some(self.new_item(false, &name, line))
            } else {
                None
            };
            if let Some(item) = item {
                self.top.push(item);
                imported = true;
            }
        }
        imported
    }
}

impl Explorer {
    /// Read the bookmarks file (or import the legacy one)
    pub fn bookmarks_init(&self) {
        let mut b = Box::new(Bookmarks::new());
        let path = bm_config_file("bookmarks.xml");
        let imported = match std::fs::read(&path) {
            Ok(content) => {
                // An empty file is no error
                if !strip(&content).is_empty() {
                    let mut parser = BmParser { b: &mut b, current: Pos::new() };
                    if markup_parse(&content, 0, &mut parser).is_err() {
                        glib::g_warning!(
                            None::<&str>,
                            "Bookmarks file {} is malformed; entries after the error were skipped",
                            text(&path_bytes(&path))
                        );
                    }
                }
                false
            }
            Err(_) => b.import_legacy(),
        };
        // Explorer::bookmarks_free() takes it back
        let cell = self.ext.get_or_init::<RefCell<Bookmarks>>();
        *cell.borrow_mut() = *b;
        if imported {
            self.bookmarks_save();
        }
    }

    /// True between Explorer::bookmarks_init() and Explorer::bookmarks_free()
    pub fn bookmarks_loaded(&self) -> bool {
        self.ext.has::<RefCell<Bookmarks>>()
    }

    pub fn bookmarks_free(&self) {
        if !self.bookmarks_loaded() {
            return;
        }
        // No borrow of them left
        drop(self.ext.take::<RefCell<Bookmarks>>());
    }
}

// ---- Explorer panel rendering --------------------------------------------

impl RowObj {
    fn append_bookmark_placeholder(&self, label: &str) {
        self.append("-", b"", label.as_bytes(), b"");
    }
}

impl Explorer {
    /// The view shows the bookmarks (with its tree)
    fn bm_view_shown(&self) -> bool {
        self.tree().is_some() && self.view_is(SidebarView::Bookmarks)
    }

    /// The rows of the items under pos, under parent
    fn bm_append_children(&'static self, parent: &RowObj, pos: &[usize]) {
        let n = self.bookmarks_with(|b| b.children(pos).len()).unwrap_or(0);
        for i in 0..n {
            let mut at = pos.to_vec();
            at.push(i);
            let Some((folder, id, name, target, icon, count)) = self
                .bookmarks_with(|b| {
                    (i < b.children(pos).len()).then(|| {
                        let it = b.item(&at);
                        (it.folder, it.id, it.name.clone(), it.target.clone(), it.icon, it.children.len())
                    })
                })
                .flatten()
            else {
                break; // changed meanwhile
            };
            let faint = palette_color(PAL_FG_FAINT as i32);
            if folder {
                let Some(row) = parent.append_container("bm_folder", &name, &name, b"") else { continue };
                row.set_glyph(icon.as_bytes());
                if count > 0 {
                    row.set_badge(format!("<span foreground=\"{}\">{count}</span>", faint.as_str()));
                }
                row.set_bm_id(id);
                if count > 0 {
                    self.bm_append_children(&row, &at);
                } else {
                    row.append_bookmark_placeholder(tr_static("  (empty)"));
                }
            } else {
                self.bookmark_icon_check(&target);
                let loc = bookmark_display_location(Some(&target));
                let badge = format!(
                    "<span foreground=\"{}\" size=\"small\">{}</span>",
                    faint.as_str(),
                    glib::markup_escape_text(&text(&loc))
                );
                let Some(row) = parent.append("bookmark", &name, &name, &target) else { continue };
                row.apply_bookmark_icon();
                row.set_badge(badge.as_bytes());
                row.set_bm_id(id);
            }
        }
    }
}

impl RowObj {
    /// The rows of the bookmarks view under root
    pub fn append_bookmarks(&self, app: App) {
        let Some(empty) = app.explorer.bookmarks_with(|b| b.top.is_empty()) else { return };
        if empty {
            self.append_bookmark_placeholder(tr_static("No bookmarks yet — press a or Ctrl+D to add one"));
            return;
        }
        app.explorer.bm_append_children(self, &[]);
    }
}

impl Explorer {
    fn bm_reexpand_level(&self, tree: &ExplorerTreeObj, parent: &RowObj) {
        let mut i = 0;
        while let Some(child) = parent.child(i) {
            let id = child.bm_id();
            let expanded = self
                .bookmarks_with(|b| b.find_by_id(id).is_some_and(|at| b.item(&at).folder && b.item(&at).expanded))
                .unwrap_or(false);
            if expanded {
                tree.set_expanded(&child, true);
                self.bm_reexpand_level(tree, &child);
            }
            i += 1;
        }
    }

    /// Expand again the folders saved expanded
    pub fn bookmarks_reexpand(&self) {
        if !self.bm_view_shown() || !self.bookmarks_loaded() {
            return;
        }
        if let Some(tree) = self.tree() {
            self.bm_reexpand_level(&tree, &tree.root());
        }
    }

    /// The row of an item id (held by the tree)
    pub(crate) fn bm_find_row_by_id(&self, id: u32) -> Option<RowObj> {
        if id == 0 {
            return None;
        }
        self.tree()?.root().find(&mut |r| r.bm_id() == id)
    }
}

/// prev_path: path of the row selected before the rebuild (None if none)
fn bm_select_id(app: App, id: u32, prev_path: Option<&[u8]>) -> bool {
    let Some(row) = app.explorer.bm_find_row_by_id(id) else { return false };
    if prev_path.is_none_or(|p| !row.path_is(p)) {
        return app.explorer.reveal(&row);
    }
    // The same row again (e.g. a file saved): its preview is re-rendered
    // without bringing the preview tab in front of the editor
    if !app.explorer.reveal_quietly(&row) {
        return false;
    }
    emit(app, AppEvent::PreviewStale);
    true
}

impl Explorer {
    /// The item of the row selected in the bookmarks view
    pub(crate) fn bm_selected_node(&self) -> Option<Pos> {
        if !self.bm_view_shown() {
            return None;
        }
        let row = self.selected_row()?;
        let id = row.bm_id();
        self.bookmarks_with(|b| b.find_by_id(id)).flatten()
    }

    /// The id of the item selected in the bookmarks view, 0 when none
    fn bm_selected_id(&self) -> u32 {
        self.bm_selected_node().and_then(|at| self.bookmarks_with(|b| b.item(&at).id)).unwrap_or(0)
    }
}

/// Rebuild the bookmarks view synchronously and select the given item
fn bm_refresh_select(app: App, select_id: u32) {
    let Some(tree) = app.explorer.tree().filter(|_| app.explorer.bm_view_shown()) else {
        emit(app, AppEvent::ChromeChanged);
        return;
    };
    // A pending directory scan would overwrite the bookmarks listing
    app.explorer.cancel_dir_scan();
    app.explorer.scan_pending.set(false);

    let prev_path = app.explorer.selected_row().filter(|p| p.bm_id() == select_id).map(|p| p.path_bytes());
    app.explorer.set_selection_blocked(true);
    tree.clear();
    let root = tree.root();
    root.append_bookmarks(app);
    if app.explorer.bookmarks_loaded() {
        app.explorer.bm_reexpand_level(&tree, &root);
    }
    app.explorer.set_selection_blocked(false);
    if !bm_select_id(app, select_id, prev_path.as_deref()) {
        app.explorer.select_first();
    }
    emit(app, AppEvent::ChromeChanged);
}

/// Rebuild the bookmarks view, the selection kept
pub fn bookmarks_refresh(app: App) {
    let id = app.explorer.bm_selected_id();
    bm_refresh_select(app, id);
}

impl Explorer {
    /// A row expanded or collapsed: a bookmark folder keeps the state (saved);
    /// true when the row is a bookmark folder
    pub fn bookmarks_handle_row_toggled(&self, row: &RowObj, expanded: bool) -> bool {
        if !row.is("bm_folder") {
            return false;
        }
        let id = row.bm_id();
        let changed = self.bookmarks_with(|b| {
            let Some(at) = b.find_by_id(id) else { return false };
            let it = b.item_mut(&at);
            if it.folder && it.expanded != expanded {
                it.expanded = expanded;
                return true;
            }
            false
        });
        if changed == Some(true) {
            self.bookmarks_save();
        }
        true
    }
}

// ---- Dialogs ------------------------------------------------------------

/// Folder chooser entries: every folder under pos except `exclude` and its
/// subtree, their ids and their indented names
fn bm_collect_folders(list: &[Item], depth: usize, exclude: u32, ids: &mut Vec<u32>, labels: &mut Vec<String>) {
    for c in list {
        if !c.folder || c.id == exclude {
            continue;
        }
        labels.push(format!("{}{}", "    ".repeat(depth), text(&c.name)));
        ids.push(c.id);
        bm_collect_folders(&c.children, depth + 1, exclude, ids, labels);
    }
}

impl Explorer {
    /// The folder chooser: the top level then the folders outside exclude
    fn bm_folder_choices(&self, exclude: u32) -> (Vec<u32>, Vec<String>) {
        let mut ids = vec![0];
        let mut labels = vec![tr("Bookmarks (top level)")];
        self.bookmarks_with(|b| bm_collect_folders(&b.top, 1, exclude, &mut ids, &mut labels));
        (ids, labels)
    }
}

struct DialogOut {
    name: Vec<u8>,
    target: Option<Vec<u8>>,
    /// The folder chosen: its id, 0 for the top level
    parent: u32,
}

/// What bm_run_item_dialog() shows
struct ItemDialog<'a> {
    title: &'a str,
    ok_label: &'a str,
    is_folder: bool,
    allow_remove: bool,
    name: Option<&'a [u8]>,
    target: Option<&'a [u8]>,
    parent: u32,
    exclude: u32,
}

/// bookmark_item_dialog() with the parent folder chosen among the folders
/// outside `exclude`; icon (folders) is updated with the one chosen
fn bm_run_item_dialog(app: App, d: &ItemDialog, icon: Option<&mut &'static str>) -> (ResponseType, Option<DialogOut>) {
    let (ids, labels) = app.explorer.bm_folder_choices(d.exclude);
    let selected = ids.iter().position(|&id| id == d.parent).unwrap_or(0) as u32;
    let spec = BookmarkDialogSpec {
        title: d.title,
        ok_label: d.ok_label,
        is_folder: d.is_folder,
        allow_remove: d.allow_remove,
        name: d.name,
        target: d.target,
        icon: icon.as_ref().map(|i| **i),
        folders: &labels,
        folder: selected,
    };
    let (resp, out) = bookmark_item_dialog(app, &spec);
    let out = out.filter(|_| resp == ResponseType::Ok).map(|o| {
        if let (Some(inout), Some(chosen)) = (icon, o.icon) {
            *inout = chosen;
        }
        DialogOut { name: o.name, target: o.target, parent: ids.get(o.folder as usize).copied().unwrap_or(0) }
    });
    (resp, out)
}

// ---- Actions ------------------------------------------------------------

impl Explorer {
    /// Folder where a new item should go: selected folder, parent of the
    /// selected link, or the top level
    fn bm_context_folder(&self) -> Pos {
        match self.bm_selected_node() {
            None => Pos::new(),
            Some(mut at) => {
                if !self.bookmarks_with(|b| b.is_folder(&at)).unwrap_or(false) {
                    at.pop();
                }
                at
            }
        }
    }
}

fn bm_after_change(app: App, select_id: u32) {
    app.explorer.bookmarks_save();
    bm_refresh_select(app, select_id);
}

impl Bookmarks {
    /// Mark the folder at pos expanded (not the top level)
    fn expand(&mut self, pos: &[usize]) {
        if self.is_folder(pos) {
            self.item_mut(pos).expanded = true;
        }
    }
}

/// Add a link into the folder at parent (the top level when empty), last
/// folder used then, and the view rebuilt on it
fn bm_add_into(app: App, parent: &[usize], name: &[u8], target: &[u8]) {
    let Some(id) = app.explorer.bookmarks_with(|b| {
        let item = b.new_item(false, name, target);
        let id = item.id;
        b.append(parent, item);
        b.expand(parent);
        b.last_folder_id = b.folder_id(parent);
        id
    }) else {
        return;
    };
    bm_after_change(app, id);
}

/// name_hint None or empty: the default name of init_target
fn bm_add_dialog(app: App, init_target: Option<&[u8]>, name_hint: Option<&[u8]>, parent: &[usize]) {
    let init_name = match name_hint.filter(|n| !n.is_empty()) {
        Some(n) => Some(n.to_vec()),
        None => init_target.map(|t| bookmark_default_name(Some(t))),
    };
    let parent_id = app.explorer.bookmarks_with(|b| b.folder_id(parent)).unwrap_or(0);
    let d = ItemDialog {
        title: &tr("Add Bookmark"),
        ok_label: &tr("_Add"),
        is_folder: false,
        allow_remove: false,
        name: init_name.as_deref(),
        target: init_target,
        parent: parent_id,
        exclude: 0,
    };
    if let (_, Some(out)) = bm_run_item_dialog(app, &d, None) {
        if let Some(target) = &out.target {
            let into = app.explorer.bookmarks_with(|b| b.folder_pos(out.parent)).unwrap_or_default();
            bm_add_into(app, &into, &out.name, target);
        }
    }
}

/// Delete the saved workspace or search files of the links in an item
fn bm_remove_snapshots(it: &Item) {
    if !it.folder {
        if let Some(id) = session_target_id(&it.target) {
            session_snapshot_remove(id);
        }
        if let Some(search_id) = deep_search_target_id(&it.target) {
            deep_search_store_remove(search_id);
        }
    }
    for c in &it.children {
        bm_remove_snapshots(c);
    }
}

/// Delete the item at `at`, after a question when confirm
pub(crate) fn bm_delete_node(app: App, at: &[usize], confirm: bool) {
    if at.is_empty() {
        return;
    }
    let Some((id, folder, name, n)) = app.explorer.bookmarks_with(|b| {
        let it = b.item(at);
        fn count(list: &[Item]) -> u32 {
            list.iter().map(|c| 1 + count(&c.children)).sum()
        }
        (it.id, it.folder, it.name.clone(), count(&it.children))
    }) else {
        return;
    };
    if confirm {
        // Always confirm, like the other views: bookmarks have no undo or trash
        let msg = if folder && n > 0 {
            let fmt = ntr(
                "Delete the folder “%s” and the %u item it contains?",
                "Delete the folder “%s” and the %u items it contains?",
                n as u64,
            );
            printf_su(&fmt, &name, &[n])
        } else if folder {
            printf_s(tr_static("Delete the empty folder “%s”?"), &name)
        } else {
            printf_s(tr_static("Delete the bookmark “%s”?"), &name)
        };
        let title = if folder { tr("Delete Folder") } else { tr("Delete Bookmark") };
        if !bookmark_message(&app.frame.window, &title, &text(&msg), &tr("_Delete"), Some(&tr("_Cancel"))) {
            return;
        }
    }
    // The item where it is now (the dialog's main loop may have changed the tree)
    let Some((select_id, it)) = app
        .explorer
        .bookmarks_with(|b| {
            let at = b.find_by_id(id)?;
            let (last, up) = at.split_last().unwrap();
            let siblings = b.children(up);
            let next = if last + 1 < siblings.len() {
                Some(last + 1)
            } else if *last > 0 {
                Some(last - 1)
            } else {
                None
            };
            let select_id = match next {
                Some(i) => siblings[i].id,
                None => b.folder_id(up),
            };
            // The folder last used may go with it: its id, never given again,
            // is then not found, which is the top level
            Some((select_id, b.children_mut(up).remove(*last)))
        })
        .flatten()
    else {
        return;
    };
    bm_remove_snapshots(&it);
    drop(it);
    bm_after_change(app, select_id);
}

fn bm_edit_node(app: App, at: &[usize], allow_remove: bool) {
    if at.is_empty() {
        return;
    }
    let Some((folder, id, name, target, mut icon, parent)) = app.explorer.bookmarks_with(|b| {
        let it = b.item(at);
        (it.folder, it.id, it.name.clone(), it.target.clone(), it.icon, b.folder_id(&at[..at.len() - 1]))
    }) else {
        return;
    };
    let d = ItemDialog {
        title: &if folder { tr("Edit Folder") } else { tr("Edit Bookmark") },
        ok_label: &tr("_Save"),
        is_folder: folder,
        allow_remove,
        name: Some(&name),
        target: if folder { None } else { Some(&target) },
        parent,
        exclude: if folder { id } else { 0 },
    };
    let (resp, out) = bm_run_item_dialog(app, &d, Some(&mut icon));
    if resp == ResponseType::Reject {
        // The dialog may have changed the tree: the item where it is now
        if let Some(at) = app.explorer.bookmarks_with(|b| b.find_by_id(id)).flatten() {
            bm_delete_node(app, &at, false);
        }
    } else if let Some(out) = out {
        let found = app.explorer.bookmarks_with(|b| {
            let Some(at) = b.find_by_id(id) else { return false };
            {
                let it = b.item_mut(&at);
                it.name = out.name;
                it.icon = icon;
                if let (false, Some(t)) = (it.folder, out.target) {
                    it.target = t;
                }
            }
            let parent_id = b.folder_id(&at[..at.len() - 1]);
            if out.parent != parent_id {
                let (last, up) = at.split_last().unwrap();
                let item = b.children_mut(up).remove(*last);
                let into = b.folder_pos(out.parent);
                b.append(&into, item);
                b.expand(&into);
            }
            true
        });
        if found == Some(true) {
            bm_after_change(app, id);
        }
    }
}

/// Add a bookmark (dialog) in the folder of the selection
pub fn bookmarks_add(app: App) {
    if !app.explorer.bookmarks_loaded() {
        return;
    }
    let parent = app.explorer.bm_context_folder();
    bm_add_dialog(app, app.explorer.base_dir.get().as_deref(), None, &parent);
}

impl Explorer {
    /// The folder a new internal link goes to: the folder of the selection in
    /// the bookmarks view, else the folder last used
    fn bm_default_parent(&self) -> Option<Pos> {
        if self.view_is(SidebarView::Bookmarks) {
            Some(self.bm_context_folder())
        } else {
            self.bookmarks_with(|b| b.find_by_id(b.last_folder_id)).flatten()
        }
    }
}

/// Add a link to a saved workspace (target from session_target_make()) in
/// the folder of the selection, and select it
pub fn bookmarks_add_session(app: App, name: &[u8], target: &[u8]) {
    if !app.explorer.bookmarks_loaded() {
        return;
    }
    let parent = if app.explorer.view_is(SidebarView::Bookmarks) {
        app.explorer.bm_context_folder()
    } else {
        app.explorer.bookmarks_with(|b| b.folder_pos(b.last_folder_id)).unwrap_or_default()
    };
    bm_add_into(app, &parent, name, target);
}

impl Explorer {
    /// Indented folder names for a folder dropdown, and the index of the
    /// context or last used folder; empty before Explorer::bookmarks_init()
    pub fn bookmarks_folder_names(&self) -> (Vec<String>, u32) {
        if !self.bookmarks_loaded() {
            return (Vec::new(), 0);
        }
        let (ids, labels) = self.bm_folder_choices(0);
        let mut default = 0;
        if let Some(def) = self.bm_default_parent() {
            if let Some((def_id, usable)) =
                self.bookmarks_with(|b| (b.folder_id(&def), def.is_empty() || b.is_folder(&def)))
            {
                if usable {
                    if let Some(i) = ids.iter().position(|&id| id == def_id) {
                        default = i as u32;
                    }
                }
            }
        }
        (labels, default)
    }
}

/// Add a link with an internal target (saved search or workspace) into the
/// folder at folder_idx (same order as Explorer::bookmarks_folder_names()), and select it
pub fn bookmarks_add_fixed_at(app: App, name: &[u8], target: &[u8], folder_idx: u32) {
    if !app.explorer.bookmarks_loaded() {
        return;
    }
    let (ids, _) = app.explorer.bm_folder_choices(0);
    let id = ids.get(folder_idx as usize).copied().unwrap_or(0);
    let parent = app.explorer.bookmarks_with(|b| b.folder_pos(id)).unwrap_or_default();
    bm_add_into(app, &parent, name, target);
}

/// Add a bookmark to target (a path or a URL), name proposed in the dialog
/// (None: from the target), or edit the bookmark that already links there
fn bm_add_link(app: App, target: Option<&[u8]>, name: Option<&[u8]>) {
    let Some(target) = target.filter(|t| !t.is_empty()) else { return };
    let Some((existing, parent)) =
        app.explorer.bookmarks_with(|b| (b.find_link_by_target(target), b.folder_pos(b.last_folder_id)))
    else {
        return;
    };
    if let Some(existing) = existing {
        bm_edit_node(app, &existing, true);
    } else {
        bm_add_dialog(app, Some(target), name, &parent);
    }
}

/// Ctrl+D: in the files view, bookmark the selected entry (or the current
/// directory); an existing bookmark for it opens in the edit dialog instead,
/// where it can also be removed. In the bookmarks view, add a new bookmark.
pub fn bookmarks_add_from_context(app: App) {
    if !app.explorer.bookmarks_loaded() {
        return;
    }
    if app.explorer.view_is(SidebarView::Bookmarks) {
        bookmarks_add(app);
        return;
    }
    let mut target = None;
    if app.explorer.view_is(SidebarView::Files) {
        target = app
            .explorer
            .selected_row()
            .filter(|r| r.is("dir") || r.is("file"))
            .map(|r| r.path_bytes())
            .filter(|p| !p.is_empty());
    }
    let target = target.or_else(|| app.explorer.base_dir.get());
    bm_add_link(app, target.as_deref(), None);
}

/// AppEvent::AddBookmark: add a bookmark to app.requests.bookmark_target,
/// named app.requests.bookmark_name in the dialog, or edit the one already
/// linking there
pub fn bookmarks_add_requested(app: App) {
    let target = app.requests.bookmark_target.take();
    let name = app.requests.bookmark_name.take();
    bm_add_link(app, target.as_deref(), name.as_deref());
}

/// Create a bookmark folder (dialog) in the folder of the selection
pub fn bookmarks_new_folder(app: App) {
    if !app.explorer.bookmarks_loaded() {
        return;
    }
    let mut icon = BOOKMARK_FOLDER_ICON_DEFAULT;
    let context = app.explorer.bm_context_folder();
    let d = ItemDialog {
        title: &tr("New Bookmark Folder"),
        ok_label: &tr("_Create"),
        is_folder: true,
        allow_remove: false,
        name: None,
        target: None,
        parent: app.explorer.bookmarks_with(|b| b.folder_id(&context)).unwrap_or(0),
        exclude: 0,
    };
    let (_, out) = bm_run_item_dialog(app, &d, Some(&mut icon));
    let Some(out) = out.filter(|o| !o.name.is_empty()) else { return };
    let Some(id) = app.explorer.bookmarks_with(|b| {
        let mut item = b.new_item(true, &out.name, b"");
        item.expanded = true;
        item.icon = icon;
        let id = item.id;
        let into = b.folder_pos(out.parent);
        b.append(&into, item);
        b.expand(&into);
        id
    }) else {
        return;
    };
    bm_after_change(app, id);
}

/// Edit the selected bookmark or folder (dialog)
pub fn bookmarks_edit_selected(app: App) {
    if let Some(at) = app.explorer.bm_selected_node() {
        bm_edit_node(app, &at, false);
    }
}

/// Delete the selected bookmark or folder (after a question)
pub fn bookmarks_delete_selected(app: App) {
    if let Some(at) = app.explorer.bm_selected_node() {
        bm_delete_node(app, &at, true);
    }
}

/// Move the selected item up (delta < 0) or down among its siblings
pub fn bookmarks_move_selected(app: App, delta: i32) {
    let Some(at) = app.explorer.bm_selected_node() else { return };
    let Some(Some(id)) = app.explorer.bookmarks_with(|b| {
        let (last, up) = at.split_last().unwrap();
        let list = b.children_mut(up);
        let other = if delta < 0 && *last > 0 {
            last - 1
        } else if delta > 0 && last + 1 < list.len() {
            last + 1
        } else {
            return None;
        };
        list.swap(*last, other);
        Some(list[other].id)
    }) else {
        return;
    };
    bm_after_change(app, id);
}

/// Folders first, then by name (case folded, collated); reversed for Z–A
fn bm_compare(a: &Item, b: &Item, desc: bool) -> std::cmp::Ordering {
    if a.folder != b.folder {
        return if a.folder { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater };
    }
    let res = utf8_collate(&casefold(&a.name), &casefold(&b.name));
    let res = if desc { -res } else { res };
    res.cmp(&0)
}

fn bm_sort_children(list: &mut [Item], desc: bool) {
    list.sort_by(|a, b| bm_compare(a, b, desc));
    for c in list.iter_mut() {
        if c.folder {
            bm_sort_children(&mut c.children, desc);
        }
    }
}

/// Sort every level A–Z, then Z–A on the next toggle
pub fn bookmarks_toggle_sort(app: App) {
    if !app.explorer.bookmarks_loaded() {
        return;
    }
    let sel_id = app.explorer.bm_selected_id();
    let sorted = app.explorer.bookmarks_with(|b| {
        b.sort_desc = !b.sort_desc;
        let desc = b.sort_desc;
        bm_sort_children(&mut b.top, desc);
    });
    if sorted.is_none() {
        return;
    }
    bm_after_change(app, sel_id);
}

fn bm_any_expanded(list: &[Item]) -> bool {
    list.iter().any(|c| c.folder && (c.expanded || bm_any_expanded(&c.children)))
}

fn bm_set_expanded_all(list: &mut [Item], expanded: bool) {
    for c in list.iter_mut() {
        if c.folder {
            c.expanded = expanded;
            bm_set_expanded_all(&mut c.children, expanded);
        }
    }
}

impl Explorer {
    /// True when a folder is expanded: the collapse / expand toggle collapses
    pub fn bookmarks_any_expanded(&self) -> bool {
        self.bookmarks_with(|b| bm_any_expanded(&b.top)).unwrap_or(false)
    }
}

/// Collapse every folder when one is expanded, else expand them all
pub fn bookmarks_toggle_collapse_expand(app: App) {
    let Some(expand) = app.explorer.bookmarks_with(|b| {
        let expand = !bm_any_expanded(&b.top);
        bm_set_expanded_all(&mut b.top, expand);
        expand
    }) else {
        return;
    };
    let mut sel = app.explorer.bm_selected_node();
    // Keep a visible row selected when collapsing
    if let (false, Some(at)) = (expand, sel.as_mut()) {
        at.truncate(1);
    }
    let id = sel.and_then(|at| app.explorer.bookmarks_with(|b| b.item(&at).id)).unwrap_or(0);
    bm_after_change(app, id);
}
