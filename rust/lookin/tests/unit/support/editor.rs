//! For the suites that need an editor tab: a new one (every field NULL, 0
//! or FALSE, as the C tests' g_new0), its application and path set.

use super::app::gstr;
use lookin::core::app_types::{AppData, EditorTab};

/// A new tab (`EditorTab::new_raw()`) of app (NULL: none), its path a
/// g_malloc'd copy of path (None: NULL); freed by tab_free() or never
pub fn tab_new(app: *mut AppData, path: Option<&str>) -> *mut EditorTab {
    let tab = EditorTab::new_raw();
    // SAFETY: a new tab, owned here
    let t = unsafe { &mut *tab };
    t.app = app;
    if let Some(p) = path {
        t.path = gstr(p);
    }
    tab
}

/// Free a tab of tab_new() (its strings and widgets left to the case)
///
/// # Safety
/// tab comes from tab_new() and is used no more
pub unsafe fn tab_free(tab: *mut EditorTab) {
    // SAFETY: the caller's contract
    unsafe { EditorTab::free_raw(tab) };
}
