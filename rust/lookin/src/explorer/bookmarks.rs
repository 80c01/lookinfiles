//! Bookmark manager (src/explorer/bookmarks.h): named links to
//! directories, files or URLs, organized in user-defined virtual folders.
//! Persisted as XML in ~/.config/lookinfiles/bookmarks.xml (the legacy flat
//! "bookmarks" file is migrated on first start).
//!
//! Written on the C API of GTK, as the C was. The tree is a Rust tree of
//! items in place of the C's GNode tree; its nodes are addressed by the
//! positions from the top (`Pos`), the top level being the empty one.

use crate::core::app_events::{app_emit, APP_EVENT_CHROME_CHANGED};
use crate::core::app_paths::app_config_dir;
use crate::core::app_types::AppData;
use crate::explorer::bookmark_dialog::{bookmark_default_name, bookmark_display_location, bookmark_item_dialog,
                                       bookmark_message, BookmarkDialogSpec};
use crate::explorer::bookmark_icons::{bookmark_icon_apply, bookmark_icon_check};
use crate::explorer::explorer_row::{explorer_row_append, explorer_row_append_container, explorer_row_child,
                                    explorer_row_find, explorer_row_is, explorer_row_n_children, explorer_row_set_badge,
                                    explorer_row_set_bm_id, explorer_row_set_glyph, ExplorerRow};
use crate::explorer::explorer_tree::{explorer_tree_clear, explorer_tree_get_root, explorer_tree_set_expanded};
use crate::explorer::file_list::SIDEBAR_VIEW_BOOKMARKS;
use crate::explorer::file_list::SIDEBAR_VIEW_FILES;
use crate::explorer::tree_nav::{reveal_row, reveal_row_quietly, select_first_row,
                                tree_nav_block_selection_handler, tree_nav_selected, tree_nav_unblock_selection_handler};
use crate::gettext::{ntr, tr_static};
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::notes::notebook_icons::bookmark_folder_icon_normalize;
use crate::search::deep_search_store::{deep_search_store_remove, deep_search_target_id};
use crate::theme::palette::{palette_color, PAL_FG_FAINT};
use crate::workspace::session_store::{session_snapshot_remove, session_target_id};
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::{null, null_mut};

extern "C" {
    fn g_log(domain: *const c_char, level: c_int, format: *const c_char, ...);
}

/// BOOKMARK_FOLDER_ICON_DEFAULT (notebook_icons.h)
const BOOKMARK_FOLDER_ICON_DEFAULT: &CStr = c"folder";
/// APP_EVENT_* (app_events.h)
const APP_EVENT_PREVIEW_STALE: c_int = 6;
/// APP_RESPONSE_REJECT / OK (dialog.h)
const APP_RESPONSE_REJECT: c_int = -2;
const APP_RESPONSE_OK: c_int = -5;

/// One item of the bookmark tree
pub(crate) struct Item {
    pub(crate) id: c_uint,          // session-unique id, stored in ExplorerRow.bm_id
    pub(crate) folder: bool,        // virtual organizational folder
    pub(crate) name: CString,       // user-visible name
    pub(crate) target: CString,     // links only: absolute path or URI
    pub(crate) expanded: bool,      // folders only: expanded in the explorer panel
    pub(crate) icon: *const c_char, // folders only: glyph from NOTEBOOK_ICONS (static)
    pub(crate) children: Vec<Item>,
}

/// The bookmark tree and its counters (app->bm)
pub(crate) struct Bookmarks {
    pub(crate) top: Vec<Item>,       // the top level
    next_id: c_uint,      // last assigned item id
    last_folder_id: c_uint, // folder last used when adding a bookmark (0 = top level)
    sort_desc: bool,      // Z–A after the last sort toggle
}

/// Positions from the top level down to an item; empty: the top level
type Pos = Vec<usize>;


fn cstring(text: *const c_char) -> CString {
    if text.is_null() {
        CString::default()
    } else {
        unsafe { CStr::from_ptr(text) }.to_owned()
    }
}

// ---- Model helpers ------------------------------------------------------

pub(crate) unsafe fn bm<'a>(app: *mut AppData) -> &'a mut Bookmarks {
    &mut *(*app).bm.cast::<Bookmarks>()
}

impl Bookmarks {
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

    pub(crate) fn new_item(&mut self, folder: bool, name: *const c_char, target: *const c_char) -> Item {
        self.next_id += 1;
        Item {
            id: self.next_id,
            folder,
            name: cstring(name),
            target: if folder { CString::default() } else { cstring(target) },
            expanded: false,
            icon: BOOKMARK_FOLDER_ICON_DEFAULT.as_ptr(),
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
    pub(crate) fn find_link_by_target(&self, target: &CStr) -> Option<Pos> {
        fn walk(list: &[Item], target: &CStr, at: &mut Pos) -> bool {
            for (i, c) in list.iter().enumerate() {
                at.push(i);
                if (!c.folder && c.target.as_c_str() == target) || walk(&c.children, target, at) {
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

// ---- Persistence (XML) --------------------------------------------------

unsafe fn bm_config_file(basename: &CStr) -> *mut c_char {
    let dir = app_config_dir();
    gffi::g_mkdir_with_parents(dir, 0o755);
    let path = gffi::g_build_filename(dir, basename.as_ptr(), null::<c_char>());
    gffi::g_free(dir.cast());
    path
}

unsafe fn bm_write_children(out: *mut gffi::GString, list: &[Item], depth: c_int) {
    for c in list {
        for _ in 0..depth {
            gffi::g_string_append(out, c"  ".as_ptr());
        }
        let line;
        if c.folder {
            line = gffi::g_markup_printf_escaped(c"<folder name=\"%s\" icon=\"%s\" expanded=\"%s\"%s>\n".as_ptr(),
                                                 c.name.as_ptr(), c.icon,
                                                 if c.expanded { c"true" } else { c"false" }.as_ptr(),
                                                 if c.children.is_empty() { c"/" } else { c"" }.as_ptr());
            gffi::g_string_append(out, line);
            if !c.children.is_empty() {
                bm_write_children(out, &c.children, depth + 1);
                for _ in 0..depth {
                    gffi::g_string_append(out, c"  ".as_ptr());
                }
                gffi::g_string_append(out, c"</folder>\n".as_ptr());
            }
        } else {
            line = gffi::g_markup_printf_escaped(c"<bookmark name=\"%s\" target=\"%s\"/>\n".as_ptr(), c.name.as_ptr(),
                                                 c.target.as_ptr());
            gffi::g_string_append(out, line);
        }
        gffi::g_free(line.cast());
    }
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_save(app: *mut AppData) {
    if app.is_null() || (*app).bm.is_null() {
        return;
    }
    let out = gffi::g_string_new(c"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<bookmarks version=\"2\">\n".as_ptr());
    bm_write_children(out, &bm(app).top, 1);
    gffi::g_string_append(out, c"</bookmarks>\n".as_ptr());
    let path = bm_config_file(c"bookmarks.xml");
    gffi::g_file_set_contents(path, (*out).str.cast(), (*out).len as isize, null_mut());
    gffi::g_free(path.cast());
    gffi::g_string_free(out, TRUE);
}

struct ParseState {
    app: *mut AppData,
    current: Pos,
}

unsafe extern "C" fn bm_parse_start(_ctx: *mut gffi::GMarkupParseContext, element: *const c_char,
                                    attr_names: *mut *const c_char, attr_values: *mut *const c_char,
                                    user_data: gffi::gpointer, _error: *mut *mut gffi::GError) {
    let st = &mut *user_data.cast::<ParseState>();
    let (mut name, mut target, mut expanded, mut icon) = (null::<c_char>(), null::<c_char>(), null::<c_char>(),
                                                           null::<c_char>());
    let mut i = 0;
    while !(*attr_names.add(i)).is_null() {
        let attr = *attr_names.add(i);
        let value = *attr_values.add(i);
        if gffi::g_strcmp0(attr, c"name".as_ptr()) == 0 {
            name = value;
        } else if gffi::g_strcmp0(attr, c"target".as_ptr()) == 0 {
            target = value;
        } else if gffi::g_strcmp0(attr, c"expanded".as_ptr()) == 0 {
            expanded = value;
        } else if gffi::g_strcmp0(attr, c"icon".as_ptr()) == 0 {
            icon = value;
        }
        i += 1;
    }
    let b = bm(st.app);
    let named = !name.is_null() && *name != 0;
    if gffi::g_strcmp0(element, c"folder".as_ptr()) == 0 {
        let mut item = b.new_item(true, if named { name } else { tr_static("Folder") }, null());
        item.expanded = gffi::g_strcmp0(expanded, c"true".as_ptr()) == 0;
        item.icon = bookmark_folder_icon_normalize(icon);
        st.current = b.append(&st.current, item);
    } else if gffi::g_strcmp0(element, c"bookmark".as_ptr()) == 0 && !target.is_null() && *target != 0 {
        let fallback = bookmark_default_name(target);
        let item = b.new_item(false, if named { name } else { fallback }, target);
        gffi::g_free(fallback.cast());
        b.append(&st.current, item);
    }
}

unsafe extern "C" fn bm_parse_end(_ctx: *mut gffi::GMarkupParseContext, element: *const c_char,
                                  user_data: gffi::gpointer, _error: *mut *mut gffi::GError) {
    let st = &mut *user_data.cast::<ParseState>();
    if gffi::g_strcmp0(element, c"folder".as_ptr()) == 0 && !st.current.is_empty() {
        st.current.pop();
    }
}

/// Import the pre-v2 flat file: one path per line, "BM::name" for folders
unsafe fn bm_import_legacy(app: *mut AppData) -> bool {
    let path = bm_config_file(c"bookmarks");
    let mut content: *mut c_char = null_mut();
    let mut imported = false;
    if gffi::g_file_get_contents(path, (&mut content as *mut *mut c_char).cast(), null_mut(), null_mut()) != FALSE {
        let lines = gffi::g_strsplit(content, c"\n".as_ptr(), -1);
        let mut i = 0;
        while !(*lines.add(i)).is_null() {
            let line = gffi::g_strchomp(gffi::g_strchug(*lines.add(i)));
            i += 1;
            if *line == 0 {
                continue;
            }
            let b = bm(app);
            let item = if gffi::g_str_has_prefix(line, c"BM::".as_ptr()) != FALSE {
                Some(b.new_item(true, line.add(4), null()))
            } else if b.find_link_by_target(CStr::from_ptr(line)).is_none() {
                let name = bookmark_default_name(line);
                let item = b.new_item(false, name, line);
                gffi::g_free(name.cast());
                Some(item)
            } else {
                None
            };
            if let Some(item) = item {
                b.top.push(item);
                imported = true;
            }
        }
        gffi::g_strfreev(lines);
        gffi::g_free(content.cast());
    }
    gffi::g_free(path.cast());
    imported
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_init(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    let b = Box::new(Bookmarks { top: Vec::new(), next_id: 0, last_folder_id: 0, sort_desc: false });
    (*app).bm = Box::into_raw(b).cast();

    let path = bm_config_file(c"bookmarks.xml");
    let mut content: *mut c_char = null_mut();
    let mut length: usize = 0;
    if gffi::g_file_get_contents(path, (&mut content as *mut *mut c_char).cast(), &mut length, null_mut()) != FALSE {
        let parser = gffi::GMarkupParser {
            start_element: Some(bm_parse_start),
            end_element: Some(bm_parse_end),
            text: None,
            passthrough: None,
            error: None,
        };
        let mut st = ParseState { app, current: Pos::new() };
        let ctx = gffi::g_markup_parse_context_new(&parser, 0, (&mut st as *mut ParseState).cast(), None);
        if gffi::g_markup_parse_context_parse(ctx, content, length as isize, null_mut()) == FALSE {
            g_log(null(), gffi::G_LOG_LEVEL_WARNING as c_int,
                  c"Bookmarks file %s is malformed; entries after the error were skipped".as_ptr(), path);
        }
        gffi::g_markup_parse_context_free(ctx);
        gffi::g_free(content.cast());
    } else if bm_import_legacy(app) {
        bookmarks_save(app);
    }
    gffi::g_free(path.cast());
}

/// TRUE between bookmarks_init() and bookmarks_free()
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_loaded(app: *const AppData) -> Gboolean {
    (!app.is_null() && !(*app).bm.is_null()) as Gboolean
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_free(app: *mut AppData) {
    if app.is_null() || (*app).bm.is_null() {
        return;
    }
    drop(Box::from_raw((*app).bm.cast::<Bookmarks>()));
    (*app).bm = null_mut();
}

// ---- Explorer panel rendering --------------------------------------------

unsafe fn bm_append_placeholder(parent: *mut ExplorerRow, label: *const c_char) {
    explorer_row_append(parent, c"-".as_ptr(), c"".as_ptr(), label, c"".as_ptr());
}

/// The rows of the items under pos, under parent
unsafe fn bm_append_children(app: *mut AppData, parent: *mut ExplorerRow, pos: &[usize]) {
    let n = bm(app).children(pos).len();
    for i in 0..n {
        if i >= bm(app).children(pos).len() {
            break; // changed meanwhile
        }
        let mut at = pos.to_vec();
        at.push(i);
        let (folder, id, name, target, icon, count) = {
            let it = bm(app).item(&at);
            (it.folder, it.id, it.name.clone(), it.target.clone(), it.icon, it.children.len())
        };
        if folder {
            let row = explorer_row_append_container(parent, c"bm_folder".as_ptr(), name.as_ptr(), name.as_ptr(),
                                                    c"".as_ptr());
            explorer_row_set_glyph(row, icon);
            if count > 0 {
                let badge = gffi::g_strdup_printf(c"<span foreground=\"%s\">%u</span>".as_ptr(),
                                                  palette_color(PAL_FG_FAINT as c_int), count as c_uint);
                explorer_row_set_badge(row, badge);
                gffi::g_free(badge.cast());
            }
            explorer_row_set_bm_id(row, id);
            if count > 0 {
                bm_append_children(app, row, &at);
            } else {
                bm_append_placeholder(row, tr_static("  (empty)"));
            }
        } else {
            bookmark_icon_check(app, target.as_ptr());
            let loc = bookmark_display_location(target.as_ptr());
            let badge = gffi::g_markup_printf_escaped(c"<span foreground=\"%s\" size=\"small\">%s</span>".as_ptr(),
                                                      palette_color(PAL_FG_FAINT as c_int), loc);
            let row = explorer_row_append(parent, c"bookmark".as_ptr(), name.as_ptr(), name.as_ptr(), target.as_ptr());
            bookmark_icon_apply(row);
            explorer_row_set_badge(row, badge);
            explorer_row_set_bm_id(row, id);
            gffi::g_free(badge.cast());
            gffi::g_free(loc.cast());
        }
    }
}

/// # Safety
/// `root` NULL or a row, `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_append_rows(root: *mut ExplorerRow, app: *mut AppData) {
    if root.is_null() || app.is_null() || (*app).bm.is_null() {
        return;
    }
    if bm(app).top.is_empty() {
        bm_append_placeholder(root, tr_static("No bookmarks yet — press a or Ctrl+D to add one"));
        return;
    }
    bm_append_children(app, root, &[]);
}

unsafe fn bm_reexpand_level(app: *mut AppData, parent: *mut ExplorerRow) {
    let mut i = 0;
    while i < explorer_row_n_children(parent) {
        let child = explorer_row_child(parent, i);
        let expanded = {
            let b = bm(app);
            b.find_by_id((*child).bm_id).is_some_and(|at| b.item(&at).folder && b.item(&at).expanded)
        };
        if expanded {
            explorer_tree_set_expanded((*app).tree, child, TRUE);
            bm_reexpand_level(app, child);
        }
        i += 1;
    }
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_reexpand(app: *mut AppData) {
    if app.is_null() || (*app).tree.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_BOOKMARKS || (*app).bm.is_null() {
        return;
    }
    bm_reexpand_level(app, explorer_tree_get_root((*app).tree));
}

unsafe extern "C" fn bm_match_id(row: *mut ExplorerRow, data: *mut c_void) -> Gboolean {
    ((*row).bm_id == data as usize as c_uint) as Gboolean
}

pub(crate) unsafe fn bm_find_row_by_id(app: *mut AppData, id: c_uint) -> *mut ExplorerRow {
    if id == 0 {
        return null_mut();
    }
    explorer_row_find(explorer_tree_get_root((*app).tree), bm_match_id, id as usize as *mut c_void)
}

/// prev_path: path of the row selected before the rebuild (NULL if none)
unsafe fn bm_select_id(app: *mut AppData, id: c_uint, prev_path: *const c_char) -> bool {
    let row = bm_find_row_by_id(app, id);
    if row.is_null() {
        return false;
    }
    if prev_path.is_null() || gffi::g_strcmp0((*row).path, prev_path) != 0 {
        return reveal_row(app, row) != FALSE;
    }
    // The same row again (e.g. a file saved): its preview is re-rendered
    // without bringing the preview tab in front of the editor
    if reveal_row_quietly(app, row) == FALSE {
        return false;
    }
    app_emit(app, APP_EVENT_PREVIEW_STALE);
    true
}

/// The item of the row selected in the bookmarks view
pub(crate) unsafe fn bm_selected_node(app: *mut AppData) -> Option<Pos> {
    if app.is_null() || (*app).tree.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_BOOKMARKS || (*app).bm.is_null() {
        return None;
    }
    let row = tree_nav_selected(app);
    if row.is_null() {
        None
    } else {
        bm(app).find_by_id((*row).bm_id)
    }
}

/// Rebuild the bookmarks view synchronously and select the given item
unsafe fn bm_refresh_select(app: *mut AppData, select_id: c_uint) {
    if app.is_null() || (*app).tree.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_BOOKMARKS {
        if !app.is_null() {
            app_emit(app, APP_EVENT_CHROME_CHANGED);
        }
        return;
    }
    // A pending directory scan would overwrite the bookmarks listing
    if !(*app).dir_cancellable.is_null() {
        gio::g_cancellable_cancel((*app).dir_cancellable);
        gobject::g_object_unref((*app).dir_cancellable.cast());
        (*app).dir_cancellable = null_mut();
    }
    (*app).dir_scan_pending = FALSE;

    let prev = tree_nav_selected(app);
    let prev_path = if !prev.is_null() && (*prev).bm_id == select_id { gffi::g_strdup((*prev).path) } else { null_mut() };
    tree_nav_block_selection_handler(app);
    explorer_tree_clear((*app).tree);
    bookmarks_append_rows(explorer_tree_get_root((*app).tree), app);
    if !(*app).bm.is_null() {
        bm_reexpand_level(app, explorer_tree_get_root((*app).tree));
    }
    tree_nav_unblock_selection_handler(app);
    if !bm_select_id(app, select_id, prev_path) {
        select_first_row(app);
    }
    gffi::g_free(prev_path.cast());
    app_emit(app, APP_EVENT_CHROME_CHANGED);
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_refresh(app: *mut AppData) {
    let id = bm_selected_node(app).map_or(0, |at| bm(app).item(&at).id);
    bm_refresh_select(app, id);
}

/// # Safety
/// `app` NULL or the application, `row` NULL or a row.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_handle_row_toggled(app: *mut AppData, row: *mut ExplorerRow,
                                                      expanded: Gboolean) -> Gboolean {
    if app.is_null() || explorer_row_is(row, c"bm_folder".as_ptr()) == FALSE {
        return FALSE;
    }
    if (*app).bm.is_null() {
        return TRUE;
    }
    let b = bm(app);
    if let Some(at) = b.find_by_id((*row).bm_id) {
        let it = b.item_mut(&at);
        if it.folder && it.expanded != (expanded != FALSE) {
            it.expanded = expanded != FALSE;
            bookmarks_save(app);
        }
    }
    TRUE
}

// ---- Dialogs ------------------------------------------------------------

/// Folder chooser entries: every folder under pos except `exclude` and its
/// subtree, their ids and their indented names
fn bm_collect_folders(list: &[Item], depth: usize, exclude: c_uint, ids: &mut Vec<c_uint>, labels: &mut Vec<CString>) {
    for c in list {
        if !c.folder || c.id == exclude {
            continue;
        }
        let mut label = "    ".repeat(depth).into_bytes();
        label.extend_from_slice(c.name.as_bytes());
        labels.push(CString::new(label).unwrap_or_default());
        ids.push(c.id);
        bm_collect_folders(&c.children, depth + 1, exclude, ids, labels);
    }
}

struct DialogOut {
    name: *mut c_char,
    target: *mut c_char,
    /// The folder chosen: its id, 0 for the top level
    parent: c_uint,
}

/// bookmark_item_dialog() with the parent folder chosen among the folders
/// outside `exclude`; *inout_icon is the folder icon
#[allow(clippy::too_many_arguments)]
unsafe fn bm_run_item_dialog(app: *mut AppData, title: *const c_char, ok_label: *const c_char, is_folder: bool,
                             allow_remove: bool, init_name: *const c_char, init_target: *const c_char, init_parent: c_uint,
                             exclude: c_uint, inout_icon: Option<&mut *const c_char>, out: &mut DialogOut) -> c_int {
    let mut ids = vec![0];
    let mut labels = vec![CStr::from_ptr(tr_static("Bookmarks (top level)")).to_owned()];
    bm_collect_folders(&bm(app).top, 1, exclude, &mut ids, &mut labels);
    let selected = ids.iter().position(|&id| id == init_parent).unwrap_or(0) as c_uint;
    let mut label_ptrs: Vec<*const c_char> = labels.iter().map(|l| l.as_ptr()).collect();
    label_ptrs.push(null());
    let spec = BookmarkDialogSpec {
        title,
        ok_label,
        is_folder: is_folder as Gboolean,
        allow_remove: allow_remove as Gboolean,
        name: init_name,
        target: init_target,
        icon: inout_icon.as_ref().map_or(null(), |icon| **icon),
        folders: label_ptrs.as_ptr(),
        folder: selected,
    };
    let mut icon: *const c_char = null();
    let mut idx: c_uint = 0;
    let resp = bookmark_item_dialog(app, &spec, &mut out.name, &mut out.target, &mut icon, &mut idx);
    if resp == APP_RESPONSE_OK {
        out.parent = ids.get(idx as usize).copied().unwrap_or(0);
        if let Some(inout) = inout_icon {
            if !icon.is_null() {
                *inout = icon;
            }
        }
    }
    resp
}

// ---- Actions ------------------------------------------------------------

/// Folder where a new item should go: selected folder, parent of the
/// selected link, or the top level
unsafe fn bm_context_folder(app: *mut AppData) -> Pos {
    match bm_selected_node(app) {
        None => Pos::new(),
        Some(mut at) => {
            if !bm(app).is_folder(&at) {
                at.pop();
            }
            at
        }
    }
}

unsafe fn bm_after_change(app: *mut AppData, select_id: c_uint) {
    bookmarks_save(app);
    bm_refresh_select(app, select_id);
}

/// Mark the folder at pos expanded (not the top level)
fn bm_expand(b: &mut Bookmarks, pos: &[usize]) {
    if b.is_folder(pos) {
        b.item_mut(pos).expanded = true;
    }
}

/// Add a link into the folder of id parent (0: top level), last folder
/// used then, and the view rebuilt on it
unsafe fn bm_add_into(app: *mut AppData, parent: &[usize], name: *const c_char, target: *const c_char) {
    let b = bm(app);
    let item = b.new_item(false, name, target);
    let id = item.id;
    b.append(parent, item);
    bm_expand(b, parent);
    b.last_folder_id = b.folder_id(parent);
    bm_after_change(app, id);
}

/// name_hint NULL or empty: the default name of init_target
unsafe fn bm_add_dialog(app: *mut AppData, init_target: *const c_char, name_hint: *const c_char, parent: &[usize]) {
    let init_name = if !name_hint.is_null() && *name_hint != 0 {
        gffi::g_strdup(name_hint)
    } else if !init_target.is_null() {
        bookmark_default_name(init_target)
    } else {
        null_mut()
    };
    let mut out = DialogOut { name: null_mut(), target: null_mut(), parent: 0 };
    let parent_id = bm(app).folder_id(parent);
    let resp = bm_run_item_dialog(app, tr_static("Add Bookmark"), tr_static("_Add"), false, false, init_name, init_target,
                                  parent_id, 0, None, &mut out);
    if resp == APP_RESPONSE_OK && !out.target.is_null() {
        let into = bm(app).folder_pos(out.parent);
        bm_add_into(app, &into, out.name, out.target);
    }
    gffi::g_free(init_name.cast());
    gffi::g_free(out.name.cast());
    gffi::g_free(out.target.cast());
}

/// Delete the saved workspace or search files of the links in an item
unsafe fn bm_remove_snapshots(it: &Item) {
    if !it.folder {
        let id = session_target_id(it.target.as_ptr());
        if !id.is_null() {
            session_snapshot_remove(id);
        }
        let search_id = deep_search_target_id(it.target.as_ptr());
        if !search_id.is_null() {
            deep_search_store_remove(search_id);
        }
    }
    for c in &it.children {
        bm_remove_snapshots(c);
    }
}

pub(crate) unsafe fn bm_delete_node(app: *mut AppData, at: &[usize], confirm: bool) {
    if at.is_empty() {
        return;
    }
    let id = bm(app).item(at).id;
    if confirm {
        // Always confirm, like the other views: bookmarks have no undo or trash
        let (folder, name, n) = {
            let it = bm(app).item(at);
            fn count(list: &[Item]) -> c_uint {
                list.iter().map(|c| 1 + count(&c.children)).sum()
            }
            (it.folder, it.name.clone(), count(&it.children))
        };
        let msg = if folder && n > 0 {
            let fmt = ntr("Delete the folder “%s” and the %u item it contains?",
                          "Delete the folder “%s” and the %u items it contains?", n as u64);
            gffi::g_strdup_printf(fmt.as_ptr(), name.as_ptr(), n)
        } else if folder {
            gffi::g_strdup_printf(tr_static("Delete the empty folder “%s”?"), name.as_ptr())
        } else {
            gffi::g_strdup_printf(tr_static("Delete the bookmark “%s”?"), name.as_ptr())
        };
        let ok = bookmark_message(app, if folder { tr_static("Delete Folder") } else { tr_static("Delete Bookmark") }, msg,
                                  tr_static("_Delete"), tr_static("_Cancel"));
        gffi::g_free(msg.cast());
        if ok == FALSE {
            return;
        }
    }
    // The item where it is now (the dialog's main loop may have changed the tree)
    let b = bm(app);
    let Some(at) = b.find_by_id(id) else {
        return;
    };
    let at = &at[..];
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
    // The folder last used may go with it: its id, never given again, is
    // then not found, which is the top level (as the C's reset to it)
    let it = b.children_mut(up).remove(*last);
    bm_remove_snapshots(&it);
    drop(it);
    bm_after_change(app, select_id);
}

unsafe fn bm_edit_node(app: *mut AppData, at: &[usize], allow_remove: bool) {
    if at.is_empty() {
        return;
    }
    let (folder, id, name, target, mut icon) = {
        let it = bm(app).item(at);
        (it.folder, it.id, it.name.clone(), it.target.clone(), it.icon)
    };
    let parent_id = bm(app).folder_id(&at[..at.len() - 1]);
    let mut out = DialogOut { name: null_mut(), target: null_mut(), parent: 0 };
    let resp = bm_run_item_dialog(app, if folder { tr_static("Edit Folder") } else { tr_static("Edit Bookmark") },
                                  tr_static("_Save"), folder, allow_remove, name.as_ptr(),
                                  if folder { null() } else { target.as_ptr() }, parent_id, if folder { id } else { 0 },
                                  Some(&mut icon), &mut out);
    if resp == APP_RESPONSE_REJECT {
        // The dialog may not have changed the tree: the item where it was
        if let Some(at) = bm(app).find_by_id(id) {
            bm_delete_node(app, &at, false);
        }
    } else if resp == APP_RESPONSE_OK {
        let b = bm(app);
        let Some(at) = b.find_by_id(id) else {
            gffi::g_free(out.name.cast());
            gffi::g_free(out.target.cast());
            return;
        };
        {
            let it = b.item_mut(&at);
            it.name = cstring(out.name);
            it.icon = icon;
            if !it.folder && !out.target.is_null() {
                it.target = cstring(out.target);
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
        bm_after_change(app, id);
    }
    gffi::g_free(out.name.cast());
    gffi::g_free(out.target.cast());
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_add(app: *mut AppData) {
    if app.is_null() || (*app).bm.is_null() {
        return;
    }
    let parent = bm_context_folder(app);
    bm_add_dialog(app, (*app).base_dir, null(), &parent);
}

/// Add a link to a saved workspace (target from session_target_make()) in
/// the folder of the selection, and select it
///
/// # Safety
/// `app` NULL or the application, `name` and `target` NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_add_session(app: *mut AppData, name: *const c_char, target: *const c_char) {
    if app.is_null() || (*app).bm.is_null() || target.is_null() {
        return;
    }
    let parent = if (*app).sidebar_view == SIDEBAR_VIEW_BOOKMARKS {
        bm_context_folder(app)
    } else {
        let b = bm(app);
        b.folder_pos(b.last_folder_id)
    };
    bm_add_into(app, &parent, name, target);
}

/// Indented folder names for a folder dropdown (NULL-terminated, caller
/// frees with g_strfreev()); *out_default is the context or last used folder
///
/// # Safety
/// `app` NULL or the application, `out_default` NULL or a guint.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_folder_names(app: *mut AppData, out_default: *mut c_uint) -> *mut *mut c_char {
    if !out_default.is_null() {
        *out_default = 0;
    }
    if app.is_null() || (*app).bm.is_null() {
        return null_mut();
    }
    let mut ids = vec![0];
    let mut labels = vec![CStr::from_ptr(tr_static("Bookmarks (top level)")).to_owned()];
    bm_collect_folders(&bm(app).top, 1, 0, &mut ids, &mut labels);
    let def = if (*app).sidebar_view == SIDEBAR_VIEW_BOOKMARKS {
        Some(bm_context_folder(app))
    } else {
        let b = bm(app);
        b.find_by_id(b.last_folder_id)
    };
    if let (false, Some(def)) = (out_default.is_null(), def) {
        let def_id = bm(app).folder_id(&def);
        if def.is_empty() || bm(app).is_folder(&def) {
            if let Some(i) = ids.iter().position(|&id| id == def_id) {
                *out_default = i as c_uint;
            }
        }
    }
    let out = gffi::g_malloc0_n(labels.len() + 1, std::mem::size_of::<*mut c_char>()).cast::<*mut c_char>();
    for (i, label) in labels.iter().enumerate() {
        *out.add(i) = gffi::g_strdup(label.as_ptr());
    }
    out
}

/// Add a link with an internal target (saved search or workspace) into the
/// folder at folder_idx (same order as bookmarks_folder_names()), and select it
///
/// # Safety
/// `app` NULL or the application, `name` and `target` NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_add_fixed_at(app: *mut AppData, name: *const c_char, target: *const c_char,
                                                folder_idx: c_uint) {
    if app.is_null() || (*app).bm.is_null() || target.is_null() {
        return;
    }
    let mut ids = vec![0];
    let mut labels = vec![CString::default()];
    bm_collect_folders(&bm(app).top, 1, 0, &mut ids, &mut labels);
    let parent = bm(app).folder_pos(ids.get(folder_idx as usize).copied().unwrap_or(0));
    bm_add_into(app, &parent, name, target);
}

/// Add a bookmark to target (a path or a URL), name proposed in the dialog
/// (NULL: from the target), or edit the bookmark that already links there
unsafe fn bm_add_link(app: *mut AppData, target: *const c_char, name: *const c_char) {
    if app.is_null() || (*app).bm.is_null() || target.is_null() || *target == 0 {
        return;
    }
    let b = bm(app);
    if let Some(existing) = b.find_link_by_target(CStr::from_ptr(target)) {
        bm_edit_node(app, &existing, true);
    } else {
        let parent = b.folder_pos(b.last_folder_id);
        bm_add_dialog(app, target, name, &parent);
    }
}

/// Ctrl+D: in the files view, bookmark the selected entry (or the current
/// directory); an existing bookmark for it opens in the edit dialog instead,
/// where it can also be removed. In the bookmarks view, add a new bookmark.
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_add_from_context(app: *mut AppData) {
    if app.is_null() || (*app).bm.is_null() {
        return;
    }
    if (*app).sidebar_view == SIDEBAR_VIEW_BOOKMARKS {
        bookmarks_add(app);
        return;
    }
    let mut target: *mut c_char = null_mut();
    if (*app).sidebar_view == SIDEBAR_VIEW_FILES {
        let row = tree_nav_selected(app);
        if (explorer_row_is(row, c"dir".as_ptr()) != FALSE || explorer_row_is(row, c"file".as_ptr()) != FALSE)
            && *(*row).path != 0
        {
            target = gffi::g_strdup((*row).path);
        }
    }
    if target.is_null() {
        target = gffi::g_strdup((*app).base_dir);
    }
    bm_add_link(app, target, null());
    gffi::g_free(target.cast());
}

/// APP_EVENT_ADD_BOOKMARK: add a bookmark to app->bookmark_add_target,
/// named app->bookmark_add_name in the dialog, or edit the one already
/// linking there
///
/// # Safety
/// `app` the application.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_add_requested(app: *mut AppData) {
    let target = (*app).bookmark_add_target;
    let name = (*app).bookmark_add_name;
    (*app).bookmark_add_target = null_mut();
    (*app).bookmark_add_name = null_mut();
    bm_add_link(app, target, name);
    gffi::g_free(target.cast());
    gffi::g_free(name.cast());
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_new_folder(app: *mut AppData) {
    if app.is_null() || (*app).bm.is_null() {
        return;
    }
    let mut out = DialogOut { name: null_mut(), target: null_mut(), parent: 0 };
    let mut icon = BOOKMARK_FOLDER_ICON_DEFAULT.as_ptr();
    let context = bm_context_folder(app);
    let context_id = bm(app).folder_id(&context);
    let resp = bm_run_item_dialog(app, tr_static("New Bookmark Folder"), tr_static("_Create"), true, false, null(), null(),
                                  context_id, 0, Some(&mut icon), &mut out);
    if resp == APP_RESPONSE_OK && !out.name.is_null() && *out.name != 0 {
        let b = bm(app);
        let mut item = b.new_item(true, out.name, null());
        item.expanded = true;
        item.icon = icon;
        let id = item.id;
        let into = b.folder_pos(out.parent);
        b.append(&into, item);
        bm_expand(b, &into);
        bm_after_change(app, id);
    }
    gffi::g_free(out.name.cast());
    gffi::g_free(out.target.cast());
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_edit_selected(app: *mut AppData) {
    if let Some(at) = bm_selected_node(app) {
        bm_edit_node(app, &at, false);
    }
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_delete_selected(app: *mut AppData) {
    if let Some(at) = bm_selected_node(app) {
        bm_delete_node(app, &at, true);
    }
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_move_selected(app: *mut AppData, delta: c_int) {
    let Some(at) = bm_selected_node(app) else {
        return;
    };
    let b = bm(app);
    let (last, up) = at.split_last().unwrap();
    let list = b.children_mut(up);
    let other = if delta < 0 && *last > 0 {
        last - 1
    } else if delta > 0 && last + 1 < list.len() {
        last + 1
    } else {
        return;
    };
    list.swap(*last, other);
    let id = list[other].id;
    bm_after_change(app, id);
}

/// Folders first, then by name (case folded, collated); reversed for Z–A
unsafe fn bm_compare(a: &Item, b: &Item, desc: bool) -> std::cmp::Ordering {
    if a.folder != b.folder {
        return if a.folder { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater };
    }
    let ka = gffi::g_utf8_casefold(a.name.as_ptr(), -1);
    let kb = gffi::g_utf8_casefold(b.name.as_ptr(), -1);
    let res = gffi::g_utf8_collate(ka, kb);
    gffi::g_free(ka.cast());
    gffi::g_free(kb.cast());
    let res = if desc { -res } else { res };
    res.cmp(&0)
}

unsafe fn bm_sort_children(list: &mut [Item], desc: bool) {
    list.sort_by(|a, b| bm_compare(a, b, desc));
    for c in list.iter_mut() {
        if c.folder {
            bm_sort_children(&mut c.children, desc);
        }
    }
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_toggle_sort(app: *mut AppData) {
    if app.is_null() || (*app).bm.is_null() {
        return;
    }
    let sel_id = bm_selected_node(app).map_or(0, |at| bm(app).item(&at).id);
    let b = bm(app);
    b.sort_desc = !b.sort_desc;
    let desc = b.sort_desc;
    bm_sort_children(&mut b.top, desc);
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

/// TRUE when a folder is expanded: the collapse / expand toggle collapses
///
/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_any_expanded(app: *mut AppData) -> Gboolean {
    (!app.is_null() && !(*app).bm.is_null() && bm_any_expanded(&bm(app).top)) as Gboolean
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn bookmarks_toggle_collapse_expand(app: *mut AppData) {
    if app.is_null() || (*app).bm.is_null() {
        return;
    }
    let expand = !bm_any_expanded(&bm(app).top);
    bm_set_expanded_all(&mut bm(app).top, expand);
    let mut sel = bm_selected_node(app);
    // Keep a visible row selected when collapsing
    if let (false, Some(at)) = (expand, sel.as_mut()) {
        at.truncate(1);
    }
    let id = sel.map_or(0, |at| bm(app).item(&at).id);
    bm_after_change(app, id);
}

