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

use lookin::core::app_types::app_static;
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, iterate, owned, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_types::AppData;
use lookin::git::git_state::{git_state_new, git_state_put};
use lookin::preview::dir_preview::{dir_preview_buttons, dir_preview_show, dir_preview_wrap};
use std::ffi::c_int;
use std::path::Path;
use std::ptr::null_mut;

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

use lookin::explorer::dir_scan::{SORT_DATE, SORT_NAME, SORT_SIZE};
use lookin::core::app_types::PREVIEW_BYTES;
/// 2000-01-01
const OLD: i64 = 946684800;

struct World {
    win: *mut g::GtkWidget,
    view: *mut g::GtkWidget,
    app: *mut AppData,
    dir: String,
}

fn now() -> i64 {
    // SAFETY: a plain GLib call
    unsafe { glib::g_get_monotonic_time() }
}

fn spin(ms: i64) {
    let end = now() + ms * 1000;
    while now() < end {
        if !iterate(false) {
            // SAFETY: a plain GLib call
            unsafe { glib::g_usleep(1000) };
        }
    }
}

/// The reference count of the preview's cancellable, 0 without one
fn job_refs(w: &World) -> u32 {
    // SAFETY: the app; a live cancellable when not NULL
    unsafe {
        let c = (*w.app).preview_cancellable.ptr();
        if c.is_null() {
            0
        } else {
            (*(c as *mut gobject::GObject)).ref_count
        }
    }
}

/// The job done: no one but the app holds the preview's cancellable
fn wait_job(w: &World) {
    let end = now() + 5_000_000;
    while now() < end {
        if job_refs(w) <= 1 {
            break;
        }
        if !iterate(false) {
            // SAFETY: a plain GLib call
            unsafe { glib::g_usleep(1000) };
        }
    }
    assert!(job_refs(w) <= 1);
    spin(10);
}

fn world_new() -> World {
    setenv("LANGUAGE", "C");
    let dir = tmp_dir("test-dir-preview-XXXXXX").to_str().unwrap().to_string();
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave
    let w = unsafe {
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 800, 600);
        let view = g::gtk_text_view_new();
        let app: *mut AppData = crate::support::app::app_new();
        (*app).text_view.set_ptr(view);
        (*app).buffer.set_ptr(g::gtk_text_view_get_buffer(view.cast()));
        let sw = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(sw.cast(), view);
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        let wrapped = dir_preview_wrap(app_static(app), &gtk4::glib::translate::from_glib_none(sw));
        let wrapped: &gtk4::Widget = gtk4::prelude::Cast::upcast_ref(&wrapped);
        g::gtk_box_append(bx.cast(), gtk4::glib::translate::ToGlibPtr::to_glib_none(wrapped).0);
        (*app).viewer_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        crate::support::app::with_notebook(app);
        g::gtk_notebook_append_page((*app).notebook.ptr().cast(), g::gtk_label_new(c"preview".as_ptr()), null_mut());
        g::gtk_box_append((*app).viewer_box.ptr().cast(), (*app).notebook.ptr());
        g::gtk_box_append(bx.cast(), (*app).viewer_box.ptr());
        g::gtk_window_set_child(win.cast(), bx);
        g::gtk_window_present(win.cast());
        World { win, view, app, dir }
    };
    spin(50);
    w
}

fn world_free(w: World) {
    // SAFETY: the world's app and window; the app freed once
    unsafe {
        if !(*w.app).preview_cancellable.ptr().is_null() {
            gtk4::gio::ffi::g_cancellable_cancel((*w.app).preview_cancellable.ptr().cast());
            wait_job(&w);
            (*w.app).preview_cancellable.clear();
            (*w.app).preview_cancellable.clear();
        }
        g::gtk_window_destroy(w.win.cast());
    }
    spin(50);
    // SAFETY: as above
    unsafe {
        git_state_put(&(*w.app).ext, None);
    }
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
        let c = cstr(&path);
        let ut = libc::utimbuf { actime: mtime as libc::time_t, modtime: mtime as libc::time_t };
        // SAFETY: a path and a filled structure
        unsafe { libc::utime(c.as_ptr(), &ut) };
    }
    path
}

fn iter() -> g::GtkTextIter {
    // SAFETY: a plain structure, filled by GTK before use
    unsafe { std::mem::zeroed() }
}

fn buffer(w: &World) -> *mut g::GtkTextBuffer {
    // SAFETY: the app
    unsafe { (*w.app).buffer.ptr() }
}

/// The text, paintables as U+FFFC: offsets kept
fn text_of(w: &World) -> String {
    let (mut a, mut b) = (iter(), iter());
    // SAFETY: a live buffer; the text handed over
    unsafe {
        g::gtk_text_buffer_get_bounds(buffer(w), &mut a, &mut b);
        owned(g::gtk_text_buffer_get_slice(buffer(w), &a, &b, 1)).unwrap()
    }
}

fn show(w: &World, path: &str) {
    let name = Path::new(path).file_name().map_or(path.to_string(), |n| n.to_str().unwrap().to_string());
    let (n, p) = (cstr(&name), cstr(path));
    // SAFETY: the app; two strings
    unsafe { dir_preview_show(app_static(w.app), n.as_ptr(), p.as_ptr()) };
}

fn buttons(w: &World) -> *mut g::GtkWidget {
    // SAFETY: a live view
    let view: gtk4::TextView = unsafe { gtk4::glib::translate::from_glib_none(w.view.cast::<g::GtkTextView>()) };
    let (bx, _) = dir_preview_buttons(&view).expect("the buttons");
    gtk4::glib::translate::ToGlibPtr::<*mut g::GtkWidget>::to_glib_none(gtk4::prelude::Cast::upcast_ref::<gtk4::Widget>(&bx)).0
}

fn visible(widget: *mut g::GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(widget) != 0 }
}

/// The text of line n (from 0) of the buffer
fn line(w: &World, n: usize) -> Option<String> {
    text_of(w).split('\n').nth(n).map(str::to_string)
}

fn has_tag_at(w: &World, text: &str, tag: &str) -> bool {
    let t = text_of(w);
    let Some(at) = t.find(text) else {
        return false;
    };
    let offset = t[..at].chars().count() as c_int;
    let name = cstr(tag);
    let mut it = iter();
    // SAFETY: a live buffer
    unsafe {
        g::gtk_text_buffer_get_iter_at_offset(buffer(w), &mut it, offset);
        let tt = g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table(buffer(w)), name.as_ptr());
        !tt.is_null() && g::gtk_text_iter_has_tag(&it, tt) != 0
    }
}

fn append_end(buf: *mut g::GtkTextBuffer, text: &str) {
    let c = cstr(text);
    let mut end = iter();
    // SAFETY: a live buffer
    unsafe {
        g::gtk_text_buffer_get_end_iter(buf, &mut end);
        g::gtk_text_buffer_insert(buf, &mut end, c.as_ptr(), -1);
    }
}

fn clear(w: &World) {
    // SAFETY: a live buffer
    unsafe { g::gtk_text_buffer_set_text(buffer(w), c"".as_ptr(), 0) };
}

fn set_hidden(w: &World, on: bool) {
    // SAFETY: the app
    unsafe { (*w.app).show_hidden.set(on as _) };
}

fn set_sort(w: &World, mode: c_int) {
    // SAFETY: the app
    unsafe { (*w.app).sort_mode.set(mode) };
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
    // SAFETY: a new table of g_strdup'd strings handed over to the state
    unsafe {
        let st = glib::g_hash_table_new_full(Some(glib::g_str_hash), Some(glib::g_str_equal), Some(glib::g_free),
                                             Some(glib::g_free));
        for (name, letter) in [("a.c", "M"), ("b.txt", "U")] {
            let k = cstr(&format!("{top}/{name}"));
            let v = cstr(letter);
            glib::g_hash_table_insert(st, glib::g_strdup(k.as_ptr()).cast(), glib::g_strdup(v.as_ptr()).cast());
        }
        let t = cstr(&top);
        git_state_put(&(*w.app).ext, Some(Box::from_raw(git_state_new(st.cast(), t.as_ptr(), 0, 0, 0))));
    }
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
    // SAFETY: a live view
    let view: gtk4::TextView = unsafe { gtk4::glib::translate::from_glib_none(w.view.cast::<g::GtkTextView>()) };
    let folder = dir_preview_buttons(&view).and_then(|(_, f)| f);
    assert_eq!(folder.as_deref(), Some(top.as_bytes()));
    // SAFETY: a live view
    unsafe {
        assert_eq!(g::gtk_text_view_get_monospace(w.view.cast()), 0);
        assert_eq!(g::gtk_text_view_get_wrap_mode(w.view.cast()), g::GTK_WRAP_WORD_CHAR);
    }
    // Hidden entries shown, sorted by size: b.txt (5) before a.c (7)? by
    // size the biggest first
    set_hidden(&w, true);
    set_sort(&w, SORT_SIZE);
    show(&w, &top);
    wait_job(&w);
    let t = text_of(&w);
    assert!(t.contains(".hidden"));
    assert!(t.contains(".git/"));
    let (a, b) = (t.find("a.c "), t.find("b.txt"));
    assert!(a.is_some() && b.is_some() && a < b);
    // Other text: the buttons go; another buffer too
    append_end(buffer(&w), "x");
    assert!(!visible(buttons(&w)));
    show(&w, &top);
    wait_job(&w);
    assert!(visible(buttons(&w)));
    // SAFETY: a live view; the new buffer kept by our reference
    let other = unsafe {
        let other = g::gtk_text_buffer_new(null_mut());
        g::gtk_text_view_set_buffer(w.view.cast(), other);
        other
    };
    assert!(!visible(buttons(&w)));
    // SAFETY: the app
    unsafe { (*w.app).buffer.set_ptr(other) };
    show(&w, &top);
    wait_job(&w);
    assert!(visible(buttons(&w)));
    append_end(other, "x");
    assert!(!visible(buttons(&w)));
    // SAFETY: our reference
    unsafe { gobject::g_object_unref(other.cast()) };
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
    // SAFETY: a live widget
    unsafe { g::gtk_widget_set_visible(buttons(&w), 0) };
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
    // SAFETY: a live widget
    unsafe { g::gtk_widget_set_visible(buttons(&w), 0) };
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
    append_end(buffer(&w), "MARKER");
    wait_job(&w);
    assert!(text_of(&w).contains("MARKER"));
    // Changed: drawn again
    make(&w, "cached/two.txt", Some("22"), OLD);
    show(&w, &d);
    append_end(buffer(&w), "MARKER");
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
    append_end(buffer(&w), "MARKER");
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
    append_end(buffer(&w), "MARKER");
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
    // SAFETY: a live view
    let v = unsafe { g::gtk_scrollable_get_vadjustment(w.view.cast()) };
    // SAFETY: a live adjustment
    unsafe { g::gtk_adjustment_set_value(v, g::gtk_adjustment_get_upper(v)) };
    spin(50);
    // SAFETY: a live adjustment
    assert!(unsafe { g::gtk_adjustment_get_value(v) } > 0.0);
    show(&w, &big2);
    wait_job(&w);
    spin(100);
    // SAFETY: a live adjustment
    unsafe { assert_eq!(g::gtk_adjustment_get_value(v), g::gtk_adjustment_get_lower(v)) };
    // Another sort: another overview (not the cached one)
    set_sort(&w, SORT_DATE);
    clear(&w);
    show(&w, &d);
    assert_eq!(text_of(&w), "");
    wait_job(&w);
    // A second folder at once: the first never drawn
    let d2 = make(&w, "second", None, 0);
    make(&w, "second/zzz.txt", Some("z"), OLD);
    set_sort(&w, SORT_NAME);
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

fn tooltip(widget: *mut g::GtkWidget) -> Option<String> {
    // SAFETY: a live widget; the text stays owned by the widget
    unsafe { borrowed(g::gtk_widget_get_tooltip_text(widget)).map(str::to_owned) }
}

fn pages(w: &World) -> c_int {
    // SAFETY: a live notebook
    unsafe { g::gtk_notebook_get_n_pages((*w.app).notebook.ptr().cast()) }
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
    assert!(visible(bx));
    // SAFETY: a live box
    let search = unsafe { g::gtk_widget_get_first_child(bx) };
    // SAFETY: a live button
    let usage = unsafe { g::gtk_widget_get_next_sibling(search) };
    assert_eq!(tooltip(search).as_deref(), Some("Search in This Folder (Shift+F)"));
    assert_eq!(tooltip(usage).as_deref(), Some("Disk Usage of This Folder (Shift+S)"));
    // SAFETY: live buttons
    unsafe {
        assert_eq!(g::gtk_widget_get_focusable(search), 0);
        assert_ne!(g::gtk_widget_has_css_class(usage, c"dir-tool".as_ptr()), 0);
    }
    // Each opens its tab on the folder
    let n = pages(&w);
    // SAFETY: live buttons
    unsafe { gobject::g_signal_emit_by_name(search.cast(), c"clicked".as_ptr()) };
    assert_eq!(pages(&w), n + 1);
    // SAFETY: as above
    unsafe { gobject::g_signal_emit_by_name(usage.cast(), c"clicked".as_ptr()) };
    assert_eq!(pages(&w), n + 2);
    spin(200);
    world_free(w);
}
