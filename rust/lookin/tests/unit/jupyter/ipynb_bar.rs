//! ipynb_bar: the bar of a notebook tab over a tab made by hand
//! (support/ipynb_test_tab.rs), the effects of the tab's functions logged:
//! its parts and their order (the run buttons and the kernel's of
//! ipynb_run.rs first), Undo hidden and kept in t->undo_button, each button
//! calling what it should (the tagbar shown and hidden), the menu's items
//! (Clear Outputs only when there are outputs, the notebook marked changed;
//! Edit as JSON saving first, then the file opened as text in an editor
//! tab, nothing opened without a file). Needs a display.

use crate::support::display::no_display;
use crate::support::gui::{all, child, click as press, first, has_class, last, next, same, to, tooltip, visible};
use crate::support::ipynb_test_tab::{build_cells, root, set_no_focus, spin, tab, take_calls, IPYNB_TEST_DOC};
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::{Button, Label, MenuButton, Notebook, PolicyType, ScrolledWindow, Viewport, Widget};
use lookin::core::app_types::{App, Tab};
use lookin::editor::editor::{editor_free_tabs, editor_tab_of_path};
use lookin::jupyter::ipynb_bar::ipynb_bar_new;
use lookin::jupyter::ipynb_doc_outputs::ipynb_doc_cell_outputs;
use lookin::jupyter::ipynb_tab_private::IpynbTab;
use lookin::jupyter::ipynb_tagbar::{ipynb_tagbar_release, ipynb_tagbar_shown, ipynb_tagbar_wrap};

pub const SUITE: Suite = Suite {
    name: "ipynb_bar",
    display: true,
    init: Some(init),
    cases: &[("parts", parts), ("buttons", buttons), ("menu", menu)],
    ..Suite::BASE
};

// IpynbCellType of jupyter/ipynb_doc.rs
use lookin::jupyter::ipynb_doc::{IPYNB_CELL_CODE, IPYNB_CELL_MARKDOWN};

fn init() {
    setenv("LANGUAGE", "C");
}

/// The editor tab of path (opened by editor_open_text_file()) and how many
/// tabs app has
#[track_caller]
fn text_tab(app: App, path: &str) -> (Tab, usize) {
    (editor_tab_of_path(app, path.as_bytes()).expect("a tab"), app.editors.borrow().len())
}

fn assert_calls(expected: &str) {
    assert_eq!(take_calls(), expected);
}

/// The button of the bar with that tooltip
#[track_caller]
fn find_tip(w: &Widget, tip: &str) -> Widget {
    all(w).into_iter().find(|w| tooltip(w).as_deref() == Some(tip)).unwrap_or_else(|| panic!("no button {tip}"))
}

#[track_caller]
fn click(bar: &Widget, tip: &str) {
    press(find_tip(bar, tip));
}

fn make_bar(t: &IpynbTab) -> Widget {
    let bar = ipynb_bar_new(t);
    root(t).append(&bar);
    assert_calls("");
    bar
}

fn parts() {
    if no_display() {
        return;
    }
    let (t, win) = tab(Some(IPYNB_TEST_DOC));
    set_no_focus(true); // the focus given back by the popovers
    let old_undo = t.undo_button.w();
    let bar = &make_bar(&t);
    assert!(has_class(bar, "ipynb-bar"));
    assert!(t.undo_button.w() != old_undo);
    assert!(t.undo_button.w().is_ancestor(bar));
    assert!(!visible(t.undo_button.w()));
    // The actions clipped in a scrolled window, then the kernel button,
    // the headings button and the menu
    let clip: ScrolledWindow = to(first(bar));
    assert!(clip.hexpands());
    assert_eq!(clip.policy(), (PolicyType::External, PolicyType::Never));
    let kernel = next(&clip);
    assert!(same(&kernel, &t.kernel_button.w()));
    assert_eq!(tooltip(&kernel).as_deref(), Some("Choose the Kernel"));
    let headings = next(&kernel);
    assert_eq!(tooltip(&headings).as_deref(), Some("Show / Hide the Headings (Ctrl+K Ctrl+O)"));
    let more: MenuButton = to(next(&headings));
    assert_eq!(tooltip(&more).as_deref(), Some("More Actions"));
    assert!(more.next_sibling().is_none());
    // The run buttons first among the actions
    let actions = clip.child().unwrap();
    let actions = actions.downcast_ref::<Viewport>().and_then(|v| v.child()).unwrap_or(actions);
    assert_eq!(tooltip(first(&actions)).as_deref(), Some("Run Every Code Cell"));
    assert!(same(&child(&actions, 1), &t.interrupt_button.w()));
    assert!(same(&child(&actions, 2), &t.restart_button.w()));
    assert!(same(&last(&actions), &t.undo_button.w()));
    win.destroy();
}

fn buttons() {
    if no_display() {
        return;
    }
    let (t, win) = tab(Some(IPYNB_TEST_DOC));
    set_no_focus(true); // the focus given back by the popovers
    let bar = &make_bar(&t);
    t.current.set(2);
    click(bar, "Insert Code Cell Below (Alt+Enter)");
    assert_calls("status(Modified,0) rebuild(3)");
    assert_eq!(t.doc.borrow().cell_type(3), { IPYNB_CELL_CODE });
    t.current.set(2);
    click(bar, "Insert Markdown Cell Below");
    assert_calls("status(Modified,0) rebuild(3)");
    assert_eq!(t.doc.borrow().cell_type(3), { IPYNB_CELL_MARKDOWN });
    assert_eq!(t.doc.borrow().n_cells(), 6);
    t.doc.borrow_mut().remove_cell(3); // as it was
    t.doc.borrow_mut().remove_cell(3);
    build_cells(&t);
    // Undo (ipynb_select.rs): the cell deleted put back, the button hidden
    click(bar, "Undo the Last Delete, Cut or Merge");
    assert_calls("");
    let cell = t.doc.borrow_mut().take_cell(1).expect("a cell");
    t.deleted.borrow_mut().push(cell);
    t.deleted_at.set(1);
    t.undo_button.w().set_visible(true);
    click(bar, "Undo the Last Delete, Cut or Merge");
    assert_calls("status(Modified,0) rebuild(1)");
    assert_eq!(t.doc.borrow().n_cells(), 4);
    assert_eq!(t.deleted.borrow().len(), 0);
    assert!(!visible(t.undo_button.w()));
    t.save_source.remove(); // marked changed
                            // The headings: the tab's tagbar (ipynb_tagbar.rs) shown and hidden
    let scroll = t.scroll.w();
    root(&t).remove(&scroll);
    root(&t).prepend(&ipynb_tagbar_wrap(&t, scroll.upcast_ref()));
    click(bar, "Show / Hide the Headings (Ctrl+K Ctrl+O)");
    assert!(ipynb_tagbar_shown(&t) != 0);
    click(bar, "Show / Hide the Headings (Ctrl+K Ctrl+O)");
    assert_eq!(ipynb_tagbar_shown(&t), 0);
    assert_calls("");
    ipynb_tagbar_release(&t);
    win.destroy();
}

fn menu() {
    if no_display() {
        return;
    }
    let (t, win) = tab(Some(IPYNB_TEST_DOC));
    set_no_focus(true); // the focus given back by the popovers
    let bar = &make_bar(&t);
    let more: MenuButton = to(last(bar));
    let popover: Widget = more.popover().unwrap().upcast();
    let popover = &popover;
    more.popup();
    spin(50);
    assert!(visible(popover));
    // Outputs cleared once (marked changed, saved later): the menu closes first
    click(popover, "Clear the Outputs of Every Cell");
    assert_calls("status(Modified,0) rebuild(0)");
    assert!(!visible(popover));
    assert_eq!(ipynb_doc_cell_outputs(&t.doc.borrow(), 1, 0).len(), 0);
    assert!(t.dirty.get() != 0);
    assert_ne!(t.save_source.get(), 0);
    click(popover, "Clear the Outputs of Every Cell");
    assert_calls("");
    // Edit as JSON: no file yet, Save As refused (the tab closing): nothing more
    t.closed.set(1);
    click(popover, "Open the File as Text in an Editor Tab");
    assert_calls("");
    t.closed.set(0);
    // With a file: saved first, then opened as text in an editor tab of the
    // preview notebook (the real editor_open_text_file()); again: the same
    // tab
    let preview_nb = Notebook::new();
    preview_nb.append_page(&Label::new(Some("preview")), None::<&Widget>);
    t.app.notebook.set(Some(preview_nb.upcast_ref()));
    let dir = tmp_dir("test_ipynb_bar-XXXXXX");
    let path = dir.join("Saved.ipynb");
    t.path.put(path.to_str());
    click(popover, "Open the File as Text in an Editor Tab");
    assert_calls("status(Saved,0)");
    assert_eq!(t.dirty.get(), 0);
    assert_eq!(t.save_source.get(), 0);
    assert!(path.is_file());
    let (text, n_tabs) = text_tab(t.app, path.to_str().unwrap());
    assert_eq!(n_tabs, 1);
    assert_eq!(crate::support::text(&text.name).as_deref(), Some("Test.ipynb"));
    assert_eq!(preview_nb.page_num(&text.container.get().unwrap()), Some(1));
    preview_nb.set_current_page(Some(0));
    click(popover, "Open the File as Text in an Editor Tab");
    assert_calls("");
    let (again, n_tabs) = text_tab(t.app, path.to_str().unwrap());
    assert!(std::rc::Rc::ptr_eq(&again, &text));
    assert_eq!(n_tabs, 1);
    assert_eq!(preview_nb.current_page(), Some(1));
    let tabs = t.app.editors.borrow().clone();
    editor_free_tabs(t.app, tabs, 1);
    t.app.editors.borrow_mut().clear();
    t.app.notebook.clear();
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
    // The items: flat, their text on the left
    let item: Button = to(find_tip(popover, "Clear the Outputs of Every Cell"));
    assert!(has_class(&item, "flat"));
    assert_eq!(item.label().as_deref(), Some("Clear Outputs"));
    assert_eq!(to::<Label>(item.child().unwrap()).xalign(), 0.0);
    win.destroy();
}
