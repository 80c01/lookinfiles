//! The preview of the Deep Search results (src/search/deep_search_preview.h).
//! The tab moves like an editor tab; out of the preview notebook, beside
//! the preview, the result moved to in the list is previewed (rows passed
//! over with a held key are not), as is the result selected when the tab
//! gets there. Space previews the result selected; in the preview notebook,
//! the Preview tab then comes in front with the focus.
//!
//! Written on the C API of GTK, as the C was.

use crate::search::deep_search_list::{deep_search_list_count, deep_search_list_preview_selected, deep_search_list_view};
use crate::core::app_events::{app_emit, app_layout_begin, APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::AppData;
use crate::widgets::after_frame::{after_frame_cancel, after_frame_new, AfterFrame};
use crate::widgets::focus_route::focus_route_preview_from;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;

const APP_EVENT_PREVIEW_PATH: c_int = 18; // AppEvent of app_events.h
const PREVIEW_WAIT_MS: u32 = 50; // the result moved to is previewed after the list's next frame

/// DeepSearchPreview
pub struct DeepSearchPreview {
    app: *mut AppData,
    page: *mut Widget,
    list: *mut Widget,
    shown_in: *mut gtk::GtkNotebook, // notebook the page was last shown in (not a ref)
    wait: *mut AfterFrame,           // the result moved to, previewed after the next frame
    path: *mut c_char,
    line: c_int,
}

/// The notebook holding page, or NULL (put aside with its workspace)
#[no_mangle]
pub unsafe extern "C" fn deep_search_page_notebook(page: *mut Widget) -> *mut gtk::GtkNotebook {
    let parent = if page.is_null() { null_mut() } else { gtk::gtk_widget_get_parent(page) };
    let nb = if parent.is_null() { null_mut() } else { gtk::gtk_widget_get_ancestor(parent, gtk::gtk_notebook_get_type()) };
    if !nb.is_null() && gtk::gtk_notebook_page_num(nb.cast(), page) >= 0 {
        nb.cast()
    } else {
        null_mut()
    }
}

/// Show the preview panel when hidden
#[no_mangle]
pub unsafe extern "C" fn deep_search_show_preview_panel(app: *mut AppData) {
    let app = &mut *app;
    if !app.viewer_box.is_null() && gtk::gtk_widget_get_visible(app.viewer_box) == 0 {
        app_layout_begin(app);
        gtk::gtk_widget_set_visible(app.viewer_box, 1);
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
}

/// Out of the preview notebook: a preview does not hide the results
unsafe fn beside_preview(dp: *mut DeepSearchPreview) -> bool {
    let nb = deep_search_page_notebook((*dp).page);
    !nb.is_null() && nb.cast::<Widget>() != (*(*dp).app).notebook
}

/// Through the event bus: the preview module is not a dependency of search
unsafe fn preview_now(dp: *mut DeepSearchPreview, path: *const c_char, line: c_int) {
    let app = (*dp).app;
    glib::g_free((*app).preview_request_path.cast());
    (*app).preview_request_path = glib::g_strdup(path);
    (*app).preview_request_line = line;
    app_emit(app, APP_EVENT_PREVIEW_PATH);
    // not taken: nothing subscribed
    glib::g_free((*app).preview_request_path.cast());
    (*app).preview_request_path = null_mut();
}

unsafe extern "C" fn run_pending(data: *mut c_void) -> Gboolean {
    let dp = data as *mut DeepSearchPreview;
    (*dp).wait = null_mut(); // freed after the run
    let path = std::mem::replace(&mut (*dp).path, null_mut());
    if !path.is_null() && beside_preview(dp) {
        preview_now(dp, path, (*dp).line);
    }
    glib::g_free(path.cast());
    glib::GFALSE
}

/// No result waiting to be previewed
#[no_mangle]
pub unsafe extern "C" fn deep_search_preview_cancel(dp: *mut DeepSearchPreview) {
    if dp.is_null() {
        return;
    }
    if !(*dp).wait.is_null() {
        after_frame_cancel(std::mem::replace(&mut (*dp).wait, null_mut()));
    }
    glib::g_free((*dp).path.cast());
    (*dp).path = null_mut();
}

/// A result selected (asked FALSE) or Space on it (asked TRUE): see
/// DeepSearchListHandlers.preview
#[no_mangle]
pub unsafe extern "C" fn deep_search_preview_result(dp: *mut DeepSearchPreview, path: *const c_char, line: c_int,
                                                    asked: Gboolean) {
    if dp.is_null() || path.is_null() {
        return;
    }
    let app = (*dp).app;
    if asked != 0 {
        deep_search_preview_cancel(dp);
        deep_search_show_preview_panel(app);
        preview_now(dp, path, line);
        if !beside_preview(dp) {
            focus_route_preview_from(app, deep_search_list_view((*dp).list));
        }
        return;
    }
    let view = deep_search_list_view((*dp).list);
    let root = gtk::gtk_widget_get_root(view);
    let focus = if root.is_null() { null_mut() } else { gtk::gtk_root_get_focus(root) };
    if !beside_preview(dp) || (*app).viewer_box.is_null() || gtk::gtk_widget_get_visible((*app).viewer_box) == 0
        || focus.is_null() || (focus != view && gtk::gtk_widget_is_ancestor(focus, view) == 0)
    {
        return; // found while the search runs, or the focus elsewhere
    }
    glib::g_free((*dp).path.cast());
    (*dp).path = glib::g_strdup(path);
    (*dp).line = line;
    if !(*dp).wait.is_null() {
        return; // already waiting: the latest result is previewed
    }
    (*dp).wait = after_frame_new(view, PREVIEW_WAIT_MS, Some(run_pending), dp.cast(), None);
    if (*dp).wait.is_null() {
        run_pending(dp.cast());
    }
}

/// After the move (editor_move_page_direction() focuses the page): the
/// focus back in the results. data: a ref on the list
unsafe extern "C" fn focus_results_idle(data: *mut c_void) -> Gboolean {
    let list = data as *mut Widget;
    if gtk::gtk_widget_get_mapped(list) != 0 && deep_search_list_count(list) > 0 {
        gtk::gtk_widget_grab_focus(deep_search_list_view(list));
    }
    gobject::g_object_unref(list.cast());
    glib::GFALSE
}

/// Moved beside the preview: the result selected is previewed there
unsafe extern "C" fn on_page_map(page: *mut Widget, data: *mut c_void) {
    let dp = data as *mut DeepSearchPreview;
    let nb = deep_search_page_notebook(page);
    if nb == (*dp).shown_in {
        return; // back to the tab, or with its workspace
    }
    let moved = !(*dp).shown_in.is_null();
    (*dp).shown_in = nb;
    if !moved || !beside_preview(dp) || deep_search_list_count((*dp).list) == 0 {
        return;
    }
    deep_search_list_preview_selected((*dp).list);
    glib::g_idle_add(Some(focus_results_idle), gobject::g_object_ref((*dp).list.cast()).cast());
}

type MapHandler = unsafe extern "C" fn(*mut Widget, *mut c_void);

/// The preview of the results list (deep_search_list) of page, the tab
#[no_mangle]
pub unsafe extern "C" fn deep_search_preview_new(app: *mut AppData, page: *mut Widget, list: *mut Widget)
                                                 -> *mut DeepSearchPreview {
    let dp = Box::into_raw(Box::new(DeepSearchPreview {
        app,
        page,
        list,
        shown_in: null_mut(),
        wait: null_mut(),
        path: null_mut(),
        line: 0,
    }));
    gobject::g_signal_connect_data(page.cast(), c"map".as_ptr(),
                                   Some(std::mem::transmute::<MapHandler, unsafe extern "C" fn()>(on_page_map)),
                                   dp.cast(), None, 0);
    dp
}

/// Freed with the page (its handler goes with it)
#[no_mangle]
pub unsafe extern "C" fn deep_search_preview_free(dp: *mut DeepSearchPreview) {
    if dp.is_null() {
        return;
    }
    deep_search_preview_cancel(dp);
    drop(Box::from_raw(dp));
}
