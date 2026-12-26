//! The Diagnostics tab: what is missing on this computer
//! (chrome/diagnostics_tab.rs).

#![forbid(unsafe_code)]

use crate::code::code_symbol::code_lang_from_name;
use crate::code::code_symbol::CodeLang;
use crate::core::app_events::AppEvent;
use crate::core::app_events::{app_emit, app_layout_begin, notice};
use crate::core::app_types::{App, VirtualLayout};
use crate::core::diagnostics::DiagSection;
use crate::core::diagnostics::PackageFamily;
use crate::core::diagnostics::{
    diagnostics_add_info, diagnostics_add_lang_server, diagnostics_build_tool_of, diagnostics_check_local,
    diagnostics_family, diagnostics_find, diagnostics_find_mut, diagnostics_items, diagnostics_local_family,
    diagnostics_os_name, diagnostics_remote_apply, diagnostics_remote_command, DiagItem,
};
use crate::core::ssh_session::Transport;
use crate::core::ssh_session::{ssh_session_transport, SshReply};
use crate::core::vfs::vfs_is_remote;
use crate::explorer::remote_store::{active_machine, machine_copy, remote_machines, RemoteMachine};
use crate::gettext::{ntr, tr, tr_found, tr_static, N_};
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
use gtk4::glib::{self, subclass::prelude::*};
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::{Rc, Weak};

const PAGE_KEY: &str = "lookin-diagnostics-tab";
const ROW_WIDGETS_KEY: &str = "lookin-diagnostics-row-widgets";
const LANG_SCAN_MAX: u32 = 2000; // entries of the folder read to find its languages

// DiagSection
// DiagFamily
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
    section: DiagSection,                     // the section folded (RowKind::More)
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

impl DiagRow {
    fn new(kind: RowKind, title: &[u8], item: Option<(Rc<Vec<DiagItem>>, usize)>, family: PackageFamily) -> DiagRow {
        let obj: DiagRow = glib::Object::new();
        {
            let mut d = obj.imp().d.borrow_mut();
            d.kind = kind;
            d.title = title.to_vec();
            d.item = item;
            let command = d.item().and_then(|it| it.install_command(family)).map(|c| c.into_bytes());
            d.command = command;
        }
        obj
    }
}

/// What the tab knows: the machine checked and the last checks
#[derive(Default)]
struct TabState {
    machine_ids: Vec<Vec<u8>>,          // RemoteMachine ids of the dropdown after its first entry
    machine_id: Option<Vec<u8>>,        // the machine checked, None: this computer
    items: Option<Rc<Vec<DiagItem>>>,   // the last checks
    relevant: Option<HashSet<Vec<u8>>>, // ids of the language servers and compilers of the folder's languages
    family: PackageFamily,
    unfolded: u32, // bits (1 << DiagSection) of the sections whose other checks are shown
    busy: bool,
    select_id: Option<Vec<u8>>, // check to select once the checks are done
    generation: u32,            // bumped by each check: older results are dropped
}

struct DiagTab {
    app: App,
    page: glib::WeakRef<gtk::Widget>, // the notebook page (app.pages.diagnostics)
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
    theme_add_css_str(".diagnostics { background-color: @bg_view; }\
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

// --- The application's data ---

fn set_diag_page(app: App, page: Option<&gtk::Widget>) {
    app.pages.diagnostics.set(page.as_ref().map(|p| p.upcast_ref()));
}

fn tab_state(app: App) -> Option<Rc<DiagTab>> {
    app.pages.diagnostics.get().and_then(|p| rust_data::<_, DiagTab>(&p, PAGE_KEY))
}

/// The id of the machine of the workspace's terminals, None: this computer
fn active_machine_id(app: App) -> Option<Vec<u8>> {
    active_machine(app).and_then(|rm| rm.borrow().id_bytes())
}

/// Its name, else its host
fn machine_name(rm: &RemoteMachine) -> Vec<u8> {
    rm.label().unwrap_or_default()
}

// --- The rows ---

/// "ctags / universal-ctags"
fn programs_text(programs: &[String]) -> Vec<u8> {
    let names: Vec<&[u8]> = programs.iter().map(|p| p.as_bytes()).collect();
    names.join(&b" / "[..])
}

impl RowData {
    /// The second line of a check: what was found, or why it is missing
    fn detail_text(&self, item: &DiagItem) -> Vec<u8> {
        if !item.checked {
            return tr("Checking…").into_bytes();
        }
        if let Some(found) = &item.found {
            return found.as_bytes().to_vec();
        }
        if item.section == DiagSection::BuiltIn {
            return if self.command.is_some() {
                tr("Not in this build: install the package below, then build again").into_bytes()
            } else {
                tr("Not in this build").into_bytes()
            };
        }
        if item.id.as_bytes() == b"jupyter" {
            return tr(
                "Python cannot import jupyter_client and ipykernel (a project's virtual environment needs them too)",
            )
            .into_bytes();
        }
        let programs = programs_text(&item.programs);
        if self.command.is_some() {
            printf_s(&tr("Not found: %s"), &programs)
        } else {
            printf_s(&tr("Not found: %s (no install command known for this system)"), &programs)
        }
    }
}

impl RowWidgets {
    fn bound_command(&self) -> Option<Vec<u8>> {
        self.row.borrow().as_ref().and_then(|r| r.imp().d.borrow().command.clone())
    }
}

impl DiagTab {
    fn on_copy_clicked(&self, rw: &RowWidgets) {
        let Some(command) = rw.bound_command() else { return };
        rw.copy.clipboard().set_text(&String::from_utf8_lossy(&command));
        notice(self.app, Some(&printf_s(&tr("Copied: %s"), &command)), false);
    }

    /// What to type in a new terminal of the workspace to run command on the
    /// machine checked: the command itself when the terminals open there, an ssh
    /// line from this computer; None when the terminals open on another machine
    fn typed_command(&self, command: &[u8]) -> Option<Vec<u8>> {
        let active = active_machine_id(self.app);
        let machine_id = self.st.borrow().machine_id.clone();
        if active == machine_id {
            return Some(command.to_vec());
        }
        if active.is_some() {
            return None;
        }
        let rm = machine_copy(self.app, machine_id.as_deref()?)?;
        let mut s: Vec<u8> = b"ssh -t".to_vec();
        if rm.port > 0 && rm.port != 22 {
            s.extend_from_slice(format!(" -p {}", rm.port).as_bytes());
        }
        if let Some(identity) = rm.identity_file_bytes().filter(|i| !i.is_empty()) {
            s.extend_from_slice(b" -i ");
            s.extend_from_slice(&shell_quote(&identity));
        }
        let dest = rm.target().destination();
        s.push(b' ');
        s.extend_from_slice(&shell_quote(&dest));
        s.push(b' ');
        s.extend_from_slice(&shell_quote(command));
        Some(s)
    }

    fn on_terminal_clicked(&self, rw: &RowWidgets) {
        let Some(command) = rw.bound_command() else { return };
        let typed = self.typed_command(&command);
        #[cfg(have_vte)]
        if let Some(typed) = typed {
            terminal_open_typed(self.app, Some(&typed));
        }
        #[cfg(not(have_vte))]
        let _ = typed;
    }

    fn on_more_clicked(&self, rw: &RowWidgets) {
        let Some(section) = rw.row.borrow().as_ref().map(|r| r.imp().d.borrow().section) else { return };
        self.st.borrow_mut().unfolded ^= 1u32 << section as u32;
        self.fill_store();
    }
}

/// Row widget: [icon] feature / detail ... command [Copy]; a section title;
/// or the fold button
fn on_setup(weak: &Weak<DiagTab>, li: &gtk::ListItem) {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    // One icon per state, the state's own shown
    const ICONS: [&str; 3] = ["view-more", "object-select", "dialog-warning"];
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
    let copy = gtk::Button::with_label(&String::from_utf8_lossy(tr("Copy").as_bytes()));
    copy.set_tooltip_text(Some(&String::from_utf8_lossy(tr("Copy the Install Command").as_bytes())));
    copy.set_valign(gtk::Align::Center);
    b.append(&copy);
    let term = gtk::Button::with_label(&String::from_utf8_lossy(tr("Open in Terminal").as_bytes()));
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
    connect(&copy, DiagTab::on_copy_clicked);
    connect(&term, DiagTab::on_terminal_clicked);
    connect(&more, DiagTab::on_more_clicked);
    set_rust_data(&b, ROW_WIDGETS_KEY, rw);
    li.set_child(Some(&b));
}

impl DiagTab {
    fn on_bind(&self, li: &gtk::ListItem) {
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
            let typed = self.typed_command(command);
            rw.term.set_sensitive(typed.is_some());
            let tip = if typed.is_some() {
                tr("Type the Install Command in a New Terminal (Not Run)")
            } else {
                tr("The terminals of this workspace open on another machine")
            };
            rw.term.set_tooltip_text(Some(&String::from_utf8_lossy(tip.as_bytes())));
        }
        rw.feature.remove_css_class("diag-section");
        rw.feature.remove_css_class("diag-feature");
        if row.kind == RowKind::Header {
            rw.feature.add_css_class("diag-section");
            rw.feature.set_text(&String::from_utf8_lossy(&row.title));
            return;
        }
        if row.kind == RowKind::More {
            rw.more.set_label(&String::from_utf8_lossy(&row.title));
            return;
        }
        let Some(item) = item else { return };
        rw.feature.add_css_class("diag-feature");
        let feature = if item.section == DiagSection::LangServers {
            item.feature.clone()
        } else {
            tr_found(&item.feature).unwrap_or_else(|| item.feature.clone())
        };
        rw.feature.set_text(&String::from_utf8_lossy(feature.as_bytes()));
        let detail = row.detail_text(item);
        rw.detail.set_text(&String::from_utf8_lossy(&detail));
        rw.detail.set_tooltip_text(Some(&String::from_utf8_lossy(&detail)));
        let command = row.command.as_deref().map(String::from_utf8_lossy);
        rw.command.set_text(command.as_deref().unwrap_or(""));
        rw.command.set_tooltip_text(command.as_deref());
    }
}

fn section_title(section: DiagSection) -> &'static str {
    match section {
        DiagSection::Connection => tr_static("Connection"),
        DiagSection::BuiltIn => tr_static("Built In"),
        DiagSection::Programs => tr_static("Programs"),
        DiagSection::Compilers => tr_static("Compilers and Build Tools"),
        DiagSection::LangServers => tr_static("Language Servers"),
    }
}

impl TabState {
    /// A check shown without unfolding its section: any but a missing language
    /// server or compiler that the folder's languages do not need
    fn item_shown(&self, item: &DiagItem) -> bool {
        if item.section != DiagSection::LangServers && item.section != DiagSection::Compilers {
            return true;
        }
        item.found.is_some() || !item.checked || self.relevant.as_ref().is_some_and(|r| r.contains(item.id.as_bytes()))
    }
}

/// The fold of a section: "Show 3 other languages" / "Hide the other tools"
fn fold_text(section: DiagSection, unfolded: bool, hidden: u32) -> Vec<u8> {
    if section == DiagSection::Compilers {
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

impl DiagTab {
    fn select_row(&self) {
        let Some(select_id) = self.st.borrow().select_id.clone() else { return };
        for i in 0..self.store.n_items() {
            let matched = self
                .store
                .item(i)
                .and_downcast::<DiagRow>()
                .is_some_and(|r| r.imp().d.borrow().item().is_some_and(|it| it.id.as_bytes() == select_id));
            if matched {
                self.st.borrow_mut().select_id = None;
                self.list.scroll_to(i, gtk::ListScrollFlags::SELECT | gtk::ListScrollFlags::FOCUS, None);
                return;
            }
        }
    }

    /// The rows of the items: sections in order, the other language servers and
    /// compilers folded
    fn fill_store(&self) {
        self.store.remove_all();
        let rows = {
            let mut st = self.st.borrow_mut();
            let Some(items) = st.items.clone() else { return };
            // A folded check to select is unfolded to be seen
            let wanted = st.select_id.as_deref().and_then(|id| diagnostics_find(&items, id));
            if let Some(section) = wanted.filter(|w| !st.item_shown(w)).map(|w| w.section) {
                st.unfolded |= 1u32 << section as u32;
            }
            let family = st.family;
            let item_row = |i: usize| DiagRow::new(RowKind::Item, b"", Some((items.clone(), i)), family);
            let mut rows: Vec<DiagRow> = Vec::new();
            for section in DiagSection::ALL {
                let header = || DiagRow::new(RowKind::Header, section_title(section).as_bytes(), None, family);
                let mut titled = false;
                let mut hidden: u32 = 0;
                for (i, item) in items.iter().enumerate() {
                    if item.section != section {
                        continue;
                    }
                    if !st.item_shown(item) {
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
                let unfolded = st.unfolded & (1u32 << section as u32) != 0;
                let more = DiagRow::new(RowKind::More, &fold_text(section, unfolded, hidden), None, family);
                more.imp().d.borrow_mut().section = section;
                rows.push(more);
                if !unfolded {
                    continue;
                }
                for (i, item) in items.iter().enumerate() {
                    if item.section == section && !st.item_shown(item) {
                        rows.push(item_row(i));
                    }
                }
            }
            rows
        };
        self.store.extend_from_slice(&rows);
        self.select_row();
    }
}

// --- Checks, in a worker thread ---

/// The language servers of every language (the C family once)
fn add_lang_servers(items: &mut Vec<DiagItem>, ini: &[u8]) {
    for lang in CodeLang::ALL.into_iter().filter(|&l| l != CodeLang::None) {
        if lang.family() == CodeLang::C && lang != CodeLang::C {
            continue;
        }
        let Some(key) = lang.server_key() else { continue };
        let commands = lang.server_command_lines(Some(ini)).unwrap_or_default();
        diagnostics_add_lang_server(items, key.as_bytes(), lang.name(), &commands);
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
            let lang = code_lang_from_name(&name).family();
            let key = if lang != CodeLang::None { lang.server_key() } else { None };
            if let Some(key) = key {
                ids.insert([&b"lsp-"[..], key.as_bytes()].concat());
            }
            if let Some(tool) = diagnostics_build_tool_of(&name) {
                ids.insert(tool.as_bytes().to_vec());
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
    family: PackageFamily,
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

fn family_name(family: PackageFamily) -> Option<&'static str> {
    match family {
        PackageFamily::Apt => Some("apt"),
        PackageFamily::Dnf => Some("dnf"),
        PackageFamily::Pacman => Some("pacman"),
        PackageFamily::Zypper => Some("zypper"),
        PackageFamily::Apk => Some("apk"),
        PackageFamily::Brew => Some("Homebrew"),
        _ => None,
    }
}

impl DiagTab {
    fn set_info(&self, info: &[u8]) {
        let info = String::from_utf8_lossy(info);
        self.info.set_text(&info);
        self.info.set_tooltip_text(Some(&info));
    }

    /// Header: "Ubuntu 24.04 LTS · apt · 3 missing"
    fn show_info(&self, os_name: Option<&[u8]>) {
        let s = {
            let st = self.st.borrow();
            let missing =
                st.items.iter().flat_map(|v| v.iter()).filter(|it| it.found.is_none() && st.item_shown(it)).count()
                    as u32;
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
                s.extend_from_slice(tr("nothing missing").as_bytes());
            } else {
                s.extend_from_slice(&printf_u(&ntr("%u missing", "%u missing", missing as u64), &[missing]));
            }
            s
        };
        self.set_info(&s);
    }

    /// Show the results of the checks
    fn show_results(
        &self,
        items: Vec<DiagItem>,
        relevant: Option<HashSet<Vec<u8>>>,
        family: PackageFamily,
        os_name: Option<&[u8]>,
    ) {
        self.store.remove_all();
        {
            let mut st = self.st.borrow_mut();
            st.busy = false;
            st.items = Some(Rc::new(items));
            st.relevant = relevant;
            st.family = family;
        }
        self.fill_store();
        self.show_info(os_name);
    }

    fn on_checked(&self, mut r: LocalChecks) {
        // With libssh the ssh program is not used: not missing
        let ssh = diagnostics_find_mut(&mut r.items, b"ssh");
        if let Some(ssh) = ssh.filter(|s| s.found.is_none() && ssh_session_transport() == Transport::Libssh) {
            ssh.found = Some(tr("Not needed: remote machines use the built-in libssh"));
        }
        self.show_results(r.items, Some(r.relevant), r.family, r.os_name.as_deref());
    }
}

// --- Checks of a remote machine: one command over its shared connection ---

fn transport_short(transport: Transport) -> Vec<u8> {
    match transport {
        Transport::Libssh => b"libssh".to_vec(),
        Transport::OpensshMux => tr("OpenSSH (shared)").into_bytes(),
        Transport::Openssh => b"OpenSSH".to_vec(),
    }
}

fn transport_detail(transport: Transport) -> Vec<u8> {
    match transport {
        Transport::Libssh => tr("libssh (shared connection)").into_bytes(),
        Transport::OpensshMux => tr("OpenSSH (shared master connection)").into_bytes(),
        _ => tr("OpenSSH (separate connections)").into_bytes(),
    }
}

fn add_transport_item(items: &mut Vec<DiagItem>, transport: Transport) {
    diagnostics_add_info(
        items,
        DiagSection::Connection,
        b"ssh-transport",
        N_("SSH transport"),
        &transport_detail(transport),
    );
}

struct RemoteJob {
    tab: Weak<DiagTab>,
    generation: u32,
    items: Vec<DiagItem>,
    name: Vec<u8>, // the machine's name
    transport: Transport,
}

impl RemoteJob {
    /// The reply of the checks' command
    fn on_remote_checked(self, reply: SshReply) {
        let reason = match &reply.error {
            Some(e) => Some(e.message().as_bytes().to_vec()),
            None => Some(reply.err).filter(|e| !e.is_empty()),
        };
        self.remote_checked(Some(&reply.out), reason);
    }

    fn remote_checked(mut self, out: Option<&[u8]>, reason: Option<Vec<u8>>) {
        let Some(tab) = self.tab.upgrade() else { return };
        if self.generation != tab.st.borrow().generation || tab.cancel.is_cancelled() {
            return;
        }
        let Some(out) = out.filter(|o| o.windows(5).any(|w| w == b"@@end")) else {
            let mut info_items = Vec::new();
            add_transport_item(&mut info_items, self.transport);
            tab.show_results(info_items, None, PackageFamily::Unknown, None);
            let reason = reason.unwrap_or_else(|| tr("no reply").into_bytes());
            tab.set_info(&printf_strs(&tr("Cannot check %1$s: %2$s"), &[&self.name, strip(&reason)]));
            return;
        };
        let os_release = diagnostics_remote_apply(&mut self.items, out);
        let os_name = os_release.as_deref().and_then(diagnostics_os_name);
        let unknown = tr("unknown system");
        let transport = transport_short(self.transport);
        let shown =
            printf_strs("%s · %s · %s", &[&self.name, &transport, os_name.as_deref().unwrap_or(unknown.as_bytes())]);
        let family = diagnostics_family(os_release.as_deref().unwrap_or_default());
        tab.show_results(std::mem::take(&mut self.items), None, family, Some(&shown));
    }
}

fn config_ini() -> Vec<u8> {
    path_bytes(&crate::core::app_paths::app_config_path().join("lsp.ini")).into_owned()
}

impl DiagTab {
    /// Check rm: the items with the language servers, the command sent
    fn run_remote_checks(self: &Rc<Self>, rm: &RemoteMachine) {
        let name = machine_name(rm);
        let transport = ssh_session_transport();
        if !rm.is_connected {
            let mut info_items = Vec::new();
            add_transport_item(&mut info_items, transport);
            self.show_results(info_items, None, PackageFamily::Unknown, None);
            self.set_info(&printf_s(
                &tr("%s is not connected: connect to it in the remote view, then Check Again"),
                &name,
            ));
            return;
        }
        let mut items = diagnostics_items(true);
        add_transport_item(&mut items, transport);
        add_lang_servers(&mut items, &config_ini());
        let command = diagnostics_remote_command(&items);
        let generation = self.st.borrow().generation;
        let job = RemoteJob { tab: Rc::downgrade(self), generation, items, name, transport };
        rm.target().exec_async(&command, b"", Some(&self.cancel), move |reply| job.on_remote_checked(reply));
    }

    fn run_checks(self: &Rc<Self>) {
        let (generation, machine_id) = {
            let mut st = self.st.borrow_mut();
            st.generation = st.generation.wrapping_add(1);
            st.busy = true;
            (st.generation, st.machine_id.clone())
        };
        self.info.set_text(&String::from_utf8_lossy(tr("Checking…").as_bytes()));
        if let Some(rm) = machine_id.and_then(|id| machine_copy(self.app, &id)) {
            self.run_remote_checks(&rm);
            return;
        }
        let config_ini = config_ini();
        let base = self.app.explorer.base_dir.get();
        let folder = base.filter(|b| crate::glib::path_is_absolute(b) && !vfs_is_remote(b));
        let weak = Rc::downgrade(self);
        let handle = gio::spawn_blocking(move || check_local(&config_ini, folder.as_deref()));
        glib::spawn_future_local(async move {
            let Ok(r) = handle.await else { return };
            let Some(tab) = weak.upgrade() else { return };
            if tab.st.borrow().generation != generation {
                return;
            }
            tab.on_checked(r);
        });
    }

    fn on_refresh_clicked(self: &Rc<Self>) {
        self.fill_machines();
        let (busy, remote) = {
            let st = self.st.borrow();
            (st.busy, st.machine_id.is_some())
        };
        if !busy || remote {
            self.run_checks(); // a reply that does not come is dropped
        }
    }

    fn on_machine_selected(self: &Rc<Self>) {
        let i = self.machines.selected();
        {
            let mut st = self.st.borrow_mut();
            let id = if i > 0 { st.machine_ids.get(i as usize - 1).cloned() } else { None };
            if id == st.machine_id {
                return;
            }
            st.machine_id = id;
        }
        self.run_checks();
    }

    /// The machines of the dropdown again (the list may have changed); the one
    /// checked stays selected, or this computer when it is gone
    fn fill_machines(&self) {
        let names = gtk::StringList::new(&[] as &[&str]);
        names.append(&String::from_utf8_lossy(tr("This computer").as_bytes()));
        let (selected, any) = {
            let mut st = self.st.borrow_mut();
            st.machine_ids.clear();
            let mut selected: u32 = 0;
            for rm in remote_machines(self.app) {
                let rm = rm.borrow();
                names.append(&String::from_utf8_lossy(&machine_name(&rm)));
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
        let handler = self.machines_handler.borrow();
        if let Some(h) = handler.as_ref() {
            self.machines.block_signal(h);
        }
        self.machines.set_model(Some(&names));
        self.machines.set_selected(selected);
        if let Some(h) = handler.as_ref() {
            self.machines.unblock_signal(h);
        }
        self.machines.set_visible(any);
    }
}

// --- The page ---

fn close_page(app: App) {
    let (Some(closed), Some(nb)) = (app.pages.diagnostics.get(), app.frame.notebook.get()) else { return };
    let focus_back = focus_route::return_target(app, &closed);
    let num = nb.page_num(&closed);
    set_diag_page(app, None);
    if num.is_some() {
        nb.remove_page(num);
    }
    focus_route::return_focus(app, focus_back, &closed);
    drop(closed); // frees the state, once a check still running is done
    app_emit(app, AppEvent::ChromeChanged);
}

/// Put the page in the notebook: after the Git tab and the result pages
fn insert_page(app: App, tab: &DiagTab) {
    let (Some(nb), Some(page)) = (app.frame.notebook.get(), tab.page.upgrade()) else { return };
    let num = |w: Option<gtk::Widget>| w.and_then(|w| nb.page_num(&w)).map_or(-1, |n| n as i32);
    let git_page = git_tab_page(app);
    let mut after = if git_page.is_some() { num(git_page) } else { 0 };
    let pages = [&app.pages.refs, &app.pages.search, &app.pages.help, &app.pages.sysmon];
    for p in pages.into_iter().filter_map(|p| p.get()) {
        after = after.max(num(Some(p)));
    }
    nb.insert_page(&page, Some(&tab.label), u32::try_from(after + 1).ok());
    set_diag_page(app, Some(&page));
    app_emit(app, AppEvent::ChromeChanged);
}

/// Take the page out of the notebook with its tab (held by the value)
fn detach_page(app: App) -> Option<gtk::Widget> {
    let page = app.pages.diagnostics.get()?;
    let nb = app.frame.notebook.get()?;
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
    app_emit(app, AppEvent::ChromeChanged);
    Some(page)
}

fn ensure_page(app: App) -> Option<Rc<DiagTab>> {
    let tab = tab_state(app);
    if tab.is_some() {
        return tab;
    }
    app.frame.notebook.get()?;
    ensure_css();

    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page.add_css_class("diagnostics");
    page.set_hexpand(true);
    page.set_vexpand(true);

    // Header: title, system, Check Again, close button
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    bar.add_css_class("diag-header");
    bar.append(&icon_label("applications-system", Some(tr_static("Diagnostics"))));
    let info = gtk::Label::new(None);
    info.add_css_class("diag-info");
    info.set_xalign(0.0);
    info.set_ellipsize(pango::EllipsizeMode::End);
    info.set_hexpand(true);
    bar.append(&info);
    let machines = gtk::DropDown::new(None::<gio::ListModel>, None::<gtk::Expression>);
    machines.set_tooltip_text(Some(&String::from_utf8_lossy(tr("Machine to Check").as_bytes())));
    machines.set_valign(gtk::Align::Center);
    bar.append(&machines);
    let refresh = icon_button("view-refresh", Some(tr_static("Check Again")));
    bar.append(&refresh);
    let close = icon_button("window-close", Some(tr_static("Close Diagnostics")));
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

    let label = icon_label("applications-system", Some(tr_static("Diagnostics")));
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
        st: RefCell::new(TabState {
            machine_id: active_machine_id(app),
            family: PackageFamily::Unknown,
            ..Default::default()
        }),
    });
    let weak = Rc::downgrade(&tab);
    let w = weak.clone();
    let h = machines.connect_selected_notify(move |_| {
        if let Some(tab) = w.upgrade() {
            tab.on_machine_selected();
        }
    });
    tab.machines_handler.replace(Some(h));
    tab.fill_machines();
    let w = weak.clone();
    refresh.connect_clicked(move |_| {
        if let Some(tab) = w.upgrade() {
            tab.on_refresh_clicked();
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
            tab.on_bind(li);
        }
    });

    set_rust_data(&page, PAGE_KEY, tab.clone());
    insert_page(app, &tab);
    tab.run_checks();
    Some(tab)
}

/// Show the Diagnostics tab (made when missing), the check id selected
pub fn diagnostics_tab_show(app: App, id: Option<&[u8]>) {
    let Some(tab) = ensure_page(app) else { return };
    if let Some(id) = id {
        let busy = {
            let mut st = tab.st.borrow_mut();
            st.select_id = Some(id.to_vec());
            st.busy
        };
        if !busy {
            tab.fill_store();
        }
    }
    // The preview panel holds the tab: show it when hidden
    if let Some(viewer) = app.preview.panel.get().filter(|v| !v.get_visible()) {
        app_layout_begin(app);
        viewer.set_visible(true);
        app_emit(app, AppEvent::ChromeChanged);
        app_emit(app, AppEvent::LayoutRebuilt);
    }
    if let (Some(nb), Some(page)) = (app.frame.notebook.get(), tab.page.upgrade()) {
        nb.set_current_page(nb.page_num(&page));
    }
    tab.list.grab_focus();
}

/// Whether the Diagnostics tab is open
pub fn diagnostics_tab_is_open(app: App) -> bool {
    tab_state(app).is_some()
}

/// Close the Diagnostics tab when it is the page shown
pub fn diagnostics_tab_close_shown(app: App) -> bool {
    let (Some(page), Some(nb)) = (app.pages.diagnostics.get(), app.frame.notebook.get()) else { return false };
    if nb.current_page() != nb.page_num(&page) || !page.is_mapped() {
        return false;
    }
    close_page(app);
    true
}

pub fn diagnostics_tab_workspace_hidden(app: App, ws: &VirtualLayout) {
    let Some(page) = detach_page(app) else { return };
    // The workspace holds the page (an owned reference)
    ws.diagnostics_page.set(Some(page));
}

pub fn diagnostics_tab_workspace_shown(app: App, ws: &VirtualLayout) {
    if !ws.diagnostics_page.is_set() {
        return;
    }
    // The workspace's reference, taken over
    let page: gtk::Widget = ws.diagnostics_page.take().expect("a page held");
    if let Some(tab) = rust_data::<_, DiagTab>(&page, PAGE_KEY) {
        if app.frame.notebook.get().is_some() && !app.pages.diagnostics.is_set() {
            insert_page(app, &tab);
        }
    }
}

pub fn diagnostics_tab_workspace_removed(app: App, ws: &VirtualLayout) {
    if app.workspaces.current.get() >= 0
        && app.workspaces.current.get() < app.workspaces.count.get()
        && std::ptr::eq(ws, &app.workspaces.layouts[app.workspaces.current.get() as usize])
    {
        drop(detach_page(app));
    }
    ws.diagnostics_page.clear();
}
