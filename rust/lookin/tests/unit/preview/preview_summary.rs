//! preview_summary: summaries of remote machines, notebooks, bookmark
//! folders and the notes trash, and their column alignment.

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::canvas::canvas_doc::{canvas_doc_add_image, canvas_doc_create, canvas_doc_free, canvas_doc_load, canvas_doc_save};
use lookin::core::containers::Container;
use lookin::core::disk_volumes::DiskVolume;
use lookin::core::remote_disks::Disk;
use lookin::core::wsl_distros::WslDistro;
use lookin::explorer::explorer_row::*;
use lookin::explorer::remote_store::RemoteMachine;
use lookin::glib::ptr_array_items;
use lookin::preview::preview_summary::*;
use lookin::search::deep_search_store::{saved_deep_search_clear, saved_deep_search_init, SavedDeepSearch};
use std::ffi::{c_char, c_int, c_long};
use std::mem::MaybeUninit;
use std::path::Path;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "preview_summary",
    display: false,
    cases: &[
        ("remote", remote),
        ("local", local),
        ("disk", disk),
        ("remote_disk", remote_disk),
        ("wsl", wsl),
        ("container", container),
        ("notebook", notebook),
        ("bookmark_folder_and_trash", bookmark_folder_and_trash),
        ("canvas", canvas),
        ("lines", lines),
        ("saved_search", saved_search),
    ],
    ..Suite::BASE
};

// DiskVolumeKind (core/disk_volumes.rs)
const DISK_VOLUME_FIXED: c_int = 1;
const DISK_VOLUME_REMOVABLE: c_int = 2;
// PreviewSummaryKind (preview/preview_summary.rs)
const PREVIEW_SUMMARY_TITLE: c_int = 0;
const PREVIEW_SUMMARY_FIELD: c_int = 1;
const PREVIEW_SUMMARY_HEADING: c_int = 2;
const PREVIEW_SUMMARY_ITEM: c_int = 3;
/// FILE_FAMILY_CODE (core/file_types.rs)
const FILE_FAMILY_CODE: c_int = 5;
use lookin::search::deep_query::DEEP_KIND_FILES;
type Row = *mut lookin::explorer::explorer_row::ExplorerRow;

/// CANVAS_PAGE_FILE (canvas/canvas_doc.rs)
const CANVAS_PAGE_FILE: &str = "page.xml";

/// A C string kept for the length of a case (the structs point into it)
fn leak(s: &str) -> *mut c_char {
    cstr(s).into_raw()
}

fn text(p: *mut c_char) -> Option<String> {
    // SAFETY: NULL or a g_malloc'd string
    unsafe { owned(p) }
}

/// Append a row with a badge; containers can have children
fn add_row(parent: Row, type_: &str, name: &str, path: &str, badge: &str) -> Row {
    let container = type_ == "notebook" || type_ == "bm_folder" || type_ == "trash";
    let (t, n, p, b) = (cstr(type_), cstr(name), cstr(path), cstr(badge));
    // SAFETY: a live row and C strings
    unsafe {
        let row = if container {
            explorer_row_append_container(parent, t.as_ptr(), n.as_ptr(), n.as_ptr(), p.as_ptr())
        } else {
            explorer_row_append(parent, t.as_ptr(), n.as_ptr(), n.as_ptr(), p.as_ptr())
        };
        explorer_row_set_badge(row, b.as_ptr());
        row
    }
}

fn new_root() -> Row {
    // SAFETY: a new root row, unreferenced by the case
    unsafe { explorer_row_new_root() }
}

fn unref(row: Row) {
    // SAFETY: a root of new_root()
    unsafe { glib::gobject_ffi::g_object_unref(row.cast()) };
}

/// Character column where needle starts on the line containing it (-1 if absent)
fn column_of(text: &str, line_part: &str, needle: &str) -> c_long {
    let Some(at) = text.find(line_part) else { return -1 };
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let line = &text[start..];
    let Some(hit) = line.find(needle) else { return -1 };
    if line.find('\n').is_some_and(|eol| hit > eol) {
        return -1;
    }
    line[..hit].chars().count() as c_long
}

fn summary_container(row: Row) -> Option<String> {
    // SAFETY: NULL or a live row
    text(unsafe { preview_summary_container(row.cast()) })
}

fn remote() {
    // SAFETY: plain data, all zero ({0})
    let mut rm: RemoteMachine = unsafe { std::mem::zeroed() };
    rm.name = leak("web");
    rm.host = leak("web.example.com");
    rm.user = leak("");
    rm.port = 2222;
    rm.remote_path = leak("/srv");
    rm.identity_file = leak("");
    rm.from_ssh_config = 1;
    // SAFETY: a machine (the layout of remote_store.rs)
    let s = text(unsafe { preview_summary_remote((&rm as *const RemoteMachine).cast()) }).unwrap();
    assert!(s.contains("Remote Machine: web\n"));
    assert!(s.contains("(default)"));
    assert!(s.contains("Auto-discovered from ~/.ssh/config"));
    // Values aligned: Host, Port and Remote Path values start in the same column
    let col = column_of(&s, "Host:", "web.example.com");
    assert!(col > 0);
    assert_eq!(column_of(&s, "Port:", "2222"), col);
    assert_eq!(column_of(&s, "Remote Path:", "/srv"), col);
    // Shortcut descriptions aligned too
    assert_eq!(column_of(&s, "• t ", "Open SSH"), column_of(&s, "• F5", "Re-scan"));
    // SAFETY: NULL is allowed
    assert!(unsafe { preview_summary_remote(null()) }.is_null());
}

fn summary_local(host: &str, user: Option<&str>, home: Option<&str>, system: Option<&str>, current: bool) -> String {
    let (h, u, m, s) = (cstr(host), user.map(cstr), home.map(cstr), system.map(cstr));
    let p = |c: &Option<std::ffi::CString>| c.as_ref().map_or(null(), |c| c.as_ptr());
    // SAFETY: C strings or NULL
    text(unsafe { preview_summary_local(h.as_ptr(), p(&u), p(&m), p(&s), current.into()) }).unwrap()
}

fn local() {
    let s = summary_local("box", Some("ann"), Some("/home/ann"), Some("Debian GNU/Linux 13"), true);
    assert!(s.contains("Local Machine: box\n"));
    assert!(s.contains("Browsed in this workspace"));
    assert!(s.contains("Debian GNU/Linux 13"));
    let col = column_of(&s, "User:", "ann");
    assert!(col > 0);
    assert_eq!(column_of(&s, "Home Folder:", "/home/ann"), col);
    // No system line when unknown; another machine browsed
    let s = summary_local("", None, None, None, false);
    assert!(s.contains("Local Machine: Unknown\n"));
    assert!(s.contains("a remote machine is browsed here"));
    assert!(!s.contains("System:"));
}

fn disk() {
    let mut v = DiskVolume {
        id: c"".into(),
        name: c"USB KEY".into(),
        path: Some(c"/media/ann/USB KEY".into()),
        device: Some(c"/dev/sdb1".into()),
        kind: DISK_VOLUME_REMOVABLE,
        can_mount: false,
        can_unmount: false,
        can_eject: true,
        mount: None,
        volume: None,
    };
    // SAFETY: a volume
    let s = text(unsafe { preview_summary_disk(&v) }).unwrap();
    assert!(s.contains("Disk: USB KEY\n"));
    assert!(s.contains("Removable disk"));
    assert_eq!(column_of(&s, "Device:", "/dev/sdb1"), column_of(&s, "Kind:", "Removable"));
    v.path = None;
    v.device = None;
    v.can_eject = false;
    // SAFETY: as above
    let s = text(unsafe { preview_summary_disk(&v) }).unwrap();
    assert!(s.contains("Not mounted"));
    assert!(!s.contains("Mount Folder:"));
    assert!(!s.contains("Device:"));
    // SAFETY: NULL is allowed
    assert!(unsafe { preview_summary_disk(null()) }.is_null());
}

fn remote_disk() {
    let mut d = Disk {
        target: b"/mnt/data".to_vec(),
        name: b"data".to_vec(),
        source: b"/dev/sdb1".to_vec(),
        fstype: b"xfs".to_vec(),
        size: 2000000000,
        avail: 1000000000,
        kind: DISK_VOLUME_FIXED,
    };
    // SAFETY: a C string and a disk
    let s = text(unsafe { preview_summary_remote_disk(c"box".as_ptr(), &d) }).unwrap();
    assert!(s.contains("Disk: data\n"));
    assert!(s.contains("box"));
    assert!(s.contains("xfs"));
    assert_eq!(column_of(&s, "Mount Folder:", "/mnt/data"), column_of(&s, "Device:", "/dev/sdb1"));
    assert!(s.contains("Free:"));
    d.size = 0;
    // SAFETY: NULL and a disk
    let s = text(unsafe { preview_summary_remote_disk(null(), &d) }).unwrap();
    assert!(!s.contains("Free:"));
    assert!(!s.contains("Machine:"));
    // SAFETY: NULL is allowed
    assert!(unsafe { preview_summary_remote_disk(c"box".as_ptr(), null()) }.is_null());
}

fn wsl() {
    let mut d = WslDistro { name: leak("Ubuntu"), version: 2, is_default: 1, running: 1 };
    // SAFETY: a distribution
    let s = text(unsafe { preview_summary_wsl(&d) }).unwrap();
    assert!(s.contains("WSL Distribution: Ubuntu\n"));
    assert!(s.contains("Running"));
    assert!(s.contains("WSL 2"));
    assert!(s.contains("\\\\wsl.localhost\\Ubuntu\\"));
    assert_eq!(column_of(&s, "Status:", "Running"), column_of(&s, "Version:", "WSL 2"));
    d.version = 0;
    d.running = 0;
    // SAFETY: as above
    let s = text(unsafe { preview_summary_wsl(&d) }).unwrap();
    assert!(!s.contains("Version:"));
    assert!(s.contains("Stopped"));
    // SAFETY: NULL is allowed
    assert!(unsafe { preview_summary_wsl(null()) }.is_null());
}

fn container() {
    let mut c = Container {
        id: c"0123456789ab".into(),
        name: c"web".into(),
        image: c"nginx:1.27".into(),
        state: c"running".into(),
        status: c"Up 3 hours".into(),
        created: c"2024-05-03 09:00:00".into(),
        ports: c"0.0.0.0:8080->80/tcp".into(),
        running: true,
    };
    // SAFETY: C strings and a container
    let s = text(unsafe { preview_summary_container_info(c"Docker".as_ptr(), c"box".as_ptr(), &c) }).unwrap();
    assert!(s.contains("Container: web\n"));
    assert!(s.contains("nginx:1.27"));
    assert!(s.contains("0.0.0.0:8080->80/tcp"));
    assert!(s.contains("Docker"));
    assert_eq!(column_of(&s, "Image:", "nginx"), column_of(&s, "Status:", "Up 3"));
    c.ports = c"".into();
    // SAFETY: NULLs and a container
    let s = text(unsafe { preview_summary_container_info(null(), null(), &c) }).unwrap();
    assert!(!s.contains("Ports:"));
    assert!(!s.contains("Machine:"));
    // SAFETY: NULL is allowed
    assert!(unsafe { preview_summary_container_info(c"Docker".as_ptr(), null(), null()) }.is_null());
}

fn notebook() {
    let root = new_root();
    let nb = add_row(root, "notebook", "General", "/notes/General", "2");
    let n = add_row(nb, "note", "short", "/notes/General/short.txt", "");
    add_row(nb, "note", "a much longer note title", "/notes/General/x.md", "<span foreground=\"#4ec9b0\" size=\"small\">md</span>");
    let s = summary_container(nb).unwrap();
    assert!(s.contains("Notebook: General\n"));
    assert!(s.contains("/notes/General"));
    assert!(s.contains("Plain Text"));
    assert!(s.contains("Markdown"));
    assert_eq!(column_of(&s, "• short", "Plain Text"), column_of(&s, "• a much longer", "Markdown"));

    // Other row types have no summary
    assert_eq!(summary_container(n), None);
    assert_eq!(summary_container(null_mut()), None);
    unref(root);
}

fn str_of(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a C string alive while compared
    unsafe { borrowed(p) }
}

fn container_lines(row: Row) -> *mut lookin::glib::GPtrArray {
    // SAFETY: a live row
    unsafe { preview_summary_container_lines(row.cast()) }
}

fn line_items(lines: *mut lookin::glib::GPtrArray) -> Vec<&'static PreviewSummaryLine> {
    // SAFETY: a GPtrArray of PreviewSummaryLine, read while it lives
    unsafe { ptr_array_items::<PreviewSummaryLine>(lines).iter().map(|&l| &*l).collect() }
}

fn unref_lines(lines: *mut lookin::glib::GPtrArray) {
    // SAFETY: the lines of preview_summary_container_lines()
    unsafe { glib::ffi::g_ptr_array_unref(lines.cast()) };
}

/// The typed lines summary_view draws: icons come from the rows
fn lines() {
    let root = new_root();
    let nb = add_row(root, "notebook", "General", "/notes/General", "");
    // SAFETY: live rows and C strings
    unsafe { explorer_row_set_glyph(nb, c"notebook".as_ptr()) };
    let n = add_row(nb, "note", "plan", "/notes/General/plan.md", "md");
    // SAFETY: as above
    unsafe { explorer_row_set_icon_name(n, c"plan.md".as_ptr()) };
    let lines = container_lines(nb);
    let items = line_items(lines);
    let title = items[0];
    assert_eq!(title.kind, PREVIEW_SUMMARY_TITLE);
    assert_eq!(str_of(title.glyph), Some("notebook"));
    let field = items[1];
    assert_eq!(field.kind, PREVIEW_SUMMARY_FIELD);
    assert_eq!(str_of(field.text), Some("Notes"));
    assert_eq!(str_of(field.detail), Some("1"));
    let mut seen_item = false;
    for (i, line) in items.iter().enumerate() {
        if line.kind == PREVIEW_SUMMARY_ITEM {
            assert_eq!(str_of(line.text), Some("plan"));
            assert_eq!(str_of(line.detail), Some("Markdown"));
            assert!(line.glyph.is_null());
            assert_eq!(str_of(line.file_icon), Some("plan.md"));
            // SAFETY: the live lines
            assert_eq!(unsafe { preview_summary_item_width(lines, i as u32) }, 4);
            seen_item = true;
        }
    }
    assert!(seen_item);
    unref_lines(lines);

    // An empty notebook has no Notes heading, only a note
    let empty = add_row(root, "notebook", "Empty", "/notes/Empty", "");
    let lines = container_lines(empty);
    for line in line_items(lines) {
        assert!(!(line.kind == PREVIEW_SUMMARY_HEADING && str_of(line.text) == Some("Notes")));
    }
    unref_lines(lines);
    assert!(container_lines(n).is_null());
    unref(root);
}

fn canvas() {
    let tmp = crate::support::tmp_dir("summary-XXXXXX").to_str().unwrap().to_owned();
    let dir = Path::new(&tmp).join("Board.canvas").to_str().unwrap().to_owned();
    let d = cstr(&dir);
    // SAFETY: C strings
    assert!(unsafe { canvas_doc_create(d.as_ptr(), c"Board".as_ptr(), null_mut()) } != 0);
    let root = new_root();
    let nb = add_row(root, "notebook", "General", &tmp, "");
    let note = add_row(nb, "note", "Board", &dir, "canvas");
    let s = summary_container(note).unwrap();
    assert!(s.contains("Canvas: Board\n"));
    assert!(s.contains("Text boxes:"));
    assert!(s.contains("# Board\n"));
    // SAFETY: the canvas made above, loaded, changed, saved and freed
    unsafe {
        let doc = canvas_doc_load(d.as_ptr(), null_mut());
        canvas_doc_add_image(doc, 10, 10, 100, 100, c"media/0001.png".as_ptr());
        canvas_doc_save(doc, d.as_ptr(), null_mut());
        canvas_doc_free(doc);
    }
    let s = summary_container(note).unwrap();
    assert!(s.contains("Pictures:"));
    assert!(s.contains("![](media/0001.png)"));
    // Its notebook lists it as a Canvas
    let s = summary_container(nb).unwrap();
    assert!(s.contains("Canvas"));
    // Not a Canvas directory
    let t = cstr(&tmp);
    // SAFETY: C strings
    assert!(unsafe { preview_summary_canvas(c"x".as_ptr(), t.as_ptr()) }.is_null());
    unref(root);
    let _ = std::fs::remove_file(Path::new(&dir).join(CANVAS_PAGE_FILE));
    let _ = std::fs::remove_dir(&dir);
    let _ = std::fs::remove_dir(&tmp);
}

fn bookmark_folder_and_trash() {
    let root = new_root();
    let folder = add_row(root, "bm_folder", "Work", "", "2");
    add_row(folder, "bookmark", "Sources", "/home/me/src", "");
    let sub = add_row(folder, "bm_folder", "Docs", "", "1");
    add_row(sub, "bookmark", "Manual", "/home/me/doc", "");
    let s = summary_container(folder).unwrap();
    assert!(s.contains("Bookmark Folder: Work\n"));
    assert!(s.contains("/home/me/src"));
    assert!(s.contains("Docs/"));
    assert!(s.contains("folder, 1 item\n"));
    assert!(!s.contains("Manual")); // only direct children

    // Placeholder rows are not items
    let empty = add_row(root, "bm_folder", "Empty", "", "");
    add_row(empty, "-", "", "/", "");
    let outer = add_row(root, "bm_folder", "Outer", "", "");
    let inner = add_row(outer, "bm_folder", "Inner", "", "");
    add_row(inner, "-", "", "", "");
    let s = summary_container(empty).unwrap();
    assert!(s.contains("\n(empty)\n"));
    let s = summary_container(outer).unwrap();
    assert!(s.contains("folder, 0 items\n"));

    let trash = add_row(root, "trash", "Trash", "/notes/.trash", "");
    add_row(trash, "trash_note", "old idea", "/notes/.trash/old.txt", "<span foreground=\"#6e7681\" size=\"small\">from R&amp;D</span>");
    let s = summary_container(trash).unwrap();
    assert!(s.contains("Trash\n"));
    assert!(s.contains("old idea   from R&D")); // markup decoded
    unref(root);
}

fn dup(s: &str) -> *mut c_char {
    let c = cstr(s);
    // SAFETY: a g_malloc'd copy, freed by saved_deep_search_clear()
    unsafe { glib::ffi::g_strdup(c.as_ptr()) }
}

fn saved_search() {
    let mut s = MaybeUninit::<SavedDeepSearch>::uninit();
    // SAFETY: saved_deep_search_init() fills every field
    let mut s = unsafe {
        saved_deep_search_init(s.as_mut_ptr());
        s.assume_init()
    };
    s.use_current_folder = 1;
    s.name = dup("*.c");
    s.family = FILE_FAMILY_CODE;
    s.content = dup("TODO");
    s.content_opts.match_case = 1;
    s.content_opts.regex = 1;
    s.kind = DEEP_KIND_FILES;
    s.min_size = dup("10k");
    s.after = dup("7d");
    s.before = dup("today");
    s.exclude = dup("build/");
    s.depth = dup("3");
    s.hidden = 1;
    s.one_filesystem = 0;

    // SAFETY: a C string and a saved search
    let t = text(unsafe { preview_summary_search(c"Recent TODOs".as_ptr(), &s) }).unwrap();
    assert!(t.contains("Saved Search: Recent TODOs\n"));
    assert!(t.contains("Current folder"));
    assert!(t.contains("*.c"));
    assert!(t.contains("Text and code"));
    assert!(t.contains("TODO"));
    assert!(t.contains("Match case, Regular expression"));
    assert!(t.contains("from 10k"));
    assert!(t.contains("7d to today"));
    assert!(t.contains("build/"));
    assert!(t.contains("Hidden entries:"));
    assert!(t.contains("Run this search in Deep Search"));
    // SAFETY: the search filled above
    unsafe { saved_deep_search_clear(&mut s) };
    // SAFETY: NULL is allowed
    assert!(unsafe { preview_summary_search(c"x".as_ptr(), null()) }.is_null());

    // Bookmark folder lists a saved search as "Saved search", not its raw URI
    let root = new_root();
    let folder = add_row(root, "bm_folder", "Searches", "", "1");
    add_row(folder, "bookmark", "Large files", "lookinfiles-search://0123abcd", "");
    let t = summary_container(folder).unwrap();
    assert!(t.contains("Large files"));
    assert!(t.contains("Saved search"));
    assert!(!t.contains("lookinfiles-search://"));
    unref(root);
}
