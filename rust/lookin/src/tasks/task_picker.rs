//! Shift+F7: the tasks of a project in an AppDialog (src/tasks/task_picker.h),
//! filtered as you type (label and command), Up / Down / Page Up / Page
//! Down from the field, Enter runs the selected one, Escape closes.
//!
//! Written on the C API of GTK, as the C was; its items are a GObject type
//! of glib-rs (TaskChoice).

use crate::core::app_types::AppData;
use crate::gettext::tr;
use crate::tasks::task_def::{task_def_copy, task_def_equal, task_def_free, TaskDef};
use crate::theme::palette::{palette_color, PAL_FG_SUBTLE};
use crate::widgets::dialog::{app_dialog_add_button, app_dialog_destroy, app_dialog_get_content_area,
                             app_dialog_is_open, app_dialog_new_empty, app_dialog_present, app_dialog_response,
                             app_dialog_set_default_response, app_dialog_set_width};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::translate::{from_glib_borrow, Borrowed, IntoGlib, IntoGlibPtr};
use gtk4::pango::ffi as pango;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;

const RESPONSE_RUN: c_int = 1;
const APP_RESPONSE_CANCEL: c_int = -6;

mod imp {
    use super::*;

    pub struct TaskChoice {
        /// owned
        pub(super) def: Cell<*mut TaskDef>,
    }

    impl Default for TaskChoice {
        fn default() -> Self {
            TaskChoice { def: Cell::new(null_mut()) }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TaskChoice {
        const NAME: &'static str = "TaskChoice";
        type Type = super::TaskChoice;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for TaskChoice {
        fn dispose(&self) {
            // SAFETY: a TaskDef of task_def_copy(), owned
            unsafe { task_def_free(self.def.replace(null_mut())) };
        }
    }
}

glib::wrapper! {
    pub struct TaskChoice(ObjectSubclass<imp::TaskChoice>);
}

/// The TaskDef of a TaskChoice (alive as long as it)
unsafe fn def_of(item: *mut c_void) -> *mut TaskDef {
    let obj: Borrowed<TaskChoice> = from_glib_borrow(item as *mut <TaskChoice as glib::object::ObjectType>::GlibType);
    obj.imp().def.get()
}

fn choice_type() -> gffi::GType {
    use glib::prelude::StaticType;
    TaskChoice::static_type().into_glib()
}

/// TaskPickerRun: what the chosen task does, def among the tasks of project
pub type TaskPickerRun = Option<unsafe extern "C" fn(app: *mut AppData, def: *const TaskDef, project: *const c_char)>;

struct Picker {
    app: *mut AppData,
    project: *mut c_char,
    run: TaskPickerRun,
    dialog: *mut Widget,
    entry: *mut Widget,
    list: *mut Widget,
    store: *mut gio::GListStore,
    filter: *mut gtk::GtkCustomFilter,
    filtered: *mut gtk::GtkFilterListModel,
    selection: *mut gtk::GtkSingleSelection,
    /// filter text, lower case
    needle: *mut c_char,
}

/// An extern "C" callback of any signature as the GCallback g_signal_connect_data() takes
macro_rules! callback {
    ($f:expr, $t:ty) => {
        Some(std::mem::transmute::<$t, unsafe extern "C" fn()>($f))
    };
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: Option<unsafe extern "C" fn()>, data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), handler, data, None, 0);
}

unsafe extern "C" fn picker_free(data: *mut c_void) {
    let p = Box::from_raw(data as *mut Picker);
    if !p.store.is_null() {
        gobject::g_object_unref(p.store.cast());
    }
    gffi::g_free(p.project.cast());
    gffi::g_free(p.needle.cast());
}

/// text holds the needle, both lower case
unsafe fn holds(text: *const c_char, needle: *const c_char) -> bool {
    let low = gffi::g_utf8_strdown(text, -1);
    let found = !libc::strstr(low, needle).is_null();
    gffi::g_free(low.cast());
    found
}

unsafe extern "C" fn filter_func(item: *mut gobject::GObject, data: *mut c_void) -> Gboolean {
    let p = &*(data as *const Picker);
    if p.needle.is_null() || *p.needle == 0 {
        return 1;
    }
    let def = &*def_of(item.cast());
    let found = holds(def.label, p.needle) || (!def.detail.is_null() && holds(def.detail, p.needle));
    found as Gboolean
}

unsafe extern "C" fn on_search_changed(entry: *mut gtk::GtkSearchEntry, data: *mut c_void) {
    let p = &mut *(data as *mut Picker);
    gffi::g_free(p.needle.cast());
    p.needle = gffi::g_utf8_strdown(gtk::gtk_editable_get_text(entry.cast()), -1);
    gtk::gtk_filter_changed(p.filter.cast(), gtk::GTK_FILTER_CHANGE_DIFFERENT);
    if gio::g_list_model_get_n_items(p.filtered.cast()) > 0 {
        gtk::gtk_single_selection_set_selected(p.selection, 0);
        gtk::gtk_list_view_scroll_to(p.list.cast(), 0, gtk::GTK_LIST_SCROLL_NONE, null_mut());
    }
}

unsafe fn run_selected(p: *mut Picker) {
    let item = gtk::gtk_single_selection_get_selected_item((*p).selection);
    if item.is_null() {
        return;
    }
    let app = (*p).app;
    let run = (*p).run;
    let def = task_def_copy(def_of(item.cast()));
    let project = gffi::g_strdup((*p).project);
    app_dialog_destroy((*p).dialog.cast()); // frees p
    if let Some(run) = run {
        run(app, def, project);
    }
    task_def_free(def);
    gffi::g_free(project.cast());
}

unsafe extern "C" fn on_response(dialog: *mut c_void, response: c_int, data: *mut c_void) {
    if response == RESPONSE_RUN {
        run_selected(data as *mut Picker);
        return;
    }
    app_dialog_destroy(dialog);
}

unsafe extern "C" fn on_activate_row(_view: *mut gtk::GtkListView, position: c_uint, data: *mut c_void) {
    let p = data as *mut Picker;
    gtk::gtk_single_selection_set_selected((*p).selection, position);
    run_selected(p);
}

unsafe extern "C" fn on_entry_activate(_entry: *mut gtk::GtkSearchEntry, data: *mut c_void) {
    run_selected(data as *mut Picker);
}

unsafe extern "C" fn on_entry_key(_ctrl: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                  _state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    let p = &*(data as *const Picker);
    // Escape closes the picker (the search entry would only clear its text)
    if keyval == gdk::GDK_KEY_Escape as c_uint {
        app_dialog_response(p.dialog.cast(), APP_RESPONSE_CANCEL);
        return 1;
    }
    let delta: c_int = match keyval as c_int {
        gdk::GDK_KEY_Down | gdk::GDK_KEY_KP_Down => 1,
        gdk::GDK_KEY_Up | gdk::GDK_KEY_KP_Up => -1,
        gdk::GDK_KEY_Page_Down | gdk::GDK_KEY_KP_Page_Down => 10,
        gdk::GDK_KEY_Page_Up | gdk::GDK_KEY_KP_Page_Up => -10,
        _ => return 0,
    };
    let n = gio::g_list_model_get_n_items(p.filtered.cast());
    if n == 0 {
        return 1;
    }
    let cur = gtk::gtk_single_selection_get_selected(p.selection);
    let next = if cur == gtk::GTK_INVALID_LIST_POSITION { 0 } else { (cur as c_int + delta).clamp(0, n as c_int - 1) };
    gtk::gtk_single_selection_set_selected(p.selection, next as c_uint);
    gtk::gtk_list_view_scroll_to(p.list.cast(), next as c_uint, gtk::GTK_LIST_SCROLL_NONE, null_mut());
    1
}

unsafe extern "C" fn on_choice_setup(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                                     _data: *mut c_void) {
    let label = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(label.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(label.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_margin_start(label, 6);
    gtk::gtk_widget_set_margin_end(label, 6);
    gtk::gtk_list_item_set_child(item, label);
}

unsafe extern "C" fn on_choice_bind(_f: *mut gtk::GtkSignalListItemFactory, item: *mut gtk::GtkListItem,
                                    data: *mut c_void) {
    let project = data as *const c_char;
    let def = &*def_of(gtk::gtk_list_item_get_item(item).cast());
    // A named task's command; the folder when it is not the project's
    let where_ = if !def.detail.is_null() {
        def.detail as *const c_char
    } else if gffi::g_strcmp0(def.dir, project) != 0 {
        def.dir
    } else {
        c"".as_ptr()
    };
    let markup = gffi::g_markup_printf_escaped(c"<b>%s</b>  <span foreground=\"%s\">%s</span>".as_ptr(), def.label,
                                               palette_color(PAL_FG_SUBTLE as c_int), where_);
    gtk::gtk_label_set_markup(gtk::gtk_list_item_get_child(item).cast(), markup);
    gffi::g_free(markup.cast());
}

type SearchHandler = unsafe extern "C" fn(*mut gtk::GtkSearchEntry, *mut c_void);
type KeyHandler = unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType,
                                       *mut c_void) -> Gboolean;
type FactoryHandler = unsafe extern "C" fn(*mut gtk::GtkSignalListItemFactory, *mut gtk::GtkListItem, *mut c_void);
type ActivateHandler = unsafe extern "C" fn(*mut gtk::GtkListView, c_uint, *mut c_void);
type ResponseHandler = unsafe extern "C" fn(*mut c_void, c_int, *mut c_void);

/// The list of tasks (TaskDef*, copied) of project, chosen (may be NULL)
/// selected first; run is called with the one chosen
///
/// # Safety
/// `app` is the application's data; `project` a C string; `tasks` a
/// GPtrArray of TaskDef*; `chosen` NULL or a TaskDef.
#[no_mangle]
pub unsafe extern "C" fn task_picker_show(app: *mut AppData, project: *const c_char,
                                          tasks: *const crate::glib::GPtrArray, chosen: *const TaskDef,
                                          run: TaskPickerRun) {
    if (*app).window.is_null() || app_dialog_is_open((*app).window.cast()) != 0 {
        return;
    }
    let store = gio::g_list_store_new(choice_type());
    let mut selected: c_uint = 0;
    for (i, &def) in crate::glib::ptr_array_items::<TaskDef>(tasks).iter().enumerate() {
        let obj: TaskChoice = glib::Object::new();
        obj.imp().def.set(task_def_copy(def));
        if task_def_equal(obj.imp().def.get(), chosen) != 0 {
            selected = i as c_uint;
        }
        let c: *mut gobject::GObject =
            IntoGlibPtr::<*mut <TaskChoice as glib::object::ObjectType>::GlibType>::into_glib_ptr(obj).cast();
        gio::g_list_store_append(store, c);
        gobject::g_object_unref(c);
    }
    let p = Box::into_raw(Box::new(Picker { app, project: gffi::g_strdup(project), run, dialog: null_mut(),
                                            entry: null_mut(), list: null_mut(), store, filter: null_mut(),
                                            filtered: null_mut(), selection: null_mut(), needle: null_mut() }));
    let q = &mut *p;

    let base = gffi::g_path_get_basename(project);
    let title = gffi::g_strdup_printf(tr("Run a Task of %s").as_ptr(), base);
    gffi::g_free(base.cast());
    q.dialog = app_dialog_new_empty(title, (*app).window.cast());
    app_dialog_add_button(q.dialog.cast(), tr("_Cancel").as_ptr(), APP_RESPONSE_CANCEL);
    app_dialog_add_button(q.dialog.cast(), tr("_Run").as_ptr(), RESPONSE_RUN);
    gffi::g_free(title.cast());
    app_dialog_set_width(q.dialog.cast(), 520);
    app_dialog_set_default_response(q.dialog.cast(), RESPONSE_RUN);
    let area = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_margin_top(area, 14);
    gtk::gtk_widget_set_margin_bottom(area, 14);
    gtk::gtk_widget_set_margin_start(area, 16);
    gtk::gtk_widget_set_margin_end(area, 16);
    gtk::gtk_box_append(app_dialog_get_content_area(q.dialog.cast()).cast(), area);

    q.entry = gtk::gtk_search_entry_new();
    gtk::gtk_search_entry_set_placeholder_text(q.entry.cast(), tr("Filter the tasks").as_ptr());
    connect(q.entry.cast(), c"search-changed", callback!(on_search_changed, SearchHandler), p.cast());
    connect(q.entry.cast(), c"activate", callback!(on_entry_activate, SearchHandler), p.cast());
    let keys = gtk::gtk_event_controller_key_new();
    gtk::gtk_event_controller_set_propagation_phase(keys, gtk::GTK_PHASE_CAPTURE);
    connect(keys.cast(), c"key-pressed", callback!(on_entry_key, KeyHandler), p.cast());
    gtk::gtk_widget_add_controller(q.entry, keys);
    gtk::gtk_box_append(area.cast(), q.entry);

    q.filter = gtk::gtk_custom_filter_new(Some(filter_func), p.cast(), None);
    q.filtered = gtk::gtk_filter_list_model_new(gobject::g_object_ref(store.cast()).cast(), q.filter.cast());
    q.selection = gtk::gtk_single_selection_new(q.filtered.cast());
    let factory = gtk::gtk_signal_list_item_factory_new();
    connect(factory.cast(), c"setup", callback!(on_choice_setup, FactoryHandler), null_mut());
    connect(factory.cast(), c"bind", callback!(on_choice_bind, FactoryHandler), q.project.cast());
    q.list = gtk::gtk_list_view_new(q.selection.cast(), factory);
    connect(q.list.cast(), c"activate", callback!(on_activate_row, ActivateHandler), p.cast());
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_widget_set_size_request(scroll, -1, 280);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), q.list);
    gtk::gtk_widget_add_css_class(scroll, c"dialog-list".as_ptr());
    gtk::gtk_widget_set_margin_top(scroll, 6);
    gtk::gtk_box_append(area.cast(), scroll);

    let where_ = gffi::g_strdup_printf(tr("In %s").as_ptr(), project);
    let note = gtk::gtk_label_new(where_);
    gffi::g_free(where_.cast());
    gtk::gtk_widget_add_css_class(note, c"dim-label".as_ptr());
    gtk::gtk_label_set_xalign(note.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(note.cast(), pango::PANGO_ELLIPSIZE_MIDDLE);
    gtk::gtk_widget_set_margin_top(note, 4);
    gtk::gtk_box_append(area.cast(), note);

    gtk::gtk_single_selection_set_selected(q.selection, selected);
    connect(q.dialog.cast(), c"response", callback!(on_response, ResponseHandler), p.cast());
    gobject::g_object_set_data_full(q.dialog.cast(), c"task-picker".as_ptr(), p.cast(), Some(picker_free));
    app_dialog_present(q.dialog.cast());
    gtk::gtk_widget_grab_focus(q.entry);
    gtk::gtk_list_view_scroll_to(q.list.cast(), selected, gtk::GTK_LIST_SCROLL_NONE, null_mut());
}
