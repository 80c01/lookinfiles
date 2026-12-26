//! Unit tests of preview_menu (rust/lookin/src/preview/preview_menu.rs): the
//! right-click menu of the Preview tab title lists only what applies (Copy
//! Name, Copy Git Relative Path in a work tree, Copy Path, Copy Value Path,
//! Tagbar and Minimap toggles with their check marks), its rows act and
//! close it; nothing is shown when nothing applies; a page without a tab
//! label gets none. Needs a display: skipped without one.

use crate::support::app::{app_new, new_notebook, text_view};
use crate::support::display::no_display;
use crate::support::gui::{self, children, click, controllers, has_class, is, label_text, press, to, visible};
use crate::support::{iterate, setenv, Suite};
use gtk4::gdk::BUTTON_SECONDARY;
use gtk4::prelude::*;
use gtk4::{Button, GestureClick, Label, Popover, ScrolledWindow, Separator, TextTag, Widget, Window};
use lookin::core::app_types::App;
use lookin::preview::preview_doc::PreviewDoc;
use lookin::preview::preview_location::preview_location_shown;
use lookin::preview::preview_menu::preview_menu_attach;
use lookin::preview::preview_state;
use lookin::preview::preview_tagbar::{preview_tagbar_shown, preview_tagbar_wrap};
use lookin::widgets::minimap::{minimap_viewer_enabled, minimap_viewer_new};

pub const SUITE: Suite = Suite {
    name: "preview_menu",
    display: true,
    cases: &[("items", items), ("some_items", some_items), ("no_label", no_label)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

struct Fixture {
    app: App,
    win: Window,
    label: Label,
}

fn spin() {
    for _ in 0..50 {
        iterate(false);
    }
}

/// The app is kept (leaked), as the C test did
fn setup(minimap: bool) -> Fixture {
    let app = app_new();
    let win = Window::new();
    app.frame.window.set(Some(&win));
    win.set_default_size(600, 400);
    let nb = new_notebook(app);
    let view = text_view(app);
    let sw = ScrolledWindow::new();
    sw.set_child(Some(&view));
    let label = Label::new(Some("Preview"));
    nb.append_page(&preview_tagbar_wrap(app, sw.upcast_ref(), &view), Some(&label));
    win.set_child(Some(&nb));
    if minimap {
        crate::support::app::keep(minimap_viewer_new(app));
    }
    win.present();
    spin();
    preview_menu_attach(app);
    Fixture { app, win, label }
}

fn teardown(f: Fixture) {
    f.win.destroy();
    spin();
}

fn popover_of(f: &Fixture) -> Option<Popover> {
    children(&f.label).into_iter().find_map(|c| c.downcast().ok())
}

/// Right click on the label: TRUE when a menu shows
fn right_click(f: &Fixture) -> bool {
    let gesture = controllers::<GestureClick>(&f.label).pop().expect("a gesture");
    assert_eq!(gesture.button(), BUTTON_SECONDARY);
    if let Some(before) = popover_of(f) {
        before.popdown();
    }
    spin();
    press(&gesture, 1, 5.0, 5.0);
    spin();
    popover_of(f).is_some_and(visible)
}

/// The rows of the menu under w: "|---", or "|" and the row's parts
fn collect(w: &Widget, rows: &mut String) {
    for c in children(w) {
        if is::<Separator>(&c) {
            rows.push_str("|---");
        } else if is::<Button>(&c) {
            rows.push('|');
            for part in children(to::<Button>(&c).child().unwrap()) {
                if is::<Label>(&part) {
                    rows.push_str(if has_class(&part, "shortcut-badge") { " key " } else { "" });
                    rows.push_str(&label_text(&part));
                } else {
                    rows.push_str(if part.opacity() > 0.5 { "[x] " } else { "[ ] " });
                }
            }
        } else {
            collect(&c, rows);
        }
    }
}

/// The menu's rows ("|Copy Name|---|[x] Tagbar key o"...)
fn rows_of(f: &Fixture) -> String {
    let Some(pop) = popover_of(f) else { return "(none)".to_owned() };
    let mut rows = String::new();
    collect(pop.upcast_ref(), &mut rows);
    rows
}

fn clipboard_text(f: &Fixture) -> String {
    gui::clipboard_text(&f.win).unwrap_or("(none)".into())
}

#[track_caller]
fn click_row(f: &Fixture, name: &str) {
    let pop = popover_of(f).expect("a menu");
    let label = gui::find_label(&pop, name).expect("a row");
    click(gui::ancestor::<Button>(label).expect("a button"));
    // The menu closed
    assert!(!visible(&pop));
    drop(pop);
    spin();
}

fn set_headings(f: &Fixture) {
    let b = f.app.preview.buffer.get().unwrap();
    let heading = TextTag::new(Some("md_h1"));
    b.tag_table().add(&heading);
    b.insert_with_tags(&mut b.end_iter(), "Heading\n", &[&heading]);
    b.insert(&mut b.end_iter(), "{ \"a\": 1 }\n");
}

fn set_file(app: App, path: &str, name: &str) {
    preview_state::set_file(app, Some(path.as_bytes()), Some(name.as_bytes()));
}

fn items() {
    if no_display() {
        return;
    }
    let f = setup(true);
    let cwd = std::env::current_dir().unwrap();
    let repo_file = cwd.join("src").join("main.c").to_str().unwrap().to_owned();
    set_file(f.app, &repo_file, "main.c");
    set_headings(&f);
    let mut doc = PreviewDoc::new();
    doc.add_path(0, b"$.a");
    preview_location_shown(f.app, Some(&doc), Some(repo_file.as_bytes()));
    let buffer = f.app.preview.buffer.get().unwrap();
    buffer.place_cursor(&buffer.start_iter());
    assert!(right_click(&f));
    let rows = rows_of(&f);
    let minimap_on = minimap_viewer_enabled(f.app);
    let want = format!(
        "|Copy Name|Copy Git Relative Path|Copy Path|Copy Value Path key y|---|[ ] Tagbar key o|{} Minimap",
        if minimap_on { "[x]" } else { "[ ]" }
    );
    assert_eq!(rows, want);
    assert!(visible(popover_of(&f).unwrap()));
    // Each row does its action, the menu closed
    click_row(&f, "Copy Path");
    assert_eq!(clipboard_text(&f), repo_file);
    assert!(right_click(&f));
    click_row(&f, "Copy Name");
    assert_eq!(clipboard_text(&f), "main.c");
    assert!(right_click(&f));
    click_row(&f, "Copy Git Relative Path");
    assert_eq!(clipboard_text(&f), "src/main.c");
    assert!(right_click(&f));
    click_row(&f, "Copy Value Path");
    assert_eq!(clipboard_text(&f), "$.a");
    assert!(right_click(&f));
    click_row(&f, "Tagbar");
    assert!(preview_tagbar_shown(f.app));
    assert!(right_click(&f));
    click_row(&f, "Minimap");
    assert_eq!(minimap_viewer_enabled(f.app), !minimap_on);
    // The toggles marked as they are now
    assert!(right_click(&f));
    let rows = rows_of(&f);
    assert!(rows.contains("|[x] Tagbar key o"));
    assert!(rows.contains(if minimap_on { "|[ ] Minimap" } else { "|[x] Minimap" }));
    teardown(f);
}

fn some_items() {
    if no_display() {
        return;
    }
    // Outside a work tree, no value path, no headings, no minimap
    let f = setup(false);
    set_file(f.app, "/tmp/plain.txt", "plain.txt");
    assert!(right_click(&f));
    assert_eq!(rows_of(&f), "|Copy Name|Copy Path");
    teardown(f);

    // No file: the toggles only, without a line before them
    let f = setup(true);
    assert!(right_click(&f));
    let rows = rows_of(&f);
    assert!(rows.starts_with("|[") && rows.ends_with(" Minimap"));
    teardown(f);

    // A file and the minimap, no headings: the line before the toggle
    let f = setup(true);
    set_file(f.app, "/tmp/plain.txt", "plain.txt");
    assert!(right_click(&f));
    let rows = rows_of(&f);
    assert!(rows.starts_with("|Copy Name|Copy Path|---|[") && rows.ends_with(" Minimap"));
    teardown(f);

    // Nothing applies: no menu
    let f = setup(false);
    assert!(!right_click(&f));
    assert!(popover_of(&f).is_none());
    teardown(f);
}

fn no_label() {
    if no_display() {
        return;
    }
    let app = app_new();
    let nb = new_notebook(app);
    // A page added without a tab label (none until the notebook is
    // shown): nothing attached, nothing broken
    let page = Label::new(Some("page"));
    nb.append_page(&page, None::<&Widget>);
    assert!(nb.tab_label(&page).is_none());
    preview_menu_attach(app);
    assert!(nb.tab_label(&page).is_none());
}
