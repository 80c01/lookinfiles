//! "Go to Page" of the PDF preview (preview/pdf_goto.rs): asks for a page
//! number and scrolls to that page.

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::gettext::tr;
use crate::glib::{printf, Arg};
use crate::preview::pdf_pages::Pages;
use crate::widgets::dialog::AppDialog;
use gtk4::prelude::*;
use gtk4::ResponseType;

impl Pages {
    /// Scroll to the page (from 1; the last one past the end)
    pub(crate) fn goto_page(&self, number: usize) {
        let page = number.clamp(1, self.count().max(1)) - 1;
        if let Some(top) = self.badge_top(page) {
            self.scroll_to(top, 0.0);
        }
    }
}

/// Ask for a page and go there
pub(crate) fn goto_dialog(app: App) {
    let Some(pages) = app.preview.pdf_pages() else { return };
    let dlg = AppDialog::new(Some(&tr("Go to Page")), app.frame.window.get().as_ref());
    dlg.add_button(&tr("_Cancel"), ResponseType::Cancel);
    dlg.add_button(&tr("_Go"), ResponseType::Ok).add_css_class("suggested-action");
    dlg.set_default_response(ResponseType::Ok);

    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    bx.set_margin_top(14);
    bx.set_margin_bottom(14);
    bx.set_margin_start(16);
    bx.set_margin_end(16);
    dlg.content_area().append(&bx);
    let text = printf(&tr("Page (1 to %d)"), &[Arg::D(pages.count() as i32)]);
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
        (dlg.run(Some(&entry)) == ResponseType::Ok).then(|| entry.text().trim().parse::<usize>().ok()).flatten();
    dlg.destroy();
    if let (Some(number), Some(pages)) = (number, app.preview.pdf_pages()) {
        pages.goto_page(number);
    }
    if let Some(view) = app.preview.text_view.get() {
        view.grab_focus();
    }
}
