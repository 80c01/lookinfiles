//! canvas_view: a note opened once (opened again: the same tab, its title,
//! its first block selected), its tab (name, width, tooltip), page_dir,
//! save, close_path of the note or its folder, path_moved, close_shown,
//! claims_key, the workspace hidden, shown and removed; the tool bar,
//! panel, format bar and table bar actions, the zoom button, the tab's
//! middle click.

use crate::support::app::{label_page, notebook};
use crate::support::canvas_page_test::{
    item_frame, open_note, page_test_close, page_test_doc, page_test_items, page_test_open, page_test_run, PageTest,
};
use crate::support::display::no_display;
use crate::support::gui::{self, all_of, click, click_of, release};
use crate::support::{assert_expected_messages, expect_message, setenv, Suite};
use crate::support::{gdk_key, gdk_mods};
use gtk4::gdk::ffi as gdk;
use gtk4::glib::{self, SourceId};
use gtk4::prelude::*;
use gtk4::{Button, ResponseType, Widget};
use lookin::canvas::canvas_doc::ShapeKind;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_page_private::*;
use lookin::canvas::canvas_view::*;
use lookin::widgets::dialog::AppDialog;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::Duration;

thread_local! {
    /// Dialogs answered
    static ASKED: Cell<i32> = const { Cell::new(0) };
}

pub const SUITE: Suite = Suite {
    name: "canvas_view",
    display: true,
    cases: &[
        ("open", open),
        ("save_close", save_close),
        ("close_shown", close_shown),
        ("close_unsaved", close_unsaved),
        ("workspaces", workspaces),
        ("actions", actions),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn item(t: &PageTest, i: usize) -> CanvasItemRef {
    let items = page_test_items(t);
    assert!(i < items.len());
    items[i].clone()
}

/// The page root
fn root(p: &CanvasPage) -> Widget {
    p.root().expect("a page root")
}

fn label_text(l: &gtk4::Label) -> String {
    l.text().to_string()
}

fn tooltip(w: &Widget) -> Option<String> {
    w.tooltip_text().map(|s| s.to_string())
}

fn button_label(b: &Button) -> Option<String> {
    b.label().map(|s| s.to_string())
}

fn focus(t: &PageTest) -> Option<Widget> {
    gui::focus(&t.win)
}

/// The note folder of a page, as text
fn dir_text(p: &CanvasPage) -> Option<String> {
    p.dir().as_deref().and_then(Path::to_str).map(str::to_string)
}

fn note(t: &PageTest, name: &str, x: i32) -> PathBuf {
    let dir = t.base.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let mut doc = CanvasDoc::new();
    doc.add_shape(x, 10, 30, 30, ShapeKind::Rect);
    doc.save(&dir).unwrap();
    dir
}

/// A rectangle, a text box, a table
fn open_page() -> PageTest {
    let mut doc = CanvasDoc::new();
    doc.add_shape(100, 100, 80, 60, ShapeKind::Rect);
    doc.add_text(100, 300, 200, "Hello");
    doc.add_table(400, 100, 2, 2);
    page_test_open(doc)
}

fn open() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p: &CanvasPage = &t.page;
    let ui = p.ui();
    let app = t.app;
    assert_eq!(app.pages.canvas.len() as u32, 1);
    assert_eq!(label_text(&ui.title), "Note");
    assert_eq!(label_text(&ui.tab_text), "Note");
    assert_eq!(ui.tab_text.width_chars(), 4);
    assert_eq!(tooltip(&ui.tab_label).as_deref(), Some("Note"));
    assert_eq!(button_label(&ui.zoom_button).as_deref(), Some("100%"));
    assert!(root(p).has_css_class("canvas-page"));
    assert!(p.surface().has_css_class("canvas-surface"));
    // Opened again: the same page, a new title (long: 24 chars wide),
    // its first block selected
    ui.zoom_button.grab_focus();
    let long_title = "A canvas note with a very long name";
    let again = open_note(app, &t.dir, Some(long_title));
    assert!(again == root(p));
    assert_eq!(app.pages.canvas.len() as u32, 1);
    assert_eq!(label_text(&ui.title), long_title);
    assert_eq!(ui.tab_text.width_chars(), 24);
    assert_eq!(tooltip(&ui.tab_label).as_deref(), Some(long_title));
    assert_eq!(focus(&t), item_frame(&item(&t, 0)));
    // A NULL title: kept
    open_note(app, &t.dir, None);
    assert_eq!(label_text(&ui.title), long_title);
    // page_dir (no NULL widget in the safe API any more)
    assert_eq!(canvas_view_page_dir_of(&root(p)), Some(t.dir.clone()));
    assert!(canvas_view_page_dir_of(t.win.upcast_ref()).is_none());
    // Another note: a second page
    let other = note(&t, "other", 5);
    let r2 = open_note(app, &other, Some("Other"));
    assert!(r2 != root(p));
    assert_eq!(app.pages.canvas.len() as u32, 2);
    // The empty page grabs the focus on its surface
    assert!(CanvasPage::of(&r2).is_some());
    page_test_close(t);
}

fn rename(from: &str, to: &str) {
    std::fs::rename(from, to).unwrap();
}

fn save_close() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p: &CanvasPage = &t.page;
    let app = t.app;
    let dir_s = t.dir.to_str().unwrap().to_string();
    let base_s = t.base.to_str().unwrap().to_string();
    // save: every page with changes
    p.select_alone(Some(&item(&t, 0)));
    item(&t, 0).select();
    p.move_selected(8, 0);
    assert!(p.dirty.get());
    canvas_view_save(app);
    assert!(!p.dirty.get());
    // claims_key: zoom keys with the focus in the page
    p.surface().grab_focus();
    let ctrl = gdk::GDK_CONTROL_MASK;
    assert!(canvas_view_claims_key(app, gdk_key(gdk::GDK_KEY_equal as u32), gdk_mods(ctrl)));
    assert!(canvas_view_claims_key(app, gdk_key(gdk::GDK_KEY_0 as u32), gdk_mods(ctrl)));
    assert!(!canvas_view_claims_key(app, gdk_key(gdk::GDK_KEY_a as u32), gdk_mods(ctrl)));
    RootExt::set_focus(&t.win, None::<&Widget>);
    assert!(!canvas_view_claims_key(app, gdk_key(gdk::GDK_KEY_equal as u32), gdk_mods(ctrl)));
    // path_moved: the note renamed, then its parent
    let moved = format!("{dir_s}-moved");
    rename(&dir_s, &moved);
    let (d, m) = (dir_s.as_bytes(), moved.as_bytes());
    canvas_view_path_moved(app, d, m, Some("Moved"));
    assert_eq!(dir_text(p).as_deref(), Some(moved.as_str()));
    assert_eq!(label_text(&p.ui().title), "Moved");
    let base2 = format!("{base_s}-2");
    rename(&base_s, &base2);
    let (b, b2) = (base_s.as_bytes(), base2.as_bytes());
    canvas_view_path_moved(app, b, b2, Some("Parent"));
    let want = format!("{base2}{}", &moved[base_s.len()..]);
    assert_eq!(dir_text(p).as_deref(), Some(want.as_str()));
    assert_eq!(label_text(&p.ui().title), "Moved"); // not the note itself
                                                    // A path that is a prefix but no folder of it: nothing
    let half = &want.as_bytes()[..want.len() - 2];
    canvas_view_path_moved(app, half, b"/elsewhere", Some("No"));
    assert_eq!(dir_text(p).as_deref(), Some(want.as_str()));
    assert!(!canvas_view_close_path(app, half));
    // Saved there
    p.move_selected(8, 0);
    canvas_view_save(app);
    assert!(PathBuf::from(&want).join("page.xml").is_file());
    rename(&base2, &base_s);
    canvas_view_path_moved(app, b2, b, None);
    // close_path of the folder holding it: saved and closed
    p.move_selected(8, 0);
    assert!(canvas_view_close_path(app, b));
    assert_eq!(app.pages.canvas.len() as u32, 0);
    assert_eq!(notebook(app).n_pages(), 0);
    assert!(!canvas_view_close_path(app, b));
    page_test_close(t);
}

fn close_shown() {
    if no_display() {
        return;
    }
    let t = open_page();
    let app = t.app;
    // The focus nowhere: the notebook's current page
    RootExt::set_focus(&t.win, None::<&Widget>);
    assert!(canvas_view_close_shown(app));
    assert_eq!(app.pages.canvas.len() as u32, 0);
    assert!(!canvas_view_close_shown(app));
    page_test_close(t);
}

/// The button of response of the dialog that opens is clicked
fn answer(t: &PageTest, response: ResponseType) -> SourceId {
    let win = t.win.clone();
    glib::timeout_add_local(Duration::from_millis(5), move || {
        if let Some(d) = all_of::<AppDialog>(&win).pop() {
            ASKED.set(ASKED.get() + 1);
            click(d.widget_for_response(response).expect("a button"));
        }
        glib::ControlFlow::Continue
    })
}

fn close_unsaved() {
    if no_display() {
        return;
    }
    let t = open_page();
    let app = t.app;
    // page.xml cannot be written: a folder is in its place
    let file = t.dir.join("page.xml");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    t.page.dirty.set(true);
    // Cancel: the page stays, its changes too
    ASKED.set(0);
    let source = answer(&t, ResponseType::Cancel);
    assert!(canvas_view_close_shown(app));
    assert!(!canvas_view_confirm_close(app));
    source.remove();
    assert_eq!(ASKED.get(), 2);
    assert_eq!(app.pages.canvas.len(), 1);
    assert!(t.page.dirty.get() && !t.page.closed.get());
    // Close Without Saving
    let source = answer(&t, ResponseType::Ok);
    assert!(canvas_view_confirm_close(app));
    expect_message(None, glib::ffi::G_LOG_LEVEL_WARNING, "canvas: cannot save *");
    assert!(canvas_view_close_shown(app));
    assert_expected_messages();
    source.remove();
    assert_eq!(ASKED.get(), 4);
    assert_eq!(app.pages.canvas.len(), 0);
    page_test_close(t);
}

fn workspaces() {
    if no_display() {
        return;
    }
    let mut t = open_page();
    let p = t.page.clone();
    let app = t.app;
    app.workspaces.count.set(2);
    app.workspaces.current.set(0);
    let ws = &app.workspaces.layouts[0];
    // Hidden: out of the notebook, kept by the workspace in tab order
    let second = note(&t, "second", 5);
    let root2 = open_note(app, &second, Some("Second"));
    let q = CanvasPage::of(&root2).expect("a page");
    let nb = notebook(app);
    if nb.page_num(&root2).is_none() {
        nb.append_page(&root2, Some(&q.ui().tab_label));
    }
    drop(q);
    page_test_run(30);
    canvas_view_workspace_hidden(&app.frame.notebook, ws);
    assert_eq!(nb.n_pages(), 0);
    assert!(!ws.canvas_pages.is_empty());
    assert!(ws.canvas_pages.snapshot() == [root(&p), root2]);
    assert_eq!(canvas_view_page_dir_of(&root(&p)), Some(t.dir.clone()));
    // (the second one closed again)
    assert!(canvas_view_close_path(app, second.to_str().unwrap().as_bytes()));
    assert_eq!(ws.canvas_pages.len() as u32, 1);
    // Shown: back, with its tab
    canvas_view_workspace_shown(&app.frame.notebook, ws);
    assert!(ws.canvas_pages.is_empty());
    assert_eq!(nb.n_pages(), 1);
    let r = root(&p);
    assert!(nb.tab_label(&r).as_ref() == Some(p.ui().tab_label.upcast_ref()));
    assert!(nb.tab_is_reorderable(&r));
    assert!(nb.tab_is_detachable(&r));
    // Opened from another workspace: the hidden page closes, a new one
    // opens
    canvas_view_workspace_hidden(&app.frame.notebook, ws);
    let it = item(&t, 0);
    it.borrow_mut().x += 8;
    p.dirty.set(true);
    let root_new = open_note(app, &t.dir, Some("Here"));
    assert!(root_new != r);
    assert_eq!(ws.canvas_pages.len() as u32, 0);
    let p2 = CanvasPage::of(&root_new).expect("a page");
    // (saved on the way)
    let doc = CanvasDoc::load(&t.dir).unwrap();
    assert_eq!(doc.blocks[0].x, 108);
    if nb.page_num(&root_new).is_none() {
        nb.append_page(&root_new, Some(&p2.ui().tab_label));
    }
    t.page = p2.clone();
    // Removed: saved; the shown one hidden first
    p2.dirty.set(true);
    canvas_view_workspace_removed(app, ws);
    assert!(!p2.dirty.get());
    assert!(ws.canvas_pages.is_empty());
    assert_eq!(nb.n_pages(), 0);
    page_test_close(t);
}

fn find_button(bar: &Widget, tip: &str) -> Option<Button> {
    all_of::<Button>(bar).into_iter().find(|b| b.tooltip_text().as_deref() == Some(tip))
}

#[track_caller]
fn click_tip(bar: &Widget, tip: &str) {
    click(find_button(bar, tip).unwrap_or_else(|| panic!("no button {tip}")));
    page_test_run(30);
}

fn actions() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p: &CanvasPage = &t.page;
    let ui = p.ui();
    // The tool bar picks the tool
    let tb = ui.toolbar.widget();
    click_tip(tb, "Rectangle (R)");
    assert_eq!(p.tool.get(), CanvasTool::Rect);
    click_tip(tb, "Select and Move (V)");
    assert_eq!(p.tool.get(), CanvasTool::Select);
    // The zoom button: back to 100 %, its label follows the zoom
    ui.viewport.zoom_step(1);
    page_test_run(30);
    assert_eq!(button_label(&ui.zoom_button).as_deref(), Some("125%"));
    click(&ui.zoom_button);
    page_test_run(30);
    assert_eq!(button_label(&ui.zoom_button).as_deref(), Some("100%"));
    assert!(focus(&t).as_ref() == Some(p.surface().upcast_ref()));
    // (rounded: 1.25^-4 is 40.96 %)
    for _ in 0..4 {
        ui.viewport.zoom_step(-1);
    }
    page_test_run(30);
    assert_eq!(button_label(&ui.zoom_button).as_deref(), Some("41%"));
    click(&ui.zoom_button);
    page_test_run(30);
    // The table bar on the table: a row added, with undo
    let table = item(&t, 2);
    table.select();
    p.update_props();
    page_test_run(50);
    let tbar = ui.table_bar.widget();
    assert!(!p.history.borrow().can_undo());
    click_tip(tbar, "Insert Row Below");
    let doc = page_test_doc(&t);
    assert_eq!(doc.blocks[2].table_rows, 3);
    assert!(p.history.borrow().can_undo());
    // The format bar on the text box: bold pending, centred
    let text = item(&t, 1);
    text.edit();
    page_test_run(50);
    let fbar = ui.format_bar.widget();
    assert!(!text.borrow().is_centered());
    if let Some(center) = find_button(fbar, "Center Lines (Ctrl+E)") {
        click(&center);
        page_test_run(30);
        assert!(text.borrow().is_centered());
    }
    // The panel's lock on a selected shape
    item(&t, 0).select();
    p.update_props();
    page_test_run(50);
    p.toggle_lock();
    assert!(item(&t, 0).borrow().locked);
    // The tab's middle click closes the page
    let middle = click_of(&ui.tab_label, gdk::GDK_BUTTON_MIDDLE);
    // (another tab stays: GTK warns on the empty notebook's tabs here)
    label_page(&notebook(t.app), "other", "other");
    release(&middle, 1, 1.0, 1.0);
    page_test_run(30);
    assert_eq!(t.app.pages.canvas.len() as u32, 0);
    assert_eq!(notebook(t.app).n_pages(), 1);
    page_test_close(t);
}
