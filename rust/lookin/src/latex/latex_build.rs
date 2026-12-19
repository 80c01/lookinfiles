//! The PDF of LaTeX documents in the preview (latex/latex_build.rs)

use crate::preview::preview_state::{preview_state_path, preview_state_set_file, preview_state_set_from_editor,
                                 preview_state_set_raw, preview_state_set_zoom};
use crate::preview::viewer_text::load_file_content;
use crate::core::app_events::{app_emit, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::AppData;
use crate::core::vfs::vfs_file_test;
use crate::explorer::fs_watch::monitor_file;
use crate::glib::{cstr, cstring, take};
use crate::latex::latex_sync::latex_sync_after_build;
use crate::tasks::task_latex::{task_latex_output, task_latex_root};
use gtk4::gio;
use gtk4::gio::prelude::*;
use gtk4::glib::ffi as gffi;
use std::ffi::{c_char, c_int, CString};
use std::ptr::null_mut;
use crate::core::app_events::{APP_EVENT_LATEX_SAVED, APP_EVENT_PREVIEW_STALE};

/// app->latex_build
#[derive(Default)]
struct LatexBuild {
    finding: Option<gio::Cancellable>, // the search for a selected tab's PDF
}

/// The state of app, made on first use
///
/// # Safety
/// `app` is the AppData.
unsafe fn build_state<'a>(app: *mut AppData) -> &'a mut LatexBuild {
    if (*app).latex_build.is_null() {
        (*app).latex_build = Box::into_raw(Box::<LatexBuild>::default()).cast();
    }
    &mut *((*app).latex_build as *mut LatexBuild)
}

fn is_tex(path: &[u8]) -> bool {
    path.ends_with(b".tex")
}

/// The file at path was saved from an editor tab: when it is a .tex file
/// and compiling on save is on, app->latex_saved_path = path and
/// APP_EVENT_LATEX_SAVED (task_run compiles it)
///
/// # Safety
/// `app` is NULL or the AppData; `path` NULL or a C string.
pub unsafe extern "C" fn latex_build_saved(app: *mut AppData, path: *const c_char) {
    if app.is_null() || !cstr(path).is_some_and(is_tex) || (*app).settings.latex_on_save == 0 {
        return;
    }
    gffi::g_free((*app).latex_saved_path.cast());
    (*app).latex_saved_path = gffi::g_strdup(path);
    app_emit(app, APP_EVENT_LATEX_SAVED);
}

/// A compilation made pdf: show it in the preview (reloaded where it was
/// when shown already), at the place of the editor's cursor
///
/// # Safety
/// `app` is NULL or the AppData; `pdf` NULL or a C string.
pub unsafe extern "C" fn latex_build_show_built(app: *mut AppData, pdf: *const c_char) {
    let Some(path) = cstr(pdf) else { return };
    if app.is_null() {
        return;
    }
    if cstr(preview_state_path(app)) == Some(path) {
        app_emit(app, APP_EVENT_PREVIEW_STALE);
    } else {
        // Shown as a selected file is, so that the reloads of the preview
        // (zoom, m, file changed) are of the PDF
        let name = cstring(crate::glib::basename(path));
        preview_state_set_raw(app, 0);
        preview_state_set_zoom(app, 1.0);
        (*app).file_dirty = 0;
        load_file_content(app, name.as_ptr(), pdf);
        preview_state_set_file(app, pdf, name.as_ptr());
        preview_state_set_from_editor(app); // the PDF of an editor tab's document
        monitor_file(app, pdf);
        app_emit(app, APP_EVENT_STATUS_CHANGED);
    }
    latex_sync_after_build(app);
}

/// The PDF of the main document of the .tex file saved, when it was built
/// (in a worker)
fn find_pdf(saved: &CString) -> Option<CString> {
    // SAFETY: C strings; the strings returned are ours, freed by take()
    let root = unsafe { take(task_latex_root(saved.as_ptr())) }?;
    let root = cstring(&root);
    // SAFETY: as above
    let pdf = unsafe { take(task_latex_output(root.as_ptr(), c".pdf".as_ptr())) }?;
    vfs_file_test(&pdf, gffi::G_FILE_TEST_IS_REGULAR as c_int).then(|| cstring(&pdf))
}

/// The tab of the .tex file at path was selected: show the PDF of its main
/// document in the preview when it was built (found in a worker)
///
/// # Safety
/// `app` is NULL or the AppData, alive until latex_build_free(); `path`
/// NULL or a C string.
pub unsafe extern "C" fn latex_build_show_pdf(app: *mut AppData, path: *const c_char) {
    let Some(saved) = cstr(path).filter(|p| is_tex(p)).map(cstring) else { return };
    if app.is_null() {
        return;
    }
    let st = build_state(app);
    if let Some(old) = st.finding.take() {
        old.cancel();
    }
    let cancellable = gio::Cancellable::new();
    st.finding = Some(cancellable.clone());
    gtk4::glib::MainContext::default().spawn_local(async move {
        let worker_saved = saved.clone();
        let pdf = gio::spawn_blocking(move || find_pdf(&worker_saved)).await.ok().flatten();
        if cancellable.is_cancelled() {
            return; // another tab, or at exit
        }
        // The AppData is alive: latex_build_free() cancels first
        build_state(app).finding = None;
        // Still the selected tab
        let tab = (*app).last_focused_editor;
        let Some(pdf) = pdf else { return };
        if tab.is_null() || cstr((*tab).path) != Some(saved.as_bytes()) {
            return;
        }
        if cstr(preview_state_path(app)) == Some(pdf.as_bytes()) {
            return;
        }
        latex_build_show_built(app, pdf.as_ptr());
    });
}

/// Stop the search of a PDF (at exit)
///
/// # Safety
/// `app` is the AppData.
pub unsafe extern "C" fn latex_build_free(app: *mut AppData) {
    let st = (*app).latex_build as *mut LatexBuild;
    if !st.is_null() {
        if let Some(finding) = Box::from_raw(st).finding {
            finding.cancel();
        }
        (*app).latex_build = null_mut();
    }
    gffi::g_free((*app).latex_saved_path.cast());
    (*app).latex_saved_path = null_mut();
}
