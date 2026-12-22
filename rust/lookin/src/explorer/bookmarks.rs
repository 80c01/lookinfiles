//! Bookmark manager (explorer/bookmarks.rs): named links to
//! directories, files or URLs, organized in user-defined virtual folders.
//! Persisted as XML in ~/.config/lookinfiles/bookmarks.xml (the legacy flat
//! "bookmarks" file is migrated on first start).
//!
//! The tree is a Rust tree of items; its nodes are addressed by the
//! positions from the top (`Pos`), the top level being the empty one. It
//! is in the application's Ext, borrowed only inside bm_with() (never
//! across a call out of the tree: a dialog, a save, a rebuild), and is
//! reached again after every call that may run a main loop.

use crate::core::app_events::{APP_EVENT_CHROME_CHANGED, APP_EVENT_PREVIEW_STALE};
use crate::core::app_types::{App, app_static, AppData};
use crate::explorer::bookmark_dialog::{bookmark_default_name, bookmark_display_location, bookmark_item_dialog,
                                       bookmark_message, BookmarkDialogSpec};
use crate::explorer::bookmark_icons::{bookmark_icon_apply, bookmark_icon_check};
use crate::explorer::explorer_row::RowObj;
use crate::explorer::explorer_tree::ExplorerTreeObj;
use crate::explorer::file_list::{SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_FILES};
use crate::explorer::tree_nav::{block_selection_handler, cancel_dir_scan, explorer_view, tree_nav_reveal,
                                tree_nav_reveal_quietly, tree_nav_select_first, tree_nav_selected_row, tree_nav_tree};
use crate::gettext::{ntr, tr, tr_static_cstr};
use crate::glib::{casefold, markup_escape, markup_parse, path_bytes, printf_s, printf_su, strip, utf8_collate,
                  MarkupFlow, MarkupHandler};
use crate::notes::notebook_icons::{bookmark_folder_icon_normalize, BOOKMARK_FOLDER_ICON_DEFAULT};
use crate::search::deep_search_store::{deep_search_store_remove, deep_search_target_id};
use crate::theme::palette::{palette_color, PAL_FG_FAINT};
use crate::widgets::dialog::{APP_RESPONSE_OK, APP_RESPONSE_REJECT};
use crate::workspace::session_store::{session_snapshot_remove, session_target_id};
use gtk4::glib;
use std::cell::RefCell;
use std::ffi::{c_int, c_uint, CStr};
use std::path::PathBuf;

/// One item of the bookmark tree
pub(crate) struct Item {
    pub(crate) id: c_uint,               // session-unique id, stored in ExplorerRow.bm_id
    pub(crate) folder: bool,             // virtual organizational folder
    pub(crate) name: Vec<u8>,            // user-visible name
    pub(crate) target: Vec<u8>,          // links only: absolute path or URI
    pub(crate) expanded: bool,           // folders only: expanded in the explorer panel
    pub(crate) icon: &'static CStr,      // folders only: glyph from NOTEBOOK_ICONS
    pub(crate) children: Vec<Item>,
}

/// The bookmark tree and its counters (in the application's Ext)
pub(crate) struct Bookmarks {
    pub(crate) top: Vec<Item>, // the top level
    next_id: c_uint,           // last assigned item id
    last_folder_id: c_uint,    // folder last used when adding a bookmark (0 = top level)
    sort_desc: bool,           // Z–A after the last sort toggle
}

/// Positions from the top level down to an item; empty: the top level
pub(crate) type Pos = Vec<usize>;

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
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
    pub(crate) fn folder_id(&self, pos: &[usize]) -> c_uint {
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
    pub(crate) fn find_by_id_under(&self, pos: &[usize], id: c_uint) -> Option<Pos> {
        if id == 0 {
            return None;
        }
        fn walk(list: &[Item], id: c_uint, at: &mut Pos) -> bool {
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

    pub(crate) fn find_by_id(&self, id: c_uint) -> Option<Pos> {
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
    pub(crate) fn folder_pos(&self, id: c_uint) -> Pos {
        self.find_by_id(id).unwrap_or_default()
    }
}

/// f on the bookmarks (in the application's Ext), None before
/// bookmarks_init() or for a NULL app; f only reads or changes the tree
/// (no call out of it: no dialog, save or rebuild)
pub(crate) fn bm_with<R>(app: *mut AppData, f: impl FnOnce(&mut Bookmarks) -> R) -> Option<R> {
    if app.is_null() {
        return None;
    }
    let cell = app_static(app).ext.get::<RefCell<Bookmarks>>()?;
    let r = f(&mut cell.borrow_mut());
    Some(r)
}

fn emit(app: App, event: c_int) {
    crate::core::app_events::emit(app.as_raw(), event);
}

fn view_is(app: App, view: c_int) -> bool {
    explorer_view(app.as_raw()) == Some(view)
}

/// The folder files are listed from, None when unset
fn base_dir(app: App) -> Option<Vec<u8>> {
    app.base_dir.get()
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
            out.extend_from_slice(&markup_escape(c.icon.to_bytes()));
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

/// Write the bookmarks file (nothing before bookmarks_init())
pub fn bookmarks_save(app: *mut AppData) {
    let Some(mut out) = bm_with(app, |b| {
        let mut out = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<bookmarks version=\"2\">\n".to_vec();
        bm_write_children(&mut out, &b.top, 1);
        out
    }) else {
        return;
    };
    out.extend_from_slice(b"</bookmarks>\n");
    let _ = glib::file_set_contents(bm_config_file("bookmarks.xml"), &out);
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
            let mut item = self.b.new_item(true, name.unwrap_or(fallback.to_bytes()), b"");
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

/// Import the pre-v2 flat file: one path per line, "BM::name" for folders
fn bm_import_legacy(b: &mut Bookmarks) -> bool {
    let Ok(content) = std::fs::read(bm_config_file("bookmarks")) else { return false };
    let mut imported = false;
    for line in content.split(|&c| c == b'\n') {
        let line = strip(line);
        if line.is_empty() {
            continue;
        }
        let item = if let Some(name) = line.strip_prefix(b"BM::") {
            Some(b.new_item(true, name, b""))
        } else if b.find_link_by_target(line).is_none() {
            let name = bookmark_default_name(Some(line));
            Some(b.new_item(false, &name, line))
        } else {
            None
        };
        if let Some(item) = item {
            b.top.push(item);
            imported = true;
        }
    }
    imported
}

/// Read the bookmarks file (or import the legacy one)
pub fn bookmarks_init(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let mut b = Box::new(Bookmarks::new());
    let path = bm_config_file("bookmarks.xml");
    let imported = match std::fs::read(&path) {
        Ok(content) => {
            // An empty file is no error (the C parsed nothing)
            if !strip(&content).is_empty() {
                let mut parser = BmParser { b: &mut b, current: Pos::new() };
                if markup_parse(&content, 0, &mut parser).is_err() {
                    glib::g_warning!(None::<&str>, "Bookmarks file {} is malformed; entries after the error were skipped",
                                     text(&path_bytes(&path)));
                }
            }
            false
        }
        Err(_) => bm_import_legacy(&mut b),
    };
    // bookmarks_free() takes it back
    let cell = app_static(app).ext.get_or_init::<RefCell<Bookmarks>>();
    *cell.borrow_mut() = *b;
    if imported {
        bookmarks_save(app);
    }
}

/// True between bookmarks_init() and bookmarks_free()
pub fn bookmarks_loaded(app: *mut AppData) -> bool {
    !app.is_null() && app_static(app).ext.has::<RefCell<Bookmarks>>()
}

pub fn bookmarks_free(app: *mut AppData) {
    if !bookmarks_loaded(app) {
        return;
    }
    // No borrow of them left
    drop(app_static(app).ext.take::<RefCell<Bookmarks>>());
}

// ---- Explorer panel rendering --------------------------------------------

fn bm_append_placeholder(parent: &RowObj, label: &CStr) {
    parent.append("-", b"", label.to_bytes(), b"");
}

/// The view shows the bookmarks (with its tree)
fn bm_view_shown(app: App) -> bool {
    tree_nav_tree(app.as_raw()).is_some() && view_is(app, SIDEBAR_VIEW_BOOKMARKS)
}

/// The rows of the items under pos, under parent
fn bm_append_children(app: App, parent: &RowObj, pos: &[usize]) {
    let n = bm_with(app.as_raw(), |b| b.children(pos).len()).unwrap_or(0);
    for i in 0..n {
        let mut at = pos.to_vec();
        at.push(i);
        let Some((folder, id, name, target, icon, count)) = bm_with(app.as_raw(), |b| {
            (i < b.children(pos).len()).then(|| {
                let it = b.item(&at);
                (it.folder, it.id, it.name.clone(), it.target.clone(), it.icon, it.children.len())
            })
        }).flatten() else {
            break; // changed meanwhile
        };
        let faint = palette_color(PAL_FG_FAINT as c_int);
        if folder {
            let Some(row) = parent.append_container("bm_folder", &name, &name, b"") else { continue };
            row.set_glyph(icon.to_bytes());
            if count > 0 {
                row.set_badge(format!("<span foreground=\"{}\">{count}</span>", faint.as_str()));
            }
            row.set_bm_id(id);
            if count > 0 {
                bm_append_children(app, &row, &at);
            } else {
                bm_append_placeholder(&row, tr_static_cstr("  (empty)"));
            }
        } else {
            bookmark_icon_check(app.as_raw(), &target);
            let loc = bookmark_display_location(Some(&target));
            let badge = format!("<span foreground=\"{}\" size=\"small\">{}</span>", faint.as_str(),
                                glib::markup_escape_text(&text(&loc)));
            let Some(row) = parent.append("bookmark", &name, &name, &target) else { continue };
            bookmark_icon_apply(&row);
            row.set_badge(badge.as_bytes());
            row.set_bm_id(id);
        }
    }
}

/// The rows of the bookmarks view under root
pub fn bookmarks_append_rows(root: &RowObj, app: *mut AppData) {
    let app = app_static(app);
    let Some(empty) = bm_with(app.as_raw(), |b| b.top.is_empty()) else { return };
    if empty {
        bm_append_placeholder(root, tr_static_cstr("No bookmarks yet — press a or Ctrl+D to add one"));
        return;
    }
    bm_append_children(app, root, &[]);
}

fn bm_reexpand_level(app: App, tree: &ExplorerTreeObj, parent: &RowObj) {
    let mut i = 0;
    while let Some(child) = parent.child(i) {
        let id = child.bm_id();
        let expanded = bm_with(app.as_raw(), |b| {
            b.find_by_id(id).is_some_and(|at| b.item(&at).folder && b.item(&at).expanded)
        }).unwrap_or(false);
        if expanded {
            tree.set_expanded(&child, true);
            bm_reexpand_level(app, tree, &child);
        }
        i += 1;
    }
}

/// Expand again the folders saved expanded
pub fn bookmarks_reexpand(app: *mut AppData) {
    let app = app_static(app);
    if !bm_view_shown(app) || !bookmarks_loaded(app.as_raw()) {
        return;
    }
    if let Some(tree) = tree_nav_tree(app.as_raw()) {
        bm_reexpand_level(app, &tree, &tree.root());
    }
}

/// The row of an item id (held by the tree)
pub(crate) fn bm_find_row_by_id(app: *mut AppData, id: c_uint) -> Option<RowObj> {
    if id == 0 {
        return None;
    }
    tree_nav_tree(app)?.root().find(&mut |r| r.bm_id() == id)
}

/// prev_path: path of the row selected before the rebuild (None if none)
fn bm_select_id(app: App, id: c_uint, prev_path: Option<&[u8]>) -> bool {
    let Some(row) = bm_find_row_by_id(app.as_raw(), id) else { return false };
    if prev_path.is_none_or(|p| !row.path_is(p)) {
        return tree_nav_reveal(app.as_raw(), &row);
    }
    // The same row again (e.g. a file saved): its preview is re-rendered
    // without bringing the preview tab in front of the editor
    if !tree_nav_reveal_quietly(app.as_raw(), &row) {
        return false;
    }
    emit(app, APP_EVENT_PREVIEW_STALE);
    true
}

/// The item of the row selected in the bookmarks view
pub(crate) fn bm_selected_node(app: *mut AppData) -> Option<Pos> {
    let app = app_static(app);
    if !bm_view_shown(app) {
        return None;
    }
    let row = tree_nav_selected_row(app.as_raw())?;
    let id = row.bm_id();
    bm_with(app.as_raw(), |b| b.find_by_id(id)).flatten()
}

/// The id of the item selected in the bookmarks view, 0 when none
fn bm_selected_id(app: App) -> c_uint {
    bm_selected_node(app.as_raw()).and_then(|at| bm_with(app.as_raw(), |b| b.item(&at).id)).unwrap_or(0)
}

/// Rebuild the bookmarks view synchronously and select the given item
fn bm_refresh_select(app: App, select_id: c_uint) {
    let Some(tree) = tree_nav_tree(app.as_raw()).filter(|_| bm_view_shown(app)) else {
        emit(app, APP_EVENT_CHROME_CHANGED);
        return;
    };
    // A pending directory scan would overwrite the bookmarks listing
    cancel_dir_scan(app.as_raw());
    app.dir_scan_pending.set(false);

    let prev_path = tree_nav_selected_row(app.as_raw()).filter(|p| p.bm_id() == select_id).map(|p| p.path_bytes());
    block_selection_handler(app.as_raw(), true);
    tree.clear();
    let root = tree.root();
    bookmarks_append_rows(&root, app.as_raw());
    if bookmarks_loaded(app.as_raw()) {
        bm_reexpand_level(app, &tree, &root);
    }
    block_selection_handler(app.as_raw(), false);
    if !bm_select_id(app, select_id, prev_path.as_deref()) {
        tree_nav_select_first(app.as_raw());
    }
    emit(app, APP_EVENT_CHROME_CHANGED);
}

/// Rebuild the bookmarks view, the selection kept
pub fn bookmarks_refresh(app: *mut AppData) {
    let app = app_static(app);
    let id = bm_selected_id(app);
    bm_refresh_select(app, id);
}

/// A row expanded or collapsed: a bookmark folder keeps the state (saved);
/// true when the row is a bookmark folder
pub fn bookmarks_handle_row_toggled(app: *mut AppData, row: &RowObj, expanded: bool) -> bool {
    if app.is_null() || !row.is("bm_folder") {
        return false;
    }
    let id = row.bm_id();
    let changed = bm_with(app, |b| {
        let Some(at) = b.find_by_id(id) else { return false };
        let it = b.item_mut(&at);
        if it.folder && it.expanded != expanded {
            it.expanded = expanded;
            return true;
        }
        false
    });
    if changed == Some(true) {
        bookmarks_save(app);
    }
    true
}

// ---- Dialogs ------------------------------------------------------------

/// Folder chooser entries: every folder under pos except `exclude` and its
/// subtree, their ids and their indented names
fn bm_collect_folders(list: &[Item], depth: usize, exclude: c_uint, ids: &mut Vec<c_uint>, labels: &mut Vec<String>) {
    for c in list {
        if !c.folder || c.id == exclude {
            continue;
        }
        labels.push(format!("{}{}", "    ".repeat(depth), text(&c.name)));
        ids.push(c.id);
        bm_collect_folders(&c.children, depth + 1, exclude, ids, labels);
    }
}

/// The folder chooser: the top level then the folders outside exclude
fn bm_folder_choices(app: App, exclude: c_uint) -> (Vec<c_uint>, Vec<String>) {
    let mut ids = vec![0];
    let mut labels = vec![tr_text("Bookmarks (top level)")];
    bm_with(app.as_raw(), |b| bm_collect_folders(&b.top, 1, exclude, &mut ids, &mut labels));
    (ids, labels)
}

struct DialogOut {
    name: Vec<u8>,
    target: Option<Vec<u8>>,
    /// The folder chosen: its id, 0 for the top level
    parent: c_uint,
}

/// What bm_run_item_dialog() shows
struct ItemDialog<'a> {
    title: &'a str,
    ok_label: &'a str,
    is_folder: bool,
    allow_remove: bool,
    name: Option<&'a [u8]>,
    target: Option<&'a [u8]>,
    parent: c_uint,
    exclude: c_uint,
}

/// bookmark_item_dialog() with the parent folder chosen among the folders
/// outside `exclude`; icon (folders) is updated with the one chosen
fn bm_run_item_dialog(app: App, d: &ItemDialog, icon: Option<&mut &'static CStr>) -> (c_int, Option<DialogOut>) {
    let (ids, labels) = bm_folder_choices(app, d.exclude);
    let selected = ids.iter().position(|&id| id == d.parent).unwrap_or(0) as c_uint;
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
    let (resp, out) = bookmark_item_dialog(app.as_raw(), &spec);
    let out = out.filter(|_| resp == APP_RESPONSE_OK).map(|o| {
        if let (Some(inout), Some(chosen)) = (icon, o.icon) {
            *inout = chosen;
        }
        DialogOut { name: o.name, target: o.target, parent: ids.get(o.folder as usize).copied().unwrap_or(0) }
    });
    (resp, out)
}

// ---- Actions ------------------------------------------------------------

/// Folder where a new item should go: selected folder, parent of the
/// selected link, or the top level
fn bm_context_folder(app: App) -> Pos {
    match bm_selected_node(app.as_raw()) {
        None => Pos::new(),
        Some(mut at) => {
            if !bm_with(app.as_raw(), |b| b.is_folder(&at)).unwrap_or(false) {
                at.pop();
            }
            at
        }
    }
}

fn bm_after_change(app: App, select_id: c_uint) {
    bookmarks_save(app.as_raw());
    bm_refresh_select(app, select_id);
}

/// Mark the folder at pos expanded (not the top level)
fn bm_expand(b: &mut Bookmarks, pos: &[usize]) {
    if b.is_folder(pos) {
        b.item_mut(pos).expanded = true;
    }
}

/// Add a link into the folder at parent (the top level when empty), last
/// folder used then, and the view rebuilt on it
fn bm_add_into(app: App, parent: &[usize], name: &[u8], target: &[u8]) {
    let Some(id) = bm_with(app.as_raw(), |b| {
        let item = b.new_item(false, name, target);
        let id = item.id;
        b.append(parent, item);
        bm_expand(b, parent);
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
    let parent_id = bm_with(app.as_raw(), |b| b.folder_id(parent)).unwrap_or(0);
    let d = ItemDialog {
        title: &tr_text("Add Bookmark"),
        ok_label: &tr_text("_Add"),
        is_folder: false,
        allow_remove: false,
        name: init_name.as_deref(),
        target: init_target,
        parent: parent_id,
        exclude: 0,
    };
    if let (_, Some(out)) = bm_run_item_dialog(app, &d, None) {
        if let Some(target) = &out.target {
            let into = bm_with(app.as_raw(), |b| b.folder_pos(out.parent)).unwrap_or_default();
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
pub(crate) fn bm_delete_node(app: *mut AppData, at: &[usize], confirm: bool) {
    let app = app_static(app);
    if at.is_empty() {
        return;
    }
    let Some((id, folder, name, n)) = bm_with(app.as_raw(), |b| {
        let it = b.item(at);
        fn count(list: &[Item]) -> c_uint {
            list.iter().map(|c| 1 + count(&c.children)).sum()
        }
        (it.id, it.folder, it.name.clone(), count(&it.children))
    }) else {
        return;
    };
    if confirm {
        // Always confirm, like the other views: bookmarks have no undo or trash
        let msg = if folder && n > 0 {
            let fmt = ntr("Delete the folder “%s” and the %u item it contains?",
                          "Delete the folder “%s” and the %u items it contains?", n as u64);
            printf_su(&fmt, &name, &[n])
        } else if folder {
            printf_s(tr_static_cstr("Delete the empty folder “%s”?"), &name)
        } else {
            printf_s(tr_static_cstr("Delete the bookmark “%s”?"), &name)
        };
        let title = if folder { tr_text("Delete Folder") } else { tr_text("Delete Bookmark") };
        if !bookmark_message(app.as_raw(), &title, &text(&msg), &tr_text("_Delete"), Some(&tr_text("_Cancel"))) {
            return;
        }
    }
    // The item where it is now (the dialog's main loop may have changed the tree)
    let Some((select_id, it)) = bm_with(app.as_raw(), |b| {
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
        // is then not found, which is the top level (as the C's reset to it)
        Some((select_id, b.children_mut(up).remove(*last)))
    }).flatten() else {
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
    let Some((folder, id, name, target, mut icon, parent)) = bm_with(app.as_raw(), |b| {
        let it = b.item(at);
        (it.folder, it.id, it.name.clone(), it.target.clone(), it.icon, b.folder_id(&at[..at.len() - 1]))
    }) else {
        return;
    };
    let d = ItemDialog {
        title: &if folder { tr_text("Edit Folder") } else { tr_text("Edit Bookmark") },
        ok_label: &tr_text("_Save"),
        is_folder: folder,
        allow_remove,
        name: Some(&name),
        target: if folder { None } else { Some(&target) },
        parent,
        exclude: if folder { id } else { 0 },
    };
    let (resp, out) = bm_run_item_dialog(app, &d, Some(&mut icon));
    if resp == APP_RESPONSE_REJECT {
        // The dialog may have changed the tree: the item where it is now
        if let Some(at) = bm_with(app.as_raw(), |b| b.find_by_id(id)).flatten() {
            bm_delete_node(app.as_raw(), &at, false);
        }
    } else if let Some(out) = out {
        let found = bm_with(app.as_raw(), |b| {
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
                bm_expand(b, &into);
            }
            true
        });
        if found == Some(true) {
            bm_after_change(app, id);
        }
    }
}

/// Add a bookmark (dialog) in the folder of the selection
pub fn bookmarks_add(app: *mut AppData) {
    let app = app_static(app);
    if !bookmarks_loaded(app.as_raw()) {
        return;
    }
    let parent = bm_context_folder(app);
    bm_add_dialog(app, base_dir(app).as_deref(), None, &parent);
}

/// The folder a new internal link goes to: the folder of the selection in
/// the bookmarks view, else the folder last used
fn bm_default_parent(app: App) -> Option<Pos> {
    if view_is(app, SIDEBAR_VIEW_BOOKMARKS) {
        Some(bm_context_folder(app))
    } else {
        bm_with(app.as_raw(), |b| b.find_by_id(b.last_folder_id)).flatten()
    }
}

/// Add a link to a saved workspace (target from session_target_make()) in
/// the folder of the selection, and select it
pub fn bookmarks_add_session(app: *mut AppData, name: &[u8], target: &[u8]) {
    let app = app_static(app);
    if !bookmarks_loaded(app.as_raw()) {
        return;
    }
    let parent = if view_is(app, SIDEBAR_VIEW_BOOKMARKS) {
        bm_context_folder(app)
    } else {
        bm_with(app.as_raw(), |b| b.folder_pos(b.last_folder_id)).unwrap_or_default()
    };
    bm_add_into(app, &parent, name, target);
}

/// Indented folder names for a folder dropdown, and the index of the
/// context or last used folder; empty before bookmarks_init()
pub fn bookmarks_folder_names(app: *mut AppData) -> (Vec<String>, c_uint) {
    let app = app_static(app);
    if !bookmarks_loaded(app.as_raw()) {
        return (Vec::new(), 0);
    }
    let (ids, labels) = bm_folder_choices(app, 0);
    let mut default = 0;
    if let Some(def) = bm_default_parent(app) {
        if let Some((def_id, usable)) = bm_with(app.as_raw(), |b| (b.folder_id(&def), def.is_empty() || b.is_folder(&def))) {
            if usable {
                if let Some(i) = ids.iter().position(|&id| id == def_id) {
                    default = i as c_uint;
                }
            }
        }
    }
    (labels, default)
}

/// Add a link with an internal target (saved search or workspace) into the
/// folder at folder_idx (same order as bookmarks_folder_names()), and select it
pub fn bookmarks_add_fixed_at(app: *mut AppData, name: &[u8], target: &[u8], folder_idx: c_uint) {
    let app = app_static(app);
    if !bookmarks_loaded(app.as_raw()) {
        return;
    }
    let (ids, _) = bm_folder_choices(app, 0);
    let id = ids.get(folder_idx as usize).copied().unwrap_or(0);
    let parent = bm_with(app.as_raw(), |b| b.folder_pos(id)).unwrap_or_default();
    bm_add_into(app, &parent, name, target);
}

/// Add a bookmark to target (a path or a URL), name proposed in the dialog
/// (None: from the target), or edit the bookmark that already links there
fn bm_add_link(app: App, target: Option<&[u8]>, name: Option<&[u8]>) {
    let Some(target) = target.filter(|t| !t.is_empty()) else { return };
    let Some((existing, parent)) = bm_with(app.as_raw(), |b| (b.find_link_by_target(target), b.folder_pos(b.last_folder_id)))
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
pub fn bookmarks_add_from_context(app: *mut AppData) {
    let app = app_static(app);
    if !bookmarks_loaded(app.as_raw()) {
        return;
    }
    if view_is(app, SIDEBAR_VIEW_BOOKMARKS) {
        bookmarks_add(app.as_raw());
        return;
    }
    let mut target = None;
    if view_is(app, SIDEBAR_VIEW_FILES) {
        target = tree_nav_selected_row(app.as_raw())
            .filter(|r| r.is("dir") || r.is("file"))
            .map(|r| r.path_bytes())
            .filter(|p| !p.is_empty());
    }
    let target = target.or_else(|| base_dir(app));
    bm_add_link(app, target.as_deref(), None);
}

/// APP_EVENT_ADD_BOOKMARK: add a bookmark to app->bookmark_add_target,
/// named app->bookmark_add_name in the dialog, or edit the one already
/// linking there
///
/// # Safety
/// `app` the application.
pub unsafe extern "C" fn bookmarks_add_requested(app: *mut AppData) {
    let app = app_static(app);
    let target = app.bookmark_add_target.take();
    let name = app.bookmark_add_name.take();
    bm_add_link(app, target.as_deref(), name.as_deref());
}

/// Create a bookmark folder (dialog) in the folder of the selection
pub fn bookmarks_new_folder(app: *mut AppData) {
    let app = app_static(app);
    if !bookmarks_loaded(app.as_raw()) {
        return;
    }
    let mut icon = BOOKMARK_FOLDER_ICON_DEFAULT;
    let context = bm_context_folder(app);
    let d = ItemDialog {
        title: &tr_text("New Bookmark Folder"),
        ok_label: &tr_text("_Create"),
        is_folder: true,
        allow_remove: false,
        name: None,
        target: None,
        parent: bm_with(app.as_raw(), |b| b.folder_id(&context)).unwrap_or(0),
        exclude: 0,
    };
    let (_, out) = bm_run_item_dialog(app, &d, Some(&mut icon));
    let Some(out) = out.filter(|o| !o.name.is_empty()) else { return };
    let Some(id) = bm_with(app.as_raw(), |b| {
        let mut item = b.new_item(true, &out.name, b"");
        item.expanded = true;
        item.icon = icon;
        let id = item.id;
        let into = b.folder_pos(out.parent);
        b.append(&into, item);
        bm_expand(b, &into);
        id
    }) else {
        return;
    };
    bm_after_change(app, id);
}

/// Edit the selected bookmark or folder (dialog)
pub fn bookmarks_edit_selected(app: *mut AppData) {
    let app = app_static(app);
    if let Some(at) = bm_selected_node(app.as_raw()) {
        bm_edit_node(app, &at, false);
    }
}

/// Delete the selected bookmark or folder (after a question)
pub fn bookmarks_delete_selected(app: *mut AppData) {
    if let Some(at) = bm_selected_node(app) {
        bm_delete_node(app, &at, true);
    }
}

/// Move the selected item up (delta < 0) or down among its siblings
pub fn bookmarks_move_selected(app: *mut AppData, delta: c_int) {
    let app = app_static(app);
    let Some(at) = bm_selected_node(app.as_raw()) else { return };
    let Some(Some(id)) = bm_with(app.as_raw(), |b| {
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
pub fn bookmarks_toggle_sort(app: *mut AppData) {
    let app = app_static(app);
    if !bookmarks_loaded(app.as_raw()) {
        return;
    }
    let sel_id = bm_selected_id(app);
    let sorted = bm_with(app.as_raw(), |b| {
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

/// True when a folder is expanded: the collapse / expand toggle collapses
pub fn bookmarks_any_expanded(app: *mut AppData) -> bool {
    bm_with(app, |b| bm_any_expanded(&b.top)).unwrap_or(false)
}

/// Collapse every folder when one is expanded, else expand them all
pub fn bookmarks_toggle_collapse_expand(app: *mut AppData) {
    let app = app_static(app);
    let Some(expand) = bm_with(app.as_raw(), |b| {
        let expand = !bm_any_expanded(&b.top);
        bm_set_expanded_all(&mut b.top, expand);
        expand
    }) else {
        return;
    };
    let mut sel = bm_selected_node(app.as_raw());
    // Keep a visible row selected when collapsing
    if let (false, Some(at)) = (expand, sel.as_mut()) {
        at.truncate(1);
    }
    let id = sel.and_then(|at| bm_with(app.as_raw(), |b| b.item(&at).id)).unwrap_or(0);
    bm_after_change(app, id);
}
