//! Unit tests of diff_tab (rust/lookin/src/preview/diff_tab.rs): the file
//! selected for compare (its notice), Diff tabs of two texts (titles,
//! headers, stats, hunk counter, buttons; identical texts), hunk navigation
//! by buttons and keys (]c, [c, Alt+Down/Up, M-n/M-p), Split / Unified,
//! Swap, of two files (errors: missing, binary, too large; Latin-1
//! converted), against Git HEAD (a temporary repository made with git:
//! working tree, buffer text, outside a repository), Refresh and F5 after a
//! change on disk, Edit / Enter opening the file at the line (the editor's
//! open hook: a stand-in tab), the views scrolled together, closing (Ctrl+W
//! by focus or by the page shown, middle click, a tab closed while it
//! compares), the workspaces (hidden, shown, removed). Every comparison is
//! polled for (up to 10 s). Needs a display: skipped without one.

use crate::support::app::{app_new, label_page, notebook as app_notebook, notice, spin, viewer_box};
use crate::support::diff_tab_spy as spy;
use crate::support::display::no_display;
use crate::support::editor::{buffer_tab, cursor, cursor_at_line, list_push, list_tabs};
use crate::support::gui::{
    all_of, ancestor, buffer_text, children, click, click_of, find_label, first, focus, key, label_text, last, next,
    nth, parent, press, release, sensitive, to, tooltip, visible,
};
use crate::support::{setenv, skip, tmp_dir, wait_for, Suite};
use gtk4::gdk::ffi as gd;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Adjustment, Button, Entry, Label, Notebook, Orientation, Popover, ScrolledWindow, Stack, TextView, ToggleButton,
    Widget, Window,
};
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::{App, Tab, VirtualLayout};
use lookin::editor::editor::editor_set_open_hook;
use lookin::preview::diff_tab::{
    diff_tab_close_shown, diff_tab_free, diff_tab_is_page, diff_tab_open_files, diff_tab_open_head,
    diff_tab_open_two_texts, diff_tab_select_for_compare, diff_tab_selected_for_compare, diff_tab_workspace_hidden,
    diff_tab_workspace_removed, diff_tab_workspace_shown,
};
use std::cell::RefCell;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "diff_tab",
    display: true,
    cases: &[
        ("select", select),
        ("texts", texts),
        ("files", files),
        ("head", head),
        ("scroll", scroll),
        ("close", close),
        ("workspaces", workspaces),
    ],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    /// The folder of the test's files
    static TMP: RefCell<String> = const { RefCell::new(String::new()) };
    /// The editor's openings and the notices, in order
    static OPENED: RefCell<String> = const { RefCell::new(String::new()) };
}

fn tmp() -> String {
    TMP.with_borrow(|t| t.clone())
}

fn opened() -> String {
    OPENED.with_borrow(|o| o.clone())
}

fn clear_opened() {
    OPENED.with_borrow_mut(|o| o.clear());
}

fn init() {
    setenv("LANGUAGE", "C");
    let t = tmp_dir("diff_tab-XXXXXX").to_str().unwrap().to_string();
    let data = format!("{t}/.data");
    setenv("XDG_DATA_HOME", &data);
    setenv("XDG_CONFIG_HOME", &data);
    setenv("GIT_CONFIG_NOSYSTEM", "1");
    TMP.set(t);
    editor_set_open_hook(Some(on_open));
}

fn fini() {
    let _ = std::process::Command::new("rm").args(["-rf", &tmp()]).status();
}

const ALT: u32 = gd::GDK_ALT_MASK;

fn on_open(app: App, name: Option<&[u8]>, full: &[u8], _dedicated: bool) -> bool {
    let name = name.unwrap();
    OPENED.with_borrow_mut(|o| o.push_str(&format!("[open {}]", std::str::from_utf8(name).unwrap())));
    if !list_tabs(&app.editors.tabs).iter().any(|t| t.path.get().as_deref() == Some(full)) {
        let lines: String = (0..300).map(|i| format!("line {i}\n")).collect();
        let t = buffer_tab(app, std::str::from_utf8(full).unwrap(), &lines);
        t.name.set(Some(name));
        list_push(&app.editors.tabs, &t);
    }
    true
}

/// The stand-in tabs of the app
fn editor_tabs(w: &World) -> Vec<Tab> {
    crate::support::editor::list_tabs(&w.app.editors.tabs)
}

fn tab_name(t: &Tab) -> Option<String> {
    crate::support::text(&t.name)
}

fn editor_line(w: &World, name: &str) -> i32 {
    editor_tabs(w).iter().find(|t| tab_name(t).as_deref() == Some(name)).map_or(-1, |t| cursor(t).0)
}

fn set_editor_line(w: &World, name: &str, line: i32) {
    let tabs = editor_tabs(w);
    cursor_at_line(tabs.iter().find(|t| tab_name(t).as_deref() == Some(name)).expect("the tab"), line, 0);
}

fn on_status(app: App) {
    let notice = notice(app).unwrap_or("(null)".to_string());
    OPENED.with_borrow_mut(|o| o.push_str(&format!("[notice {notice}]")));
}

struct World {
    app: App,
    win: Window,
    /// an entry outside the tabs
    other: Entry,
}

fn world() -> World {
    let app = app_new();
    let (win, other) = (Window::new(), Entry::new());
    app.frame.window.set(Some(&win));
    app.workspaces.count.set(2);
    win.set_default_size(900, 500);
    let bx = gtk4::Box::new(Orientation::Horizontal, 0);
    let viewer = viewer_box(app);
    viewer.set_hexpand(true);
    label_page(&app_notebook(app), "preview", "Preview");
    bx.append(&viewer);
    // hidden: the tabs go to the preview
    let editors = gtk4::Box::new(Orientation::Vertical, 0);
    editors.set_visible(false);
    app.editors.panel.set(Some(editors.upcast_ref()));
    bx.append(&editors);
    bx.append(&other);
    win.set_child(Some(&bx));
    win.present();
    app_events_subscribe(app, AppEvent::StatusChanged, Some(on_status));
    clear_opened();
    World { app, win, other }
}

fn diff_pages(w: &World) -> Vec<gtk4::Widget> {
    w.app.pages.diff.snapshot()
}

fn diff_pages_len(w: &World) -> usize {
    diff_pages(w).len()
}

fn ws(w: &World, k: usize) -> &'static VirtualLayout {
    &w.app.workspaces.layouts[k]
}

fn ws_pages(w: &World, k: usize) -> Vec<gtk4::Widget> {
    ws(w, k).diff_pages.snapshot()
}

fn world_free(w: World) {
    for k in 0..2 {
        ws(&w, k).diff_pages.clear();
    }
    let World { app, win, other } = w;
    win.destroy();
    drop((win, other)); // (held, the window keeps its widgets)
    spin(20);
    assert!(app.pages.diff.snapshot().iter().all(|p| p.parent().is_none())); // closed
    app.pages.diff.clear();
    app.editors.tabs.borrow_mut().clear();
    app_events_free(app);
}

fn path_of(name: &str) -> String {
    format!("{}/{}", tmp(), name)
}

fn put(name: &str, data: &[u8]) {
    std::fs::write(path_of(name), data).unwrap();
}

fn notebook(w: &World) -> Notebook {
    app_notebook(w.app)
}

fn n_pages(w: &World) -> u32 {
    notebook(w).n_pages()
}

fn nth_page(w: &World, n: u32) -> Widget {
    notebook(w).nth_page(Some(n)).expect("a page")
}

fn set_page(w: &World, n: u32) {
    notebook(w).set_current_page(Some(n));
}

/// The Diff tab shown last in the preview notebook, its comparison done
fn last_tab(w: &World) -> Widget {
    let page = nth_page(w, n_pages(w) - 1);
    assert!(diff_tab_is_page(&page));
    assert!(spy::wait(&page));
    page
}

fn stats(page: &Widget) -> String {
    label_text(spy::stats(page))
}

fn hunk_label(page: &Widget) -> String {
    label_text(next(spy::stats(page)))
}

fn header(page: &Widget, right: bool) -> String {
    label_text(first(spy::side(page, right)))
}

fn tab_label(w: &World, page: &Widget) -> Widget {
    notebook(w).tab_label(page).expect("a tab")
}

/// The label of a page's tab, its last child
fn tab_title(w: &World, page: &Widget) -> Label {
    to(last(tab_label(w, page)))
}

fn title(w: &World, page: &Widget) -> Option<String> {
    tooltip(tab_label(w, page))
}

/// The bar's buttons: 0 previous, 1 next, 2 Split, 3 Unified, 4 Swap, 5 Refresh, 6 Edit
fn button(page: &Widget, n: usize) -> Button {
    let mut found = Vec::new();
    let mut todo = std::collections::VecDeque::from([first(page)]);
    while let Some(x) = todo.pop_front() {
        match x.downcast::<Button>() {
            Ok(b) => found.push(b),
            Err(x) => todo.extend(children(x)),
        }
    }
    // breadth first: the bar's own buttons (Swap, Refresh, Edit) before the linked ones
    found.swap_remove([3, 4, 5, 6, 0, 1, 2][n])
}

/// The text view n: 0 left, 1 right, 2 unified
fn view(page: &Widget, n: i32) -> TextView {
    if n < 2 {
        return nth(spy::side(page, n == 1), 0);
    }
    nth(to::<Stack>(last(page)).child_by_name("unified").expect("the unified view"), 0)
}

fn text(page: &Widget, n: i32) -> String {
    buffer_text(&view(page, n).buffer(), true)
}

fn assert_text(page: &Widget, n: i32, want: &str) {
    assert_eq!(text(page, n), want);
}

fn cursor_line(page: &Widget, n: i32) -> i32 {
    let b = view(page, n).buffer();
    b.iter_at_mark(&b.get_insert()).line()
}

fn toggle(b: Button) {
    b.downcast::<ToggleButton>().expect("a toggle button").set_active(true);
}

/// The focus of the window is on v
fn focused(w: &World, v: TextView) -> bool {
    focus(&w.win).as_ref() == Some(v.upcast_ref())
}

/// diff_tab_open_two_texts(), the title and labels not given as its callers
/// that have none would name them
fn open_texts(
    app: App,
    title: Option<&str>,
    ll: Option<&str>,
    lt: Option<&str>,
    rl: Option<&str>,
    rt: Option<&str>,
    hint: Option<&str>,
) {
    diff_tab_open_two_texts(
        app,
        title.unwrap_or("Diff"),
        ll.unwrap_or("Left"),
        lt.unwrap_or("").as_bytes(),
        rl.unwrap_or("Right"),
        rt.unwrap_or("").as_bytes(),
        None,
        hint.map(str::as_bytes),
    );
}

fn open_files(app: App, l: Option<&str>, r: Option<&str>) {
    if let (Some(l), Some(r)) = (l, r) {
        diff_tab_open_files(app, l.as_bytes(), r.as_bytes());
    }
}

fn open_head(app: App, path: Option<&str>, text: Option<&str>) {
    if let Some(path) = path {
        diff_tab_open_head(app, path.as_bytes(), text.map(str::as_bytes));
    }
}

const LEFT: &str = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n";
const RIGHT: &str = "a\nB\nc\nd\ne\nf\ng\nh\ni\nj\nk\nL\nm\n";

fn select_for(app: App, path: Option<&str>) {
    diff_tab_select_for_compare(app, path.map(str::as_bytes));
}

fn selected() -> Option<String> {
    diff_tab_selected_for_compare().map(|p| String::from_utf8(p).unwrap())
}

fn select() {
    if no_display() {
        return;
    }
    let w = world();
    let other = crate::support::app::app_new(); // the file is kept by the module, not the app
    select_for(other, Some("/x/one.txt"));
    assert_eq!(selected().as_deref(), Some("/x/one.txt"));
    assert_eq!(opened(), "");
    select_for(w.app, Some("/x/dir/two.c"));
    assert_eq!(selected().as_deref(), Some("/x/dir/two.c"));
    assert_eq!(opened(), "[notice Selected “two.c” for compare]");
    clear_opened();
    select_for(w.app, Some(""));
    assert!(selected().is_none());
    select_for(w.app, None);
    assert!(selected().is_none());
    assert_eq!(opened(), "");
    select_for(other, Some("/x/three"));
    diff_tab_free();
    assert!(selected().is_none());
    world_free(w);
}

fn texts() {
    if no_display() {
        return;
    }
    let w = world();
    // No app, no notebook: nothing
    let nb = notebook(&w);
    w.app.frame.notebook.clear();
    open_texts(w.app, Some("t"), None, Some(LEFT), None, Some(RIGHT), None);
    w.app.frame.notebook.set(Some(&nb));
    assert_eq!(n_pages(&w), 1);

    open_texts(
        w.app,
        Some("Saved ↔ Buffer of a long name"),
        Some("Saved"),
        Some(LEFT),
        Some("Buffer"),
        Some(RIGHT),
        Some("x.c"),
    );
    assert_eq!(n_pages(&w), 2);
    assert_eq!(nb.current_page(), Some(1));
    let page = &last_tab(&w);
    assert_eq!(diff_pages_len(&w), 1);
    assert!(diff_pages(&w)[0] == *page);
    assert_eq!(title(&w, page).as_deref(), Some("Saved ↔ Buffer of a long name"));
    let label = tab_title(&w, page);
    assert_eq!((label.width_chars(), label.max_width_chars()), (24, 24));
    assert!(nb.tab_is_reorderable(page));
    assert_eq!(header(page, false), "Saved");
    assert_eq!(header(page, true), "Buffer");
    assert_eq!(stats(page), "+3  -2  · 2 hunks");
    let markup = to::<Label>(spy::stats(page)).label();
    assert!(markup.starts_with("<span foreground=\"#"));
    assert_eq!(hunk_label(page), "1/2");
    assert!(sensitive(button(page, 0)));
    assert!(sensitive(button(page, 1)));
    assert!(!visible(button(page, 5))); // texts: no Refresh
    assert!(!visible(button(page, 6))); // no path: no Edit
    assert_eq!(tooltip(button(page, 4)).as_deref(), Some("Swap Left and Right Sides"));
    assert_text(page, 0, "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n");
    assert_text(page, 1, "a\nB\nc\nd\ne\nf\ng\nh\ni\nj\nk\nL\nm");
    assert_eq!(cursor_line(page, 1), 1); // the first hunk
    assert_eq!(cursor_line(page, 0), 1);
    assert!(focused(&w, view(page, 1)));

    // Hunks: buttons, keys, around the ends
    click(button(page, 1));
    assert_eq!(hunk_label(page), "2/2");
    assert_eq!(cursor_line(page, 1), 11);
    click(button(page, 1));
    assert_eq!(hunk_label(page), "1/2");
    click(button(page, 0));
    assert_eq!(hunk_label(page), "2/2");
    assert!(key(page, gd::GDK_KEY_bracketleft, 0));
    assert!(key(page, gd::GDK_KEY_c, 0));
    assert_eq!(hunk_label(page), "1/2");
    assert!(key(page, gd::GDK_KEY_bracketright, 0));
    assert!(key(page, gd::GDK_KEY_c, 0));
    assert_eq!(hunk_label(page), "2/2");
    assert!(key(page, gd::GDK_KEY_bracketright, 0));
    assert!(!key(page, gd::GDK_KEY_x, 0)); // ] then another key: dropped, not handled
    assert_eq!(hunk_label(page), "2/2");
    assert!(key(page, gd::GDK_KEY_Down, ALT));
    assert_eq!(hunk_label(page), "1/2");
    assert!(key(page, gd::GDK_KEY_Up, ALT));
    assert_eq!(hunk_label(page), "2/2");
    assert!(key(page, gd::GDK_KEY_p, ALT));
    assert_eq!(hunk_label(page), "1/2");
    assert!(key(page, gd::GDK_KEY_n, ALT));
    assert_eq!(hunk_label(page), "2/2");
    assert!(!key(page, gd::GDK_KEY_Down, ALT | gd::GDK_SHIFT_MASK));
    assert!(!key(page, gd::GDK_KEY_F5, 0)); // texts: no refresh
    assert!(!key(page, gd::GDK_KEY_a, 0));

    // Unified: its own hunks, none current
    toggle(button(page, 3));
    assert_eq!(to::<Stack>(last(page)).visible_child_name().as_deref(), Some("unified"));
    assert_eq!(hunk_label(page), "0/2");
    assert!(focused(&w, view(page, 2)));
    let u = text(page, 2);
    assert!(u.contains("\n    2       - b\n"));
    assert!(u.contains("\n          2 + B\n"));
    click(button(page, 0));
    assert_eq!(hunk_label(page), "2/2");
    toggle(button(page, 2));
    assert_eq!(hunk_label(page), "0/2");
    assert!(focused(&w, view(page, 1)));

    // Swap: the sides and their headers exchanged
    click(button(page, 4));
    assert!(spy::wait(page));
    assert_eq!(header(page, false), "Buffer");
    assert_eq!(header(page, true), "Saved");
    assert_eq!(stats(page), "+2  -3  · 2 hunks");
    assert_text(page, 1, "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\n");

    // Defaults; identical texts
    open_texts(w.app, None, None, Some("same\n"), None, Some("same\n"), None);
    let page = &last_tab(&w);
    assert_eq!(title(&w, page).as_deref(), Some("Diff"));
    assert_eq!(tab_title(&w, page).width_chars(), 4);
    assert_eq!(header(page, false), "Left");
    assert_eq!(header(page, true), "Right");
    assert_eq!(stats(page), "Files are identical");
    assert_eq!(hunk_label(page), "");
    assert!(!sensitive(button(page, 0)));
    assert!(!sensitive(button(page, 1)));
    click(button(page, 1));
    assert_eq!(hunk_label(page), "");
    // NULL texts: empty; one hunk
    open_texts(w.app, Some("one"), None, None, None, Some("x\n"), None);
    let page = &last_tab(&w);
    assert_eq!(stats(page), "+1  -0  · 1 hunk");
    assert_eq!(diff_pages_len(&w), 3);
    drop(nb);
    world_free(w);
}

fn files() {
    if no_display() {
        return;
    }
    let w = world();
    put("l.txt", LEFT.as_bytes());
    put("r.txt", RIGHT.as_bytes());
    let l = path_of("l.txt");
    let r = path_of("r.txt");
    open_files(w.app, Some(&l), None);
    open_files(w.app, None, Some(&r));
    assert_eq!(n_pages(&w), 1);
    open_files(w.app, Some(&l), Some(&r));
    let page = &last_tab(&w);
    assert_eq!(title(&w, page).as_deref(), Some("l.txt ↔ r.txt"));
    assert_eq!(header(page, false), l);
    assert_eq!(header(page, true), r);
    assert_eq!(stats(page), "+3  -2  · 2 hunks");
    assert!(visible(button(page, 5)));
    assert!(visible(button(page, 6)));

    // Refresh after a change on disk; F5
    put("r.txt", b"a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\nz\n");
    click(button(page, 5));
    assert_eq!(stats(page), "Comparing…");
    assert!(spy::wait(page));
    assert_eq!(stats(page), "+1  -0  · 1 hunk");
    put("r.txt", LEFT.as_bytes());
    assert!(key(page, gd::GDK_KEY_F5, 0));
    assert!(spy::wait(page));
    assert_eq!(stats(page), "Files are identical");
    put("r.txt", RIGHT.as_bytes());
    assert!(!key(page, gd::GDK_KEY_F5, gd::GDK_SHIFT_MASK));
    assert_eq!(stats(page), "Files are identical");
    assert!(key(page, gd::GDK_KEY_F5, 0));
    assert!(spy::wait(page));

    // Edit / Enter / double click: the file at the line of the cursor
    click(button(page, 6));
    assert_eq!(opened(), "[open r.txt]");
    assert_eq!(editor_line(&w, "r.txt"), 1); // row of hunk 1: line 2
    click(button(page, 1));
    assert!(key(page, gd::GDK_KEY_Return, 0));
    assert_eq!(editor_line(&w, "r.txt"), 11);
    // The left view focused: the left file, its line
    view(page, 0).grab_focus();
    assert!(key(page, gd::GDK_KEY_KP_Enter, 0));
    assert_eq!(editor_line(&w, "l.txt"), 11);
    // An added row on the left: the right line
    let lb = view(page, 0).buffer();
    lb.place_cursor(&lb.iter_at_line(12).unwrap());
    assert!(key(page, gd::GDK_KEY_Return, 0));
    assert_eq!(editor_line(&w, "l.txt"), 12);
    // Unified: the source line of the unified line
    toggle(button(page, 3));
    click(button(page, 1));
    let ub = view(page, 2).buffer();
    let mut it = ub.iter_at_mark(&ub.get_insert());
    it.forward_lines(2); // "@@", "a", then "- b": the left file
    ub.place_cursor(&it);
    assert!(key(page, gd::GDK_KEY_Return, 0));
    assert_eq!(editor_line(&w, "l.txt"), 1);
    it.forward_line(); // "+ B"
    ub.place_cursor(&it);
    assert!(key(page, gd::GDK_KEY_Return, 0));
    assert_eq!(editor_line(&w, "r.txt"), 1);
    it = ub.end_iter(); // the last line, "+ m": line 13 of the right file
    ub.place_cursor(&it);
    assert!(key(page, gd::GDK_KEY_Return, 0));
    assert_eq!(editor_line(&w, "r.txt"), 12);
    // Swapped: Edit opens the other side
    toggle(button(page, 2));
    click(button(page, 4));
    assert!(spy::wait(page));
    set_editor_line(&w, "l.txt", 200);
    set_editor_line(&w, "r.txt", 200);
    click(button(page, 6));
    assert_eq!(editor_line(&w, "l.txt"), 1);
    assert_eq!(editor_line(&w, "r.txt"), 200);

    // Errors
    let missing = path_of("missing.txt");
    open_files(w.app, Some(&missing), Some(&r));
    let page = &last_tab(&w);
    assert_eq!(stats(page), "Cannot read missing.txt");
    assert_text(page, 0, "Cannot read missing.txt");
    assert_text(page, 2, "Cannot read missing.txt");
    assert_eq!(hunk_label(page), "");
    put("bin.dat", b"\x00\x01\x02\x00\xff\xfe");
    let bin = path_of("bin.dat");
    open_files(w.app, Some(&l), Some(&bin));
    assert_eq!(stats(&last_tab(&w)), "bin.dat is a binary file: cannot compare as text");
    let big = vec![b'x'; 4 * 1024 * 1024 + 1];
    put("big.txt", &big);
    put("max.txt", &big[..4 * 1024 * 1024]);
    let bigp = path_of("big.txt");
    open_files(w.app, Some(&bigp), Some(&l));
    assert_eq!(stats(&last_tab(&w)), "big.txt is too large to compare");
    let maxp = path_of("max.txt");
    open_files(w.app, Some(&maxp), Some(&maxp));
    assert_eq!(stats(&last_tab(&w)), "Files are identical");
    let t = tmp();
    open_files(w.app, Some(&t), Some(&l));
    let base = std::path::Path::new(&t).file_name().unwrap().to_str().unwrap().to_string();
    assert_eq!(stats(&last_tab(&w)), format!("Cannot read {base}"));
    // Latin-1: converted
    put("lat.txt", b"caf\xe9 cr\xe8me br\xfbl\xe9\x65 na\xefve\n");
    let lat = path_of("lat.txt");
    open_files(w.app, Some(&lat), Some(&l));
    let page = &last_tab(&w);
    assert_text(page, 0, "café crème brûlée naïve\n\n\n\n\n\n\n\n\n\n\n");
    world_free(w);
}

fn git(repo: &str, a: &str, b: &str) {
    let status = std::process::Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com", "-C", repo, a, b])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("git");
    assert_eq!(status.code(), Some(0));
}

fn head() {
    if no_display() {
        return;
    }
    if glib::find_program_in_path("git").is_none() {
        skip("no git");
        return;
    }
    let w = world();
    let repo = path_of("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, "init", "-q");
    put("repo/f.txt", b"one\ntwo\nthree\n");
    git(&repo, "add", "f.txt");
    git(&repo, "commit", "-qminit");
    put("repo/f.txt", b"one\n2\nthree\nfour\n");
    let f = path_of("repo/f.txt");
    open_head(w.app, None, None);
    assert_eq!(n_pages(&w), 1);
    open_head(w.app, Some(&f), None);
    let page = &last_tab(&w);
    assert_eq!(title(&w, page).as_deref(), Some("f.txt (HEAD)"));
    assert_eq!(header(page, false), "f.txt (HEAD)");
    assert_eq!(header(page, true), "f.txt (Working Tree)");
    assert_eq!(stats(page), "+2  -1  · 2 hunks");
    assert_text(page, 0, "one\ntwo\nthree\n");
    assert_text(page, 1, "one\n2\nthree\nfour");
    assert!(visible(button(page, 5)));
    assert!(visible(button(page, 6)));
    // A change on disk, refreshed
    put("repo/f.txt", b"one\ntwo\nthree\n");
    assert!(key(page, gd::GDK_KEY_F5, 0));
    assert!(spy::wait(page));
    assert_eq!(stats(page), "Files are identical");
    // Edit: the working file (the HEAD side has no path), swapped too
    click(button(page, 4));
    assert!(spy::wait(page));
    assert_eq!(header(page, false), "f.txt (Working Tree)");
    click(button(page, 6));
    assert_eq!(opened(), "[open f.txt]");
    // A buffer's text
    open_head(w.app, Some(&f), Some("one\nthree\n"));
    let page = &last_tab(&w);
    assert_eq!(header(page, true), "f.txt (Buffer)");
    assert_eq!(stats(page), "+0  -1  · 1 hunk");
    // Outside a repository: an empty HEAD side
    put("out.txt", b"x\n");
    let out = path_of("out.txt");
    open_head(w.app, Some(&out), None);
    let page = &last_tab(&w);
    assert_eq!(stats(page), "+1  -0  · 1 hunk");
    assert_text(page, 0, "");
    // Not committed and gone: HEAD empty, the file unreadable
    let gone = path_of("repo/gone.txt");
    open_head(w.app, Some(&gone), None);
    assert_eq!(stats(&last_tab(&w)), "Cannot read gone.txt");
    world_free(w);
}

fn adj_of(v: TextView, vertical: bool) -> Adjustment {
    let sw: ScrolledWindow = to(parent(v));
    if vertical {
        sw.vadjustment()
    } else {
        sw.hadjustment()
    }
}

fn scroll() {
    if no_display() {
        return;
    }
    let w = world();
    let mut a = String::new();
    let mut b = String::new();
    for i in 0..400 {
        a.push_str(&format!("line {i} {}\n", if i % 50 == 0 { "x" } else { "" }));
        b.push_str(&format!(
            "line {i} {}\n",
            if i % 70 == 0 { "y and a much longer text to scroll across, wider than the view" } else { "" }
        ));
    }
    open_texts(w.app, Some("scroll"), None, Some(&a), None, Some(&b), None);
    let page = &last_tab(&w);
    let lv = adj_of(view(page, 0), true);
    let rv = adj_of(view(page, 1), true);
    let rh = adj_of(view(page, 1), false);
    let lh = adj_of(view(page, 0), false);
    // Laid out (polled)
    let done = || lv.upper() >= 1000.0 && rv.upper() >= 1000.0 && rh.upper() > rh.page_size();
    wait_for(Duration::from_secs(10), done);
    lv.set_value(500.0);
    assert_eq!(rv.value(), 500.0);
    rv.set_value(300.0);
    assert_eq!(lv.value(), 300.0);
    // Clamped to the other side's range
    rh.set_value(40.0);
    assert_eq!(lh.value(), 40.0f64.min(0.0f64.max(lh.upper() - lh.page_size())));
    world_free(w);
}

fn close_shown(app: App) -> bool {
    diff_tab_close_shown(app)
}

fn close() {
    if no_display() {
        return;
    }
    let w = world();
    assert!(!close_shown(w.app)); // no Diff tab
    open_texts(w.app, Some("one"), None, Some("a\n"), None, Some("b\n"), None);
    open_texts(w.app, Some("two"), None, Some("a\n"), None, Some("c\n"), None);
    let two = last_tab(&w);
    let one = nth_page(&w, 1);
    spy::wait(&one);
    // The focused one
    view(&one, 0).grab_focus();
    drop(one); // (a page held is not destroyed)
    assert!(close_shown(w.app));
    assert_eq!(n_pages(&w), 2);
    assert!(nth_page(&w, 1) == two);
    wait_for(Duration::from_secs(10), || diff_pages_len(&w) == 1);
    assert_eq!(diff_pages_len(&w), 1); // destroyed
                                       // Not focused: the page shown, once mapped
    w.other.grab_focus();
    set_page(&w, 1);
    wait_for(Duration::from_secs(10), || two.is_mapped());
    set_page(&w, 0);
    assert!(!close_shown(w.app)); // the preview page shown
    set_page(&w, 1);
    drop(two);
    assert!(close_shown(w.app));
    assert_eq!(n_pages(&w), 1);
    assert_eq!(diff_pages_len(&w), 0);
    // Hidden notebook page: not mapped, not closed
    open_texts(w.app, Some("three"), None, Some("a\n"), None, Some("b\n"), None);
    let three = last_tab(&w);
    w.other.grab_focus();
    parent(notebook(&w)).set_visible(false);
    spin(30);
    assert!(!close_shown(w.app));
    parent(notebook(&w)).set_visible(true);
    // Middle click on its tab
    let tab = tab_label(&w, &three);
    drop(three);
    release(&click_of(&tab, gd::GDK_BUTTON_MIDDLE), 1, 1.0, 1.0);
    assert_eq!(n_pages(&w), 1);
    spin(50);
    // Closed while comparing: nothing left to call
    for _ in 0..5 {
        open_texts(w.app, Some("busy"), None, Some("a\n"), None, Some("b\n"), None);
        notebook(&w).remove_page(Some(1));
    }
    spin(200);
    assert_eq!(n_pages(&w), 1);
    wait_for(Duration::from_secs(10), || diff_pages_len(&w) == 0);
    assert_eq!(diff_pages_len(&w), 0);
    // Its menu (Move, Close Tab): dismissed. The menu keeps the page
    // (editor_tab_menu's PageMenu) as long as GTK keeps the popover
    open_texts(w.app, Some("four"), None, Some("a\n"), None, Some("b\n"), None);
    let four = last_tab(&w);
    let tab = tab_label(&w, &four);
    wait_for(Duration::from_secs(10), || tab.width() > 0);
    press(&click_of(&tab, gd::GDK_BUTTON_SECONDARY), 1, 1.0, 1.0);
    spin(30);
    let pop = all_of::<Popover>(&tab).pop().expect("the menu");
    // Shown (its "closed" lets the page go)
    wait_for(Duration::from_secs(10), || pop.is_mapped());
    assert!(find_label(&pop, "Close Tab").and_then(ancestor::<Button>).is_some());
    // (its Close Tab is the menu's own, the editor_tab_menu suite: dismissed here)
    pop.popdown();
    spin(50);
    set_page(&w, 1);
    assert!(close_shown(w.app));
    assert_eq!(n_pages(&w), 1);
    wait_for(Duration::from_secs(1), || diff_pages_len(&w) <= 1);
    assert!(diff_pages_len(&w) <= 1);
    assert!(four.parent().is_none());
    world_free(w);
}

fn ws_page(w: &World, k: usize, i: usize) -> Widget {
    ws_pages(w, k).swap_remove(i)
}

fn workspaces() {
    if no_display() {
        return;
    }
    let w = world();
    open_texts(w.app, Some("one"), None, Some("a\n"), None, Some("b\n"), None);
    let one = last_tab(&w);
    open_texts(w.app, Some("two"), None, Some("a\n"), None, Some("c\n"), None);
    let two = last_tab(&w);
    assert_eq!(n_pages(&w), 3);
    diff_tab_workspace_hidden(&w.app.frame.notebook, ws(&w, 0));
    assert_eq!(n_pages(&w), 1);
    assert_eq!(ws_pages(&w, 0).len(), 2);
    assert!(ws_page(&w, 0, 0) == one);
    assert!(ws_page(&w, 0, 1) == two);
    assert_eq!(diff_pages_len(&w), 2); // still alive
    diff_tab_workspace_shown(&w.app.frame.notebook, ws(&w, 1)); // nothing kept there
    diff_tab_workspace_shown(&w.app.frame.notebook, ws(&w, 0));
    assert!(ws_pages(&w, 0).is_empty());
    assert_eq!(n_pages(&w), 3);
    let nb = notebook(&w);
    assert!(nth_page(&w, 1) == one);
    assert!(nth_page(&w, 2) == two);
    assert!(nb.tab_is_reorderable(&two));
    assert!(nb.tab_is_detachable(&two));
    assert_eq!(title(&w, &two).as_deref(), Some("two"));
    // Another workspace removed: the shown tabs stay
    w.app.workspaces.current.set(0);
    diff_tab_workspace_removed(w.app, ws(&w, 1));
    assert_eq!(n_pages(&w), 3);
    assert_eq!(n_pages(&w), 3);
    // The current one removed: its tabs go
    drop((one, two));
    diff_tab_workspace_removed(w.app, ws(&w, 0));
    assert_eq!(n_pages(&w), 1);
    assert!(ws_pages(&w, 0).is_empty());
    spin(20);
    assert_eq!(diff_pages_len(&w), 0);
    // Hidden tabs removed with their workspace
    open_texts(w.app, Some("three"), None, Some("a\n"), None, Some("b\n"), None);
    last_tab(&w);
    diff_tab_workspace_hidden(&w.app.frame.notebook, ws(&w, 0));
    w.app.workspaces.current.set(1);
    diff_tab_workspace_removed(w.app, ws(&w, 0));
    assert!(ws_pages(&w, 0).is_empty());
    assert_eq!(diff_pages_len(&w), 0);
    drop(nb);
    world_free(w);
}
