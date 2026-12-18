//! disk_usage_stats, on a folder written and read here: the note before a
//! scan; the sections in order (overview, kinds, sizes, ages, extensions,
//! largest files, the unreadable entries); the overview's facts; a largest
//! file revealed by its path, an age, an extension and a size group
//! searched below the folder (not "(none)", nothing without a search
//! handler); the room of a work tree (its top as shown, a mode button per
//! tally, no row for an empty untracked tally, the largest ignored
//! entries); a tree read with a git filter (what it counted, the way back,
//! the groups not searchable); calls on NULL and on another widget. Needs a
//! display: skipped without one.

use crate::support::display::{self, no_display};
use crate::support::{borrowed, cstr, owned, setenv, tmp_dir, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkEventController, GtkWidget};
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::disk_scan::{disk_scan_free, disk_scan_new, disk_scan_run, DiskTally};
use lookin::core::disk_stats::{disk_age_criteria, disk_size_criteria};
use lookin::diskuse::disk_usage_charts::DeepSearchRequest;
use lookin::diskuse::disk_usage_stats::*;
use lookin::git::git_space::{GitSpace, GitSpaceEntry};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "disk_usage_stats",
    display: true,
    cases: &[("scan", scan), ("git", git)],
    init: Some(init),
    ..Suite::BASE
};

// DiskAge, DiskSizeGroup (disk_scan.h)
const DISK_AGE_DAY: c_int = 0;
const DISK_SIZE_EMPTY: c_int = 0;
const DISK_SIZE_1M: c_int = 5;
// GitFilterMode (git_filter.h)
const GIT_FILTER_NONE: c_int = 0;
const GIT_FILTER_REPO: c_int = 1;
const GIT_FILTER_IGNORED: c_int = 2;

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

fn text(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a C string living while the case checks it
    unsafe { borrowed(p) }
}

unsafe extern "C" fn on_reveal(_data: *mut c_void, path: *const c_char) {
    CALLS.with(|c| c.borrow_mut().push_str(&format!("[reveal {}]", text(path).unwrap())));
}

unsafe extern "C" fn on_filter(_data: *mut c_void, mode: c_int) {
    CALLS.with(|c| c.borrow_mut().push_str(&format!("[filter {mode}]")));
}

unsafe extern "C" fn on_search(_data: *mut c_void, r: *mut DeepSearchRequest) {
    // SAFETY: the request given
    let r = unsafe { &*r };
    let s = format!(
        "[search {} ext {} min {} max {} after {} before {}]",
        text(r.folder).unwrap(),
        text(r.extensions).unwrap_or("-"),
        text(r.min_size).unwrap_or("-"),
        text(r.max_size).unwrap_or("-"),
        text(r.after).unwrap_or("-"),
        text(r.before).unwrap_or("-")
    );
    CALLS.with(|c| c.borrow_mut().push_str(&s));
}

fn is_a(w: *mut GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: a live widget
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn children(w: *mut GtkWidget) -> Vec<*mut GtkWidget> {
    let mut out = Vec::new();
    // SAFETY: the children of a live widget
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            out.push(c);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    out
}

/// Every label under w with css (None: any), in order, "|" between
fn labels_rec(w: *mut GtkWidget, css: Option<&std::ffi::CStr>, out: &mut String) {
    // SAFETY: GTK types; a live label
    unsafe {
        if is_a(w, g::gtk_label_get_type()) && css.is_none_or(|c| g::gtk_widget_has_css_class(w, c.as_ptr()) != 0) {
            out.push_str(&format!("{}|", text(g::gtk_label_get_text(w.cast())).unwrap()));
        }
    }
    for c in children(w) {
        labels_rec(c, css, out);
    }
}

fn labels(w: *mut GtkWidget, css: Option<&std::ffi::CStr>) -> String {
    let mut out = String::new();
    labels_rec(w, css, &mut out);
    out
}

#[track_caller]
fn assert_labels(w: *mut GtkWidget, css: Option<&std::ffi::CStr>, want: &str) {
    assert_eq!(labels(w, css), want);
}

fn has_label(w: *mut GtkWidget, t: &str) -> bool {
    format!("|{}", labels(w, None)).contains(&format!("|{t}|"))
}

/// The label whose text is t
fn find_label(w: *mut GtkWidget, t: &str) -> *mut GtkWidget {
    // SAFETY: GTK types; a live label
    if is_a(w, unsafe { g::gtk_label_get_type() }) && text(unsafe { g::gtk_label_get_text(w.cast()) }) == Some(t) {
        return w;
    }
    for c in children(w) {
        let found = find_label(c, t);
        if !found.is_null() {
            return found;
        }
    }
    null_mut()
}

/// The label just after the label named name (a fact's value)
fn fact(stats: *mut GtkWidget, name: &str) -> Option<&'static str> {
    let n = find_label(stats, name);
    assert!(!n.is_null());
    // SAFETY: the label after a live one
    unsafe { text(g::gtk_label_get_text(g::gtk_widget_get_next_sibling(n).cast())) }
}

/// The button whose label is t, NULL if none
fn button(stats: *mut GtkWidget, t: &str) -> *mut GtkWidget {
    let l = find_label(stats, t);
    // SAFETY: a live label
    if l.is_null() { null_mut() } else { unsafe { g::gtk_widget_get_ancestor(l, g::gtk_button_get_type()) } }
}

fn click(stats: *mut GtkWidget, t: &str) {
    let b = button(stats, t);
    assert!(!b.is_null());
    // SAFETY: a live button
    unsafe { gobject::g_signal_emit_by_name(b.cast(), c"clicked".as_ptr()) };
}

fn tooltip(w: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a live widget
    text(unsafe { g::gtk_widget_get_tooltip_text(w) })
}

fn first_area(w: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: GTK types
    if is_a(w, unsafe { g::gtk_drawing_area_get_type() }) {
        return w;
    }
    for c in children(w) {
        let found = first_area(c);
        if !found.is_null() {
            return found;
        }
    }
    null_mut()
}

fn keys_of(w: *mut GtkWidget) -> *mut GtkEventController {
    let mut found = null_mut();
    // SAFETY: the widget's controllers (kept by it)
    unsafe {
        let list = g::gtk_widget_observe_controllers(w);
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0 {
                found = c.cast();
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(list.cast());
    }
    found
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
    // SAFETY: no precondition
    let locked = unsafe { libc::getuid() } != 0;
    if locked {
        let l = root.join("locked");
        let _ = std::fs::create_dir(&l);
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&l, std::fs::Permissions::from_mode(0));
    }
    (root, locked)
}

fn folder_free(root: &Path) {
    let cmd = format!("chmod -R u+rwx '{0}' && rm -rf '{0}'", root.display());
    let status = std::process::Command::new("/bin/sh").arg("-c").arg(cmd).status();
    assert!(status.is_ok_and(|s| s.success()));
}

fn format_size(n: u64) -> String {
    // SAFETY: the text owned
    unsafe { owned(gffi::g_format_size(n)) }.unwrap()
}

fn show(stats: *mut GtkWidget, scan: *const lookin::core::disk_scan::DiskScan, git: *const GitSpace, mode: c_int) {
    // SAFETY: NULL or a live widget; NULL or a scan; NULL or a GitSpace
    unsafe { disk_usage_stats_show(stats, scan, git, mode) };
}

fn new_scan(root: &Path) -> *mut lookin::core::disk_scan::DiskScan {
    let r = cstr(root.to_str().unwrap());
    // SAFETY: a C string; the scan freed by the case
    unsafe {
        let scan = disk_scan_new(r.as_ptr(), 1);
        disk_scan_run(scan, null_mut());
        scan
    }
}

/// The criteria of f as two strings (None: no criterion)
fn criteria(f: unsafe extern "C" fn(c_int, *mut *mut c_char, *mut *mut c_char), v: c_int) -> (Option<String>, Option<String>) {
    let (mut a, mut b) = (null_mut(), null_mut());
    // SAFETY: out locations; the strings owned
    unsafe {
        f(v, &mut a, &mut b);
        (owned(a), owned(b))
    }
}

fn key(keys: *mut GtkEventController, keyval: c_int) {
    let mut handled: gffi::gboolean = 0;
    // SAFETY: a key controller; key-pressed (guint, guint, GdkModifierType)
    // returns a gboolean
    unsafe {
        gobject::g_signal_emit_by_name(keys.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, 0 as c_uint, &mut handled as *mut gffi::gboolean)
    };
}

fn scan() {
    if no_display() {
        return;
    }
    clear_calls();
    let (root, locked) = folder_new();
    let r = root.display().to_string();
    let scan = new_scan(&root);

    // SAFETY: GTK initialized
    let stats = unsafe { disk_usage_stats_new(Some(on_reveal), Some(on_filter), Some(on_search), null_mut()) };
    // SAFETY: a new widget
    let win = unsafe { display::window(stats) };
    assert_labels(stats, None, "The statistics come once the folder is read|");
    show(stats, scan, null(), GIT_FILTER_NONE);
    assert_labels(
        stats,
        Some(c"du-section"),
        if locked {
            "Overview|By Kind|By Size|By Last Change|By Extension|Largest Files|Unreadable (1 entry)|"
        } else {
            "Overview|By Kind|By Size|By Last Change|By Extension|Largest Files|"
        },
    );
    assert_eq!(fact(stats, "Files"), Some("6"));
    assert_eq!(fact(stats, "Folders"), Some(if locked { "2" } else { "1" }));
    assert_eq!(fact(stats, "Empty files"), Some("1"));
    assert_eq!(fact(stats, "Size"), Some(format_size(253110).as_str()));
    assert_eq!(fact(stats, "Average file"), Some(format_size(253110 / 6).as_str()));
    assert!(!has_label(stats, "Symbolic links"));
    assert!(fact(stats, "Deepest folder").unwrap().starts_with("1 level: "));

    // The largest file: its path below the folder, revealed in full
    let largest = button(stats, "sub/x.mp4");
    assert!(!largest.is_null());
    let tip = format!("Show in Explorer: {r}/sub/x.mp4");
    assert_eq!(tooltip(largest), Some(tip.as_str()));
    // SAFETY: a live button
    unsafe { gobject::g_signal_emit_by_name(largest.cast(), c"clicked".as_ptr()) };
    assert_eq!(calls(), format!("[reveal {r}/sub/x.mp4]"));
    clear_calls();

    // An extension, an age, a size group: searched below the folder
    click(stats, ".c");
    assert_eq!(tooltip(button(stats, ".c")), Some(".c\nList These Files in Deep Search (Click / Enter)"));
    assert!(button(stats, "(none)").is_null());
    assert!(has_label(stats, "(none)"));
    click(stats, "Less than a day");
    assert!(button(stats, "Over 3 years").is_null()); // no file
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
    let chart = first_area(stats);
    // SAFETY: a live widget
    assert!(unsafe { g::gtk_widget_get_focusable(chart) } != 0);
    let keys = keys_of(chart);
    key(keys, gdk::GDK_KEY_Home);
    key(keys, gdk::GDK_KEY_Return);
    for _ in 0..DISK_SIZE_1M {
        key(keys, gdk::GDK_KEY_Right);
    }
    key(keys, gdk::GDK_KEY_Return);
    let (min, max) = criteria(disk_size_criteria, DISK_SIZE_EMPTY);
    let want = format!(
        "[search {r} ext - min {} max {} after - before -]",
        min.as_deref().unwrap_or("-"),
        max.as_deref().unwrap_or("-")
    );
    assert_eq!(calls(), want);
    clear_calls();

    // Without a search handler: no group to click
    // SAFETY: GTK initialized; the widget released here
    unsafe {
        let plain = disk_usage_stats_new(Some(on_reveal), Some(on_filter), None, null_mut());
        gobject::g_object_ref_sink(plain.cast());
        show(plain, scan, null(), GIT_FILTER_NONE);
        assert!(button(plain, ".c").is_null());
        assert!(button(plain, "Less than a day").is_null());
        assert!(!button(plain, "sub/x.mp4").is_null());
        gobject::g_object_unref(plain.cast());
    }

    // Back to the note
    show(stats, null(), null(), GIT_FILTER_NONE);
    assert_labels(stats, None, "The statistics come once the folder is read|");
    // Calls on NULL and on another widget
    show(null_mut(), scan, null(), GIT_FILTER_NONE);
    // SAFETY: GTK initialized; the label released here; the window; the scan
    unsafe {
        let label: *mut GtkWidget = gobject::g_object_ref_sink(g::gtk_label_new(c"x".as_ptr()).cast()).cast();
        show(label, scan, null(), GIT_FILTER_NONE);
        assert_eq!(text(g::gtk_label_get_text(label.cast())), Some("x"));
        gobject::g_object_unref(label.cast());
        g::gtk_window_destroy(win.cast());
        disk_scan_free(scan);
    }
    folder_free(&root);
    clear_calls();
}

fn dup(s: &str) -> *mut c_char {
    let c = cstr(s);
    // SAFETY: a C string
    unsafe { gffi::g_strdup(c.as_ptr()) }
}

fn git() {
    if no_display() {
        return;
    }
    clear_calls();
    let (root, _locked) = folder_new();
    let r = root.display().to_string();
    let scan = new_scan(&root);
    // SAFETY: GTK initialized
    let stats = unsafe { disk_usage_stats_new(Some(on_reveal), Some(on_filter), Some(on_search), null_mut()) };
    // SAFETY: a new widget
    let win = unsafe { display::window(stats) };

    // SAFETY: GArrays of GitSpaceEntry, freed at the end
    let (ignored_top, tracked_top) = unsafe {
        let size = std::mem::size_of::<GitSpaceEntry>() as c_uint;
        (gffi::g_array_new(0, 1, size), gffi::g_array_new(0, 1, size))
    };
    let mut git = GitSpace {
        top: dup("/repo"),
        top_shown: dup("machine:/repo"),
        inside: 1,
        tracked: DiskTally { size: 3100, count: 2 },
        untracked: DiskTally { size: 0, count: 0 },
        ignored: DiskTally { size: 200000, count: 1 },
        history: DiskTally { size: 5000, count: 9 },
        nested: DiskTally { size: 0, count: 0 },
        ignored_top: ignored_top.cast(),
        tracked_top: tracked_top.cast(),
    };
    let e = GitSpaceEntry { path: dup(&format!("{r}/sub")), size: 200000, count: 1, dir: 1 };
    // SAFETY: an array of GitSpaceEntry
    unsafe { gffi::g_array_append_vals(ignored_top, (&e as *const GitSpaceEntry).cast(), 1) };
    show(stats, scan, &git, GIT_FILTER_NONE);
    let sections = labels(stats, Some(c"du-section"));
    assert!(sections.starts_with("Overview|Git Repository|By Kind|"));
    assert!(sections.contains("|Largest Files|Largest Ignored Entries|"));
    assert!(!sections.contains("Largest Tracked Files"));
    assert_eq!(fact(stats, "Repository"), Some("machine:/repo"));
    assert!(button(stats, "Untracked").is_null());
    assert!(has_label(stats, "History (.git)"));
    assert!(button(stats, "History (.git)").is_null());
    assert!(!has_label(stats, "Submodules, nested repositories"));
    assert_eq!(tooltip(button(stats, "Tracked")), Some("Count Only the Repository Files (Tracked and Untracked)"));
    assert_eq!(tooltip(button(stats, "Ignored")), Some("Count Only the Ignored Files"));
    click(stats, "Tracked");
    click(stats, "Ignored");
    click(stats, "sub");
    assert_eq!(calls(), format!("[filter 1][filter 2][reveal {r}/sub]"));
    clear_calls();
    // Untracked files: a row; outside the tree: no top
    git.untracked = DiskTally { size: 0, count: 4 };
    git.inside = 0;
    show(stats, scan, &git, GIT_FILTER_NONE);
    assert!(!button(stats, "Untracked").is_null());
    assert!(find_label(stats, "Repository").is_null());
    // No top as shown: the top
    git.inside = 1;
    // SAFETY: a GLib string
    unsafe { gffi::g_free(git.top_shown.cast()) };
    git.top_shown = null_mut();
    show(stats, scan, &git, GIT_FILTER_NONE);
    assert_eq!(fact(stats, "Repository"), Some("/repo"));

    // A tree read with a filter: its groups cannot be searched
    show(stats, scan, null(), GIT_FILTER_REPO);
    assert_eq!(fact(stats, "Counted"), Some("The repository files (tracked and untracked)"));
    assert!(button(stats, ".c").is_null());
    assert!(button(stats, "Less than a day").is_null());
    // SAFETY: a live widget
    assert!(unsafe { g::gtk_widget_get_focusable(first_area(stats)) } == 0);
    click(stats, "Count All Files");
    assert_eq!(tooltip(button(stats, "Count All Files")), Some("Count All Files Again"));
    show(stats, scan, null(), GIT_FILTER_IGNORED);
    assert_eq!(fact(stats, "Counted"), Some("The ignored files"));
    assert_eq!(calls(), "[filter 0]");
    // SAFETY: the window, the strings and arrays of the case, the scan
    unsafe {
        g::gtk_window_destroy(win.cast());
        gffi::g_free(e.path.cast());
        gffi::g_array_unref(ignored_top);
        gffi::g_array_unref(tracked_top);
        gffi::g_free(git.top.cast());
        disk_scan_free(scan);
    }
    folder_free(&root);
    clear_calls();
}
