//! The PDF of LaTeX documents in the preview (src/latex/latex_build.h)
//!
//! Written on the C API of GLib and GIO, as the C was.

use crate::preview::preview_state::{preview_state_path, preview_state_set_file, preview_state_set_from_editor,
                                 preview_state_set_raw, preview_state_set_zoom};
use crate::preview::viewer_text::load_file_content;
use crate::core::app_events::{app_emit, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::AppData;
use crate::core::vfs::vfs_file_test;
use crate::explorer::fs_watch::monitor_file;
use crate::latex::latex_sync::latex_sync_after_build;
use crate::tasks::task_latex::{task_latex_output, task_latex_root};
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;

/// APP_EVENT_PREVIEW_STALE
const APP_EVENT_PREVIEW_STALE: c_int = 6;
/// APP_EVENT_LATEX_SAVED
const APP_EVENT_LATEX_SAVED: c_int = 21;

#[repr(C)]
struct LatexBuild {
    finding: *mut gio::GCancellable, // the search for a selected tab's PDF, or NULL
}

struct FindJob {
    app: *mut AppData,
    cancellable: *mut gio::GCancellable,
    saved: *mut c_char, // the .tex file of the tab
    pdf: *mut c_char,   // the PDF of its main document, or NULL
}

unsafe extern "C" fn job_free(p: *mut c_void) {
    let job = Box::from_raw(p as *mut FindJob);
    if !job.cancellable.is_null() {
        gobject::g_object_unref(job.cancellable.cast());
    }
    gffi::g_free(job.saved.cast());
    gffi::g_free(job.pdf.cast());
}

unsafe fn build_state(app: *mut AppData) -> *mut LatexBuild {
    if (*app).latex_build.is_null() {
        (*app).latex_build = Box::into_raw(Box::new(LatexBuild { finding: null_mut() })).cast();
    }
    (*app).latex_build as *mut LatexBuild
}

unsafe fn is_tex(path: *const c_char) -> bool {
    CStr::from_ptr(path).to_bytes().ends_with(b".tex")
}

/// The file at path was saved from an editor tab: when it is a .tex file
/// and compiling on save is on, app->latex_saved_path = path and
/// APP_EVENT_LATEX_SAVED (task_run compiles it)
#[no_mangle]
pub unsafe extern "C" fn latex_build_saved(app: *mut AppData, path: *const c_char) {
    if app.is_null() || path.is_null() || !is_tex(path) || (*app).settings.latex_on_save == 0 {
        return;
    }
    gffi::g_free((*app).latex_saved_path.cast());
    (*app).latex_saved_path = gffi::g_strdup(path);
    app_emit(app, APP_EVENT_LATEX_SAVED);
}

/// A compilation made pdf: show it in the preview (reloaded where it was
/// when shown already), at the place of the editor's cursor
#[no_mangle]
pub unsafe extern "C" fn latex_build_show_built(app: *mut AppData, pdf: *const c_char) {
    if app.is_null() || pdf.is_null() {
        return;
    }
    if gffi::g_strcmp0(preview_state_path(app), pdf) == 0 {
        app_emit(app, APP_EVENT_PREVIEW_STALE);
    } else {
        // Shown as a selected file is, so that the reloads of the preview
        // (zoom, m, file changed) are of the PDF
        let name = gffi::g_path_get_basename(pdf);
        preview_state_set_raw(app, 0);
        preview_state_set_zoom(app, 1.0);
        (*app).file_dirty = 0;
        load_file_content(app, name, pdf);
        preview_state_set_file(app, pdf, name);
        preview_state_set_from_editor(app); // the PDF of an editor tab's document
        monitor_file(app, pdf);
        app_emit(app, APP_EVENT_STATUS_CHANGED);
        gffi::g_free(name.cast());
    }
    latex_sync_after_build(app);
}

/// The PDF of the main document of the selected file, when it was built
unsafe extern "C" fn find_pdf_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                     _cancellable: *mut gio::GCancellable) {
    let job = data as *mut FindJob;
    let root = task_latex_root((*job).saved);
    if !root.is_null() {
        (*job).pdf = task_latex_output(root, c".pdf".as_ptr());
        if vfs_file_test((*job).pdf, gffi::G_FILE_TEST_IS_REGULAR as c_int) == 0 {
            gffi::g_free((*job).pdf.cast());
            (*job).pdf = null_mut();
        }
    }
    gffi::g_free(root.cast());
    gio::g_task_return_boolean(task, gffi::GTRUE);
}

unsafe extern "C" fn on_pdf_found(_source: *mut gobject::GObject, result: *mut gio::GAsyncResult, _data: *mut c_void) {
    let job = gio::g_task_get_task_data(result.cast()) as *mut FindJob;
    if gio::g_cancellable_is_cancelled((*job).cancellable) != 0 {
        return; // another tab, or at exit
    }
    let app = (*job).app;
    let st = build_state(app);
    if !(*st).finding.is_null() {
        gobject::g_object_unref((*st).finding.cast());
        (*st).finding = null_mut();
    }
    // Still the selected tab
    let tab = (*app).last_focused_editor;
    if (*job).pdf.is_null() || tab.is_null() || gffi::g_strcmp0((*tab).path, (*job).saved) != 0 {
        return;
    }
    if gffi::g_strcmp0(preview_state_path(app), (*job).pdf) == 0 {
        return;
    }
    latex_build_show_built(app, (*job).pdf);
}

/// The tab of the .tex file at path was selected: show the PDF of its main
/// document in the preview when it was built (found in a worker)
#[no_mangle]
pub unsafe extern "C" fn latex_build_show_pdf(app: *mut AppData, path: *const c_char) {
    if app.is_null() || path.is_null() || !is_tex(path) {
        return;
    }
    let st = build_state(app);
    if !(*st).finding.is_null() {
        gio::g_cancellable_cancel((*st).finding);
        gobject::g_object_unref((*st).finding.cast());
        (*st).finding = null_mut();
    }
    let cancellable = gio::g_cancellable_new();
    let job = Box::into_raw(Box::new(FindJob { app, cancellable, saved: gffi::g_strdup(path), pdf: null_mut() }));
    (*st).finding = gobject::g_object_ref(cancellable.cast()).cast();
    let task = gio::g_task_new(null_mut(), cancellable, Some(on_pdf_found), null_mut());
    gio::g_task_set_task_data(task, job.cast(), Some(job_free));
    gio::g_task_run_in_thread(task, Some(find_pdf_thread));
    gobject::g_object_unref(task.cast());
}

/// Stop the search of a PDF (at exit)
#[no_mangle]
pub unsafe extern "C" fn latex_build_free(app: *mut AppData) {
    let st = (*app).latex_build as *mut LatexBuild;
    if !st.is_null() {
        if !(*st).finding.is_null() {
            gio::g_cancellable_cancel((*st).finding);
            gobject::g_object_unref((*st).finding.cast());
        }
        drop(Box::from_raw(st));
        (*app).latex_build = null_mut();
    }
    gffi::g_free((*app).latex_saved_path.cast());
    (*app).latex_saved_path = null_mut();
}
