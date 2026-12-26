//! For the suites of the Canvas page modules (canvas_clip, canvas_menu,
//! canvas_drag, canvas_keys, canvas_page, canvas_view...): a note written in
//! a temporary folder, opened with canvas_view_open() (an AppData with a
//! notebook of the test, no editor panel: the page goes into the notebook
//! here), shown in a window. (The old tests/canvas_page_test.h)

use super::app::{app_new, new_notebook, spin};
use super::gui::{all, all_of, has_class, pixbuf};
use super::{tmp_dir, wait_for};
use gtk4::prelude::*;
use gtk4::{Button, Widget, Window};
use lookin::canvas::canvas_doc::CanvasDoc;
use lookin::canvas::canvas_item::{canvas_items, canvas_items_doc};
use lookin::canvas::canvas_page::canvas_page_of;
use lookin::canvas::canvas_page_private::{CanvasItemRef, CanvasPage};
use lookin::canvas::canvas_view::canvas_view_open_dir;
use lookin::core::app_types::App;
use lookin::widgets::dialog::window_overlay_new;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

pub struct PageTest {
    pub app: App,
    pub win: Window,
    /// temporary folder
    pub base: PathBuf,
    /// the note
    pub dir: PathBuf,
    pub page: Rc<CanvasPage>,
}

/// The main loop run for ms milliseconds
pub fn page_test_run(ms: u64) {
    spin(ms);
}

/// A PNG of w x h pixels of one colour at path
pub fn page_test_png(path: &Path, w: i32, h: i32, rgba: u32) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    pixbuf(w, h, true, rgba).savev(path, "png", &[]).expect("saved");
}

/// Whether the window is on a monitor (popovers need one)
pub fn page_test_has_monitor(t: &PageTest) -> bool {
    t.win.surface().is_some_and(|s| WidgetExt::display(&t.win).monitor_at_surface(&s).is_some())
}

/// The note of doc in a temporary folder, opened and shown
pub fn page_test_open(doc: CanvasDoc) -> PageTest {
    let base = tmp_dir("canvas-test-XXXXXX");
    let dir = base.join("note");
    std::fs::create_dir_all(&dir).unwrap();
    doc.save(&dir).expect("saved");
    let app = app_new();
    let win = Window::new();
    win.set_default_size(800, 600);
    app.window.set(Some(&win));
    let nb = new_notebook(app);
    // (dialogs on the window's overlay, as in main.c)
    win.set_child(Some(&window_overlay_new(Some(nb.upcast_ref()))));
    win.present();
    let root = open_note(app, &dir, Some("Note"));
    let page = canvas_page_of(&root).expect("a page");
    if nb.page_num(&root).is_none() {
        nb.append_page(&root, Some(&page.ui().tab_label));
    }
    assert!(wait_for(Duration::from_secs(3), || page.surface().is_mapped()));
    let t = PageTest { app, win, base, dir, page };
    // (the focus moves once the window is active)
    wait_for(Duration::from_secs(3), || t.win.is_active());
    // A popover is placed on the window's monitor, which a fresh X server
    // (CI) may report late: GDK then fails a monitor assertion
    wait_for(Duration::from_secs(3), || page_test_has_monitor(&t));
    page_test_run(100);
    t
}

/// Close the window, free the AppData, remove the folder
pub fn page_test_close(t: PageTest) {
    t.win.destroy();
    page_test_run(30);
    t.app.canvas_pages.clear();
    let _ = std::fs::remove_dir_all(&t.base);
}

/// The items of the page, in drawing order
pub fn page_test_items(t: &PageTest) -> Vec<CanvasItemRef> {
    canvas_items(t.page.surface().upcast_ref())
}

/// The frame of a block
pub fn item_frame(it: &CanvasItemRef) -> Option<Widget> {
    it.borrow().frame_widget()
}

/// The widgets of w with CSS class cls
pub fn page_test_count_class(w: impl AsRef<Widget>, cls: &str) -> usize {
    all(w).iter().filter(|w| has_class(w, cls)).count()
}

/// The button of w labelled label (mnemonic)
pub fn page_test_button(w: impl AsRef<Widget>, label: &str) -> Option<Button> {
    all_of::<Button>(w).into_iter().find(|b| b.label().as_deref() == Some(label))
}

/// The page's blocks as a document
pub fn page_test_doc(t: &PageTest) -> CanvasDoc {
    canvas_items_doc(t.page.surface().upcast_ref())
}

/// The root of the page of the note dir, opened
pub fn open_note(app: App, dir: &Path, title: Option<&str>) -> Widget {
    canvas_view_open_dir(app, dir, title).expect("a page root")
}
