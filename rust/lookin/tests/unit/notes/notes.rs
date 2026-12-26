//! The notes family (notes.rs, notes_actions.rs, notes_dialogs.rs): the
//! folder made by notes_init() (General), the explorer rows (notebooks with
//! their count, notes with their type badge, the trash and its empty
//! labels), notes named on the command line (found by title or file name,
//! created in a notebook made for them, invalid names refused), reordering
//! and the sort cycle saved to notes.xml, a note moved to the trash
//! (renamed with the time), restored, trashed again and the trash emptied
//! after its confirmation, a notebook made from the keyboard through its
//! dialog, a name taken told in a notice, the keys left to others (Ctrl,
//! Alt, another view), the context menu's items. Needs a display: skipped
//! without one.

use crate::support::app::new_window;
use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::{all_of, click_of, find, nth, press, visible};
use crate::support::{gdk_key, gdk_mods};
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use lookin::core::app_types::App;
use lookin::core::nav_keys::NavPrefix;
use lookin::core::view_modes::SidebarView;
use lookin::explorer::explorer_row::RowObj;
use lookin::explorer::explorer_tree::ExplorerTreeObj;
use lookin::explorer::tree_nav::{tree_nav_reveal, tree_nav_selected_row, tree_nav_tree};
use lookin::notes::notes::*;
use lookin::notes::notes_actions::*;
use lookin::notes::notes_store::{NotesManager, TrashNoteItem};
use lookin::widgets::dialog::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "notes",
    display: true,
    cases: &[("rows", rows), ("order", order), ("trash", trash), ("keys", keys), ("menu", menu)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// SidebarView (app_types.rs)
// AppResponse (dialog.h)
use lookin::widgets::dialog::{APP_RESPONSE_CLOSE, APP_RESPONSE_OK};

thread_local! {
    static CFG: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    /// The entry's text, None: Cancel
    static ANSWER_TEXT: RefCell<Option<String>> = const { RefCell::new(None) };
    static DIALOGS_SEEN: Cell<i32> = const { Cell::new(0) };
    /// The texts of the last dialog's labels
    static DIALOG_LABELS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    setenv("LANGUAGE", "C");
    let cfg = tmp_dir("test-notes-XXXXXX");
    setenv("XDG_CONFIG_HOME", cfg.to_str().unwrap());
    CFG.with(|c| *c.borrow_mut() = Some(cfg));
}

fn fini() {
    if let Some(cfg) = CFG.with(|c| c.borrow_mut().take()) {
        remove_tree(&cfg);
    }
}

fn root() -> PathBuf {
    CFG.with(|c| c.borrow().clone()).unwrap().join("lookinfiles").join("notes")
}

struct World {
    win: gtk4::Window,
    app: App,
}

fn remove_tree(path: &std::path::Path) {
    let _ = std::process::Command::new("/bin/rm").arg("-rf").arg(path).stderr(std::process::Stdio::null()).status();
}

fn world_new() -> World {
    remove_tree(&root());
    let app = crate::support::app::app_new();
    app.sidebar_view.set(SidebarView::Notes);
    let win = new_window(app);
    win.set_default_size(400, 600);
    crate::support::app::with_tree(app);
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_child(app.tree_view.get().as_ref());
    win.set_child(Some(&window_overlay_new(Some(scroll.upcast_ref()))));
    win.present();
    notes_init(app);
    notes_refresh(app);
    spin(30);
    World { win, app }
}

fn world_free(w: World) {
    notes_free(w.app);
    assert!(notes_mgr_with(w.app, |_| ()).is_none());
    w.win.destroy();
    spin(20);
}

fn in_root(rel: &str) -> String {
    root().join(rel).to_str().unwrap().to_owned()
}

fn exists(rel: &str) -> bool {
    std::path::Path::new(&in_root(rel)).exists()
}

fn tree(w: &World) -> ExplorerTreeObj {
    tree_nav_tree(w.app).expect("a tree")
}

fn top(w: &World) -> RowObj {
    tree(w).root()
}

fn row_of(w: &World, rel: &str) -> Option<RowObj> {
    top(w).find_by_path(in_root(rel))
}

fn select_rel(w: &World, rel: &str) {
    let r = row_of(w, rel).expect("a row");
    assert!(tree_nav_reveal(w.app, &r));
}

fn manifest() -> String {
    let t = std::fs::read_to_string(in_root("notes.xml"));
    assert!(t.is_ok());
    t.unwrap()
}

/// The titles of a notebook's rows, joined
fn titles(w: &World, rel: &str) -> String {
    let nb = row_of(w, rel).expect("a row");
    let titles: Vec<String> = nb.children().iter().map(RowObj::label).collect();
    titles.join(",")
}

fn n_children(r: &RowObj) -> u32 {
    r.n_children()
}

fn child(r: &RowObj, i: u32) -> RowObj {
    r.child(i).expect("a child")
}

// --- Dialogs answered from a timeout ---

fn find_dialog(win: &gtk4::Window) -> Option<AppDialog> {
    all_of::<AppDialog>(win).into_iter().find(|d| visible(d))
}

fn answer(win: &gtk4::Window) {
    let Some(d) = find_dialog(win) else { return };
    DIALOGS_SEEN.set(DIALOGS_SEEN.get() + 1);
    let labels: String = all_of::<gtk4::Label>(&d).iter().map(|l| format!("{}|", l.text())).collect();
    DIALOG_LABELS.with(|l| *l.borrow_mut() = labels);
    let text = ANSWER_TEXT.with(|a| a.borrow().clone());
    if let (Some(t), Some(e)) = (&text, find::<gtk4::Entry>(&d)) {
        e.set_text(t);
    }
    d.response(if text.is_some() { APP_RESPONSE_OK } else { APP_RESPONSE_CLOSE });
    ANSWER_TEXT.with(|a| *a.borrow_mut() = None); // then Close / Cancel
}

fn set_answer(t: Option<&str>) {
    ANSWER_TEXT.with(|a| *a.borrow_mut() = t.map(str::to_owned));
}

fn start_answering(w: &World) -> glib::SourceId {
    let win = w.win.clone();
    glib::timeout_add_local(Duration::from_millis(20), move || {
        answer(&win);
        glib::ControlFlow::Continue
    })
}

fn stop_answering(id: glib::SourceId) {
    id.remove();
}

/// Until n dialogs were answered (a notice comes after its action
/// returned), at most 5 s: make check runs under load
fn wait_dialogs(n: i32) {
    let mut i = 0;
    while i < 500 && DIALOGS_SEEN.get() < n {
        spin(10);
        i += 1;
    }
    spin(50);
}

fn dialog_labels() -> String {
    DIALOG_LABELS.with(|l| l.borrow().clone())
}

// --- Cases ---

fn find_or_create(app: App, spec: Option<&str>) -> Option<String> {
    notes_find_or_create(app, spec?.as_bytes()).map(|p| String::from_utf8(p).unwrap())
}

fn rows() {
    if no_display() {
        return;
    }
    let w = world_new();
    assert!(exists("General"));
    let top = top(&w);
    assert_eq!(n_children(&top), 2);
    let trash = &child(&top, 1);
    assert_eq!(trash.type_name(), "trash");
    assert_eq!(trash.label(), "Trash (empty)");
    assert_eq!(trash.glyph(), "trash");
    assert_eq!(titles(&w, "General"), "Welcome Note"); // notes_store_load()'s

    // Named notes: created, then found by title or file name
    let want = in_root("Work/Plan.org");
    assert_eq!(find_or_create(w.app, Some("Work/Plan.org")).as_deref(), Some(want.as_str()));
    assert_eq!(find_or_create(w.app, Some("Plan")).as_deref(), Some(want.as_str()));
    assert_eq!(find_or_create(w.app, Some("Work/Plan.org")).as_deref(), Some(want.as_str()));
    let want = in_root("General/Idea.md");
    assert_eq!(find_or_create(w.app, Some("Idea")).as_deref(), Some(want.as_str()));
    let text = std::fs::read_to_string(in_root("General/Idea.md"));
    assert!(text.is_ok());
    assert!(text.unwrap().starts_with("# Idea\n\nMarkdown note"));
    let text = std::fs::read_to_string(in_root("Work/Plan.org"));
    assert!(text.is_ok());
    assert!(text.unwrap().starts_with("#+TITLE: Plan\n#+DATE: <"));
    assert!(find_or_create(w.app, Some(".hidden")).is_none());
    assert!(find_or_create(w.app, Some("Work/")).is_none());
    assert!(find_or_create(w.app, Some("/x")).is_none());
    assert!(find_or_create(w.app, Some("a/b/c")).is_none());
    assert!(find_or_create(w.app, None).is_none());

    notes_refresh(w.app);
    let work = row_of(&w, "Work").expect("the row of Work");
    assert_eq!(work.badge(), "<span foreground=\"#6e7681\">1</span>");
    assert_eq!(work.glyph(), "notebook");
    let plan = row_of(&w, "Work/Plan.org").expect("the row of Plan");
    assert_eq!(plan.icon_name(), "note.org");
    assert_eq!(plan.badge(), "<span foreground=\"#c586c0\" size=\"small\">org</span>");
    assert!(tree(&w).is_expanded(&work));
    assert!(notes_any_expanded(w.app));
    notes_toggle_collapse_expand(w.app);
    assert!(!notes_any_expanded(w.app));
    assert!(!tree(&w).is_expanded(&row_of(&w, "Work").expect("the row of Work")));
    notes_toggle_collapse_expand(w.app);
    assert!(notes_any_expanded(w.app));

    // Rows only for the Notes view
    let other = RowObj::new_root();
    w.app.sidebar_view.set(SidebarView::Files);
    notes_append_rows(&other, w.app);
    assert_eq!(other.n_children(), 0);
    assert!(!notes_handle_key(w.app, gdk_key(gdk::GDK_KEY_a as u32), gdk_mods(0)));
    w.app.sidebar_view.set(SidebarView::Notes);
    notes_append_rows(&other, w.app);
    assert_eq!(other.n_children(), 3);
    world_free(w);
}

fn selected_name(w: &World) -> Option<String> {
    tree_nav_selected_row(w.app).map(|r| r.name())
}

fn reorder(w: &World, delta: i32) {
    notes_move_reorder(w.app, delta);
}

fn toggle_sort(w: &World) {
    notes_toggle_sort(w.app);
}

fn order() {
    if no_display() {
        return;
    }
    let w = world_new();
    for n in ["B", "a", "C"] {
        find_or_create(w.app, Some(n));
    }
    notes_refresh(w.app);
    assert_eq!(titles(&w, "General"), "Welcome Note,B,a,C");
    select_rel(&w, "General/B.md");
    reorder(&w, 1);
    assert_eq!(titles(&w, "General"), "Welcome Note,a,B,C");
    assert_eq!(selected_name(&w).as_deref(), Some("B")); // still selected
    reorder(&w, 5);
    reorder(&w, 1);
    assert_eq!(titles(&w, "General"), "Welcome Note,a,C,B");
    reorder(&w, 1); // the last: stays
    toggle_sort(&w); // A-Z (the C locale: bytes)
    assert_eq!(titles(&w, "General"), "B,C,Welcome Note,a");
    assert!(manifest().contains("sort=\"1\""));
    toggle_sort(&w); // Z-A
    assert_eq!(titles(&w, "General"), "a,Welcome Note,C,B");
    toggle_sort(&w); // manual: as it is
    assert_eq!(titles(&w, "General"), "a,Welcome Note,C,B");
    select_rel(&w, "General/B.md");
    reorder(&w, -1);
    assert_eq!(titles(&w, "General"), "a,Welcome Note,B,C");
    assert!(manifest().contains("sort=\"0\""));
    world_free(w);
}

/// A copy of the notes as they are now
fn mgr(w: &World) -> NotesManager {
    notes_mgr_with(w.app, |m| m.clone()).expect("the manager")
}

fn trash_len(w: &World) -> u32 {
    mgr(w).trash.len() as u32
}

fn trash() {
    if no_display() {
        return;
    }
    let w = world_new();
    let answering = start_answering(&w);
    find_or_create(w.app, Some("Gone"));
    notes_refresh(w.app);
    select_rel(&w, "General/Gone.md");
    notes_delete_selected(w.app);
    assert!(!exists("General/Gone.md"));
    assert_eq!(trash_len(&w), 1);
    let t: TrashNoteItem = (*mgr(&w).trash[0]).clone();
    assert_eq!(std::str::from_utf8(&t.title).ok(), Some("Gone"));
    assert_eq!(std::str::from_utf8(&t.original_nb).ok(), Some("General"));
    // named with the time (read again for trashed_at: a second may pass)
    let filename = std::str::from_utf8(&t.filename).unwrap();
    assert!(filename.ends_with("_Gone.md"));
    let named: i64 = filename.split('_').next().unwrap().parse().unwrap();
    assert!(named == t.trashed_at || named + 1 == t.trashed_at);
    let trash = &child(&top(&w), 1);
    assert_eq!(trash.label(), "Trash");
    let tr = &child(trash, 0);
    assert_eq!(tr.type_name(), "trash_note");
    assert_eq!(tr.badge(), "<span foreground=\"#6e7681\" size=\"small\">from General</span>");

    // Restored where it was, then trashed again and the trash emptied
    assert!(tree_nav_reveal(w.app, tr));
    notes_restore_selected(w.app);
    assert!(exists("General/Gone.md"));
    assert!(mgr(&w).trash.is_empty());
    assert_eq!(selected_name(&w).as_deref(), Some("Gone"));
    notes_delete_selected(w.app);
    assert_eq!(trash_len(&w), 1);
    DIALOGS_SEEN.set(0);
    set_answer(None); // Cancel: kept
    notes_empty_trash(w.app);
    assert_eq!(DIALOGS_SEEN.get(), 1);
    assert_eq!(trash_len(&w), 1);
    set_answer(Some(""));
    notes_empty_trash(w.app);
    assert!(mgr(&w).trash.is_empty());
    let d = std::fs::read_dir(in_root(".trash"));
    assert!(d.is_ok());
    assert!(d.unwrap().next().is_none());
    // Empty: a notice
    DIALOGS_SEEN.set(0);
    notes_empty_trash(w.app);
    wait_dialogs(1);
    assert_eq!(DIALOGS_SEEN.get(), 1);
    assert!(dialog_labels().contains("|The Trash bin is already empty.|"));
    stop_answering(answering);
    world_free(w);
}

fn handle_key(app: App, keyval: i32, state: u32) -> bool {
    notes_handle_key(app, gdk_key(keyval as u32), gdk_mods(state))
}

fn keys() {
    if no_display() {
        return;
    }
    let w = world_new();
    let answering = start_answering(&w);
    w.app.nav_prefix.set(NavPrefix::Z);
    set_answer(Some("  Ideas  "));
    assert!(handle_key(w.app, gdk::GDK_KEY_A, gdk::GDK_SHIFT_MASK));
    assert_eq!(w.app.nav_prefix.get(), NavPrefix::None);
    assert!(exists("Ideas"));
    assert_eq!(selected_name(&w).as_deref(), Some("Ideas"));
    // The same name again: a notice
    set_answer(Some("Ideas"));
    DIALOGS_SEEN.set(0);
    notes_new_notebook(w.app);
    wait_dialogs(2);
    assert_eq!(DIALOGS_SEEN.get(), 2);
    assert!(dialog_labels().contains("|A notebook with that name already exists. Please choose a different name.|"));
    // "..": refused (no notice of a name taken)
    set_answer(Some(".."));
    DIALOGS_SEEN.set(0);
    notes_new_notebook(w.app);
    wait_dialogs(2); // a notice would come
    assert_eq!(DIALOGS_SEEN.get(), 1);
    assert_eq!(mgr(&w).notebooks.len(), 2);
    // Left to others
    w.app.nav_prefix.set(NavPrefix::Z);
    assert!(!handle_key(w.app, gdk::GDK_KEY_a, gdk::GDK_CONTROL_MASK));
    assert!(!handle_key(w.app, gdk::GDK_KEY_d, gdk::GDK_CONTROL_MASK));
    assert!(!handle_key(w.app, gdk::GDK_KEY_K, gdk::GDK_CONTROL_MASK));
    assert!(!handle_key(w.app, gdk::GDK_KEY_a, gdk::GDK_ALT_MASK));
    assert!(!handle_key(w.app, gdk::GDK_KEY_x, 0));
    assert_eq!(w.app.nav_prefix.get(), NavPrefix::Z);
    stop_answering(answering);
    world_free(w);
}

fn menu() {
    if no_display() {
        return;
    }
    let w = world_new();
    notes_attach_context_menu(w.app);
    let view = &w.app.tree_view.get().unwrap();
    let menu = click_of(view, gdk::GDK_BUTTON_SECONDARY);
    // Below the rows: none selected, the menu to make notes
    press(&menu, 1, 10.0, 500.0);
    spin(30);
    assert!(tree_nav_selected_row(w.app).is_none());
    let pop = nth::<gtk4::Popover>(view, 0);
    assert!(visible(&pop));
    assert_eq!(nth::<gtk4::Label>(&pop, 0).text(), "New Note");
    pop.popdown();
    spin(50);
    assert!(find::<gtk4::Popover>(view).is_none()); // unparented
    world_free(w);
}
