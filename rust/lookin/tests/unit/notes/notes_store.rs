//! notes_store: notebooks on disk and notes.xml

use crate::support::{borrowed, cstr, owned, tmp_dir, Suite};
use glib::ffi as gffi;
use lookin::notes::notes_store::*;
use std::ffi::{c_char, c_int};
use std::path::Path;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "notes_store",
    display: false,
    cases: &[
        ("empty_root", empty_root),
        ("reconcile", reconcile),
        ("save_load", save_load),
        ("missing_note", missing_note),
        ("malformed_manifest", malformed_manifest),
        ("find_path", find_path),
    ],
    ..Suite::BASE
};

/// NOTES_STORE_MANIFEST (notes_store.h)
const NOTES_STORE_MANIFEST: &str = "notes.xml";
// NoteType (note_types.h)
const NOTE_TYPE_TEXT: c_int = 0;
const NOTE_TYPE_MARKDOWN: c_int = 1;
const NOTE_TYPE_CANVAS: c_int = 3;

fn write_file(dir: &Path, name: &str, text: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(name), text).unwrap();
}

fn list<T>(l: *mut GList) -> Vec<*mut T> {
    let mut v = Vec::new();
    let mut l = l;
    // SAFETY: the nodes of a live list
    while let Some(node) = unsafe { l.as_ref() } {
        v.push(node.data as *mut T);
        l = node.next;
    }
    v
}

fn notebook_at(mgr: *mut NotesManager, i: usize) -> &'static mut NotebookItem {
    // SAFETY: a live manager; the case stops using the notebook before
    // freeing it
    unsafe { &mut *list::<NotebookItem>((*mgr).notebooks)[i] }
}

fn note_at(nb: &NotebookItem, i: usize) -> &'static mut NoteItem {
    // SAFETY: a live notebook; the case stops using the note before
    // freeing it
    unsafe { &mut *list::<NoteItem>(nb.notes)[i] }
}

fn text(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string of a live item
    unsafe { borrowed(p) }
}

fn load(root: &Path) -> *mut NotesManager {
    let r = cstr(root.to_str().unwrap());
    // SAFETY: a C string
    unsafe { notes_store_load(r.as_ptr()) }
}

fn trash_dir(mgr: *mut NotesManager) -> String {
    // SAFETY: a live manager; the path handed over
    unsafe { owned(notes_store_trash_dir(mgr)) }.unwrap()
}

fn free(mgr: *mut NotesManager) {
    // SAFETY: a manager of notes_store_load(), not used after
    unsafe { notes_store_free(mgr) };
}

/// An empty root gets a General notebook with a welcome note
fn empty_root() {
    let root = tmp_dir("notes-XXXXXX");
    let mgr = load(&root);
    assert!(!mgr.is_null());
    // SAFETY: the live manager
    let m = unsafe { &*mgr };
    assert_eq!(list::<NotebookItem>(m.notebooks).len(), 1);
    let gen = notebook_at(mgr, 0);
    assert_eq!(text(gen.name), Some("General"));
    assert_eq!(list::<NoteItem>(gen.notes).len(), 1);
    let welcome = note_at(gen, 0);
    assert_eq!(text(welcome.title), Some("Welcome Note"));
    assert!(Path::new(text(welcome.path).unwrap()).is_file());
    assert_eq!(m.next_note_id, 1);
    let trash = trash_dir(mgr);
    assert!(Path::new(&trash).is_dir());
    free(mgr);
    let _ = std::fs::remove_dir_all(&root);
}

/// Files on disk become notes, titled without their extension
fn reconcile() {
    let root = tmp_dir("notes-XXXXXX");
    let work = root.join("Work");
    write_file(&work, "Plan.md", "# Plan\n");
    write_file(&work, ".hidden", "x");
    let mgr = load(&root);
    // SAFETY: the live manager
    assert_eq!(list::<NotebookItem>(unsafe { (*mgr).notebooks }).len(), 1); // no General added
    let nb = notebook_at(mgr, 0);
    assert_eq!(text(nb.name), Some("Work"));
    assert_eq!(list::<NoteItem>(nb.notes).len(), 1);
    assert_eq!(text(note_at(nb, 0).filename), Some("Plan.md"));
    assert_eq!(text(note_at(nb, 0).title), Some("Plan"));
    assert_eq!(note_at(nb, 0).type_, NOTE_TYPE_MARKDOWN);
    free(mgr);
    let _ = std::fs::remove_dir_all(&root);
}

/// The manifest keeps the order, titles, icons, expansion and the trash
fn save_load() {
    let root = tmp_dir("notes-XXXXXX");
    let a = root.join("Alpha");
    let b = root.join("Beta");
    write_file(&a, "one.txt", "1");
    write_file(&a, "two.txt", "2");
    write_file(&b, "three.org", "* 3");
    let mgr = load(&root);
    // SAFETY (the list and manager changes of the case): the live manager,
    // its lists changed with GLib's list functions as the C did
    unsafe {
        assert_eq!(list::<NotebookItem>((*mgr).notebooks).len(), 2);

        // Beta first, Alpha's notes reversed and renamed, Alpha collapsed
        let alpha = list::<NotebookItem>((*mgr).notebooks).into_iter().find(|&nb| text((*nb).name) == Some("Alpha"));
        assert!(alpha.is_some());
        let alpha = alpha.unwrap();
        (*mgr).notebooks = gffi::g_list_remove((*mgr).notebooks.cast(), alpha.cast()).cast();
        (*mgr).notebooks = gffi::g_list_append((*mgr).notebooks.cast(), alpha.cast()).cast();
        // Disk order is not sorted: put two.txt first whatever it was
        let mut first = note_at(&*alpha, 0);
        if text(first.filename) != Some("two.txt") {
            (*alpha).notes = gffi::g_list_reverse((*alpha).notes.cast()).cast();
            first = note_at(&*alpha, 0);
        }
        assert_eq!(text(first.filename), Some("two.txt"));
        (*alpha).expanded = 0;
        gffi::g_free(first.title.cast());
        first.title = gffi::g_strdup(c"Second <&> note".as_ptr());
        (*mgr).sort_mode = 2;
        (*mgr).next_note_id = 7;
        (*mgr).trash_expanded = 1;

        // A trashed note whose file exists, and one whose file is gone
        let trash = trash_dir(mgr);
        write_file(Path::new(&trash), "old.md", "old");
        let old_path = cstr(Path::new(&trash).join("old.md").to_str().unwrap());
        let old = trash_item_new(c"old.md".as_ptr(), c"Old".as_ptr(), old_path.as_ptr(), c"Beta".as_ptr(), 42, NOTE_TYPE_MARKDOWN);
        (*mgr).trash = gffi::g_list_append((*mgr).trash.cast(), old.cast()).cast();
        let gone_path = cstr(Path::new(&trash).join("gone.txt").to_str().unwrap());
        let gone = trash_item_new(c"gone.txt".as_ptr(), c"Gone".as_ptr(), gone_path.as_ptr(), c"Beta".as_ptr(), 43, NOTE_TYPE_TEXT);
        (*mgr).trash = gffi::g_list_append((*mgr).trash.cast(), gone.cast()).cast();
        assert!(notes_store_save(mgr, null_mut()) != 0);
        free(mgr);

        let mgr = load(&root);
        assert_eq!((*mgr).sort_mode, 2);
        assert_eq!((*mgr).next_note_id, 7);
        assert!((*mgr).trash_expanded != 0);
        assert_eq!(list::<NotebookItem>((*mgr).notebooks).len(), 2);
        assert_eq!(text(notebook_at(mgr, 0).name), Some("Beta"));
        let alpha = notebook_at(mgr, 1);
        assert_eq!(text(alpha.name), Some("Alpha"));
        assert!(alpha.expanded == 0);
        assert_eq!(list::<NoteItem>(alpha.notes).len(), 2);
        assert_eq!(text(note_at(alpha, 0).filename), Some("two.txt"));
        assert_eq!(text(note_at(alpha, 0).title), Some("Second <&> note"));
        assert_eq!(text(note_at(alpha, 1).filename), Some("one.txt"));
        let trash = list::<TrashNoteItem>((*mgr).trash);
        assert_eq!(trash.len(), 1);
        let t = &*trash[0];
        assert_eq!(text(t.filename), Some("old.md"));
        assert_eq!(text(t.original_nb), Some("Beta"));
        assert_eq!(t.trashed_at, 42);
        assert_eq!(t.type_, NOTE_TYPE_MARKDOWN);
        free(mgr);
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// A note listed in the manifest but deleted on disk is dropped
fn missing_note() {
    let root = tmp_dir("notes-XXXXXX");
    write_file(&root.join("Work"), "kept.txt", "k");
    std::fs::write(
        root.join(NOTES_STORE_MANIFEST),
        "<notes version=\"1\"><notebook name=\"Work\" icon=\"notebook\" expanded=\"true\">\
         <note filename=\"lost.txt\" title=\"Lost\" type=\"text\"/>\
         <note filename=\"kept.txt\" title=\"Kept\" type=\"text\"/>\
         </notebook><trash/></notes>",
    )
    .unwrap();
    let mgr = load(&root);
    let nb = notebook_at(mgr, 0);
    assert_eq!(list::<NoteItem>(nb.notes).len(), 1);
    assert_eq!(text(note_at(nb, 0).title), Some("Kept"));
    free(mgr);
    let _ = std::fs::remove_dir_all(&root);
}

/// A malformed manifest is ignored: the notes come back from the disk
fn malformed_manifest() {
    let root = tmp_dir("notes-XXXXXX");
    write_file(&root.join("Work"), "a.txt", "a");
    std::fs::write(root.join(NOTES_STORE_MANIFEST), "<notes><notebook name=").unwrap();
    // SAFETY: C strings
    unsafe { gffi::g_test_expect_message(null(), gffi::G_LOG_LEVEL_WARNING, c"*malformed*".as_ptr()) };
    let mgr = load(&root);
    // SAFETY: C strings
    unsafe { gffi::g_test_assert_expected_messages_internal(null(), c"notes_store.rs".as_ptr(), line!() as c_int, c"malformed_manifest".as_ptr()) };
    // SAFETY: the live manager
    assert_eq!(list::<NotebookItem>(unsafe { (*mgr).notebooks }).len(), 1);
    assert_eq!(text(note_at(notebook_at(mgr, 0), 0).filename), Some("a.txt"));
    free(mgr);
    let _ = std::fs::remove_dir_all(&root);
}

unsafe extern "C" fn free_notebook(p: gffi::gpointer) {
    // SAFETY: a notebook of the list
    unsafe { notebook_item_free(p.cast()) };
}

fn find(mgr: *const NotesManager, path: &str, nb: *mut *mut NotebookItem, note: *mut *mut NoteItem) -> bool {
    let p = cstr(path);
    // SAFETY: NULL or a manager, a C string, NULL or locations
    unsafe { notes_store_find_path(mgr, p.as_ptr(), nb, note) != 0 }
}

/// A note found by its path, a file of a Canvas note by its folder
fn find_path() {
    // SAFETY (the building of the manager): items of the module, linked
    // with GLib's list functions as the C did
    unsafe {
        let mut mgr: NotesManager = std::mem::zeroed();
        let work = notebook_item_new(c"Work".as_ptr(), null(), c"/n/Work".as_ptr());
        let plan = note_item_new(c"Plan.md".as_ptr(), c"Plan".as_ptr(), c"/n/Work/Plan.md".as_ptr(), NOTE_TYPE_MARKDOWN);
        let board = note_item_new(c"Board.canvas".as_ptr(), c"Board".as_ptr(), c"/n/Work/Board.canvas".as_ptr(), NOTE_TYPE_CANVAS);
        (*work).notes = gffi::g_list_append(gffi::g_list_append(null_mut(), plan.cast()), board.cast()).cast();
        mgr.notebooks = gffi::g_list_append(null_mut(), work.cast()).cast();

        let mut nb: *mut NotebookItem = null_mut();
        let mut note: *mut NoteItem = null_mut();
        assert!(find(&mgr, "/n/Work/Plan.md", &mut nb, &mut note));
        assert!(nb == work && note == plan);
        assert!(find(&mgr, "/n/Work/Board.canvas/page.xml", null_mut(), &mut note));
        assert!(note == board);
        assert!(!find(&mgr, "/n/Work/Plan.md.bak", null_mut(), null_mut()));
        assert!(!find(&mgr, "/n/Work/Other.md", null_mut(), null_mut()));
        assert!(!find(null(), "/n/Work/Plan.md", null_mut(), null_mut()));

        gffi::g_list_free_full(mgr.notebooks.cast(), Some(free_notebook));
    }
}
