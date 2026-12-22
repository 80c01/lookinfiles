//! Side of the dedicated editor panel next to the preview
//! (editor/editor_swap.rs): right of the preview (the default) or,
//! swapped, left of it. Each workspace keeps its side (VirtualLayout
//! editor_first); editor_frac stays the preview's share either way.

use crate::core::app_types::app_static;
use crate::core::app_events::{emit, layout_begin, APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::editor::editor_defs::{EditorMoveDirection, EDITOR_MOVE_LEFT, EDITOR_MOVE_RIGHT};
use crate::glib::Gboolean;
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::*;

/// The current workspace's layout (app NULL or the application's data)
fn current_ws<'a>(app: *mut AppData) -> Option<&'a mut VirtualLayout> {
    // SAFETY: NULL or the application's data, alive while its widgets are
    let a = unsafe { app.as_mut()? };
    let i = usize::try_from(a.current_ws.get()).ok().filter(|_| a.current_ws.get() < a.num_workspaces.get())?;
    a.workspaces.get_mut(i)
}

/// The paned holding the preview and the editor panel, with both
fn panes(app: *mut AppData) -> Option<(gtk4::Paned, gtk4::Widget, gtk4::Widget)> {
    // SAFETY: NULL or the application's data; its widgets NULL or live
    unsafe {
        let a = app.as_ref()?;
        if a.editor_paned.ptr().is_null() || a.viewer_box.ptr().is_null() || a.editor_box.ptr().is_null() {
            return None;
        }
        let paned: gtk4::Widget = from_glib_none(a.editor_paned.ptr());
        Some((paned.downcast().ok()?, from_glib_none(a.viewer_box.ptr()), from_glib_none(a.editor_box.ptr())))
    }
}

/// The editor panel is left of the preview in the current workspace (app
/// NULL or the application's data)
pub extern "C" fn editor_swap_active(app: *mut AppData) -> Gboolean {
    current_ws(app).is_some_and(|ws| ws.editor_first.get()) as Gboolean
}

/// Put the preview and the editor panel in the order the current workspace
/// records (called when a workspace or a layout is shown)
pub extern "C" fn editor_swap_place(app: *mut AppData) {
    let Some((paned, viewer, editor)) = panes(app) else { return };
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
pub fn editor_swap_flip(app: *mut AppData) {
    if current_ws(app).is_none() {
        return;
    }
    layout_begin(app_static(app));
    if let Some(ws) = current_ws(app) {
        ws.editor_first.set(!ws.editor_first.get());
    }
    editor_swap_place(app);
    emit(app_static(app), APP_EVENT_CHROME_CHANGED);
    emit(app_static(app), APP_EVENT_LAYOUT_REBUILT);
}

/// editor_swap_flip() for the callers in unsafe code
///
/// # Safety
/// `app` is NULL or the application's data.
pub unsafe extern "C" fn editor_swap_toggle(app: *mut AppData) {
    editor_swap_flip(app);
}

/// Direction from the editor panel towards the preview: a tab moved that
/// way past the last editor pane docks back into the preview notebook
pub extern "C" fn editor_swap_preview_side(app: *mut AppData) -> EditorMoveDirection {
    if editor_swap_active(app) != 0 {
        EDITOR_MOVE_RIGHT
    } else {
        EDITOR_MOVE_LEFT
    }
}
