//! The Diagnostics tab: what is missing on this computer
//! (src/chrome/diagnostics_tab.h).
//!
//! Written on the C API of GTK, as the C was; the rows of the list are a
//! GObject subclass of the C type name (DiagRow).

use crate::code::code_symbol::{code_lang_family, code_lang_from_name, code_lang_name};
use crate::code::lsp_config::{lsp_config_command_lines, lsp_config_key};
use crate::core::app_events::{app_emit, app_layout_begin, app_notice, APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_paths::app_config_dir;
use crate::core::app_types::{AppData, VirtualLayout};
use crate::core::diagnostics::{
    diagnostics_add_info, diagnostics_add_lang_server, diagnostics_build_tool_of, diagnostics_check_local,
    diagnostics_family, diagnostics_find, diagnostics_install_command, diagnostics_items, diagnostics_items_empty,
    diagnostics_local_family, diagnostics_os_name, diagnostics_remote_apply, diagnostics_remote_command, DiagItem,
};
use crate::core::ssh_session::{ssh_exec_async, ssh_session_destination, ssh_session_transport, SshTarget};
use crate::core::vfs::vfs_is_remote;
use crate::explorer::remote_store::{
    remote_find_by_id, remote_get_active_machine, remote_machine_list, remote_machine_target, RemoteMachine,
};
use crate::gettext::{ntr, tr_static, N_};
use crate::git::git_tab::git_tab_page;
#[cfg(have_vte)]
use crate::terminal::terminal::terminal_open_typed;
use crate::theme::icons::{icon_button_new, icon_image_new, icon_label_new};
use crate::theme::theme::theme_add_css;
use crate::widgets::focus_route::{focus_route_return, focus_route_return_target};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::glib::subclass::prelude::*;
use gtk4::glib::translate::{from_glib_borrow, Borrowed, IntoGlib, IntoGlibPtr};
use gtk4::pango::ffi as pango;
use std::cell::UnsafeCell;
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
type CPtrArray = crate::glib::GPtrArray;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const PAGE_KEY: &CStr = c"lookin-diagnostics-tab";
const ROW_KEY: &CStr = c"lookin-diagnostics-row";
const LANG_SCAN_MAX: c_uint = 2000; // entries of the folder read to find its languages

// DiagSection
const SECTION_CONNECTION: c_int = 0;
const SECTION_BUILT_IN: c_int = 1;
const SECTION_COMPILERS: c_int = 3;
const SECTION_LANG_SERVERS: c_int = 4;
// DiagFamily
const FAMILY_UNKNOWN: c_int = 0;
const FAMILY_APT: c_int = 1;
const FAMILY_DNF: c_int = 2;
const FAMILY_PACMAN: c_int = 3;
const FAMILY_ZYPPER: c_int = 4;
const FAMILY_APK: c_int = 5;
const FAMILY_BREW: c_int = 6;
// SshTransport
const TRANSPORT_OPENSSH: c_int = 0;
const TRANSPORT_OPENSSH_MUX: c_int = 1;
const TRANSPORT_LIBSSH: c_int = 2;
// CodeLang
const CODE_LANG_NONE: c_int = 0;
const CODE_LANG_C: c_int = 1;
const CODE_LANG_LAST: c_int = 27; // CODE_LANG_LATEX

const DOMAIN: &CStr = c"lookinfiles";

extern "C" {
    fn g_dgettext(domain: *const c_char, msgid: *const c_char) -> *const c_char;
    fn g_shell_quote(s: *const c_char) -> *mut c_char;
}

/// _() of a string marked elsewhere (N_)
unsafe fn gettext_of(s: *const c_char) -> *const c_char {
    g_dgettext(DOMAIN.as_ptr(), s)
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum RowKind {
    #[default]
    Header,
    Item,
    More,
}

/// A line of the list: a section title, a check, or the fold of a
/// section's other checks (language servers, compilers)
struct RowData {
    kind: RowKind,
    title: *mut c_char,    // section title, fold text
    item: *mut DiagItem,   // the check (owned by the tab's items)
    command: *mut c_char,  // install command, or NULL
    section: c_int,        // the section folded (ROW_MORE)
}

impl Default for RowData {
    fn default() -> Self {
        RowData { kind: RowKind::Header, title: null_mut(), item: null_mut(), command: null_mut(), section: 0 }
    }
}

impl Drop for RowData {
    fn drop(&mut self) {
        // SAFETY: strings of g_strdup(), owned
        unsafe {
            gffi::g_free(self.title.cast());
            gffi::g_free(self.command.cast());
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct DiagRow {
        pub(super) d: UnsafeCell<RowData>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for DiagRow {
        const NAME: &'static str = "DiagRow";
        type Type = super::DiagRow;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for DiagRow {}
}

glib::wrapper! {
    pub struct DiagRow(ObjectSubclass<imp::DiagRow>);
}

/// The data of a DiagRow (alive as long as it)
unsafe fn row_of<'a>(row: *mut c_void) -> &'a mut RowData {
    let obj: Borrowed<DiagRow> = from_glib_borrow(row as *mut <DiagRow as glib::object::ObjectType>::GlibType);
    &mut *obj.imp().d.get()
}

fn row_type() -> gffi::GType {
    use glib::prelude::StaticType;
    DiagRow::static_type().into_glib()
}

/// A new row (one reference, the caller's)
unsafe fn row_new(kind: RowKind, title: *const c_char, item: *mut DiagItem, family: c_int) -> *mut gobject::GObject {
    let obj: DiagRow = glib::Object::new();
    let d = &mut *obj.imp().d.get();
    d.kind = kind;
    d.title = gffi::g_strdup(title);
    d.item = item;
    if !item.is_null() {
        d.command = diagnostics_install_command(item, family);
    }
    let p: *mut <DiagRow as glib::object::ObjectType>::GlibType = obj.into_glib_ptr();
    p.cast()
}

struct DiagTab {
    app: *mut AppData,
    page: *mut Widget,     // the notebook page (app->diagnostics_page)
    label: *mut Widget,    // tab label (owned ref: kept while the page is detached)
    info: *mut Widget,     // header: the system and its package manager
    machines: *mut Widget, // GtkDropDown: this computer, then the remote machines
    machine_ids: *mut gffi::GPtrArray, // RemoteMachine ids of the dropdown after its first entry
    machine_id: *mut c_char, // the machine checked, NULL: this computer
    cancel: *mut gio::GCancellable, // cancelled with the tab
    list: *mut Widget,     // GtkListView
    store: *mut gio::GListStore, // DiagRow
    items: *mut CPtrArray, // DiagItem of the last checks, or NULL
    relevant: *mut gffi::GHashTable, // ids of the language servers and compilers of the folder's languages
    family: c_int,
    unfolded: c_uint,      // bits (1 << DiagSection) of the sections whose other checks are shown
    busy: bool,
    select_id: *mut c_char, // check to select once the checks are done, or NULL
    generation: c_uint,    // bumped by each check: older results are dropped
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void) -> std::ffi::c_ulong {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0)
}

type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type FactoryHandler = unsafe extern "C" fn(*mut gtk::GtkSignalListItemFactory, *mut gtk::GtkListItem, *mut c_void);
type NotifyHandler = unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, *mut c_void);
type GestureHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, c_double, c_double, *mut c_void);

unsafe fn ensure_css() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    theme_add_css(
        c".diagnostics { background-color: @bg_view; }\
.diagnostics .diag-header { padding: 4px 10px; color: @fg; }\
.diagnostics .diag-info { color: @fg_subtle; font-size: @size_small; }\
.diagnostics .diag-section { color: @fg_strong; font-weight: bold; padding: 10px 2px 2px 2px; }\
.diagnostics .diag-feature { color: @fg_text; }\
.diagnostics .diag-detail { color: @fg_subtle; font-size: @size_small; }\
.diagnostics .diag-command { font-family: @font_code; font-size: @size_code; color: @fg_text;  background-color: @bg_block; border-radius: 4px; padding: 2px 6px; }\
.diagnostics .diag-ok { color: @success; }\
.diagnostics .diag-missing { color: @warning; }\
.diagnostics listview { background: none; }\
.diagnostics listview row { padding: 3px 10px; }"
            .as_ptr(),
    );
}

unsafe fn tab_state(app: *mut AppData) -> *mut DiagTab {
    if !app.is_null() && !(*app).diagnostics_page.is_null() {
        gobject::g_object_get_data((*app).diagnostics_page.cast(), PAGE_KEY.as_ptr()).cast()
    } else {
        null_mut()
    }
}

/// "ctags / universal-ctags"
unsafe fn programs_text(programs: *mut *mut c_char) -> *mut c_char {
    if programs.is_null() {
        gffi::g_strdup(c"".as_ptr())
    } else {
        gffi::g_strjoinv(c" / ".as_ptr(), programs)
    }
}

/// The second line of a check: what was found, or why it is missing
unsafe fn detail_text(row: &RowData) -> *mut c_char {
    let item = &*row.item;
    if item.checked == 0 {
        return gffi::g_strdup(tr_static("Checking…"));
    }
    if !item.found.is_null() {
        return gffi::g_strdup(item.found);
    }
    if item.section == SECTION_BUILT_IN {
        return gffi::g_strdup(if !row.command.is_null() {
            tr_static("Not in this build: install the package below, then build again")
        } else {
            tr_static("Not in this build")
        });
    }
    if gffi::g_strcmp0(item.id, c"jupyter".as_ptr()) == 0 {
        return gffi::g_strdup(tr_static("Python cannot import jupyter_client and ipykernel (a project's virtual environment needs them too)"));
    }
    let programs = programs_text(item.programs);
    let text = if !row.command.is_null() {
        crate::glib::g_strdup_printf(tr_static("Not found: %s"), programs)
    } else {
        crate::glib::g_strdup_printf(tr_static("Not found: %s (no install command known for this system)"), programs)
    };
    gffi::g_free(programs.cast());
    text
}

unsafe extern "C" fn on_copy_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let st = data as *mut DiagTab;
    let row = gobject::g_object_get_data(button.cast(), ROW_KEY.as_ptr());
    if row.is_null() || row_of(row).command.is_null() {
        return;
    }
    let command = row_of(row).command;
    gdk::gdk_clipboard_set_text(gtk::gtk_widget_get_clipboard(button.cast()), command);
    let text = crate::glib::g_strdup_printf(tr_static("Copied: %s"), command);
    app_notice((*st).app, text, FALSE);
    gffi::g_free(text.cast());
}

/// What to type in a new terminal of the workspace to run command on the
/// machine checked: the command itself when the terminals open there, an ssh
/// line from this computer; NULL when the terminals open on another machine
unsafe fn typed_command(st: *mut DiagTab, command: *const c_char) -> *mut c_char {
    let active = remote_get_active_machine((*st).app);
    if gffi::g_strcmp0(if active.is_null() { null() } else { (*active).id }, (*st).machine_id) == 0 {
        return gffi::g_strdup(command);
    }
    if !active.is_null() {
        return null_mut();
    }
    let rm = remote_find_by_id((*st).app, (*st).machine_id);
    if rm.is_null() {
        return null_mut();
    }
    let target = remote_machine_target(rm);
    let mut s: Vec<u8> = b"ssh -t".to_vec();
    if target.port > 0 && target.port != 22 {
        s.extend_from_slice(format!(" -p {}", target.port).as_bytes());
    }
    if !target.identity_file.is_null() && *target.identity_file != 0 {
        let q = crate::glib::take(g_shell_quote(target.identity_file)).unwrap_or_default();
        s.extend_from_slice(b" -i ");
        s.extend_from_slice(&q);
    }
    let dest = ssh_session_destination(&target);
    let q_dest = crate::glib::take(g_shell_quote(dest)).unwrap_or_default();
    let q_command = crate::glib::take(g_shell_quote(command)).unwrap_or_default();
    s.push(b' ');
    s.extend_from_slice(&q_dest);
    s.push(b' ');
    s.extend_from_slice(&q_command);
    gffi::g_free(dest.cast());
    crate::glib::strdup(&s)
}

unsafe extern "C" fn on_terminal_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let st = data as *mut DiagTab;
    let row = gobject::g_object_get_data(button.cast(), ROW_KEY.as_ptr());
    if row.is_null() || row_of(row).command.is_null() {
        return;
    }
    let text = typed_command(st, row_of(row).command);
    #[cfg(have_vte)]
    if !text.is_null() {
        terminal_open_typed((*st).app, text);
    }
    gffi::g_free(text.cast());
}

unsafe extern "C" fn on_more_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let st = data as *mut DiagTab;
    let row = gobject::g_object_get_data(button.cast(), ROW_KEY.as_ptr());
    if row.is_null() {
        return;
    }
    (*st).unfolded ^= 1u32 << row_of(row).section;
    fill_store(st);
}

unsafe fn box_child(b: *mut Widget, key: &CStr) -> *mut Widget {
    gobject::g_object_get_data(b.cast(), key.as_ptr()).cast()
}

/// Row widget: [icon] feature / detail ... command [Copy]; a section title;
/// or the fold button
unsafe extern "C" fn on_setup(_f: *mut gtk::GtkSignalListItemFactory, li: *mut gtk::GtkListItem, data: *mut c_void) {
    let b = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    // One icon per state, the state's own shown
    const ICONS: [&CStr; 3] = [c"view-more", c"object-select", c"dialog-warning"];
    const CLASSES: [&CStr; 3] = [c"diag-detail", c"diag-ok", c"diag-missing"];
    for i in 0..ICONS.len() {
        let icon = icon_image_new(ICONS[i].as_ptr());
        gtk::gtk_widget_add_css_class(icon, CLASSES[i].as_ptr());
        gtk::gtk_widget_set_valign(icon, gtk::GTK_ALIGN_CENTER);
        gtk::gtk_box_append(b.cast(), icon);
        gobject::g_object_set_data(b.cast(), ICONS[i].as_ptr(), icon.cast());
    }
    let texts = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_hexpand(texts, TRUE);
    let feature = gtk::gtk_label_new(null());
    gtk::gtk_label_set_xalign(feature.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(feature.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_box_append(texts.cast(), feature);
    let detail = gtk::gtk_label_new(null());
    gtk::gtk_widget_add_css_class(detail, c"diag-detail".as_ptr());
    gtk::gtk_label_set_xalign(detail.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(detail.cast(), pango::PANGO_ELLIPSIZE_MIDDLE);
    gtk::gtk_box_append(texts.cast(), detail);
    gtk::gtk_box_append(b.cast(), texts);
    let command = gtk::gtk_label_new(null());
    gtk::gtk_widget_add_css_class(command, c"diag-command".as_ptr());
    gtk::gtk_label_set_selectable(command.cast(), TRUE);
    gtk::gtk_widget_set_focusable(command, FALSE);
    gtk::gtk_label_set_ellipsize(command.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_valign(command, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_box_append(b.cast(), command);
    let copy = gtk::gtk_button_new_with_label(tr_static("Copy"));
    gtk::gtk_widget_set_tooltip_text(copy, tr_static("Copy the Install Command"));
    gtk::gtk_widget_set_valign(copy, gtk::GTK_ALIGN_CENTER);
    connect(copy.cast(), c"clicked", on_copy_clicked as ClickedHandler as *const (), data);
    gtk::gtk_box_append(b.cast(), copy);
    let term = gtk::gtk_button_new_with_label(tr_static("Open in Terminal"));
    gtk::gtk_widget_set_valign(term, gtk::GTK_ALIGN_CENTER);
    connect(term.cast(), c"clicked", on_terminal_clicked as ClickedHandler as *const (), data);
    gtk::gtk_box_append(b.cast(), term);
    gobject::g_object_set_data(b.cast(), c"terminal".as_ptr(), term.cast());
    let more = gtk::gtk_button_new_with_label(c"".as_ptr());
    gtk::gtk_button_set_has_frame(more.cast(), FALSE);
    connect(more.cast(), c"clicked", on_more_clicked as ClickedHandler as *const (), data);
    gtk::gtk_box_append(b.cast(), more);
    gobject::g_object_set_data(b.cast(), c"feature".as_ptr(), feature.cast());
    gobject::g_object_set_data(b.cast(), c"detail".as_ptr(), detail.cast());
    gobject::g_object_set_data(b.cast(), c"command".as_ptr(), command.cast());
    gobject::g_object_set_data(b.cast(), c"copy".as_ptr(), copy.cast());
    gobject::g_object_set_data(b.cast(), c"more".as_ptr(), more.cast());
    gtk::gtk_list_item_set_child(li, b);
}

unsafe extern "C" fn on_bind(_f: *mut gtk::GtkSignalListItemFactory, li: *mut gtk::GtkListItem, data: *mut c_void) {
    let rowp = gtk::gtk_list_item_get_item(li);
    let row = row_of(rowp.cast());
    let b = gtk::gtk_list_item_get_child(li);
    let icon_wait = box_child(b, c"view-more");
    let icon_ok = box_child(b, c"object-select");
    let icon_missing = box_child(b, c"dialog-warning");
    let feature = box_child(b, c"feature");
    let detail = box_child(b, c"detail");
    let command = box_child(b, c"command");
    let copy = box_child(b, c"copy");
    let term = box_child(b, c"terminal");
    let more = box_child(b, c"more");
    let is_item = row.kind == RowKind::Item;
    gtk::gtk_list_item_set_selectable(li, is_item as Gboolean);
    gtk::gtk_list_item_set_activatable(li, FALSE);
    let item = row.item;
    let checked = is_item && (*item).checked != 0;
    gtk::gtk_widget_set_visible(icon_wait, (is_item && (*item).checked == 0) as Gboolean);
    gtk::gtk_widget_set_visible(icon_ok, (checked && !(*item).found.is_null()) as Gboolean);
    gtk::gtk_widget_set_visible(icon_missing, (checked && (*item).found.is_null()) as Gboolean);
    gtk::gtk_widget_set_visible(detail, is_item as Gboolean);
    gtk::gtk_widget_set_visible(feature, (row.kind != RowKind::More) as Gboolean);
    gtk::gtk_widget_set_visible(more, (row.kind == RowKind::More) as Gboolean);
    let has_command = is_item && !row.command.is_null();
    gtk::gtk_widget_set_visible(command, has_command as Gboolean);
    gtk::gtk_widget_set_visible(copy, has_command as Gboolean);
    gobject::g_object_set_data(copy.cast(), ROW_KEY.as_ptr(), rowp.cast());
    #[cfg(have_vte)]
    gtk::gtk_widget_set_visible(term, has_command as Gboolean);
    #[cfg(not(have_vte))]
    gtk::gtk_widget_set_visible(term, FALSE);
    gobject::g_object_set_data(term.cast(), ROW_KEY.as_ptr(), rowp.cast());
    gobject::g_object_set_data(more.cast(), ROW_KEY.as_ptr(), rowp.cast());
    if has_command {
        let typed = typed_command(data.cast(), row.command);
        gtk::gtk_widget_set_sensitive(term, (!typed.is_null()) as Gboolean);
        gtk::gtk_widget_set_tooltip_text(
            term,
            if !typed.is_null() {
                tr_static("Type the Install Command in a New Terminal (Not Run)")
            } else {
                tr_static("The terminals of this workspace open on another machine")
            },
        );
        gffi::g_free(typed.cast());
    }
    gtk::gtk_widget_remove_css_class(feature, c"diag-section".as_ptr());
    gtk::gtk_widget_remove_css_class(feature, c"diag-feature".as_ptr());
    if row.kind == RowKind::Header {
        gtk::gtk_widget_add_css_class(feature, c"diag-section".as_ptr());
        gtk::gtk_label_set_text(feature.cast(), row.title);
        return;
    }
    if row.kind == RowKind::More {
        gtk::gtk_button_set_label(more.cast(), row.title);
        return;
    }
    gtk::gtk_widget_add_css_class(feature, c"diag-feature".as_ptr());
    gtk::gtk_label_set_text(
        feature.cast(),
        if (*item).section == SECTION_LANG_SERVERS { (*item).feature } else { gettext_of((*item).feature) },
    );
    let text = detail_text(row);
    gtk::gtk_label_set_text(detail.cast(), text);
    gtk::gtk_widget_set_tooltip_text(detail, text);
    gffi::g_free(text.cast());
    gtk::gtk_label_set_text(command.cast(), if !row.command.is_null() { row.command } else { c"".as_ptr() });
    gtk::gtk_widget_set_tooltip_text(command, row.command);
}

fn section_title(section: c_int) -> *const c_char {
    match section {
        0 => tr_static("Connection"),
        1 => tr_static("Built In"),
        2 => tr_static("Programs"),
        3 => tr_static("Compilers and Build Tools"),
        4 => tr_static("Language Servers"),
        _ => c"".as_ptr(),
    }
}

/// A check shown without unfolding its section: any but a missing language
/// server or compiler that the folder's languages do not need
unsafe fn item_shown(st: *mut DiagTab, item: *const DiagItem) -> bool {
    if (*item).section != SECTION_LANG_SERVERS && (*item).section != SECTION_COMPILERS {
        return true;
    }
    !(*item).found.is_null()
        || (*item).checked == 0
        || (!(*st).relevant.is_null() && gffi::g_hash_table_contains((*st).relevant, (*item).id.cast()) != 0)
}

/// The fold of a section: "Show 3 other languages" / "Hide the other tools"
unsafe fn fold_text(section: c_int, unfolded: bool, hidden: c_uint) -> *mut c_char {
    if section == SECTION_COMPILERS {
        return if unfolded {
            gffi::g_strdup(tr_static("Hide the other tools"))
        } else {
            crate::glib::g_strdup_printf(ntr("Show %u other tool", "Show %u other tools", hidden as u64).as_ptr(), hidden)
        };
    }
    if unfolded {
        gffi::g_strdup(tr_static("Hide the other languages"))
    } else {
        crate::glib::g_strdup_printf(ntr("Show %u other language", "Show %u other languages", hidden as u64).as_ptr(), hidden)
    }
}

unsafe fn select_row(st: *mut DiagTab) {
    if (*st).select_id.is_null() {
        return;
    }
    let model: *mut gio::GListModel = (*st).store.cast();
    let n = gio::g_list_model_get_n_items(model);
    for i in 0..n {
        let row = gio::g_list_model_get_item(model, i);
        let r = row_of(row.cast());
        let matched = !r.item.is_null() && gffi::g_strcmp0((*r.item).id, (*st).select_id) == 0;
        gobject::g_object_unref(row.cast());
        if matched {
            gtk::gtk_list_view_scroll_to((*st).list.cast(), i, gtk::GTK_LIST_SCROLL_SELECT | gtk::GTK_LIST_SCROLL_FOCUS,
                                         null_mut());
            gffi::g_free((*st).select_id.cast());
            (*st).select_id = null_mut();
            return;
        }
    }
}

unsafe fn items_of<'a>(items: *mut CPtrArray) -> &'a [*mut DiagItem] {
    crate::glib::ptr_array_items(items)
}

unsafe fn append(st: *mut DiagTab, row: *mut gobject::GObject) {
    gio::g_list_store_append((*st).store, row.cast());
    gobject::g_object_unref(row.cast());
}

/// The rows of st->items: sections in order, the other language servers and
/// compilers folded
unsafe fn fill_store(st: *mut DiagTab) {
    gio::g_list_store_remove_all((*st).store);
    if (*st).items.is_null() {
        return;
    }
    // A folded check to select is unfolded to be seen
    let wanted = diagnostics_find((*st).items, (*st).select_id);
    if !wanted.is_null() && !item_shown(st, wanted) {
        (*st).unfolded |= 1u32 << (*wanted).section;
    }
    for section in SECTION_CONNECTION..=SECTION_LANG_SERVERS {
        let mut titled = false;
        let mut hidden: c_uint = 0;
        for &item in items_of((*st).items) {
            if (*item).section != section {
                continue;
            }
            if !item_shown(st, item) {
                hidden += 1;
                continue;
            }
            if !titled {
                append(st, row_new(RowKind::Header, section_title(section), null_mut(), (*st).family));
                titled = true;
            }
            append(st, row_new(RowKind::Item, null(), item, (*st).family));
        }
        if hidden == 0 {
            continue;
        }
        if !titled {
            append(st, row_new(RowKind::Header, section_title(section), null_mut(), (*st).family));
        }
        let unfolded = (*st).unfolded & (1u32 << section) != 0;
        let text = fold_text(section, unfolded, hidden);
        let more = row_new(RowKind::More, text, null_mut(), (*st).family);
        row_of(more.cast()).section = section;
        gffi::g_free(text.cast());
        append(st, more);
        if !unfolded {
            continue;
        }
        for &item in items_of((*st).items) {
            if (*item).section != section || item_shown(st, item) {
                continue;
            }
            append(st, row_new(RowKind::Item, null(), item, (*st).family));
        }
    }
    select_row(st);
}

// --- Checks, in a worker thread ---

struct CheckJob {
    page: *mut Widget, // owned ref
    generation: c_uint,
    config_ini: *mut c_char, // lsp.ini
    folder: *mut c_char,     // folder whose languages come first, or NULL
    items: *mut CPtrArray,   // result
    relevant: *mut gffi::GHashTable,
    family: c_int,
    os_name: *mut c_char,
}

unsafe extern "C" fn job_free(data: *mut c_void) {
    let job = Box::from_raw(data as *mut CheckJob);
    if !job.page.is_null() {
        gobject::g_object_unref(job.page.cast());
    }
    gffi::g_free(job.config_ini.cast());
    gffi::g_free(job.folder.cast());
    if !job.items.is_null() {
        gffi::g_ptr_array_unref(job.items.cast());
    }
    if !job.relevant.is_null() {
        gffi::g_hash_table_unref(job.relevant);
    }
    gffi::g_free(job.os_name.cast());
}

/// The language servers of every language (the C family once)
unsafe fn add_lang_servers(items: *mut CPtrArray, ini: *const c_char) {
    for lang in CODE_LANG_NONE + 1..=CODE_LANG_LAST {
        if code_lang_family(lang) == CODE_LANG_C && lang != CODE_LANG_C {
            continue;
        }
        let key = lsp_config_key(lang);
        if key.is_null() {
            continue;
        }
        let lines = lsp_config_command_lines(lang, ini);
        diagnostics_add_lang_server(items, key, code_lang_name(lang), lines);
        gffi::g_strfreev(lines);
    }
}

/// Ids of the language servers and compilers of the languages of dir's files
/// (dir and its subfolders, a bounded number of entries)
unsafe fn folder_languages(dir: *const c_char) -> *mut gffi::GHashTable {
    let ids = gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free), None);
    if dir.is_null() {
        return ids;
    }
    let dirs = gffi::g_ptr_array_new_with_free_func(Some(gffi::g_free));
    gffi::g_ptr_array_add(dirs, gffi::g_strdup(dir).cast());
    let mut seen: c_uint = 0;
    let mut d: c_uint = 0;
    while d < (*dirs).len && seen < LANG_SCAN_MAX {
        let gd = gffi::g_dir_open(*(*dirs).pdata.add(d as usize) as *const c_char, 0, null_mut());
        if gd.is_null() {
            d += 1;
            continue;
        }
        loop {
            if seen >= LANG_SCAN_MAX {
                break;
            }
            let name = gffi::g_dir_read_name(gd);
            if name.is_null() {
                break;
            }
            seen += 1;
            if *name == b'.' as c_char {
                continue;
            }
            if d == 0 {
                let path = gffi::g_build_filename(dir, name, null::<c_char>());
                if gffi::g_file_test(path, gffi::G_FILE_TEST_IS_DIR) != 0 {
                    gffi::g_ptr_array_add(dirs, path.cast());
                    continue;
                }
                gffi::g_free(path.cast());
            }
            let lang = code_lang_family(code_lang_from_name(name));
            let key = if lang != CODE_LANG_NONE { lsp_config_key(lang) } else { null() };
            if !key.is_null() {
                gffi::g_hash_table_add(ids, gffi::g_strconcat(c"lsp-".as_ptr(), key, null::<c_char>()).cast());
            }
            let tool = diagnostics_build_tool_of(name);
            if !tool.is_null() {
                gffi::g_hash_table_add(ids, gffi::g_strdup(tool).cast());
            }
        }
        gffi::g_dir_close(gd);
        d += 1;
    }
    gffi::g_ptr_array_unref(dirs);
    ids
}

unsafe extern "C" fn check_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                  _cancel: *mut gio::GCancellable) {
    let job = data as *mut CheckJob;
    (*job).items = diagnostics_items(FALSE);
    add_lang_servers((*job).items, (*job).config_ini);
    diagnostics_check_local((*job).items);
    (*job).relevant = folder_languages((*job).folder);
    (*job).family = diagnostics_local_family();
    let mut text: *mut c_char = null_mut();
    if gffi::g_file_get_contents(c"/etc/os-release".as_ptr(), (&mut text as *mut *mut c_char).cast(), null_mut(), null_mut()) != 0
        || gffi::g_file_get_contents(c"/usr/lib/os-release".as_ptr(), (&mut text as *mut *mut c_char).cast(), null_mut(), null_mut()) != 0
    {
        (*job).os_name = diagnostics_os_name(text);
    }
    gffi::g_free(text.cast());
    gio::g_task_return_boolean(task, TRUE);
}

fn family_name(family: c_int) -> *const c_char {
    match family {
        FAMILY_APT => c"apt".as_ptr(),
        FAMILY_DNF => c"dnf".as_ptr(),
        FAMILY_PACMAN => c"pacman".as_ptr(),
        FAMILY_ZYPPER => c"zypper".as_ptr(),
        FAMILY_APK => c"apk".as_ptr(),
        FAMILY_BREW => c"Homebrew".as_ptr(),
        _ => null(),
    }
}

unsafe fn set_info(st: *mut DiagTab, text: *const c_char) {
    gtk::gtk_label_set_text((*st).info.cast(), text);
    gtk::gtk_widget_set_tooltip_text((*st).info, text);
}

/// Header: "Ubuntu 24.04 LTS · apt · 3 missing"
unsafe fn show_info(st: *mut DiagTab, os_name: *const c_char) {
    let mut missing: c_uint = 0;
    if !(*st).items.is_null() {
        for &item in items_of((*st).items) {
            if (*item).found.is_null() && item_shown(st, item) {
                missing += 1;
            }
        }
    }
    let first = if !os_name.is_null() {
        os_name
    } else if (*st).machine_id.is_null() {
        tr_static("This computer")
    } else {
        tr_static("unknown system")
    };
    let mut s: Vec<u8> = CStr::from_ptr(first).to_bytes().to_vec();
    let manager = family_name((*st).family);
    if !manager.is_null() {
        s.extend_from_slice(" · ".as_bytes());
        s.extend_from_slice(CStr::from_ptr(manager).to_bytes());
    }
    s.extend_from_slice(" · ".as_bytes());
    if missing == 0 {
        s.extend_from_slice(CStr::from_ptr(tr_static("nothing missing")).to_bytes());
    } else {
        s.extend_from_slice(&crate::glib::printf_u(&ntr("%u missing", "%u missing", missing as u64), &[missing]));
    }
    let text = crate::glib::cstring(&s);
    set_info(st, text.as_ptr());
}

/// Show the results of the checks (the tab takes items and relevant)
unsafe fn show_results(st: *mut DiagTab, items: *mut CPtrArray, relevant: *mut gffi::GHashTable, family: c_int,
                       os_name: *const c_char) {
    (*st).busy = false;
    gio::g_list_store_remove_all((*st).store); // the rows point into the old items
    if !(*st).items.is_null() {
        gffi::g_ptr_array_unref((*st).items.cast());
    }
    (*st).items = items;
    if !(*st).relevant.is_null() {
        gffi::g_hash_table_unref((*st).relevant);
    }
    (*st).relevant = relevant;
    (*st).family = family;
    fill_store(st);
    show_info(st, os_name);
}

unsafe extern "C" fn on_checked(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let job = gio::g_task_get_task_data(res.cast()) as *mut CheckJob;
    let st = gobject::g_object_get_data((*job).page.cast(), PAGE_KEY.as_ptr()) as *mut DiagTab;
    if st.is_null() || (*job).generation != (*st).generation {
        return;
    }
    // With libssh the ssh program is not used: not missing
    let ssh = diagnostics_find((*job).items, c"ssh".as_ptr());
    if !ssh.is_null() && (*ssh).found.is_null() && ssh_session_transport(null()) == TRANSPORT_LIBSSH {
        (*ssh).found = gffi::g_strdup(tr_static("Not needed: remote machines use the built-in libssh"));
    }
    let items = std::mem::replace(&mut (*job).items, null_mut());
    let relevant = std::mem::replace(&mut (*job).relevant, null_mut());
    show_results(st, items, relevant, (*job).family, (*job).os_name);
}

// --- Checks of a remote machine: one command over its shared connection ---

fn transport_short(transport: c_int) -> *const c_char {
    match transport {
        TRANSPORT_LIBSSH => c"libssh".as_ptr(),
        TRANSPORT_OPENSSH_MUX => tr_static("OpenSSH (shared)"),
        TRANSPORT_OPENSSH => c"OpenSSH".as_ptr(),
        _ => c"OpenSSH".as_ptr(),
    }
}

fn transport_detail(transport: c_int) -> *const c_char {
    match transport {
        TRANSPORT_LIBSSH => tr_static("libssh (shared connection)"),
        TRANSPORT_OPENSSH_MUX => tr_static("OpenSSH (shared master connection)"),
        _ => tr_static("OpenSSH (separate connections)"),
    }
}

unsafe fn add_transport_item(items: *mut CPtrArray, transport: c_int) {
    diagnostics_add_info(items, SECTION_CONNECTION, c"ssh-transport".as_ptr(), N_(c"SSH transport").as_ptr(),
                         transport_detail(transport));
}

struct RemoteJob {
    page: *mut Widget, // owned ref
    generation: c_uint,
    items: *mut CPtrArray,
    name: *mut c_char, // the machine's name
    transport: c_int,
}

unsafe fn remote_job_free(job: *mut RemoteJob) {
    let job = Box::from_raw(job);
    if !job.page.is_null() {
        gobject::g_object_unref(job.page.cast());
    }
    if !job.items.is_null() {
        gffi::g_ptr_array_unref(job.items.cast());
    }
    gffi::g_free(job.name.cast());
}

unsafe extern "C" fn on_remote_checked(_status: c_int, out: *const c_char, err: *const c_char, error: *const c_void,
                                       data: *mut c_void) {
    let job = data as *mut RemoteJob;
    let st = gobject::g_object_get_data((*job).page.cast(), PAGE_KEY.as_ptr()) as *mut DiagTab;
    if st.is_null() || (*job).generation != (*st).generation || gio::g_cancellable_is_cancelled((*st).cancel) != 0 {
        remote_job_free(job);
        return;
    }
    if out.is_null() || gffi::g_strstr_len(out, -1, c"@@end".as_ptr()).is_null() {
        let info_items = diagnostics_items_empty();
        add_transport_item(info_items, (*job).transport);
        show_results(st, info_items, null_mut(), FAMILY_UNKNOWN, null());
        let reason = if !error.is_null() {
            (*(error as *const gffi::GError)).message as *const c_char
        } else if !err.is_null() && *err != 0 {
            err
        } else {
            tr_static("no reply")
        };
        let why = gffi::g_strchomp(gffi::g_strchug(gffi::g_strdup(reason)));
        let text = crate::glib::g_strdup_printf(tr_static("Cannot check %1$s: %2$s"), (*job).name, why);
        set_info(st, text);
        gffi::g_free(text.cast());
        gffi::g_free(why.cast());
        remote_job_free(job);
        return;
    }
    let mut os_release: *mut c_char = null_mut();
    diagnostics_remote_apply((*job).items, out, &mut os_release);
    let os_name = diagnostics_os_name(os_release);
    let shown = crate::glib::g_strdup_printf(
        c"%s · %s · %s".as_ptr(),
        (*job).name,
        transport_short((*job).transport),
        if !os_name.is_null() { os_name as *const c_char } else { tr_static("unknown system") },
    );
    let items = std::mem::replace(&mut (*job).items, null_mut());
    show_results(st, items, null_mut(), diagnostics_family(os_release), shown);
    gffi::g_free(shown.cast());
    gffi::g_free(os_name.cast());
    gffi::g_free(os_release.cast());
    remote_job_free(job);
}

/// Check rm: the items with the language servers, the command sent
unsafe fn run_remote_checks(st: *mut DiagTab, rm: *mut RemoteMachine) {
    let name = if !(*rm).name.is_null() && *(*rm).name != 0 { (*rm).name } else { (*rm).host };
    let target: SshTarget = remote_machine_target(rm);
    let transport = ssh_session_transport(&target);
    if (*rm).is_connected == 0 {
        let info_items = diagnostics_items_empty();
        add_transport_item(info_items, transport);
        show_results(st, info_items, null_mut(), FAMILY_UNKNOWN, null());
        let text = crate::glib::g_strdup_printf(
            tr_static("%s is not connected: connect to it in the remote view, then Check Again"),
            name,
        );
        set_info(st, text);
        gffi::g_free(text.cast());
        return;
    }
    let job = Box::into_raw(Box::new(RemoteJob {
        page: gobject::g_object_ref((*st).page.cast()).cast(),
        generation: (*st).generation,
        items: diagnostics_items(TRUE),
        name: gffi::g_strdup(name),
        transport,
    }));
    add_transport_item((*job).items, transport);
    let dir = app_config_dir();
    let ini = gffi::g_build_filename(dir, c"lsp.ini".as_ptr(), null::<c_char>());
    add_lang_servers((*job).items, ini);
    gffi::g_free(ini.cast());
    gffi::g_free(dir.cast());
    let command = diagnostics_remote_command((*job).items);
    ssh_exec_async(&target, command, null(), (*st).cancel.cast(), Some(on_remote_checked), job.cast());
    gffi::g_free(command.cast());
}

unsafe fn run_checks(st: *mut DiagTab) {
    (*st).generation = (*st).generation.wrapping_add(1);
    (*st).busy = true;
    gtk::gtk_label_set_text((*st).info.cast(), tr_static("Checking…"));
    let rm = if !(*st).machine_id.is_null() { remote_find_by_id((*st).app, (*st).machine_id) } else { null_mut() };
    if !rm.is_null() {
        run_remote_checks(st, rm);
        return;
    }
    let dir = app_config_dir();
    let config_ini = gffi::g_build_filename(dir, c"lsp.ini".as_ptr(), null::<c_char>());
    gffi::g_free(dir.cast());
    let base = (*(*st).app).base_dir;
    let folder = if !base.is_null() && gffi::g_path_is_absolute(base) != 0 && vfs_is_remote(base) == 0 {
        gffi::g_strdup(base)
    } else {
        null_mut()
    };
    let job = Box::into_raw(Box::new(CheckJob {
        page: gobject::g_object_ref((*st).page.cast()).cast(),
        generation: (*st).generation,
        config_ini,
        folder,
        items: null_mut(),
        relevant: null_mut(),
        family: FAMILY_UNKNOWN,
        os_name: null_mut(),
    }));
    let task = gio::g_task_new(null_mut(), null_mut(), Some(on_checked), null_mut());
    gio::g_task_set_task_data(task, job.cast(), Some(job_free));
    gio::g_task_run_in_thread(task, Some(check_thread));
    gobject::g_object_unref(task.cast());
}

unsafe extern "C" fn on_refresh_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    let st = data as *mut DiagTab;
    fill_machines(st);
    if !(*st).busy || !(*st).machine_id.is_null() {
        run_checks(st); // a reply that does not come is dropped
    }
}

unsafe extern "C" fn on_machine_selected(dropdown: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec,
                                         data: *mut c_void) {
    let st = data as *mut DiagTab;
    let i = gtk::gtk_drop_down_get_selected(dropdown.cast());
    let ids = (*st).machine_ids;
    let id: *const c_char = if i > 0 && i - 1 < (*ids).len {
        *(*ids).pdata.add((i - 1) as usize) as *const c_char
    } else {
        null()
    };
    if gffi::g_strcmp0(id, (*st).machine_id) == 0 {
        return;
    }
    gffi::g_free((*st).machine_id.cast());
    (*st).machine_id = gffi::g_strdup(id);
    run_checks(st);
}

/// The machines of the dropdown again (the list may have changed); the one
/// checked stays selected, or this computer when it is gone
unsafe fn fill_machines(st: *mut DiagTab) {
    let names = gtk::gtk_string_list_new(null());
    gtk::gtk_string_list_append(names, tr_static("This computer"));
    gffi::g_ptr_array_set_size((*st).machine_ids, 0);
    let mut selected: c_uint = 0;
    let mut l = remote_machine_list((*st).app);
    while !l.is_null() {
        let rm = (*l).data as *mut RemoteMachine;
        gtk::gtk_string_list_append(
            names,
            if !(*rm).name.is_null() && *(*rm).name != 0 { (*rm).name } else { (*rm).host },
        );
        gffi::g_ptr_array_add((*st).machine_ids, gffi::g_strdup((*rm).id).cast());
        if gffi::g_strcmp0((*rm).id, (*st).machine_id) == 0 {
            selected = (*(*st).machine_ids).len;
        }
        l = (*l).next;
    }
    if selected == 0 {
        gffi::g_free((*st).machine_id.cast());
        (*st).machine_id = null_mut();
    }
    let handler = on_machine_selected as NotifyHandler as *mut c_void;
    let match_flags = gobject::G_SIGNAL_MATCH_FUNC | gobject::G_SIGNAL_MATCH_DATA;
    gobject::g_signal_handlers_block_matched((*st).machines.cast(), match_flags, 0, 0, null_mut(), handler, st.cast());
    gtk::gtk_drop_down_set_model((*st).machines.cast(), names.cast());
    gtk::gtk_drop_down_set_selected((*st).machines.cast(), selected);
    gobject::g_signal_handlers_unblock_matched((*st).machines.cast(), match_flags, 0, 0, null_mut(), handler, st.cast());
    gtk::gtk_widget_set_visible((*st).machines, ((*(*st).machine_ids).len > 0) as Gboolean);
    gobject::g_object_unref(names.cast());
}

// --- The page ---

unsafe extern "C" fn tab_free(data: *mut c_void) {
    let st = Box::from_raw(data as *mut DiagTab);
    gio::g_list_store_remove_all(st.store);
    gobject::g_object_unref(st.store.cast());
    if !st.items.is_null() {
        gffi::g_ptr_array_unref(st.items.cast());
    }
    if !st.relevant.is_null() {
        gffi::g_hash_table_unref(st.relevant);
    }
    gffi::g_free(st.select_id.cast());
    gffi::g_free(st.machine_id.cast());
    gffi::g_ptr_array_unref(st.machine_ids);
    gio::g_cancellable_cancel(st.cancel);
    gobject::g_object_unref(st.cancel.cast());
    if !st.label.is_null() {
        gobject::g_object_unref(st.label.cast());
    }
}

unsafe fn close_page(app: *mut AppData) {
    if (*app).diagnostics_page.is_null() || (*app).notebook.is_null() {
        return;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let closed = (*app).diagnostics_page;
    let focus_back = focus_route_return_target(app, closed);
    gobject::g_object_ref(closed.cast());
    let num = gtk::gtk_notebook_page_num(nb, closed);
    (*app).diagnostics_page = null_mut();
    if num >= 0 {
        gtk::gtk_notebook_remove_page(nb, num);
    }
    focus_route_return(app, focus_back, closed);
    gobject::g_object_unref(closed.cast()); // frees the state, once a check still running is done
    app_emit(app, APP_EVENT_CHROME_CHANGED);
}

unsafe extern "C" fn on_close_clicked(_button: *mut gtk::GtkButton, data: *mut c_void) {
    close_page((*(data as *mut DiagTab)).app);
}

unsafe extern "C" fn on_label_middle_click(gesture: *mut gtk::GtkGestureClick, _n: c_int, _x: c_double, _y: c_double,
                                           data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    close_page((*(data as *mut DiagTab)).app);
}

/// Put the page in the notebook: after the Git tab and the result pages
unsafe fn insert_page(app: *mut AppData, st: *mut DiagTab) {
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let git_page = git_tab_page(app);
    let mut after = if !git_page.is_null() { gtk::gtk_notebook_page_num(nb, git_page) } else { 0 };
    let pages = [(*app).refs_page, (*app).search_page, (*app).help_page, (*app).sysmon_page];
    for p in pages {
        if !p.is_null() {
            after = after.max(gtk::gtk_notebook_page_num(nb, p));
        }
    }
    gtk::gtk_notebook_insert_page(nb, (*st).page, (*st).label, after + 1);
    (*app).diagnostics_page = (*st).page;
    app_emit(app, APP_EVENT_CHROME_CHANGED);
}

/// Take the page out of the notebook with its tab: an owned ref, or NULL
unsafe fn detach_page(app: *mut AppData) -> *mut Widget {
    let page = (*app).diagnostics_page;
    if page.is_null() || (*app).notebook.is_null() {
        return null_mut();
    }
    let root = gtk::gtk_widget_get_root(page);
    let focus = if !root.is_null() { gtk::gtk_root_get_focus(root) } else { null_mut() };
    if !focus.is_null() && gtk::gtk_widget_is_ancestor(focus, page) != 0 {
        gtk::gtk_root_set_focus(root, null_mut());
    }
    gobject::g_object_ref(page.cast());
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let n = gtk::gtk_notebook_page_num(nb, page);
    (*app).diagnostics_page = null_mut();
    if n >= 0 {
        gtk::gtk_notebook_remove_page(nb, n);
    }
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    page
}

unsafe fn ensure_page(app: *mut AppData) -> *mut DiagTab {
    let st = tab_state(app);
    if !st.is_null() || (*app).notebook.is_null() {
        return st;
    }
    ensure_css();
    let active = remote_get_active_machine(app);
    let st = Box::into_raw(Box::new(DiagTab {
        app,
        page: null_mut(),
        label: null_mut(),
        info: null_mut(),
        machines: null_mut(),
        machine_ids: gffi::g_ptr_array_new_with_free_func(Some(gffi::g_free)),
        machine_id: if !active.is_null() { gffi::g_strdup((*active).id) } else { null_mut() },
        cancel: gio::g_cancellable_new(),
        list: null_mut(),
        store: gio::g_list_store_new(row_type()),
        items: null_mut(),
        relevant: null_mut(),
        family: FAMILY_UNKNOWN,
        unfolded: 0,
        busy: false,
        select_id: null_mut(),
        generation: 0,
    }));

    let page = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_add_css_class(page, c"diagnostics".as_ptr());
    gtk::gtk_widget_set_hexpand(page, TRUE);
    gtk::gtk_widget_set_vexpand(page, TRUE);
    (*st).page = page;

    // Header: title, system, Check Again, close button
    let bar = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 8);
    gtk::gtk_widget_add_css_class(bar, c"diag-header".as_ptr());
    gtk::gtk_box_append(bar.cast(), icon_label_new(c"applications-system".as_ptr(), tr_static("Diagnostics")));
    let info = gtk::gtk_label_new(null());
    (*st).info = info;
    gtk::gtk_widget_add_css_class(info, c"diag-info".as_ptr());
    gtk::gtk_label_set_xalign(info.cast(), 0.0);
    gtk::gtk_label_set_ellipsize(info.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_hexpand(info, TRUE);
    gtk::gtk_box_append(bar.cast(), info);
    let machines = gtk::gtk_drop_down_new(null_mut(), null_mut());
    (*st).machines = machines;
    gtk::gtk_widget_set_tooltip_text(machines, tr_static("Machine to Check"));
    gtk::gtk_widget_set_valign(machines, gtk::GTK_ALIGN_CENTER);
    connect(machines.cast(), c"notify::selected", on_machine_selected as NotifyHandler as *const (), st.cast());
    gtk::gtk_box_append(bar.cast(), machines);
    fill_machines(st);
    let refresh = icon_button_new(c"view-refresh".as_ptr(), tr_static("Check Again"));
    connect(refresh.cast(), c"clicked", on_refresh_clicked as ClickedHandler as *const (), st.cast());
    gtk::gtk_box_append(bar.cast(), refresh);
    let close = icon_button_new(c"window-close".as_ptr(), tr_static("Close Diagnostics"));
    connect(close.cast(), c"clicked", on_close_clicked as ClickedHandler as *const (), st.cast());
    gtk::gtk_box_append(bar.cast(), close);
    gtk::gtk_box_append(page.cast(), bar);

    let factory = gtk::gtk_signal_list_item_factory_new();
    connect(factory.cast(), c"setup", on_setup as FactoryHandler as *const (), st.cast());
    connect(factory.cast(), c"bind", on_bind as FactoryHandler as *const (), st.cast());
    let sel = gtk::gtk_single_selection_new(gobject::g_object_ref((*st).store.cast()).cast());
    gtk::gtk_single_selection_set_autoselect(sel, FALSE);
    gtk::gtk_single_selection_set_can_unselect(sel, TRUE);
    (*st).list = gtk::gtk_list_view_new(sel.cast(), factory);
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), (*st).list);
    gtk::gtk_widget_set_vexpand(scroll, TRUE);
    gtk::gtk_box_append(page.cast(), scroll);

    gobject::g_object_set_data_full(page.cast(), PAGE_KEY.as_ptr(), st.cast(), Some(tab_free));

    (*st).label = gobject::g_object_ref(
        icon_label_new(c"applications-system".as_ptr(), tr_static("Diagnostics")).cast(),
    )
    .cast();
    let mclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(mclick.cast(), gdk::GDK_BUTTON_MIDDLE as c_uint);
    connect(mclick.cast(), c"released", on_label_middle_click as GestureHandler as *const (), st.cast());
    gtk::gtk_widget_add_controller((*st).label, mclick.cast());

    insert_page(app, st);
    run_checks(st);
    st
}

/// # Safety
/// `app` NULL or the application; `id` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn diagnostics_tab_show(app: *mut AppData, id: *const c_char) {
    if app.is_null() {
        return;
    }
    let st = ensure_page(app);
    if st.is_null() {
        return;
    }
    if !id.is_null() {
        gffi::g_free((*st).select_id.cast());
        (*st).select_id = gffi::g_strdup(id);
        if !(*st).busy {
            fill_store(st);
        }
    }
    // The preview panel holds the tab: show it when hidden
    if !(*app).viewer_box.is_null() && gtk::gtk_widget_get_visible((*app).viewer_box) == 0 {
        app_layout_begin(app);
        gtk::gtk_widget_set_visible((*app).viewer_box, TRUE);
        app_emit(app, APP_EVENT_CHROME_CHANGED);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    gtk::gtk_notebook_set_current_page(nb, gtk::gtk_notebook_page_num(nb, (*st).page));
    gtk::gtk_widget_grab_focus((*st).list);
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn diagnostics_tab_is_open(app: *mut AppData) -> Gboolean {
    (!tab_state(app).is_null()) as Gboolean
}

/// # Safety
/// `app` NULL or the application.
#[no_mangle]
pub unsafe extern "C" fn diagnostics_tab_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() || (*app).diagnostics_page.is_null() || (*app).notebook.is_null() {
        return FALSE;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    if gtk::gtk_notebook_get_current_page(nb) != gtk::gtk_notebook_page_num(nb, (*app).diagnostics_page) {
        return FALSE;
    }
    if gtk::gtk_widget_get_mapped((*app).diagnostics_page) == 0 {
        return FALSE;
    }
    close_page(app);
    TRUE
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
#[no_mangle]
pub unsafe extern "C" fn diagnostics_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let page = detach_page(app);
    if page.is_null() {
        return;
    }
    if !(*ws).diagnostics_page.is_null() {
        gobject::g_object_unref((*ws).diagnostics_page.cast());
    }
    (*ws).diagnostics_page = page;
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
#[no_mangle]
pub unsafe extern "C" fn diagnostics_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).diagnostics_page.is_null() {
        return;
    }
    let page = (*ws).diagnostics_page;
    (*ws).diagnostics_page = null_mut();
    let st = gobject::g_object_get_data(page.cast(), PAGE_KEY.as_ptr()) as *mut DiagTab;
    if !st.is_null() && !(*app).notebook.is_null() && (*app).diagnostics_page.is_null() {
        insert_page(app, st);
    }
    gobject::g_object_unref(page.cast());
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
#[no_mangle]
pub unsafe extern "C" fn diagnostics_tab_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    if (*app).current_ws >= 0
        && (*app).current_ws < (*app).num_workspaces
        && ws == std::ptr::addr_of_mut!((&mut (*app).workspaces)[(*app).current_ws as usize])
    {
        let page = detach_page(app);
        if !page.is_null() {
            gobject::g_object_unref(page.cast());
        }
    }
    if !(*ws).diagnostics_page.is_null() {
        let p = (*ws).diagnostics_page;
        (*ws).diagnostics_page = null_mut();
        gobject::g_object_unref(p.cast());
    }
}
