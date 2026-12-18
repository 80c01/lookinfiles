//! notes_store: notebooks on disk and notes.xml

use crate::support::{tmp_dir, Suite};
use glib::ffi as gffi;
use lookin::notes::notes_store::*;
use std::ffi::{c_int, CStr};
use std::path::Path;
use std::ptr::null;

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

/// NOTES_STORE_MANIFEST (notes_store.rs)
const NOTES_STORE_MANIFEST: &str = "notes.xml";
// NoteType (note_types.rs)
use lookin::notes::note_types::{NOTE_TYPE_CANVAS, NOTE_TYPE_MARKDOWN, NOTE_TYPE_TEXT};

fn write_file(dir: &Path, name: &str, text: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(name), text).unwrap();
}

fn text(c: &CStr) -> Option<&str> {
    c.to_str().ok()
}

fn load(root: &Path) -> Box<NotesManager> {
    notes_store_load(root.to_str().unwrap().as_bytes())
}

fn trash_dir(mgr: &NotesManager) -> String {
    String::from_utf8(notes_store_trash_dir(mgr)).unwrap()
}

/// An empty root gets a General notebook with a welcome note
fn empty_root() {
    let root = tmp_dir("notes-XXXXXX");
    let m = load(&root);
    assert_eq!(m.notebooks.len(), 1);
    let gen = &m.notebooks[0];
    assert_eq!(text(&gen.name), Some("General"));
    assert_eq!(gen.notes.len(), 1);
    let welcome = &gen.notes[0];
    assert_eq!(text(&welcome.title), Some("Welcome Note"));
    assert!(Path::new(text(&welcome.path).unwrap()).is_file());
    assert_eq!(m.next_note_id, 1);
    let trash = trash_dir(&m);
    assert!(Path::new(&trash).is_dir());
    let _ = std::fs::remove_dir_all(&root);
}

/// Files on disk become notes, titled without their extension
fn reconcile() {
    let root = tmp_dir("notes-XXXXXX");
    let work = root.join("Work");
    write_file(&work, "Plan.md", "# Plan\n");
    write_file(&work, ".hidden", "x");
    let mgr = load(&root);
    assert_eq!(mgr.notebooks.len(), 1); // no General added
    let nb = &mgr.notebooks[0];
    assert_eq!(text(&nb.name), Some("Work"));
    assert_eq!(nb.notes.len(), 1);
    assert_eq!(text(&nb.notes[0].filename), Some("Plan.md"));
    assert_eq!(text(&nb.notes[0].title), Some("Plan"));
    assert_eq!(nb.notes[0].type_, NOTE_TYPE_MARKDOWN);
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
    let mut mgr = load(&root);
    assert_eq!(mgr.notebooks.len(), 2);

    // Beta first, Alpha's notes reversed and renamed, Alpha collapsed
    let at = mgr.notebooks.iter().position(|nb| text(&nb.name) == Some("Alpha"));
    assert!(at.is_some());
    let alpha = mgr.notebooks.remove(at.unwrap());
    mgr.notebooks.push(alpha);
    let alpha = mgr.notebooks.last_mut().unwrap();
    // Disk order is not sorted: put two.txt first whatever it was
    if text(&alpha.notes[0].filename) != Some("two.txt") {
        alpha.notes.reverse();
    }
    assert_eq!(text(&alpha.notes[0].filename), Some("two.txt"));
    alpha.expanded = false;
    alpha.notes[0].title = c"Second <&> note".to_owned();
    mgr.sort_mode = 2;
    mgr.next_note_id = 7;
    mgr.trash_expanded = true;

    // A trashed note whose file exists, and one whose file is gone
    let trash = trash_dir(&mgr);
    write_file(Path::new(&trash), "old.md", "old");
    let old_path = Path::new(&trash).join("old.md");
    mgr.trash.push(TrashNoteItem::new(b"old.md", b"Old", old_path.to_str().unwrap().as_bytes(), b"Beta", 42, NOTE_TYPE_MARKDOWN));
    let gone_path = Path::new(&trash).join("gone.txt");
    mgr.trash.push(TrashNoteItem::new(b"gone.txt", b"Gone", gone_path.to_str().unwrap().as_bytes(), b"Beta", 43, NOTE_TYPE_TEXT));
    assert!(notes_store_save(&mgr).is_ok());
    drop(mgr);

    let mgr = load(&root);
    assert_eq!(mgr.sort_mode, 2);
    assert_eq!(mgr.next_note_id, 7);
    assert!(mgr.trash_expanded);
    assert_eq!(mgr.notebooks.len(), 2);
    assert_eq!(text(&mgr.notebooks[0].name), Some("Beta"));
    let alpha = &mgr.notebooks[1];
    assert_eq!(text(&alpha.name), Some("Alpha"));
    assert!(!alpha.expanded);
    assert_eq!(alpha.notes.len(), 2);
    assert_eq!(text(&alpha.notes[0].filename), Some("two.txt"));
    assert_eq!(text(&alpha.notes[0].title), Some("Second <&> note"));
    assert_eq!(text(&alpha.notes[1].filename), Some("one.txt"));
    assert_eq!(mgr.trash.len(), 1);
    let t = &mgr.trash[0];
    assert_eq!(text(&t.filename), Some("old.md"));
    assert_eq!(text(&t.original_nb), Some("Beta"));
    assert_eq!(t.trashed_at, 42);
    assert_eq!(t.type_, NOTE_TYPE_MARKDOWN);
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
    let nb = &mgr.notebooks[0];
    assert_eq!(nb.notes.len(), 1);
    assert_eq!(text(&nb.notes[0].title), Some("Kept"));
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
    assert_eq!(mgr.notebooks.len(), 1);
    assert_eq!(text(&mgr.notebooks[0].notes[0].filename), Some("a.txt"));
    let _ = std::fs::remove_dir_all(&root);
}

/// A note found by its path, a file of a Canvas note by its folder
fn find_path() {
    let mut work = NotebookItem::new(b"Work", None, b"/n/Work");
    work.notes.push(NoteItem::new(b"Plan.md", b"Plan", b"/n/Work/Plan.md", NOTE_TYPE_MARKDOWN));
    work.notes.push(NoteItem::new(b"Board.canvas", b"Board", b"/n/Work/Board.canvas", NOTE_TYPE_CANVAS));
    let mut mgr = NotesManager::default();
    mgr.notebooks.push(work);

    assert_eq!(notes_store_find_path(&mgr, b"/n/Work/Plan.md"), Some((0, 0)));
    assert_eq!(notes_store_find_path(&mgr, b"/n/Work/Board.canvas/page.xml"), Some((0, 1)));
    assert_eq!(notes_store_find_path(&mgr, b"/n/Work/Plan.md.bak"), None);
    assert_eq!(notes_store_find_path(&mgr, b"/n/Work/Other.md"), None);
    assert_eq!(notes_store_find_path(&NotesManager::default(), b"/n/Work/Plan.md"), None);
}
