//! "Load Whole File" bar of the preview (preview/preview_full.rs): shown
//! above a preview that stops before the end of the file (large text files
//! show their first PREVIEW_BYTES, PDF documents their first pages,
//! presentations draw their first slides); its button previews the file
//! again, read to the end (after a confirmation above 64 MB or 100 pages or
//! slides). The request holds for that file until another one is selected.

#![forbid(unsafe_code)]

use crate::core::app_events::app_emit;
use crate::core::app_events::AppEvent;
use crate::core::app_types::{App, Preview};
use crate::gettext::{ntr, tr};
use crate::glib::{format_size, printf, Arg};
use crate::gtk_glue::set_rust_data;
use crate::preview::preview_doc::PreviewDoc;
use crate::widgets::dialog::AppDialog;
use gtk4::prelude::*;
use gtk4::ResponseType;
use std::cell::{Cell, RefCell};
use std::ffi::c_long;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

/// Above this size, ask first: showing the text can freeze the window a while
const PREVIEW_FULL_CONFIRM_BYTES: i64 = 64 * 1024 * 1024;
/// Above this count of pages or slides, ask first: their pictures take memory
const PREVIEW_FULL_CONFIRM_PICTURES: i64 = 100;

/// What the header counts
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FullUnit {
    Bytes,
    Pages,
    Slides,
}

/// The bar's state, owned by its box; the application's Ext points at it
struct PreviewFull {
    app: App,
    bar: gtk4::Box,
    label: gtk4::Label,
    button: gtk4::Button,
    /// File of the partial preview the bar is about
    shown_path: RefCell<Option<PathBuf>>,
    /// Its size, or its pages or slides
    total: Cell<i64>,
    unit: Cell<FullUnit>,
    /// File to read to the end, or None
    wanted_path: RefCell<Option<PathBuf>>,
}

/// The bar of the application (None once its box is gone)
#[derive(Default)]
struct BarRef(Weak<PreviewFull>);

impl Preview {
    /// The bar of app, if it has one
    fn full_bar(&self) -> Option<Rc<PreviewFull>> {
        self.ext.with(|b: &BarRef| b.0.upgrade())
    }

    /// true if app has a bar (preview_full_wrap(), its box alive)
    pub fn full_has_bar(&self) -> bool {
        self.full_bar().is_some()
    }
}

fn size_text(size: i64) -> Vec<u8> {
    format_size(size as u64)
}

impl PreviewFull {
    /// true if the user still wants a file of this size in the preview
    fn confirm_large(&self) -> bool {
        let message = if self.unit.get() == FullUnit::Bytes {
            printf(
                &tr("This file is %s. Showing all of it may make the window unresponsive for a while. Load it anyway?"),
                &[Arg::S(&size_text(self.total.get()))],
            )
        } else {
            let n = self.total.get() as u64;
            let format = if self.unit.get() == FullUnit::Pages {
                ntr("This document has %lu page. Drawing all of them takes a lot of memory and may make the window unresponsive for a while. Load them anyway?",
                "This document has %lu pages. Drawing all of them takes a lot of memory and may make the window unresponsive for a while. Load them anyway?",
                n)
            } else {
                ntr("This presentation has %lu slide. Drawing all of them takes a lot of memory and may make the window unresponsive for a while. Load them anyway?",
                "This presentation has %lu slides. Drawing all of them takes a lot of memory and may make the window unresponsive for a while. Load them anyway?",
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
        let window = self.app.frame.window.get();
        let dlg = AppDialog::new(Some(&tr("Load Whole File")), window.as_ref());
        let cancel = dlg.add_button(&tr("_Cancel"), ResponseType::Cancel);
        dlg.add_button(&tr("_Load"), ResponseType::Ok);
        dlg.content_area().append(&label);
        dlg.set_default_response(ResponseType::Cancel);
        let response = dlg.run(Some(&cancel));
        dlg.destroy();
        response == ResponseType::Ok
    }

    fn on_load_clicked(&self) {
        let Some(path) = self.shown_path.borrow().clone() else {
            return;
        };
        let confirm_above =
            if self.unit.get() == FullUnit::Bytes { PREVIEW_FULL_CONFIRM_BYTES } else { PREVIEW_FULL_CONFIRM_PICTURES };
        let mut go = self.total.get() <= confirm_above || self.confirm_large();
        // Still the same preview after the dialog
        go = go && self.shown_path.borrow().as_deref() == Some(path.as_path());
        if !go {
            return;
        }
        *self.wanted_path.borrow_mut() = Some(path);
        self.label.set_text(&tr("Loading the whole file…"));
        self.button.set_sensitive(false);
        app_emit(self.app, AppEvent::PreviewStale);
    }
}

/// Put the bar above content (the preview's text area); returns the box to
/// put in its place
pub fn preview_full_wrap(app: App, content: &gtk4::Widget) -> gtk4::Widget {
    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    bar.add_css_class("preview-full-bar");
    let label = gtk4::Label::new(None);
    label.set_xalign(0.0);
    label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    label.set_hexpand(true);
    bar.append(&label);
    let button = gtk4::Button::with_label(&tr("Load Whole File"));
    button.set_focusable(false);
    button.set_tooltip_text(Some(&tr("Load Whole File into the Preview")));
    bar.append(&button);
    bar.set_visible(false);

    let pf = Rc::new(PreviewFull {
        app,
        bar: bar.clone(),
        label,
        button: button.clone(),
        shown_path: RefCell::new(None),
        total: Cell::new(0),
        unit: Cell::new(FullUnit::Bytes),
        wanted_path: RefCell::new(None),
    });
    let weak = Rc::downgrade(&pf);
    button.connect_clicked(move |_| {
        if let Some(pf) = weak.upgrade() {
            pf.on_load_clicked();
        }
    });
    let bar_ref = Rc::downgrade(&pf);
    app.preview.ext.with_mut(|b: &mut BarRef| b.0 = bar_ref);

    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    bx.set_hexpand(true);
    bx.set_vexpand(true);
    bx.append(&bar);
    bx.append(content);
    set_rust_data(&bx, "preview-full", pf);
    bx.upcast()
}

impl Preview {
    /// The preview of path shows shown of its total bytes: the bar is shown
    /// while shown < total (shown < 0: hide it)
    pub fn full_update(&self, path: Option<&Path>, shown: i64, total: i64) {
        self.full_update_count(path, shown, total, FullUnit::Bytes);
    }

    /// The viewer's preview of path: doc (may be None) with slides only listed
    /// (PreviewDoc.parts_drawn), else text_shown bytes of total (< 0: whole)
    pub fn full_update_shown(&self, path: Option<&Path>, doc: Option<&PreviewDoc>, text_shown: i64, total: i64) {
        match doc {
            Some(doc) if doc.parts_drawn < doc.parts => {
                self.full_update_count(path, doc.parts_drawn as i64, doc.parts as i64, FullUnit::Slides)
            }
            _ => self.full_update_count(path, text_shown, total, FullUnit::Bytes),
        }
    }

    /// Preview::full_update(), counting unit
    pub fn full_update_count(&self, path: Option<&Path>, shown: i64, total: i64, unit: FullUnit) {
        let Some(pf) = self.full_bar() else {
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
        let text = if unit == FullUnit::Bytes {
            printf(&tr("Partial preview: %1$s of %2$s shown"), &[Arg::S(&size_text(shown)), Arg::S(&size_text(total))])
        } else if unit == FullUnit::Pages {
            let format = ntr(
                "Partial preview: %1$ld of %2$ld page shown",
                "Partial preview: %1$ld of %2$ld pages shown",
                total as u64,
            );
            printf(&format, &[Arg::L(shown as c_long), Arg::L(total as c_long)])
        } else {
            let format = ntr(
                "Partial preview: %1$ld of %2$ld slide drawn",
                "Partial preview: %1$ld of %2$ld slides drawn",
                total as u64,
            );
            printf(&format, &[Arg::L(shown as c_long), Arg::L(total as c_long)])
        };
        pf.label.set_text(&String::from_utf8_lossy(&text));
        pf.button.set_sensitive(true);
        pf.bar.set_visible(true);
    }

    /// true if the whole of path was asked for
    pub fn full_wanted(&self, path: Option<&Path>) -> bool {
        match (self.full_bar(), path) {
            (Some(pf), Some(path)) => pf.wanted_path.borrow().as_deref() == Some(path),
            _ => false,
        }
    }

    /// Another entry is previewed: hide the bar, forget a request for another
    /// file
    pub fn full_reset(&self, path: Option<&Path>) {
        let Some(pf) = self.full_bar() else {
            return;
        };
        if pf.wanted_path.borrow().as_deref() != path {
            *pf.wanted_path.borrow_mut() = None;
        }
        let other = pf.shown_path.borrow().as_deref() != path;
        if other {
            self.full_update(None, -1, 0);
        }
    }
}
