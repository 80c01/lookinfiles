//! preview_summary: summaries of remote machines, notebooks, bookmark
//! folders and the notes trash, and their column alignment.

use crate::support::{cstr, Suite};
use lookin::canvas::canvas_doc::{canvas_doc_create, CanvasDoc};
use lookin::core::containers::Container;
use lookin::core::disk_volumes::DiskVolume;
use lookin::core::file_types::FileFamily;
use lookin::core::remote_disks::Disk;
use lookin::core::wsl_distros::Distro;
use lookin::explorer::explorer_row::RowObj;
use lookin::explorer::remote_store::RemoteMachine;
use lookin::preview::preview_summary::SummaryLine;
use lookin::preview::preview_summary::*;
use lookin::search::deep_search_store::SavedDeepSearch;
use std::ffi::{c_int, c_long};
use std::path::Path;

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
/// FileFamily::Code (core/file_types.rs)
use lookin::search::deep_query::DEEP_KIND_FILES;

/// CANVAS_PAGE_FILE (canvas/canvas_doc.rs)
const CANVAS_PAGE_FILE: &str = "page.xml";

fn text(t: Option<Vec<u8>>) -> Option<String> {
    t.map(|t| String::from_utf8(t).unwrap())
}

/// Append a row with a badge; containers can have children
fn add_row(parent: &RowObj, type_: &'static str, name: &str, path: &str, badge: &str) -> RowObj {
    let container = type_ == "notebook" || type_ == "bm_folder" || type_ == "trash";
    let row = if container {
        parent.append_container(type_, name, name, path)
    } else {
        parent.append(type_, name, name, path)
    };
    let row = row.expect("a container");
    row.set_badge(badge);
    row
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

fn summary_container(row: &RowObj) -> Option<String> {
    text(preview_summary_container(row))
}

fn remote() {
    let mut rm = RemoteMachine::new();
    rm.set_name(Some(b"web"));
    rm.set_host(Some(b"web.example.com"));
    rm.set_user(Some(b""));
    rm.port = 2222;
    rm.set_remote_path(Some(b"/srv"));
    rm.set_identity_file(Some(b""));
    rm.from_ssh_config = true;
    let s = text(preview_summary_remote(Some(&rm))).unwrap();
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
    assert!(preview_summary_remote(None).is_none());
}

fn summary_local(host: &str, user: Option<&str>, home: Option<&str>, system: Option<&str>, current: bool) -> String {
    fn b(s: Option<&str>) -> Option<&[u8]> {
        s.map(str::as_bytes)
    }
    text(Some(preview_summary_local(Some(host.as_bytes()), b(user), b(home), b(system), current))).unwrap()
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
    let s = text(preview_summary_disk(Some(&v))).unwrap();
    assert!(s.contains("Disk: USB KEY\n"));
    assert!(s.contains("Removable disk"));
    assert_eq!(column_of(&s, "Device:", "/dev/sdb1"), column_of(&s, "Kind:", "Removable"));
    v.path = None;
    v.device = None;
    v.can_eject = false;
    let s = text(preview_summary_disk(Some(&v))).unwrap();
    assert!(s.contains("Not mounted"));
    assert!(!s.contains("Mount Folder:"));
    assert!(!s.contains("Device:"));
    assert!(preview_summary_disk(None).is_none());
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
    let s = text(preview_summary_remote_disk(Some(b"box"), Some(&d))).unwrap();
    assert!(s.contains("Disk: data\n"));
    assert!(s.contains("box"));
    assert!(s.contains("xfs"));
    assert_eq!(column_of(&s, "Mount Folder:", "/mnt/data"), column_of(&s, "Device:", "/dev/sdb1"));
    assert!(s.contains("Free:"));
    d.size = 0;
    let s = text(preview_summary_remote_disk(None, Some(&d))).unwrap();
    assert!(!s.contains("Free:"));
    assert!(!s.contains("Machine:"));
    assert!(preview_summary_remote_disk(Some(b"box"), None).is_none());
}

fn wsl() {
    let mut d = Distro { name: b"Ubuntu".to_vec(), version: 2, is_default: true, running: true };
    let s = text(preview_summary_wsl(Some(&d))).unwrap();
    assert!(s.contains("WSL Distribution: Ubuntu\n"));
    assert!(s.contains("Running"));
    assert!(s.contains("WSL 2"));
    assert!(s.contains("\\\\wsl.localhost\\Ubuntu\\"));
    assert_eq!(column_of(&s, "Status:", "Running"), column_of(&s, "Version:", "WSL 2"));
    d.version = 0;
    d.running = false;
    let s = text(preview_summary_wsl(Some(&d))).unwrap();
    assert!(!s.contains("Version:"));
    assert!(s.contains("Stopped"));
    assert!(preview_summary_wsl(None).is_none());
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
    let s = text(preview_summary_container_info(Some(b"Docker"), Some(b"box"), Some(&c))).unwrap();
    assert!(s.contains("Container: web\n"));
    assert!(s.contains("nginx:1.27"));
    assert!(s.contains("0.0.0.0:8080->80/tcp"));
    assert!(s.contains("Docker"));
    assert_eq!(column_of(&s, "Image:", "nginx"), column_of(&s, "Status:", "Up 3"));
    c.ports = c"".into();
    let s = text(preview_summary_container_info(None, None, Some(&c))).unwrap();
    assert!(!s.contains("Ports:"));
    assert!(!s.contains("Machine:"));
    assert!(preview_summary_container_info(Some(b"Docker"), None, None).is_none());
}

fn notebook() {
    let root = RowObj::new_root();
    let nb = add_row(&root, "notebook", "General", "/notes/General", "2");
    let n = add_row(&nb, "note", "short", "/notes/General/short.txt", "");
    add_row(
        &nb,
        "note",
        "a much longer note title",
        "/notes/General/x.md",
        "<span foreground=\"#4ec9b0\" size=\"small\">md</span>",
    );
    let s = summary_container(&nb).unwrap();
    assert!(s.contains("Notebook: General\n"));
    assert!(s.contains("/notes/General"));
    assert!(s.contains("Plain Text"));
    assert!(s.contains("Markdown"));
    assert_eq!(column_of(&s, "• short", "Plain Text"), column_of(&s, "• a much longer", "Markdown"));

    // Other row types have no summary
    assert_eq!(summary_container(&n), None);
}

fn str_of(p: Option<&[u8]>) -> Option<&str> {
    p.map(|p| std::str::from_utf8(p).unwrap())
}

fn cstr_of(p: &Option<std::ffi::CString>) -> Option<&str> {
    p.as_ref().map(|p| p.to_str().unwrap())
}

/// The typed lines summary_view draws: icons come from the rows
fn lines() {
    let root = RowObj::new_root();
    let nb = add_row(&root, "notebook", "General", "/notes/General", "");
    nb.set_glyph("notebook");
    let n = add_row(&nb, "note", "plan", "/notes/General/plan.md", "md");
    n.set_icon_name("plan.md");
    let lines = preview_summary_container_lines(&nb).unwrap();
    let items = &lines;
    let title = &items[0];
    assert_eq!(title.kind, SummaryLine::Title);
    assert_eq!(cstr_of(&title.glyph), Some("notebook"));
    let field = &items[1];
    assert_eq!(field.kind, SummaryLine::Field);
    assert_eq!(str_of(Some(&field.text)), Some("Notes"));
    assert_eq!(str_of(field.detail.as_deref()), Some("1"));
    let mut seen_item = false;
    for (i, line) in items.iter().enumerate() {
        if line.kind == SummaryLine::Item {
            assert_eq!(str_of(Some(&line.text)), Some("plan"));
            assert_eq!(str_of(line.detail.as_deref()), Some("Markdown"));
            assert!(line.glyph.is_none());
            assert_eq!(cstr_of(&line.file_icon), Some("plan.md"));
            assert_eq!(preview_summary_item_width(&lines, i), 4);
            seen_item = true;
        }
    }
    assert!(seen_item);

    // An empty notebook has no Notes heading, only a note
    let empty = add_row(&root, "notebook", "Empty", "/notes/Empty", "");
    for line in preview_summary_container_lines(&empty).unwrap() {
        assert!(!(line.kind == SummaryLine::Heading && str_of(Some(&line.text)) == Some("Notes")));
    }
    assert!(preview_summary_container_lines(&n).is_none());
}

fn canvas() {
    let tmp = crate::support::tmp_dir("summary-XXXXXX").to_str().unwrap().to_owned();
    let dir = Path::new(&tmp).join("Board.canvas").to_str().unwrap().to_owned();
    assert!(canvas_doc_create(Path::new(&dir), Some("Board")).is_ok());
    let root = RowObj::new_root();
    let nb = add_row(&root, "notebook", "General", &tmp, "");
    let note = add_row(&nb, "note", "Board", &dir, "canvas");
    let s = summary_container(&note).unwrap();
    assert!(s.contains("Canvas: Board\n"));
    assert!(s.contains("Text boxes:"));
    assert!(s.contains("# Board\n"));
    let mut doc = CanvasDoc::load(Path::new(&dir)).unwrap();
    doc.add_image(10, 10, 100, 100, "media/0001.png");
    doc.save(Path::new(&dir)).unwrap();
    let s = summary_container(&note).unwrap();
    assert!(s.contains("Pictures:"));
    assert!(s.contains("![](media/0001.png)"));
    // Its notebook lists it as a Canvas
    let s = summary_container(&nb).unwrap();
    assert!(s.contains("Canvas"));
    // Not a Canvas directory
    assert!(preview_summary_canvas(Some(b"x"), Some(tmp.as_bytes())).is_none());
    let _ = std::fs::remove_file(Path::new(&dir).join(CANVAS_PAGE_FILE));
    let _ = std::fs::remove_dir(&dir);
    let _ = std::fs::remove_dir(&tmp);
}

fn bookmark_folder_and_trash() {
    let root = RowObj::new_root();
    let folder = add_row(&root, "bm_folder", "Work", "", "2");
    add_row(&folder, "bookmark", "Sources", "/home/me/src", "");
    let sub = add_row(&folder, "bm_folder", "Docs", "", "1");
    add_row(&sub, "bookmark", "Manual", "/home/me/doc", "");
    let s = summary_container(&folder).unwrap();
    assert!(s.contains("Bookmark Folder: Work\n"));
    assert!(s.contains("/home/me/src"));
    assert!(s.contains("Docs/"));
    assert!(s.contains("folder, 1 item\n"));
    assert!(!s.contains("Manual")); // only direct children

    // Placeholder rows are not items
    let empty = add_row(&root, "bm_folder", "Empty", "", "");
    add_row(&empty, "-", "", "/", "");
    let outer = add_row(&root, "bm_folder", "Outer", "", "");
    let inner = add_row(&outer, "bm_folder", "Inner", "", "");
    add_row(&inner, "-", "", "", "");
    let s = summary_container(&empty).unwrap();
    assert!(s.contains("\n(empty)\n"));
    let s = summary_container(&outer).unwrap();
    assert!(s.contains("folder, 0 items\n"));

    let trash = add_row(&root, "trash", "Trash", "/notes/.trash", "");
    add_row(
        &trash,
        "trash_note",
        "old idea",
        "/notes/.trash/old.txt",
        "<span foreground=\"#6e7681\" size=\"small\">from R&amp;D</span>",
    );
    let s = summary_container(&trash).unwrap();
    assert!(s.contains("Trash\n"));
    assert!(s.contains("old idea   from R&D")); // markup decoded
}

fn dup(s: &str) -> Option<std::ffi::CString> {
    Some(cstr(s))
}

fn saved_search() {
    let mut s = SavedDeepSearch::default();
    s.use_current_folder = true;
    s.name = dup("*.c");
    s.family = Some(FileFamily::Code);
    s.content = dup("TODO");
    s.content_opts.match_case = true;
    s.content_opts.regex = true;
    s.kind = DEEP_KIND_FILES;
    s.min_size = dup("10k");
    s.after = dup("7d");
    s.before = dup("today");
    s.exclude = dup("build/");
    s.depth = dup("3");
    s.hidden = true;
    s.one_filesystem = false;

    let t = text(preview_summary_search(Some(b"Recent TODOs"), Some(&s))).unwrap();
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
    assert!(preview_summary_search(Some(b"x"), None).is_none());

    // Bookmark folder lists a saved search as "Saved search", not its raw URI
    let root = RowObj::new_root();
    let folder = add_row(&root, "bm_folder", "Searches", "", "1");
    add_row(&folder, "bookmark", "Large files", "lookinfiles-search://0123abcd", "");
    let t = summary_container(&folder).unwrap();
    assert!(t.contains("Large files"));
    assert!(t.contains("Saved search"));
    assert!(!t.contains("lookinfiles-search://"));
}
