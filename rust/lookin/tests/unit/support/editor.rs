//! For the suites that need an editor tab: a new one (every field NULL, 0
//! or FALSE, as the C tests' g_new0), its application and path set.

use super::app::keep;
use super::gui::{buffer_text, children, to};
use gtk4::prelude::*;
use gtk4::{Overlay, Popover, TextBuffer, TextView};
use lookin::core::app_types::App;
use lookin::core::app_types::{EditorTab, Tab};
use std::cell::RefCell;

/// A new tab of app (NULL: none), its path a copy of path (None: NULL),
/// owned by the Tab returned and by the lists it is put in
pub fn tab_new(app: impl Into<Option<App>>, path: Option<&str>) -> Tab {
    let tab = EditorTab::default();
    tab.app.set(app.into());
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

/// A new tab on path, named after it, its new buffer holding text (no view)
pub fn buffer_tab(app: impl Into<Option<App>>, path: &str, text: &str) -> Tab {
    let tab = tab_new(app, Some(path));
    tab.name.set(Some(path.rsplit('/').next().unwrap().as_bytes()));
    let buffer = keep(TextBuffer::new(None));
    buffer.set_text(text);
    tab.buffer.set(Some(&buffer));
    tab
}

/// The same with a view on the buffer
pub fn text_tab(app: impl Into<Option<App>>, path: &str, text: &str) -> Tab {
    let tab = buffer_tab(app, path, text);
    tab.view.set(Some(keep(TextView::with_buffer(&buffer(&tab))).upcast_ref()));
    tab
}

/// tab.container: an overlay on the view, where the popovers go
pub fn overlay(tab: &Tab) -> Overlay {
    let overlay = keep(Overlay::new());
    overlay.set_child(Some(&view(tab)));
    tab.container.set(Some(overlay.upcast_ref()));
    overlay
}

/// The popover of the tab's overlay
pub fn popover(tab: &Tab) -> Option<Popover> {
    children(tab.container.get().expect("a container")).into_iter().find_map(|w| w.downcast().ok())
}

/// The popover of the tab's overlay is shown
pub fn popover_shown(tab: &Tab) -> bool {
    popover(tab).is_some_and(|p| p.get_visible())
}

#[track_caller]
pub fn buffer(tab: &Tab) -> TextBuffer {
    tab.buffer.get().expect("a buffer")
}

#[track_caller]
pub fn view(tab: &Tab) -> TextView {
    to(tab.view.get().expect("a view"))
}

/// The whole text of the tab
pub fn tab_text(tab: &Tab) -> String {
    buffer_text(&buffer(tab), true)
}

/// The cursor of the tab: its line, the byte in the line
pub fn cursor(tab: &Tab) -> (i32, i32) {
    let b = buffer(tab);
    let at = b.iter_at_mark(&b.get_insert());
    (at.line(), at.line_index())
}

/// The cursor put at a character offset
pub fn cursor_at(tab: &Tab, offset: i32) {
    let b = buffer(tab);
    b.place_cursor(&b.iter_at_offset(offset));
}

/// The cursor put at a character of a line
#[track_caller]
pub fn cursor_at_line(tab: &Tab, line: i32, offset: i32) {
    let b = buffer(tab);
    b.place_cursor(&b.iter_at_line_offset(line, offset).expect("a place"));
}

/// The ranges of a tag as "[s e]..." in character offsets (empty without it)
pub fn tag_ranges(b: &TextBuffer, name: &str) -> String {
    let (Some(tag), mut it, mut s) = (b.tag_table().lookup(name), b.start_iter(), String::new()) else {
        return String::new();
    };
    loop {
        if it.starts_tag(Some(&tag)) {
            s.push_str(&format!("[{}", it.offset()));
        } else if it.ends_tag(Some(&tag)) {
            s.push_str(&format!(" {}]", it.offset()));
        }
        if !it.forward_to_tag_toggle(Some(&tag)) {
            return s;
        }
    }
}

/// A GtkSourceBuffer (an editor's buffer: a second view can share it), a
/// text buffer where GtkSourceView is left out
pub fn source_buffer() -> TextBuffer {
    #[cfg(have_gsv)]
    {
        extern "C" {
            fn gtk_source_buffer_new(table: *mut std::ffi::c_void) -> *mut gtk4::ffi::GtkTextBuffer;
        }
        // SAFETY: GTK started; the new buffer is handed over
        unsafe { gtk4::glib::translate::from_glib_full(gtk_source_buffer_new(std::ptr::null_mut())) }
    }
    #[cfg(not(have_gsv))]
    TextBuffer::new(None)
}
