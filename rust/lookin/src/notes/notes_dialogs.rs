//! Notes view dialogs (notes/notes.rs): new or edited note and
//! notebook (title, type, icon), confirmations and notices.

use crate::core::app_types::AppData;
use crate::gettext::tr;
use crate::notes::note_types::{note_type_ext, note_type_name};
use crate::notes::notebook_icons::{notebook_icon_normalize, NOTEBOOK_ICONS};
use crate::notes::notes_store::NotebookItem;
use crate::theme::icons::{glyph_image, glyph_image_update};
use crate::theme::palette::{palette_color, PAL_FG_SUBTLE};
use crate::widgets::dialog::{window_of, AppDialog};
use crate::widgets::icon_picker;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;
use std::rc::Rc;

pub(crate) use crate::widgets::dialog::{APP_RESPONSE_CANCEL, APP_RESPONSE_OK};
use crate::widgets::dialog::APP_RESPONSE_CLOSE;

pub(crate) use crate::notes::note_types::{NOTE_TYPE_CANVAS, NOTE_TYPE_COUNT, NOTE_TYPE_MARKDOWN,
                                          NOTE_TYPE_ORG, NOTE_TYPE_TEXT};

pub(crate) unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gtk4::glib::gobject_ffi::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

/// A translated text
fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// text without the ASCII spaces at its ends, as g_strstrip()
fn stripped(text: &str) -> &str {
    text.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r'))
}

/// A C string as text, None for NULL
///
/// # Safety
/// `s` is NULL or a C string.
unsafe fn text_of(s: *const c_char) -> Option<String> {
    (!s.is_null()).then(|| CStr::from_ptr(s).to_string_lossy().into_owned())
}

/// The dialog with Cancel and OK (ok_btn_text, or "_OK")
///
/// # Safety
/// `parent` is NULL or a window.
unsafe fn dialog_new(title: Option<&str>, parent: *mut gtk4::ffi::GtkWindow, ok_btn_text: Option<&str>) -> AppDialog {
    let dlg = AppDialog::new(title, window_of(parent).as_deref());
    dlg.add_button(&tr_text("_Cancel"), APP_RESPONSE_CANCEL);
    dlg.add_button(&ok_btn_text.map_or_else(|| tr_text("_OK"), str::to_string), APP_RESPONSE_OK);
    dlg
}

/// Present the dialog, then after (the focus), and wait until a response
/// is chosen
fn run(dlg: &AppDialog, after: impl FnOnce()) -> c_int {
    let main_loop = glib::MainLoop::new(None, false);
    let response = Rc::new(Cell::new(APP_RESPONSE_CANCEL));
    let id = {
        let (main_loop, response) = (main_loop.clone(), response.clone());
        dlg.connect_response(move |_, r| {
            response.set(r);
            if main_loop.is_running() {
                main_loop.quit();
            }
        })
    };
    dlg.present();
    after();
    main_loop.run();
    dlg.disconnect(id);
    response.get()
}

fn notes_dialog_body(dlg: &AppDialog) -> gtk4::Box {
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    bx.set_margin_top(14);
    bx.set_margin_bottom(14);
    bx.set_margin_start(16);
    bx.set_margin_end(16);
    dlg.content_area().append(&bx);
    bx
}

fn start_label(text: &str) -> gtk4::Label {
    let l = gtk4::Label::new(Some(text));
    l.set_halign(gtk4::Align::Start);
    l
}

fn separator() -> gtk4::Separator {
    let sep = gtk4::Separator::new(gtk4::Orientation::Horizontal);
    sep.set_margin_top(6);
    sep.set_margin_bottom(6);
    sep
}

/// Format choices of the note dialog, in display order
const NOTE_FORMATS: [c_int; 4] = [NOTE_TYPE_MARKDOWN, NOTE_TYPE_ORG, NOTE_TYPE_TEXT, NOTE_TYPE_CANVAS];

/// The label of a format choice
fn note_format_label(t: c_int) -> String {
    match t {
        NOTE_TYPE_MARKDOWN => tr_text("Markdown (.md - headings, lists, tables, images)"),
        NOTE_TYPE_ORG => tr_text("Org-mode (.org - Emacs tasks, TODOs, checkboxes, folding)"),
        NOTE_TYPE_TEXT => tr_text("Plain Text (.txt - unformatted plain text)"),
        _ => tr_text("Canvas (text boxes and pasted pictures placed freely)"),
    }
}

/// The type chosen by the radio buttons (by type)
fn note_dialog_type(rb: &[Option<gtk4::CheckButton>]) -> c_int {
    rb.iter().position(|b| b.as_ref().is_some_and(|b| b.is_active())).map_or(NOTE_TYPE_MARKDOWN, |t| t as c_int)
}

fn update_note_dialog_preview(entry: &gtk4::Entry, rb: &[Option<gtk4::CheckButton>], preview: &gtk4::Label) {
    let text = entry.text();
    let title = stripped(&text);
    let untitled = tr_text("Untitled");
    let disp_title = if title.is_empty() { untitled.as_str() } else { title };
    let t = note_dialog_type(rb);
    let esc = |s: &str| glib::markup_escape_text(s).to_string();
    let markup = format!("{} <b>{}{}</b>  <span foreground=\"{}\">({})</span>", esc(&tr_text("File Preview:")),
                         esc(disp_title), esc(&note_type_ext(t).to_string_lossy()),
                         esc(palette_color(PAL_FG_SUBTLE as c_int).as_str()),
                         esc(&note_type_name(t).to_string_lossy()));
    preview.set_markup(&markup);
}

/// The note dialog (title, type); true on OK with *out_title (caller
/// frees) and *out_type. notebooks: when given, a "Notebook" drop-down
/// lists them, starts on *io_nb and returns the choice there (moving the
/// note); focus_notebook gives it the focus instead of the title
///
/// # Safety
/// `parent_win` is NULL or a window; the strings NULL or C strings; the
/// notebooks live; `io_nb` NULL or valid.
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn notes_prompt_note(parent_win: *mut gtk4::ffi::GtkWindow, title: *const c_char, ok_btn_text: *const c_char,
                                       init_title: *const c_char, init_type: c_int, existing: bool,
                                       notebooks: Option<&[*mut NotebookItem]>, io_nb: *mut *mut NotebookItem, focus_notebook: bool,
                                       out_title: &mut *mut c_char, out_type: &mut c_int) -> bool {
    *out_title = null_mut();
    *out_type = init_type;
    let init_title = text_of(init_title);

    let dlg = dialog_new(text_of(title).as_deref(), parent_win, text_of(ok_btn_text).as_deref());
    dlg.set_default_response(APP_RESPONSE_OK);
    let bx = notes_dialog_body(&dlg);

    bx.append(&start_label(&tr_text("Note Title:")));
    let entry = gtk4::Entry::new();
    if let Some(t) = &init_title {
        entry.set_text(t);
    }
    entry.set_activates_default(true);
    bx.append(&entry);

    let mut nb_dd: Option<gtk4::DropDown> = None;
    let mut nb_items: Vec<*mut NotebookItem> = Vec::new();
    if let Some(notebooks) = notebooks.filter(|_| !io_nb.is_null()) {
        let nb_lbl = start_label(&tr_text("Notebook:"));
        nb_lbl.set_margin_top(6);
        bx.append(&nb_lbl);
        let mut labels: Vec<String> = Vec::new();
        let mut init_idx = 0;
        for &nb in notebooks {
            if nb == *io_nb {
                init_idx = nb_items.len() as u32;
            }
            nb_items.push(nb);
            labels.push((*nb).name.to_string_lossy().into_owned());
        }
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let dd = gtk4::DropDown::from_strings(&labels);
        dd.set_selected(init_idx);
        dd.set_tooltip_text(Some(&tr_text("Notebook the note belongs to: pick another one to move the note")));
        dd.set_sensitive(nb_items.len() > 1);
        bx.append(&dd);
        nb_dd = Some(dd);
    }

    bx.append(&separator());
    let tlabel = start_label(&tr_text("Select Note Format & Type:"));
    tlabel.add_css_class("dim-label");
    bx.append(&tlabel);

    let type_vbox = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    type_vbox.set_margin_start(8);
    let mut rb: Vec<Option<gtk4::CheckButton>> = vec![None; NOTE_TYPE_COUNT];
    let mut group: Option<gtk4::CheckButton> = None;
    for t in NOTE_FORMATS {
        let b = gtk4::CheckButton::with_label(&note_format_label(t));
        if let Some(g) = &group {
            b.set_group(Some(g));
        }
        // An existing note keeps the Canvas format, or never takes it: the
        // contents differ (a Canvas exports to Markdown from its menu)
        if existing && (t == NOTE_TYPE_CANVAS) != (init_type == NOTE_TYPE_CANVAS) {
            b.set_sensitive(false);
        }
        type_vbox.append(&b);
        group = Some(b.clone());
        rb[t as usize] = Some(b);
    }
    let init = if (0..NOTE_TYPE_COUNT as c_int).contains(&init_type) { init_type } else { NOTE_TYPE_MARKDOWN };
    if let Some(b) = &rb[init as usize] {
        b.set_active(true);
    }
    bx.append(&type_vbox);
    bx.append(&separator());

    let preview_label = gtk4::Label::new(None);
    preview_label.set_halign(gtk4::Align::Start);
    bx.append(&preview_label);

    update_note_dialog_preview(&entry, &rb, &preview_label);
    let update = {
        let (entry, rb, preview) = (entry.downgrade(), rb.clone(), preview_label.downgrade());
        Rc::new(move || {
            if let (Some(entry), Some(preview)) = (entry.upgrade(), preview.upgrade()) {
                update_note_dialog_preview(&entry, &rb, &preview);
            }
        })
    };
    let u = update.clone();
    entry.connect_changed(move |_| u());
    for b in rb.iter().flatten() {
        let u = update.clone();
        b.connect_toggled(move |_| u());
    }

    let response = run(&dlg, || {
        match nb_dd.as_ref().filter(|dd| focus_notebook && dd.is_sensitive()) {
            Some(dd) => {
                dd.grab_focus();
            }
            None => {
                entry.grab_focus();
                if init_title.is_some() {
                    entry.select_region(0, -1);
                }
            }
        }
    });

    let mut ok = false;
    if response == APP_RESPONSE_OK {
        let raw = entry.text();
        let trimmed = stripped(&raw);
        if !trimmed.is_empty() && !trimmed.contains('/') && !trimmed.contains('\\') {
            *out_title = crate::glib::strdup(trimmed.as_bytes());
            *out_type = note_dialog_type(&rb);
            if let Some(dd) = &nb_dd {
                let idx = dd.selected() as usize;
                if idx < nb_items.len() {
                    *io_nb = nb_items[idx];
                }
            }
            ok = true;
        }
    }
    dlg.destroy();
    ok
}

fn update_notebook_preview(entry: &gtk4::Entry, icon: &CStr, image: &gtk4::Image, preview: &gtk4::Label) {
    let text = entry.text();
    let name = stripped(&text);
    let default = tr_text("Notebook");
    let display_name = if name.is_empty() { default.as_str() } else { name };
    glyph_image_update(image, Some(icon.to_bytes()));
    preview.set_markup(&format!("<b>{}</b>", glib::markup_escape_text(display_name)));
}

/// The notebook dialog (name, icon); true on OK with *out_name and
/// *out_icon (caller frees)
///
/// # Safety
/// `parent_win` is NULL or a window; the strings NULL or C strings.
pub(crate) unsafe fn notes_prompt_notebook(parent_win: *mut gtk4::ffi::GtkWindow, title: *const c_char,
                                           ok_btn_text: *const c_char, init_name: *const c_char,
                                           init_icon: *const c_char, out_name: &mut *mut c_char,
                                           out_icon: &mut *mut c_char) -> bool {
    *out_name = null_mut();
    *out_icon = null_mut();
    let init_name = text_of(init_name);

    let dlg = dialog_new(text_of(title).as_deref(), parent_win, text_of(ok_btn_text).as_deref());
    dlg.set_default_response(APP_RESPONSE_OK);
    let bx = notes_dialog_body(&dlg);

    // 1. Notebook Name
    bx.append(&start_label(&tr_text("Notebook Name:")));
    let name_entry = gtk4::Entry::new();
    if let Some(n) = &init_name {
        name_entry.set_text(n);
    }
    name_entry.set_activates_default(true);
    bx.append(&name_entry);

    // 2. Icon: one toggle button per theme icon, 11 per row
    let icon_lbl = start_label(&tr_text("Notebook Icon:"));
    icon_lbl.set_margin_top(6);
    bx.append(&icon_lbl);

    let icon = Rc::new(Cell::new(notebook_icon_normalize(crate::glib::cstr(init_icon))));
    let preview_icon = glyph_image(Some(icon.get().to_bytes()));
    let prev_lbl = gtk4::Label::new(Some(""));
    let update = {
        let (entry, icon, image, preview) = (name_entry.downgrade(), icon.clone(), preview_icon.downgrade(),
                                             prev_lbl.downgrade());
        Rc::new(move || {
            if let (Some(entry), Some(image), Some(preview)) = (entry.upgrade(), image.upgrade(), preview.upgrade()) {
                update_notebook_preview(&entry, icon.get(), &image, &preview);
            }
        })
    };
    let on_icon = {
        let (icon, update) = (icon.clone(), update.clone());
        Box::new(move |i: &'static CStr| {
            icon.set(i);
            update();
        }) as icon_picker::IconPickerCallback
    };
    let grid = icon_picker::new(&NOTEBOOK_ICONS, Some(icon.get()), Some(on_icon));
    bx.append(&grid);

    // Live Preview: the row as the explorer will show it
    let prev_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    prev_box.set_margin_top(8);
    prev_box.set_margin_bottom(4);
    prev_box.append(&gtk4::Label::new(Some(&tr_text("Preview:"))));
    prev_box.append(&preview_icon);
    prev_lbl.set_halign(gtk4::Align::Start);
    prev_box.append(&prev_lbl);
    bx.append(&prev_box);

    let u = update.clone();
    name_entry.connect_changed(move |_| u());
    update();

    let response = run(&dlg, || {
        name_entry.grab_focus();
        if init_name.is_some() {
            name_entry.select_region(0, -1);
        }
    });

    let mut success = false;
    if response == APP_RESPONSE_OK {
        let raw = name_entry.text();
        let trimmed = stripped(&raw);
        if !trimmed.is_empty() && !trimmed.contains('/') && !trimmed.contains('\\') && trimmed != "." && trimmed != ".." {
            *out_name = crate::glib::strdup(trimmed.as_bytes());
            *out_icon = crate::glib::strdup(icon.get().to_bytes());
            success = true;
        }
    }
    dlg.destroy();
    success
}

/// The dialog of a message, on the window of the application
///
/// # Safety
/// `app` is NULL or the application's data; the strings NULL or C strings.
unsafe fn message_dialog(app: *mut AppData, title: *const c_char, message: *const c_char) -> (AppDialog, gtk4::Label) {
    let dlg = AppDialog::new(text_of(title).as_deref(), window_of(if app.is_null() { null_mut() } else { (*app).window }).as_deref());
    let lbl = gtk4::Label::new(text_of(message).as_deref());
    lbl.set_wrap(true);
    (dlg, lbl)
}

/// Ask before an action; true on OK (destructive: a red OK button)
///
/// # Safety
/// `app` is NULL or the application's data; the strings NULL or C strings.
pub(crate) unsafe fn notes_confirm(app: *mut AppData, title: *const c_char, message: *const c_char,
                                   ok_label: *const c_char, destructive: bool) -> bool {
    let (dlg, lbl) = message_dialog(app, title, message);
    dlg.add_button(&tr_text("_Cancel"), APP_RESPONSE_CANCEL);
    let ok_btn = dlg.add_button(&text_of(ok_label).unwrap_or_default(), APP_RESPONSE_OK);
    ok_btn.add_css_class(if destructive { "destructive-action" } else { "suggested-action" });
    dlg.set_default_response(if destructive { APP_RESPONSE_CANCEL } else { APP_RESPONSE_OK });

    let bx = notes_dialog_body(&dlg);
    lbl.set_max_width_chars(55);
    lbl.set_halign(gtk4::Align::Start);
    bx.append(&lbl);

    let response = run(&dlg, || {});
    dlg.destroy();
    response == APP_RESPONSE_OK
}

/// Information message with a single Close button
///
/// # Safety
/// `app` is NULL or the application's data; the strings NULL or C strings.
pub(crate) unsafe fn notes_notice(app: *mut AppData, title: *const c_char, message: *const c_char) {
    let (dlg, lbl) = message_dialog(app, title, message);
    dlg.add_button(&tr_text("_Close"), APP_RESPONSE_CLOSE);
    let bx = notes_dialog_body(&dlg);
    lbl.set_xalign(0.0);
    bx.append(&lbl);
    dlg.connect_response(|d, _| d.destroy());
    dlg.present();
}
