//! "Go to Page" of the PDF preview (preview/pdf_goto.rs): asks for a page
//! number and scrolls to that page.

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::gettext::tr;
use crate::glib::{printf, Arg};
use crate::preview::pdf_pages::{pages_of, Pages};
use crate::widgets::dialog::{AppDialog, APP_RESPONSE_CANCEL, APP_RESPONSE_OK};
use gtk4::prelude::*;
use std::ffi::c_int;

fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// Scroll to the page (from 1; the last one past the end)
pub(crate) fn goto_page(pages: &Pages, number: usize) {
    let page = number.clamp(1, pages.count().max(1)) - 1;
    if let Some(top) = pages.badge_top(page) {
        pages.scroll_to(top, 0.0);
    }
}

/// Ask for a page and go there
pub(crate) fn goto_dialog(app: App) {
    let Some(pages) = pages_of(app) else { return };
    let dlg = AppDialog::new(Some(&tr_text("Go to Page")), app.window.get().as_ref());
    dlg.add_button(&tr_text("_Cancel"), APP_RESPONSE_CANCEL);
    dlg.add_button(&tr_text("_Go"), APP_RESPONSE_OK).add_css_class("suggested-action");
    dlg.set_default_response(APP_RESPONSE_OK);

    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    bx.set_margin_top(14);
    bx.set_margin_bottom(14);
    bx.set_margin_start(16);
    bx.set_margin_end(16);
    dlg.content_area().append(&bx);
    let text = printf(&tr("Page (1 to %d)"), &[Arg::D(pages.count() as c_int)]);
    let label = gtk4::Label::new(Some(&String::from_utf8_lossy(&text)));
    label.set_xalign(0.0);
    label.add_css_class("dim-label");
    bx.append(&label);
    let entry = gtk4::Entry::new();
    entry.set_input_purpose(gtk4::InputPurpose::Digits);
    entry.set_text(&(pages.shown().0 + 1).to_string());
    entry.set_activates_default(true);
    bx.append(&entry);
    drop(pages); // the preview may change while the dialog is shown

    let number =
        (dlg.run(Some(&entry)) == APP_RESPONSE_OK).then(|| entry.text().trim().parse::<usize>().ok()).flatten();
    dlg.destroy();
    if let (Some(number), Some(pages)) = (number, pages_of(app)) {
        goto_page(&pages, number);
    }
    if let Some(view) = app.text_view.get() {
        view.grab_focus();
    }
}
