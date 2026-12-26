//! Unit tests of bookmarks (rust/lookin/src/explorer/bookmarks.rs and
//! bookmarks_menu.rs) with the configuration in a folder of the test: the
//! bookmarks file read (folders nested and expanded again, links with
//! their location, a malformed file kept up to the error, the legacy flat
//! file imported), the rows of the view, links added in the folder last
//! used or chosen by index, the folder names for a dropdown, a folder
//! expanded or collapsed saved, move, sort, collapse / expand all, delete
//! with its question answered (a saved workspace's file removed with its
//! link), edit with its dialog (renamed, moved to another folder), the keys
//! of the view, and Enter on a folder, a saved workspace, a missing
//! location and a folder on disk; built with WebKit, a web page in a
//! browser tab (the engine the stand-in module of web_engine,
//! tests/fake-webkit/ok of the build folder), else with the default application. The
//! default application is replaced (the hook
//! test_hooks::LAUNCH_DEFAULT_FOR_URI).
//! Needs a display: skipped without one.

use crate::support::app::{app_new, keep, new_notebook, notebook, spin, text_view, with_tree};
use crate::support::display::no_display;
use crate::support::gui::{all_of, markup_text, nth, visible};
use crate::support::{assert_expected_messages, expect_message, setenv, tmp_dir, Suite};
use crate::support::{gdk_key, gdk_mods};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::ResponseType;
use gtk4::{glib, DropDown, Entry, Window};
use lookin::core::app_events::app_events_subscribe;
use lookin::core::app_events::AppEvent;
use lookin::core::app_types::App;
use lookin::core::nav_keys::NavPrefix;
use lookin::core::view_modes::SidebarView;
use lookin::explorer::bookmarks::{
    bookmarks_add, bookmarks_add_fixed_at, bookmarks_add_from_context, bookmarks_add_requested, bookmarks_add_session,
    bookmarks_any_expanded, bookmarks_delete_selected, bookmarks_edit_selected, bookmarks_folder_names, bookmarks_free,
    bookmarks_init, bookmarks_loaded, bookmarks_move_selected, bookmarks_refresh, bookmarks_toggle_collapse_expand,
    bookmarks_toggle_sort,
};
use lookin::explorer::bookmarks_menu::{bookmarks_activate_selected, bookmarks_handle_key};
use lookin::explorer::explorer_row::RowObj;
use lookin::explorer::explorer_tree::ExplorerTreeObj;
use lookin::explorer::file_list::on_tree_row_toggled;
use lookin::explorer::file_list_nav::cancel_listing_scans;
use lookin::explorer::tree_nav::{tree_nav_select, tree_nav_selected_row, tree_nav_tree};
use lookin::preview::browser::{browser_available, browser_page_uri};
use lookin::test_hooks::LAUNCH_DEFAULT_FOR_URI;
use lookin::widgets::dialog::{window_overlay_new, AppDialog};
use lookin::workspace::session_store::session_snapshot_path;
use std::cell::{Cell, RefCell};
use std::os::unix::fs::DirBuilderExt;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "bookmarks",
    display: true,
    cases: &[
        ("load", load),
        ("add", add),
        ("edit", edit),
        ("delete", delete),
        ("keys_and_activate", keys_and_activate),
    ],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    /// the folder of the test
    static ROOT: RefCell<String> = const { RefCell::new(String::new()) };
    static APP: Cell<Option<App>> = const { Cell::new(None) };
    /// The next dialogs' answers: "o" OK, "c" Cancel, "r" Remove; a name
    /// typed first with "n<name>;", a location with "t<location>;", a
    /// folder chosen with "f<index>;"
    static SCRIPT: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    setenv("LANGUAGE", "C");
    let root = tmp_dir("bookmarks-XXXXXX").to_str().unwrap().to_string();
    setenv("HOME", &root);
    let data = format!("{root}/data");
    setenv("XDG_DATA_HOME", &data);
    setenv("XDG_CONFIG_HOME", &data);
    #[cfg(have_webkit)]
    setenv("LOOKINFILES_MODULEDIR", concat!(env!("LOOKIN_C_LIB_DIR"), "/tests/fake-webkit/ok"));
    ROOT.set(root);
    LAUNCH_DEFAULT_FOR_URI.set(Some(fake_launch));
}

fn fini() {
    LAUNCH_DEFAULT_FOR_URI.set(None);
    let root = ROOT.with_borrow(String::clone);
    let _ = std::fs::remove_dir_all(&root);
}

/// In place of the default application: the call recorded
fn fake_launch(uri: &str) -> Result<(), glib::Error> {
    calls_push(&format!("[launch {uri}]"));
    Ok(())
}

fn on_chrome(_app: App) {
    calls_push("[chrome]");
}

fn on_open_ws(app: App) {
    let target = crate::support::text(&app.requests.session_open).as_deref().unwrap_or("(null)").to_string();
    calls_push(&format!("[open ws {target}]"));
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

fn tree() -> ExplorerTreeObj {
    tree_nav_tree(app()).expect("a tree")
}

fn set_script(s: &str) {
    SCRIPT.set(s.to_string());
}

fn answer(win: &Window) {
    let script = SCRIPT.with_borrow(String::clone);
    let Some(dialog) = all_of::<AppDialog>(win).into_iter().find(|d| visible(d)) else { return };
    if script.is_empty() {
        return;
    }
    let mut rest = script.as_str();
    while rest.starts_with(['n', 't', 'f']) {
        let (typed, after) = rest.split_once(';').unwrap();
        let arg = &typed[1..];
        match typed.as_bytes()[0] {
            b'n' => nth::<Entry>(&dialog, 0).set_text(arg),
            b't' => nth::<Entry>(&dialog, 1).set_text(arg),
            _ => nth::<DropDown>(&dialog, 0).set_selected(arg.parse().unwrap()),
        }
        rest = after;
    }
    let resp = match rest.as_bytes()[0] {
        b'o' => ResponseType::Ok,
        b'r' => ResponseType::Reject,
        _ => ResponseType::Cancel,
    };
    SCRIPT.set(rest[1..].to_string());
    dialog.response(resp);
}

fn at(r: &str) -> String {
    ROOT.with_borrow(|root| format!("{root}/{r}"))
}

fn config_file(name: &str) -> String {
    let dir = lookin::core::app_paths::app_config_path().to_str().unwrap().to_string();
    // (the C ignored the result)
    let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir);
    format!("{dir}/{name}")
}

fn write_config(name: &str, text: Option<&str>) {
    let p = config_file(name);
    // (the C ignored failures here)
    match text {
        Some(t) => {
            let _ = std::fs::write(&p, t);
        }
        None => {
            let _ = std::fs::remove_file(&p);
        }
    }
}

fn read_config(name: &str) -> String {
    std::fs::read_to_string(config_file(name)).unwrap_or_else(|_| "(none)".to_string())
}

fn root_row() -> RowObj {
    tree().root()
}

fn is_expanded(row: &RowObj) -> bool {
    tree().is_expanded(row)
}

fn set_expanded(row: &RowObj, expanded: bool) {
    tree().set_expanded(row, expanded);
}

/// The rows: " name" (a folder "name/", its count "(2)", expanded "+{...}",
/// a link's location "<loc>")
fn rows_text(s: &mut String, parent: &RowObj) {
    let root = ROOT.with_borrow(String::clone);
    let n = parent.n_children();
    for i in 0..n {
        let c = parent.child(i).expect("a child");
        let folder = c.is("bm_folder");
        s.push_str(&format!(" {}{}", c.label(), if folder { "/" } else { "" }));
        if !c.badge().is_empty() {
            let plain = markup_text(&c.badge());
            let loc = match plain.strip_prefix(root.as_str()) {
                Some(r) => format!("~{r}"),
                None => plain,
            };
            s.push_str(&if folder { format!("({loc})") } else { format!("<{loc}>") });
        }
        if is_expanded(&c) {
            s.push_str("+{");
            rows_text(s, &c);
            s.push_str(" }");
        }
    }
}

fn assert_rows(expected: &str) {
    let mut s = String::new();
    rows_text(&mut s, &root_row());
    assert_eq!(s, expected);
}

fn find_in(parent: &RowObj, label: &str) -> Option<RowObj> {
    parent.find(&mut |c| c.label() == label)
}

fn find_label(label: &str) -> RowObj {
    find_in(&root_row(), label).expect("a row of that label")
}

fn has_label(label: &str) -> bool {
    find_in(&root_row(), label).is_some()
}

fn select_label(label: &str) {
    let row = find_label(label);
    tree_nav_select(app(), &row);
}

fn selected() -> String {
    tree_nav_selected_row(app()).map_or("-".to_string(), |row| row.label())
}

/// The folder names offered by a dropdown, and the default index
fn folder_names() -> (String, u32) {
    let (names, def) = bookmarks_folder_names(app());
    (names.join("|"), def)
}

/// The view on the bookmarks file text (None: none)
fn setup(xml: Option<&str>) {
    if APP.get().is_none() {
        let app = app_new();
        APP.set(Some(app));
        app.workspaces.count.set(1);
        with_tree(app);
        tree().connect_row_toggled(move |_, row, open| on_tree_row_toggled(app, row, open));
        keep(text_view(app));
        keep(new_notebook(app)); // browser tabs
        let scroll = gtk4::ScrolledWindow::builder().child(&tree().widget()).build();
        let win = Window::builder().default_width(600).default_height(900).build();
        win.set_child(Some(&window_overlay_new(Some(scroll.upcast_ref()))));
        win.present();
        app.frame.window.set(Some(&win));
        app_events_subscribe(app, AppEvent::ChromeChanged, Some(on_chrome));
        app_events_subscribe(app, AppEvent::OpenWorkspaceBookmark, Some(on_open_ws));
        glib::timeout_add_local(Duration::from_millis(20), move || {
            answer(&win);
            glib::ControlFlow::Continue
        });
    }
    let app = app();
    tree().unselect_all(); // else selected again (by its id)
    bookmarks_free(app);
    write_config("bookmarks", None);
    write_config("bookmarks.xml", xml);
    app.explorer.base_dir.set(Some(ROOT.with_borrow(String::clone).as_bytes()));
    app.explorer.view.set(SidebarView::Bookmarks);
    bookmarks_init(app);
    bookmarks_refresh(app);
    spin(50);
    calls_clear();
}

const XML: &str = "<bookmarks version=\"2\">\n\
                   <folder name=\"Work\" icon=\"starred\" expanded=\"true\">\n  \
                   <bookmark name=\"Docs\" target=\"ROOT/docs\"/>\n  \
                   <folder name=\"Inner\"/>\n\
                   </folder>\n\
                   <folder name=\"Shut\" expanded=\"false\"><bookmark name=\"Web\" target=\"https://example.org/\"/></folder>\n\
                   <bookmark target=\"ROOT/notes.txt\"/>\n\
                   <bookmark name=\"Saved\" target=\"lookinfiles-session://0123abcd\"/>\n\
                   </bookmarks>\n";

fn setup_sample() {
    let xml = XML.replace("ROOT", &ROOT.with_borrow(String::clone));
    setup(Some(&xml));
}

fn load() {
    if no_display() {
        return;
    }
    setup(None);
    assert!(bookmarks_loaded(app()));
    assert_rows(" No bookmarks yet — press a or Ctrl+D to add one");
    setup_sample();
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/ } Shut/(1) notes.txt<~/notes.txt> Saved<Saved workspace>");
    let inner = find_label("Inner");
    assert_eq!(inner.glyph(), "folder");
    assert_eq!(find_label("Work").glyph(), "starred");
    set_expanded(&inner, true);
    assert_rows(
        " Work/(2)+{ Docs<~/docs> Inner/+{   (empty) } } Shut/(1) notes.txt<~/notes.txt> Saved<Saved workspace>",
    );
    // A folder expanded inside a collapsed one: some expanded
    set_expanded(&find_label("Work"), false);
    assert!(bookmarks_any_expanded(app()));
    // Malformed: what came before the error kept
    expect_message(
        None,
        glib::ffi::G_LOG_LEVEL_WARNING,
        "Bookmarks file *malformed; entries after the error were skipped",
    );
    setup(Some("<bookmarks><folder name=\"A\"><bookmark name=\"x\" target=\"/x\"/></folder><oops></bookmarks>"));
    assert_expected_messages();
    assert_rows(" A/(1)");
    // The legacy flat file: imported (a link twice once), then saved
    bookmarks_free(app());
    write_config("bookmarks.xml", None);
    write_config("bookmarks", Some("BM::Old\n  /tmp  \n\n/tmp\n/etc\n"));
    bookmarks_init(app());
    bookmarks_refresh(app());
    assert_rows(" Old/ tmp</tmp> etc</etc>");
    assert_eq!(
        read_config("bookmarks.xml"),
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<bookmarks version=\"2\">\n  \
                <folder name=\"Old\" icon=\"folder\" expanded=\"false\"/>\n  \
                <bookmark name=\"tmp\" target=\"/tmp\"/>\n  \
                <bookmark name=\"etc\" target=\"/etc\"/>\n</bookmarks>\n"
    );
    bookmarks_free(app());
    assert!(!bookmarks_loaded(app()));
    bookmarks_free(app());
}

fn add() {
    if no_display() {
        return;
    }
    setup_sample();
    let (joined, def) = folder_names();
    assert_eq!(joined, "Bookmarks (top level)|    Work|        Inner|    Shut");
    assert_eq!(def, 1); // the first row selected: Work
    select_label("notes.txt");
    assert_eq!(folder_names().1, 0);
    // Selected in a folder: that folder by default
    select_label("Docs");
    assert_eq!(folder_names().1, 1);
    let app = app();
    bookmarks_add_fixed_at(app, b"Search", b"lookinfiles-search://deadbeef", 3);
    assert_rows(
        " Work/(2)+{ Docs<~/docs> Inner/ } Shut/(2)+{ Web<https://example.org/> Search<Saved search> } \
                 notes.txt<~/notes.txt> Saved<Saved workspace>",
    );
    assert_eq!(selected(), "Search");
    // From another view: in the folder last used (expanded then)
    set_expanded(&find_label("Shut"), false);
    app.explorer.view.set(SidebarView::Files);
    bookmarks_add_session(app, b"Desk", b"lookinfiles-session://0a0b0c0d");
    assert_eq!(folder_names().1, 3);
    app.explorer.view.set(SidebarView::Bookmarks);
    bookmarks_refresh(app);
    assert_rows(
        " Work/(2)+{ Docs<~/docs> Inner/ } Shut/(3)+{ Web<https://example.org/> Search<Saved search> \
                 Desk<Saved workspace> } notes.txt<~/notes.txt> Saved<Saved workspace>",
    );
    // Out of range: the top level
    bookmarks_add_fixed_at(app, b"Top", b"lookinfiles-search://00ff00ff", 99);
    assert_eq!(selected(), "Top");
    // Through the dialog: named, in the second folder
    set_script("nMine;f2;o");
    bookmarks_add(app);
    assert_rows(
        " Work/(2)+{ Docs<~/docs> Inner/(1)+{ Mine<~> } } Shut/(3)+{ Web<https://example.org/> \
                 Search<Saved search> Desk<Saved workspace> } notes.txt<~/notes.txt> Saved<Saved workspace> \
                 Top<Saved search>",
    );
    // Ctrl+D on a location already bookmarked: its edit dialog
    set_script("nYours;o");
    app.explorer.view.set(SidebarView::Files);
    bookmarks_add_from_context(app);
    app.explorer.view.set(SidebarView::Bookmarks);
    bookmarks_refresh(app);
    assert!(has_label("Yours"));
    assert!(!has_label("Mine"));
    // The request of AppEvent::AddBookmark: cancelled
    set_script("c");
    app.requests.bookmark_target.set(Some(b"https://new.example/"));
    app.requests.bookmark_name.set(Some(b"New"));
    bookmarks_add_requested(app);
    assert!(!app.requests.bookmark_target.is_set());
    assert!(!app.requests.bookmark_name.is_set());
    assert!(!has_label("New"));
    // A saved workspace from the bookmarks view: in the folder of the
    // selection
    select_label("Docs");
    bookmarks_add_session(app, b"Here", b"lookinfiles-session://0e0e0e0e");
    assert_eq!(selected(), "Here");
    assert_eq!(tree_nav_selected_row(app).and_then(|r| r.parent()), Some(find_label("Work")));
}

fn edit() {
    if no_display() {
        return;
    }
    setup_sample();
    let app = app();
    // A folder collapsed by hand: saved
    set_expanded(&find_label("Work"), false);
    assert!(read_config("bookmarks.xml").contains("<folder name=\"Work\" icon=\"starred\" expanded=\"false\">"));
    assert!(!bookmarks_any_expanded(app));
    bookmarks_toggle_collapse_expand(app);
    assert!(bookmarks_any_expanded(app));
    assert!(read_config("bookmarks.xml").contains("<folder name=\"Work\" icon=\"starred\" expanded=\"true\">"));
    assert_rows(
        " Work/(2)+{ Docs<~/docs> Inner/+{   (empty) } } Shut/(1)+{ Web<https://example.org/> } \
                 notes.txt<~/notes.txt> Saved<Saved workspace>",
    );
    // Collapsed all: the selection on its top folder
    select_label("Web");
    bookmarks_toggle_collapse_expand(app);
    assert_eq!(selected(), "Shut");
    // Moved, sorted (folders first)
    select_label("notes.txt");
    bookmarks_move_selected(app, -1);
    assert_rows(" Work/(2) notes.txt<~/notes.txt> Shut/(1) Saved<Saved workspace>");
    bookmarks_move_selected(app, -1);
    bookmarks_move_selected(app, -1); // the first: stays
    assert_rows(" notes.txt<~/notes.txt> Work/(2) Shut/(1) Saved<Saved workspace>");
    assert_eq!(selected(), "notes.txt");
    bookmarks_toggle_sort(app); // the first: Z–A
    assert_rows(" Work/(2) Shut/(1) Saved<Saved workspace> notes.txt<~/notes.txt>");
    bookmarks_toggle_sort(app);
    assert_rows(" Shut/(1) Work/(2) notes.txt<~/notes.txt> Saved<Saved workspace>");
    // Edited: renamed and moved into a folder (expanded then)
    select_label("notes.txt");
    set_script(&format!("nNotes;t{};f1;o", at("other.txt")));
    bookmarks_edit_selected(app);
    assert_rows(" Shut/(2)+{ Web<https://example.org/> Notes<~/other.txt> } Work/(2) Saved<Saved workspace>");
    assert_eq!(selected(), "Notes");
    // Removed from its edit dialog
    set_script("r");
    bookmarks_edit_selected(app);
    assert_rows(" Shut/(1)+{ Web<https://example.org/> } Work/(2) Saved<Saved workspace>");
    assert_eq!(selected(), "Web");
}

fn delete() {
    if no_display() {
        return;
    }
    setup_sample();
    let app = app();
    let snapshot = String::from_utf8(session_snapshot_path(b"0123abcd").unwrap()).unwrap();
    let dir = std::path::Path::new(&snapshot).parent().unwrap().to_path_buf();
    // (the C ignored the results)
    let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir);
    let _ = std::fs::write(&snapshot, "x");
    // Refused: kept
    select_label("Saved");
    set_script("c");
    bookmarks_delete_selected(app);
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/ } Shut/(1) notes.txt<~/notes.txt> Saved<Saved workspace>");
    // Deleted: the one after selected
    select_label("notes.txt");
    set_script("o");
    bookmarks_delete_selected(app);
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/ } Shut/(1) Saved<Saved workspace>");
    assert_eq!(selected(), "Saved");
    // The last deleted: its saved workspace too, the one before selected
    set_script("o");
    bookmarks_delete_selected(app);
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/ } Shut/(1)");
    assert!(!std::path::Path::new(&snapshot).exists());
    assert_eq!(selected(), "Shut");
    // A folder and what it holds
    select_label("Work");
    set_script("o");
    bookmarks_delete_selected(app);
    assert_rows(" Shut/(1)");
    assert_eq!(selected(), "Shut");
}

fn handle_key(keyval: i32, state: u32) -> bool {
    bookmarks_handle_key(app(), gdk_key(keyval as u32), gdk_mods(state))
}

fn keys_and_activate() {
    if no_display() {
        return;
    }
    setup_sample();
    let app = app();
    app.nav.prefix.set(NavPrefix::Z);
    assert!(!handle_key(gdk::GDK_KEY_a, gdk::GDK_CONTROL_MASK));
    assert!(!handle_key(gdk::GDK_KEY_K, gdk::GDK_ALT_MASK));
    assert!(!handle_key(gdk::GDK_KEY_x, 0));
    assert_eq!(app.nav.prefix.get(), NavPrefix::Z);
    select_label("notes.txt");
    assert!(handle_key(gdk::GDK_KEY_K, 0));
    assert_eq!(app.nav.prefix.get(), NavPrefix::None);
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/ } notes.txt<~/notes.txt> Shut/(1) Saved<Saved workspace>");
    set_script("c");
    assert!(handle_key(gdk::GDK_KEY_Delete, 0));
    app.explorer.view.set(SidebarView::Files);
    assert!(!handle_key(gdk::GDK_KEY_K, 0));
    app.explorer.view.set(SidebarView::Bookmarks);
    // Enter: a folder expanded, a saved workspace opened, a web page in the
    // browser
    calls_clear();
    select_label("Shut");
    bookmarks_activate_selected(app);
    assert!(is_expanded(&find_label("Shut")));
    select_label("Saved");
    bookmarks_activate_selected(app);
    select_label("Web");
    bookmarks_activate_selected(app);
    if browser_available() {
        let nb = notebook(app);
        assert_eq!(nb.n_pages(), 1);
        assert_eq!(browser_page_uri(&nb.nth_page(Some(0)).unwrap()).as_deref(), Some(&b"https://example.org/"[..]));
        nb.remove_page(Some(0));
        assert_eq!(calls(), "[open ws lookinfiles-session://0123abcd][chrome]");
    } else {
        // No browser tabs: the default application
        assert_eq!(calls(), "[open ws lookinfiles-session://0123abcd][launch https://example.org/]");
    }
    // A missing location: removed when asked
    select_label("Docs");
    set_script("o");
    bookmarks_activate_selected(app);
    assert!(!has_label("Docs"));
    // A file on disk: the files view on its folder
    // (the C ignored the result)
    let _ = std::fs::write(at("notes.txt"), "n");
    select_label("notes.txt");
    bookmarks_activate_selected(app);
    assert_eq!(app.explorer.view.get(), SidebarView::Files);
    assert_eq!(crate::support::text(&app.explorer.base_dir).as_deref(), Some(ROOT.with_borrow(String::clone).as_str()));
    spin(300);
    cancel_listing_scans(app);
}
