//! The notes on disk: notebooks, notes, trash and the notes.xml manifest
//! (notes/notes_store.rs)

use crate::glib::{self, cstr, cstring, Gboolean, GMarkupParser};
use crate::notes::note_types::{note_type_from_filename, note_type_from_str, note_type_has_note_ext, note_type_to_str};
use crate::notes::notebook_icons::notebook_icon_normalize;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;

pub const NOTES_STORE_TRASH: &std::ffi::CStr = c".trash";

const MANIFEST: &CStr = c"notes.xml";
const TRASH: &CStr = c".trash";
const ICON_DEFAULT: &CStr = c"notebook";
use crate::notes::note_types::{NOTE_TYPE_CANVAS, NOTE_TYPE_TEXT};
// GFileTest
const FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;
const FILE_TEST_EXISTS: c_int = gtk4::glib::ffi::G_FILE_TEST_EXISTS as c_int;
const LOG_LEVEL_WARNING: c_int = gtk4::glib::ffi::G_LOG_LEVEL_WARNING as c_int;

/// GList
#[repr(C)]
pub struct GList {
    pub data: *mut c_void,
    pub next: *mut GList,
    pub prev: *mut GList,
}

extern "C" {
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_file_test(filename: *const c_char, test: c_int) -> Gboolean;
    fn g_file_set_contents(filename: *const c_char, contents: *const c_char, length: isize, error: *mut *mut c_void) -> Gboolean;
    fn g_file_get_contents(filename: *const c_char, contents: *mut *mut c_char, length: *mut usize, error: *mut *mut c_void) -> Gboolean;
    fn g_markup_printf_escaped(format: *const c_char, ...) -> *mut c_char;
    fn g_list_append(list: *mut GList, data: *mut c_void) -> *mut GList;
    fn g_list_free_full(list: *mut GList, free_func: unsafe extern "C" fn(*mut c_void));
    fn g_dir_open(path: *const c_char, flags: u32, error: *mut *mut c_void) -> *mut c_void;
    fn g_dir_read_name(dir: *mut c_void) -> *const c_char;
    fn g_dir_close(dir: *mut c_void);
    fn g_get_real_time() -> i64;
    fn g_ascii_strtoll(nptr: *const c_char, endptr: *mut *mut c_char, base: u32) -> i64;
    fn g_log(domain: *const c_char, level: c_int, format: *const c_char, ...);
    fn g_return_if_fail_warning(domain: *const c_char, func: *const c_char, expr: *const c_char);
}

/// NoteItem
#[repr(C)]
pub struct NoteItem {
    pub filename: *mut c_char,
    pub title: *mut c_char,
    pub path: *mut c_char,
    pub type_: c_int,
}

/// NotebookItem
#[repr(C)]
pub struct NotebookItem {
    pub name: *mut c_char,
    pub icon: *mut c_char,
    pub path: *mut c_char,
    pub expanded: Gboolean,
    pub notes: *mut GList,
}

/// TrashNoteItem
#[repr(C)]
pub struct TrashNoteItem {
    pub filename: *mut c_char,
    pub title: *mut c_char,
    pub path: *mut c_char,
    pub original_nb: *mut c_char,
    pub trashed_at: i64,
    pub type_: c_int,
}

/// NotesManager
#[repr(C)]
pub struct NotesManager {
    pub root: *mut c_char,
    pub notebooks: *mut GList,
    pub trash: *mut GList,
    pub trash_expanded: Gboolean,
    pub sort_mode: c_int,
    pub next_note_id: c_int,
}

unsafe fn new0<T>() -> *mut T {
    glib::g_malloc0(std::mem::size_of::<T>()) as *mut T
}

/// The items of a GList
unsafe fn items<'a, T: 'a>(mut l: *mut GList) -> impl Iterator<Item = &'a mut T> {
    std::iter::from_fn(move || {
        let node = l.as_ref()?;
        l = node.next;
        Some(&mut *(node.data as *mut T))
    })
}

unsafe fn build(a: *const c_char, b: *const c_char) -> *mut c_char {
    g_build_filename(a, b, std::ptr::null::<c_char>())
}

/// # Safety
/// The strings are NULL or C strings.
pub unsafe extern "C" fn note_item_new(filename: *const c_char, title: *const c_char, path: *const c_char, type_: c_int) -> *mut NoteItem {
    let item = new0::<NoteItem>();
    *item = NoteItem { filename: glib::g_strdup(filename), title: glib::g_strdup(title), path: glib::g_strdup(path), type_ };
    item
}

/// # Safety
/// `item` is NULL or a NoteItem.
pub unsafe extern "C" fn note_item_free(item: *mut NoteItem) {
    let Some(i) = item.as_ref() else { return };
    for p in [i.filename, i.title, i.path] {
        glib::g_free(p.cast());
    }
    glib::g_free(item.cast());
}

unsafe extern "C" fn note_item_free_notify(p: *mut c_void) {
    note_item_free(p.cast());
}

/// # Safety
/// The strings are NULL or C strings.
pub unsafe extern "C" fn notebook_item_new(name: *const c_char, icon: *const c_char, path: *const c_char) -> *mut NotebookItem {
    let nb = new0::<NotebookItem>();
    *nb = NotebookItem { name: glib::g_strdup(name), icon: glib::g_strdup(notebook_icon_normalize(crate::glib::cstr(icon)).as_ptr()), path: glib::g_strdup(path), expanded: 1, notes: null_mut() };
    nb
}

/// # Safety
/// `nb` is NULL or a NotebookItem.
pub unsafe extern "C" fn notebook_item_free(nb: *mut NotebookItem) {
    let Some(n) = nb.as_ref() else { return };
    for p in [n.name, n.icon, n.path] {
        glib::g_free(p.cast());
    }
    g_list_free_full(n.notes, note_item_free_notify);
    glib::g_free(nb.cast());
}

unsafe extern "C" fn notebook_item_free_notify(p: *mut c_void) {
    notebook_item_free(p.cast());
}

/// # Safety
/// The strings are NULL or C strings.
pub unsafe extern "C" fn trash_item_new(filename: *const c_char, title: *const c_char, path: *const c_char, original_nb: *const c_char, trashed_at: i64, type_: c_int) -> *mut TrashNoteItem {
    let item = new0::<TrashNoteItem>();
    *item = TrashNoteItem {
        filename: glib::g_strdup(filename),
        title: glib::g_strdup(title),
        path: glib::g_strdup(path),
        original_nb: glib::g_strdup(original_nb),
        trashed_at,
        type_,
    };
    item
}

/// # Safety
/// `item` is NULL or a TrashNoteItem.
pub unsafe extern "C" fn trash_item_free(item: *mut TrashNoteItem) {
    let Some(i) = item.as_ref() else { return };
    for p in [i.filename, i.title, i.path, i.original_nb] {
        glib::g_free(p.cast());
    }
    glib::g_free(item.cast());
}

unsafe extern "C" fn trash_item_free_notify(p: *mut c_void) {
    trash_item_free(p.cast());
}

fn true_false(b: Gboolean) -> *const c_char {
    if b != 0 {
        c"true".as_ptr()
    } else {
        c"false".as_ptr()
    }
}

/// Appends a g_malloc'd string to out, then frees it
unsafe fn push_owned(out: &mut Vec<u8>, s: *mut c_char) {
    out.extend(glib::take(s).unwrap_or_default());
}

/// # Safety
/// `mgr` is a NotesManager; `error` NULL or a GError location.
pub unsafe extern "C" fn notes_store_save(mgr: *const NotesManager, error: *mut *mut c_void) -> Gboolean {
    let Some(m) = mgr.as_ref() else {
        g_return_if_fail_warning(null_mut(), c"notes_store_save".as_ptr(), c"mgr != NULL".as_ptr());
        return 0;
    };
    let mut out = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n".to_vec();
    out.extend(
        format!("<notes version=\"1\" sort=\"{}\" next_id=\"{}\" trash_expanded=\"{}\">\n", m.sort_mode, m.next_note_id, if m.trash_expanded != 0 { "true" } else { "false" })
            .as_bytes(),
    );
    for nb in items::<NotebookItem>(m.notebooks) {
        push_owned(&mut out, g_markup_printf_escaped(c"  <notebook name=\"%s\" icon=\"%s\" expanded=\"%s\">\n".as_ptr(), nb.name, nb.icon, true_false(nb.expanded)));
        for note in items::<NoteItem>(nb.notes) {
            push_owned(&mut out, g_markup_printf_escaped(c"    <note filename=\"%s\" title=\"%s\" type=\"%s\"/>\n".as_ptr(), note.filename, note.title, note_type_to_str(note.type_).as_ptr()));
        }
        out.extend_from_slice(b"  </notebook>\n");
    }
    out.extend_from_slice(b"  <trash>\n");
    for t in items::<TrashNoteItem>(m.trash) {
        let original = if t.original_nb.is_null() { c"General".as_ptr() } else { t.original_nb };
        push_owned(
            &mut out,
            g_markup_printf_escaped(
                c"    <trashed_note filename=\"%s\" title=\"%s\" original_nb=\"%s\" trashed_at=\"%lld\" type=\"%s\"/>\n".as_ptr(),
                t.filename,
                t.title,
                original,
                t.trashed_at as std::ffi::c_longlong,
                note_type_to_str(t.type_).as_ptr(),
            ),
        );
    }
    out.extend_from_slice(b"  </trash>\n</notes>\n");
    let path = build(m.root, MANIFEST.as_ptr());
    let ok = g_file_set_contents(path, out.as_ptr().cast(), out.len() as isize, error);
    glib::g_free(path.cast());
    ok
}

struct ParseState {
    mgr: *mut NotesManager,
    current_nb: *mut NotebookItem,
    in_trash: bool,
}

fn is(p: *const c_char, s: &[u8]) -> bool {
    // SAFETY: p is NULL or a C string of GMarkup
    unsafe { cstr(p) == Some(s) }
}

/// title when not empty, else filename
unsafe fn title_or(title: *const c_char, filename: *const c_char) -> *const c_char {
    match cstr(title) {
        Some(t) if !t.is_empty() => title,
        _ => filename,
    }
}

unsafe extern "C" fn parse_start(_ctx: *mut c_void, element: *const c_char, names: *mut *const c_char, values: *mut *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let st = &mut *(data as *mut ParseState);
    let mgr = &mut *st.mgr;
    let mut a: [*const c_char; 10] = [std::ptr::null(); 10];
    const KEYS: [&[u8]; 10] = [b"name", b"icon", b"filename", b"title", b"original_nb", b"expanded", b"sort", b"next_id", b"trashed_at", b"type"];
    let mut i = 0;
    while !(*names.add(i)).is_null() {
        let (n, v) = (*names.add(i), *values.add(i));
        if let Some(k) = KEYS.iter().position(|k| is(n, k)) {
            a[k] = v;
        } else if is(n, b"trash_expanded") {
            mgr.trash_expanded = is(v, b"true") as Gboolean;
        }
        i += 1;
    }
    let [name, icon, filename, title, original_nb, expanded, sort, next_id, trashed_at, type_] = a;
    if is(element, b"notes") {
        if !sort.is_null() {
            mgr.sort_mode = g_ascii_strtoll(sort, null_mut(), 10) as c_int;
        }
        if !next_id.is_null() {
            mgr.next_note_id = g_ascii_strtoll(next_id, null_mut(), 10) as c_int;
        }
    } else if is(element, b"notebook") && cstr(name).is_some_and(|n| !n.is_empty()) {
        let nb_dir = build(mgr.root, name);
        glib::g_mkdir_with_parents(nb_dir, 0o755);
        let nb = notebook_item_new(name, icon, nb_dir);
        if !expanded.is_null() {
            (*nb).expanded = is(expanded, b"true") as Gboolean;
        }
        mgr.notebooks = g_list_append(mgr.notebooks, nb.cast());
        st.current_nb = nb;
        glib::g_free(nb_dir.cast());
    } else if is(element, b"note") && !filename.is_null() && !st.current_nb.is_null() {
        let cur = &mut *st.current_nb;
        let note_path = build(cur.path, filename);
        if g_file_test(note_path, FILE_TEST_EXISTS) != 0 {
            let note = note_item_new(filename, title_or(title, filename), note_path, note_type_from_str(crate::glib::cstr(type_), crate::glib::cstr(filename).unwrap_or_default()));
            cur.notes = g_list_append(cur.notes, note.cast());
        }
        glib::g_free(note_path.cast());
    } else if is(element, b"trash") {
        st.in_trash = true;
    } else if is(element, b"trashed_note") && !filename.is_null() {
        let trash_dir = notes_store_trash_dir(mgr);
        let t_path = build(trash_dir, filename);
        glib::g_free(trash_dir.cast());
        if g_file_test(t_path, FILE_TEST_EXISTS) != 0 {
            let tat = if trashed_at.is_null() { g_get_real_time() / 1_000_000 } else { g_ascii_strtoll(trashed_at, null_mut(), 10) };
            let original = if original_nb.is_null() { c"General".as_ptr() } else { original_nb };
            let item = trash_item_new(filename, title_or(title, filename), t_path, original, tat, note_type_from_str(crate::glib::cstr(type_), crate::glib::cstr(filename).unwrap_or_default()));
            mgr.trash = g_list_append(mgr.trash, item.cast());
        }
        glib::g_free(t_path.cast());
    }
}

unsafe extern "C" fn parse_end(_ctx: *mut c_void, element: *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let st = &mut *(data as *mut ParseState);
    if is(element, b"notebook") {
        st.current_nb = null_mut();
    } else if is(element, b"trash") {
        st.in_trash = false;
    }
}

static PARSER: GMarkupParser = GMarkupParser { start_element: Some(parse_start), end_element: Some(parse_end), ..GMarkupParser::NONE };

/// The names of the entries of a directory (g_dir_read_name() order)
unsafe fn dir_names(path: *const c_char) -> Option<Vec<std::ffi::CString>> {
    let d = g_dir_open(path, 0, null_mut());
    if d.is_null() {
        return None;
    }
    let mut out = Vec::new();
    loop {
        let n = g_dir_read_name(d);
        if n.is_null() {
            break;
        }
        out.push(CStr::from_ptr(n).to_owned());
    }
    g_dir_close(d);
    Some(out)
}

const WELCOME: &[u8] = b"# Welcome to Notes!\n\n\
This notebook manager lets you organize and order your notes:\n\
- 4 Note Types: Plain Text, Markdown (with tables and images), Org-mode,\n  and Canvas (text boxes and pasted pictures placed freely)\n\
- Create notebooks (carnets) and give each one an icon\n\
- Move notes between notebooks easily\n\
- Reorder notes and notebooks using Shift+J / Shift+K\n\
- Delete notes to the Trash bin (corbeille) and restore them anytime\n\
- Right-click any note or notebook for full action menus\n";

unsafe fn reconcile_with_disk(mgr: &mut NotesManager) {
    let root = mgr.root;
    for name in dir_names(root).unwrap_or_default() {
        let n = name.as_bytes();
        if n.first() == Some(&b'.') || n == MANIFEST.to_bytes() {
            continue;
        }
        let full_dir = build(root, name.as_ptr());
        if g_file_test(full_dir, FILE_TEST_IS_DIR) == 0 {
            glib::g_free(full_dir.cast());
            continue;
        }
        // Find if notebook already registered
        let mut target = items::<NotebookItem>(mgr.notebooks).find(|nb| cstr(nb.name) == Some(n)).map_or(null_mut(), |nb| nb as *mut NotebookItem);
        if target.is_null() {
            target = notebook_item_new(name.as_ptr(), ICON_DEFAULT.as_ptr(), full_dir);
            mgr.notebooks = g_list_append(mgr.notebooks, target.cast());
        }
        let target = &mut *target;
        // Scan files inside notebook directory
        for fname in dir_names(full_dir).unwrap_or_default() {
            if fname.as_bytes().first() == Some(&b'.') {
                continue;
            }
            let fpath = build(full_dir, fname.as_ptr());
            // Notes are files, and Canvas directories
            if g_file_test(fpath, FILE_TEST_IS_DIR) == 0 || note_type_from_filename(fname.as_bytes()) == NOTE_TYPE_CANVAS {
                let found = items::<NoteItem>(target.notes).any(|note| cstr(note.filename) == Some(fname.as_bytes()));
                if !found {
                    // Strip extension for display title if present
                    let mut title = fname.as_bytes();
                    if note_type_has_note_ext(fname.as_bytes()) {
                        if let Some(dot) = title.iter().rposition(|&c| c == b'.') {
                            title = &title[..dot];
                        }
                    }
                    let item = note_item_new(fname.as_ptr(), cstring(title).as_ptr(), fpath, note_type_from_filename(fname.as_bytes()));
                    target.notes = g_list_append(target.notes, item.cast());
                }
            }
            glib::g_free(fpath.cast());
        }
        glib::g_free(full_dir.cast());
    }

    // If no notebooks exist, create default General notebook with a welcome note
    if mgr.notebooks.is_null() {
        let gen_path = build(root, c"General".as_ptr());
        glib::g_mkdir_with_parents(gen_path, 0o755);
        let gen = notebook_item_new(c"General".as_ptr(), ICON_DEFAULT.as_ptr(), gen_path);
        mgr.notebooks = g_list_append(mgr.notebooks, gen.cast());
        let note_path = build(gen_path, c"Welcome Note.txt".as_ptr());
        let text = cstring(WELCOME);
        g_file_set_contents(note_path, text.as_ptr(), -1, null_mut());
        let item = note_item_new(c"Welcome Note.txt".as_ptr(), c"Welcome Note".as_ptr(), note_path, NOTE_TYPE_TEXT);
        (*gen).notes = g_list_append((*gen).notes, item.cast());
        glib::g_free(note_path.cast());
        glib::g_free(gen_path.cast());
    }
}

/// # Safety
/// `mgr` is a NotesManager.
pub unsafe extern "C" fn notes_store_trash_dir(mgr: *const NotesManager) -> *mut c_char {
    let trash = build((*mgr).root, TRASH.as_ptr());
    glib::g_mkdir_with_parents(trash, 0o755);
    trash
}

/// # Safety
/// `root` is NULL or a C string.
pub unsafe extern "C" fn notes_store_load(root: *const c_char) -> *mut NotesManager {
    if root.is_null() {
        g_return_if_fail_warning(null_mut(), c"notes_store_load".as_ptr(), c"root != NULL".as_ptr());
        return null_mut();
    }
    let mgr = new0::<NotesManager>();
    (*mgr).root = glib::g_strdup(root);
    (*mgr).next_note_id = 1;
    glib::g_mkdir_with_parents(root, 0o755);
    glib::g_free(notes_store_trash_dir(mgr).cast());

    let xml_path = build(root, MANIFEST.as_ptr());
    let mut content: *mut c_char = null_mut();
    let mut length = 0usize;
    if g_file_get_contents(xml_path, &mut content, &mut length, null_mut()) != 0 {
        let mut st = ParseState { mgr, current_nb: null_mut(), in_trash: false };
        let ctx = glib::g_markup_parse_context_new(&PARSER, 0, (&mut st as *mut ParseState).cast(), null_mut());
        if glib::g_markup_parse_context_parse(ctx, content, length as isize, null_mut()) == 0 || glib::g_markup_parse_context_end_parse(ctx, null_mut()) == 0 {
            g_log(std::ptr::null(), LOG_LEVEL_WARNING, c"Notes manifest %s was malformed; recovering from disk".as_ptr(), xml_path);
        }
        glib::g_markup_parse_context_free(ctx);
        glib::g_free(content.cast());
    }
    glib::g_free(xml_path.cast());
    reconcile_with_disk(&mut *mgr);
    mgr
}

/// # Safety
/// `mgr` is NULL or from notes_store_load().
pub unsafe extern "C" fn notes_store_free(mgr: *mut NotesManager) {
    let Some(m) = mgr.as_ref() else { return };
    g_list_free_full(m.notebooks, notebook_item_free_notify);
    g_list_free_full(m.trash, trash_item_free_notify);
    glib::g_free(m.root.cast());
    glib::g_free(mgr.cast());
}

/// # Safety
/// `mgr` is NULL or a NotesManager; `path` NULL or a C string; `nb` and
/// `note` NULL or locations.
pub unsafe extern "C" fn notes_store_find_path(mgr: *const NotesManager, path: *const c_char, nb: *mut *mut NotebookItem, note: *mut *mut NoteItem) -> Gboolean {
    let (Some(m), Some(p)) = (mgr.as_ref(), cstr(path)) else { return 0 };
    for b in items::<NotebookItem>(m.notebooks) {
        let b_ptr = b as *mut NotebookItem;
        for it in items::<NoteItem>(b.notes) {
            let ip = cstr(it.path).unwrap_or_default();
            if !ip.is_empty() && p.starts_with(ip) && matches!(p.get(ip.len()), None | Some(b'/')) {
                if !nb.is_null() {
                    *nb = b_ptr;
                }
                if !note.is_null() {
                    *note = it;
                }
                return 1;
            }
        }
    }
    0
}
