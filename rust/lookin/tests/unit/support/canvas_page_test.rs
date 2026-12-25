//! For the suites of the Canvas page modules (canvas_clip, canvas_menu,
//! canvas_drag, canvas_keys, canvas_page, canvas_view...): a note written in
//! a temporary folder, opened with canvas_view_open() (an AppData with a
//! notebook of the test, no editor panel: the page goes into the notebook
//! here), shown in a window. (The old tests/canvas_page_test.h)

use crate::support::raw_slots::SetPtr;
use lookin::core::app_types::App;
use super::app::app_new;
use super::{borrowed, cstr, iterate, tmp_dir};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::canvas::canvas_doc::CanvasDoc;
use gtk4::glib::translate::ToGlibPtr;
use gtk4::prelude::*;
use lookin::canvas::canvas_item::{canvas_items, canvas_items_doc};
use lookin::canvas::canvas_page::canvas_page_of;
use lookin::canvas::canvas_page_private::{CanvasItemRef, CanvasPage};
use lookin::canvas::canvas_view::canvas_view_open_dir;
use crate::support::dialog::app_dialog_window_overlay_new;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub struct PageTest {
    pub app: App,
    pub win: *mut GtkWidget,
    /// temporary folder
    pub base: PathBuf,
    /// the note
    pub dir: PathBuf,
    pub page: Rc<CanvasPage>,
}

/// The main loop run for ms milliseconds
pub fn page_test_run(ms: u64) {
    super::app::spin(ms);
}

/// A PNG of w x h pixels of one colour at path
pub fn page_test_png(path: &Path, w: i32, h: i32, rgba: u32) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let p = cstr(path.to_str().unwrap());
    use gtk4::gdk_pixbuf::ffi as px;
    // SAFETY: a new pixbuf, saved and dropped
    unsafe {
        let pb = px::gdk_pixbuf_new(px::GDK_COLORSPACE_RGB, 1, 8, w, h);
        px::gdk_pixbuf_fill(pb, rgba);
        let ok = px::gdk_pixbuf_save(pb, p.as_ptr(), c"png".as_ptr(), null_mut(), std::ptr::null::<std::ffi::c_char>());
        assert!(ok != 0);
        glib::gobject_ffi::g_object_unref(pb.cast());
    }
}

/// Whether the window is on a monitor (popovers need one)
pub fn page_test_has_monitor(t: &PageTest) -> bool {
    // SAFETY: the test's window
    unsafe {
        let s = g::gtk_native_get_surface(t.win.cast());
        !s.is_null() && !gtk4::gdk::ffi::gdk_display_get_monitor_at_surface(g::gtk_widget_get_display(t.win), s).is_null()
    }
}

/// The note of doc in a temporary folder, opened and shown
pub fn page_test_open(doc: CanvasDoc) -> PageTest {
    let base = tmp_dir("canvas-test-XXXXXX");
    let dir = base.join("note");
    std::fs::create_dir_all(&dir).unwrap();
    let d = cstr(dir.to_str().unwrap());
    doc.save(&dir).expect("saved");
    // SAFETY: GTK started
    unsafe {
        let app = app_new();
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 800, 600);
        (*app).window.set_ptr(win.cast());
        crate::support::app::with_notebook(app);
        // (dialogs on the window's overlay, as in main.c)
        g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new((*app).notebook.ptr()));
        g::gtk_window_present(win.cast());
        let root = open_raw(app, d.to_str().unwrap(), Some("Note"));
        assert!(!root.is_null());
        let page = canvas_page_of(&*gtk4::glib::translate::from_glib_borrow::<_, gtk4::Widget>(root)).expect("a page");
        if g::gtk_notebook_page_num((*app).notebook.ptr().cast(), root.cast()) < 0 {
            let label: *mut GtkWidget = page.ui().tab_label.to_glib_none().0;
            g::gtk_notebook_append_page((*app).notebook.ptr().cast(), root.cast(), label);
        }
        let end = Instant::now() + Duration::from_secs(3);
        while !page.surface().is_mapped() && Instant::now() < end {
            iterate(false);
        }
        assert!(page.surface().is_mapped());
        let t = PageTest { app, win, base, dir, page };
        // (the focus moves once the window is active)
        while g::gtk_window_is_active(win.cast()) == 0 && Instant::now() < end {
            iterate(false);
        }
        // A popover is placed on the window's monitor, which a fresh X server
        // (CI) may report late: GDK then fails a monitor assertion
        while !page_test_has_monitor(&t) && Instant::now() < end {
            iterate(false);
        }
        page_test_run(100);
        t
    }
}

/// Close the window, free the AppData, remove the folder
pub fn page_test_close(t: PageTest) {
    // SAFETY: the test's window and AppData, freed once
    unsafe {
        g::gtk_window_destroy(t.win.cast());
        page_test_run(30);
        (*t.app).canvas_pages.clear();
    }
    let _ = std::fs::remove_dir_all(&t.base);
}

/// The items of the page, in drawing order
pub fn page_test_items(t: &PageTest) -> Vec<CanvasItemRef> {
    canvas_items(t.page.surface().upcast_ref())
}

/// The page surface, as a C widget
pub fn page_test_surface(t: &PageTest) -> *mut GtkWidget {
    t.page.surface().upcast_ref::<gtk4::Widget>().to_glib_none().0
}

/// The frame of a block, as a C widget
pub fn item_frame(it: &CanvasItemRef) -> *mut GtkWidget {
    it.borrow().frame_widget().map_or(null_mut(), |f| f.to_glib_none().0)
}

/// The content of a block, as a C widget
pub fn item_content(it: &CanvasItemRef) -> *mut GtkWidget {
    it.borrow().content_widget().map_or(null_mut(), |c| c.to_glib_none().0)
}

/// The widgets of w with CSS class cls
pub fn page_test_count_class(w: *mut GtkWidget, cls: &str) -> u32 {
    let mut n = super::widget_tree::has_class(w, cls) as u32;
    for c in super::widget_tree::children(w) {
        n += page_test_count_class(c, cls);
    }
    n
}

/// The button of w labelled label (mnemonic), or NULL
pub fn page_test_button(w: *mut GtkWidget, label: &str) -> *mut GtkWidget {
    // SAFETY: a live widget
    unsafe {
        if super::widget_tree::is_type(w, g::gtk_button_get_type()) && borrowed(g::gtk_button_get_label(w.cast())) == Some(label) {
            return w;
        }
    }
    for c in super::widget_tree::children(w) {
        let f = page_test_button(c, label);
        if !f.is_null() {
            return f;
        }
    }
    null_mut()
}

/// The page's blocks as a document
pub fn page_test_doc(t: &PageTest) -> CanvasDoc {
    canvas_items_doc(t.page.surface().upcast_ref())
}

/// canvas_view_open_dir(), its page as C has it: floating when it is in no
/// notebook, else held by it (NULL: none)
pub fn open_raw(app: App, dir: &str, title: Option<&str>) -> *mut GtkWidget {
    use gtk4::prelude::{ObjectType, WidgetExt};
    match canvas_view_open_dir(app, dir.as_ref(), title) {
        Some(root) if root.parent().is_none() => crate::support::raw_slots::to_c(root),
        Some(root) => root.as_ptr(),
        None => null_mut(),
    }
}
