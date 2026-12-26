//! Unit tests of dir_preview (rust/lookin/src/preview/dir_preview.rs) on
//! folders of the test: the overview of a folder (title, path, totals,
//! kinds, the git branch with the explorer's counts, the table with sizes,
//! dates and git letters, hidden entries left out or shown, the sort), a
//! README under it (Markdown rendered, plain text, cut at PREVIEW_BYTES),
//! an empty, an unreadable and a missing folder, more than 200 entries, a
//! Maildir's message table, the cached overview shown at once and kept when
//! nothing changed (redrawn when the folder changed), a second folder
//! cancelling the first; the buttons over the view (shown with an
//! overview, hidden by other text or another buffer, the Search and Disk
//! Usage tabs opened on the folder). The worker's end is polled (5 s at
//! most). Needs a display: skipped without one.

use crate::support::app::{app_new, label_page, notebook, spin, text_view, viewer_box};
use crate::support::display::no_display;
use crate::support::gui::{child, click, has_class, tags_at, tooltip, visible};
use crate::support::{set_mtime, setenv, tmp_dir, wait_for, Suite};
use gtk4::prelude::*;
use gtk4::{Orientation, ScrolledWindow, TextBuffer, TextView, Window, WrapMode};
use lookin::core::app_types::{App, PREVIEW_BYTES};
use lookin::core::view_modes::SortMode;
use lookin::git::git_state::{git_state_make, git_state_put};
use lookin::preview::dir_preview::{dir_preview_buttons, dir_preview_show, dir_preview_wrap};
use std::path::Path;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "dir_preview",
    display: true,
    cases: &[
        ("overview", overview),
        ("readmes", readmes),
        ("special_folders", special_folders),
        ("cache", cache),
        ("buttons", buttons_case),
    ],
    ..Suite::BASE
};

/// 2000-01-01
const OLD: i64 = 946684800;

struct World {
    win: Window,
    view: TextView,
    app: App,
    dir: String,
}

/// How many hold the preview's cancellable (the application, its job), 0
/// without one
fn job_refs(w: &World) -> u32 {
    w.app.preview.cancellable.get().map_or(0, |c| c.ref_count() - 1)
}

/// The job done: no one but the app holds the preview's cancellable
fn wait_job(w: &World) {
    wait_for(Duration::from_secs(5), || job_refs(w) <= 1);
}

fn world_new() -> World {
    setenv("LANGUAGE", "C");
    let dir = tmp_dir("test-dir-preview-XXXXXX").to_str().unwrap().to_string();
    let app = app_new();
    let win = Window::new();
    win.set_default_size(800, 600);
    let view = text_view(app);
    let sw = ScrolledWindow::new();
    sw.set_child(Some(&view));
    let bx = gtk4::Box::new(Orientation::Horizontal, 0);
    bx.append(&dir_preview_wrap(app, sw.upcast_ref()));
    bx.append(&viewer_box(app));
    label_page(&notebook(app), "preview", "Preview");
    win.set_child(Some(&bx));
    win.present();
    spin(50);
    World { win, view, app, dir }
}

fn world_free(w: World) {
    if let Some(job) = w.app.preview.cancellable.get() {
        job.cancel();
        drop(job);
        wait_job(&w);
        w.app.preview.cancellable.clear();
    }
    w.win.destroy();
    spin(50);
    git_state_put(&w.app.ext, None);
    let _ = std::process::Command::new("chmod").args(["-R", "u+rwx", &w.dir]).status();
    let _ = std::process::Command::new("rm").args(["-rf", &w.dir]).status();
}

/// Make the file rel (a folder when text is None) under the world's folder,
/// dated mtime when > 0; its path
fn make(w: &World, rel: &str, text: Option<&str>, mtime: i64) -> String {
    let path = format!("{}/{}", w.dir, rel);
    let p = Path::new(&path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    match text {
        Some(t) => std::fs::write(p, t).unwrap(),
        None => std::fs::create_dir_all(p).unwrap(),
    }
    if mtime > 0 {
        set_mtime(&path, mtime as u64);
    }
    path
}

fn buffer(w: &World) -> TextBuffer {
    w.app.preview.buffer.get().unwrap()
}

/// The text, paintables as U+FFFC: offsets kept
fn text_of(w: &World) -> String {
    let b = buffer(w);
    b.slice(&b.start_iter(), &b.end_iter(), true).into()
}

fn show(w: &World, path: &str) {
    let name = Path::new(path).file_name().map_or(path.to_string(), |n| n.to_str().unwrap().to_string());
    dir_preview_show(w.app, name.as_bytes(), path.as_bytes());
}

fn buttons(w: &World) -> gtk4::Box {
    dir_preview_buttons(&w.view).expect("the buttons").0
}

/// The text of line n (from 0) of the buffer
fn line(w: &World, n: usize) -> Option<String> {
    text_of(w).split('\n').nth(n).map(str::to_string)
}

fn has_tag_at(w: &World, text: &str, tag: &str) -> bool {
    let t = text_of(w);
    let Some(at) = t.find(text) else { return false };
    tags_at(&buffer(w), t[..at].chars().count() as i32).iter().any(|n| n == tag)
}

fn append_end(buf: &TextBuffer, text: &str) {
    buf.insert(&mut buf.end_iter(), text);
}

fn clear(w: &World) {
    buffer(w).set_text("");
}

fn set_hidden(w: &World, on: bool) {
    w.app.explorer.show_hidden.set(on as _);
}

fn set_sort(w: &World, mode: SortMode) {
    w.app.explorer.sort_mode.set(mode);
}

fn overview() {
    if no_display() {
        return;
    }
    let w = world_new();
    let top = make(&w, "proj", None, 0);
    make(&w, "proj/b.txt", Some("hello"), OLD);
    make(&w, "proj/a.c", Some("int x;\n"), OLD + 86400);
    make(&w, "proj/.hidden", Some("h"), OLD);
    make(&w, "proj/sub", None, OLD);
    make(&w, "proj/.git/HEAD", Some("ref: refs/heads/main\n"), 0);
    make(&w, "proj/README.md", Some("# Title\n\nSome *text*.\n"), OLD);
    // The explorer's git status: a.c modified, b.txt untracked
    let statuses =
        [("a.c", "M"), ("b.txt", "U")].map(|(name, letter)| (format!("{top}/{name}").into_bytes(), letter.into()));
    let git = git_state_make(statuses.into(), Some(top.as_bytes()), false, 0, 0, None);
    git_state_put(&w.app.ext, Some(git.into()));
    show(&w, &top);
    assert!(job_refs(&w) > 1); // a job pending
    wait_job(&w);
    let t = text_of(&w);
    // Title (after the folder glyph), path, totals, git
    assert!(line(&w, 0).unwrap().ends_with("proj"));
    assert_eq!(line(&w, 1).as_deref(), Some(top.as_str()));
    assert!(t.contains("3 files · 1 folder · "));
    assert!(t.contains(" in files · last change 2000-01-02\n"));
    assert!(t.contains("⎇ main · 1 modified · 1 untracked\n"));
    // The table: folders first, sizes, dates, git letters; no hidden file
    assert!(!t.contains(".hidden"));
    let (sub, a, b) = (t.find("sub/"), t.find("a.c "), t.find("b.txt"));
    assert!(sub.is_some() && a.is_some() && b.is_some() && sub < a && a < b);
    assert!(t.contains("7 bytes  2000-01-02 M\n"));
    assert!(t.contains("5 bytes  2000-01-01 U\n"));
    assert!(has_tag_at(&w, "sub/", "dir_folder"));
    assert!(has_tag_at(&w, " M\n", "dir_git_M"));
    assert!(has_tag_at(&w, "proj\n", "dir_title"));
    // The README: its heading, then rendered (no "# ", no stars)
    assert!(has_tag_at(&w, "README.md\n", "dir_section"));
    let readme = &t[t.find("README.md\n").expect("the README")..];
    assert!(readme.contains("Title"));
    assert!(!readme.contains("*text*"));
    // The buttons on the folder
    assert!(visible(buttons(&w)));
    let folder = dir_preview_buttons(&w.view).and_then(|(_, f)| f);
    assert_eq!(folder.as_deref(), Some(top.as_bytes()));
    assert!(!w.view.is_monospace());
    assert_eq!(w.view.wrap_mode(), WrapMode::WordChar);
    // Hidden entries shown, sorted by size: b.txt (5) before a.c (7)? by
    // size the biggest first
    set_hidden(&w, true);
    set_sort(&w, SortMode::Size);
    show(&w, &top);
    wait_job(&w);
    let t = text_of(&w);
    assert!(t.contains(".hidden"));
    assert!(t.contains(".git/"));
    let (a, b) = (t.find("a.c "), t.find("b.txt"));
    assert!(a.is_some() && b.is_some() && a < b);
    // Other text: the buttons go; another buffer too
    append_end(&buffer(&w), "x");
    assert!(!visible(buttons(&w)));
    show(&w, &top);
    wait_job(&w);
    assert!(visible(buttons(&w)));
    let other = TextBuffer::new(None);
    w.view.set_buffer(Some(&other));
    assert!(!visible(buttons(&w)));
    w.app.preview.buffer.set(Some(&other));
    show(&w, &top);
    wait_job(&w);
    assert!(visible(buttons(&w)));
    append_end(&other, "x");
    assert!(!visible(buttons(&w)));
    world_free(w);
}

fn readmes() {
    if no_display() {
        return;
    }
    let w = world_new();
    // Plain text, as it is
    let d = make(&w, "plain", None, 0);
    make(&w, "plain/README", Some("# not markdown *here*\n"), OLD);
    show(&w, &d);
    wait_job(&w);
    let t = text_of(&w);
    assert!(t.contains("README\n# not markdown *here*\n"));
    assert!(has_tag_at(&w, "# not markdown", "dir_plain"));
    assert!(!t.contains("\n…\n"));
    // Longer than PREVIEW_BYTES: cut, "…" after it
    let d = make(&w, "long", None, 0);
    let mut big = String::new();
    while big.len() <= PREVIEW_BYTES + 100 {
        big.push_str("0123456789 abcdefghij\n");
    }
    big.push_str("THE END\n");
    make(&w, "long/README.txt", Some(&big), OLD);
    show(&w, &d);
    wait_job(&w);
    let t = text_of(&w);
    assert!(!t.contains("THE END"));
    // Its first PREVIEW_BYTES exactly
    big.truncate(PREVIEW_BYTES);
    big.push_str("\n…\n");
    assert!(t.ends_with(&big));
    // An Org README rendered
    let d = make(&w, "org", None, 0);
    make(&w, "org/README.org", Some("* Heading\nSome /text/\n"), OLD);
    show(&w, &d);
    wait_job(&w);
    let t = text_of(&w);
    assert!(t.contains("README.org\n"));
    assert!(t.contains("Heading"));
    assert!(!t.contains("/text/"));
    // Invalid UTF-8: made valid
    let d = make(&w, "bad", None, 0);
    std::fs::write(format!("{d}/README"), b"ok \xff\xfe end\n").unwrap();
    show(&w, &d);
    wait_job(&w);
    // (text_of() checks it is UTF-8)
    let t = text_of(&w);
    assert!(t.contains("ok "));
    assert!(t.contains(" end\n"));
    world_free(w);
}

fn special_folders() {
    if no_display() {
        return;
    }
    let w = world_new();
    // Empty
    let d = make(&w, "empty", None, 0);
    show(&w, &d);
    wait_job(&w);
    let t = text_of(&w);
    assert!(t.contains("\n0 files\n"));
    assert!(t.contains("\n  (empty)\n"));
    assert!(!t.contains("⎇"));
    assert!(visible(buttons(&w)));
    // Missing: unreadable, no totals, no buttons
    buttons(&w).set_visible(false);
    let d = format!("{}/missing", w.dir);
    show(&w, &d);
    wait_job(&w);
    let t = text_of(&w);
    assert!(t.contains("  (cannot read directory)\n"));
    assert!(!t.contains("files"));
    assert!(!visible(buttons(&w)));
    // Folders only; more than 200 entries: the rest counted
    let d = make(&w, "many", None, 0);
    for i in 0..205 {
        make(&w, &format!("many/d{i:03}"), None, OLD);
    }
    show(&w, &d);
    wait_job(&w);
    let t = text_of(&w);
    assert!(t.contains("\n205 folders · last change "));
    assert!(t.contains("d199/"));
    assert!(!t.contains("d200/"));
    assert!(t.contains("  … and 5 more (showing 200)\n"));
    // 201 entries: one more
    let d = make(&w, "many2", None, 0);
    for i in 0..201 {
        make(&w, &format!("many2/f{i:03}"), Some(""), OLD);
    }
    show(&w, &d);
    wait_job(&w);
    let t = text_of(&w);
    assert!(t.contains("  … and 1 more (showing 200)\n"));
    // A Maildir: its messages (tests run from the top of the tree), no buttons
    buttons(&w).set_visible(false);
    show(&w, "tests/fixtures/mail/Maildir");
    wait_job(&w);
    let t = text_of(&w);
    assert!(t.contains("Maildir folder · 3 messages, 1 unread"));
    assert!(t.contains("New one"));
    assert!(!t.contains("cur/"));
    assert!(!visible(buttons(&w)));
    world_free(w);
}

fn cache() {
    if no_display() {
        return;
    }
    let w = world_new();
    let d = make(&w, "cached", None, 0);
    make(&w, "cached/one.txt", Some("1"), OLD);
    show(&w, &d);
    wait_job(&w);
    // Again: the overview drawn at once, kept when nothing changed
    clear(&w);
    show(&w, &d);
    assert!(text_of(&w).contains("one.txt"));
    append_end(&buffer(&w), "MARKER");
    wait_job(&w);
    assert!(text_of(&w).contains("MARKER"));
    // Changed: drawn again
    make(&w, "cached/two.txt", Some("22"), OLD);
    show(&w, &d);
    append_end(&buffer(&w), "MARKER");
    wait_job(&w);
    let t = text_of(&w);
    assert!(!t.contains("MARKER"));
    assert!(t.contains("two.txt"));
    // Shown with hidden entries: another overview (not the cached one)
    make(&w, "cached/.dot", Some("d"), OLD);
    set_hidden(&w, true);
    clear(&w);
    show(&w, &d);
    assert_eq!(text_of(&w), "");
    wait_job(&w);
    assert!(text_of(&w).contains(".dot"));
    set_hidden(&w, false);
    // The README's text changed alone (same size, same date): drawn again
    let r = make(&w, "cached/README", Some("aaaa\n"), OLD);
    show(&w, &d);
    wait_job(&w);
    make(&w, "cached/README", Some("bbbb\n"), OLD);
    show(&w, &d);
    append_end(&buffer(&w), "MARKER");
    wait_job(&w);
    let t = text_of(&w);
    assert!(!t.contains("MARKER"));
    assert!(t.contains("bbbb"));
    let _ = std::fs::remove_file(r);
    // The branch changed alone (.git is hidden): drawn again
    make(&w, "cached/.git/HEAD", Some("ref: refs/heads/main\n"), 0);
    show(&w, &d);
    wait_job(&w);
    make(&w, "cached/.git/HEAD", Some("ref: refs/heads/dev\n"), 0);
    show(&w, &d);
    append_end(&buffer(&w), "MARKER");
    wait_job(&w);
    let t = text_of(&w);
    assert!(!t.contains("MARKER"));
    assert!(t.contains("⎇ dev\n"));
    // Scrolled down: the next overview starts at the top
    let big = make(&w, "big", None, 0);
    for i in 0..150 {
        make(&w, &format!("big/e{i:03}"), Some(""), OLD);
    }
    let big2 = make(&w, "big2", None, 0);
    for i in 0..150 {
        make(&w, &format!("big2/g{i:03}"), Some(""), OLD);
    }
    show(&w, &big);
    wait_job(&w);
    spin(100);
    let v = w.view.vadjustment().unwrap();
    v.set_value(v.upper());
    spin(50);
    assert!(v.value() > 0.0);
    show(&w, &big2);
    wait_job(&w);
    spin(100);
    assert_eq!(v.value(), v.lower());
    // Another sort: another overview (not the cached one)
    set_sort(&w, SortMode::Date);
    clear(&w);
    show(&w, &d);
    assert_eq!(text_of(&w), "");
    wait_job(&w);
    // A second folder at once: the first never drawn
    let d2 = make(&w, "second", None, 0);
    make(&w, "second/zzz.txt", Some("z"), OLD);
    set_sort(&w, SortMode::Name);
    let d3 = make(&w, "third", None, 0);
    make(&w, "third/yyy.txt", Some("y"), OLD);
    show(&w, &d3);
    show(&w, &d2);
    wait_job(&w);
    spin(200);
    let t = text_of(&w);
    assert!(t.contains("zzz.txt"));
    assert!(!t.contains("yyy.txt"));
    world_free(w);
}

fn pages(w: &World) -> u32 {
    notebook(w.app).n_pages()
}

fn buttons_case() {
    if no_display() {
        return;
    }
    let w = world_new();
    let d = make(&w, "tools", None, 0);
    make(&w, "tools/a.txt", Some("a"), OLD);
    show(&w, &d);
    wait_job(&w);
    let bx = buttons(&w);
    assert!(visible(&bx));
    let (search, usage) = (&child(&bx, 0), &child(&bx, 1));
    assert_eq!(tooltip(search).as_deref(), Some("Search in This Folder (Shift+F)"));
    assert_eq!(tooltip(usage).as_deref(), Some("Disk Usage of This Folder (Shift+S)"));
    assert!(!search.is_focusable());
    assert!(has_class(usage, "dir-tool"));
    // Each opens its tab on the folder
    let n = pages(&w);
    click(search);
    assert_eq!(pages(&w), n + 1);
    click(usage);
    assert_eq!(pages(&w), n + 2);
    spin(200);
    world_free(w);
}
