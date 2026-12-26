//! Shift+F7: the tasks of a project in an AppDialog (tasks/task_picker.rs),
//! filtered as you type (label and command), Up / Down / Page Up / Page
//! Down from the field, Enter runs the selected one, Escape closes. Its
//! items are a GObject type of glib-rs (TaskChoice).

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::gettext::tr;
use crate::glib as g;
use crate::tasks::task_def::{task_def_equal, TaskDef};
use crate::theme::palette::{color_bytes, PAL_FG_SUBTLE};
use crate::widgets::dialog::{self, AppDialog};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::glib::subclass::prelude::*;
use gtk4::prelude::*;
use gtk4::ResponseType;
use std::cell::RefCell;
use std::rc::Rc;

const RESPONSE_RUN: ResponseType = ResponseType::Other(1);

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct TaskChoice {
        /// set once, when made
        pub(super) def: RefCell<TaskDef>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TaskChoice {
        const NAME: &'static str = "TaskChoice";
        type Type = super::TaskChoice;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for TaskChoice {}
}

glib::wrapper! {
    pub struct TaskChoice(ObjectSubclass<imp::TaskChoice>);
}

impl TaskChoice {
    fn new(def: &TaskDef) -> TaskChoice {
        let obj: TaskChoice = glib::Object::new();
        *obj.imp().def.borrow_mut() = def.clone();
        obj
    }

    /// A copy of its task
    fn def(&self) -> TaskDef {
        self.imp().def.borrow().clone()
    }
}

/// Text of bytes (lossy UTF-8)
fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// What the chosen task does: run(app, def, project), def among the tasks
/// of project
type Run = Rc<dyn Fn(App, &TaskDef, &[u8])>;

/// text holds the needle (lower case), compared in lower case
fn holds(text: &[u8], needle: &str) -> bool {
    String::from_utf8_lossy(&g::utf8_strdown(text)).contains(needle)
}

/// The task of the selected row, the dialog destroyed, then run
fn run_selected(app: App, dlg: &AppDialog, selection: &gtk4::SingleSelection, project: &[u8], run: &Run) {
    let Some(item) = selection.selected_item().and_then(|i| i.downcast::<TaskChoice>().ok()) else { return };
    let def = item.def();
    dlg.destroy();
    run(app, &def, project);
}

/// Move the selection by delta rows from the field (Up / Down / Page Up /
/// Page Down)
fn move_selection(selection: &gtk4::SingleSelection, list: &gtk4::ListView, delta: i32) {
    let n = selection.n_items();
    if n == 0 {
        return;
    }
    let cur = selection.selected();
    let next = if cur == gtk4::INVALID_LIST_POSITION { 0 } else { (cur as i32 + delta).clamp(0, n as i32 - 1) };
    selection.set_selected(next as u32);
    list.scroll_to(next as u32, gtk4::ListScrollFlags::NONE, None);
}

/// The factory of the rows: the label in bold, then a named task's command
/// or the folder when it is not the project's
fn factory(project: Vec<u8>) -> gtk4::SignalListItemFactory {
    let factory = gtk4::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let label = gtk4::Label::new(None);
        label.set_xalign(0.0);
        label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        label.set_margin_start(6);
        label.set_margin_end(6);
        item.downcast_ref::<gtk4::ListItem>().unwrap().set_child(Some(&label));
    });
    factory.connect_bind(move |_, item| {
        let item = item.downcast_ref::<gtk4::ListItem>().unwrap();
        let Some(def) = item.item().and_then(|i| i.downcast::<TaskChoice>().ok()).map(|c| c.def()) else { return };
        let where_ = match &def.detail {
            Some(detail) => &detail[..],
            None if def.dir != project => &def.dir[..],
            None => b"",
        };
        let markup = format!(
            "<b>{}</b>  <span foreground=\"{}\">{}</span>",
            glib::markup_escape_text(&String::from_utf8_lossy(&def.label)),
            glib::markup_escape_text(&text(&color_bytes(PAL_FG_SUBTLE))),
            glib::markup_escape_text(&text(where_))
        );
        if let Some(label) = item.child().and_then(|c| c.downcast::<gtk4::Label>().ok()) {
            label.set_markup(&markup);
        }
    });
    factory
}

/// The keys of the filter: Escape closes the picker, the arrows move in the list
fn filter_keys(dlg: &AppDialog, list: &gtk4::ListView, selection: &gtk4::SingleSelection) -> gtk4::EventControllerKey {
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    keys.connect_key_pressed(glib::clone!(
        #[weak]
        dlg,
        #[weak]
        list,
        #[weak]
        selection,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |_, keyval, _, _| {
            // Escape closes the picker (the search entry would only clear its text)
            if keyval == gdk::Key::Escape {
                dlg.response(ResponseType::Cancel);
                return glib::Propagation::Stop;
            }
            let delta = match keyval {
                gdk::Key::Down | gdk::Key::KP_Down => 1,
                gdk::Key::Up | gdk::Key::KP_Up => -1,
                gdk::Key::Page_Down | gdk::Key::KP_Page_Down => 10,
                gdk::Key::Page_Up | gdk::Key::KP_Page_Up => -10,
                _ => return glib::Propagation::Proceed,
            };
            move_selection(&selection, &list, delta);
            glib::Propagation::Stop
        }
    ));
    keys
}

/// The list of tasks (copied) of project, chosen (if any) selected first;
/// run is called with the one chosen (`app` the application's data)
pub fn task_picker_show(
    app: App,
    project: &[u8],
    tasks: &[TaskDef],
    chosen: Option<&TaskDef>,
    run: impl Fn(App, &TaskDef, &[u8]) + 'static,
) {
    let Some(window) = app.frame.window.get() else { return };
    if dialog::is_open(&window) {
        return;
    }
    let run: Run = Rc::new(run);
    let project = project.to_owned();
    let store = gio::ListStore::new::<TaskChoice>();
    let mut selected: u32 = 0;
    for (i, def) in tasks.iter().enumerate() {
        if task_def_equal(Some(def), chosen) {
            selected = i as u32;
        }
        store.append(&TaskChoice::new(def));
    }

    let title = g::printf_strs(&tr("Run a Task of %s"), &[g::basename(&project)]);
    let dlg = AppDialog::new(Some(&text(&title)), Some(&window));
    dlg.add_button(&tr("_Cancel"), ResponseType::Cancel);
    dlg.add_button(&tr("_Run"), RESPONSE_RUN);
    dlg.set_width(520);
    dlg.set_default_response(RESPONSE_RUN);
    let area = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    area.set_margin_top(14);
    area.set_margin_bottom(14);
    area.set_margin_start(16);
    area.set_margin_end(16);
    dlg.content_area().append(&area);

    let entry = gtk4::SearchEntry::new();
    entry.set_placeholder_text(Some(&tr("Filter the tasks")));
    // The filter text, lower case
    let needle: Rc<RefCell<String>> = Rc::default();
    let filter = gtk4::CustomFilter::new(glib::clone!(
        #[strong]
        needle,
        move |item| {
            let needle = needle.borrow();
            if needle.is_empty() {
                return true;
            }
            let Some(def) = item.downcast_ref::<TaskChoice>().map(TaskChoice::def) else { return false };
            holds(&def.label, &needle) || def.detail.as_ref().is_some_and(|d| holds(d, &needle))
        }
    ));
    let filtered = gtk4::FilterListModel::new(Some(store), Some(filter.clone()));
    let selection = gtk4::SingleSelection::new(Some(filtered));
    let list = gtk4::ListView::new(Some(selection.clone()), Some(factory(project.clone())));

    entry.connect_search_changed(glib::clone!(
        #[weak]
        list,
        #[weak]
        selection,
        move |entry| {
            needle.replace(text(&g::utf8_strdown(entry.text().as_bytes())));
            filter.changed(gtk4::FilterChange::Different);
            if selection.n_items() > 0 {
                selection.set_selected(0);
                list.scroll_to(0, gtk4::ListScrollFlags::NONE, None);
            }
        }
    ));
    entry.connect_activate(glib::clone!(
        #[weak]
        dlg,
        #[weak]
        selection,
        #[strong]
        project,
        #[strong]
        run,
        move |_| {
            run_selected(app, &dlg, &selection, &project, &run);
        }
    ));
    entry.add_controller(filter_keys(&dlg, &list, &selection));
    area.append(&entry);

    list.connect_activate(glib::clone!(
        #[weak]
        dlg,
        #[weak]
        selection,
        #[strong]
        project,
        #[strong]
        run,
        move |_, position| {
            selection.set_selected(position);
            run_selected(app, &dlg, &selection, &project, &run);
        }
    ));
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_size_request(-1, 280);
    scroll.set_child(Some(&list));
    scroll.add_css_class("dialog-list");
    scroll.set_margin_top(6);
    area.append(&scroll);

    let where_ = g::printf_strs(&tr("In %s"), &[&project]);
    let note = gtk4::Label::new(Some(&text(&where_)));
    note.add_css_class("dim-label");
    note.set_xalign(0.0);
    note.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    note.set_margin_top(4);
    area.append(&note);

    selection.set_selected(selected);
    dlg.connect_response(glib::clone!(
        #[weak]
        selection,
        move |dlg, response| {
            if response == RESPONSE_RUN {
                run_selected(app, dlg, &selection, &project, &run);
                return;
            }
            dlg.destroy();
        }
    ));
    dlg.present();
    entry.grab_focus();
    list.scroll_to(selected, gtk4::ListScrollFlags::NONE, None);
}
