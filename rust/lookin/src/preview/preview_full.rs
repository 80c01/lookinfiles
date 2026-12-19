//! "Load Whole File" bar of the preview (preview/preview_full.rs): shown
//! above a preview that stops before the end of the file (large text files
//! show their first PREVIEW_BYTES, PDF documents their first pages,
//! presentations draw their first slides); its button previews the file
//! again, read to the end (after a confirmation above 64 MB or 100 pages or
//! slides). The request holds for that file until another one is selected.

use crate::core::app_events::app_emit;
use crate::core::app_events::APP_EVENT_PREVIEW_STALE;
use crate::core::app_types::AppData;
use crate::gettext::{ntr, tr, tr_static};
use crate::glib::{format_size, printf, Arg};
use crate::gtk_glue::{borrow_c, set_rust_data};
use crate::preview::preview_doc::PreviewDoc;
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area,
                             app_dialog_get_widget_for_response, app_dialog_new_empty, app_dialog_run,
                             app_dialog_set_default_response};
use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK};
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_long};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::rc::Rc;

/// Above this size, ask first: showing the text can freeze the window a while
const PREVIEW_FULL_CONFIRM_BYTES: i64 = 64 * 1024 * 1024;
/// Above this count of pages or slides, ask first: their pictures take memory
const PREVIEW_FULL_CONFIRM_PICTURES: i64 = 100;

/// PreviewFullUnit of the header
pub const PREVIEW_FULL_BYTES: c_int = 0;
pub const PREVIEW_FULL_PAGES: c_int = 1;
pub const PREVIEW_FULL_SLIDES: c_int = 2;

/// The bar's state, owned by its box; app->preview_full points at it
struct PreviewFull {
    app: *mut AppData,
    bar: gtk4::Box,
    label: gtk4::Label,
    button: gtk4::Button,
    /// File of the partial preview the bar is about
    shown_path: RefCell<Option<PathBuf>>,
    /// Its size, or its pages or slides
    total: Cell<i64>,
    unit: Cell<c_int>,
    /// File to read to the end, or None
    wanted_path: RefCell<Option<PathBuf>>,
}

impl Drop for PreviewFull {
    fn drop(&mut self) {
        // The C left app->preview_full pointing at the freed bar: later calls
        // read freed memory
        // SAFETY: the application's data outlives the window's widgets
        unsafe {
            if !self.app.is_null() && (*self.app).preview_full == (self as *mut PreviewFull).cast() {
                (*self.app).preview_full = null_mut();
            }
        }
    }
}

/// The bar of app, if it has one
///
/// # Safety
/// `app` the application's data.
unsafe fn bar_of<'a>(app: *mut AppData) -> Option<&'a PreviewFull> {
    // SAFETY: preview_full is NULL or the state its box owns (cleared when
    // the box goes)
    ((*app).preview_full as *const PreviewFull).as_ref()
}

fn size_text(size: i64) -> Vec<u8> {
    format_size(size as u64)
}

/// true if the user still wants a file of this size in the preview
fn confirm_large(pf: &PreviewFull) -> bool {
    let message = if pf.unit.get() == PREVIEW_FULL_BYTES {
        printf(&tr("This file is %s. Showing all of it may make the window unresponsive for a while. Load it anyway?"),
               &[Arg::S(&size_text(pf.total.get()))])
    } else {
        let n = pf.total.get() as u64;
        let format = if pf.unit.get() == PREVIEW_FULL_PAGES {
            ntr("This document has %lu page. Drawing all of them takes a lot of memory and may make the window \
                 unresponsive for a while. Load them anyway?",
                "This document has %lu pages. Drawing all of them takes a lot of memory and may make the window \
                 unresponsive for a while. Load them anyway?",
                n)
        } else {
            ntr("This presentation has %lu slide. Drawing all of them takes a lot of memory and may make the \
                 window unresponsive for a while. Load them anyway?",
                "This presentation has %lu slides. Drawing all of them takes a lot of memory and may make the \
                 window unresponsive for a while. Load them anyway?",
                n)
        };
        printf(&format, &[Arg::L(n as c_long)])
    };
    let label = gtk4::Label::new(Some(&String::from_utf8_lossy(&message)));
    label.set_wrap(true);
    label.set_max_width_chars(60);
    label.set_xalign(0.0);
    label.set_margin_top(14);
    label.set_margin_bottom(14);
    label.set_margin_start(16);
    label.set_margin_end(16);
    // SAFETY: the application's window; the dialog lives until destroyed
    // here, the label appended to its content area
    unsafe {
        let dlg = app_dialog_new_empty(tr_static("Load Whole File"), (*pf.app).window);
        app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
        app_dialog_add_button(dlg.cast(), tr_static("_Load"), APP_RESPONSE_OK);
        let area = borrow_c(app_dialog_get_content_area(dlg.cast()));
        area.downcast_ref::<gtk4::Box>().expect("a box").append(&label);
        app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_CANCEL);
        let response =
            app_dialog_run(dlg.cast(), app_dialog_get_widget_for_response(dlg.cast(), APP_RESPONSE_CANCEL));
        app_dialog_destroy(dlg.cast());
        response == APP_RESPONSE_OK
    }
}

fn on_load_clicked(pf: &PreviewFull) {
    let Some(path) = pf.shown_path.borrow().clone() else {
        return;
    };
    let confirm_above =
        if pf.unit.get() == PREVIEW_FULL_BYTES { PREVIEW_FULL_CONFIRM_BYTES } else { PREVIEW_FULL_CONFIRM_PICTURES };
    let mut go = pf.total.get() <= confirm_above || confirm_large(pf);
    // Still the same preview after the dialog
    go = go && pf.shown_path.borrow().as_deref() == Some(path.as_path());
    if !go {
        return;
    }
    *pf.wanted_path.borrow_mut() = Some(path);
    pf.label.set_text(&tr("Loading the whole file…").to_string_lossy());
    pf.button.set_sensitive(false);
    // SAFETY: the application's data
    unsafe { app_emit(pf.app, APP_EVENT_PREVIEW_STALE) };
}

/// Put the bar above content (the preview's text area); returns the box to
/// put in its place
///
/// # Safety
/// `app` the application's data.
pub unsafe fn preview_full_wrap(app: *mut AppData, content: &gtk4::Widget) -> gtk4::Widget {
    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    bar.add_css_class("preview-full-bar");
    let label = gtk4::Label::new(None);
    label.set_xalign(0.0);
    label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    label.set_hexpand(true);
    bar.append(&label);
    let button = gtk4::Button::with_label(&tr("Load Whole File").to_string_lossy());
    button.set_focusable(false);
    button.set_tooltip_text(Some(&tr("Load Whole File into the Preview").to_string_lossy()));
    bar.append(&button);
    bar.set_visible(false);

    let pf = Rc::new(PreviewFull {
        app,
        bar: bar.clone(),
        label,
        button: button.clone(),
        shown_path: RefCell::new(None),
        total: Cell::new(0),
        unit: Cell::new(PREVIEW_FULL_BYTES),
        wanted_path: RefCell::new(None),
    });
    let weak = Rc::downgrade(&pf);
    button.connect_clicked(move |_| {
        if let Some(pf) = weak.upgrade() {
            on_load_clicked(&pf);
        }
    });
    (*app).preview_full = Rc::as_ptr(&pf).cast_mut().cast();

    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    bx.set_hexpand(true);
    bx.set_vexpand(true);
    bx.append(&bar);
    bx.append(content);
    set_rust_data(&bx, "preview-full", pf);
    bx.upcast()
}

/// The preview of path shows shown of its total bytes: the bar is shown
/// while shown < total (shown < 0: hide it)
///
/// # Safety
/// `app` the application's data.
pub unsafe fn preview_full_update(app: *mut AppData, path: Option<&Path>, shown: i64, total: i64) {
    preview_full_update_count(app, path, shown, total, PREVIEW_FULL_BYTES);
}

/// The viewer's preview of path: doc (may be None) with slides only listed
/// (PreviewDoc.parts_drawn), else text_shown bytes of total (< 0: whole)
///
/// # Safety
/// `app` the application's data.
pub unsafe fn preview_full_update_shown(app: *mut AppData, path: Option<&Path>, doc: Option<&PreviewDoc>,
                                        text_shown: i64, total: i64) {
    match doc {
        Some(doc) if doc.parts_drawn < doc.parts => {
            preview_full_update_count(app, path, doc.parts_drawn as i64, doc.parts as i64, PREVIEW_FULL_SLIDES)
        }
        _ => preview_full_update_count(app, path, text_shown, total, PREVIEW_FULL_BYTES),
    }
}

/// preview_full_update(), counting unit
///
/// # Safety
/// `app` the application's data.
pub unsafe fn preview_full_update_count(app: *mut AppData, path: Option<&Path>, shown: i64, total: i64, unit: c_int) {
    let Some(pf) = bar_of(app) else {
        return;
    };
    let Some(path) = path.filter(|_| shown >= 0 && shown < total) else {
        pf.bar.set_visible(false);
        *pf.shown_path.borrow_mut() = None;
        return;
    };
    if pf.shown_path.borrow().as_deref() != Some(path) {
        *pf.shown_path.borrow_mut() = Some(path.to_path_buf());
    }
    pf.total.set(total);
    pf.unit.set(unit);
    let text = if unit == PREVIEW_FULL_BYTES {
        printf(&tr("Partial preview: %1$s of %2$s shown"), &[Arg::S(&size_text(shown)), Arg::S(&size_text(total))])
    } else if unit == PREVIEW_FULL_PAGES {
        let format = ntr("Partial preview: %1$ld of %2$ld page shown", "Partial preview: %1$ld of %2$ld pages shown",
                         total as u64);
        printf(&format, &[Arg::L(shown as c_long), Arg::L(total as c_long)])
    } else {
        let format = ntr("Partial preview: %1$ld of %2$ld slide drawn", "Partial preview: %1$ld of %2$ld slides drawn",
                         total as u64);
        printf(&format, &[Arg::L(shown as c_long), Arg::L(total as c_long)])
    };
    pf.label.set_text(&String::from_utf8_lossy(&text));
    pf.button.set_sensitive(true);
    pf.bar.set_visible(true);
}

/// true if the whole of path was asked for
///
/// # Safety
/// `app` the application's data.
pub unsafe fn preview_full_wanted(app: *mut AppData, path: Option<&Path>) -> bool {
    match (bar_of(app), path) {
        (Some(pf), Some(path)) => pf.wanted_path.borrow().as_deref() == Some(path),
        _ => false,
    }
}

/// Another entry is previewed: hide the bar, forget a request for another
/// file
///
/// # Safety
/// `app` the application's data.
pub unsafe fn preview_full_reset(app: *mut AppData, path: Option<&Path>) {
    let Some(pf) = bar_of(app) else {
        return;
    };
    if pf.wanted_path.borrow().as_deref() != path {
        *pf.wanted_path.borrow_mut() = None;
    }
    let other = pf.shown_path.borrow().as_deref() != path;
    if other {
        preview_full_update(app, None, -1, 0);
    }
}

/// A C path as preview_full takes it
///
/// # Safety
/// `p` NULL or a C string.
pub unsafe fn preview_full_path(p: *const std::ffi::c_char) -> Option<PathBuf> {
    crate::glib::cstr(p).map(crate::glib::path_from_bytes)
}
