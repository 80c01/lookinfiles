//! Side of the dedicated editor panel next to the preview
//! (editor/editor_swap.rs): right of the preview (the default) or,
//! swapped, left of it. Each workspace keeps its side (VirtualLayout
//! editor_first); editor_frac stays the preview's share either way.

use crate::core::app_events::{app_emit, app_layout_begin, APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::editor::editor_defs::{EditorMoveDirection, EDITOR_MOVE_LEFT, EDITOR_MOVE_RIGHT};
use crate::glib::Gboolean;
use crate::gtk_glue::borrow_c;
use gtk4::prelude::*;

unsafe fn current_ws(app: *mut AppData) -> *mut VirtualLayout {
    if app.is_null() || (*app).current_ws < 0 || (*app).current_ws >= (*app).num_workspaces {
        return std::ptr::null_mut();
    }
    std::ptr::addr_of_mut!((*app).workspaces).cast::<VirtualLayout>().add((*app).current_ws as usize)
}

/// The editor panel is left of the preview in the current workspace
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn editor_swap_active(app: *mut AppData) -> Gboolean {
    let ws = current_ws(app);
    (!ws.is_null() && (*ws).editor_first != 0) as Gboolean
}

/// Put the preview and the editor panel in the order the current workspace
/// records (called when a workspace or a layout is shown)
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn editor_swap_place(app: *mut AppData) {
    if app.is_null() || (*app).editor_paned.is_null() || (*app).viewer_box.is_null() || (*app).editor_box.is_null() {
        return;
    }
    let Some(paned) = borrow_c((*app).editor_paned).downcast_ref::<gtk4::Paned>().cloned() else { return };
    let (viewer, editor) = (borrow_c((*app).viewer_box).clone(), borrow_c((*app).editor_box).clone());
    let (first, second) = if editor_swap_active(app) != 0 { (editor, viewer) } else { (viewer, editor) };
    if paned.start_child().as_ref() == Some(&first) {
        return;
    }
    // Both leave the paned before either takes its new side (held meanwhile)
    paned.set_start_child(None::<&gtk4::Widget>);
    paned.set_end_child(None::<&gtk4::Widget>);
    paned.set_start_child(Some(&first));
    paned.set_end_child(Some(&second));
}

/// Swap the preview and the editor panel of the current workspace
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn editor_swap_toggle(app: *mut AppData) {
    let ws = current_ws(app);
    if ws.is_null() {
        return;
    }
    app_layout_begin(app);
    (*ws).editor_first = ((*ws).editor_first == 0) as Gboolean;
    editor_swap_place(app);
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    app_emit(app, APP_EVENT_LAYOUT_REBUILT);
}

/// Direction from the editor panel towards the preview: a tab moved that
/// way past the last editor pane docks back into the preview notebook
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn editor_swap_preview_side(app: *mut AppData) -> EditorMoveDirection {
    if editor_swap_active(app) != 0 {
        EDITOR_MOVE_RIGHT
    } else {
        EDITOR_MOVE_LEFT
    }
}
