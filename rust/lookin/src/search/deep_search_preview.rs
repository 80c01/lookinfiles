//! The preview of the Deep Search results (search/deep_search_preview.rs).
//! The tab moves like an editor tab; out of the preview notebook, beside
//! the preview, the result moved to in the list is previewed (rows passed
//! over with a held key are not), as is the result selected when the tab
//! gets there. Space previews the result selected; in the preview notebook,
//! the Preview tab then comes in front with the focus.

use crate::core::app_events::{app_emit, app_layout_begin, APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_REBUILT,
                              APP_EVENT_PREVIEW_PATH};
use crate::core::app_types::AppData;
use crate::search::deep_search_list::DeepSearchList;
use crate::widgets::after_frame::{after_frame, FrameWait};
use crate::widgets::focus_route::focus_route_preview_from;
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use gtk4::glib;
use std::cell::RefCell;
use std::ffi::{CStr, CString};
use std::ptr::null_mut;
use std::rc::{Rc, Weak};

const PREVIEW_WAIT_MS: u32 = 50; // the result moved to is previewed after the list's next frame

struct Inner {
    app: *mut AppData,
    page: glib::WeakRef<gtk4::Widget>,
    list: DeepSearchList,
    shown_in: RefCell<Option<glib::WeakRef<gtk4::Notebook>>>, // notebook the page was last shown in
    wait: RefCell<Option<FrameWait>>,                         // the result moved to, previewed after the next frame
    pending: RefCell<Option<(CString, i32)>>,                 // its path and line
    map_handler: RefCell<Option<glib::SignalHandlerId>>,
}

/// The preview of the results of a Deep Search page (a handle: clones share it)
#[derive(Clone)]
pub struct DeepSearchPreview(Rc<Inner>);

/// The notebook holding page, or None (put aside with its workspace)
pub fn deep_search_page_notebook(page: &gtk4::Widget) -> Option<gtk4::Notebook> {
    let nb = page.parent()?.ancestor(gtk4::Notebook::static_type())?.downcast::<gtk4::Notebook>().ok()?;
    nb.page_num(page).is_some().then_some(nb)
}

fn widget_of(ptr: *mut gtk4::ffi::GtkWidget) -> Option<gtk4::Widget> {
    // SAFETY: NULL or a live widget of the application's data
    (!ptr.is_null()).then(|| unsafe { from_glib_none(ptr) })
}

/// Show the preview panel when hidden
///
/// # Safety
/// `app` is the application's data.
pub unsafe fn deep_search_show_preview_panel(app: *mut AppData) {
    // SAFETY: the caller's application's data
    let viewer = widget_of(unsafe { (*app).viewer_box });
    if let Some(viewer) = viewer.filter(|v| !v.is_visible()) {
        // SAFETY: as above
        unsafe { app_layout_begin(app) };
        viewer.set_visible(true);
        // SAFETY: as above
        unsafe {
            app_emit(app, APP_EVENT_CHROME_CHANGED);
            app_emit(app, APP_EVENT_LAYOUT_REBUILT);
        }
    }
}

impl Inner {
    fn preview_notebook(&self) -> Option<gtk4::Widget> {
        // SAFETY: the application's data, alive as long as the page
        widget_of(unsafe { (*self.app).notebook })
    }

    fn viewer_box(&self) -> Option<gtk4::Widget> {
        // SAFETY: as above
        widget_of(unsafe { (*self.app).viewer_box })
    }

    /// Out of the preview notebook: a preview does not hide the results
    fn beside_preview(&self) -> bool {
        let Some(page) = self.page.upgrade() else { return false };
        match deep_search_page_notebook(&page) {
            None => false,
            Some(nb) => self.preview_notebook().as_ref() != Some(nb.upcast_ref::<gtk4::Widget>()),
        }
    }

    /// Through the event bus: the preview module is not a dependency of search
    fn preview_now(&self, path: &CStr, line: i32) {
        let app = self.app;
        // SAFETY: the application's data; its request path is a g_malloc'd string or NULL
        unsafe {
            gtk4::glib::ffi::g_free((*app).preview_request_path.cast());
            (*app).preview_request_path = gtk4::glib::ffi::g_strdup(path.as_ptr());
            (*app).preview_request_line = line;
            app_emit(app, APP_EVENT_PREVIEW_PATH);
            // not taken: nothing subscribed
            gtk4::glib::ffi::g_free((*app).preview_request_path.cast());
            (*app).preview_request_path = null_mut();
        }
    }

    fn run_pending(&self) {
        self.wait.take(); // ran
        let pending = self.pending.take();
        if let Some((path, line)) = pending {
            if self.beside_preview() {
                self.preview_now(&path, line);
            }
        }
    }

    fn cancel(&self) {
        let wait = self.wait.take();
        if let Some(wait) = wait {
            wait.cancel();
        }
        self.pending.take();
    }

    /// Moved beside the preview: the result selected is previewed there
    fn on_page_map(&self, page: &gtk4::Widget) {
        let nb = deep_search_page_notebook(page);
        let (same, moved) = {
            let shown = self.shown_in.borrow();
            let same = match (shown.as_ref(), nb.as_ref()) {
                (None, None) => true,
                (Some(w), Some(nb)) => w.upgrade().as_ref() == Some(nb),
                _ => false,
            };
            (same, shown.is_some())
        };
        if same {
            return; // back to the tab, or with its workspace
        }
        *self.shown_in.borrow_mut() = nb.map(|nb| nb.downgrade());
        if !moved || !self.beside_preview() || self.list.count() == 0 {
            return;
        }
        self.list.preview_selected();
        // After the move (editor_move_page_direction() focuses the page): the
        // focus back in the results
        let list = self.list.clone();
        glib::idle_add_local_once(move || {
            if list.widget().is_mapped() && list.count() > 0 {
                list.view().grab_focus();
            }
        });
    }
}

fn is_focus_in(view: &gtk4::Widget) -> bool {
    let focus = view.root().and_then(|root| root.focus());
    focus.is_some_and(|f| &f == view || f.is_ancestor(view))
}

impl DeepSearchPreview {
    /// The preview of the results list of page, the tab
    ///
    /// # Safety
    /// `app` is the application's data, alive as long as the page.
    pub unsafe fn new(app: *mut AppData, page: &gtk4::Widget, list: &DeepSearchList) -> Self {
        let inner = Rc::new(Inner {
            app,
            page: page.downgrade(),
            list: list.clone(),
            shown_in: RefCell::default(),
            wait: RefCell::default(),
            pending: RefCell::default(),
            map_handler: RefCell::default(),
        });
        let weak: Weak<Inner> = Rc::downgrade(&inner);
        let id = page.connect_map(move |page| {
            if let Some(dp) = weak.upgrade() {
                dp.on_page_map(page);
            }
        });
        *inner.map_handler.borrow_mut() = Some(id);
        DeepSearchPreview(inner)
    }

    /// No result waiting to be previewed
    pub fn cancel(&self) {
        self.0.cancel();
    }

    /// A result selected (asked false) or Space on it (asked true): see
    /// deep_search_list::Handlers::preview
    pub fn result(&self, path: &CStr, line: i32, asked: bool) {
        let dp = &self.0;
        let view = dp.list.view();
        if asked {
            dp.cancel();
            // SAFETY: the application's data, alive as long as the page
            unsafe { deep_search_show_preview_panel(dp.app) };
            dp.preview_now(path, line);
            if !dp.beside_preview() {
                let v: *mut gtk4::ffi::GtkWidget = view.to_glib_none().0;
                // SAFETY: as above; the list's view
                unsafe { focus_route_preview_from(dp.app, v) };
            }
            return;
        }
        if !dp.beside_preview() || !dp.viewer_box().is_some_and(|v| v.is_visible()) || !is_focus_in(&view) {
            return; // found while the search runs, or the focus elsewhere
        }
        *dp.pending.borrow_mut() = Some((path.to_owned(), line));
        if dp.wait.borrow().is_some() {
            return; // already waiting: the latest result is previewed
        }
        let weak = Rc::downgrade(dp);
        let wait = after_frame(&view, PREVIEW_WAIT_MS, move || {
            if let Some(dp) = weak.upgrade() {
                dp.run_pending();
            }
        });
        match wait {
            Some(wait) => *dp.wait.borrow_mut() = Some(wait),
            None => dp.run_pending(),
        }
    }

    /// Done with the page: nothing waits, its handler goes
    pub fn free(&self) {
        let dp = &self.0;
        dp.cancel();
        let id = dp.map_handler.take();
        if let (Some(id), Some(page)) = (id, dp.page.upgrade()) {
            page.disconnect(id);
        }
    }
}
