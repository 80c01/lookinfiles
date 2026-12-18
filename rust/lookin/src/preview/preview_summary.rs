//! Summaries for explorer rows without file content
//! (preview/preview_summary.rs): the local and remote machines, disks,
//! WSL distributions, containers, notebooks, bookmark folders, the notes
//! trash, saved searches and Canvas notes, as typed lines and as plain text.

use crate::canvas::canvas_doc::{self, canvas_doc_free, canvas_doc_load, canvas_doc_to_markdown, CanvasDoc, BLOCK_IMAGE, BLOCK_SHAPE, BLOCK_TABLE, BLOCK_TEXT};
use crate::core::containers::Container;
use crate::core::disk_volumes::{disk_volume_glyph, disk_volume_kind_name, DiskVolume};
use crate::core::remote_disks::Disk;
use crate::core::wsl_distros::{self, WslDistro};
use crate::gettext::{ctr_static, ntr, tr};
use crate::glib::{self, cstr, cstring, GPtrArray, Gboolean};
use crate::notes::note_types::{note_type_from_badge, note_type_from_filename, note_type_name};
use crate::search::deep_search_store::{deep_search_store_load, deep_search_store_path, deep_search_target_id, saved_deep_search_free, SavedDeepSearch, TextSearchOptions};
use std::ffi::{c_char, c_int, c_long, c_uint, c_void, CStr, CString};
use std::ptr::{null, null_mut};
use crate::core::file_types::file_family_name;
use crate::explorer::explorer_row::{explorer_row_child, explorer_row_is, explorer_row_n_children};

/// Item name column (longer names are not padded)
pub const PREVIEW_SUMMARY_NAME_MAX: c_long = 40;

const NAME_MAX: c_long = 40; // PREVIEW_SUMMARY_NAME_MAX
const FIELD_WIDTH: c_long = 14; // label column of "Label: value" lines
const KEY_WIDTH: c_long = 26; // key column of the shortcut lists
use crate::core::app_types::PREVIEW_BYTES;
use crate::notes::note_types::NOTE_TYPE_CANVAS;
use crate::core::file_types::FILE_FAMILY_OTHER;
use crate::search::deep_query::{DEEP_KIND_FILES, DEEP_KIND_FOLDERS};
const FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;

// PreviewSummaryKind
const TITLE: c_int = 0;
const FIELD: c_int = 1;
const HEADING: c_int = 2;
const ITEM: c_int = 3;
const KEY: c_int = 4;
const NOTE: c_int = 5;
const TEXT: c_int = 6;

/// PreviewSummaryLine (preview_summary.rs)
#[repr(C)]
pub struct PreviewSummaryLine {
    pub kind: c_int,
    pub text: *mut c_char,
    pub detail: *mut c_char,    // NULL for none
    pub glyph: *mut c_char,     // NULL for none
    pub file_icon: *mut c_char, // NULL for none
}

/// RemoteMachine (remote_store.rs)
#[repr(C)]
pub struct RemoteMachine {
    id: *mut c_char,
    name: *mut c_char,
    host: *mut c_char,
    user: *mut c_char,
    port: c_int,
    remote_path: *mut c_char,
    identity_file: *mut c_char,
    mount_point: *mut c_char,
    is_connected: Gboolean,
    from_ssh_config: Gboolean,
    folder_id: *mut c_char,
    disk_mounts: *mut GPtrArray,
}

/// The GObject at the start of an ExplorerRow
#[repr(C)]
struct GObjectHead {
    g_class: *mut c_void,
    ref_count: c_uint,
    qdata: *mut c_void,
}

/// ExplorerRow (explorer_row.rs), the fields read here
#[repr(C)]
pub struct ExplorerRow {
    parent_instance: GObjectHead,
    kind: *mut c_char, // type
    name: *mut c_char,
    label: *mut c_char,
    icon_name: *mut c_char,
    glyph: *mut c_char,
    path: *mut c_char,
    badge: *mut c_char,
}

extern "C" {
    fn pango_parse_markup(markup: *const c_char, length: c_int, accel_marker: u32, attr_list: *mut *mut c_void, text: *mut *mut c_char, accel_char: *mut u32, error: *mut *mut c_void) -> Gboolean;
    fn g_format_size(size: u64) -> *mut c_char;
    fn g_utf8_strlen(p: *const c_char, max: isize) -> c_long;
    fn g_file_test(filename: *const c_char, test: c_int) -> Gboolean;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_path_get_basename(file_name: *const c_char) -> *mut c_char;
    fn g_ptr_array_remove_index(array: *mut GPtrArray, index: c_uint) -> *mut c_void;
    fn g_ptr_array_unref(array: *mut GPtrArray);
}

unsafe extern "C" fn line_free(data: *mut c_void) {
    let line = &*data.cast::<PreviewSummaryLine>();
    for p in [line.text, line.detail, line.glyph, line.file_icon] {
        glib::g_free(p.cast());
    }
    glib::g_free(data);
}

fn lines_new() -> *mut GPtrArray {
    // SAFETY: a new array freeing its lines
    unsafe { glib::g_ptr_array_new_with_free_func(Some(line_free)) }
}

/// Empty strings are stored as NULL
unsafe fn dup_or_null(s: *const c_char) -> *mut c_char {
    match cstr(s) {
        Some(v) if !v.is_empty() => glib::g_strdup(s),
        _ => null_mut(),
    }
}

/// A pointer to s, or NULL
fn opt(s: &Option<CString>) -> *const c_char {
    s.as_ref().map_or(null(), |s| s.as_ptr())
}

unsafe fn add_line(lines: *mut GPtrArray, kind: c_int, text: *const c_char, detail: *const c_char) -> &'static mut PreviewSummaryLine {
    let line = glib::g_malloc0(std::mem::size_of::<PreviewSummaryLine>()).cast::<PreviewSummaryLine>();
    (*line).kind = kind;
    (*line).text = if text.is_null() { glib::strdup(b"") } else { glib::g_strdup(text) };
    (*line).detail = dup_or_null(detail);
    glib::g_ptr_array_add(lines, line.cast());
    &mut *line
}

unsafe fn add_field(lines: *mut GPtrArray, label: &CStr, value: *const c_char) {
    add_line(lines, FIELD, label.as_ptr(), value);
}

unsafe fn add_title(lines: *mut GPtrArray, title: &[u8], glyph: *const c_char) {
    let title = cstring(title);
    add_line(lines, TITLE, title.as_ptr(), null()).glyph = glib::g_strdup(glyph);
}

/// The icon a row shows in the explorer: its glyph, else its file-type icon
unsafe fn line_set_row_icon(line: &mut PreviewSummaryLine, row: *const ExplorerRow) {
    line.glyph = dup_or_null((*row).glyph);
    if line.glyph.is_null() {
        line.file_icon = dup_or_null((*row).icon_name);
    }
}

/// A key of the shortcut lists, looked up in the "key" context (the keys
/// meant for translation are marked where they are written)
fn key(keys: &'static str) -> *const c_char {
    ctr_static("key", keys)
}

unsafe fn add_shortcuts(lines: *mut GPtrArray, list: &[(*const c_char, CString)]) {
    add_line(lines, HEADING, tr("Shortcuts").as_ptr(), null());
    for (keys, action) in list {
        add_line(lines, KEY, *keys, action.as_ptr());
    }
}

/// Plain text of a Pango markup badge ("" when empty or invalid)
unsafe fn markup_to_text(markup: *const c_char) -> *mut c_char {
    let mut text: *mut c_char = null_mut();
    if cstr(markup).map_or(true, |m| m.is_empty()) || pango_parse_markup(markup, -1, 0, null_mut(), &mut text, null_mut(), null_mut()) == 0 {
        return glib::strdup(b"");
    }
    text
}

fn nonempty(s: *const c_char) -> bool {
    // SAFETY: s is NULL or a C string
    unsafe { cstr(s).is_some_and(|s| !s.is_empty()) }
}

/// s, or fallback when NULL
unsafe fn or(s: *const c_char, fallback: &CStr) -> *const c_char {
    if s.is_null() {
        fallback.as_ptr()
    } else {
        s
    }
}

/// # Safety
/// `rm` is NULL or a RemoteMachine.
pub unsafe extern "C" fn preview_summary_remote_lines(rm: *const RemoteMachine) -> *mut GPtrArray {
    let Some(rm) = rm.as_ref() else {
        return null_mut();
    };
    let keys = [
        (ctr_static("key", "Enter / c / Double-click"), tr("Connect and browse remote files in Explorer")),
        (key("t"), tr("Open SSH terminal to this machine")),
        (key("F2 / r"), tr("Edit machine configuration")),
        (key("d / Delete"), tr("Remove machine")),
        (key("a"), tr("Add new remote machine")),
        (key("F5"), tr("Re-scan ~/.ssh/config")),
    ];
    let lines = lines_new();
    let unknown = tr("Unknown");
    let name = cstr(rm.name).unwrap_or(unknown.to_bytes());
    add_title(lines, &glib::printf_s(&tr("Remote Machine: %s"), name), if rm.is_connected != 0 { c"remote-connected" } else { c"remote" }.as_ptr());
    add_field(lines, &tr("Status"), if rm.is_connected != 0 { tr("Connected (files over SFTP)") } else { tr("Disconnected") }.as_ptr());
    add_field(lines, &tr("Host"), or(rm.host, &tr("(none)")));
    let default = tr("(default)");
    add_field(lines, &tr("User"), if nonempty(rm.user) { rm.user } else { default.as_ptr() });
    add_field(lines, &tr("Port"), cstring(rm.port.to_string().as_bytes()).as_ptr());
    add_field(lines, &tr("Remote Path"), or(rm.remote_path, c"~"));
    if nonempty(rm.identity_file) {
        add_field(lines, &tr("Identity Key"), rm.identity_file);
    }
    add_field(lines, &tr("Source"), if rm.from_ssh_config != 0 { tr("Auto-discovered from ~/.ssh/config") } else { tr("Configured manually") }.as_ptr());
    add_shortcuts(lines, &keys);
    lines
}

/// # Safety
/// The strings are NULL or C strings.
pub unsafe extern "C" fn preview_summary_local_lines(host: *const c_char, user: *const c_char, home: *const c_char, system: *const c_char, current: Gboolean) -> *mut GPtrArray {
    let keys = [
        (ctr_static("key", "Enter / c / Double-click"), tr("Browse the files of this computer in Explorer")),
        (key("t"), tr("Open a terminal on this computer")),
        (key("a"), tr("Add new remote machine")),
    ];
    let lines = lines_new();
    let unknown = tr("Unknown");
    let host = cstr(host).filter(|h| !h.is_empty()).unwrap_or(unknown.to_bytes());
    add_title(lines, &glib::printf_s(&tr("Local Machine: %s"), host), c"computer".as_ptr());
    add_field(lines, &tr("Status"), if current != 0 { tr("Browsed in this workspace") } else { tr("Available (a remote machine is browsed here)") }.as_ptr());
    let none = tr("(none)");
    add_field(lines, &tr("User"), if nonempty(user) { user } else { none.as_ptr() });
    add_field(lines, &tr("Home Folder"), if nonempty(home) { home } else { none.as_ptr() });
    if nonempty(system) {
        add_field(lines, &tr("System"), system);
    }
    add_shortcuts(lines, &keys);
    lines
}

/// # Safety
/// `machine` is NULL or a C string; `d` NULL or a Disk.
pub unsafe extern "C" fn preview_summary_remote_disk_lines(machine: *const c_char, d: *const Disk) -> *mut GPtrArray {
    let Some(d) = d.as_ref() else {
        return null_mut();
    };
    let keys = [(ctr_static("key", "Enter / c / Double-click"), tr("Browse the disk in Explorer")), (key("t"), tr("Open an SSH terminal in the disk"))];
    let lines = lines_new();
    add_title(lines, &glib::printf_s(&tr("Disk: %s"), cstring(&d.name).as_bytes()), disk_volume_glyph(d.kind).as_ptr());
    add_field(lines, &tr("Kind"), disk_volume_kind_name(d.kind).as_ptr());
    if nonempty(machine) {
        add_field(lines, &tr("Machine"), machine);
    }
    let (target, source, fstype) = (cstring(&d.target), cstring(&d.source), cstring(&d.fstype));
    add_field(lines, &tr("Mount Folder"), target.as_ptr());
    if !source.is_empty() {
        add_field(lines, &tr("Device"), source.as_ptr());
    }
    if !fstype.is_empty() {
        add_field(lines, &tr("File System"), fstype.as_ptr());
    }
    if d.size > 0 {
        let size = glib::take(g_format_size(d.size)).unwrap_or_default();
        let avail = glib::take(g_format_size(d.avail)).unwrap_or_default();
        add_field(lines, &tr("Size"), cstring(&size).as_ptr());
        add_field(lines, &tr("Free"), cstring(&avail).as_ptr());
    }
    add_shortcuts(lines, &keys);
    lines
}

/// # Safety
/// `engine` and `machine` are NULL or C strings; `c` NULL or a Container.
pub unsafe extern "C" fn preview_summary_container_info_lines(engine: *const c_char, machine: *const c_char, c: *const Container) -> *mut GPtrArray {
    let Some(c) = c.as_ref() else {
        return null_mut();
    };
    let keys = [
        (key("Enter / t"), tr("Open a terminal in the container")),
        (key("c"), tr("Start the container, or stop it when it runs")),
        (ctr_static("key", "Right-click"), tr("Start, stop, restart")),
    ];
    let lines = lines_new();
    add_title(lines, &glib::printf_s(&tr("Container: %s"), c.name.to_bytes()), if c.running { c"container-running" } else { c"container" }.as_ptr());
    add_field(lines, &tr("Image"), c.image.as_ptr());
    add_field(lines, &tr("Status"), if !c.status.is_empty() { &c.status } else { &c.state }.as_ptr());
    if !c.ports.is_empty() {
        add_field(lines, &tr("Ports"), c.ports.as_ptr());
    }
    if !c.created.is_empty() {
        add_field(lines, &tr("Created"), c.created.as_ptr());
    }
    add_field(lines, &tr("Id"), c.id.as_ptr());
    if !engine.is_null() {
        add_field(lines, &tr("Engine"), engine);
    }
    if nonempty(machine) {
        add_field(lines, &tr("Machine"), machine);
    }
    add_shortcuts(lines, &keys);
    lines
}

/// # Safety
/// `d` is NULL or a WslDistro.
pub unsafe extern "C" fn preview_summary_wsl_lines(d: *const WslDistro) -> *mut GPtrArray {
    let Some(d) = d.as_ref() else {
        return null_mut();
    };
    let keys = [
        (ctr_static("key", "Enter / c / Double-click"), tr("Browse the distribution's files in Explorer (starts it)")),
        (key("t"), tr("Open a terminal in the distribution")),
        (ctr_static("key", "Right-click"), tr("Stop the distribution (wsl --terminate)")),
    ];
    let lines = lines_new();
    add_title(lines, &glib::printf_s(&tr("WSL Distribution: %s"), cstr(d.name).unwrap_or(b"(null)")), if d.running != 0 { c"computer-running" } else { c"computer" }.as_ptr());
    add_field(lines, &tr("Status"), if d.running != 0 { tr("Running") } else { tr("Stopped") }.as_ptr());
    if d.version > 0 {
        add_field(lines, &tr("Version"), cstring(format!("WSL {}", d.version).as_bytes()).as_ptr());
    }
    add_field(lines, &tr("Default"), if d.is_default != 0 { tr("Yes") } else { tr("No") }.as_ptr());
    let path = cstring(&wsl_distros::distro_path(cstr(d.name).unwrap_or_default()));
    add_field(lines, &tr("Files"), path.as_ptr());
    add_shortcuts(lines, &keys);
    lines
}

/// # Safety
/// `v` is NULL or a DiskVolume.
pub unsafe extern "C" fn preview_summary_disk_lines(v: *const DiskVolume) -> *mut GPtrArray {
    let Some(v) = v.as_ref() else {
        return null_mut();
    };
    let keys = [
        (ctr_static("key", "Enter / Double-click"), tr("Browse the disk in Explorer (mounted first if needed)")),
        (key("c"), tr("Mount / unmount the disk (eject a removable one)")),
        (key("t"), tr("Open a terminal in the disk")),
    ];
    let lines = lines_new();
    add_title(lines, &glib::printf_s(&tr("Disk: %s"), v.name.to_bytes()), disk_volume_glyph(v.kind).as_ptr());
    add_field(lines, &tr("Kind"), disk_volume_kind_name(v.kind).as_ptr());
    add_field(lines, &tr("Status"), if v.path.is_none() { tr("Not mounted") } else { tr("Mounted") }.as_ptr());
    if let Some(path) = &v.path {
        add_field(lines, &tr("Mount Folder"), path.as_ptr());
    }
    if let Some(device) = v.device.as_ref().filter(|d| !d.is_empty()) {
        add_field(lines, &tr("Device"), device.as_ptr());
    }
    if v.can_eject {
        add_field(lines, &tr("Eject"), tr("Yes (c ejects it)").as_ptr());
    }
    add_shortcuts(lines, &keys);
    lines
}

unsafe fn is(row: *mut ExplorerRow, kind: &CStr) -> bool {
    explorer_row_is(row.cast(), kind.as_ptr()) != 0
}

/// Children of a row, placeholders (type "-") excluded
unsafe fn children(row: *mut ExplorerRow) -> impl Iterator<Item = *mut ExplorerRow> {
    (0..explorer_row_n_children(row.cast())).map(move |i| explorer_row_child(row.cast(), i).cast()).filter(|&c| !is(c, c"-"))
}

unsafe fn add_count(lines: *mut GPtrArray, label: *const c_char, n: usize) {
    add_line(lines, FIELD, label, cstring(n.to_string().as_bytes()).as_ptr());
}

/// # Safety
/// `name` and `path` are NULL or C strings.
pub unsafe extern "C" fn preview_summary_canvas_lines(name: *const c_char, path: *const c_char) -> *mut GPtrArray {
    if path.is_null() || note_type_from_filename(crate::glib::cstr(path).unwrap_or_default()) != NOTE_TYPE_CANVAS || g_file_test(path, FILE_TEST_IS_DIR) == 0 {
        return null_mut();
    }
    let keys = [
        (key("Enter"), tr("Edit the canvas (Canvas tab)")),
        (key("F2 / r"), tr("Rename the note")),
        (key("m"), tr("Move the note to another notebook")),
        (key("d / Delete"), tr("Move the note to the trash")),
    ];
    let lines = lines_new();
    let title = cstring(&glib::printf_s(&tr("Canvas: %s"), cstr(name).unwrap_or_default()));
    add_line(lines, TITLE, title.as_ptr(), null()).file_icon = g_path_get_basename(path);

    // Bounded read: a larger page is only opened in the Canvas tab
    let page = glib::take(g_build_filename(path, c"page.xml".as_ptr(), null::<c_char>())).unwrap_or_default();
    let page = std::ffi::OsStr::from_encoded_bytes_unchecked(&page);
    let too_large = std::fs::metadata(page).is_ok_and(|m| m.len() > (PREVIEW_BYTES as u64));
    let doc: *mut CanvasDoc = if too_large { null_mut() } else { canvas_doc_load(path, null_mut()) };
    if !doc.is_null() {
        let kinds: Vec<c_int> = canvas_doc::blocks(doc).iter().map(|&b| (*b).kind).collect();
        let count = |k: c_int| kinds.iter().filter(|&&x| x == k).count();
        add_count(lines, tr("Text boxes").as_ptr(), count(BLOCK_TEXT));
        add_count(lines, tr("Pictures").as_ptr(), count(BLOCK_IMAGE));
        if count(BLOCK_SHAPE) > 0 {
            add_count(lines, tr("Shapes").as_ptr(), count(BLOCK_SHAPE));
        }
        if count(BLOCK_TABLE) > 0 {
            add_count(lines, tr("Tables").as_ptr(), count(BLOCK_TABLE));
        }
    }
    add_field(lines, &tr("Location"), path);
    if doc.is_null() {
        add_line(lines, NOTE, if too_large { tr("(too large to preview: Enter opens it)") } else { tr("(unreadable page)") }.as_ptr(), null());
    } else {
        let md = canvas_doc_to_markdown(doc, null());
        if *md != 0 {
            add_line(lines, TEXT, md, null());
        } else {
            add_line(lines, NOTE, tr("(empty)").as_ptr(), null());
        }
        glib::g_free(md.cast());
        canvas_doc_free(doc);
    }
    add_shortcuts(lines, &keys);
    lines
}

unsafe fn format_range(from: *const c_char, to: *const c_char) -> Option<CString> {
    let s = match (nonempty(from), nonempty(to)) {
        (true, true) => {
            // TRANSLATORS: a size or date range in a saved search summary, e.g. "10M to 100M"
            let format = tr("%1$s to %2$s");
            glib::take(glib::g_strdup_printf(format.as_ptr(), from, to)).unwrap_or_default()
        }
        (true, false) => {
            // TRANSLATORS: lower bound of a size or date range, e.g. "from 7d"
            glib::printf_s(&tr("from %s"), cstr(from).unwrap_or_default())
        }
        (false, true) => {
            // TRANSLATORS: upper bound of a size or date range, e.g. "up to 10M"
            glib::printf_s(&tr("up to %s"), cstr(to).unwrap_or_default())
        }
        (false, false) => return None,
    };
    Some(cstring(&s))
}

fn format_search_options(opts: &TextSearchOptions) -> Option<CString> {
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
    (!s.is_empty()).then(|| cstring(&s))
}

/// # Safety
/// `name` is NULL or a C string; `saved` NULL or a SavedDeepSearch.
pub unsafe extern "C" fn preview_summary_search_lines(name: *const c_char, saved: *const SavedDeepSearch) -> *mut GPtrArray {
    let Some(saved) = saved.as_ref() else {
        return null_mut();
    };
    let keys = [
        (key("Enter"), tr("Run this search in Deep Search")),
        (key("F2 / r"), tr("Rename or move bookmark")),
        (key("d / Delete"), tr("Delete bookmark")),
        (key("Shift+K / Shift+J"), tr("Move bookmark up / down")),
    ];
    let lines = lines_new();
    add_title(lines, &glib::printf_s(&tr("Saved Search: %s"), cstr(name).unwrap_or_default()), c"edit-find".as_ptr());
    let current = tr("Current folder");
    add_field(lines, &tr("Folder"), if saved.use_current_folder == 0 && nonempty(saved.folder) { saved.folder } else { current.as_ptr() });
    if nonempty(saved.name) {
        add_field(lines, &tr("Name"), saved.name);
    }
    if saved.family >= 0 && saved.family < FILE_FAMILY_OTHER {
        add_field(lines, &tr("Category"), file_family_name(saved.family).as_ptr());
    } else if nonempty(saved.extensions) {
        add_field(lines, &tr("Extensions"), saved.extensions);
    }
    if nonempty(saved.content) {
        add_field(lines, &tr("Contains"), saved.content);
        if let Some(opts) = format_search_options(&saved.content_opts) {
            add_field(lines, &tr("Options"), opts.as_ptr());
        }
    }
    if saved.kind == DEEP_KIND_FILES {
        add_field(lines, &tr("Type"), tr("Files").as_ptr());
    } else if saved.kind == DEEP_KIND_FOLDERS {
        add_field(lines, &tr("Type"), tr("Folders").as_ptr());
    }
    if let Some(size) = format_range(saved.min_size, saved.max_size) {
        add_field(lines, &tr("Size"), size.as_ptr());
    }
    if let Some(dates) = format_range(saved.after, saved.before) {
        add_field(lines, &tr("Last change"), dates.as_ptr());
    }
    if nonempty(saved.exclude) {
        add_field(lines, &tr("Exclude"), saved.exclude);
    }
    if nonempty(saved.depth) {
        add_field(lines, &tr("Depth"), saved.depth);
    }
    if saved.hidden != 0 {
        add_field(lines, &tr("Hidden entries"), tr("Yes").as_ptr());
    }
    if saved.one_filesystem == 0 {
        add_field(lines, &tr("This filesystem only"), tr("No").as_ptr());
    }
    add_shortcuts(lines, &keys);
    lines
}

/// One line per child, placeholder rows (type "-") skipped
unsafe fn add_items(lines: *mut GPtrArray, row: *mut ExplorerRow) -> usize {
    let mut n = 0;
    for child in children(row) {
        let badge_text = markup_to_text((*child).badge);
        let child_name = cstr((*child).name).unwrap_or(b"(null)");
        let (name, detail): (Vec<u8>, Option<CString>) = if is(child, c"bm_folder") {
            let count = children(child).count() as u64;
            let detail = ntr("folder, %u item", "folder, %u items", count);
            (
                [child_name, b"/"].concat(),
                Some(cstring(&glib::printf_u(&detail, &[count as u32]))),
            )
        } else if is(child, c"bookmark") {
            let detail = if deep_search_target_id((*child).path).is_null() { cstr((*child).path).map(cstring) } else { Some(tr("Saved search")) };
            (child_name.to_vec(), detail)
        } else if is(child, c"note") {
            (child_name.to_vec(), Some(note_type_name(note_type_from_badge(cstr(badge_text).unwrap_or_default())).into()))
        } else {
            (child_name.to_vec(), cstr(badge_text).map(cstring)) // e.g. "from General"
        };
        let name = cstring(&name);
        let line = add_line(lines, ITEM, name.as_ptr(), opt(&detail));
        line_set_row_icon(line, child);
        glib::g_free(badge_text.cast());
        n += 1;
    }
    n
}

/// # Safety
/// `row` is NULL or an ExplorerRow.
pub unsafe extern "C" fn preview_summary_container_lines(row: *mut ExplorerRow) -> *mut GPtrArray {
    if row.is_null() {
        return null_mut();
    }
    let name_ptr = or((*row).name, c"");
    let name = cstr(name_ptr).unwrap_or_default();
    let path = (*row).path;
    if is(row, c"bookmark") {
        let id = deep_search_target_id(path);
        if !id.is_null() {
            let spath = deep_search_store_path(id);
            let saved = deep_search_store_load(spath);
            glib::g_free(spath.cast());
            if !saved.is_null() {
                let lines = preview_summary_search_lines(name_ptr, saved);
                saved_deep_search_free(saved);
                return lines;
            }
            let lines = lines_new();
            add_title(lines, &glib::printf_s(&tr("Saved Search: %s"), name), c"edit-find".as_ptr());
            add_line(lines, NOTE, tr("(saved search file missing)").as_ptr(), null());
            return lines;
        }
    }
    let canvas = preview_summary_canvas_lines(name_ptr, path);
    if !canvas.is_null() {
        return canvas;
    }
    let is_notebook = is(row, c"notebook");
    let is_bm_folder = is(row, c"bm_folder");
    let is_trash = is(row, c"trash");
    let is_remote_folder = is(row, c"remote_folder");
    let is_disks = is(row, c"machine_disks") || is(row, c"remote_disks");
    let is_wsl = is(row, c"machine_wsl");
    let is_containers = is(row, c"containers");
    if !(is_notebook || is_bm_folder || is_trash || is_remote_folder || is_disks || is_wsl || is_containers) {
        return null_mut();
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
    let lines = lines_new();
    let title = cstring(&title);
    line_set_row_icon(add_line(lines, TITLE, title.as_ptr(), null()), row);
    add_count(lines, count_label.as_ptr(), children(row).count());
    if show_path && nonempty(path) {
        add_field(lines, &tr("Location"), path);
    }

    let heading_at = (*lines).len;
    add_line(lines, HEADING, list_title.as_ptr(), null());
    if add_items(lines, row) == 0 {
        g_ptr_array_remove_index(lines, heading_at);
        add_line(lines, NOTE, tr("(empty)").as_ptr(), null());
    }

    let keys: Vec<(*const c_char, CString)> = if is_notebook {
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
            (ctr_static("key", "Trash toolbar button"), tr("Empty the trash")),
        ]
    };
    add_shortcuts(lines, &keys);
    lines
}

// ---- Plain text form ----

unsafe fn char_len(s: *const c_char) -> c_long {
    g_utf8_strlen(s, -1)
}

/// Append text padded with spaces to width characters
unsafe fn append_padded(out: &mut Vec<u8>, text: *const c_char, width: c_long) {
    out.extend_from_slice(CStr::from_ptr(text).to_bytes());
    for _ in char_len(text)..width {
        out.push(b' ');
    }
}

fn with_colon(label: *const c_char) -> CString {
    // TRANSLATORS: a field label or a list heading followed by a colon, "Host:"
    let format = tr("%s:");
    // SAFETY: label is a C string
    cstring(&glib::printf_s(&format, unsafe { cstr(label).unwrap_or(b"(null)") }))
}

unsafe fn line_items<'a>(lines: *mut GPtrArray) -> &'a [*mut PreviewSummaryLine] {
    glib::ptr_array_items::<PreviewSummaryLine>(lines)
}

/// # Safety
/// `lines` is an array of PreviewSummaryLine.
pub unsafe extern "C" fn preview_summary_item_width(lines: *mut GPtrArray, i: c_uint) -> c_long {
    line_items(lines).iter().skip(i as usize).map(|&l| &*l).take_while(|l| l.kind == ITEM).fold(0, |w, l| w.max(char_len(l.text).min(NAME_MAX)))
}

unsafe fn detail_or_empty<'a>(line: &PreviewSummaryLine) -> &'a [u8] {
    cstr(line.detail).unwrap_or_default()
}

/// # Safety
/// `lines` is NULL or an array of PreviewSummaryLine.
pub unsafe extern "C" fn preview_summary_to_text(lines: *mut GPtrArray) -> *mut c_char {
    if lines.is_null() {
        return null_mut();
    }
    let mut s = Vec::new();
    let mut item_width = 0;
    for (i, &line) in line_items(lines).iter().enumerate() {
        let line = &*line;
        let text = CStr::from_ptr(line.text).to_bytes();
        match line.kind {
            TITLE => {
                s.extend_from_slice(text);
                s.push(b'\n');
                s.extend(std::iter::repeat(b'=').take(char_len(line.text).max(0) as usize));
                s.extend_from_slice(b"\n\n");
            }
            FIELD => {
                let label = with_colon(line.text);
                s.extend_from_slice(b"  ");
                append_padded(&mut s, label.as_ptr(), FIELD_WIDTH);
                s.push(b' ');
                s.extend_from_slice(detail_or_empty(line));
                s.push(b'\n');
            }
            HEADING => {
                s.push(b'\n');
                s.extend_from_slice(with_colon(line.text).to_bytes());
                s.push(b'\n');
                item_width = preview_summary_item_width(lines, i as c_uint + 1);
            }
            ITEM => {
                s.extend_from_slice("  • ".as_bytes());
                append_padded(&mut s, line.text, item_width);
                if let Some(d) = cstr(line.detail) {
                    s.extend_from_slice(b"   ");
                    s.extend_from_slice(d);
                }
                s.push(b'\n');
            }
            KEY => {
                s.extend_from_slice("  • ".as_bytes());
                append_padded(&mut s, line.text, KEY_WIDTH);
                s.push(b' ');
                s.extend_from_slice(detail_or_empty(line));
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
    glib::strdup(&s)
}

unsafe fn to_text_and_free(lines: *mut GPtrArray) -> *mut c_char {
    let text = preview_summary_to_text(lines);
    if !lines.is_null() {
        g_ptr_array_unref(lines);
    }
    text
}

/// # Safety
/// As preview_summary_remote_lines().
pub unsafe extern "C" fn preview_summary_remote(rm: *const RemoteMachine) -> *mut c_char {
    to_text_and_free(preview_summary_remote_lines(rm))
}

/// # Safety
/// As preview_summary_local_lines().
pub unsafe extern "C" fn preview_summary_local(host: *const c_char, user: *const c_char, home: *const c_char, system: *const c_char, current: Gboolean) -> *mut c_char {
    to_text_and_free(preview_summary_local_lines(host, user, home, system, current))
}

/// # Safety
/// As preview_summary_remote_disk_lines().
pub unsafe extern "C" fn preview_summary_remote_disk(machine: *const c_char, d: *const Disk) -> *mut c_char {
    to_text_and_free(preview_summary_remote_disk_lines(machine, d))
}

/// # Safety
/// As preview_summary_container_info_lines().
pub unsafe extern "C" fn preview_summary_container_info(engine: *const c_char, machine: *const c_char, c: *const Container) -> *mut c_char {
    to_text_and_free(preview_summary_container_info_lines(engine, machine, c))
}

/// # Safety
/// As preview_summary_wsl_lines().
pub unsafe extern "C" fn preview_summary_wsl(d: *const WslDistro) -> *mut c_char {
    to_text_and_free(preview_summary_wsl_lines(d))
}

/// # Safety
/// As preview_summary_disk_lines().
pub unsafe extern "C" fn preview_summary_disk(v: *const DiskVolume) -> *mut c_char {
    to_text_and_free(preview_summary_disk_lines(v))
}

/// # Safety
/// As preview_summary_container_lines().
pub unsafe extern "C" fn preview_summary_container(row: *mut ExplorerRow) -> *mut c_char {
    to_text_and_free(preview_summary_container_lines(row))
}

/// # Safety
/// As preview_summary_canvas_lines().
pub unsafe extern "C" fn preview_summary_canvas(name: *const c_char, path: *const c_char) -> *mut c_char {
    to_text_and_free(preview_summary_canvas_lines(name, path))
}

/// # Safety
/// As preview_summary_search_lines().
pub unsafe extern "C" fn preview_summary_search(name: *const c_char, saved: *const SavedDeepSearch) -> *mut c_char {
    to_text_and_free(preview_summary_search_lines(name, saved))
}
