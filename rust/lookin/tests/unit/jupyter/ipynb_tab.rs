//! ipynb_tab (ipynb_tab.rs and ipynb_tab_cells.rs): notebook tabs in a
//! window made by hand (an AppData with the preview notebook and an editor
//! panel, hidden while empty; the real editor notebooks place the pages).
//! Opening (not a notebook, not JSON, empty, the same file again, a name
//! given), the cells built (prompts, Markdown rendered, the cell with the
//! focus), shown again after a run, rendered or edited, typed in, inserted;
//! the tab's keys (Alt+Enter, Alt+Delete, Ctrl+Down, Ctrl+K Ctrl+O); new
//! notebooks named as Jupyter does; the workspaces; the tagbars; saving and
//! closing. Needs a display.

use crate::support::app::{app_new, new_notebook, spin};
use crate::support::display::no_display;
use crate::support::gui::{controllers, has_class, key_to, label_text, parent, to, tooltip, visible};
use crate::support::ipynb_test_tab::{cell_of, root, take_calls, view_of, IPYNB_TEST_DOC};
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gd;
use gtk4::prelude::*;
use gtk4::{EventControllerKey, Label, Notebook, Orientation, PropagationPhase, Widget, Window};
use lookin::core::app_types::App;
use lookin::editor::editor_notebooks::{notebook_of_page, page_is_movable};
use lookin::jupyter::ipynb_tab::*;
use lookin::jupyter::ipynb_tab_cells::{
    ipynb_tab_focus_cell, ipynb_tab_insert_cell, ipynb_tab_refresh_cell, ipynb_tab_refresh_time, ipynb_tab_render_cell,
};
use lookin::jupyter::ipynb_tab_private::{tab_of_widget, IpynbTab};
use lookin::jupyter::ipynb_tagbar::ipynb_tagbar_shown;
use lookin::widgets::dialog::window_overlay_new;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "ipynb_tab",
    display: true,
    cases: &[("open", open), ("cells", cells), ("keys", keys), ("untitled", untitled), ("save", save)],
    ..Suite::BASE
};

// IpynbCellType of jupyter/ipynb_doc.rs
use lookin::jupyter::ipynb_doc::{IPYNB_CELL_CODE, IPYNB_CELL_MARKDOWN};

thread_local! {
    static APP: Cell<Option<App>> = const { Cell::new(None) };
    static WIN: RefCell<Option<Window>> = const { RefCell::new(None) };
    static FOLDER: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn app() -> App {
    APP.get().expect("the application")
}

fn folder() -> PathBuf {
    FOLDER.with_borrow(|f| f.clone().expect("folder"))
}

/// The preview notebook
fn preview() -> Notebook {
    to(app().notebook.get().unwrap())
}

/// The notebook of the editor panel
fn panel() -> Notebook {
    to(app().editor_notebook.get().expect("the editor panel"))
}

/// t's page is the current, movable page of nb (the real editor notebooks)
#[track_caller]
fn assert_page_in(t: &IpynbTab, nb: &Notebook) {
    let page: Widget = root(t).upcast();
    assert!(notebook_of_page(&page).as_ref() == Some(nb));
    assert_eq!(nb.current_page(), nb.page_num(&page));
    assert!(page_is_movable(&page));
}

fn assert_calls(expected: &str) {
    assert_eq!(take_calls(), expected);
}

fn file_in(name: &str) -> String {
    folder().join(name).to_str().unwrap().to_string()
}

fn write_file(name: &str, text: &str) {
    std::fs::write(file_in(name), text).unwrap();
}

fn setup() {
    setenv("LANGUAGE", "C");
    FOLDER.set(Some(tmp_dir("test-ipynb-tab-XXXXXX")));
    write_file("doc.ipynb", IPYNB_TEST_DOC);
    write_file("bad.ipynb", "{not json");
    write_file("empty.ipynb", " \n");
    write_file("text.txt", "text");
    write_file("notebook.json", IPYNB_TEST_DOC);
    let app = app_new();
    APP.set(Some(app));
    app.base_dir.set(Some(folder().to_str().unwrap().as_bytes()));
    app.editor_tagbar_width.set(180);
    app.num_workspaces.set(2);
    let win = Window::new();
    win.set_default_size(800, 600);
    app.window.set(Some(&win));
    let nb = new_notebook(app);
    // (its tabs left empty warn under Xvfb: GtkGizmo's min height -3)
    nb.set_show_tabs(false);
    let editor_box = gtk4::Box::new(Orientation::Horizontal, 0);
    editor_box.set_visible(false);
    app.editor_box.set(Some(editor_box.upcast_ref()));
    let bx = gtk4::Box::new(Orientation::Horizontal, 0);
    bx.append(&nb);
    bx.append(&editor_box);
    win.set_child(Some(&window_overlay_new(Some(bx.upcast_ref()))));
    win.present();
    WIN.set(Some(win));
    spin(30);
}

fn teardown() {
    WIN.take().expect("the window").destroy();
    spin(30);
    take_calls();
    // (the folder holds files only)
    let _ = std::fs::remove_dir_all(folder());
    FOLDER.set(None);
    // app kept: a timer may still hold it
}

fn find_tab(path: &str) -> Option<Rc<IpynbTab>> {
    ipynb_tab_find_path(app(), path.as_bytes())
}

/// The file opened as a notebook, or not (None: as expected)
#[track_caller]
fn open_file(name: &str, given: Option<&str>, dedicated: bool, expect: bool) -> Option<Rc<IpynbTab>> {
    let path = file_in(name);
    assert_eq!(ipynb_tab_open(app(), given.map(str::as_bytes), path.as_bytes(), dedicated), expect);
    let t = find_tab(&path);
    spin(50);
    t
}

#[track_caller]
fn open_tab(name: &str, given: Option<&str>, dedicated: bool) -> Rc<IpynbTab> {
    open_file(name, given, dedicated, true).expect("a tab")
}

/// The In [n] prompt of the cell at index, None without one
fn prompt_of(t: &IpynbTab, i: u32) -> Option<String> {
    t.views.parts(i).and_then(|p| p.prompt).map(|l| l.text().to_string())
}

/// The run time label of the cell at index
fn time_of(t: &IpynbTab, i: u32) -> Label {
    t.views.parts(i).and_then(|p| p.time).expect("a time")
}

fn rendered_of(t: &IpynbTab, i: u32) -> Option<Widget> {
    t.views.parts(i).and_then(|p| p.rendered).map(|r| r.upcast())
}

/// The rendered text of a Markdown cell
#[track_caller]
fn markdown_of(t: &IpynbTab, i: u32) -> Widget {
    rendered_of(t, i).expect("a rendered cell")
}

fn send_key(w: impl AsRef<Widget>, capture: bool, keyval: i32, mods: u32) -> bool {
    let mut keys = controllers::<EventControllerKey>(w).into_iter();
    let ctrl = keys.find(|c| (c.propagation_phase() == PropagationPhase::Capture) == capture);
    key_to(&ctrl.expect("a key controller"), keyval, mods)
}

fn key_of(t: &IpynbTab, i: u32) -> u32 {
    t.doc.borrow().cell_key(i)
}

fn open() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    // Not a notebook (even holding one), not JSON: edited as text
    open_file("text.txt", None, false, false);
    open_file("notebook.json", None, false, false);
    open_file("bad.ipynb", None, false, false);
    let missing = file_in("missing.ipynb");
    assert!(!ipynb_tab_open(app, None, missing.as_bytes(), false));
    assert_calls("");
    assert_eq!(preview().n_pages(), 0);
    // A notebook: its cells, in a page like a file's
    let t = open_tab("doc.ipynb", None, false);
    assert_calls("");
    assert_page_in(&t, &preview()); // the editor panel is hidden
    assert!(Rc::ptr_eq(&tab_at(&preview(), 0), &t));
    assert_eq!(t.views.len(), 4);
    assert_eq!(label_text(t.status.w()), "Saved");
    assert_eq!(label_text(t.info.w()), "4 cells");
    assert_eq!(label_text(t.label_text.w()), "doc.ipynb");
    let path = file_in("doc.ipynb");
    assert_eq!(tooltip(t.tab_label.w()).as_deref(), Some(path.as_str()));
    assert_eq!(t.path.string().as_deref(), Some(path.as_str()));
    assert_eq!(t.dir.string().as_deref(), folder().to_str());
    assert_eq!(prompt_of(&t, 1).as_deref(), Some("In [3]:"));
    assert_eq!(prompt_of(&t, 3).as_deref(), Some("In [ ]:"));
    assert!(prompt_of(&t, 0).is_none());
    // Markdown rendered, its source hidden; the first cell current
    assert!(visible(markdown_of(&t, 0)));
    assert!(!visible(view_of(&t, 0)));
    assert!(rendered_of(&t, 1).is_none());
    assert_eq!(t.current.get(), 0);
    assert!(has_class(cell_of(&t, 0), "ipynb-current"));
    assert!(!has_class(cell_of(&t, 1), "ipynb-current"));
    // Opened again: the same tab
    assert!(ipynb_tab_open(app, None, path.as_bytes(), true));
    spin(20);
    assert_calls("");
    assert_eq!(preview().n_pages(), 1);
    // A blank file: a new notebook; the name given, a page of its own
    let e = open_tab("empty.ipynb", Some("Given.ipynb"), true);
    assert_calls("");
    assert_page_in(&e, &panel()); // in the editor panel, then shown
    assert!(Some(parent(panel())) == app.editor_box.get());
    assert!(visible(app.editor_box.get().unwrap()));
    assert!(app.editor_dedicated.get());
    assert_eq!(e.views.len(), 1); // one empty code cell
    assert_eq!(label_text(e.info.w()), "1 cell");
    assert_eq!(preview().n_pages(), 1);
    // Another one like a file: now the editor panel shows, there
    write_file("empty2.ipynb", "");
    let e2 = open_tab("empty2.ipynb", None, false);
    assert_page_in(&e2, &panel());
    assert_eq!(panel().n_pages(), 2);
    assert_eq!(app.ipynb_pages.len(), 3);
    teardown();
}

fn cells() {
    if no_display() {
        return;
    }
    setup();
    let t = open_tab("doc.ipynb", None, false);
    // Shown again after a run: count, running
    t.doc.borrow_mut().set_execution_count(3, 7);
    ipynb_tab_refresh_cell(&t, 3);
    assert_eq!(prompt_of(&t, 3).as_deref(), Some("In [7]:"));
    t.running.add(key_of(&t, 3));
    ipynb_tab_refresh_cell(&t, 3);
    assert_eq!(prompt_of(&t, 3).as_deref(), Some("In [*]:"));
    let time = time_of(&t, 3);
    assert!(visible(&time));
    assert_eq!(time.text(), "waiting");
    assert!(has_class(&time, "ipynb-run-waiting"));
    t.running.clear();
    ipynb_tab_refresh_time(&t, 3);
    assert!(!visible(&time));
    assert!(!has_class(&time, "ipynb-run-waiting"));
    ipynb_tab_refresh_cell(&t, 9); // out of range: nothing
                                   // Enter on a rendered cell: its source, focused; rendered again
    assert!(send_key(markdown_of(&t, 2), false, gd::GDK_KEY_Return, 0));
    assert!(visible(view_of(&t, 2)));
    assert!(!visible(markdown_of(&t, 2)));
    assert!(t.editing.contains(key_of(&t, 2)));
    spin(30);
    assert!(view_of(&t, 2).has_focus());
    assert_eq!(t.current.get(), 2);
    assert!(!send_key(markdown_of(&t, 2), false, gd::GDK_KEY_a, 0));
    ipynb_tab_render_cell(&t, 2);
    assert!(!visible(view_of(&t, 2)));
    assert!(visible(markdown_of(&t, 2)));
    assert_eq!(t.editing.len(), 0);
    // Typing: the notebook changed
    let b = view_of(&t, 3).buffer();
    b.insert(&mut b.start_iter(), "z = 3\n");
    assert_eq!(String::from_utf8(t.doc.borrow().source(3).to_vec()).unwrap(), "z = 3\nx = 1\ny = 2");
    assert!(t.dirty.get() != 0);
    assert_eq!(label_text(t.status.w()), "Modified");
    // A cell inserted: built again once idle, the new cell current
    ipynb_tab_insert_cell(&t, 1, IPYNB_CELL_MARKDOWN);
    assert_eq!(t.doc.borrow().n_cells(), 5);
    assert_ne!(t.rebuild_source.get(), 0);
    assert_eq!(t.views.len(), 4);
    spin(60);
    assert_eq!(t.rebuild_source.get(), 0);
    assert_eq!(t.views.len(), 5);
    assert_eq!(t.current.get(), 1);
    assert_eq!(label_text(t.info.w()), "5 cells");
    // An empty Markdown cell stays as its source
    assert!(visible(view_of(&t, 1)));
    assert!(!visible(markdown_of(&t, 1)));
    assert!(view_of(&t, 1).has_focus());
    // focus_cell: past the last, the last
    ipynb_tab_focus_cell(&t, 99);
    spin(30);
    assert!(view_of(&t, 4).has_focus());
    assert_eq!(t.current.get(), 4);
    teardown();
}

fn keys() {
    if no_display() {
        return;
    }
    setup();
    let t = open_tab("doc.ipynb", None, false);
    ipynb_tab_focus_cell(&t, 1);
    spin(30);
    // Alt+Enter: a code cell below
    assert!(send_key(root(&t), true, gd::GDK_KEY_Return, gd::GDK_ALT_MASK));
    spin(60);
    assert_eq!(t.views.len(), 5);
    assert_eq!(t.doc.borrow().cell_type(2), { IPYNB_CELL_CODE });
    assert_eq!(t.current.get(), 2);
    // Alt+Shift+Enter: above
    assert!(send_key(root(&t), true, gd::GDK_KEY_KP_Enter, gd::GDK_ALT_MASK | gd::GDK_SHIFT_MASK));
    spin(60);
    assert_eq!(t.views.len(), 6);
    assert_eq!(t.current.get(), 2);
    // Alt+Delete: the cell goes
    assert!(send_key(root(&t), true, gd::GDK_KEY_Delete, gd::GDK_ALT_MASK));
    spin(60);
    assert_eq!(t.views.len(), 5);
    // Ctrl+Down: the next cell
    ipynb_tab_focus_cell(&t, 0);
    spin(30);
    assert!(send_key(root(&t), true, gd::GDK_KEY_Down, gd::GDK_CONTROL_MASK));
    spin(30);
    assert_eq!(t.current.get(), 1);
    // Ctrl+K Ctrl+O: the headings; Ctrl+K then another key: that key
    assert_eq!(ipynb_tagbar_shown(&t), 0);
    assert!(send_key(root(&t), true, gd::GDK_KEY_k, gd::GDK_CONTROL_MASK));
    assert!(t.chord_k.get() != 0);
    assert!(send_key(root(&t), true, gd::GDK_KEY_O, gd::GDK_CONTROL_MASK));
    assert_eq!(t.chord_k.get(), 0);
    assert!(ipynb_tagbar_shown(&t) != 0);
    assert!(send_key(root(&t), true, gd::GDK_KEY_K, gd::GDK_CONTROL_MASK));
    assert!(!send_key(root(&t), true, gd::GDK_KEY_x, 0));
    assert_eq!(t.chord_k.get(), 0);
    assert!(ipynb_tagbar_shown(&t) != 0);
    // Other keys go on; a closed tab takes none
    assert!(!send_key(root(&t), true, gd::GDK_KEY_a, gd::GDK_ALT_MASK));
    t.closed.set(1);
    assert!(!send_key(root(&t), true, gd::GDK_KEY_Return, gd::GDK_ALT_MASK));
    t.closed.set(0);
    teardown();
}

#[track_caller]
fn tab_at(nb: &Notebook, i: u32) -> Rc<IpynbTab> {
    tab_of_widget(&nb.nth_page(Some(i)).expect("a page")).expect("a tab")
}

fn untitled() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    let nb = &preview();
    ipynb_tab_new_untitled(app, nb);
    ipynb_tab_new_untitled(app, nb);
    write_file("Untitled2.ipynb", "");
    ipynb_tab_new_untitled(app, nb);
    spin(30);
    assert_calls("");
    assert_eq!(nb.n_pages(), 3);
    let names = ["Untitled.ipynb", "Untitled1.ipynb", "Untitled3.ipynb"];
    for (i, name) in names.iter().enumerate() {
        let u = tab_at(nb, i as u32);
        assert_eq!(u.name.string().as_deref(), Some(*name));
        assert!(page_is_movable(root(&u).upcast_ref()));
    }
    assert_eq!(nb.current_page(), Some(2));
    assert!(!visible(app.editor_box.get().unwrap())); // the preview notebook's: no panel
    let t = tab_at(nb, 0);
    assert!(t.path.is_none());
    assert_eq!(t.dir.string().as_deref(), folder().to_str());
    assert_eq!(label_text(t.status.w()), "Not saved yet (Ctrl+S to choose a file)");
    assert!(tooltip(t.tab_label.w()).is_none());
    assert_eq!(t.views.len(), 1);
    // Workspaces: the tabs kept while another shows
    let ws = &app.workspaces[0];
    ipynb_tab_workspace_hidden(app, ws);
    assert_eq!(nb.n_pages(), 0);
    assert_eq!(ws.ipynb_pages.len(), 3);
    assert!(tab_of_widget(&ws.ipynb_pages.snapshot()[0]).is_some_and(|p| Rc::ptr_eq(&p, &t)));
    ipynb_tab_workspace_shown(app, ws);
    assert!(ws.ipynb_pages.is_empty());
    assert_eq!(nb.n_pages(), 3);
    assert!(Rc::ptr_eq(&tab_at(nb, 0), &t));
    // The tagbars
    ipynb_tab_set_tagbar_shown(app, 1);
    assert!(ipynb_tagbar_shown(&t) != 0);
    assert!(ipynb_tab_tagbar_list(root(&t).upcast_ref()).is_some());
    assert!(ipynb_tab_tagbar_list(&app.notebook.get().unwrap()).is_none());
    ipynb_tab_set_tagbar_shown(app, 0);
    assert_eq!(ipynb_tagbar_shown(&t), 0);
    // Closing the page shown (nothing to save)
    nb.set_current_page(Some(1));
    spin(30);
    assert!(ipynb_tab_close_shown(app) != 0);
    assert_calls("");
    assert_eq!(nb.n_pages(), 2);
    assert_eq!(tab_at(nb, 0).name.string().as_deref(), Some("Untitled.ipynb"));
    assert_eq!(tab_at(nb, 1).name.string().as_deref(), Some("Untitled3.ipynb"));
    assert_eq!(app.ipynb_pages.len(), 2);
    // A workspace removed: its tabs go
    ipynb_tab_workspace_removed(app, ws);
    assert_eq!(nb.n_pages(), 0);
    assert!(ws.ipynb_pages.is_empty());
    spin(30);
    assert_eq!(app.ipynb_pages.len(), 0);
    assert_eq!(ipynb_tab_close_shown(app), 0);
    teardown();
}

fn save() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    let t = open_tab("doc.ipynb", None, false);
    assert_calls("");
    assert_page_in(&t, &preview());
    // No focus in a tab: not this one's Ctrl+S
    WIN.with_borrow(|w| RootExt::set_focus(w.as_ref().unwrap(), None::<&Widget>));
    assert_eq!(ipynb_tab_save_focused(app), 0);
    let b = view_of(&t, 3).buffer();
    b.set_text("saved = 1");
    assert!(t.dirty.get() != 0);
    view_of(&t, 3).grab_focus();
    spin(30);
    assert!(ipynb_tab_save_focused(app) != 0);
    assert_eq!(t.dirty.get(), 0);
    assert_eq!(label_text(t.status.w()), "Saved");
    let path = file_in("doc.ipynb");
    assert!(std::fs::read_to_string(&path).unwrap().contains("saved = 1"));
    // save_all: every tab's changes
    b.set_text("again = 2");
    ipynb_tab_save_all(app);
    assert_eq!(t.dirty.get(), 0);
    assert!(std::fs::read_to_string(&path).unwrap().contains("again = 2"));
    // Closed with the focus in it: gone, found no more
    assert!(ipynb_tab_close_shown(app) != 0);
    assert_calls("");
    assert!(find_tab(&path).is_none());
    assert_eq!(preview().n_pages(), 0);
    teardown();
}
