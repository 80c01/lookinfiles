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
//! test_hooks::APP_INFO_LAUNCH_DEFAULT_FOR_URI).
//! Needs a display: skipped without one.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::widget_tree::find;
use crate::support::{assert_expected_messages, borrowed, cstr, expect_message, owned, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::{app_events_subscribe, APP_EVENT_CHROME_CHANGED};
use lookin::core::app_paths::app_config_dir;
use lookin::core::app_types::AppData;
use lookin::explorer::bookmarks::{bookmarks_add, bookmarks_add_fixed_at, bookmarks_add_from_context,
                                  bookmarks_add_requested, bookmarks_add_session, bookmarks_any_expanded,
                                  bookmarks_delete_selected, bookmarks_edit_selected, bookmarks_folder_names,
                                  bookmarks_free, bookmarks_init, bookmarks_loaded, bookmarks_move_selected,
                                  bookmarks_refresh, bookmarks_toggle_collapse_expand, bookmarks_toggle_sort};
use lookin::explorer::bookmarks_menu::{bookmarks_activate_selected, bookmarks_handle_key};
use lookin::explorer::explorer_row::{explorer_row_child, explorer_row_get_parent, explorer_row_is,
                                     explorer_row_n_children, ExplorerRow};
use lookin::explorer::explorer_tree::{explorer_tree_get_root, explorer_tree_get_widget, explorer_tree_is_expanded,
                                      explorer_tree_new, explorer_tree_set_expanded, explorer_tree_unselect_all};
use lookin::explorer::file_list::on_tree_row_toggled;
use lookin::explorer::file_list_nav::cancel_listing_scans;
use lookin::explorer::tree_nav::{select_row, tree_nav_selected};
use lookin::preview::browser::{browser_available, browser_page_uri};
use lookin::test_hooks::APP_INFO_LAUNCH_DEFAULT_FOR_URI;
use lookin::widgets::dialog::{app_dialog_get_type, app_dialog_response, app_dialog_window_overlay_new};
use lookin::workspace::session_store::session_snapshot_path;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::os::unix::fs::DirBuilderExt;
use std::ptr::null_mut;
use lookin::core::app_events::APP_EVENT_OPEN_WORKSPACE_BOOKMARK;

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

// SidebarView of app_types.h
const SIDEBAR_VIEW_FILES: c_int = 0;
const SIDEBAR_VIEW_BOOKMARKS: c_int = 1;
// AppEvent of core/app_events.h
// AppResponse of widgets/dialog.h
const APP_RESPONSE_REJECT: c_int = -2;
const APP_RESPONSE_OK: c_int = -5;
const APP_RESPONSE_CANCEL: c_int = -6;

type Row = *mut ExplorerRow;
type Tree = *mut c_void;
type W = *mut g::GtkWidget;

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    /// the folder of the test
    static ROOT: RefCell<String> = const { RefCell::new(String::new()) };
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static TREE: Cell<Tree> = const { Cell::new(null_mut()) };
    static WIN: Cell<W> = const { Cell::new(null_mut()) };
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
    APP_INFO_LAUNCH_DEFAULT_FOR_URI.set(Some(fake_launch));
}

fn fini() {
    APP_INFO_LAUNCH_DEFAULT_FOR_URI.set(None);
    let root = ROOT.with_borrow(String::clone);
    let _ = std::process::Command::new("rm").args(["-rf", &root]).status();
}

/// In place of the default application: the call recorded
unsafe fn fake_launch(uri: *const c_char, _context: *mut c_void, _error: *mut *mut c_void) -> i32 {
    // SAFETY: a C string
    let uri = unsafe { borrowed(uri) }.unwrap_or("(null)").to_string();
    calls_push(&format!("[launch {uri}]"));
    1
}

unsafe extern "C" fn on_chrome(_app: *mut AppData) {
    calls_push("[chrome]");
}

unsafe extern "C" fn on_open_ws(app: *mut AppData) {
    // SAFETY: the app; NULL or a C string
    let target = unsafe { borrowed((*app).session_open_target) }.unwrap_or("(null)").to_string();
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

fn app() -> *mut AppData {
    APP.get()
}

fn tree() -> Tree {
    TREE.get()
}

fn set_script(s: &str) {
    SCRIPT.set(s.to_string());
}

fn is_a(w: W, t: glib::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn find_dialog(w: W) -> W {
    if w.is_null() {
        return null_mut();
    }
    // SAFETY: a live widget tree
    unsafe {
        if is_a(w, app_dialog_get_type()) && g::gtk_widget_get_visible(w) != 0 {
            return w;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = find_dialog(c);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

unsafe extern "C" fn answer(_data: glib::gpointer) -> glib::gboolean {
    // SAFETY: the window of the test
    let dialog = find_dialog(unsafe { g::gtk_window_get_child(WIN.get().cast()) });
    let script = SCRIPT.with_borrow(String::clone);
    if dialog.is_null() || script.is_empty() {
        return glib::G_SOURCE_CONTINUE;
    }
    let mut rest = script.as_str();
    while rest.starts_with(['n', 't', 'f']) {
        let end = rest.find(';').unwrap();
        let arg = &rest[1..end];
        // SAFETY: live widgets of the dialog
        unsafe {
            match rest.as_bytes()[0] {
                b'n' | b't' => {
                    let entry = find(dialog, g::gtk_entry_get_type(), (rest.as_bytes()[0] == b't') as i32);
                    let text = cstr(arg);
                    g::gtk_editable_set_text(entry.cast(), text.as_ptr());
                }
                _ => {
                    let drop_down = find(dialog, g::gtk_drop_down_get_type(), 0);
                    g::gtk_drop_down_set_selected(drop_down.cast(), arg.parse::<c_uint>().unwrap_or(0));
                }
            }
        }
        rest = &rest[end + 1..];
    }
    let resp = match rest.as_bytes()[0] {
        b'o' => APP_RESPONSE_OK,
        b'r' => APP_RESPONSE_REJECT,
        _ => APP_RESPONSE_CANCEL,
    };
    SCRIPT.set(rest[1..].to_string());
    // SAFETY: a live dialog
    unsafe { app_dialog_response(dialog.cast(), resp) };
    glib::G_SOURCE_CONTINUE
}

fn at(r: &str) -> String {
    ROOT.with_borrow(|root| format!("{root}/{r}"))
}

fn config_file(name: &str) -> String {
    // SAFETY: a new string handed over
    let dir = unsafe { owned(app_config_dir()) }.unwrap();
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

fn root_row() -> Row {
    // SAFETY: the tree
    unsafe { explorer_tree_get_root(tree()) }
}

fn is_expanded(row: Row) -> bool {
    // SAFETY: the tree, a live row
    unsafe { explorer_tree_is_expanded(tree(), row) != 0 }
}

fn set_expanded(row: Row, expanded: bool) {
    // SAFETY: the tree, a live row
    unsafe { explorer_tree_set_expanded(tree(), row, expanded as glib::gboolean) };
}

/// The rows: " name" (a folder "name/", its count "(2)", expanded "+{...}",
/// a link's location "<loc>")
fn rows_text(s: &mut String, parent: Row) {
    let root = ROOT.with_borrow(String::clone);
    // SAFETY: a live row
    let n = unsafe { explorer_row_n_children(parent) };
    for i in 0..n {
        // SAFETY: a live row, its strings
        let c = unsafe { explorer_row_child(parent, i) };
        let folder = unsafe { explorer_row_is(c, c"bm_folder".as_ptr()) } != 0;
        unsafe {
            s.push_str(&format!(" {}{}", borrowed((*c).label).unwrap(), if folder { "/" } else { "" }));
            if !(*c).badge.is_null() && *(*c).badge != 0 {
                let mut plain: *mut c_char = null_mut();
                gtk4::pango::ffi::pango_parse_markup((*c).badge, -1, 0, null_mut(), &mut plain, null_mut(), null_mut());
                let plain = owned(plain).unwrap();
                let loc = match plain.strip_prefix(root.as_str()) {
                    Some(r) => format!("~{r}"),
                    None => plain,
                };
                s.push_str(&if folder { format!("({loc})") } else { format!("<{loc}>") });
            }
        }
        if is_expanded(c) {
            s.push_str("+{");
            rows_text(s, c);
            s.push_str(" }");
        }
    }
}

fn assert_rows(expected: &str) {
    let mut s = String::new();
    rows_text(&mut s, root_row());
    assert_eq!(s, expected);
}

fn find_in(parent: Row, label: &str) -> Row {
    // SAFETY: a live row
    let n = unsafe { explorer_row_n_children(parent) };
    for i in 0..n {
        // SAFETY: a live row
        let c = unsafe { explorer_row_child(parent, i) };
        // SAFETY: its label
        if unsafe { borrowed((*c).label) } == Some(label) {
            return c;
        }
        let r = find_in(c, label);
        if !r.is_null() {
            return r;
        }
    }
    null_mut()
}

fn find_label(label: &str) -> Row {
    find_in(root_row(), label)
}

fn select_label(label: &str) {
    let row = find_label(label);
    assert!(!row.is_null());
    // SAFETY: the app, a live row
    unsafe { select_row(app(), row) };
}

fn selected() -> String {
    // SAFETY: the app
    let row = unsafe { tree_nav_selected(app()) };
    // SAFETY: a live row
    if row.is_null() { "-".to_string() } else { unsafe { borrowed((*row).label) }.unwrap().to_string() }
}

unsafe extern "C" fn on_toggled(t: Tree, row: Row, expanded: glib::gboolean, data: *mut c_void) {
    // SAFETY: as the signal gives them
    unsafe { on_tree_row_toggled(t, row, expanded, data) };
}

/// The folder names offered by a dropdown, and the default index
fn folder_names() -> (String, c_uint) {
    let mut def: c_uint = 9;
    // SAFETY: the app, a writable index; the names handed over
    let names = unsafe { crate::support::owned_strv(bookmarks_folder_names(app(), &mut def)) }.unwrap();
    (names.join("|"), def)
}

/// The view on the bookmarks file text (None: none)
fn setup(xml: Option<&str>) {
    if app().is_null() {
        // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave
        unsafe {
            let app: *mut AppData = Box::into_raw(Box::new(std::mem::zeroed()));
            APP.set(app);
            (*app).expanded_paths =
                glib::g_hash_table_new_full(Some(glib::g_str_hash), Some(glib::g_str_equal), Some(glib::g_free), None);
            (*app).num_workspaces = 1;
            let tree = explorer_tree_new();
            TREE.set(tree);
            (*app).tree = tree;
            (*app).tree_view = explorer_tree_get_widget(tree).cast();
            let handler = std::mem::transmute::<unsafe extern "C" fn(Tree, Row, glib::gboolean, *mut c_void),
                                                unsafe extern "C" fn()>(on_toggled);
            gobject::g_signal_connect_data(tree.cast(), c"row-toggled".as_ptr(), Some(handler), app.cast(), None, 0);
            (*app).text_view = g::gtk_text_view_new();
            (*app).buffer = g::gtk_text_view_get_buffer((*app).text_view.cast());
            (*app).notebook = gobject::g_object_ref_sink(g::gtk_notebook_new().cast()).cast(); // browser tabs
            let scroll = g::gtk_scrolled_window_new();
            g::gtk_scrolled_window_set_child(scroll.cast(), (*app).tree_view);
            let win = g::gtk_window_new();
            WIN.set(win);
            g::gtk_window_set_default_size(win.cast(), 600, 900);
            g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new(scroll));
            g::gtk_window_present(win.cast());
            (*app).window = win.cast();
            app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(on_chrome));
            app_events_subscribe(app, APP_EVENT_OPEN_WORKSPACE_BOOKMARK, Some(on_open_ws));
            glib::g_timeout_add(20, Some(answer), null_mut());
        }
    }
    let app = app();
    // SAFETY: the app and its tree
    unsafe {
        explorer_tree_unselect_all(tree()); // else selected again (by its id)
        bookmarks_free(app);
    }
    write_config("bookmarks", None);
    write_config("bookmarks.xml", xml);
    let root = cstr(&ROOT.with_borrow(String::clone));
    // SAFETY: the app
    unsafe {
        glib::g_free((*app).base_dir.cast());
        (*app).base_dir = glib::g_strdup(root.as_ptr());
        (*app).sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
        bookmarks_init(app);
        bookmarks_refresh(app);
    }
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
    // SAFETY: the app
    assert!(unsafe { bookmarks_loaded(app()) } != 0);
    assert_rows(" No bookmarks yet — press a or Ctrl+D to add one");
    setup_sample();
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/ } Shut/(1) notes.txt<~/notes.txt> Saved<Saved workspace>");
    let inner = find_label("Inner");
    // SAFETY: live rows
    unsafe {
        assert_eq!(borrowed((*inner).glyph), Some("folder"));
        assert_eq!(borrowed((*find_label("Work")).glyph), Some("starred"));
    }
    set_expanded(inner, true);
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/+{   (empty) } } Shut/(1) notes.txt<~/notes.txt> Saved<Saved workspace>");
    // A folder expanded inside a collapsed one: some expanded
    set_expanded(find_label("Work"), false);
    // SAFETY: the app
    assert!(unsafe { bookmarks_any_expanded(app()) } != 0);
    // Malformed: what came before the error kept
    expect_message(None, glib::G_LOG_LEVEL_WARNING, "Bookmarks file *malformed; entries after the error were skipped");
    setup(Some("<bookmarks><folder name=\"A\"><bookmark name=\"x\" target=\"/x\"/></folder><oops></bookmarks>"));
    assert_expected_messages();
    assert_rows(" A/(1)");
    // The legacy flat file: imported (a link twice once), then saved
    // SAFETY: the app
    unsafe { bookmarks_free(app()) };
    write_config("bookmarks.xml", None);
    write_config("bookmarks", Some("BM::Old\n  /tmp  \n\n/tmp\n/etc\n"));
    // SAFETY: the app
    unsafe {
        bookmarks_init(app());
        bookmarks_refresh(app());
    }
    assert_rows(" Old/ tmp</tmp> etc</etc>");
    assert_eq!(read_config("bookmarks.xml"),
               "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<bookmarks version=\"2\">\n  \
                <folder name=\"Old\" icon=\"folder\" expanded=\"false\"/>\n  \
                <bookmark name=\"tmp\" target=\"/tmp\"/>\n  \
                <bookmark name=\"etc\" target=\"/etc\"/>\n</bookmarks>\n");
    // SAFETY: the app
    unsafe {
        bookmarks_free(app());
        assert_eq!(bookmarks_loaded(app()), 0);
        bookmarks_free(app());
    }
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
    // SAFETY: the app; C strings
    unsafe { bookmarks_add_fixed_at(app, c"Search".as_ptr(), c"lookinfiles-search://deadbeef".as_ptr(), 3) };
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/ } Shut/(2)+{ Web<https://example.org/> Search<Saved search> } \
                 notes.txt<~/notes.txt> Saved<Saved workspace>");
    assert_eq!(selected(), "Search");
    // From another view: in the folder last used (expanded then)
    set_expanded(find_label("Shut"), false);
    // SAFETY: the app; C strings
    unsafe {
        (*app).sidebar_view = SIDEBAR_VIEW_FILES;
        bookmarks_add_session(app, c"Desk".as_ptr(), c"lookinfiles-session://0a0b0c0d".as_ptr());
    }
    assert_eq!(folder_names().1, 3);
    // SAFETY: the app
    unsafe {
        (*app).sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
        bookmarks_refresh(app);
    }
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/ } Shut/(3)+{ Web<https://example.org/> Search<Saved search> \
                 Desk<Saved workspace> } notes.txt<~/notes.txt> Saved<Saved workspace>");
    // Out of range: the top level
    // SAFETY: the app; C strings
    unsafe { bookmarks_add_fixed_at(app, c"Top".as_ptr(), c"lookinfiles-search://00ff00ff".as_ptr(), 99) };
    assert_eq!(selected(), "Top");
    // Through the dialog: named, in the second folder
    set_script("nMine;f2;o");
    // SAFETY: the app
    unsafe { bookmarks_add(app) };
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/(1)+{ Mine<~> } } Shut/(3)+{ Web<https://example.org/> \
                 Search<Saved search> Desk<Saved workspace> } notes.txt<~/notes.txt> Saved<Saved workspace> \
                 Top<Saved search>");
    // Ctrl+D on a location already bookmarked: its edit dialog
    set_script("nYours;o");
    // SAFETY: the app
    unsafe {
        (*app).sidebar_view = SIDEBAR_VIEW_FILES;
        bookmarks_add_from_context(app);
        (*app).sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
        bookmarks_refresh(app);
    }
    assert!(!find_label("Yours").is_null());
    assert!(find_label("Mine").is_null());
    // The request of APP_EVENT_ADD_BOOKMARK: cancelled
    set_script("c");
    // SAFETY: the app
    unsafe {
        (*app).bookmark_add_target = glib::g_strdup(c"https://new.example/".as_ptr());
        (*app).bookmark_add_name = glib::g_strdup(c"New".as_ptr());
        bookmarks_add_requested(app);
        assert!((*app).bookmark_add_target.is_null());
        assert!((*app).bookmark_add_name.is_null());
    }
    assert!(find_label("New").is_null());
    // A saved workspace from the bookmarks view: in the folder of the
    // selection
    select_label("Docs");
    // SAFETY: the app; C strings
    unsafe { bookmarks_add_session(app, c"Here".as_ptr(), c"lookinfiles-session://0e0e0e0e".as_ptr()) };
    assert_eq!(selected(), "Here");
    // SAFETY: the app; a live row
    assert_eq!(unsafe { explorer_row_get_parent(tree_nav_selected(app)) }, find_label("Work"));
}

fn edit() {
    if no_display() {
        return;
    }
    setup_sample();
    let app = app();
    // A folder collapsed by hand: saved
    set_expanded(find_label("Work"), false);
    assert!(read_config("bookmarks.xml").contains("<folder name=\"Work\" icon=\"starred\" expanded=\"false\">"));
    // SAFETY: the app
    unsafe {
        assert_eq!(bookmarks_any_expanded(app), 0);
        bookmarks_toggle_collapse_expand(app);
        assert!(bookmarks_any_expanded(app) != 0);
    }
    assert!(read_config("bookmarks.xml").contains("<folder name=\"Work\" icon=\"starred\" expanded=\"true\">"));
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/+{   (empty) } } Shut/(1)+{ Web<https://example.org/> } \
                 notes.txt<~/notes.txt> Saved<Saved workspace>");
    // Collapsed all: the selection on its top folder
    select_label("Web");
    // SAFETY: the app
    unsafe { bookmarks_toggle_collapse_expand(app) };
    assert_eq!(selected(), "Shut");
    // Moved, sorted (folders first)
    select_label("notes.txt");
    // SAFETY: the app
    unsafe { bookmarks_move_selected(app, -1) };
    assert_rows(" Work/(2) notes.txt<~/notes.txt> Shut/(1) Saved<Saved workspace>");
    // SAFETY: the app
    unsafe {
        bookmarks_move_selected(app, -1);
        bookmarks_move_selected(app, -1); // the first: stays
    }
    assert_rows(" notes.txt<~/notes.txt> Work/(2) Shut/(1) Saved<Saved workspace>");
    assert_eq!(selected(), "notes.txt");
    // SAFETY: the app
    unsafe { bookmarks_toggle_sort(app) }; // the first: Z–A
    assert_rows(" Work/(2) Shut/(1) Saved<Saved workspace> notes.txt<~/notes.txt>");
    // SAFETY: the app
    unsafe { bookmarks_toggle_sort(app) };
    assert_rows(" Shut/(1) Work/(2) notes.txt<~/notes.txt> Saved<Saved workspace>");
    // Edited: renamed and moved into a folder (expanded then)
    select_label("notes.txt");
    set_script(&format!("nNotes;t{};f1;o", at("other.txt")));
    // SAFETY: the app
    unsafe { bookmarks_edit_selected(app) };
    assert_rows(" Shut/(2)+{ Web<https://example.org/> Notes<~/other.txt> } Work/(2) Saved<Saved workspace>");
    assert_eq!(selected(), "Notes");
    // Removed from its edit dialog
    set_script("r");
    // SAFETY: the app
    unsafe { bookmarks_edit_selected(app) };
    assert_rows(" Shut/(1)+{ Web<https://example.org/> } Work/(2) Saved<Saved workspace>");
    assert_eq!(selected(), "Web");
}

fn delete() {
    if no_display() {
        return;
    }
    setup_sample();
    let app = app();
    // SAFETY: a C string; the path handed over
    let snapshot = unsafe { owned(session_snapshot_path(c"0123abcd".as_ptr())) }.unwrap();
    let dir = std::path::Path::new(&snapshot).parent().unwrap().to_path_buf();
    // (the C ignored the results)
    let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir);
    let _ = std::fs::write(&snapshot, "x");
    // Refused: kept
    select_label("Saved");
    set_script("c");
    // SAFETY: the app
    unsafe { bookmarks_delete_selected(app) };
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/ } Shut/(1) notes.txt<~/notes.txt> Saved<Saved workspace>");
    // Deleted: the one after selected
    select_label("notes.txt");
    set_script("o");
    // SAFETY: the app
    unsafe { bookmarks_delete_selected(app) };
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/ } Shut/(1) Saved<Saved workspace>");
    assert_eq!(selected(), "Saved");
    // The last deleted: its saved workspace too, the one before selected
    set_script("o");
    // SAFETY: the app
    unsafe { bookmarks_delete_selected(app) };
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/ } Shut/(1)");
    assert!(!std::path::Path::new(&snapshot).exists());
    assert_eq!(selected(), "Shut");
    // A folder and what it holds
    select_label("Work");
    set_script("o");
    // SAFETY: the app
    unsafe { bookmarks_delete_selected(app) };
    assert_rows(" Shut/(1)");
    assert_eq!(selected(), "Shut");
}

fn handle_key(keyval: c_uint, state: c_uint) -> bool {
    // SAFETY: the app
    unsafe { bookmarks_handle_key(app(), keyval, state) != 0 }
}

fn keys_and_activate() {
    if no_display() {
        return;
    }
    setup_sample();
    let app = app();
    // SAFETY: the app
    unsafe { (*app).nav_prefix = 2 };
    assert!(!handle_key(gdk::GDK_KEY_a as c_uint, gdk::GDK_CONTROL_MASK));
    assert!(!handle_key(gdk::GDK_KEY_K as c_uint, gdk::GDK_ALT_MASK));
    assert!(!handle_key(gdk::GDK_KEY_x as c_uint, 0));
    // SAFETY: the app
    assert_eq!(unsafe { (*app).nav_prefix }, 2);
    select_label("notes.txt");
    assert!(handle_key(gdk::GDK_KEY_K as c_uint, 0));
    // SAFETY: the app
    assert_eq!(unsafe { (*app).nav_prefix }, 0);
    assert_rows(" Work/(2)+{ Docs<~/docs> Inner/ } notes.txt<~/notes.txt> Shut/(1) Saved<Saved workspace>");
    set_script("c");
    assert!(handle_key(gdk::GDK_KEY_Delete as c_uint, 0));
    // SAFETY: the app
    unsafe { (*app).sidebar_view = SIDEBAR_VIEW_FILES };
    assert!(!handle_key(gdk::GDK_KEY_K as c_uint, 0));
    // SAFETY: the app
    unsafe { (*app).sidebar_view = SIDEBAR_VIEW_BOOKMARKS };
    // Enter: a folder expanded, a saved workspace opened, a web page in the
    // browser
    calls_clear();
    select_label("Shut");
    // SAFETY: the app
    unsafe { bookmarks_activate_selected(app) };
    assert!(is_expanded(find_label("Shut")));
    select_label("Saved");
    // SAFETY: the app
    unsafe { bookmarks_activate_selected(app) };
    select_label("Web");
    // SAFETY: the app
    unsafe { bookmarks_activate_selected(app) };
    if browser_available() != 0 {
        // SAFETY: the app's notebook, its page
        unsafe {
            let nb = (*app).notebook.cast::<g::GtkNotebook>();
            assert_eq!(g::gtk_notebook_get_n_pages(nb), 1);
            assert_eq!(borrowed(browser_page_uri(g::gtk_notebook_get_nth_page(nb, 0))), Some("https://example.org/"));
            g::gtk_notebook_remove_page(nb, 0);
        }
        assert_eq!(calls(), "[open ws lookinfiles-session://0123abcd][chrome]");
    } else {
        // No browser tabs: the default application
        assert_eq!(calls(), "[open ws lookinfiles-session://0123abcd][launch https://example.org/]");
    }
    // A missing location: removed when asked
    select_label("Docs");
    set_script("o");
    // SAFETY: the app
    unsafe { bookmarks_activate_selected(app) };
    assert!(find_label("Docs").is_null());
    // A file on disk: the files view on its folder
    // (the C ignored the result)
    let _ = std::fs::write(at("notes.txt"), "n");
    select_label("notes.txt");
    // SAFETY: the app
    unsafe {
        bookmarks_activate_selected(app);
        assert_eq!((*app).sidebar_view, SIDEBAR_VIEW_FILES);
        assert_eq!(borrowed((*app).base_dir), Some(ROOT.with_borrow(String::clone).as_str()));
    }
    spin(300);
    // SAFETY: the app
    unsafe { cancel_listing_scans(app) };
}
