//! Alt+L layout switcher (see workspace/layout_switcher.rs): a popover
//! under the top-bar layout button listing the current layout, the default,
//! the saved ones, Auto and the presets; arrows or the pointer preview the
//! selected one in full after a short delay, Enter or a click applies it,
//! Escape puts the panels back; Edit Layouts… opens the dialog.
//!
//! AppData stays a raw pointer until step 6: the functions taking `app`
//! want the application.

use crate::core::app_events::{app_emit, APP_EVENT_QUIT};
use crate::core::app_types::AppData;
use crate::gettext::tr;
use crate::widgets::panels::{get_workspace_total_width, panels_explorer_natural_width};
use crate::workspace::editor_layout::editor_layout_file_count;
use crate::workspace::layout_store::{layout_store_auto, layout_store_default_path, layout_store_find,
                                     layout_store_load, layout_store_load_default, layout_store_presets, AutoRules,
                                     SavedLayout};
use crate::workspace::layouts::{layouts_capture, layouts_default_title, layouts_list_separate_at,
                                layouts_preset_title, layouts_preview_begin, layouts_preview_end,
                                layouts_preview_show, layouts_row_new, layouts_show_dialog, LayoutsPreview};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::rc::{Rc, Weak};
use std::time::Duration;

/// Wait this long on a row before previewing it, so that holding an arrow
/// key does not rebuild the panels at every step
const PREVIEW_DELAY: Duration = Duration::from_millis(120);

// SettingsPanel and SettingsPlace (settings_store.rs)
use crate::core::settings_store::{SETTINGS_PANEL_HIDE, SETTINGS_PANEL_SHOW, SETTINGS_PLACE_BELOW,
                                  SETTINGS_PLACE_BESIDE};

/// The text of a translated message
fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

struct Switcher {
    app: *mut AppData,
    popover: gtk4::Popover,
    list: gtk4::ListBox,
    layouts: Vec<SavedLayout>, // one per row: the current panels, the default, the saved ones, Auto, the presets
    preview: RefCell<Option<Box<LayoutsPreview>>>, // the arrangement at the start, put back unless one is applied
    focus: Option<gtk4::Widget>, // the window's focus at the start
    preview_id: RefCell<Option<glib::SourceId>>, // pending preview timeout
    previewed: Cell<c_int>,      // row shown (0 = the arrangement at the start)
    chosen: Cell<c_int>,         // row applied with Enter or a click, -1 = none
    edit: Cell<bool>,            // open the Edit Layouts dialog once closed
    handlers: RefCell<Vec<(glib::Object, glib::SignalHandlerId)>>, // disconnected once closed
}

thread_local! {
    static OPEN_SWITCHER: RefCell<Option<Rc<Switcher>>> = const { RefCell::new(None) };
}

fn open_switcher() -> Option<Rc<Switcher>> {
    OPEN_SWITCHER.with_borrow(|o| o.clone())
}

fn selected_index(s: &Switcher) -> c_int {
    s.list.selected_row().map_or(-1, |r| r.index())
}

fn show_row(s: &Switcher, index: c_int) {
    if index < 0 || index as usize >= s.layouts.len() || index == s.previewed.get() {
        return;
    }
    // Out of its cell while the panels are rebuilt
    let preview = s.preview.take();
    if let Some(mut p) = preview {
        layouts_preview_show(&mut p, if index == 0 { None } else { Some(&s.layouts[index as usize]) });
        s.preview.replace(Some(p));
    }
    s.previewed.set(index);
    // Moved editor tabs and terminals take the focus: keep it in the list
    if let Some(row) = s.list.selected_row() {
        row.grab_focus();
    }
}

fn on_row_selected(s: &Rc<Switcher>) {
    if let Some(id) = s.preview_id.take() {
        id.remove();
    }
    let weak = Rc::downgrade(s);
    let id = glib::timeout_add_local_once(PREVIEW_DELAY, move || {
        let Some(s) = weak.upgrade() else { return };
        drop(s.preview_id.take()); // this source is done
        show_row(&s, selected_index(&s));
    });
    s.preview_id.replace(Some(id));
}

/// Hovering over a row previews it after the same short delay as arrows
fn on_motion(s: &Switcher, y: f64) {
    let Some(row) = s.list.row_at_y(y as c_int) else { return };
    if s.list.selected_row().as_ref() != Some(&row) {
        s.list.select_row(Some(&row));
        row.grab_focus();
    }
}

/// The next layout, back to the first after the last
fn select_next(s: &Switcher) {
    let next = (selected_index(s) + 1) % s.layouts.len() as c_int;
    let row = s.list.row_at_index(next);
    s.list.select_row(row.as_ref());
    if let Some(row) = row {
        row.grab_focus();
    }
}

/// Keys pressed in the popover do not reach the window: Alt+L selects the
/// next layout, Ctrl+Q quits (APP_EVENT_QUIT)
fn on_key_pressed(s: &Switcher, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    let mods = state & (gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK);
    if mods == gdk::ModifierType::ALT_MASK && (keyval == gdk::Key::l || keyval == gdk::Key::L) {
        select_next(s);
        return glib::Propagation::Stop;
    }
    if mods.contains(gdk::ModifierType::CONTROL_MASK) && (keyval == gdk::Key::q || keyval == gdk::Key::Q) {
        s.popover.popdown();
        // SAFETY: the application (step 6)
        unsafe { app_emit(s.app, APP_EVENT_QUIT) };
        return glib::Propagation::Stop;
    }
    glib::Propagation::Proceed
}

/// After the popover closed: apply the chosen layout, or put the panels back
fn finish(s: Rc<Switcher>) {
    let app = s.app;
    s.popover.unparent();
    let chosen = s.chosen.get();
    let chosen = if chosen > 0 { Some(&s.layouts[chosen as usize]) } else { None };
    let applied = s.preview.take().is_some_and(|p| layouts_preview_end(p, chosen));
    if !applied {
        if let Some(focus) = &s.focus {
            // SAFETY: the application (step 6)
            let window = widget(unsafe { (*app).window.cast() });
            if window.is_some() && focus.root().map(|r| r.upcast::<gtk4::Widget>()) == window {
                focus.grab_focus();
            }
        }
    }
    let edit = s.edit.get();
    drop(s);
    if edit {
        layouts_show_dialog(app);
    }
}

fn on_closed(s: &Rc<Switcher>) {
    if let Some(id) = s.preview_id.take() {
        id.remove();
    }
    for (object, id) in s.handlers.take() {
        object.disconnect(id);
    }
    let s = OPEN_SWITCHER.with_borrow_mut(Option::take).unwrap_or_else(|| s.clone());
    glib::idle_add_local_once(move || finish(s));
}

/// Share of the window the explorer needs for its widest visible row and its
/// bars (0 when hidden or not laid out yet), rounded up
fn explorer_fit_frac(app: *mut AppData) -> f64 {
    // SAFETY: the application (step 6)
    let (total, natural) = unsafe { (get_workspace_total_width(app), panels_explorer_natural_width(app)) };
    if natural > 0 && total > 0 { (natural as f64 * 1000.0 / total as f64).ceil() / 1000.0 } else { 0.0 }
}

/// A Preferences rule for a panel of the Auto layout, as layout_store_auto() takes it
fn panel_rule(panel: c_int) -> c_int {
    if panel == SETTINGS_PANEL_SHOW {
        1
    } else if panel == SETTINGS_PANEL_HIDE {
        0
    } else {
        -1
    }
}

/// A widget of the application (NULL: None)
fn widget(w: *mut gtk4::ffi::GtkWidget) -> Option<gtk4::Widget> {
    // SAFETY: NULL or a live widget of the application
    unsafe { glib::translate::from_glib_none(w) }
}

/// The rows: the current panels, the default, the saved ones, Auto (with
/// open files, unless a saved layout took its name), the presets; the index
/// of the first preset
fn rows(app: *mut AppData) -> (Vec<SavedLayout>, usize) {
    let mut layouts = vec![layouts_capture(app, tr_text("Current Layout").as_bytes())];
    let path = layout_store_default_path();
    let named = layout_store_load(&path);
    layouts.push(layout_store_load_default(&path));
    layouts.extend(named.iter().cloned());
    let first_preset = layouts.len();
    // Auto: the open files in a grid fitted to the window
    // SAFETY: the application (step 6); its settings and widgets
    let (files, area, st) = unsafe {
        let area = if !(*app).main_paned.is_null() { (*app).main_paned } else { (*app).window.cast() };
        (editor_layout_file_count(app), widget(area), &(*app).settings)
    };
    let place = st.auto_terminal_place;
    let rules = AutoRules {
        show_terminal: panel_rule(st.auto_terminal),
        show_preview: panel_rule(st.auto_preview),
        terminal_below: if place == SETTINGS_PLACE_BELOW {
            1
        } else if place == SETTINGS_PLACE_BESIDE {
            0
        } else {
            -1
        },
        explorer_frac: explorer_fit_frac(app),
        show_tagbar: panel_rule(st.auto_tagbar),
    };
    let (w, h) = area.map_or((0, 0), |a| (a.width(), a.height()));
    let auto_layout = layout_store_auto(&layouts[0], files, Some(&rules), w, h);
    if files > 0 && layout_store_find(&named, auto_layout.name.to_bytes()).is_none() {
        layouts.push(auto_layout);
    }
    layouts.extend(layout_store_presets(Some(&named)));
    (layouts, first_preset)
}

/// Open the switcher (Alt+L), or select the next layout when open; without
/// the top-bar button shown, the Edit Layouts dialog (`app` NULL or the
/// application's data)
pub fn layout_switcher_open(app: *mut AppData) {
    // SAFETY: NULL or the application (step 6)
    if app.is_null() || unsafe { (*app).current_ws < 0 || (*app).current_ws >= (*app).num_workspaces } {
        return;
    }
    if let Some(open) = open_switcher() {
        select_next(&open); // Alt+L again (from the top-bar button)
        return;
    }
    // SAFETY: the application (step 6)
    let button = widget(unsafe { (*app).layouts_btn }).filter(|b| b.is_mapped());
    let Some(button) = button else {
        layouts_show_dialog(app);
        return;
    };

    // SAFETY: the application (step 6); its window NULL or live
    let window: Option<gtk4::Window> = widget(unsafe { (*app).window.cast() }).and_then(|w| w.downcast().ok());
    let focus = window.and_then(|w| GtkWindowExt::focus(&w));
    let preview = layouts_preview_begin(app);
    let (layouts, first_preset) = rows(app);

    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    let list = gtk4::ListBox::new();
    list.set_widget_name("layout-list");
    list.set_selection_mode(gtk4::SelectionMode::Single);
    for (i, l) in layouts.iter().enumerate() {
        let title = if i == 0 {
            tr_text("Current Layout")
        } else if i == 1 {
            layouts_default_title(l)
        } else if i >= first_preset {
            layouts_preset_title(l)
        } else {
            l.name.to_string_lossy().into_owned()
        };
        list.append(&layouts_row_new(&title, l));
    }
    layouts_list_separate_at(&list, if first_preset < layouts.len() { first_preset as c_int } else { -1 });
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_max_content_height(360);
    scroll.set_propagate_natural_height(true);
    scroll.set_propagate_natural_width(true);
    scroll.set_child(Some(&list));
    bx.append(&scroll);
    bx.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal));
    let edit = gtk4::Button::with_mnemonic(&tr_text("_Edit Layouts…"));
    edit.set_has_frame(false);
    edit.set_tooltip_text(Some(&tr_text("Save, Delete or Reset Layouts")));
    bx.append(&edit);

    let popover = gtk4::Popover::new();
    popover.set_parent(&button);
    popover.set_has_arrow(false);
    popover.set_position(gtk4::PositionType::Bottom);
    popover.set_size_request(320, -1);
    popover.set_child(Some(&bx));

    // The current panels are selected first: nothing to preview yet
    let first = list.row_at_index(0);
    list.select_row(first.as_ref());
    let motion = gtk4::EventControllerMotion::new();
    let s = Rc::new(Switcher { app, popover: popover.clone(), list: list.clone(), layouts,
                               preview: RefCell::new(Some(preview)), focus, preview_id: RefCell::new(None),
                               previewed: Cell::new(0), chosen: Cell::new(-1), edit: Cell::new(false),
                               handlers: RefCell::new(Vec::new()) });
    let weak = Rc::downgrade(&s);
    let with = move |f: &dyn Fn(&Rc<Switcher>)| {
        if let Some(s) = Weak::upgrade(&weak) {
            f(&s);
        }
    };
    let selected = list.connect_row_selected(glib::clone!(#[strong] with, move |_, _| with(&on_row_selected)));
    list.connect_row_activated(glib::clone!(#[strong] with, move |_, row| {
        let index = row.index();
        with(&|s: &Rc<Switcher>| {
            s.chosen.set(index);
            s.popover.popdown();
        });
    }));
    let moved = motion.connect_motion(glib::clone!(#[strong] with, move |_, _x, y| with(&|s: &Rc<Switcher>| on_motion(s, y))));
    let entered = motion.connect_enter(glib::clone!(#[strong] with, move |_, _x, y| with(&|s: &Rc<Switcher>| on_motion(s, y))));
    list.add_controller(motion.clone());
    edit.connect_clicked(glib::clone!(#[strong] with, move |_| with(&|s: &Rc<Switcher>| {
        s.edit.set(true);
        s.popover.popdown();
    })));
    popover.connect_closed(glib::clone!(#[strong] with, move |_| with(&on_closed)));
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    keys.connect_key_pressed(glib::clone!(#[strong] with, move |_, keyval, _code, state| {
        let result = Cell::new(glib::Propagation::Proceed);
        with(&|s: &Rc<Switcher>| result.set(on_key_pressed(s, keyval, state)));
        result.get()
    }));
    popover.add_controller(keys);
    s.handlers.replace(vec![(list.clone().upcast(), selected), (motion.clone().upcast(), moved),
                            (motion.upcast(), entered)]);
    OPEN_SWITCHER.with_borrow_mut(|o| *o = Some(s));
    popover.popup();
    if let Some(first) = first {
        first.grab_focus();
    }
}

/// Open the switcher (Alt+L), or select the next layout when open; the
/// top-bar button's handler
///
/// # Safety
/// `app` NULL or the application's data.
pub unsafe extern "C" fn layout_switcher_show(app: *mut AppData) {
    layout_switcher_open(app);
}
