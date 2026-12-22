//! The Edit Layouts dialog and the list rows of layouts.rs (apply, save,
//! delete, reset the default). Part of layouts.rs.

use super::{layouts_apply, layouts_capture};
use crate::core::app_types::AppData;
use crate::gettext::{ctr, tr};
use crate::glib::{self as g, strip};
use crate::widgets::dialog::{AppDialog, APP_RESPONSE_CANCEL, APP_RESPONSE_CLOSE, APP_RESPONSE_OK};
use crate::workspace::layout_store::{layout_store_builtin_default, layout_store_default_path, layout_store_find,
                                     layout_store_load, layout_store_load_default, layout_store_presets,
                                     layout_store_put, layout_store_remove, layout_store_save, SavedLayout};
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::c_int;
use std::rc::Rc;

const RESPONSE_SAVE: c_int = 1;
const RESPONSE_DELETE: c_int = 2;

/// The text of a translated message
fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// Text of bytes (lossy UTF-8)
fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// The main window of the application
fn app_window(app: *mut AppData) -> Option<gtk4::Window> {
    // SAFETY: the application (step 6); its window NULL or a live window
    let w: Option<gtk4::Widget> = unsafe { glib::translate::from_glib_none((*app).window.ptr().cast::<gtk4::ffi::GtkWidget>()) };
    w.and_then(|w| w.downcast().ok())
}

fn margins(w: &impl IsA<gtk4::Widget>) {
    w.set_margin_top(14);
    w.set_margin_bottom(14);
    w.set_margin_start(16);
    w.set_margin_end(16);
}

fn confirm(app: *mut AppData, title: &str, message: &str, ok_label: &str) -> bool {
    let dlg = AppDialog::new(Some(title), app_window(app).as_ref());
    dlg.add_button(&tr_text("_Cancel"), APP_RESPONSE_CANCEL);
    dlg.add_button(ok_label, APP_RESPONSE_OK);
    let label = gtk4::Label::new(Some(message));
    label.set_wrap(true);
    label.set_max_width_chars(50);
    label.set_xalign(0.0);
    margins(&label);
    dlg.content_area().append(&label);
    dlg.set_default_response(APP_RESPONSE_CANCEL);
    let resp = dlg.run(dlg.widget_for_response(APP_RESPONSE_CANCEL).as_ref());
    dlg.destroy();
    resp == APP_RESPONSE_OK
}

fn notice(app: *mut AppData, title: &str, message: &str) {
    let dlg = AppDialog::new(Some(title), app_window(app).as_ref());
    dlg.add_button(&tr_text("_Close"), APP_RESPONSE_CLOSE);
    let label = gtk4::Label::new(Some(message));
    label.set_wrap(true);
    margins(&label);
    dlg.content_area().append(&label);
    dlg.run(None::<&gtk4::Widget>);
    dlg.destroy();
}

/// Layouts shown in the dialog: the default layout first, then the named ones
struct LayoutsDialog {
    def: SavedLayout,          // default layout of new workspaces
    layouts: Vec<SavedLayout>, // named layouts
    presets: Vec<SavedLayout>, // built-in presets not replaced by a named layout
}

fn save_store(app: *mut AppData, d: &LayoutsDialog) {
    let path = layout_store_default_path();
    if let Err(err) = layout_store_save(&path, &d.layouts, Some(&d.def)) {
        let why = err.as_ref().map_or("", |e| e.message());
        let msg = g::printf_strs(&tr("Could not save %1$s:\n%2$s"), &[path.to_bytes(), why.as_bytes()]);
        notice(app, &tr_text("Layouts Not Saved"), &text(&msg));
    }
}

/// Name of the default layout in layouts.ini; the user may also type its translation
const DEFAULT_NAME: &str = "Default";

fn default_name_shown() -> String {
    ctr("layout name", "Default").to_string_lossy().into_owned()
}

fn is_default_name(name: &str) -> bool {
    name.eq_ignore_ascii_case(DEFAULT_NAME) || g::utf8_collate(name.as_bytes(), default_name_shown().as_bytes()) == 0
}

/// Ask a name and save the current layout under it ("Default" replaces the
/// default layout). Returns the list index saved to (0 = default), or -1.
fn save_current(app: *mut AppData, d: &RefCell<LayoutsDialog>, suggestion: &str) -> c_int {
    let dlg = AppDialog::new(Some(&tr_text("Save Layout")), app_window(app).as_ref());
    dlg.add_button(&tr_text("_Cancel"), APP_RESPONSE_CANCEL);
    dlg.add_button(&tr_text("_Save"), APP_RESPONSE_OK);
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    margins(&bx);
    // TRANSLATORS: %s is the name of the default layout ("Default")
    let prompt = g::printf_strs(&tr("Save the panels of this workspace as (“%s” for new workspaces):"),
                                &[default_name_shown().as_bytes()]);
    let label = gtk4::Label::new(Some(&text(&prompt)));
    label.set_xalign(0.0);
    label.set_wrap(true);
    bx.append(&label);
    let entry = gtk4::Entry::new();
    entry.set_text(suggestion);
    entry.set_activates_default(true);
    bx.append(&entry);
    dlg.content_area().append(&bx);
    dlg.set_default_response(APP_RESPONSE_OK);
    dlg.set_width(380);

    let mut name: Option<String> = None;
    while dlg.run(Some(&entry)) == APP_RESPONSE_OK {
        let typed = text(strip(entry.text().as_bytes()));
        if typed.is_empty() {
            continue;
        }
        let is_default = is_default_name(&typed);
        let msg = {
            let d = d.borrow();
            if is_default {
                Some(tr_text("Make the panels of this workspace the default layout of new workspaces?"))
            } else if layout_store_find(&d.layouts, typed.as_bytes()).is_some() {
                Some(text(&g::printf_strs(&tr("A layout named “%s” already exists. Replace it?"), &[typed.as_bytes()])))
            } else if layout_store_find(&d.presets, typed.as_bytes()).is_some() {
                Some(text(&g::printf_strs(
                    &tr("Replace the built-in layout “%s” with the panels of this workspace? Deleting yours brings it back."),
                    &[typed.as_bytes()],
                )))
            } else {
                None
            }
        };
        if let Some(msg) = msg {
            let title = if is_default { tr_text("Replace Default Layout") } else { tr_text("Replace Layout") };
            if !confirm(app, &title, &msg, &tr_text("_Replace")) {
                continue;
            }
        }
        name = Some(typed);
        break;
    }
    dlg.destroy();
    let Some(name) = name else { return -1 };
    let mut index = 0;
    // layouts_capture() emits a signal: no borrow across it
    if is_default_name(&name) {
        let def = layouts_capture(app, DEFAULT_NAME.as_bytes());
        d.borrow_mut().def = def;
    } else {
        let l = layouts_capture(app, name.as_bytes());
        let mut d = d.borrow_mut();
        layout_store_put(&mut d.layouts, l);
        if let Some(i) = layout_store_find(&d.layouts, name.as_bytes()) {
            index = i as c_int + 1;
        }
    }
    save_store(app, &d.borrow());
    index
}

/// A list row: the title above the layout's summary
pub fn layouts_row_new(title: &str, l: &SavedLayout) -> gtk4::Box {
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    bx.add_css_class("layout-row");
    let name = gtk4::Label::new(Some(title));
    name.add_css_class("layout-name");
    name.set_xalign(0.0);
    name.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    let summary = gtk4::Label::new(Some(&text(&l.summary())));
    summary.add_css_class("dim-label");
    summary.add_css_class("layout-summary");
    summary.set_xalign(0.0);
    summary.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    bx.append(&name);
    bx.append(&summary);
    bx
}

/// Draw a separator above row index of list; a negative index removes it
pub fn layouts_list_separate_at(list: &gtk4::ListBox, index: c_int) {
    if index < 0 {
        list.unset_header_func();
        return;
    }
    list.set_header_func(move |row, before| {
        let wanted = before.is_some() && row.index() == index;
        if !wanted {
            row.set_header(None::<&gtk4::Widget>);
        } else if row.header().is_none() {
            row.set_header(Some(&gtk4::Separator::new(gtk4::Orientation::Horizontal)));
        }
    });
}

/// Title of a built-in preset's row, e.g. "Code (built-in)"
pub fn layouts_preset_title(preset: &SavedLayout) -> String {
    // TRANSLATORS: %s is the name of a layout that comes with the application
    text(&g::printf_strs(&tr("%s (built-in)"), &[preset.name.to_bytes()]))
}

/// Title of the default layout's row
pub fn layouts_default_title(def: &SavedLayout) -> String {
    if def.is_customized() {
        tr_text("Default — new workspaces")
    } else {
        tr_text("Default — new workspaces (built-in)")
    }
}

fn fill_list(list: &gtk4::ListBox, d: &RefCell<LayoutsDialog>, select_index: c_int) {
    // Remove the rows only: gtk_list_box_remove_all() also drops the placeholder
    while let Some(row) = list.row_at_index(0) {
        list.remove(&row);
    }
    let rows: Vec<gtk4::Box> = {
        let mut d = d.borrow_mut();
        d.presets = layout_store_presets(Some(&d.layouts));
        std::iter::once(layouts_row_new(&layouts_default_title(&d.def), &d.def))
            .chain(d.layouts.iter().map(|l| layouts_row_new(&l.name.to_string_lossy(), l)))
            .chain(d.presets.iter().map(|l| layouts_row_new(&layouts_preset_title(l), l)))
            .collect()
    };
    let (n_layouts, n_presets) = {
        let d = d.borrow();
        (d.layouts.len(), d.presets.len())
    };
    for row in &rows {
        list.append(row);
    }
    layouts_list_separate_at(list, if n_presets > 0 { n_layouts as c_int + 1 } else { -1 });
    let n = (n_layouts + n_presets) as c_int + 1;
    list.select_row(list.row_at_index(select_index.clamp(0, n - 1)).as_ref());
}

/// Index of the selected row (0 = default layout), -1 if none
fn selected_index(list: &gtk4::ListBox) -> c_int {
    list.selected_row().map_or(-1, |r| r.index())
}

/// Row index: 0 the default, then the named layouts, then the presets
fn layout_at(d: &LayoutsDialog, index: c_int) -> Option<&SavedLayout> {
    if index == 0 {
        return Some(&d.def);
    }
    if index < 0 {
        return None;
    }
    let i = index as usize - 1;
    d.layouts.get(i).or_else(|| d.presets.get(i - d.layouts.len()))
}

fn is_preset_index(d: &LayoutsDialog, index: c_int) -> bool {
    index > d.layouts.len() as c_int
}

/// Delete removes a named layout; on the default layout it becomes Reset
fn update_buttons(dlg: &AppDialog, d: &LayoutsDialog, index: c_int) {
    if let Some(del) = dlg.widget_for_response(RESPONSE_DELETE).and_then(|w| w.downcast::<gtk4::Button>().ok()) {
        del.set_label(&if index == 0 { tr_text("_Reset Default") } else { tr_text("_Delete") });
        del.set_sensitive((index > 0 && !is_preset_index(d, index)) || (index == 0 && d.def.is_customized()));
    }
    if let Some(ok) = dlg.widget_for_response(APP_RESPONSE_OK) {
        ok.set_sensitive(index >= 0);
    }
}

/// The Edit Layouts dialog: apply, save, delete, reset the default (`app`
/// NULL or the application's data)
pub fn layouts_show_dialog(app: *mut AppData) {
    // SAFETY: NULL or the application (step 6)
    if app.is_null() || unsafe { (*app).current_ws.get() < 0 || (*app).current_ws.get() >= (*app).num_workspaces.get() } {
        return;
    }
    let path = layout_store_default_path();
    let d = Rc::new(RefCell::new(LayoutsDialog { def: layout_store_load_default(&path), layouts: layout_store_load(&path),
                                                 presets: Vec::new() }));

    let dlg = AppDialog::new(Some(&tr_text("Workspace Layouts")), app_window(app).as_ref());
    dlg.add_button(&tr_text("_Delete"), RESPONSE_DELETE).add_css_class("destructive-action");
    dlg.add_button(&tr_text("_Save Current…"), RESPONSE_SAVE);
    dlg.add_button(&tr_text("_Close"), APP_RESPONSE_CLOSE);
    dlg.add_button(&tr_text("_Apply"), APP_RESPONSE_OK).add_css_class("suggested-action");
    dlg.set_default_response(APP_RESPONSE_OK);
    dlg.set_width(480);

    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    margins(&bx);
    let hint = gtk4::Label::new(Some(&tr_text("Select a layout, then Apply it to this workspace (or double-click it). Save Current… replaces the selected layout or adds a new one; the default layout is the one new workspaces open with. Saving under the name of a built-in layout replaces it.")));
    hint.add_css_class("dim-label");
    hint.set_wrap(true);
    hint.set_max_width_chars(58);
    hint.set_xalign(0.0);
    bx.append(&hint);

    let list = gtk4::ListBox::new();
    list.set_widget_name("layout-list");
    list.set_selection_mode(gtk4::SelectionMode::Single);
    list.set_activate_on_single_click(false);
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_min_content_height(180);
    scroll.set_max_content_height(360);
    scroll.set_propagate_natural_height(true);
    scroll.set_child(Some(&list));
    bx.append(&scroll);
    dlg.content_area().append(&bx);

    let selected_id = list.connect_row_selected(glib::clone!(#[weak] dlg, #[strong] d, move |_, row| {
        update_buttons(&dlg, &d.borrow(), row.map_or(-1, |r| r.index()));
    }));
    // Double click or Enter on a row applies it; a single click only selects it
    list.connect_row_activated(glib::clone!(#[weak] dlg, move |_, _| dlg.response(APP_RESPONSE_OK)));
    fill_list(&list, &d, 0);

    let mut to_apply: Option<SavedLayout> = None;
    loop {
        let sel = list.selected_row();
        let resp = match &sel {
            Some(sel) => dlg.run(Some(sel)),
            None => dlg.run(Some(&list)),
        };
        let index = selected_index(&list);
        let (l, is_preset, n_layouts) = {
            let d = d.borrow();
            (layout_at(&d, index).cloned(), is_preset_index(&d, index), d.layouts.len())
        };
        if resp == RESPONSE_SAVE {
            let suggestion = if index == 0 {
                default_name_shown()
            } else if let Some(l) = &l {
                l.name.to_string_lossy().into_owned()
            } else {
                text(&g::printf_u(&tr("Layout %u"), &[n_layouts as u32 + 1]))
            };
            let saved = save_current(app, &d, &suggestion);
            if saved >= 0 {
                fill_list(&list, &d, saved);
            }
        } else if resp == RESPONSE_DELETE && index == 0 {
            if confirm(app, &tr_text("Reset Default Layout"),
                       &tr_text("Reset the default layout of new workspaces to the built-in one (explorer and preview, no terminal)?"),
                       &tr_text("_Reset"))
            {
                d.borrow_mut().def = layout_store_builtin_default();
                save_store(app, &d.borrow());
                fill_list(&list, &d, 0);
            }
        } else if let (RESPONSE_DELETE, Some(l), false) = (resp, &l, is_preset) {
            let msg = g::printf_strs(&tr("Delete the layout “%s”?"), &[l.name.to_bytes()]);
            if confirm(app, &tr_text("Delete Layout"), &text(&msg), &tr_text("_Delete")) {
                layout_store_remove(&mut d.borrow_mut().layouts, l.name.to_bytes());
                save_store(app, &d.borrow());
                fill_list(&list, &d, index - 1);
            }
        } else if let (APP_RESPONSE_OK, Some(l)) = (resp, l) {
            to_apply = Some(l);
            break;
        } else if resp != APP_RESPONSE_OK {
            break;
        }
    }
    list.disconnect(selected_id);
    dlg.destroy();
    if let Some(l) = to_apply {
        layouts_apply(app, &l);
    }
}
