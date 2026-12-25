//! disk_usage_stats, on a folder written and read here: the note before a
//! scan; the sections in order (overview, kinds, sizes, ages, extensions,
//! largest files, the unreadable entries); the overview's facts; a largest
//! file revealed by its path, an age, an extension and a size group
//! searched below the folder (not "(none)", nothing without a search
//! handler); the room of a work tree (its top as shown, a mode button per
//! tally, no row for an empty untracked tally, the largest ignored
//! entries); a tree read with a git filter (what it counted, the way back,
//! the groups not searchable); a call on another widget. Needs a display:
//! skipped without one.

use crate::support::display::no_display;
use crate::support::gui::{all_of, ancestor, controller, find_label, key_to, label_text, next, nth, tooltip, window};
use crate::support::utf8::AsUtf8;
use crate::support::{cstr, setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::app_types::DeepSearchRequest;
use lookin::core::disk_scan::{DiskScan, DiskTally};
use lookin::core::disk_stats::{disk_age_criteria, disk_size_criteria};
use lookin::diskuse::disk_usage_stats::*;
use lookin::git::git_filter::FilterMode;
use lookin::git::git_space::{GitSpace, GitSpaceEntry};
use std::cell::RefCell;
use std::ffi::CStr;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "disk_usage_stats",
    display: true,
    cases: &[("scan", scan), ("git", git)],
    init: Some(init),
    ..Suite::BASE
};

// DiskAge, DiskSizeGroup (disk_scan.rs)
const DISK_AGE_DAY: i32 = 0;
const DISK_SIZE_EMPTY: i32 = 0;
const DISK_SIZE_1M: i32 = 5;
// GitFilterMode (git_filter.rs)

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    setenv("LANGUAGE", "C");
}

fn calls() -> String {
    CALLS.with(|c| c.borrow().clone())
}

fn clear_calls() {
    CALLS.with(|c| c.borrow_mut().clear());
}

fn call(s: String) {
    CALLS.with(|c| c.borrow_mut().push_str(&s));
}

fn on_search(r: DeepSearchRequest) {
    fn t<T: AsUtf8>(s: &Option<T>) -> &str {
        s.as_ref().and_then(AsUtf8::as_utf8).unwrap_or("-")
    }
    call(format!(
        "[search {} ext {} min {} max {} after {} before {}]",
        t(&r.folder),
        t(&r.extensions),
        t(&r.min_size),
        t(&r.max_size),
        t(&r.after),
        t(&r.before)
    ));
}

/// The panel (floating, as from C), its clicks logged
fn stats_new(searchable: bool) -> Widget {
    disk_usage_stats_new(
        Some(Rc::new(|path: &CStr| call(format!("[reveal {}]", path.to_str().unwrap())))),
        Some(Rc::new(|mode: FilterMode| call(format!("[filter {}]", mode as i32)))),
        if searchable { Some(Rc::new(on_search)) } else { None },
    )
}

/// Every label under w with css (None: any), in order, "|" between
fn labels(w: &Widget, css: Option<&str>) -> String {
    let shown = all_of::<gtk4::Label>(w).into_iter().filter(|l| css.is_none_or(|c| l.has_css_class(c)));
    shown.map(|l| format!("{}|", l.text())).collect()
}

#[track_caller]
fn assert_labels(w: &Widget, css: Option<&str>, want: &str) {
    assert_eq!(labels(w, css), want);
}

fn has_label(w: &Widget, t: &str) -> bool {
    format!("|{}", labels(w, None)).contains(&format!("|{t}|"))
}

/// The label just after the label named name (a fact's value)
fn fact(stats: &Widget, name: &str) -> String {
    label_text(next(find_label(stats, name).unwrap()))
}

/// The button whose label is t
fn button(stats: &Widget, t: &str) -> Option<gtk4::Button> {
    ancestor(find_label(stats, t)?)
}

fn click(stats: &Widget, t: &str) {
    button(stats, t).expect("a button").emit_clicked();
}

fn write_file(dir: &Path, name: &str, size: usize) {
    assert!(std::fs::write(dir.join(name), vec![0u8; size]).is_ok());
}

/// root: a.c (3000), b.c (100), img.png (50000), README (10), e.txt (0),
/// sub/x.mp4 (200000), locked/ unreadable (not as root)
fn folder_new() -> (PathBuf, bool) {
    let root = tmp_dir("test_du_stats_XXXXXX");
    write_file(&root, "a.c", 3000);
    write_file(&root, "b.c", 100);
    write_file(&root, "img.png", 50000);
    write_file(&root, "README", 10);
    write_file(&root, "e.txt", 0);
    let sub = root.join("sub");
    let _ = std::fs::create_dir(&sub);
    write_file(&sub, "x.mp4", 200000);
    let locked = !nix::unistd::getuid().is_root();
    if locked {
        let l = root.join("locked");
        let _ = std::fs::create_dir(&l);
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&l, std::fs::Permissions::from_mode(0o0));
    }
    (root, locked)
}

fn folder_free(root: &Path) {
    let cmd = format!("chmod -R u+rwx '{0}' && rm -rf '{0}'", root.display());
    let status = std::process::Command::new("/bin/sh").arg("-c").arg(cmd).status();
    assert!(status.is_ok_and(|s| s.success()));
}

fn format_size(n: u64) -> String {
    glib::format_size(n).into()
}

fn show(stats: &Widget, scan: Option<&DiskScan>, git: Option<&GitSpace>, mode: FilterMode) {
    disk_usage_stats_show(stats, scan, git, mode);
}

fn new_scan(root: &Path) -> DiskScan {
    let mut scan = DiskScan::new(root.to_str().unwrap().as_bytes(), true);
    scan.run(None);
    scan
}

/// The criteria of f as two strings (None: no criterion)
fn criteria(f: fn(i32) -> (Option<String>, Option<String>), v: i32) -> (Option<String>, Option<String>) {
    f(v)
}

fn scan() {
    if no_display() {
        return;
    }
    clear_calls();
    let (root, locked) = folder_new();
    let r = root.display().to_string();
    let scan = new_scan(&root);

    let stats = &stats_new(true);
    let win = window(stats);
    assert_labels(stats, None, "The statistics come once the folder is read|");
    show(stats, Some(&scan), None, FilterMode::None);
    assert_labels(
        stats,
        Some("du-section"),
        if locked {
            "Overview|By Kind|By Size|By Last Change|By Extension|Largest Files|Unreadable (1 entry)|"
        } else {
            "Overview|By Kind|By Size|By Last Change|By Extension|Largest Files|"
        },
    );
    assert_eq!(fact(stats, "Files"), "6");
    assert_eq!(fact(stats, "Folders"), if locked { "2" } else { "1" });
    assert_eq!(fact(stats, "Empty files"), "1");
    assert_eq!(fact(stats, "Size"), format_size(253110).as_str());
    assert_eq!(fact(stats, "Average file"), format_size(253110 / 6).as_str());
    assert!(!has_label(stats, "Symbolic links"));
    assert!(fact(stats, "Deepest folder").starts_with("1 level: "));

    // The largest file: its path below the folder, revealed in full
    let largest = &&button(stats, "sub/x.mp4").unwrap();
    let tip = format!("Show in Explorer: {r}/sub/x.mp4");
    assert_eq!(tooltip(largest).as_deref(), Some(tip.as_str()));
    largest.emit_clicked();
    assert_eq!(calls(), format!("[reveal {r}/sub/x.mp4]"));
    clear_calls();

    // An extension, an age, a size group: searched below the folder
    click(stats, ".c");
    assert_eq!(
        tooltip(button(stats, ".c").unwrap()).as_deref(),
        Some(".c\nList These Files in Deep Search (Click / Enter)")
    );
    assert!(button(stats, "(none)").is_none());
    assert!(has_label(stats, "(none)"));
    click(stats, "Less than a day");
    assert!(button(stats, "Over 3 years").is_none()); // no file
    let (after, before) = criteria(disk_age_criteria, DISK_AGE_DAY);
    let want = format!(
        "[search {r} ext c min - max - after - before -][search {r} ext - min - max - after {} before {}]",
        after.as_deref().unwrap_or("-"),
        before.as_deref().unwrap_or("-")
    );
    assert_eq!(calls(), want);
    clear_calls();
    // The size histogram: Enter on the empty files' group, then on an
    // empty group (1 to 10 MB): nothing
    let chart = &nth::<gtk4::DrawingArea>(stats, 0);
    assert!(chart.is_focusable());
    let keys = controller(chart);
    key_to(&keys, gdk::GDK_KEY_Home, 0);
    key_to(&keys, gdk::GDK_KEY_Return, 0);
    for _ in 0..DISK_SIZE_1M {
        key_to(&keys, gdk::GDK_KEY_Right, 0);
    }
    key_to(&keys, gdk::GDK_KEY_Return, 0);
    let (min, max) = criteria(disk_size_criteria, DISK_SIZE_EMPTY);
    let want = format!(
        "[search {r} ext - min {} max {} after - before -]",
        min.as_deref().unwrap_or("-"),
        max.as_deref().unwrap_or("-")
    );
    assert_eq!(calls(), want);
    clear_calls();

    // Without a search handler: no group to click
    let plain = &stats_new(false);
    show(plain, Some(&scan), None, FilterMode::None);
    assert!(button(plain, ".c").is_none());
    assert!(button(plain, "Less than a day").is_none());
    assert!(button(plain, "sub/x.mp4").is_some());

    // Back to the note
    show(stats, None, None, FilterMode::None);
    assert_labels(stats, None, "The statistics come once the folder is read|");
    // A call on another widget
    let label = &gtk4::Label::new(Some("x")).upcast::<Widget>();
    show(label, Some(&scan), None, FilterMode::None);
    assert_eq!(label_text(label), "x");
    win.destroy();
    folder_free(&root);
    clear_calls();
}

fn git() {
    if no_display() {
        return;
    }
    clear_calls();
    let (root, _locked) = folder_new();
    let r = root.display().to_string();
    let scan = new_scan(&root);
    let stats = &stats_new(true);
    let win = window(stats);

    let mut git = GitSpace {
        top: cstr("/repo"),
        top_shown: Some(cstr("machine:/repo")),
        inside: true,
        tracked: DiskTally { size: 3100, count: 2 },
        untracked: DiskTally { size: 0, count: 0 },
        ignored: DiskTally { size: 200000, count: 1 },
        history: DiskTally { size: 5000, count: 9 },
        nested: DiskTally { size: 0, count: 0 },
        ignored_top: vec![GitSpaceEntry { path: cstr(&format!("{r}/sub")), size: 200000, count: 1, dir: true }],
        tracked_top: Vec::new(),
    };
    show(stats, Some(&scan), Some(&git), FilterMode::None);
    let sections = labels(stats, Some("du-section"));
    assert!(sections.starts_with("Overview|Git Repository|By Kind|"));
    assert!(sections.contains("|Largest Files|Largest Ignored Entries|"));
    assert!(!sections.contains("Largest Tracked Files"));
    assert_eq!(fact(stats, "Repository"), "machine:/repo");
    assert!(button(stats, "Untracked").is_none());
    assert!(has_label(stats, "History (.git)"));
    assert!(button(stats, "History (.git)").is_none());
    assert!(!has_label(stats, "Submodules, nested repositories"));
    assert_eq!(
        tooltip(button(stats, "Tracked").unwrap()).as_deref(),
        Some("Count Only the Repository Files (Tracked and Untracked)")
    );
    assert_eq!(tooltip(button(stats, "Ignored").unwrap()).as_deref(), Some("Count Only the Ignored Files"));
    click(stats, "Tracked");
    click(stats, "Ignored");
    click(stats, "sub");
    assert_eq!(calls(), format!("[filter 1][filter 2][reveal {r}/sub]"));
    clear_calls();
    // Untracked files: a row; outside the tree: no top
    git.untracked = DiskTally { size: 0, count: 4 };
    git.inside = false;
    show(stats, Some(&scan), Some(&git), FilterMode::None);
    assert!(button(stats, "Untracked").is_some());
    assert!(find_label(stats, "Repository").is_none());
    // No top as shown: the top
    git.inside = true;
    git.top_shown = None;
    show(stats, Some(&scan), Some(&git), FilterMode::None);
    assert_eq!(fact(stats, "Repository"), "/repo");

    // A tree read with a filter: its groups cannot be searched
    show(stats, Some(&scan), None, FilterMode::Repo);
    assert_eq!(fact(stats, "Counted"), "The repository files (tracked and untracked)");
    assert!(button(stats, ".c").is_none());
    assert!(button(stats, "Less than a day").is_none());
    assert!(!nth::<gtk4::DrawingArea>(stats, 0).is_focusable());
    click(stats, "Count All Files");
    assert_eq!(tooltip(button(stats, "Count All Files").unwrap()).as_deref(), Some("Count All Files Again"));
    show(stats, Some(&scan), None, FilterMode::Ignored);
    assert_eq!(fact(stats, "Counted"), "The ignored files");
    assert_eq!(calls(), "[filter 0]");
    win.destroy();
    folder_free(&root);
    clear_calls();
}
