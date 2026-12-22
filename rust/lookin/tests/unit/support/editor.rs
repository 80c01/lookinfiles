//! For the suites that need an editor tab: a new one (every field NULL, 0
//! or FALSE, as the C tests' g_new0), its application and path set.

use lookin::core::app_types::{AppData, EditorTab, Tab};
use std::cell::RefCell;

/// A new tab of app (NULL: none), its path a copy of path (None: NULL),
/// owned by the Tab returned and by the lists it is put in
pub fn tab_new(app: *mut AppData, path: Option<&str>) -> Tab {
    let tab = EditorTab::default();
    // SAFETY: NULL or an AppData of app_new(), never freed
    tab.app.set(unsafe { app.as_ref() });
    if let Some(p) = path {
        tab.path.set(Some(p.as_bytes()));
    }
    std::rc::Rc::new(tab)
}

/// Whether tab is there and is this one
pub fn is_tab(tab: impl std::borrow::Borrow<Option<Tab>>, this: &Tab) -> bool {
    tab.borrow().as_ref().is_some_and(|t| std::rc::Rc::ptr_eq(t, this))
}

/// The list holds exactly tabs
pub fn list_set(list: &RefCell<Vec<Tab>>, tabs: &[Tab]) {
    *list.borrow_mut() = tabs.to_vec();
}

/// tab at the end of the list
pub fn list_push(list: &RefCell<Vec<Tab>>, tab: &Tab) {
    list.borrow_mut().push(tab.clone());
}

/// tab out of the list
pub fn list_remove(list: &RefCell<Vec<Tab>>, tab: &Tab) {
    list.borrow_mut().retain(|t| !std::rc::Rc::ptr_eq(t, tab));
}

/// The tabs of the list, in order (a copy: no borrow held)
pub fn list_tabs(list: &RefCell<Vec<Tab>>) -> Vec<Tab> {
    list.borrow().clone()
}

/// The same tabs, in the same order
pub fn same_tabs(a: &[Tab], b: &[Tab]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| std::rc::Rc::ptr_eq(a, b))
}
