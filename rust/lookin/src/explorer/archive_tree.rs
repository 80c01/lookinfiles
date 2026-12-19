//! Archives as folders in the explorer (explorer/archive_tree.rs): a
//! file row of a browsable archive has children; its entries are listed in
//! a worker thread and become "arc_dir" rows (containers, already loaded)
//! and "arc_file" rows (leaves) whose path is "<archive>!/<entry name>".
//! Selecting an "arc_file" row extracts the entry to the cache in a worker
//! thread and previews that copy. Read-only.

use crate::core::app_types::AppData;
use crate::explorer::explorer_row::{
    explorer_row_append, explorer_row_append_container, explorer_row_child, explorer_row_get_parent, explorer_row_is,
    explorer_row_n_children, explorer_row_remove, explorer_row_remove_children, explorer_row_set_glyph,
    explorer_row_set_icon_name, explorer_row_set_label, explorer_row_set_loaded, ExplorerRow,
};
use crate::explorer::explorer_tree::{explorer_tree_get_selected, explorer_tree_is_expanded};
use crate::formats::archive_extract::{archive_extract_cache_path, archive_extract_clean_path, archive_extract_entry};
use crate::formats::archive_listing::archive_list;
use crate::gettext::tr;
use crate::glib::{self as g, Gboolean, FALSE, TRUE};
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr::null_mut;

type Row = *mut ExplorerRow;

/// Entries kept in the tree, and the largest entry extracted for a preview
const MAX_ENTRIES: u32 = 20000;
const MAX_EXTRACT: u64 = 128 * 1024 * 1024;
/// ARCHIVE_ENTRY_DIR (archive_listing.rs)
const ENTRY_DIR: i32 = 1;

const LOADING_KEY: &CStr = c"arc-loading";
const APP_KEY: &CStr = c"arc-app";

/// A file row that opens as a folder
///
/// # Safety
/// `row` NULL or a row.
pub unsafe extern "C" fn archive_tree_row_is_archive(row: Row) -> Gboolean {
    (!row.is_null() && explorer_row_is(row, c"file".as_ptr()) != FALSE && !(*row).children.is_null()) as Gboolean
}

/// An archive file row (a file with children)
pub fn archive_tree_is_archive(row: &crate::explorer::explorer_row::RowObj) -> bool {
    row.is("file") && row.is_container()
}

/// A row inside an archive ("arc_dir" or "arc_file")
///
/// # Safety
/// `row` NULL or a row.
pub unsafe extern "C" fn archive_tree_is_entry(row: Row) -> Gboolean {
    (explorer_row_is(row, c"arc_dir".as_ptr()) != FALSE || explorer_row_is(row, c"arc_file".as_ptr()) != FALSE)
        as Gboolean
}

/// The archive row above an entry, NULL if none
unsafe fn archive_of(row: Row) -> Row {
    let mut r = explorer_row_get_parent(row);
    while !r.is_null() {
        if archive_tree_row_is_archive(r) != FALSE {
            return r;
        }
        r = explorer_row_get_parent(r);
    }
    null_mut()
}

// ---- Listing ----------------------------------------------------------

struct ArcNode {
    name: CString,
    /// entry name as stored (files), None for folders
    orig: Option<CString>,
    /// path from the archive root, no '/' at the ends
    clean: CString,
    is_dir: bool,
    /// folders only
    kids: Vec<Box<ArcNode>>,
}

impl ArcNode {
    fn new(name: &[u8], clean: &[u8], orig: Option<&[u8]>, is_dir: bool) -> Box<ArcNode> {
        Box::new(ArcNode {
            name: g::cstring(name),
            clean: g::cstring(clean),
            orig: orig.map(g::cstring),
            is_dir,
            kids: Vec::new(),
        })
    }
}

fn arc_node_sort(n: &mut ArcNode) {
    if !n.is_dir {
        return;
    }
    n.kids.sort_by(|x, y| {
        if x.is_dir != y.is_dir {
            return if x.is_dir { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater };
        }
        // SAFETY: C strings
        unsafe {
            let fx = gffi::g_utf8_casefold(x.name.as_ptr(), -1);
            let fy = gffi::g_utf8_casefold(y.name.as_ptr(), -1);
            let r = gffi::g_utf8_collate(fx, fy);
            gffi::g_free(fx.cast());
            gffi::g_free(fy.cast());
            r.cmp(&0)
        }
    });
    for k in &mut n.kids {
        arc_node_sort(k);
    }
}

/// Folder node for clean path (created with its ancestors)
fn ensure_dir(root: &mut ArcNode, dirs: &mut HashMap<Vec<u8>, *mut ArcNode>, clean: &[u8]) -> *mut ArcNode {
    if let Some(&found) = dirs.get(clean) {
        return found;
    }
    let slash = clean.iter().rposition(|&c| c == b'/');
    let parent: *mut ArcNode = match slash {
        Some(i) => ensure_dir(root, dirs, &clean[..i]),
        None => root,
    };
    let name = match slash {
        Some(i) => &clean[i + 1..],
        None => clean,
    };
    let mut dir = ArcNode::new(name, clean, None, true);
    let p: *mut ArcNode = &mut *dir;
    // SAFETY: parent is root or a boxed node of root's tree: boxes do not move
    unsafe { (*parent).kids.push(dir) };
    dirs.insert(clean.to_vec(), p);
    p
}

struct ListData {
    archive: CString,
    root: Option<Box<ArcNode>>,
    incomplete: bool,
    error: Option<CString>,
}

unsafe extern "C" fn list_data_free(data: *mut c_void) {
    drop(Box::from_raw(data as *mut ListData));
}

unsafe extern "C" fn list_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, task_data: *mut c_void,
                                 cancellable: *mut gio::GCancellable) {
    let d = &mut *(task_data as *mut ListData);
    let cancellable: Option<gtk4::gio::Cancellable> = gtk4::glib::translate::from_glib_none(cancellable.cast::<gtk4::gio::ffi::GCancellable>());
    let l = match archive_list(d.archive.to_bytes(), MAX_ENTRIES, cancellable.as_ref()) {
        Ok(l) => l,
        Err(e) => {
            // The message was a C string; none: no error was set
            let message = e.message();
            d.error = Some(if message.is_empty() { tr("cannot read the archive") } else { g::cstring(message.as_bytes()) });
            gio::g_task_return_boolean(task, FALSE);
            return;
        }
    };
    d.incomplete = l.incomplete || l.n_entries as usize > l.entries.len();
    let mut root = ArcNode::new(b"", b"", None, true);
    let mut dirs: HashMap<Vec<u8>, *mut ArcNode> = HashMap::new();
    for e in &l.entries {
        let Some(clean) = archive_extract_clean_path(g::until_nul(&e.path)) else { continue };
        if e.kind == ENTRY_DIR {
            ensure_dir(&mut root, &mut dirs, &clean);
        } else {
            let slash = clean.iter().rposition(|&c| c == b'/');
            let parent: *mut ArcNode = match slash {
                Some(i) => ensure_dir(&mut root, &mut dirs, &clean[..i]),
                None => &mut *root,
            };
            let name = match slash {
                Some(i) => &clean[i + 1..],
                None => &clean[..],
            };
            (*parent).kids.push(ArcNode::new(name, &clean, Some(g::until_nul(&e.path)), false));
        }
    }
    arc_node_sort(&mut root);
    d.root = Some(root);
    gio::g_task_return_boolean(task, TRUE);
}

unsafe fn append_note(parent: Row, label: *const c_char) {
    explorer_row_append(parent, c"-".as_ptr(), c"".as_ptr(), label, c"".as_ptr());
}

unsafe fn entry_path(archive: *const c_char, entry: &CStr) -> CString {
    let mut p = CStr::from_ptr(archive).to_bytes().to_vec();
    p.extend_from_slice(b"!/");
    p.extend_from_slice(entry.to_bytes());
    g::cstring(&p)
}

unsafe fn apply_node(parent: Row, archive: *const c_char, node: &ArcNode) {
    for k in &node.kids {
        if k.is_dir {
            let path = entry_path(archive, &k.clean);
            let row = explorer_row_append_container(parent, c"arc_dir".as_ptr(), k.name.as_ptr(), k.name.as_ptr(),
                                                    path.as_ptr());
            explorer_row_set_glyph(row, c"folder".as_ptr());
            explorer_row_set_loaded(row, TRUE);
            apply_node(row, archive, k);
            if k.kids.is_empty() {
                append_note(row, tr("  (empty)").as_ptr());
            }
        } else {
            let path = entry_path(archive, k.orig.as_deref().unwrap_or_default());
            let row = explorer_row_append(parent, c"arc_file".as_ptr(), k.name.as_ptr(), k.name.as_ptr(),
                                          path.as_ptr());
            explorer_row_set_icon_name(row, k.name.as_ptr());
        }
    }
}

unsafe extern "C" fn on_listed(_source: *mut gobject::GObject, result: *mut gio::GAsyncResult, user_data: *mut c_void) {
    let row = user_data as Row;
    let task = result as *mut gio::GTask;
    let d = &*(gio::g_task_get_task_data(task) as *const ListData);
    let ok = gio::g_task_propagate_boolean(task, null_mut()) != FALSE;
    gobject::g_object_set_data(row.cast(), LOADING_KEY.as_ptr(), null_mut());
    let app = gobject::g_object_get_data(row.cast(), APP_KEY.as_ptr()) as *mut AppData;
    if !(*row).parent.is_null() && !app.is_null() && explorer_tree_is_expanded((*app).tree, row) != FALSE {
        // Never leave the row without children: that collapses it
        let note = if explorer_row_n_children(row) > 0 { explorer_row_child(row, 0) } else { null_mut() };
        if !ok {
            let unreadable = tr("cannot read the archive");
            let reason = d.error.as_deref().unwrap_or(&unreadable);
            let mut label = b"  (".to_vec();
            label.extend_from_slice(reason.to_bytes());
            label.push(b')');
            explorer_row_set_label(note, g::cstring(&label).as_ptr());
        } else {
            let root = d.root.as_deref().expect("listed");
            apply_node(row, (*row).path, root);
            let mut more = !root.kids.is_empty();
            if d.incomplete {
                append_note(row, tr("  (more entries not shown)").as_ptr());
                more = true;
            }
            if more {
                explorer_row_remove(note);
            } else {
                explorer_row_set_label(note, tr("  (empty)").as_ptr());
            }
            explorer_row_set_loaded(row, TRUE);
        }
    }
    gobject::g_object_unref(row.cast());
}

unsafe fn start_listing(app: *mut AppData, row: Row) {
    if !gobject::g_object_get_data(row.cast(), LOADING_KEY.as_ptr()).is_null() {
        return;
    }
    gobject::g_object_set_data(row.cast(), LOADING_KEY.as_ptr(), 1usize as *mut c_void);
    gobject::g_object_set_data(row.cast(), APP_KEY.as_ptr(), app.cast());
    // Reuse the placeholder: a row emptied while expanded collapses
    let first = if explorer_row_n_children(row) == 1 { explorer_row_child(row, 0) } else { null_mut() };
    if !first.is_null() && explorer_row_is(first, c"-".as_ptr()) != FALSE {
        explorer_row_set_label(first, tr("  (reading...)").as_ptr());
    } else {
        append_note(row, tr("  (reading...)").as_ptr());
        while explorer_row_n_children(row) > 1 {
            explorer_row_remove(explorer_row_child(row, 0));
        }
    }
    let d = Box::new(ListData {
        archive: CStr::from_ptr((*row).path).to_owned(),
        root: None,
        incomplete: false,
        error: None,
    });
    let task = gio::g_task_new(null_mut(), null_mut(), Some(on_listed), gobject::g_object_ref(row.cast()).cast());
    gio::g_task_set_task_data(task, Box::into_raw(d).cast(), Some(list_data_free));
    gio::g_task_run_in_thread(task, Some(list_thread));
    gobject::g_object_unref(task.cast());
}

/// Row expanded or collapsed: lists the archive on first expansion. TRUE
/// when the row is an archive or an entry (nothing else to do).
///
/// # Safety
/// `app` the application, `row` NULL or a row.
pub unsafe extern "C" fn archive_tree_handle_row_toggled(app: *mut AppData, row: Row, expanded: Gboolean) -> Gboolean {
    if explorer_row_is(row, c"arc_dir".as_ptr()) != FALSE {
        return TRUE;
    }
    if archive_tree_row_is_archive(row) == FALSE {
        return FALSE;
    }
    if expanded != FALSE {
        if (*row).loaded == FALSE {
            start_listing(app, row);
        }
    } else if gobject::g_object_get_data(row.cast(), LOADING_KEY.as_ptr()).is_null() {
        // Drop the entries: the next expansion reads the archive again
        explorer_row_remove_children(row);
        append_note(row, c"...".as_ptr());
        explorer_row_set_loaded(row, FALSE);
    }
    TRUE
}

// ---- Extraction -------------------------------------------------------

thread_local! {
    /// Cache paths being extracted
    static IN_FLIGHT: std::cell::RefCell<HashSet<Vec<u8>>> = std::cell::RefCell::new(HashSet::new());
}

struct ExtractData {
    app: *mut AppData,
    row: Row,
    archive: CString,
    entry: CString,
    dest: CString,
    error: Option<CString>,
}

unsafe extern "C" fn extract_data_free(data: *mut c_void) {
    let d = Box::from_raw(data as *mut ExtractData);
    gobject::g_object_unref(d.row.cast());
}

unsafe extern "C" fn extract_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, task_data: *mut c_void,
                                    cancellable: *mut gio::GCancellable) {
    let d = &mut *(task_data as *mut ExtractData);
    let cancellable: Option<gtk4::gio::Cancellable> = gtk4::glib::translate::from_glib_none(cancellable);
    let result = archive_extract_entry(d.archive.to_bytes(), d.entry.to_bytes(), d.dest.to_bytes(), MAX_EXTRACT, cancellable.as_ref());
    if let Err(e) = &result {
        // The message was a C string; none: no error was set
        let message = e.message();
        d.error = Some(if message.is_empty() { tr("cannot extract the entry") } else { g::cstring(message.as_bytes()) });
    }
    gio::g_task_return_boolean(task, result.is_ok() as Gboolean);
}

unsafe extern "C" fn on_extracted(_source: *mut gobject::GObject, result: *mut gio::GAsyncResult, _data: *mut c_void) {
    let task = result as *mut gio::GTask;
    let d = &*(gio::g_task_get_task_data(task) as *const ExtractData);
    let ok = gio::g_task_propagate_boolean(task, null_mut()) != FALSE;
    IN_FLIGHT.with_borrow_mut(|set| set.remove(d.dest.to_bytes()));
    let app = d.app;
    if explorer_tree_get_selected((*app).tree) == d.row {
        if ok {
            gobject::g_signal_emit_by_name((*app).tree.cast(), c"selection-changed".as_ptr());
        } else if !(*app).buffer.is_null() {
            let failed = tr("extraction failed");
            let reason = d.error.as_deref().unwrap_or(&failed);
            let format = tr("%1$s\n\nCannot show this entry: %2$s\n");
            let text = gffi::g_strdup_printf(format.as_ptr(), (*d.row).name, reason.as_ptr());
            gtk::gtk_text_buffer_set_text((*app).buffer, text, -1);
            gffi::g_free(text.cast());
        }
    }
}

/// Cache file holding the content of an "arc_file" row; NULL while it is
/// extracted in the background (the selection is signalled again, or an
/// error shown, once done).
///
/// # Safety
/// `app` the application, `row` NULL or a row.
pub unsafe extern "C" fn archive_tree_resolve(app: *mut AppData, row: Row) -> *mut c_char {
    let arc = archive_of(row);
    if arc.is_null() || explorer_row_is(row, c"arc_file".as_ptr()) == FALSE {
        return null_mut();
    }
    let entry = (*row).path.add(libc::strlen((*arc).path) + 2); // skip "!/"
    let Some(dest) = archive_extract_cache_path(CStr::from_ptr((*arc).path).to_bytes(), CStr::from_ptr(entry).to_bytes()) else {
        return null_mut();
    };
    let dest = g::strdup(&dest);
    if gffi::g_file_test(dest, gffi::G_FILE_TEST_IS_REGULAR) != FALSE {
        return dest;
    }
    let key = CStr::from_ptr(dest).to_bytes().to_vec();
    if !IN_FLIGHT.with_borrow_mut(|set| set.insert(key)) {
        gffi::g_free(dest.cast());
        return null_mut();
    }
    let d = Box::new(ExtractData {
        app,
        row: gobject::g_object_ref(row.cast()).cast(),
        archive: CStr::from_ptr((*arc).path).to_owned(),
        entry: CStr::from_ptr(entry).to_owned(),
        dest: CStr::from_ptr(dest).to_owned(),
        error: None,
    });
    let task = gio::g_task_new(null_mut(), null_mut(), Some(on_extracted), null_mut());
    gio::g_task_set_task_data(task, Box::into_raw(d).cast(), Some(extract_data_free));
    gio::g_task_run_in_thread(task, Some(extract_thread));
    gffi::g_free(dest.cast());
    gobject::g_object_unref(task.cast());
    null_mut()
}
