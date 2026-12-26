//! new_tab_menu, on the real editor and Applications tab: the + button goes
//! at the end of a notebook's tab bar (also of each editor notebook made
//! after new_tab_menu_init()), its menu lists Applications, Editor,
//! Terminal and Diagnostics (Terminal greyed out with why without VTE) and
//! opens them in that notebook; a menu of a notebook gone opens nothing.
//! Needs a display: skipped without one.

use crate::support::app::{app_new, label_page, notebook, spin, viewer_box};
use crate::support::display::no_display;
use crate::support::gui::{child, children, click, has_class, label_text, sensitive, tooltip, window};
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::{Notebook, Orientation, PackType, Popover, Widget, Window};
use lookin::chrome::new_tab_menu::{self, new_tab_menu_init};
use lookin::core::app_types::App;
use lookin::core::view_modes::EditorMode;
use lookin::editor::editor_notebooks::{editor_set_notebook_hook, new_notebook};
use lookin::widgets::dialog::window_overlay_new;
use std::cell::RefCell;
use std::path::PathBuf;

pub const SUITE: Suite = Suite {
    name: "new_tab_menu",
    display: true,
    cases: &[("menu", menu), ("editor_notebooks", editor_notebooks)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn init() {
    let dir = tmp_dir("test-new-tab-menu-XXXXXX");
    setenv("XDG_DATA_HOME", dir.join("data").to_str().unwrap());
    setenv("XDG_CONFIG_HOME", dir.join("config").to_str().unwrap());
    setenv("LANGUAGE", "C");
    DIR.set(Some(dir));
}

fn fini() {
    if let Some(dir) = DIR.take() {
        let _ = std::fs::remove_dir_all(dir);
    }
}

struct World {
    app: App,
    win: Window,
    editors: gtk4::Box,
}

fn settle() {
    spin(100);
}

fn world_new() -> World {
    let app = app_new();
    app.workspaces.count.set(1);
    app.editors.default_mode.set(EditorMode::Emacs);
    app.settings_update(|s| s.update_preview = true);
    let text = gtk4::TextView::new();
    app.preview.text_view.set(Some(&text));
    app.preview.buffer.set(Some(&text.buffer()));
    let viewer = viewer_box(app);
    label_page(&notebook(app), "preview", "Preview");
    viewer.append(&text);
    let editors = gtk4::Box::new(Orientation::Vertical, 0);
    app.editors.panel.set(Some(editors.upcast_ref()));
    let bx = gtk4::Box::new(Orientation::Horizontal, 0);
    bx.append(&viewer);
    bx.append(&editors);
    let win = window(window_overlay_new(Some(bx.upcast_ref())));
    win.set_default_size(900, 700);
    app.frame.window.set(Some(&win));
    settle();
    World { app, win, editors }
}

fn world_free(w: &World) {
    editor_set_notebook_hook(None);
    w.win.destroy();
    settle();
}

fn plus_of(nb: &Notebook) -> Option<Widget> {
    nb.action_widget(PackType::End)
}

/// The open menu's box of items
fn menu_of(plus: &Widget) -> Option<Widget> {
    children(plus).into_iter().find_map(|c| c.downcast::<Popover>().ok()).and_then(|p| p.child())
}

fn item_text(item: &Widget) -> String {
    label_text(item.downcast_ref::<gtk4::Button>().unwrap().child().unwrap())
}

fn menu() {
    if no_display() {
        return;
    }
    let w = &world_new();
    let app = w.app;
    let nb = notebook(app);
    assert!(plus_of(&nb).is_none());
    new_tab_menu::attach(app, &nb);
    let plus = plus_of(&nb).unwrap();
    assert_eq!(plus.widget_name(), "tab-new-btn");
    assert!(!plus.is_focusable());
    assert_eq!(tooltip(&plus).as_deref(), Some("New Tab"));
    click(&plus);
    settle();
    let menu = menu_of(&plus).unwrap();
    const ITEMS: [&str; 4] = ["Applications", "Editor", "Terminal", "Diagnostics"];
    for (k, want) in ITEMS.iter().enumerate() {
        let item = child(&menu, k);
        assert_eq!(item_text(&item), *want);
        assert_eq!(item.widget_name(), "tab-context-btn");
    }
    assert_eq!(children(&menu).len(), ITEMS.len());
    #[cfg(have_vte)]
    assert!(sensitive(child(&menu, 2)));
    #[cfg(not(have_vte))]
    {
        assert!(!sensitive(child(&menu, 2)));
        assert_eq!(tooltip(child(&menu, 2)).as_deref(), Some("Needs VTE for GTK 4"));
    }
    // Editor: an editor tab in the mode of the Preferences; the menu goes
    click(child(&menu, 1));
    drop(menu);
    settle();
    assert!(menu_of(&plus).is_none());
    assert_eq!(app.editors.tabs.borrow().len(), 1);
    let tab = app.editors.tabs.borrow()[0].clone();
    assert_eq!(tab.mode.get(), EditorMode::Emacs);
    assert!(nb.page_num(&tab.container.get().unwrap()).is_some());
    // Applications: the Applications tab in that notebook
    click(&plus);
    settle();
    click(child(menu_of(&plus).unwrap(), 0));
    settle();
    assert!(has_class(nb.nth_page(nb.current_page()).unwrap(), "launcher"));
    world_free(w);
}

fn editor_notebooks() {
    if no_display() {
        return;
    }
    let w = &world_new();
    let app = w.app;
    let before = new_notebook(app);
    w.editors.append(&before);
    assert!(plus_of(&before).is_none());
    new_tab_menu_init();
    let enb = new_notebook(app);
    w.editors.append(&enb);
    settle();
    let plus = plus_of(&enb).unwrap();
    // Applications there
    click(&plus);
    settle();
    click(child(menu_of(&plus).unwrap(), 0));
    settle();
    assert_eq!(enb.n_pages(), 1);
    assert!(has_class(enb.nth_page(Some(0)).unwrap(), "launcher"));
    // A notebook taken out of the window while its menu is open: nothing
    click(&plus);
    settle();
    let menu = menu_of(&plus).unwrap();
    w.editors.remove(&enb);
    click(child(&menu, 1));
    settle();
    assert!(app.editors.tabs.borrow().is_empty());
    world_free(w);
}
