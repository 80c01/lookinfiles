//! ipynb_menu: the cell menu and Split Cell over a tab made by hand
//! (support/ipynb_test_tab.rs, the effects of the tab's functions logged):
//! a right click opens the menu on the tab's root, its entries for one cell
//! or for the selected cells, their keys, each entry closing the menu and
//! running its command on the cell clicked (the selection's commands for
//! real, Run sending the code cells to a kernel; nothing once the tab is
//! closed); Split Cell in the view's extra menu splitting the cell at the
//! cursor (the Markdown edit ended), or saying there is nothing to split.
//! Needs a display.

use crate::support::display::no_display;
use crate::support::gui::{children, click, click_of, is, label_text, press, to, visible};
use crate::support::ipynb_test_tab::{
    build_cells, head_of, root, set_no_focus, set_on_build, spin, tab, take_calls, view_of, IPYNB_TEST_DOC,
};
use crate::support::{setenv, Suite};
use gtk4::gdk::BUTTON_SECONDARY;
use gtk4::prelude::*;
use gtk4::{Button, Popover, PositionType, Separator, TextView, Widget};
use lookin::jupyter::ipynb_kernel::{IpynbKernel, IpynbKernelCallbacks};
use lookin::jupyter::ipynb_menu::{ipynb_menu_add_text, ipynb_menu_attach};
use lookin::jupyter::ipynb_run::ipynb_run_stop;
use lookin::jupyter::ipynb_tab_private::IpynbTab;

pub const SUITE: Suite = Suite {
    name: "ipynb_menu",
    display: true,
    init: Some(init),
    cases: &[("cell_menu", cell_menu), ("split", split)],
    ..Suite::BASE
};

// IPYNB_CELL_CODE of jupyter/ipynb_doc.rs
use lookin::jupyter::ipynb_doc::IPYNB_CELL_CODE;

fn init() {
    setenv("LANGUAGE", "C");
}

fn assert_calls(expected: &str) {
    assert_eq!(take_calls(), expected);
}

/// The cells made again (support/ipynb_test_tab.rs): their menu and extra menu
fn attach_menus(t: &IpynbTab) {
    for i in 0..t.views.len() {
        ipynb_menu_attach(t, i, &head_of(t, i));
        ipynb_menu_add_text(t, i, &view_of(t, i));
    }
}

fn popover_of(t: &IpynbTab) -> Option<Popover> {
    children(root(t)).into_iter().filter_map(|c| c.downcast().ok()).last()
}

#[track_caller]
fn menu_of(t: &IpynbTab) -> Popover {
    popover_of(t).expect("a menu")
}

fn right_click(t: &IpynbTab, index: u32) {
    press(&click_of(head_of(t, index), BUTTON_SECONDARY as i32), 1, 5.0, 5.0);
}

/// The label of an entry, or its keys (1: "" for none)
fn entry_text(entry: &Widget, i: usize) -> String {
    let row = to::<Button>(entry.clone()).child().unwrap();
    children(&row).get(i).map(label_text).unwrap_or_default()
}

/// The entries of the menu: "label|keys" each, separators as "-"
fn entries(popover: &Popover) -> String {
    let text = |c: &Widget| {
        if is::<Separator>(c) {
            "-;".to_string()
        } else {
            format!("{}|{};", entry_text(c, 0), entry_text(c, 1))
        }
    };
    children(popover.child().unwrap()).iter().map(text).collect()
}

#[track_caller]
fn entry(popover: &Popover, name: &str) -> Widget {
    let mut buttons = children(popover.child().unwrap()).into_iter().filter(|c| is::<Button>(c));
    buttons.find(|b| entry_text(b, 0) == name).unwrap_or_else(|| panic!("no entry {name}"))
}

#[track_caller]
fn choose(t: &IpynbTab, index: u32, name: &str) {
    right_click(t, index);
    click(entry(&menu_of(t), name));
    spin(20);
    assert!(popover_of(t).is_none()); // closed and gone
}

fn source_of(t: &IpynbTab, i: u32) -> String {
    String::from_utf8(t.doc.borrow().source(i).to_vec()).unwrap()
}

fn n_cells(t: &IpynbTab) -> u32 {
    t.doc.borrow().n_cells() as u32
}

fn key(t: &IpynbTab, i: u32) -> u32 {
    t.doc.borrow().cell_key(i)
}

fn cell_menu() {
    if no_display() {
        return;
    }
    let (t, win) = tab(Some(IPYNB_TEST_DOC));
    set_on_build(Some(attach_menus));
    set_no_focus(true);
    attach_menus(&t);
    spin(50);
    right_click(&t, 1);
    let popover = menu_of(&t);
    assert!(visible(&popover));
    assert_eq!(popover.position(), PositionType::Right);
    assert!(!popover.has_arrow());
    assert_eq!(
        entries(&popover),
        "Run Cell|Ctrl+Enter;Run This Cell and the Ones Below|;-;Copy Cell|Ctrl+Shift+C;\
         Cut Cell|Ctrl+Shift+X;Paste Cells Below|Ctrl+Shift+V;Merge with the Next Cell|Ctrl+Shift+M;-;\
         Insert Code Cell Above|Alt+Shift+Enter;Insert Code Cell Below|Alt+Enter;Move Cell Up|Alt+Up;\
         Move Cell Down|Alt+Down;-;Delete Cell|Alt+Delete;"
    );
    popover.popdown();
    drop(popover);
    spin(20);
    assert!(popover_of(&t).is_none());
    // Cells 1 to 3 selected (ipynb_select.rs): the menu of cell 2 is theirs
    t.anchor.set(t.doc.borrow().cell_key(1));
    t.current.set(3);
    right_click(&t, 2);
    assert_eq!(
        entries(&menu_of(&t)),
        "Run Cells|Ctrl+Enter;Run This Cell and the Ones Below|;-;Copy Cells|Ctrl+Shift+C;\
         Cut Cells|Ctrl+Shift+X;Paste Cells Below|Ctrl+Shift+V;Merge Cells|Ctrl+Shift+M;-;\
         Insert Code Cell Above|Alt+Shift+Enter;Insert Code Cell Below|Alt+Enter;Move Cells Up|Alt+Up;\
         Move Cells Down|Alt+Down;-;Delete Cells|Alt+Delete;"
    );
    menu_of(&t).popdown();
    spin(20);
    assert_calls("");
    // Insert drops the selection
    let n = n_cells(&t);
    choose(&t, 2, "Insert Code Cell Above");
    assert_calls("status(Modified,0) rebuild(2)");
    assert_eq!(t.anchor.get(), 0);
    assert_eq!(n_cells(&t), n + 1);
    assert_eq!(t.doc.borrow().cell_type(2), { IPYNB_CELL_CODE });
    choose(&t, 2, "Insert Code Cell Below");
    assert_calls("status(Modified,0) rebuild(3)");
    assert_eq!(n_cells(&t), n + 2);
    for _ in 2..4 {
        t.doc.borrow_mut().remove_cell(2); // as it was
    }
    build_cells(&t);
    // Run: the code cells sent to a kernel (one that starts and stays silent)
    let k = IpynbKernel::new(IpynbKernelCallbacks::default());
    let tmp = glib::tmp_dir();
    assert!(k.start(&[b"sh", b"-c", b"cat > /dev/null"], None, b"", tmp.to_str().unwrap().as_bytes()).is_ok());
    t.kernel.replace(Some(std::rc::Rc::new(k)));
    choose(&t, 3, "Run Cell");
    assert_eq!(t.running.len(), 1);
    assert!(t.running.contains(key(&t, 3)));
    choose(&t, 0, "Run This Cell and the Ones Below");
    assert_eq!(t.running.len(), 2);
    assert!(t.running.contains(key(&t, 1)));
    ipynb_run_stop(&t);
    take_calls(); // the cells marked changed
                  // The commands of ipynb_select.rs on the cell clicked
    choose(&t, 3, "Copy Cell");
    assert_calls("status(1 cell copied,0)");
    choose(&t, 0, "Paste Cells Below");
    assert_calls("status(Modified,0) rebuild(1)");
    t.anchor.set(0);
    assert_eq!(source_of(&t, 1), "x = 1\ny = 2");
    choose(&t, 1, "Cut Cell");
    assert_calls("status(1 cell copied,0) status(Modified,0) rebuild(1)");
    assert_eq!(n_cells(&t), 4);
    choose(&t, 2, "Merge with the Next Cell");
    assert_calls("status(2 cells merged,0) status(Modified,0) rebuild(2)");
    assert_eq!(n_cells(&t), 3);
    choose(&t, 1, "Move Cell Up");
    assert_calls("status(Modified,0) rebuild(0)");
    choose(&t, 1, "Move Cell Down");
    assert_calls("status(Modified,0) rebuild(2)");
    assert_eq!(source_of(&t, 0), "print('hello')");
    choose(&t, 0, "Delete Cell");
    assert_calls("status(Modified,0) rebuild(0)");
    assert_eq!(n_cells(&t), 2);
    // The tab closed: no menu; closed while it shows: the entry does nothing
    t.closed.set(true);
    right_click(&t, 1);
    assert!(popover_of(&t).is_none());
    t.closed.set(false);
    right_click(&t, 1);
    t.closed.set(true);
    click(entry(&menu_of(&t), "Delete Cell"));
    spin(20);
    assert_calls("");
    assert!(popover_of(&t).is_none());
    assert_eq!(n_cells(&t), 2);
    t.save_source.remove(); // marked changed
    win.destroy();
}

fn extra_menu(view: &TextView) -> String {
    let menu = view.extra_menu();
    assert_eq!(menu.n_items(), 1);
    let section = menu.item_link(0, "section").expect("a section");
    let text = |name| section.item_attribute_value(0, name, None).and_then(|v| v.get::<String>()).expect("a text");
    format!("{} {}", text("label"), text("action"))
}

fn place_cursor(view: &TextView, offset: i32) {
    let b = view.buffer();
    b.place_cursor(&b.iter_at_offset(offset));
}

fn split_at(view: &TextView) {
    let _ = view.activate_action("cell.split", None);
}

fn split() {
    if no_display() {
        return;
    }
    let (t, win) = tab(Some(IPYNB_TEST_DOC));
    set_on_build(Some(attach_menus));
    set_no_focus(true);
    attach_menus(&t);
    assert_eq!(extra_menu(&view_of(&t, 3)), "Split Cell cell.split");
    // "x = 1\ny = 2" split at the start of its second line
    let view = &view_of(&t, 3);
    place_cursor(view, 6);
    let n = n_cells(&t);
    split_at(view);
    assert_eq!(n_cells(&t), n + 1);
    assert_eq!(source_of(&t, 3), "x = 1");
    assert_eq!(source_of(&t, 4), "y = 2");
    assert_calls("status(Modified,0) rebuild(4)");
    assert!(t.dirty.get());
    // A Markdown cell being edited: no longer once split
    t.editing.add(key(&t, 0));
    let view = &view_of(&t, 0);
    place_cursor(view, 8);
    split_at(view);
    assert!(!t.editing.contains(key(&t, 1)));
    assert_eq!(t.editing.len(), 0);
    assert_calls("status(Modified,0) rebuild(1)");
    // At the very start: nothing to split
    let view = &view_of(&t, 2);
    place_cursor(view, 0);
    let n = n_cells(&t);
    split_at(view);
    assert_calls("status(Nothing to split here,0)");
    assert_eq!(n_cells(&t), n);
    // Closed: nothing
    t.closed.set(true);
    split_at(view);
    assert_calls("");
    t.save_source.remove(); // the save after the splits
    win.destroy();
}
