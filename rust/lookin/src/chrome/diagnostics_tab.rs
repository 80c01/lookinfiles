//! The Diagnostics tab: what is missing on this computer
//! (chrome/diagnostics_tab.rs).
//!
//! The rows of the list are a GObject subclass of the C type name (DiagRow).

use crate::code::code_symbol::{code_lang_family, code_lang_from_name, code_lang_name};
use crate::code::code_symbol::{CODE_LANG_C, CODE_LANG_LAST, CODE_LANG_NONE};
use crate::code::lsp_config::{lsp_config_command_lines, lsp_config_key};
use crate::core::app_events::{app_emit, app_layout_begin, notice, APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::core::diagnostics::{
    diagnostics_add_info, diagnostics_add_lang_server, diagnostics_build_tool_of, diagnostics_check_local,
    diagnostics_family, diagnostics_find, diagnostics_find_mut, diagnostics_install_command, diagnostics_items,
    diagnostics_local_family, diagnostics_os_name, diagnostics_remote_apply, diagnostics_remote_command, DiagItem,
};
use crate::core::ssh_session::{ssh_exec_async, ssh_session_destination, ssh_session_transport};
use crate::core::vfs::vfs_is_remote;
use crate::explorer::remote_store::{
    find_machine_ref, machine_ref, remote_get_active_machine, remote_machine_target, remote_machines, RemoteMachine,
};
use crate::gettext::{ntr, tr, tr_found, tr_static_cstr, N_};
use crate::git::git_tab::git_tab_page;
use crate::glib::{path_bytes, printf_s, printf_strs, printf_u, shell_quote, strip};
use crate::gtk_glue::{rust_data, set_rust_data};
#[cfg(have_vte)]
use crate::terminal::terminal::terminal_open_typed;
use crate::theme::icons::{icon_button, icon_image, icon_label};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::focus_route;
use gtk4 as gtk;
use gtk4::gio;
use gtk4::glib::{self, subclass::prelude::*, translate::from_glib_borrow, translate::IntoGlibPtr};
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;
use std::rc::{Rc, Weak};

const PAGE_KEY: &str = "lookin-diagnostics-tab";
const ROW_WIDGETS_KEY: &str = "lookin-diagnostics-row-widgets";
const LANG_SCAN_MAX: u32 = 2000; // entries of the folder read to find its languages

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

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum RowKind {
    #[default]
    Header,
    Item,
    More,
}

/// A line of the list: a section title, a check, or the fold of a
/// section's other checks (language servers, compilers)
#[derive(Default)]
struct RowData {
    kind: RowKind,
    title: Vec<u8>,                           // section title, fold text
    item: Option<(Rc<Vec<DiagItem>>, usize)>, // the check: the tab's items and its index
    command: Option<Vec<u8>>,                 // install command
    section: c_int,                           // the section folded (RowKind::More)
}

impl RowData {
    fn item(&self) -> Option<&DiagItem> {
        self.item.as_ref().and_then(|(items, i)| items.get(*i))
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct DiagRow {
        pub(super) d: RefCell<RowData>,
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

fn row_new(kind: RowKind, title: &[u8], item: Option<(Rc<Vec<DiagItem>>, usize)>, family: c_int) -> DiagRow {
    let obj: DiagRow = glib::Object::new();
    {
        let mut d = obj.imp().d.borrow_mut();
        d.kind = kind;
        d.title = title.to_vec();
        d.item = item;
        let command = d.item().and_then(|it| diagnostics_install_command(it, family)).map(|c| c.into_bytes());
        d.command = command;
    }
    obj
}

fn text(b: &[u8]) -> std::borrow::Cow<'_, str> {
    String::from_utf8_lossy(b)
}

/// What the tab knows: the machine checked and the last checks
#[derive(Default)]
struct TabState {
    machine_ids: Vec<Vec<u8>>,          // RemoteMachine ids of the dropdown after its first entry
    machine_id: Option<Vec<u8>>,        // the machine checked, None: this computer
    items: Option<Rc<Vec<DiagItem>>>,   // the last checks
    relevant: Option<HashSet<Vec<u8>>>, // ids of the language servers and compilers of the folder's languages
    family: c_int,
    unfolded: u32, // bits (1 << DiagSection) of the sections whose other checks are shown
    busy: bool,
    select_id: Option<Vec<u8>>, // check to select once the checks are done
    generation: u32,            // bumped by each check: older results are dropped
}

struct DiagTab {
    app: *mut AppData,
    page: glib::WeakRef<gtk::Widget>, // the notebook page (app->diagnostics_page)
    label: gtk::Widget,               // tab label (kept while the page is detached)
    info: gtk::Label,                 // header: the system and its package manager
    machines: gtk::DropDown,          // this computer, then the remote machines
    machines_handler: RefCell<Option<glib::SignalHandlerId>>,
    cancel: gio::Cancellable, // cancelled with the tab
    list: gtk::ListView,
    store: gio::ListStore, // DiagRow
    st: RefCell<TabState>,
}

impl Drop for DiagTab {
    fn drop(&mut self) {
        self.store.remove_all();
        self.cancel.cancel();
    }
}

/// The widgets of a row of the list
struct RowWidgets {
    icon_wait: gtk::Widget,
    icon_ok: gtk::Widget,
    icon_missing: gtk::Widget,
    feature: gtk::Label,
    detail: gtk::Label,
    command: gtk::Label,
    copy: gtk::Button,
    term: gtk::Button,
    more: gtk::Button,
    row: RefCell<Option<DiagRow>>, // the row bound
}

fn ensure_css() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    theme_add_css_str(c".diagnostics { background-color: @bg_view; }\
.diagnostics .diag-header { padding: 4px 10px; color: @fg; }\
.diagnostics .diag-info { color: @fg_subtle; font-size: @size_small; }\
.diagnostics .diag-section { color: @fg_strong; font-weight: bold; padding: 10px 2px 2px 2px; }\
.diagnostics .diag-feature { color: @fg_text; }\
.diagnostics .diag-detail { color: @fg_subtle; font-size: @size_small; }\
.diagnostics .diag-command { font-family: @font_code; font-size: @size_code; color: @fg_text;  background-color: @bg_block; border-radius: 4px; padding: 2px 6px; }\
.diagnostics .diag-ok { color: @success; }\
.diagnostics .diag-missing { color: @warning; }\
.diagnostics listview { background: none; }\
.diagnostics listview row { padding: 3px 10px; }");
}

// --- The application's data (a raw pointer until step 6) ---

fn widget_of(w: *mut gtk::ffi::GtkWidget) -> Option<gtk::Widget> {
    // SAFETY: NULL or a live widget of the application (maybe floating:
    // borrowed, then referenced)
    (!w.is_null()).then(|| (*unsafe { from_glib_borrow::<_, gtk::Widget>(w) }).clone())
}

fn notebook(app: *mut AppData) -> Option<gtk::Notebook> {
    // SAFETY: app is the application
    widget_of(unsafe { (*app).notebook }).and_downcast::<gtk::Notebook>()
}

fn diag_page(app: *mut AppData) -> Option<gtk::Widget> {
    // SAFETY: app is the application
    widget_of(unsafe { (*app).diagnostics_page })
}

fn set_diag_page(app: *mut AppData, page: Option<&gtk::Widget>) {
    // SAFETY: app is the application; the page is held by the notebook
    unsafe { (*app).diagnostics_page = page.map_or(null_mut(), |p| p.as_ptr()) };
}

fn emit(app: *mut AppData, event: c_int) {
    // SAFETY: app is NULL or the application
    unsafe { app_emit(app, event) };
}

fn tab_state(app: *mut AppData) -> Option<Rc<DiagTab>> {
    if app.is_null() {
        return None;
    }
    diag_page(app).and_then(|p| rust_data::<_, DiagTab>(&p, PAGE_KEY))
}

/// The id of the machine of the workspace's terminals, None: this computer
fn active_machine_id(app: *mut AppData) -> Option<Vec<u8>> {
    // SAFETY: the application
    machine_ref(unsafe { remote_get_active_machine(app) }).and_then(|rm| rm.id_bytes())
}

/// Its name, else its host
fn machine_name(rm: &RemoteMachine) -> Vec<u8> {
    rm.name_bytes().filter(|n| !n.is_empty()).or_else(|| rm.host_bytes()).unwrap_or_default()
}

// --- The rows ---

/// "ctags / universal-ctags"
fn programs_text(programs: &[std::ffi::CString]) -> Vec<u8> {
    let names: Vec<&[u8]> = programs.iter().map(|p| p.to_bytes()).collect();
    names.join(&b" / "[..])
}

/// The second line of a check: what was found, or why it is missing
fn detail_text(row: &RowData, item: &DiagItem) -> Vec<u8> {
    if !item.checked {
        return tr("Checking…").into_bytes();
    }
    if let Some(found) = &item.found {
        return found.to_bytes().to_vec();
    }
    if item.section == SECTION_BUILT_IN {
        return if row.command.is_some() {
            tr("Not in this build: install the package below, then build again").into_bytes()
        } else {
            tr("Not in this build").into_bytes()
        };
    }
    if item.id.to_bytes() == b"jupyter" {
        return tr("Python cannot import jupyter_client and ipykernel (a project's virtual environment needs them too)").into_bytes();
    }
    let programs = programs_text(&item.programs);
    if row.command.is_some() {
        printf_s(&tr("Not found: %s"), &programs)
    } else {
        printf_s(&tr("Not found: %s (no install command known for this system)"), &programs)
    }
}

fn bound_command(rw: &RowWidgets) -> Option<Vec<u8>> {
    rw.row.borrow().as_ref().and_then(|r| r.imp().d.borrow().command.clone())
}

fn on_copy_clicked(tab: &DiagTab, rw: &RowWidgets) {
    let Some(command) = bound_command(rw) else { return };
    rw.copy.clipboard().set_text(&text(&command));
    notice(tab.app, Some(&printf_s(&tr("Copied: %s"), &command)), false);
}

/// What to type in a new terminal of the workspace to run command on the
/// machine checked: the command itself when the terminals open there, an ssh
/// line from this computer; None when the terminals open on another machine
fn typed_command(tab: &DiagTab, command: &[u8]) -> Option<Vec<u8>> {
    let active = active_machine_id(tab.app);
    let machine_id = tab.st.borrow().machine_id.clone();
    if active == machine_id {
        return Some(command.to_vec());
    }
    if active.is_some() {
        return None;
    }
    let rm = find_machine_ref(tab.app, machine_id.as_deref()?)?;
    let mut s: Vec<u8> = b"ssh -t".to_vec();
    if rm.port > 0 && rm.port != 22 {
        s.extend_from_slice(format!(" -p {}", rm.port).as_bytes());
    }
    if let Some(identity) = rm.identity_file_bytes().filter(|i| !i.is_empty()) {
        s.extend_from_slice(b" -i ");
        s.extend_from_slice(&shell_quote(&identity));
    }
    // SAFETY: a machine of the store, its target used at once; the
    // destination is a new string
    let dest = unsafe {
        let target = remote_machine_target(rm);
        crate::glib::take(ssh_session_destination(&target)).unwrap_or_default()
    };
    s.push(b' ');
    s.extend_from_slice(&shell_quote(&dest));
    s.push(b' ');
    s.extend_from_slice(&shell_quote(command));
    Some(s)
}

fn on_terminal_clicked(tab: &DiagTab, rw: &RowWidgets) {
    let Some(command) = bound_command(rw) else { return };
    let typed = typed_command(tab, &command);
    #[cfg(have_vte)]
    if let Some(typed) = typed {
        // SAFETY: the application
        unsafe { terminal_open_typed(tab.app, Some(&typed)) };
    }
    #[cfg(not(have_vte))]
    let _ = typed;
}

fn on_more_clicked(tab: &DiagTab, rw: &RowWidgets) {
    let Some(section) = rw.row.borrow().as_ref().map(|r| r.imp().d.borrow().section) else { return };
    tab.st.borrow_mut().unfolded ^= 1u32 << section;
    fill_store(tab);
}

/// Row widget: [icon] feature / detail ... command [Copy]; a section title;
/// or the fold button
fn on_setup(weak: &Weak<DiagTab>, li: &gtk::ListItem) {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    // One icon per state, the state's own shown
    const ICONS: [&CStr; 3] = [c"view-more", c"object-select", c"dialog-warning"];
    const CLASSES: [&str; 3] = ["diag-detail", "diag-ok", "diag-missing"];
    let icons: Vec<gtk::Widget> = ICONS
        .iter()
        .zip(CLASSES)
        .map(|(name, class)| {
            let icon = icon_image(name);
            icon.add_css_class(class);
            icon.set_valign(gtk::Align::Center);
            b.append(&icon);
            icon
        })
        .collect();
    let texts = gtk::Box::new(gtk::Orientation::Vertical, 0);
    texts.set_hexpand(true);
    let feature = gtk::Label::new(None);
    feature.set_xalign(0.0);
    feature.set_ellipsize(pango::EllipsizeMode::End);
    texts.append(&feature);
    let detail = gtk::Label::new(None);
    detail.add_css_class("diag-detail");
    detail.set_xalign(0.0);
    detail.set_ellipsize(pango::EllipsizeMode::Middle);
    texts.append(&detail);
    b.append(&texts);
    let command = gtk::Label::new(None);
    command.add_css_class("diag-command");
    command.set_selectable(true);
    command.set_focusable(false);
    command.set_ellipsize(pango::EllipsizeMode::End);
    command.set_valign(gtk::Align::Center);
    b.append(&command);
    let copy = gtk::Button::with_label(&text(tr("Copy").to_bytes()));
    copy.set_tooltip_text(Some(&text(tr("Copy the Install Command").to_bytes())));
    copy.set_valign(gtk::Align::Center);
    b.append(&copy);
    let term = gtk::Button::with_label(&text(tr("Open in Terminal").to_bytes()));
    term.set_valign(gtk::Align::Center);
    b.append(&term);
    let more = gtk::Button::with_label("");
    more.set_has_frame(false);
    b.append(&more);
    let rw = Rc::new(RowWidgets {
        icon_wait: icons[0].clone(),
        icon_ok: icons[1].clone(),
        icon_missing: icons[2].clone(),
        feature,
        detail,
        command,
        copy: copy.clone(),
        term: term.clone(),
        more: more.clone(),
        row: RefCell::new(None),
    });
    let connect = |button: &gtk::Button, f: fn(&DiagTab, &RowWidgets)| {
        let (weak, rw) = (weak.clone(), Rc::downgrade(&rw));
        button.connect_clicked(move |_| {
            if let (Some(tab), Some(rw)) = (weak.upgrade(), rw.upgrade()) {
                f(&tab, &rw);
            }
        });
    };
    connect(&copy, on_copy_clicked);
    connect(&term, on_terminal_clicked);
    connect(&more, on_more_clicked);
    set_rust_data(&b, ROW_WIDGETS_KEY, rw);
    li.set_child(Some(&b));
}

fn on_bind(tab: &DiagTab, li: &gtk::ListItem) {
    let (Some(rowobj), Some(b)) = (li.item().and_downcast::<DiagRow>(), li.child()) else { return };
    let Some(rw) = rust_data::<_, RowWidgets>(&b, ROW_WIDGETS_KEY) else { return };
    rw.row.replace(Some(rowobj.clone()));
    let row = rowobj.imp().d.borrow();
    let is_item = row.kind == RowKind::Item;
    li.set_selectable(is_item);
    li.set_activatable(false);
    let item = row.item().filter(|_| is_item);
    let checked = item.is_some_and(|it| it.checked);
    rw.icon_wait.set_visible(item.is_some_and(|it| !it.checked));
    rw.icon_ok.set_visible(checked && item.is_some_and(|it| it.found.is_some()));
    rw.icon_missing.set_visible(checked && item.is_some_and(|it| it.found.is_none()));
    rw.detail.set_visible(is_item);
    rw.feature.set_visible(row.kind != RowKind::More);
    rw.more.set_visible(row.kind == RowKind::More);
    let has_command = is_item && row.command.is_some();
    rw.command.set_visible(has_command);
    rw.copy.set_visible(has_command);
    rw.term.set_visible(cfg!(have_vte) && has_command);
    if let Some(command) = row.command.as_deref().filter(|_| has_command) {
        let typed = typed_command(tab, command);
        rw.term.set_sensitive(typed.is_some());
        let tip = if typed.is_some() {
            tr("Type the Install Command in a New Terminal (Not Run)")
        } else {
            tr("The terminals of this workspace open on another machine")
        };
        rw.term.set_tooltip_text(Some(&text(tip.to_bytes())));
    }
    rw.feature.remove_css_class("diag-section");
    rw.feature.remove_css_class("diag-feature");
    if row.kind == RowKind::Header {
        rw.feature.add_css_class("diag-section");
        rw.feature.set_text(&text(&row.title));
        return;
    }
    if row.kind == RowKind::More {
        rw.more.set_label(&text(&row.title));
        return;
    }
    let Some(item) = item else { return };
    rw.feature.add_css_class("diag-feature");
    let feature = if item.section == SECTION_LANG_SERVERS {
        item.feature.clone()
    } else {
        tr_found(item.feature.to_bytes()).unwrap_or_else(|| item.feature.clone())
    };
    rw.feature.set_text(&text(feature.to_bytes()));
    let detail = detail_text(&row, item);
    rw.detail.set_text(&text(&detail));
    rw.detail.set_tooltip_text(Some(&text(&detail)));
    let command = row.command.as_deref().map(text);
    rw.command.set_text(command.as_deref().unwrap_or(""));
    rw.command.set_tooltip_text(command.as_deref());
}

fn section_title(section: c_int) -> &'static CStr {
    match section {
        0 => tr_static_cstr("Connection"),
        1 => tr_static_cstr("Built In"),
        2 => tr_static_cstr("Programs"),
        3 => tr_static_cstr("Compilers and Build Tools"),
        4 => tr_static_cstr("Language Servers"),
        _ => c"",
    }
}

/// A check shown without unfolding its section: any but a missing language
/// server or compiler that the folder's languages do not need
fn item_shown(st: &TabState, item: &DiagItem) -> bool {
    if item.section != SECTION_LANG_SERVERS && item.section != SECTION_COMPILERS {
        return true;
    }
    item.found.is_some() || !item.checked || st.relevant.as_ref().is_some_and(|r| r.contains(item.id.to_bytes()))
}

/// The fold of a section: "Show 3 other languages" / "Hide the other tools"
fn fold_text(section: c_int, unfolded: bool, hidden: u32) -> Vec<u8> {
    if section == SECTION_COMPILERS {
        return if unfolded {
            tr("Hide the other tools").into_bytes()
        } else {
            printf_u(&ntr("Show %u other tool", "Show %u other tools", hidden as u64), &[hidden])
        };
    }
    if unfolded {
        tr("Hide the other languages").into_bytes()
    } else {
        printf_u(&ntr("Show %u other language", "Show %u other languages", hidden as u64), &[hidden])
    }
}

fn select_row(tab: &DiagTab) {
    let Some(select_id) = tab.st.borrow().select_id.clone() else { return };
    for i in 0..tab.store.n_items() {
        let matched = tab
            .store
            .item(i)
            .and_downcast::<DiagRow>()
            .is_some_and(|r| r.imp().d.borrow().item().is_some_and(|it| it.id.to_bytes() == select_id));
        if matched {
            tab.st.borrow_mut().select_id = None;
            tab.list.scroll_to(i, gtk::ListScrollFlags::SELECT | gtk::ListScrollFlags::FOCUS, None);
            return;
        }
    }
}

/// The rows of the items: sections in order, the other language servers and
/// compilers folded
fn fill_store(tab: &DiagTab) {
    tab.store.remove_all();
    let rows = {
        let mut st = tab.st.borrow_mut();
        let Some(items) = st.items.clone() else { return };
        // A folded check to select is unfolded to be seen
        let wanted = st.select_id.as_deref().and_then(|id| diagnostics_find(&items, id));
        if let Some(section) = wanted.filter(|w| !item_shown(&st, w)).map(|w| w.section) {
            st.unfolded |= 1u32 << section;
        }
        let family = st.family;
        let item_row = |i: usize| row_new(RowKind::Item, b"", Some((items.clone(), i)), family);
        let mut rows: Vec<DiagRow> = Vec::new();
        for section in SECTION_CONNECTION..=SECTION_LANG_SERVERS {
            let header = || row_new(RowKind::Header, section_title(section).to_bytes(), None, family);
            let mut titled = false;
            let mut hidden: u32 = 0;
            for (i, item) in items.iter().enumerate() {
                if item.section != section {
                    continue;
                }
                if !item_shown(&st, item) {
                    hidden += 1;
                    continue;
                }
                if !titled {
                    rows.push(header());
                    titled = true;
                }
                rows.push(item_row(i));
            }
            if hidden == 0 {
                continue;
            }
            if !titled {
                rows.push(header());
            }
            let unfolded = st.unfolded & (1u32 << section) != 0;
            let more = row_new(RowKind::More, &fold_text(section, unfolded, hidden), None, family);
            more.imp().d.borrow_mut().section = section;
            rows.push(more);
            if !unfolded {
                continue;
            }
            for (i, item) in items.iter().enumerate() {
                if item.section == section && !item_shown(&st, item) {
                    rows.push(item_row(i));
                }
            }
        }
        rows
    };
    tab.store.extend_from_slice(&rows);
    select_row(tab);
}

// --- Checks, in a worker thread ---

/// The language servers of every language (the C family once)
fn add_lang_servers(items: &mut Vec<DiagItem>, ini: &[u8]) {
    for lang in CODE_LANG_NONE + 1..=CODE_LANG_LAST {
        if code_lang_family(lang) == CODE_LANG_C && lang != CODE_LANG_C {
            continue;
        }
        let Some(key) = lsp_config_key(lang) else { continue };
        let commands = lsp_config_command_lines(lang, Some(ini)).unwrap_or_default();
        diagnostics_add_lang_server(items, key.to_bytes(), code_lang_name(lang), &commands);
    }
}

/// Ids of the language servers and compilers of the languages of dir's files
/// (dir and its subfolders, a bounded number of entries)
fn folder_languages(dir: Option<&[u8]>) -> HashSet<Vec<u8>> {
    let mut ids = HashSet::new();
    let Some(dir) = dir else { return ids };
    let mut dirs: Vec<std::path::PathBuf> = vec![crate::glib::path_from_bytes(dir)];
    let mut seen: u32 = 0;
    let mut d = 0;
    while d < dirs.len() && seen < LANG_SCAN_MAX {
        let Ok(entries) = std::fs::read_dir(&dirs[d]) else {
            d += 1;
            continue;
        };
        for entry in entries {
            if seen >= LANG_SCAN_MAX {
                break;
            }
            let Ok(entry) = entry else { break };
            seen += 1;
            let file_name = entry.file_name();
            let name = path_bytes(std::path::Path::new(&file_name)).into_owned();
            if name.first() == Some(&b'.') {
                continue;
            }
            if d == 0 {
                let path = dirs[0].join(&file_name);
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
            }
            let lang = code_lang_family(code_lang_from_name(&name));
            let key = if lang != CODE_LANG_NONE { lsp_config_key(lang) } else { None };
            if let Some(key) = key {
                ids.insert([&b"lsp-"[..], key.to_bytes()].concat());
            }
            if let Some(tool) = diagnostics_build_tool_of(&name) {
                ids.insert(tool.to_bytes().to_vec());
            }
        }
        d += 1;
    }
    ids
}

/// The result of the checks of this computer
struct LocalChecks {
    items: Vec<DiagItem>,
    relevant: HashSet<Vec<u8>>,
    family: c_int,
    os_name: Option<Vec<u8>>,
}

fn check_local(config_ini: &[u8], folder: Option<&[u8]>) -> LocalChecks {
    let mut items = diagnostics_items(false);
    add_lang_servers(&mut items, config_ini);
    diagnostics_check_local(&mut items);
    let relevant = folder_languages(folder);
    let family = diagnostics_local_family();
    let os_release = std::fs::read("/etc/os-release").or_else(|_| std::fs::read("/usr/lib/os-release"));
    let os_name = os_release.ok().and_then(|text| diagnostics_os_name(crate::glib::until_nul(&text)));
    LocalChecks { items, relevant, family, os_name }
}

fn family_name(family: c_int) -> Option<&'static str> {
    match family {
        FAMILY_APT => Some("apt"),
        FAMILY_DNF => Some("dnf"),
        FAMILY_PACMAN => Some("pacman"),
        FAMILY_ZYPPER => Some("zypper"),
        FAMILY_APK => Some("apk"),
        FAMILY_BREW => Some("Homebrew"),
        _ => None,
    }
}

fn set_info(tab: &DiagTab, info: &[u8]) {
    let info = text(info);
    tab.info.set_text(&info);
    tab.info.set_tooltip_text(Some(&info));
}

/// Header: "Ubuntu 24.04 LTS · apt · 3 missing"
fn show_info(tab: &DiagTab, os_name: Option<&[u8]>) {
    let s = {
        let st = tab.st.borrow();
        let missing =
            st.items.iter().flat_map(|v| v.iter()).filter(|it| it.found.is_none() && item_shown(&st, it)).count() as u32;
        let mut s: Vec<u8> = match os_name {
            Some(n) => n.to_vec(),
            None if st.machine_id.is_none() => tr("This computer").into_bytes(),
            None => tr("unknown system").into_bytes(),
        };
        if let Some(manager) = family_name(st.family) {
            s.extend_from_slice(" · ".as_bytes());
            s.extend_from_slice(manager.as_bytes());
        }
        s.extend_from_slice(" · ".as_bytes());
        if missing == 0 {
            s.extend_from_slice(tr("nothing missing").to_bytes());
        } else {
            s.extend_from_slice(&printf_u(&ntr("%u missing", "%u missing", missing as u64), &[missing]));
        }
        s
    };
    set_info(tab, &s);
}

/// Show the results of the checks
fn show_results(tab: &DiagTab, items: Vec<DiagItem>, relevant: Option<HashSet<Vec<u8>>>, family: c_int,
                os_name: Option<&[u8]>) {
    tab.store.remove_all();
    {
        let mut st = tab.st.borrow_mut();
        st.busy = false;
        st.items = Some(Rc::new(items));
        st.relevant = relevant;
        st.family = family;
    }
    fill_store(tab);
    show_info(tab, os_name);
}

fn on_checked(tab: &DiagTab, mut r: LocalChecks) {
    // With libssh the ssh program is not used: not missing
    let ssh = diagnostics_find_mut(&mut r.items, b"ssh");
    if let Some(ssh) = ssh.filter(|s| s.found.is_none() && ssh_session_transport() == TRANSPORT_LIBSSH) {
        ssh.found = Some(tr("Not needed: remote machines use the built-in libssh"));
    }
    show_results(tab, r.items, Some(r.relevant), r.family, r.os_name.as_deref());
}

// --- Checks of a remote machine: one command over its shared connection ---

fn transport_short(transport: c_int) -> Vec<u8> {
    match transport {
        TRANSPORT_LIBSSH => b"libssh".to_vec(),
        TRANSPORT_OPENSSH_MUX => tr("OpenSSH (shared)").into_bytes(),
        TRANSPORT_OPENSSH => b"OpenSSH".to_vec(),
        _ => b"OpenSSH".to_vec(),
    }
}

fn transport_detail(transport: c_int) -> Vec<u8> {
    match transport {
        TRANSPORT_LIBSSH => tr("libssh (shared connection)").into_bytes(),
        TRANSPORT_OPENSSH_MUX => tr("OpenSSH (shared master connection)").into_bytes(),
        _ => tr("OpenSSH (separate connections)").into_bytes(),
    }
}

fn add_transport_item(items: &mut Vec<DiagItem>, transport: c_int) {
    diagnostics_add_info(items, SECTION_CONNECTION, b"ssh-transport", N_(c"SSH transport"), &transport_detail(transport));
}

struct RemoteJob {
    tab: Weak<DiagTab>,
    generation: u32,
    items: Vec<DiagItem>,
    name: Vec<u8>, // the machine's name
    transport: c_int,
}

/// The reply of the checks' command (an SshExecFunc)
unsafe extern "C" fn on_remote_checked(_status: c_int, out: *const c_char, err: *const c_char, error: *const c_void,
                                       data: *mut c_void) {
    let job = Box::from_raw(data as *mut RemoteJob);
    let out = crate::glib::cstr(out);
    let reason = if !error.is_null() {
        crate::glib::cstr((*(error as *const glib::ffi::GError)).message).map(<[u8]>::to_vec)
    } else {
        crate::glib::cstr(err).filter(|e| !e.is_empty()).map(<[u8]>::to_vec)
    };
    remote_checked(*job, out, reason);
}

fn remote_checked(mut job: RemoteJob, out: Option<&[u8]>, reason: Option<Vec<u8>>) {
    let Some(tab) = job.tab.upgrade() else { return };
    if job.generation != tab.st.borrow().generation || tab.cancel.is_cancelled() {
        return;
    }
    let Some(out) = out.filter(|o| o.windows(5).any(|w| w == b"@@end")) else {
        let mut info_items = Vec::new();
        add_transport_item(&mut info_items, job.transport);
        show_results(&tab, info_items, None, FAMILY_UNKNOWN, None);
        let reason = reason.unwrap_or_else(|| tr("no reply").into_bytes());
        set_info(&tab, &printf_strs(&tr("Cannot check %1$s: %2$s"), &[&job.name, strip(&reason)]));
        return;
    };
    let os_release = diagnostics_remote_apply(&mut job.items, out);
    let os_name = os_release.as_deref().and_then(diagnostics_os_name);
    let unknown = tr("unknown system");
    let transport = transport_short(job.transport);
    let shown = printf_strs(c"%s · %s · %s", &[&job.name, &transport, os_name.as_deref().unwrap_or(unknown.to_bytes())]);
    let family = diagnostics_family(os_release.as_deref().unwrap_or_default());
    show_results(&tab, std::mem::take(&mut job.items), None, family, Some(&shown));
}

fn config_ini() -> Vec<u8> {
    path_bytes(&crate::core::app_paths::app_config_path().join("lsp.ini")).into_owned()
}

/// Check rm: the items with the language servers, the command sent
fn run_remote_checks(tab: &Rc<DiagTab>, rm: &RemoteMachine) {
    let name = machine_name(rm);
    let transport = ssh_session_transport();
    if rm.is_connected == 0 {
        let mut info_items = Vec::new();
        add_transport_item(&mut info_items, transport);
        show_results(tab, info_items, None, FAMILY_UNKNOWN, None);
        set_info(tab, &printf_s(&tr("%s is not connected: connect to it in the remote view, then Check Again"), &name));
        return;
    }
    let mut items = diagnostics_items(true);
    add_transport_item(&mut items, transport);
    add_lang_servers(&mut items, &config_ini());
    let command = crate::glib::cstring(&diagnostics_remote_command(&items));
    let generation = tab.st.borrow().generation;
    let job = Box::new(RemoteJob { tab: Rc::downgrade(tab), generation, items, name, transport });
    // SAFETY: a machine of the store, its target used at once; the job is
    // given to the callback, called once
    unsafe {
        let target = remote_machine_target(rm);
        ssh_exec_async(&target, command.as_ptr(), std::ptr::null(), tab.cancel.as_ptr().cast(), Some(on_remote_checked),
                       Box::into_raw(job).cast());
    }
}

fn run_checks(tab: &Rc<DiagTab>) {
    let (generation, machine_id) = {
        let mut st = tab.st.borrow_mut();
        st.generation = st.generation.wrapping_add(1);
        st.busy = true;
        (st.generation, st.machine_id.clone())
    };
    tab.info.set_text(&text(tr("Checking…").to_bytes()));
    if let Some(rm) = machine_id.and_then(|id| find_machine_ref(tab.app, &id)) {
        run_remote_checks(tab, rm);
        return;
    }
    let config_ini = config_ini();
    // SAFETY: the application
    let base = unsafe { crate::glib::cstr((*tab.app).base_dir) }.map(<[u8]>::to_vec);
    let folder = base.filter(|b| crate::glib::path_is_absolute(b) && !vfs_is_remote(b));
    let weak = Rc::downgrade(tab);
    let handle = gio::spawn_blocking(move || check_local(&config_ini, folder.as_deref()));
    glib::spawn_future_local(async move {
        let Ok(r) = handle.await else { return };
        let Some(tab) = weak.upgrade() else { return };
        if tab.st.borrow().generation != generation {
            return;
        }
        on_checked(&tab, r);
    });
}

fn on_refresh_clicked(tab: &Rc<DiagTab>) {
    fill_machines(tab);
    let (busy, remote) = {
        let st = tab.st.borrow();
        (st.busy, st.machine_id.is_some())
    };
    if !busy || remote {
        run_checks(tab); // a reply that does not come is dropped
    }
}

fn on_machine_selected(tab: &Rc<DiagTab>) {
    let i = tab.machines.selected();
    {
        let mut st = tab.st.borrow_mut();
        let id = if i > 0 { st.machine_ids.get(i as usize - 1).cloned() } else { None };
        if id == st.machine_id {
            return;
        }
        st.machine_id = id;
    }
    run_checks(tab);
}

/// The machines of the dropdown again (the list may have changed); the one
/// checked stays selected, or this computer when it is gone
fn fill_machines(tab: &DiagTab) {
    let names = gtk::StringList::new(&[] as &[&str]);
    names.append(&text(tr("This computer").to_bytes()));
    let (selected, any) = {
        let mut st = tab.st.borrow_mut();
        st.machine_ids.clear();
        let mut selected: u32 = 0;
        for rm in remote_machines(tab.app).into_iter().filter_map(machine_ref) {
            names.append(&text(&machine_name(rm)));
            let id = rm.id_bytes();
            st.machine_ids.push(id.clone().unwrap_or_default());
            if id.is_some() && id == st.machine_id {
                selected = st.machine_ids.len() as u32;
            }
        }
        if selected == 0 {
            st.machine_id = None;
        }
        (selected, !st.machine_ids.is_empty())
    };
    let handler = tab.machines_handler.borrow();
    if let Some(h) = handler.as_ref() {
        tab.machines.block_signal(h);
    }
    tab.machines.set_model(Some(&names));
    tab.machines.set_selected(selected);
    if let Some(h) = handler.as_ref() {
        tab.machines.unblock_signal(h);
    }
    tab.machines.set_visible(any);
}

// --- The page ---

fn close_page(app: *mut AppData) {
    let (Some(closed), Some(nb)) = (diag_page(app), notebook(app)) else { return };
    let focus_back = focus_route::return_target(app, &closed);
    let num = nb.page_num(&closed);
    set_diag_page(app, None);
    if num.is_some() {
        nb.remove_page(num);
    }
    focus_route::return_focus(app, focus_back, &closed);
    drop(closed); // frees the state, once a check still running is done
    emit(app, APP_EVENT_CHROME_CHANGED);
}

/// Put the page in the notebook: after the Git tab and the result pages
fn insert_page(app: *mut AppData, tab: &DiagTab) {
    let (Some(nb), Some(page)) = (notebook(app), tab.page.upgrade()) else { return };
    let num = |w: Option<gtk::Widget>| w.and_then(|w| nb.page_num(&w)).map_or(-1, |n| n as i32);
    // SAFETY: the application
    let git_page = widget_of(unsafe { git_tab_page(app) });
    let mut after = if git_page.is_some() { num(git_page) } else { 0 };
    // SAFETY: the application
    let pages = unsafe { [(*app).refs_page, (*app).search_page, (*app).help_page, (*app).sysmon_page] };
    for p in pages.into_iter().filter_map(widget_of) {
        after = after.max(num(Some(p)));
    }
    nb.insert_page(&page, Some(&tab.label), u32::try_from(after + 1).ok());
    set_diag_page(app, Some(&page));
    emit(app, APP_EVENT_CHROME_CHANGED);
}

/// Take the page out of the notebook with its tab (held by the value)
fn detach_page(app: *mut AppData) -> Option<gtk::Widget> {
    let page = diag_page(app)?;
    let nb = notebook(app)?;
    if let Some(root) = page.root() {
        if root.focus().is_some_and(|f| f.is_ancestor(&page)) {
            root.set_focus(None::<&gtk::Widget>);
        }
    }
    let n = nb.page_num(&page);
    set_diag_page(app, None);
    if n.is_some() {
        nb.remove_page(n);
    }
    emit(app, APP_EVENT_CHROME_CHANGED);
    Some(page)
}

fn ensure_page(app: *mut AppData) -> Option<Rc<DiagTab>> {
    let tab = tab_state(app);
    if tab.is_some() {
        return tab;
    }
    notebook(app)?;
    ensure_css();

    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page.add_css_class("diagnostics");
    page.set_hexpand(true);
    page.set_vexpand(true);

    // Header: title, system, Check Again, close button
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    bar.add_css_class("diag-header");
    bar.append(&icon_label(c"applications-system", Some(tr_static_cstr("Diagnostics"))));
    let info = gtk::Label::new(None);
    info.add_css_class("diag-info");
    info.set_xalign(0.0);
    info.set_ellipsize(pango::EllipsizeMode::End);
    info.set_hexpand(true);
    bar.append(&info);
    let machines = gtk::DropDown::new(None::<gio::ListModel>, None::<gtk::Expression>);
    machines.set_tooltip_text(Some(&text(tr("Machine to Check").to_bytes())));
    machines.set_valign(gtk::Align::Center);
    bar.append(&machines);
    let refresh = icon_button(c"view-refresh", Some(tr_static_cstr("Check Again")));
    bar.append(&refresh);
    let close = icon_button(c"window-close", Some(tr_static_cstr("Close Diagnostics")));
    bar.append(&close);
    page.append(&bar);

    let store = gio::ListStore::new::<DiagRow>();
    let factory = gtk::SignalListItemFactory::new();
    let sel = gtk::SingleSelection::new(Some(store.clone()));
    sel.set_autoselect(false);
    sel.set_can_unselect(true);
    let list = gtk::ListView::new(Some(sel), Some(factory.clone()));
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_child(Some(&list));
    scroll.set_vexpand(true);
    page.append(&scroll);

    let label = icon_label(c"applications-system", Some(tr_static_cstr("Diagnostics")));
    let mclick = gtk::GestureClick::new();
    mclick.set_button(gtk::gdk::BUTTON_MIDDLE);
    mclick.connect_released(move |g, _, _, _| {
        g.set_state(gtk::EventSequenceState::Claimed);
        close_page(app);
    });
    label.add_controller(mclick);

    let page_w: gtk::Widget = page.clone().upcast();
    let tab = Rc::new(DiagTab {
        app,
        page: page_w.downgrade(),
        label: label.upcast(),
        info,
        machines: machines.clone(),
        machines_handler: RefCell::new(None),
        cancel: gio::Cancellable::new(),
        list,
        store,
        st: RefCell::new(TabState { machine_id: active_machine_id(app), family: FAMILY_UNKNOWN, ..Default::default() }),
    });
    let weak = Rc::downgrade(&tab);
    let w = weak.clone();
    let h = machines.connect_selected_notify(move |_| {
        if let Some(tab) = w.upgrade() {
            on_machine_selected(&tab);
        }
    });
    tab.machines_handler.replace(Some(h));
    fill_machines(&tab);
    let w = weak.clone();
    refresh.connect_clicked(move |_| {
        if let Some(tab) = w.upgrade() {
            on_refresh_clicked(&tab);
        }
    });
    close.connect_clicked(move |_| close_page(app));
    let w = weak.clone();
    factory.connect_setup(move |_, li| {
        if let Some(li) = li.downcast_ref::<gtk::ListItem>() {
            on_setup(&w, li);
        }
    });
    factory.connect_bind(move |_, li| {
        if let (Some(tab), Some(li)) = (weak.upgrade(), li.downcast_ref::<gtk::ListItem>()) {
            on_bind(&tab, li);
        }
    });

    set_rust_data(&page, PAGE_KEY, tab.clone());
    insert_page(app, &tab);
    run_checks(&tab);
    Some(tab)
}

/// Show the Diagnostics tab (made when missing), the check id selected
pub fn diagnostics_tab_show(app: *mut AppData, id: Option<&[u8]>) {
    if app.is_null() {
        return;
    }
    let Some(tab) = ensure_page(app) else { return };
    if let Some(id) = id {
        let busy = {
            let mut st = tab.st.borrow_mut();
            st.select_id = Some(id.to_vec());
            st.busy
        };
        if !busy {
            fill_store(&tab);
        }
    }
    // The preview panel holds the tab: show it when hidden
    // SAFETY: the application
    if let Some(viewer) = widget_of(unsafe { (*app).viewer_box }).filter(|v| !v.is_visible()) {
        // SAFETY: the application
        unsafe { app_layout_begin(app) };
        viewer.set_visible(true);
        emit(app, APP_EVENT_CHROME_CHANGED);
        emit(app, APP_EVENT_LAYOUT_REBUILT);
    }
    if let (Some(nb), Some(page)) = (notebook(app), tab.page.upgrade()) {
        nb.set_current_page(nb.page_num(&page));
    }
    tab.list.grab_focus();
}

/// Whether the Diagnostics tab is open
pub fn diagnostics_tab_is_open(app: *mut AppData) -> bool {
    tab_state(app).is_some()
}

/// Close the Diagnostics tab when it is the page shown
pub fn diagnostics_tab_close_shown(app: *mut AppData) -> bool {
    if app.is_null() {
        return false;
    }
    let (Some(page), Some(nb)) = (diag_page(app), notebook(app)) else { return false };
    if nb.current_page() != nb.page_num(&page) || !page.is_mapped() {
        return false;
    }
    close_page(app);
    true
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
pub unsafe extern "C" fn diagnostics_tab_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let Some(page) = detach_page(app) else { return };
    // The workspace holds the page (an owned reference)
    if !(*ws).diagnostics_page.is_null() {
        glib::gobject_ffi::g_object_unref((*ws).diagnostics_page.cast());
    }
    (*ws).diagnostics_page = page.into_glib_ptr();
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
pub unsafe extern "C" fn diagnostics_tab_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).diagnostics_page.is_null() {
        return;
    }
    // The workspace's reference, taken over
    let page: gtk::Widget = glib::translate::from_glib_full(std::mem::replace(&mut (*ws).diagnostics_page, null_mut()));
    if let Some(tab) = rust_data::<_, DiagTab>(&page, PAGE_KEY) {
        if notebook(app).is_some() && (*app).diagnostics_page.is_null() {
            insert_page(app, &tab);
        }
    }
}

/// # Safety
/// `app` NULL or the application, `ws` NULL or one of its workspaces.
pub unsafe extern "C" fn diagnostics_tab_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    if (*app).current_ws >= 0
        && (*app).current_ws < (*app).num_workspaces
        && ws == std::ptr::addr_of_mut!((&mut (*app).workspaces)[(*app).current_ws as usize])
    {
        drop(detach_page(app));
    }
    if !(*ws).diagnostics_page.is_null() {
        let p = std::mem::replace(&mut (*ws).diagnostics_page, null_mut());
        glib::gobject_ffi::g_object_unref(p.cast());
    }
}
