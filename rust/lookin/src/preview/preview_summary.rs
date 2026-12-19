//! Summaries for explorer rows without file content
//! (preview/preview_summary.rs): the local and remote machines, disks,
//! WSL distributions, containers, notebooks, bookmark folders, the notes
//! trash, saved searches and Canvas notes, as typed lines and as plain text.

use crate::canvas::canvas_doc::{self, canvas_doc_free, canvas_doc_load, canvas_doc_to_markdown, BLOCK_IMAGE, BLOCK_SHAPE, BLOCK_TABLE, BLOCK_TEXT};
use crate::core::app_types::PREVIEW_BYTES;
use crate::core::containers::Container;
use crate::core::disk_volumes::{disk_volume_glyph, disk_volume_kind_name, DiskVolume};
use crate::core::file_types::file_family_name;
use crate::core::file_types::FILE_FAMILY_OTHER;
use crate::core::remote_disks::Disk;
use crate::core::wsl_distros::{self, WslDistro};
use crate::explorer::explorer_row::ExplorerRow;
use crate::explorer::explorer_row::{explorer_row_child, explorer_row_is, explorer_row_n_children};
use crate::explorer::remote_store::RemoteMachine;
use crate::gettext::{ctr_static_cstr, ntr, tr};
use crate::glib::{self, cstr, cstring};
use crate::notes::note_types::NOTE_TYPE_CANVAS;
use crate::notes::note_types::{note_type_from_badge, note_type_from_filename, note_type_name};
use crate::search::deep_query::{DEEP_KIND_FILES, DEEP_KIND_FOLDERS};
use crate::search::deep_search_store::{deep_search_store_load, deep_search_store_path, deep_search_target_id, SavedDeepSearch, TextSearchOptions};
use std::ffi::{c_int, c_long, CStr, CString};
use std::ptr::null_mut;

/// Item name column (longer names are not padded)
pub const PREVIEW_SUMMARY_NAME_MAX: c_long = 40;

const NAME_MAX: c_long = PREVIEW_SUMMARY_NAME_MAX;
const FIELD_WIDTH: c_long = 14; // label column of "Label: value" lines
const KEY_WIDTH: c_long = 26; // key column of the shortcut lists

// PreviewSummaryKind
pub const PREVIEW_SUMMARY_TITLE: c_int = 0;
pub const PREVIEW_SUMMARY_FIELD: c_int = 1;
pub const PREVIEW_SUMMARY_HEADING: c_int = 2;
pub const PREVIEW_SUMMARY_ITEM: c_int = 3;
pub const PREVIEW_SUMMARY_KEY: c_int = 4;
pub const PREVIEW_SUMMARY_NOTE: c_int = 5;
pub const PREVIEW_SUMMARY_TEXT: c_int = 6;
const TITLE: c_int = PREVIEW_SUMMARY_TITLE;
const FIELD: c_int = PREVIEW_SUMMARY_FIELD;
const HEADING: c_int = PREVIEW_SUMMARY_HEADING;
const ITEM: c_int = PREVIEW_SUMMARY_ITEM;
const KEY: c_int = PREVIEW_SUMMARY_KEY;
const NOTE: c_int = PREVIEW_SUMMARY_NOTE;
const TEXT: c_int = PREVIEW_SUMMARY_TEXT;

/// One typed line of a summary
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreviewSummaryLine {
    pub kind: c_int,
    pub text: Vec<u8>,
    /// None for none (empty values are stored as none)
    pub detail: Option<Vec<u8>>,
    pub glyph: Option<CString>,
    pub file_icon: Option<CString>,
}

/// The lines of a summary
pub type PreviewSummaryLines = Vec<PreviewSummaryLine>;

/// Empty strings are stored as none
fn non_empty(s: Option<&[u8]>) -> Option<Vec<u8>> {
    s.filter(|v| !v.is_empty()).map(<[u8]>::to_vec)
}

fn add_line<'a>(lines: &'a mut PreviewSummaryLines, kind: c_int, text: &[u8], detail: Option<&[u8]>) -> &'a mut PreviewSummaryLine {
    lines.push(PreviewSummaryLine { kind, text: text.to_vec(), detail: non_empty(detail), glyph: None, file_icon: None });
    lines.last_mut().expect("the line just added")
}

fn add_field(lines: &mut PreviewSummaryLines, label: &CStr, value: &[u8]) {
    add_line(lines, FIELD, label.to_bytes(), Some(value));
}

fn add_title(lines: &mut PreviewSummaryLines, title: &[u8], glyph: &CStr) {
    add_line(lines, TITLE, title, None).glyph = Some(glyph.into());
}

/// The icon a row shows in the explorer: its glyph, else its file-type icon
///
/// # Safety
/// `row` an ExplorerRow.
unsafe fn line_set_row_icon(line: &mut PreviewSummaryLine, row: *const ExplorerRow) {
    line.glyph = cstr((*row).glyph).filter(|g| !g.is_empty()).map(cstring);
    if line.glyph.is_none() {
        line.file_icon = cstr((*row).icon_name).filter(|i| !i.is_empty()).map(cstring);
    }
}

/// A key of the shortcut lists, looked up in the "key" context (the keys
/// meant for translation are marked where they are written)
fn key(keys: &'static str) -> &'static CStr {
    ctr_static_cstr("key", keys)
}

fn add_shortcuts(lines: &mut PreviewSummaryLines, list: &[(&CStr, CString)]) {
    add_line(lines, HEADING, tr("Shortcuts").to_bytes(), None);
    for (keys, action) in list {
        add_line(lines, KEY, keys.to_bytes(), Some(action.to_bytes()));
    }
}

/// Plain text of a Pango markup badge ("" when empty or invalid)
fn markup_to_text(markup: Option<&[u8]>) -> Vec<u8> {
    let Some(markup) = markup.filter(|m| !m.is_empty()) else { return Vec::new() };
    let Ok(markup) = std::str::from_utf8(markup) else { return Vec::new() };
    gtk4::pango::parse_markup(markup, '\0').map_or(Vec::new(), |(_, text, _)| text.as_bytes().to_vec())
}

/// s if not empty
fn nonempty(s: Option<&[u8]>) -> Option<&[u8]> {
    s.filter(|s| !s.is_empty())
}

/// # Safety
/// `rm` is NULL or a RemoteMachine.
pub unsafe fn preview_summary_remote_lines(rm: *const RemoteMachine) -> Option<PreviewSummaryLines> {
    let rm = rm.as_ref()?;
    let keys = [
        (ctr_static_cstr("key", "Enter / c / Double-click"), tr("Connect and browse remote files in Explorer")),
        (key("t"), tr("Open SSH terminal to this machine")),
        (key("F2 / r"), tr("Edit machine configuration")),
        (key("d / Delete"), tr("Remove machine")),
        (key("a"), tr("Add new remote machine")),
        (key("F5"), tr("Re-scan ~/.ssh/config")),
    ];
    let mut lines = Vec::new();
    let unknown = tr("Unknown");
    let name = cstr(rm.name).unwrap_or(unknown.to_bytes());
    let connected = rm.is_connected != 0;
    add_title(&mut lines, &glib::printf_s(&tr("Remote Machine: %s"), name), if connected { c"remote-connected" } else { c"remote" });
    add_field(&mut lines, &tr("Status"), if connected { tr("Connected (files over SFTP)") } else { tr("Disconnected") }.to_bytes());
    let none = tr("(none)");
    add_field(&mut lines, &tr("Host"), cstr(rm.host).unwrap_or(none.to_bytes()));
    let default = tr("(default)");
    add_field(&mut lines, &tr("User"), nonempty(cstr(rm.user)).unwrap_or(default.to_bytes()));
    add_field(&mut lines, &tr("Port"), rm.port.to_string().as_bytes());
    add_field(&mut lines, &tr("Remote Path"), cstr(rm.remote_path).unwrap_or(b"~"));
    if let Some(identity) = nonempty(cstr(rm.identity_file)) {
        add_field(&mut lines, &tr("Identity Key"), identity);
    }
    add_field(&mut lines, &tr("Source"),
              if rm.from_ssh_config != 0 { tr("Auto-discovered from ~/.ssh/config") } else { tr("Configured manually") }.to_bytes());
    add_shortcuts(&mut lines, &keys);
    Some(lines)
}

pub fn preview_summary_local_lines(host: Option<&[u8]>, user: Option<&[u8]>, home: Option<&[u8]>, system: Option<&[u8]>,
                                   current: bool) -> PreviewSummaryLines {
    let keys = [
        (ctr_static_cstr("key", "Enter / c / Double-click"), tr("Browse the files of this computer in Explorer")),
        (key("t"), tr("Open a terminal on this computer")),
        (key("a"), tr("Add new remote machine")),
    ];
    let mut lines = Vec::new();
    let unknown = tr("Unknown");
    let host = nonempty(host).unwrap_or(unknown.to_bytes());
    add_title(&mut lines, &glib::printf_s(&tr("Local Machine: %s"), host), c"computer");
    add_field(&mut lines, &tr("Status"),
              if current { tr("Browsed in this workspace") } else { tr("Available (a remote machine is browsed here)") }.to_bytes());
    let none = tr("(none)");
    add_field(&mut lines, &tr("User"), nonempty(user).unwrap_or(none.to_bytes()));
    add_field(&mut lines, &tr("Home Folder"), nonempty(home).unwrap_or(none.to_bytes()));
    if let Some(system) = nonempty(system) {
        add_field(&mut lines, &tr("System"), system);
    }
    add_shortcuts(&mut lines, &keys);
    lines
}

pub fn preview_summary_remote_disk_lines(machine: Option<&[u8]>, d: Option<&Disk>) -> Option<PreviewSummaryLines> {
    let d = d?;
    let keys = [(ctr_static_cstr("key", "Enter / c / Double-click"), tr("Browse the disk in Explorer")),
                (key("t"), tr("Open an SSH terminal in the disk"))];
    let mut lines = Vec::new();
    add_title(&mut lines, &glib::printf_s(&tr("Disk: %s"), &d.name), disk_volume_glyph(d.kind));
    add_field(&mut lines, &tr("Kind"), disk_volume_kind_name(d.kind).to_bytes());
    if let Some(machine) = nonempty(machine) {
        add_field(&mut lines, &tr("Machine"), machine);
    }
    // (up to a NUL byte, as the C strings they were)
    let (target, source, fstype) = (glib::until_nul(&d.target), glib::until_nul(&d.source), glib::until_nul(&d.fstype));
    add_field(&mut lines, &tr("Mount Folder"), target);
    if !source.is_empty() {
        add_field(&mut lines, &tr("Device"), source);
    }
    if !fstype.is_empty() {
        add_field(&mut lines, &tr("File System"), fstype);
    }
    if d.size > 0 {
        add_field(&mut lines, &tr("Size"), &glib::format_size(d.size));
        add_field(&mut lines, &tr("Free"), &glib::format_size(d.avail));
    }
    add_shortcuts(&mut lines, &keys);
    Some(lines)
}

pub fn preview_summary_container_info_lines(engine: Option<&[u8]>, machine: Option<&[u8]>, c: Option<&Container>)
                                            -> Option<PreviewSummaryLines> {
    let c = c?;
    let keys = [
        (key("Enter / t"), tr("Open a terminal in the container")),
        (key("c"), tr("Start the container, or stop it when it runs")),
        (ctr_static_cstr("key", "Right-click"), tr("Start, stop, restart")),
    ];
    let mut lines = Vec::new();
    add_title(&mut lines, &glib::printf_s(&tr("Container: %s"), c.name.to_bytes()), if c.running { c"container-running" } else { c"container" });
    add_field(&mut lines, &tr("Image"), c.image.to_bytes());
    add_field(&mut lines, &tr("Status"), if !c.status.is_empty() { &c.status } else { &c.state }.to_bytes());
    if !c.ports.is_empty() {
        add_field(&mut lines, &tr("Ports"), c.ports.to_bytes());
    }
    if !c.created.is_empty() {
        add_field(&mut lines, &tr("Created"), c.created.to_bytes());
    }
    add_field(&mut lines, &tr("Id"), c.id.to_bytes());
    if let Some(engine) = engine {
        add_field(&mut lines, &tr("Engine"), engine);
    }
    if let Some(machine) = nonempty(machine) {
        add_field(&mut lines, &tr("Machine"), machine);
    }
    add_shortcuts(&mut lines, &keys);
    Some(lines)
}

/// # Safety
/// `d` is NULL or a WslDistro.
pub unsafe fn preview_summary_wsl_lines(d: *const WslDistro) -> Option<PreviewSummaryLines> {
    let d = d.as_ref()?;
    let keys = [
        (ctr_static_cstr("key", "Enter / c / Double-click"), tr("Browse the distribution's files in Explorer (starts it)")),
        (key("t"), tr("Open a terminal in the distribution")),
        (ctr_static_cstr("key", "Right-click"), tr("Stop the distribution (wsl --terminate)")),
    ];
    let mut lines = Vec::new();
    let name = cstr(d.name);
    add_title(&mut lines, &glib::printf_s(&tr("WSL Distribution: %s"), name.unwrap_or(b"(null)")),
              if d.running != 0 { c"computer-running" } else { c"computer" });
    add_field(&mut lines, &tr("Status"), if d.running != 0 { tr("Running") } else { tr("Stopped") }.to_bytes());
    if d.version > 0 {
        add_field(&mut lines, &tr("Version"), format!("WSL {}", d.version).as_bytes());
    }
    add_field(&mut lines, &tr("Default"), if d.is_default != 0 { tr("Yes") } else { tr("No") }.to_bytes());
    add_field(&mut lines, &tr("Files"), &wsl_distros::distro_path(name.unwrap_or_default()));
    add_shortcuts(&mut lines, &keys);
    Some(lines)
}

pub fn preview_summary_disk_lines(v: Option<&DiskVolume>) -> Option<PreviewSummaryLines> {
    let v = v?;
    let keys = [
        (ctr_static_cstr("key", "Enter / Double-click"), tr("Browse the disk in Explorer (mounted first if needed)")),
        (key("c"), tr("Mount / unmount the disk (eject a removable one)")),
        (key("t"), tr("Open a terminal in the disk")),
    ];
    let mut lines = Vec::new();
    add_title(&mut lines, &glib::printf_s(&tr("Disk: %s"), v.name.to_bytes()), disk_volume_glyph(v.kind));
    add_field(&mut lines, &tr("Kind"), disk_volume_kind_name(v.kind).to_bytes());
    add_field(&mut lines, &tr("Status"), if v.path.is_none() { tr("Not mounted") } else { tr("Mounted") }.to_bytes());
    if let Some(path) = &v.path {
        add_field(&mut lines, &tr("Mount Folder"), path.to_bytes());
    }
    if let Some(device) = v.device.as_ref().filter(|d| !d.is_empty()) {
        add_field(&mut lines, &tr("Device"), device.to_bytes());
    }
    if v.can_eject {
        add_field(&mut lines, &tr("Eject"), tr("Yes (c ejects it)").to_bytes());
    }
    add_shortcuts(&mut lines, &keys);
    Some(lines)
}

/// # Safety
/// `row` an ExplorerRow.
unsafe fn is(row: *mut ExplorerRow, kind: &CStr) -> bool {
    explorer_row_is(row, kind.as_ptr()) != 0
}

/// Children of a row, placeholders (type "-") excluded
///
/// # Safety
/// `row` an ExplorerRow, alive while they are read.
unsafe fn children(row: *mut ExplorerRow) -> impl Iterator<Item = *mut ExplorerRow> {
    (0..explorer_row_n_children(row)).map(move |i| explorer_row_child(row, i)).filter(|&c| !is(c, c"-"))
}

fn add_count(lines: &mut PreviewSummaryLines, label: &CStr, n: usize) {
    add_line(lines, FIELD, label.to_bytes(), Some(n.to_string().as_bytes()));
}

/// The block kinds and Markdown text of the Canvas page in dir, None when
/// it cannot be read
fn canvas_page(dir: &[u8]) -> Option<(Vec<c_int>, Vec<u8>)> {
    let dir = cstring(dir);
    // SAFETY: a C string; the document loaded is read, then freed here
    unsafe {
        let doc = canvas_doc_load(dir.as_ptr(), null_mut());
        if doc.is_null() {
            return None;
        }
        let kinds: Vec<c_int> = canvas_doc::blocks(doc).iter().map(|&b| (*b).kind).collect();
        let md = glib::take(canvas_doc_to_markdown(doc, std::ptr::null())).unwrap_or_default();
        canvas_doc_free(doc);
        Some((kinds, md))
    }
}

pub fn preview_summary_canvas_lines(name: Option<&[u8]>, path: Option<&[u8]>) -> Option<PreviewSummaryLines> {
    let path = path?;
    let fs_path = glib::path_from_bytes(path);
    if note_type_from_filename(path) != NOTE_TYPE_CANVAS || !fs_path.is_dir() {
        return None;
    }
    let keys = [
        (key("Enter"), tr("Edit the canvas (Canvas tab)")),
        (key("F2 / r"), tr("Rename the note")),
        (key("m"), tr("Move the note to another notebook")),
        (key("d / Delete"), tr("Move the note to the trash")),
    ];
    let mut lines = Vec::new();
    let title = glib::printf_s(&tr("Canvas: %s"), name.unwrap_or_default());
    let base = fs_path.file_name().unwrap_or(fs_path.as_os_str()); // a canvas directory: never ".." nor "/"
    add_line(&mut lines, TITLE, &title, None).file_icon = Some(cstring(base.as_encoded_bytes()));

    // Bounded read: a larger page is only opened in the Canvas tab
    let too_large = std::fs::metadata(fs_path.join("page.xml")).is_ok_and(|m| m.len() > (PREVIEW_BYTES as u64));
    let page = if too_large { None } else { canvas_page(path) };
    if let Some((kinds, _)) = &page {
        let count = |k: c_int| kinds.iter().filter(|&&x| x == k).count();
        add_count(&mut lines, &tr("Text boxes"), count(BLOCK_TEXT));
        add_count(&mut lines, &tr("Pictures"), count(BLOCK_IMAGE));
        if count(BLOCK_SHAPE) > 0 {
            add_count(&mut lines, &tr("Shapes"), count(BLOCK_SHAPE));
        }
        if count(BLOCK_TABLE) > 0 {
            add_count(&mut lines, &tr("Tables"), count(BLOCK_TABLE));
        }
    }
    add_field(&mut lines, &tr("Location"), path);
    match &page {
        None => {
            let note = if too_large { tr("(too large to preview: Enter opens it)") } else { tr("(unreadable page)") };
            add_line(&mut lines, NOTE, note.to_bytes(), None);
        }
        Some((_, md)) if !md.is_empty() => {
            add_line(&mut lines, TEXT, md, None);
        }
        Some(_) => {
            add_line(&mut lines, NOTE, tr("(empty)").to_bytes(), None);
        }
    }
    add_shortcuts(&mut lines, &keys);
    Some(lines)
}

fn format_range(from: Option<&[u8]>, to: Option<&[u8]>) -> Option<Vec<u8>> {
    match (nonempty(from), nonempty(to)) {
        (Some(from), Some(to)) => {
            // TRANSLATORS: a size or date range in a saved search summary, e.g. "10M to 100M"
            Some(glib::printf_strs(&tr("%1$s to %2$s"), &[from, to]))
        }
        (Some(from), None) => {
            // TRANSLATORS: lower bound of a size or date range, e.g. "from 7d"
            Some(glib::printf_s(&tr("from %s"), from))
        }
        (None, Some(to)) => {
            // TRANSLATORS: upper bound of a size or date range, e.g. "up to 10M"
            Some(glib::printf_s(&tr("up to %s"), to))
        }
        (None, None) => None,
    }
}

fn format_search_options(opts: &TextSearchOptions) -> Option<Vec<u8>> {
    let mut items = Vec::new();
    if opts.match_case != 0 {
        items.push(tr("Match case"));
    }
    if opts.whole_word != 0 && opts.fuzzy == 0 {
        items.push(tr("Whole word"));
    }
    if opts.regex != 0 {
        items.push(tr("Regular expression"));
    } else if opts.fuzzy != 0 {
        items.push(tr("Letters in order"));
    }
    let s: Vec<u8> = items.iter().map(|i| i.to_bytes()).collect::<Vec<_>>().join(&b", "[..]);
    (!s.is_empty()).then_some(s)
}

pub fn preview_summary_search_lines(name: Option<&[u8]>, saved: Option<&SavedDeepSearch>) -> Option<PreviewSummaryLines> {
    let saved = saved?;
    fn p(o: &Option<CString>) -> Option<&[u8]> {
        o.as_deref().map(CStr::to_bytes)
    }
    let keys = [
        (key("Enter"), tr("Run this search in Deep Search")),
        (key("F2 / r"), tr("Rename or move bookmark")),
        (key("d / Delete"), tr("Delete bookmark")),
        (key("Shift+K / Shift+J"), tr("Move bookmark up / down")),
    ];
    let mut lines = Vec::new();
    add_title(&mut lines, &glib::printf_s(&tr("Saved Search: %s"), name.unwrap_or_default()), c"edit-find");
    let current = tr("Current folder");
    let folder = nonempty(p(&saved.folder)).filter(|_| !saved.use_current_folder);
    add_field(&mut lines, &tr("Folder"), folder.unwrap_or(current.to_bytes()));
    if let Some(name) = nonempty(p(&saved.name)) {
        add_field(&mut lines, &tr("Name"), name);
    }
    if saved.family >= 0 && saved.family < FILE_FAMILY_OTHER {
        add_field(&mut lines, &tr("Category"), file_family_name(saved.family).to_bytes());
    } else if let Some(ext) = nonempty(p(&saved.extensions)) {
        add_field(&mut lines, &tr("Extensions"), ext);
    }
    if let Some(content) = nonempty(p(&saved.content)) {
        add_field(&mut lines, &tr("Contains"), content);
        if let Some(opts) = format_search_options(&saved.content_opts) {
            add_field(&mut lines, &tr("Options"), &opts);
        }
    }
    if saved.kind == DEEP_KIND_FILES {
        add_field(&mut lines, &tr("Type"), tr("Files").to_bytes());
    } else if saved.kind == DEEP_KIND_FOLDERS {
        add_field(&mut lines, &tr("Type"), tr("Folders").to_bytes());
    }
    if let Some(size) = format_range(p(&saved.min_size), p(&saved.max_size)) {
        add_field(&mut lines, &tr("Size"), &size);
    }
    if let Some(dates) = format_range(p(&saved.after), p(&saved.before)) {
        add_field(&mut lines, &tr("Last change"), &dates);
    }
    if let Some(exclude) = nonempty(p(&saved.exclude)) {
        add_field(&mut lines, &tr("Exclude"), exclude);
    }
    if let Some(depth) = nonempty(p(&saved.depth)) {
        add_field(&mut lines, &tr("Depth"), depth);
    }
    if saved.hidden {
        add_field(&mut lines, &tr("Hidden entries"), tr("Yes").to_bytes());
    }
    if !saved.one_filesystem {
        add_field(&mut lines, &tr("This filesystem only"), tr("No").to_bytes());
    }
    add_shortcuts(&mut lines, &keys);
    Some(lines)
}

/// One line per child, placeholder rows (type "-") skipped
///
/// # Safety
/// `row` an ExplorerRow.
unsafe fn add_items(lines: &mut PreviewSummaryLines, row: *mut ExplorerRow) -> usize {
    let mut n = 0;
    for child in children(row) {
        let badge_text = markup_to_text(cstr((*child).badge));
        let child_name = cstr((*child).name).unwrap_or(b"(null)");
        let child_path = cstr((*child).path);
        let (name, detail): (Vec<u8>, Option<Vec<u8>>) = if is(child, c"bm_folder") {
            let count = children(child).count() as u64;
            let detail = ntr("folder, %u item", "folder, %u items", count);
            ([child_name, b"/"].concat(), Some(glib::printf_u(&detail, &[count as u32])))
        } else if is(child, c"bookmark") {
            let detail = if child_path.and_then(deep_search_target_id).is_none() {
                child_path.map(<[u8]>::to_vec)
            } else {
                Some(tr("Saved search").into_bytes())
            };
            (child_name.to_vec(), detail)
        } else if is(child, c"note") {
            (child_name.to_vec(), Some(note_type_name(note_type_from_badge(&badge_text)).to_bytes().to_vec()))
        } else {
            (child_name.to_vec(), Some(badge_text)) // e.g. "from General"
        };
        let line = add_line(lines, ITEM, &name, detail.as_deref());
        line_set_row_icon(line, child);
        n += 1;
    }
    n
}

/// # Safety
/// `row` is NULL or an ExplorerRow.
pub unsafe fn preview_summary_container_lines(row: *mut ExplorerRow) -> Option<PreviewSummaryLines> {
    if row.is_null() {
        return None;
    }
    let name = cstr((*row).name).unwrap_or_default();
    let path = cstr((*row).path);
    if is(row, c"bookmark") {
        if let Some(id) = path.and_then(deep_search_target_id) {
            let saved = deep_search_store_path(id).and_then(|spath| deep_search_store_load(&spath));
            if saved.is_some() {
                return preview_summary_search_lines(Some(name), saved.as_ref());
            }
            let mut lines = Vec::new();
            add_title(&mut lines, &glib::printf_s(&tr("Saved Search: %s"), name), c"edit-find");
            add_line(&mut lines, NOTE, tr("(saved search file missing)").to_bytes(), None);
            return Some(lines);
        }
    }
    if let Some(canvas) = preview_summary_canvas_lines(Some(name), path) {
        return Some(canvas);
    }
    let is_notebook = is(row, c"notebook");
    let is_bm_folder = is(row, c"bm_folder");
    let is_trash = is(row, c"trash");
    let is_remote_folder = is(row, c"remote_folder");
    let is_disks = is(row, c"machine_disks") || is(row, c"remote_disks");
    let is_wsl = is(row, c"machine_wsl");
    let is_containers = is(row, c"containers");
    if !(is_notebook || is_bm_folder || is_trash || is_remote_folder || is_disks || is_wsl || is_containers) {
        return None;
    }

    let (title, count_label, list_title, show_path) = if is_notebook {
        (glib::printf_s(&tr("Notebook: %s"), name), tr("Notes"), tr("Notes"), true)
    } else if is_bm_folder {
        (glib::printf_s(&tr("Bookmark Folder: %s"), name), tr("Items"), tr("Contents"), false)
    } else if is_remote_folder {
        (glib::printf_s(&tr("Remote Folder: %s"), name), tr("Machines"), tr("Machines"), false)
    } else if is_disks {
        (tr("Disks").into_bytes(), tr("Disks"), tr("Disks"), false)
    } else if is_containers {
        (name.to_vec(), tr("Containers"), tr("Containers"), false)
    } else if is_wsl {
        (b"WSL".to_vec(), tr("Distributions"), tr("Distributions"), false)
    } else {
        (tr("Trash").into_bytes(), tr("Notes"), tr("Trashed notes"), true)
    };
    let mut lines = Vec::new();
    line_set_row_icon(add_line(&mut lines, TITLE, &title, None), row);
    add_count(&mut lines, &count_label, children(row).count());
    if let Some(path) = nonempty(path).filter(|_| show_path) {
        add_field(&mut lines, &tr("Location"), path);
    }

    let heading_at = lines.len();
    add_line(&mut lines, HEADING, list_title.to_bytes(), None);
    if add_items(&mut lines, row) == 0 {
        lines.remove(heading_at);
        add_line(&mut lines, NOTE, tr("(empty)").to_bytes(), None);
    }

    let keys: Vec<(&CStr, CString)> = if is_notebook {
        vec![
            (key("a / Shift+A"), tr("New note / new notebook")),
            (key("F2 / r"), tr("Edit notebook (name and icon)")),
            (key("d / Delete"), tr("Delete notebook")),
            (key("Shift+K / Shift+J"), tr("Move notebook up / down")),
        ]
    } else if is_bm_folder {
        vec![
            (key("Enter / l"), tr("Expand / collapse folder")),
            (key("a / Shift+A"), tr("Add bookmark / new folder here")),
            (key("F2 / r"), tr("Edit folder (name and icon)")),
            (key("d / Delete"), tr("Delete folder")),
            (key("Shift+K / Shift+J"), tr("Move folder up / down")),
        ]
    } else if is_disks || is_wsl || is_containers {
        vec![(key("Enter / l"), tr("Expand / collapse the list"))]
    } else if is_remote_folder {
        vec![
            (key("Enter / l"), tr("Expand / collapse folder")),
            (key("a / Shift+A"), tr("Add machine here / new folder")),
            (key("F2 / r"), tr("Edit folder (name and icon)")),
            (key("d / Delete"), tr("Delete folder (its machines move to the top level)")),
        ]
    } else {
        vec![
            (key("Shift+R"), tr("Restore the selected trashed note to its notebook")),
            (key("d / Delete"), tr("Delete the selected trashed note permanently")),
            (ctr_static_cstr("key", "Trash toolbar button"), tr("Empty the trash")),
        ]
    };
    add_shortcuts(&mut lines, &keys);
    Some(lines)
}

// ---- Plain text form ----

/// Characters of UTF-8 text (as g_utf8_strlen() counts them)
pub fn char_len(s: &[u8]) -> c_long {
    s.iter().filter(|&&b| (b & 0xC0) != 0x80).count() as c_long
}

/// Append text padded with spaces to width characters
fn append_padded(out: &mut Vec<u8>, text: &[u8], width: c_long) {
    out.extend_from_slice(text);
    for _ in char_len(text)..width {
        out.push(b' ');
    }
}

fn with_colon(label: &[u8]) -> Vec<u8> {
    // TRANSLATORS: a field label or a list heading followed by a colon, "Host:"
    glib::printf_s(&tr("%s:"), label)
}

/// Width of the item column: the widest of the items from line i (names
/// longer than PREVIEW_SUMMARY_NAME_MAX count as that)
pub fn preview_summary_item_width(lines: &[PreviewSummaryLine], i: usize) -> c_long {
    lines.iter().skip(i).take_while(|l| l.kind == ITEM).fold(0, |w, l| w.max(char_len(&l.text).min(NAME_MAX)))
}

pub fn preview_summary_to_text(lines: &[PreviewSummaryLine]) -> Vec<u8> {
    let mut s = Vec::new();
    let mut item_width = 0;
    for (i, line) in lines.iter().enumerate() {
        let text = glib::until_nul(&line.text);
        let detail = line.detail.as_deref().map(glib::until_nul);
        match line.kind {
            TITLE => {
                s.extend_from_slice(text);
                s.push(b'\n');
                s.extend(std::iter::repeat_n(b'=', char_len(text).max(0) as usize));
                s.extend_from_slice(b"\n\n");
            }
            FIELD => {
                s.extend_from_slice(b"  ");
                append_padded(&mut s, &with_colon(text), FIELD_WIDTH);
                s.push(b' ');
                s.extend_from_slice(detail.unwrap_or_default());
                s.push(b'\n');
            }
            HEADING => {
                s.push(b'\n');
                s.extend_from_slice(&with_colon(text));
                s.push(b'\n');
                item_width = preview_summary_item_width(lines, i + 1);
            }
            ITEM => {
                s.extend_from_slice("  • ".as_bytes());
                append_padded(&mut s, text, item_width);
                if let Some(d) = detail {
                    s.extend_from_slice(b"   ");
                    s.extend_from_slice(d);
                }
                s.push(b'\n');
            }
            KEY => {
                s.extend_from_slice("  • ".as_bytes());
                append_padded(&mut s, text, KEY_WIDTH);
                s.push(b' ');
                s.extend_from_slice(detail.unwrap_or_default());
                s.push(b'\n');
            }
            NOTE => {
                s.push(b'\n');
                s.extend_from_slice(text);
                s.push(b'\n');
            }
            TEXT => {
                s.push(b'\n');
                s.extend_from_slice(text);
            }
            _ => {}
        }
    }
    // (up to a NUL byte, as the C string it was)
    glib::until_nul(&s).to_vec()
}

fn to_text(lines: Option<PreviewSummaryLines>) -> Option<Vec<u8>> {
    lines.map(|l| preview_summary_to_text(&l))
}

/// # Safety
/// As preview_summary_remote_lines().
pub unsafe fn preview_summary_remote(rm: *const RemoteMachine) -> Option<Vec<u8>> {
    to_text(preview_summary_remote_lines(rm))
}

pub fn preview_summary_local(host: Option<&[u8]>, user: Option<&[u8]>, home: Option<&[u8]>, system: Option<&[u8]>,
                             current: bool) -> Vec<u8> {
    preview_summary_to_text(&preview_summary_local_lines(host, user, home, system, current))
}

pub fn preview_summary_remote_disk(machine: Option<&[u8]>, d: Option<&Disk>) -> Option<Vec<u8>> {
    to_text(preview_summary_remote_disk_lines(machine, d))
}

pub fn preview_summary_container_info(engine: Option<&[u8]>, machine: Option<&[u8]>, c: Option<&Container>) -> Option<Vec<u8>> {
    to_text(preview_summary_container_info_lines(engine, machine, c))
}

/// # Safety
/// As preview_summary_wsl_lines().
pub unsafe fn preview_summary_wsl(d: *const WslDistro) -> Option<Vec<u8>> {
    to_text(preview_summary_wsl_lines(d))
}

pub fn preview_summary_disk(v: Option<&DiskVolume>) -> Option<Vec<u8>> {
    to_text(preview_summary_disk_lines(v))
}

/// # Safety
/// As preview_summary_container_lines().
pub unsafe fn preview_summary_container(row: *mut ExplorerRow) -> Option<Vec<u8>> {
    to_text(preview_summary_container_lines(row))
}

pub fn preview_summary_canvas(name: Option<&[u8]>, path: Option<&[u8]>) -> Option<Vec<u8>> {
    to_text(preview_summary_canvas_lines(name, path))
}

pub fn preview_summary_search(name: Option<&[u8]>, saved: Option<&SavedDeepSearch>) -> Option<Vec<u8>> {
    to_text(preview_summary_search_lines(name, saved))
}
