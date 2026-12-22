//! For the suites that need an editor tab: a new one (every field NULL, 0
//! or FALSE, as the C tests' g_new0), its application and path set.

use lookin::core::app_types::{AppData, EditorTab, RawTab, Tab};
use std::cell::RefCell;

/// A new tab (leaked: its strong reference is the raw pointer's) of app
/// (NULL: none), its path a copy of path (None: NULL); released by
/// tab_free() or never
pub fn tab_new(app: *mut AppData, path: Option<&str>) -> RawTab {
    let mut tab = EditorTab::default();
    // SAFETY: NULL or an AppData of app_new(), never freed
    tab.app = unsafe { app.as_ref() };
    if let Some(p) = path {
        tab.path.set(Some(p.as_bytes()));
    }
    std::rc::Rc::into_raw(std::rc::Rc::new(tab)).cast_mut()
}

/// A new tab of app, owned by the Tab returned: for the suites that keep
/// their tab themselves
pub fn tab_for(app: *mut AppData) -> Tab {
    let mut tab = EditorTab::default();
    // SAFETY: NULL or an AppData of app_new(), never freed
    tab.app = unsafe { app.as_ref() };
    std::rc::Rc::new(tab)
}

/// Release the reference tab_new() holds (the tab is freed with the last
/// list that owns it)
///
/// # Safety
/// tab comes from tab_new() and is used no more by the caller
pub unsafe fn tab_free(tab: RawTab) {
    // SAFETY: the caller's contract
    drop(unsafe { std::rc::Rc::from_raw(tab.cast_const()) });
}

/// The Tab of a tab_new() pointer, to put it in a list
#[track_caller]
pub fn tab_rc(tab: RawTab) -> Tab {
    // SAFETY: a tab of tab_new(), not released yet
    unsafe { EditorTab::from_raw(tab) }.expect("a tab")
}

/// The list holds exactly tabs
pub fn list_set(list: &RefCell<Vec<Tab>>, tabs: &[RawTab]) {
    *list.borrow_mut() = tabs.iter().map(|&t| tab_rc(t)).collect();
}

/// tab at the end of the list
pub fn list_push(list: &RefCell<Vec<Tab>>, tab: RawTab) {
    list.borrow_mut().push(tab_rc(tab));
}

/// tab out of the list
pub fn list_remove(list: &RefCell<Vec<Tab>>, tab: RawTab) {
    list.borrow_mut().retain(|t| !std::ptr::eq(std::rc::Rc::as_ptr(t), tab.cast_const()));
}

/// The tabs of the list, in order
pub fn list_ptrs(list: &RefCell<Vec<Tab>>) -> Vec<RawTab> {
    list.borrow().iter().map(EditorTab::as_raw).collect()
}

/// What raw() takes: a tab or none, as the functions return it
pub trait Raw {
    fn raw_tab(&self) -> RawTab;
}

impl Raw for Tab {
    fn raw_tab(&self) -> RawTab {
        EditorTab::as_raw(self)
    }
}

impl Raw for Option<Tab> {
    fn raw_tab(&self) -> RawTab {
        self.as_ref().map_or(std::ptr::null_mut(), EditorTab::as_raw)
    }
}

impl<T: Raw> Raw for &T {
    fn raw_tab(&self) -> RawTab {
        (**self).raw_tab()
    }
}

/// The pointer the suites keep for a tab returned (NULL: none)
pub fn raw(tab: impl Raw) -> RawTab {
    tab.raw_tab()
}
