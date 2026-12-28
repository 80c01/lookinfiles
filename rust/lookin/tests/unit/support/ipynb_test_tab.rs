//! A Jupyter notebook tab made by hand for the suites of the files of the
//! tab (jupyter/ipynb_*.rs; was tests/ipynb_test_tab.h): an IpynbTab
//! (ipynb_tab_private.rs) over a notebook parsed from text, each cell a box
//! (.ipynb-cell) holding a head box and its source view (t->views), found
//! from its root as a real tab is (ipynb_tab_of()), with a kernel button.
//! The functions of the tab run for real: the log gets their effects, as
//! the calls they come from: focus(index,extending) when a view gets the
//! focus (the cell made current), status(text,error) when the status
//! changes (set again the same: not logged), and when the log is taken info
//! for the cell count set, rebuild(focus) for the cells built again
//! (queued: done by hand, the cells made again as here; done: made again as
//! here).

use super::app::app_new;
pub use super::app::spin;
use super::gui::{first, has_class, parent, to, wait_monitor};
use glib::clone::Downgrade;
use gtk4::prelude::*;
use gtk4::{EventControllerFocus, Label, Orientation, TextView, Widget, Window};
use lookin::jupyter::ipynb_doc::{CellKind, IpynbDoc};
use lookin::jupyter::ipynb_tab_private::{IpynbPage, IpynbTab};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// The name of the views made here (not the tab's own, built again)
const VIEW_NAME: &str = "ipynb-test-view";

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    /// the tab whose effects are logged
    static WATCHED: RefCell<Weak<IpynbTab>> = const { RefCell::new(Weak::new()) };
    /// the status set last, its error not logged yet
    static STATUS: RefCell<Option<String>> = const { RefCell::new(None) };
    /// the status emptied here: not logged
    static QUIET: Cell<bool> = const { Cell::new(false) };
    /// called once the cells are made here
    static ON_BUILD: Cell<Option<fn(&IpynbTab)>> = const { Cell::new(None) };
    /// the focus not logged (a popover gives it back)
    static NO_FOCUS: Cell<bool> = const { Cell::new(false) };
}

/// ipynb_test_no_focus = on
pub fn set_no_focus(on: bool) {
    NO_FOCUS.set(on);
}

/// ipynb_test_on_build = f
pub fn set_on_build(f: Option<fn(&IpynbTab)>) {
    ON_BUILD.set(f);
}

/// The tab whose effects are logged
fn watched() -> Option<Rc<IpynbTab>> {
    WATCHED.with_borrow(Weak::upgrade)
}

/// The effects of t logged from now on
pub fn set_watched(t: &Rc<IpynbTab>) {
    WATCHED.set(Downgrade::downgrade(t));
}

fn is_watched(t: &Weak<IpynbTab>) -> bool {
    WATCHED.with_borrow(|w| w.ptr_eq(t))
}

/// The status set last, its error known by now (set after the text): logged
fn flush_status() {
    let Some(status) = STATUS.take() else { return };
    let error = watched().is_some_and(|t| has_class(t.status.w(), "ipynb-error"));
    CALLS.with_borrow_mut(|c| c.push_str(&format!("{status},{}) ", error as i32)));
}

/// ipynb_test_log(): one call logged
pub fn log(text: &str) {
    flush_status();
    CALLS.with_borrow_mut(|c| {
        c.push_str(text);
        c.push(' ');
    });
}

/// The effects of the tab's functions since the last time, logged
fn log_effects() {
    let Some(t) = watched() else { return };
    flush_status();
    QUIET.set(true);
    t.status.w().set_text("");
    QUIET.set(false);
    let rebuilt = t.views.at(0).is_none_or(|v| v.widget_name() != VIEW_NAME);
    // (built again for real: the count set with it, not logged)
    if !t.info.w().text().is_empty() && !(rebuilt && !t.rebuild_source.is_set()) {
        log("info");
    }
    t.info.w().set_text("");
    if t.rebuild_source.is_set() || rebuilt {
        t.rebuild_source.remove();
        log(&format!("rebuild({})", t.focus_after.get()));
        t.current.set(t.focus_after.get());
        build_cells(&t);
    }
}

/// The calls logged since the last time, the log emptied
pub fn take_calls() -> String {
    log_effects();
    CALLS.with_borrow_mut(std::mem::take).trim_end().to_string()
}

/// A status set: logged as it comes (its error once the next one comes, or
/// when the log is taken: set after the text)
fn on_status(t: &Weak<IpynbTab>, label: &Label) {
    if QUIET.get() || !is_watched(t) {
        return;
    }
    flush_status(); // the one before
    STATUS.set(Some(format!("status({}", label.text())));
}

fn on_focus(t: &Weak<IpynbTab>, focus: &EventControllerFocus) {
    let Some(t) = t.upgrade().filter(|_| is_watched(t)) else { return };
    let Some(i) = focus.widget().and_then(|v| t.views.index_of(&v)) else { return };
    if !NO_FOCUS.get() {
        log(&format!("focus({i},{})", t.extending.get() as u8));
    }
    t.current.set(i as u32);
}

/// The root of the tab
pub fn root(t: &IpynbTab) -> gtk4::Box {
    to(t.root.widget().expect("the page"))
}

/// The source view of the cell at index i
#[track_caller]
pub fn view_of(t: &IpynbTab, i: u32) -> TextView {
    to(t.views.at(i as usize).expect("a cell"))
}

/// The box of the cell at index i
#[track_caller]
pub fn cell_of(t: &IpynbTab, i: u32) -> gtk4::Box {
    to(parent(view_of(t, i)))
}

/// The head of the cell at index i
#[track_caller]
pub fn head_of(t: &IpynbTab, i: u32) -> gtk4::Box {
    to(first(cell_of(t, i)))
}

/// ipynb_test_build_cells(): the cells made again from the notebook
pub fn build_cells(t: &IpynbTab) {
    let cells = t.cells_box.w();
    while let Some(c) = cells.first_child() {
        cells.remove(&c);
    }
    t.views.clear();
    for i in 0..t.doc.borrow().n_cells() as u32 {
        let cell = gtk4::Box::new(Orientation::Vertical, 0);
        cell.add_css_class("ipynb-cell");
        cell.append(&gtk4::Box::new(Orientation::Horizontal, 4));
        let view = TextView::new();
        view.set_widget_name(VIEW_NAME);
        let source = String::from_utf8(t.doc.borrow().source(i).to_vec()).unwrap();
        view.buffer().set_text(&source);
        let focus = EventControllerFocus::new();
        let weak = t.weak();
        focus.connect_enter(move |focus| on_focus(&weak, focus));
        view.add_controller(focus);
        cell.append(&view);
        cells.append(&cell);
        t.views.push(view.upcast_ref());
    }
    if let Some(f) = ON_BUILD.get() {
        f(t);
    }
}

/// A tab over the notebook json (None: one empty code cell), its root in a
/// window (the second value, destroyed by the caller)
pub fn tab(json: Option<&str>) -> (Rc<IpynbTab>, Window) {
    let t = Rc::new(IpynbTab::new(app_new()));
    let win = Window::new();
    t.app.frame.window.set(Some(&win));
    t.app.editors.tagbar_width.set(180);
    t.doc.put(match json {
        Some(j) => IpynbDoc::parse(j.as_bytes()).expect("a notebook"),
        None => {
            let mut d = IpynbDoc::new();
            d.insert_cell(0, CellKind::Code);
            d
        }
    });
    let root = IpynbPage::new(t.clone()); // owns the tab, sets t->root
    t.tab_label.put(&gtk4::Box::new(Orientation::Horizontal, 0));
    t.label_text.put(&Label::new(Some("Test.ipynb")));
    t.tab_label.w().append(&t.label_text.w());
    t.cells_box.put(&gtk4::Box::new(Orientation::Vertical, 6));
    t.scroll.put(&gtk4::ScrolledWindow::new());
    t.scroll.w().set_vexpand(true);
    t.scroll.w().set_child(Some(&t.cells_box.w()));
    root.append(&t.scroll.w());
    t.kernel_button.put(&gtk4::MenuButton::new());
    t.info.put(&Label::new(Some("")));
    t.status.put(&Label::new(Some("")));
    let weak = t.weak();
    t.status.w().connect_label_notify(move |label| on_status(&weak, label));
    root.append(&t.status.w());
    root.append(&t.info.w());
    t.undo_button.put(&gtk4::Button::with_label("Undo"));
    t.undo_button.w().set_visible(false);
    root.append(&t.undo_button.w());
    t.name.put(Some("Test.ipynb"));
    t.dir.put(glib::tmp_dir().to_str());
    set_watched(&t);
    build_cells(&t);
    win.set_child(Some(&root));
    win.present();
    wait_monitor(&win);
    // Shown, no cell with the focus, nothing logged
    spin(20);
    RootExt::set_focus(&win, None::<&Widget>);
    take_calls();
    (t, win)
}

/// A notebook: a heading, a code cell with an output, a second heading, a
/// code cell without outputs
pub const IPYNB_TEST_DOC: &str = concat!(
    "{\"cells\": [{\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"# Title\\n\", \"text\"]},",
    " {\"cell_type\": \"code\", \"execution_count\": 3, \"metadata\": {}, \"outputs\": [{\"name\": \"stdout\",",
    " \"output_type\": \"stream\", \"text\": [\"hello\\n\"]}], \"source\": [\"print('hello')\"]},",
    " {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"## Part\"]},",
    " {\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [], \"source\": [\"x = 1\\n\", \"y = 2\"]}],",
    " \"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 5}"
);
