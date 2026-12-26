//! Unit tests of files_menu (rust/lookin/src/explorer/files_menu.rs) on a
//! folder of the test shown in the files view: the menu of a text file, a
//! binary, an HTML page (with a browser or not), a folder, the folder shown
//! ("." and below the rows), in a git repository; the key of "open in the
//! side panel" by the editor's mode; Compare with the file chosen; Undo when
//! a move can be undone; a file's kind as the preview read it; not in
//! another view. Its entries run (the comparisons open real Diff tabs,
//! support/diff_tab_spy.rs; the launcher of the default application
//! replaced, the hooks test_hooks::LAUNCH_FILE; built with WebKit, the
//! browser tab's engine is the stand-in module of the web_engine tests,
//! tests/fake-webkit/ok of the build folder; the terminal real, its shell a
//! fake, support/terminal_spy.rs; the files opened seen by the editor's open
//! hook); the mouse's back / forward buttons (the button pressed given by
//! the hook test_hooks::CLICK_BUTTON).
//! Needs a display: skipped without one.

use crate::support::app::{
    app_new, keep, label_page, new_window, notebook, notice, spin, text_view, viewer_box, with_tree,
};
use crate::support::display::no_display;
use crate::support::gui::{
    all_of, children, click as press_button, click_of, controllers, first, label_text, nth, press, visible,
};
use crate::support::{diff_tab_spy, setenv, terminal_spy, text, tmp_dir, Suite};
use gtk4::gdk::ffi::GDK_BUTTON_SECONDARY;
use gtk4::prelude::*;
use gtk4::ResponseType;
use gtk4::{glib, Button, Entry, GestureClick, Label, Orientation, Popover, ScrolledWindow, Separator, Widget, Window};
use lookin::core::app_events::app_events_subscribe;
use lookin::core::app_events::AppEvent;
use lookin::core::app_types::App;
use lookin::core::file_types::FileKind;
use lookin::core::vfs::{vfs_mount, vfs_unmount, SshTarget};
use lookin::core::view_modes::EditorMode;
use lookin::core::view_modes::SidebarView;
use lookin::editor::editor::editor_set_open_hook;
use lookin::explorer::bookmarks::bookmarks_init;
use lookin::explorer::file_list::on_tree_row_toggled;
use lookin::explorer::file_list_nav::reload_directory;
use lookin::explorer::file_moves::{file_moves_rename, file_moves_undo};
use lookin::explorer::files_menu::files_menu_attach;
use lookin::explorer::tree_nav::{tree_nav_selected_row, tree_nav_tree};
use lookin::preview::browser::{browser_available, browser_page_uri};
use lookin::preview::diff_tab::{diff_tab_select_for_compare, diff_tab_selected_for_compare};
use lookin::preview::preview_state;
use lookin::test_hooks::{LaunchDone, CLICK_BUTTON, LAUNCH_FILE};
use lookin::widgets::dialog::{window_overlay_new, AppDialog};
use std::cell::{Cell, RefCell};
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "files_menu",
    display: true,
    cases: &[("menus", menus), ("actions", actions), ("side_buttons", side_buttons)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    /// the folder of the test
    static ROOT: RefCell<String> = const { RefCell::new(String::new()) };
    /// the launcher's answer: 0 done, 1 dismissed, 2 no application
    static LAUNCH_ERROR: Cell<i32> = const { Cell::new(0) };
    /// the button pressed, None: GTK's
    static BUTTON: Cell<Option<u32>> = const { Cell::new(None) };
    static APP: Cell<Option<App>> = const { Cell::new(None) };
}

fn init() {
    setenv("LANGUAGE", "C");
    let root = tmp_dir("files_menu-XXXXXX").to_str().unwrap().to_string();
    setenv("HOME", &root);
    let data = format!("{root}/.data");
    setenv("XDG_DATA_HOME", &data);
    setenv("XDG_CONFIG_HOME", &data);
    ROOT.set(root);
    write_file("a.txt", b"text\n");
    write_file("page.html", b"<html></html>\n");
    write_file("data.bin", b"\x00\x01\x02\x00\xff\xfe"); // NULs: binary
    write_file("sub/s.txt", b"s\n");
    write_file("repo/r.txt", b"r\n");
    write_file("repo/d/x.txt", b"x\n");
    write_file("repo/.git/HEAD", b"ref: refs/heads/main\n");
    #[cfg(have_webkit)]
    setenv("LOOKINFILES_MODULEDIR", concat!(env!("LOOKIN_C_LIB_DIR"), "/tests/fake-webkit/ok"));
    LAUNCH_FILE.set(Some(fake_launch));
    CLICK_BUTTON.set(Some(fake_button));
}

fn fini() {
    LAUNCH_FILE.set(None);
    CLICK_BUTTON.set(None);
    let root = ROOT.with_borrow(String::clone);
    let _ = std::process::Command::new("rm").args(["-rf", &root]).status();
}

fn root() -> String {
    ROOT.with_borrow(String::clone)
}

fn at(r: &str) -> String {
    if r.is_empty() {
        root()
    } else {
        format!("{}/{r}", root())
    }
}

fn calls() -> String {
    CALLS.with_borrow(String::clone)
}

fn calls_push(s: &str) {
    CALLS.with_borrow_mut(|c| c.push_str(s));
}

fn calls_clear() {
    CALLS.with_borrow_mut(String::clear);
}

fn app() -> App {
    APP.get().expect("the application")
}

fn note(what: &str, path: Option<&str>) {
    let root = root();
    let rel = path.map(|p| p.strip_prefix(root.as_str()).unwrap_or(p));
    calls_push(&format!("[{what} {}]", rel.unwrap_or("-")));
}

/// The editor's open hook (a file without a tab): the file opened, as a
/// page of its own (nothing else done)
fn on_open(_app: App, name: Option<&[u8]>, full: &[u8], dedicated: bool) -> bool {
    let name = name.map_or("(null)".into(), String::from_utf8_lossy);
    if dedicated {
        calls_push(&format!("[side {name}]"));
        note("at", std::str::from_utf8(full).ok());
    } else {
        calls_push(&format!("[editor {name}]"));
    }
    true
}

/// The file selected for compare (the real one, no notice)
fn select_compare(path: Option<&str>) {
    // A throwaway app for the notice
    diff_tab_select_for_compare(app_new(), path.map(str::as_bytes));
}

/// In place of the launcher: the file noted, the answer of LAUNCH_ERROR
/// given from the main loop
fn fake_launch(file: &gtk4::gio::File, done: LaunchDone) {
    use gtk4::prelude::FileExt;
    note("launch", file.path().as_deref().and_then(|p| p.to_str()));
    let answer = match LAUNCH_ERROR.get() {
        1 => Err(glib::Error::new(gtk4::DialogError::Dismissed, "dismissed")),
        2 => Err(glib::Error::new(gtk4::gio::IOErrorEnum::NotSupported, "no application")),
        _ => Ok(()),
    };
    glib::idle_add_local_once(move || done(answer));
}

fn fake_button(gesture: &GestureClick) -> u32 {
    // GTK's: the press emitted by hand has none
    BUTTON.get().unwrap_or_else(|| gesture.current_button())
}

fn on_status(app: App) {
    calls_push(&format!("[notice {}]", notice(app).as_deref().unwrap_or("(null)")));
}

/// A dialog shown: its title noted, cancelled
fn answer(win: &Window) {
    for dialog in all_of::<AppDialog>(win).into_iter().filter(|d| visible(d)) {
        calls_push(&format!("[dialog {}]", nth::<Label>(&dialog, 0).text()));
        dialog.response(ResponseType::Cancel);
    }
}

fn write_file(rel: &str, text: &[u8]) {
    let p = at(rel);
    // (the C ignored failures here)
    use std::os::unix::fs::DirBuilderExt;
    let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(std::path::Path::new(&p).parent().unwrap());
    let _ = std::fs::write(&p, text);
}

fn show(rel: &str) {
    reload_directory(app(), at(rel).as_bytes());
    // The listing done (slow under a loaded machine), then drawn
    let mut i = 0;
    while i < 100 && (app().explorer.cancellable.is_set() || app().explorer.scan_pending.get()) {
        spin(50);
        i += 1;
    }
    spin(100);
}

fn setup() {
    if APP.get().is_none() {
        editor_set_open_hook(Some(on_open));
        let app = app_new();
        APP.set(Some(app));
        app.workspaces.count.set(1); // the folders' history
        with_tree(app);
        tree_nav_tree(app)
            .expect("a tree")
            .connect_row_toggled(move |_, row, open| on_tree_row_toggled(app, row, open));
        let viewer = viewer_box(app);
        keep(text_view(app));
        label_page(&notebook(app), "p", "Preview");
        // A hidden editor panel: Diff tabs open in the preview notebook
        let editor_box = gtk4::Box::new(Orientation::Vertical, 0);
        editor_box.set_visible(false);
        app.editors.panel.set(Some(editor_box.upcast_ref()));
        viewer.append(&editor_box);
        let bx = gtk4::Box::new(Orientation::Horizontal, 0);
        bx.append(&ScrolledWindow::builder().width_request(300).child(&tree_view()).build());
        bx.append(&viewer);
        let win = new_window(app);
        win.set_default_size(700, 600);
        win.set_child(Some(&window_overlay_new(Some(bx.upcast_ref()))));
        win.present();
        terminal_spy::setup(app);
        app_events_subscribe(app, AppEvent::StatusChanged, Some(on_status));
        bookmarks_init(app); // Bookmark…: its dialog
        let view = tree_view();
        app.explorer.tree_view.clear();
        files_menu_attach(app); // no tree: nothing
        app.explorer.tree_view.set(Some(&view));
        files_menu_attach(app);
        glib::timeout_add_local(Duration::from_millis(20), move || {
            answer(&win);
            glib::ControlFlow::Continue
        });
    }
    app().explorer.view.set(SidebarView::Files);
    app().explorer.show_hidden.set(false);
    app().editors.default_mode.set(EditorMode::Notepad);
    select_compare(None);
    LAUNCH_ERROR.set(0);
    show("");
    calls_clear();
}

fn tree_view() -> Widget {
    app().explorer.tree_view.get().unwrap()
}

fn popovers() -> Vec<Popover> {
    children(tree_view()).into_iter().filter_map(|c| c.downcast().ok()).collect()
}

fn popover() -> Option<Popover> {
    popovers().into_iter().rfind(|p| p.is_visible())
}

/// The y of the row named name in the tree (-1: none), looked for again
/// while the rows are being laid out
fn row_y(name: &str) -> f64 {
    for _ in 0..50 {
        let mut y = 1.0;
        while y < 560.0 {
            let row = tree_nav_tree(app()).expect("a tree").row_at(30.0, y);
            let found = row.is_some_and(|row| row.name() == name);
            if found {
                return y;
            }
            y += 2.0;
        }
        spin(100);
    }
    -1.0
}

fn collect(w: &Widget, s: &mut String) {
    if w.is::<Separator>() {
        s.push_str("|-");
    }
    if let Some(button) = w.downcast_ref::<Button>() {
        let labels = children(button.child().unwrap());
        s.push_str(&format!("|{}", label_text(&labels[0])));
        if let Some(key) = labels.get(1) {
            s.push_str(&format!(" ({})", label_text(key)));
        }
        return;
    }
    for c in children(w) {
        collect(&c, s);
    }
}

/// The menu at the row name (None: below the rows): its entries "|label
/// (key)", separators "|-"; None without a menu. Left open.
fn menu_at(name: Option<&str>) -> Option<String> {
    let y = name.map_or(550.0, row_y);
    assert!(y >= 0.0);
    press(&click_of(tree_view(), GDK_BUTTON_SECONDARY), 1, 30.0, y);
    spin(30);
    let mut s = String::new();
    collect(popover()?.upcast_ref(), &mut s);
    Some(s)
}

fn popdown() {
    popover().expect("the menu").popdown();
}

fn assert_menu(name: Option<&str>, expected: &str) {
    assert_eq!(menu_at(name).as_deref(), Some(expected));
    popdown();
    spin(30);
}

/// The folder field of the Deep Search tab (the real deep_search_tab),
/// relative to the test's folder; "-" without the tab
fn deep_folder() -> String {
    let Some(page) = app().pages.deep_search.get() else { return "-".to_string() };
    let text = nth::<Entry>(page, 0).text();
    text.strip_prefix(root().as_str()).unwrap_or(&text).to_string()
}

/// The entry label of the menu at name clicked: what it did
fn click(name: Option<&str>, label: &str) {
    let _ = menu_at(name);
    let pop = popover().expect("the menu");
    let button = all_of::<Button>(&pop).into_iter().find(|b| label_text(first(b.child().unwrap())) == label);
    calls_clear();
    press_button(button.unwrap_or_else(|| panic!("no entry {label}")));
    assert!(!visible(&pop)); // closed first, the entry run after
    spin(100);
}

fn selected_name() -> Option<String> {
    tree_nav_selected_row(app()).map(|row| row.name())
}

fn set_mode(mode: EditorMode) {
    app().editors.default_mode.set(mode);
}

fn base_dir() -> String {
    text(&app().explorer.base_dir).unwrap_or_else(|| "(null)".to_string())
}

fn n_pages() -> u32 {
    notebook(app()).n_pages()
}

const FOLDER_MENU: &str = "|New File… (a)|New Folder… (Shift+A)|-|Open Terminal Here|Disk Usage (Shift+S)|\
                           Search Here (Shift+F)|Bookmark… (Ctrl+D)|-|Copy Name|Copy Path";
const TAIL: &str = "|-|Rename… (F2)|Move to Trash… (Delete)|-|Copy Name|Copy Path";

fn menus() {
    if no_display() {
        return;
    }
    setup();
    let text = format!("|Open (Enter / e)|Open in Side Panel{TAIL}|-|Select for Compare|-|Bookmark… (Ctrl+D)");
    assert_menu(Some("a.txt"), &text);
    assert_eq!(selected_name().as_deref(), Some("a.txt"));
    let binary = format!("|Open (Enter)|Open With Default App{TAIL}|-|Bookmark… (Ctrl+D)");
    assert_menu(Some("data.bin"), &binary);
    // The kind the preview read for the file it shows (the real
    // preview_state): a text
    let path = tree_nav_selected_row(app()).expect("a selection").path();
    preview_state::set_file(app(), Some(path.as_bytes()), Some(b"data.bin"));
    preview_state::set_detected(app(), FileKind::Text, None, None);
    let shown = format!("|Open (Enter / e)|Open in Side Panel{TAIL}|-|Select for Compare|-|Bookmark… (Ctrl+D)");
    assert_menu(Some("data.bin"), &shown);
    preview_state::set_file(app(), None, None);
    // An HTML page: in a browser tab when there are browser tabs
    if browser_available() {
        assert_menu(
            Some("page.html"),
            "|Open (Enter / e)|Open in Side Panel|Open in Browser Tab|-|Rename… (F2)|\
                     Move to Trash… (Delete)|-|Copy Name|Copy Path|-|Select for Compare|-|Bookmark… (Ctrl+D)",
        );
    } else {
        assert_menu(
            Some("page.html"),
            "|Open (Enter / e)|Open in Side Panel|-|Rename… (F2)|Move to Trash… (Delete)|-|\
                     Copy Name|Copy Path|-|Select for Compare|-|Bookmark… (Ctrl+D)",
        );
    }
    assert_menu(Some("data.bin"), &binary); // not an HTML page
    assert_menu(
        Some("sub"),
        "|Open (Enter)|Open Terminal Here|Disk Usage (Shift+S)|Search Here (Shift+F)|-|\
                              Rename… (F2)|Move to Trash… (Delete)|-|Copy Name|Copy Path|-|Bookmark… (Ctrl+D)",
    );
    // Below the rows, ".": the folder shown's; nothing selected below
    assert_menu(None, FOLDER_MENU);
    assert_eq!(selected_name(), None);
    app().explorer.show_hidden.set(true);
    show("");
    assert_menu(Some("."), FOLDER_MENU);
    assert_eq!(selected_name().as_deref(), Some("."));
    // The side panel's key by the mode
    set_mode(EditorMode::Vim);
    assert!(menu_at(Some("a.txt")).unwrap().contains("|Open in Side Panel (t)|"));
    popdown();
    set_mode(EditorMode::Orgmode);
    assert!(menu_at(Some("a.txt")).unwrap().contains("|Open in Side Panel (C-o)|"));
    popdown();
    // Compare with the file chosen, not itself
    let other = at("sub/s.txt");
    select_compare(Some(&other));
    assert!(menu_at(Some("a.txt")).unwrap().contains("|Select for Compare|Compare with “s.txt”|-|"));
    popdown();
    let this = at("a.txt");
    select_compare(Some(&this));
    assert!(!menu_at(Some("a.txt")).unwrap().contains("Compare with"));
    popdown();
    select_compare(None);
    // In a git repository
    show("repo");
    assert_menu(
        Some("r.txt"),
        "|Open (Enter / e)|Open in Side Panel (C-o)|-|Rename… (F2)|Move to Trash… (Delete)|-|\
                                Copy Name|Copy Git Relative Path|Copy Path|-|Select for Compare|Compare with HEAD|-|\
                                Git History|-|Bookmark… (Ctrl+D)",
    );
    assert_menu(
        None,
        "|New File… (a)|New Folder… (Shift+A)|-|Open Terminal Here|Disk Usage (Shift+S)|\
                       Search Here (Shift+F)|Bookmark… (Ctrl+D)|-|Copy Name|Copy Git Relative Path|Copy Path",
    );
    // A move to undo
    let (from, to) = (at("repo/m1"), at("repo/m2"));
    // (the C ignored the result)
    let _ = std::fs::write(&from, "m");
    assert!(file_moves_rename(app(), from.as_bytes(), to.as_bytes()).is_ok());
    assert!(menu_at(None).unwrap().ends_with("|Copy Path|-|Undo (u)"));
    popdown();
    drop(file_moves_undo(app()));
    // The popovers closed go away
    spin(50);
    assert_eq!(popovers().len(), 0);
    // Another view: no menu
    app().explorer.view.set(SidebarView::Remote);
    assert_eq!(menu_at(Some("r.txt")), None);
}

fn actions() {
    if no_display() {
        return;
    }
    setup();
    click(Some("a.txt"), "Open");
    assert_eq!(calls(), "[editor a.txt]");
    click(Some("a.txt"), "Open in Side Panel");
    assert_eq!(calls(), "[side a.txt][at /a.txt]");
    click(Some("data.bin"), "Open With Default App");
    assert_eq!(calls(), "[launch /data.bin]");
    LAUNCH_ERROR.set(1);
    click(Some("data.bin"), "Open With Default App");
    assert_eq!(calls(), "[launch /data.bin]");
    LAUNCH_ERROR.set(2);
    click(Some("data.bin"), "Open With Default App");
    assert_eq!(calls(), "[launch /data.bin][notice Cannot open with the default application: no application]");
    // On a remote machine: refused
    let target = SshTarget::new(b"files-menu-test-host", None, 0, None);
    vfs_mount(root().as_bytes(), &target, Some(b"/srv"));
    click(Some("data.bin"), "Open With Default App");
    vfs_unmount(root().as_bytes());
    assert_eq!(calls(), "[notice Opening with another application is not available on a remote machine yet]");
    if browser_available() {
        let n = n_pages();
        click(Some("page.html"), "Open in Browser Tab");
        assert_eq!(n_pages(), n + 1);
        let page = notebook(app()).nth_page(Some(n)).unwrap();
        let uri = String::from_utf8(browser_page_uri(&page).unwrap()).unwrap();
        assert!(uri.starts_with("file:///") && uri.ends_with("/page.html"), "{uri}");
        notebook(app()).remove_page(Some(n));
        assert_eq!(calls(), "[notice fake view 1]"); // the stand-in's notice
        calls_clear();
    }
    click(Some("a.txt"), "Rename…");
    assert_eq!(calls(), "[dialog Rename File]");
    click(Some("a.txt"), "Move to Trash…");
    assert_eq!(calls(), "[dialog Delete File]");
    click(Some("a.txt"), "Copy Name");
    assert_eq!(calls(), "[notice Copied “a.txt”]");
    click(Some("a.txt"), "Copy Path");
    assert_eq!(calls(), format!("[notice Copied “{}/a.txt”]", root()));
    click(Some("a.txt"), "Bookmark…");
    assert_eq!(calls(), "[dialog Add Bookmark]");
    click(Some("a.txt"), "Select for Compare");
    assert_eq!(calls(), "[notice Selected “a.txt” for compare]");
    let this = at("a.txt");
    assert_eq!(diff_tab_selected_for_compare().as_deref(), Some(this.as_bytes()));
    let other = at("sub/s.txt");
    select_compare(Some(&other));
    click(Some("a.txt"), "Compare with “s.txt”");
    let mut out = calls();
    assert!(diff_tab_spy::take(&app().frame.window.get().unwrap(), &mut out));
    assert_eq!(out, format!("[diff s.txt ↔ a.txt|{other}|{this}|+1  -1  · 1 hunk|s|text]"));
    click(Some("sub"), "Open Terminal Here");
    assert_eq!(calls(), "");
    #[cfg(have_vte)]
    {
        note("terminal in", terminal_spy::next().as_deref());
        assert_eq!(calls(), "[terminal in /sub]");
    }
    click(Some("sub"), "Search Here");
    assert_eq!(calls(), "");
    assert_eq!(deep_folder(), "/sub");
    click(Some("sub"), "Open");
    let row = tree_nav_selected_row(app()).expect("a selection");
    assert!(tree_nav_tree(app()).expect("a tree").is_expanded(&row));
    let pages = n_pages();
    click(Some("sub"), "Disk Usage");
    assert_eq!(n_pages(), pages + 1);
    // The folder shown's menu: on the folder
    click(None, "Open Terminal Here");
    assert_eq!(calls(), "");
    #[cfg(have_vte)]
    {
        note("terminal in", terminal_spy::next().as_deref());
        assert_eq!(calls(), "[terminal in ]");
    }
    click(None, "Search Here");
    assert_eq!(calls(), "");
    assert_eq!(deep_folder(), "");
    click(None, "Copy Name");
    let base = std::path::Path::new(&root()).file_name().unwrap().to_str().unwrap().to_string();
    assert_eq!(calls(), format!("[notice Copied “{base}”]"));
    click(None, "New File…");
    assert_eq!(calls(), "[dialog New File]");
    click(None, "New Folder…");
    assert_eq!(calls(), "[dialog New Folder]");
    // In the repository
    show("repo");
    click(Some("r.txt"), "Compare with HEAD");
    let mut out = calls();
    assert!(diff_tab_spy::take(&app().frame.window.get().unwrap(), &mut out));
    assert_eq!(out, "[diff r.txt (HEAD)|r.txt (HEAD)|r.txt (Working Tree)|+1  -0  · 1 hunk||r]");
    click(Some("r.txt"), "Copy Git Relative Path");
    assert_eq!(calls(), "[notice Copied “r.txt”]");
    show("repo/d");
    click(Some("x.txt"), "Copy Git Relative Path");
    assert_eq!(calls(), "[notice Copied “d/x.txt”]");
    show("repo");
    click(Some("r.txt"), "Git History");
    assert_eq!(calls(), ""); // no Git tab here
                             // Undo
    let (from, to) = (at("repo/m1"), at("repo/m2"));
    // (the C ignored the result)
    let _ = std::fs::write(&from, "m");
    assert!(file_moves_rename(app(), from.as_bytes(), to.as_bytes()).is_ok());
    click(None, "Undo");
    assert_eq!(calls(), "[notice Renamed back to “m1”]");
    assert!(std::path::Path::new(&from).exists());
    let _ = std::fs::remove_file(&from);
}

fn press_side(side: &GestureClick) {
    press(side, 1, 10.0, 10.0);
}

fn side_buttons() {
    if no_display() {
        return;
    }
    setup();
    show("sub");
    let side =
        controllers::<GestureClick>(tree_view()).into_iter().rfind(|g| g.button() == 0).expect("the side buttons");
    BUTTON.set(Some(8));
    press_side(&side);
    assert_eq!(base_dir(), root());
    BUTTON.set(Some(9));
    press_side(&side);
    assert!(base_dir().ends_with("/sub"));
    calls_clear();
    press_side(&side);
    assert_eq!(calls(), "[notice No later folder]");
    // Another button: left to the others
    calls_clear();
    BUTTON.set(Some(2));
    press_side(&side);
    assert_eq!(calls(), "");
    assert!(base_dir().ends_with("/sub"));
    BUTTON.set(None);
}
