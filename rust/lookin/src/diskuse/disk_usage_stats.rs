//! The statistics of the Disk Usage tab (diskuse/disk_usage_stats.rs),
//! beside its breakdown: an overview (sizes, counts, links, empty entries,
//! deepest folder, oldest and newest change), the room by kind of file, by
//! age and by extension, each with a bar, the files by size (a histogram of
//! their number and room), the largest files of the whole folder (a click
//! shows one in the explorer) and the entries that could not be read; in a
//! git work tree, the room of its tracked, untracked and ignored files, its
//! history and its nested repositories (a click on tracked, untracked or
//! ignored counts those files only), the largest ignored entries and
//! tracked files. A group of files (a size, an age, an extension) clicked
//! is listed in the Deep Search tab, except for a tree read with a git
//! filter.
#![forbid(unsafe_code)]

use super::disk_usage_charts::{disk_usage_charts_search_tip, DiskUsageSearchFn};
use crate::core::app_types::DeepSearchRequest;
use crate::core::disk_scan::{DiskScan, DiskStats, DiskTally};
use crate::core::disk_stats::{
    disk_age_criteria, disk_age_name, disk_format_files, disk_format_percent, disk_group_tip, disk_kind_name,
    disk_percent, disk_size_criteria, disk_size_texts, disk_stats_kinds, disk_stats_top_extensions,
};
use crate::core::file_types::FileFamily;
use crate::gettext::{ntr, tr};
use crate::git::git_filter::FilterMode;
use crate::git::git_space::{GitSpace, GitSpaceEntry};
use crate::glib::cstring;
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::theme::icons::{file_type_image, file_type_image_update};
use crate::widgets::histogram::{histogram_chart, histogram_on_activate, histogram_show, HistogramGroup};
use gtk4::pango::EllipsizeMode;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint, CStr, CString};
use std::rc::Rc;

const STATS_KEY: &str = "lookin-disk-usage-stats";
const TOP_EXTENSIONS: c_uint = 12;
/// largest files shown (the scan keeps more)
const TOP_FILES: usize = 25;
const ERRORS_SHOWN: usize = 20;
/// DISK_SIZE_COUNT, DISK_AGE_COUNT, DISK_KIND_COUNT
const SIZE_COUNT: usize = 10;
const AGE_COUNT: usize = 6;
const KIND_COUNT: usize = 8;

// GitFilterMode

struct DuStats {
    /// the sections, rebuilt for each scan
    bx: gtk4::Box,
    reveal: Option<Rc<dyn Fn(&CStr)>>,
    filter: Option<Rc<dyn Fn(FilterMode)>>,
    search: Option<DiskUsageSearchFn>,
    /// folder of the scan shown, None when its groups cannot be searched
    root: RefCell<Option<CString>>,
    /// its files by size
    sizes: Cell<[DiskTally; SIZE_COUNT]>,
}

type Stats = Rc<DuStats>;

/// A translated text
fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// Bytes as text (a path, a name)
fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn label_new(text: &str, css: Option<&str>, xalign: f32) -> gtk4::Label {
    let l = gtk4::Label::new(Some(text));
    l.set_xalign(xalign);
    l.set_ellipsize(EllipsizeMode::Middle);
    if let Some(css) = css {
        l.add_css_class(css);
    }
    l
}

/// A number: never cut
fn number(text: &str, css: &str) -> gtk4::Label {
    let l = label_new(text, Some(css), 1.0);
    l.set_ellipsize(EllipsizeMode::None);
    l
}

fn section_title(ds: &DuStats, title: &str) {
    ds.bx.append(&label_new(title, Some("du-section"), 0.0));
}

fn section(ds: &DuStats, title: &str) -> gtk4::Grid {
    section_title(ds, title);
    let grid = gtk4::Grid::new();
    grid.set_row_spacing(3);
    grid.set_column_spacing(10);
    grid.add_css_class("du-grid");
    ds.bx.append(&grid);
    grid
}

/// "Name   value"
fn fact(grid: &gtk4::Grid, row: c_int, name: &str, value: &str) {
    let n = label_new(name, Some("du-muted"), 0.0);
    n.set_ellipsize(EllipsizeMode::None);
    grid.attach(&n, 0, row, 1, 1);
    let v = label_new(value, Some("du-num"), 0.0);
    v.set_hexpand(true);
    v.set_tooltip_text(Some(value));
    grid.attach(&v, 1, row, 3, 1);
}

fn share_bar(part: u64, whole: u64) -> gtk4::LevelBar {
    let bar = gtk4::LevelBar::for_interval(0.0, 1.0);
    bar.remove_offset_value(Some("low"));
    bar.remove_offset_value(Some("high"));
    bar.remove_offset_value(Some("full"));
    bar.set_value((disk_percent(part, whole) / 100.0).clamp(0.0, 1.0));
    bar.set_valign(gtk4::Align::Center);
    bar.set_size_request(60, -1);
    bar.set_hexpand(true);
    bar
}

/// "name  [bar]  size  files", the bar the part of whole
fn tally_row_with(grid: &gtk4::Grid, row: c_int, n: &impl IsA<gtk4::Widget>, t: &DiskTally, whole: u64) {
    grid.attach(n, 0, row, 1, 1);
    let bar = share_bar(t.size, whole);
    bar.set_tooltip_text(Some(&disk_format_percent(t.size, whole)));
    grid.attach(&bar, 1, row, 1, 1);
    grid.attach(&number(&gtk4::glib::format_size(t.size), "du-num"), 2, row, 1, 1);
    grid.attach(&number(&disk_format_files(t.count), "du-muted"), 3, row, 1, 1);
}

fn tally_row(grid: &gtk4::Grid, row: c_int, name: &str, t: &DiskTally, whole: u64) {
    let n = label_new(name, None, 0.0);
    n.set_ellipsize(EllipsizeMode::End);
    n.set_tooltip_text(Some(name));
    tally_row_with(grid, row, &n, t, whole);
}

fn date_text(t: i64) -> String {
    let dt = if t > 0 { gtk4::glib::DateTime::from_unix_local(t).ok() } else { None };
    dt.and_then(|dt| dt.format("%Y-%m-%d %H:%M").ok()).map_or_else(|| "–".to_string(), |s| s.to_string())
}

/// path inside the folder analysed (root), without its leading separator
fn inside<'a>(path: &'a [u8], root: &[u8]) -> &'a [u8] {
    let Some(rest) = path.strip_prefix(root) else { return path };
    let skip = rest.iter().take_while(|&&b| b == b'/').count();
    &rest[skip..]
}

/// The overview: sizes, counts and what was left out
fn show_overview(ds: &DuStats, st: &DiskStats, root: &[u8]) {
    let g = section(ds, &tr_text("Overview"));
    let mut row = 0;
    let mut add = |name: String, value: String| {
        fact(&g, row, &name, &value);
        row += 1;
    };
    let size = |n: u64| gtk4::glib::format_size(n).to_string();
    add(tr_text("Size"), size(st.size));
    add(tr_text("On disk"), size(st.disk));
    add(tr_text("Files"), st.n_files.to_string());
    add(tr_text("Folders"), st.n_dirs.to_string());
    if let Some(average) = st.size.checked_div(st.n_files) {
        add(tr_text("Average file"), size(average));
    }
    if st.n_empty_files > 0 {
        add(tr_text("Empty files"), st.n_empty_files.to_string());
    }
    if st.n_empty_dirs > 0 {
        add(tr_text("Empty folders"), st.n_empty_dirs.to_string());
    }
    if st.n_symlinks > 0 {
        add(tr_text("Symbolic links"), st.n_symlinks.to_string());
    }
    if st.n_hardlinks > 0 {
        // TRANSLATORS: links to files already counted, left out of the sizes
        add(tr_text("Hard links left out"), st.n_hardlinks.to_string());
    }
    if st.n_special > 0 {
        add(tr_text("Devices, pipes, sockets"), st.n_special.to_string());
    }
    if st.n_mounts > 0 {
        add(tr_text("Other filesystems left out"), st.n_mounts.to_string());
    }
    // TRANSLATORS: files and folders excluded from the calculation on request
    if st.n_excluded > 0 {
        add(tr_text("Excluded"), st.n_excluded.to_string());
    }
    if st.n_files > 0 {
        add(tr_text("Oldest change"), date_text(st.oldest));
        add(tr_text("Newest change"), date_text(st.newest));
    }
    if let Some(deepest) = &st.deepest {
        // TRANSLATORS: depth of the deepest folder, and its path
        let format = ntr("%1$u level: %2$s", "%1$u levels: %2$s", st.max_depth as u64).to_string_lossy().into_owned();
        let value =
            format.replacen("%1$u", &st.max_depth.to_string(), 1).replacen("%2$s", &lossy(inside(deepest, root)), 1);
        add(tr_text("Deepest folder"), value);
    }
}

fn show_kinds(ds: &DuStats, st: &DiskStats) {
    let kinds = disk_stats_kinds(st);
    // Largest first
    let mut order: [usize; KIND_COUNT] = [0, 1, 2, 3, 4, 5, 6, 7];
    for i in 1..KIND_COUNT {
        let mut j = i;
        while j > 0 && kinds[order[j]].size > kinds[order[j - 1]].size {
            order.swap(j, j - 1);
            j -= 1;
        }
    }
    let g = section(ds, &tr_text("By Kind"));
    let mut row = 0;
    for &k in &order {
        let t = &kinds[k];
        if t.count > 0 {
            tally_row(&g, row, &lossy(disk_kind_name(FileFamily::ALL[k]).to_bytes()), t, st.size);
            row += 1;
        }
    }
}

/// The two strings of the criteria of disk_size_criteria() / disk_age_criteria()
fn criteria(f: fn(c_int) -> (Option<String>, Option<String>), group: c_int) -> (Option<CString>, Option<CString>) {
    let (a, b) = f(group);
    (a.map(|v| cstring(v.as_bytes())), b.map(|v| cstring(v.as_bytes())))
}

/// The files of the scan within criteria, in the Deep Search tab
fn search(ds: &DuStats, criteria: DeepSearchRequest) {
    let Some(search) = &ds.search else { return };
    let folder = ds.root.borrow().clone();
    if folder.is_some() {
        search(DeepSearchRequest { folder, ..criteria });
    }
}

fn on_size_bar(ds: &DuStats, bin: u32) {
    if bin as usize >= SIZE_COUNT || ds.sizes.get()[bin as usize].count == 0 {
        return;
    }
    let (min_size, max_size) = criteria(disk_size_criteria, bin as c_int);
    search(ds, DeepSearchRequest { min_size, max_size, ..Default::default() });
}

/// What a row of a group of files holds when it lists them
enum Group {
    /// An age
    Age(c_int),
    /// An extension, None for "(none)"
    Ext(Option<CString>),
}

/// A flat button for a row, its label name
fn flat_button(name: &str) -> gtk4::Button {
    let button = gtk4::Button::new();
    button.set_has_frame(false);
    button.add_css_class("du-file");
    let l = label_new(name, None, 0.0);
    l.set_ellipsize(EllipsizeMode::End);
    button.set_child(Some(&l));
    button
}

/// A row of a group of files: its name a flat button that lists them in
/// the Deep Search tab when they can be searched
fn group_row(ds: &Stats, grid: &gtk4::Grid, row: c_int, name: &str, t: &DiskTally, whole: u64, group: Group) {
    let clickable = !matches!(group, Group::Ext(None));
    if ds.root.borrow().is_none() || t.count == 0 || !clickable {
        tally_row(grid, row, name, t, whole);
        return;
    }
    let button = flat_button(name);
    let tip = disk_usage_charts_search_tip(&cstring(name.as_bytes()));
    button.set_tooltip_text(Some(&tip.to_string_lossy()));
    let weak = Rc::downgrade(ds);
    button.connect_clicked(move |_| {
        let Some(ds) = weak.upgrade() else { return };
        match &group {
            Group::Age(a) => {
                let (after, before) = criteria(disk_age_criteria, *a);
                search(&ds, DeepSearchRequest { after, before, ..Default::default() });
            }
            Group::Ext(ext) => search(&ds, DeepSearchRequest { extensions: ext.clone(), ..Default::default() }),
        }
    });
    tally_row_with(grid, row, &button, t, whole);
}

/// The files by size: a histogram of their number and of their room
fn show_sizes(ds: &Stats, st: &DiskStats) {
    section_title(ds, &tr_text("By Size"));
    let searchable = ds.root.borrow().is_some();
    let groups = (0..SIZE_COUNT).map(|g| {
        let (label, name) = disk_size_texts(g as c_int);
        let mut tip = cstring(&disk_group_tip(name, &st.sizes[g], st.n_files, st.size));
        if searchable && st.sizes[g].count > 0 {
            tip = disk_usage_charts_search_tip(&tip);
        }
        HistogramGroup {
            label: Some(label.to_owned()),
            tip: Some(tip),
            count: st.sizes[g].count,
            size: st.sizes[g].size,
        }
    });
    let chart = histogram_chart();
    chart.add_css_class("du-histogram");
    chart.set_size_request(-1, 120); // a scrolled window gives the least height
    histogram_show(&chart, groups.collect());
    if searchable {
        let weak = Rc::downgrade(ds);
        histogram_on_activate(&chart, move |bin| {
            if let Some(ds) = weak.upgrade() {
                on_size_bar(&ds, bin);
            }
        });
    }
    ds.bx.append(&chart);
}

fn show_ages(ds: &Stats, st: &DiskStats) {
    let g = section(ds, &tr_text("By Last Change"));
    for a in 0..AGE_COUNT {
        group_row(
            ds,
            &g,
            a as c_int,
            &lossy(disk_age_name(a as c_int).to_bytes()),
            &st.ages[a],
            st.size,
            Group::Age(a as c_int),
        );
    }
}

fn show_extensions(ds: &Stats, st: &DiskStats) {
    let top: Vec<(CString, DiskTally)> =
        disk_stats_top_extensions(st, TOP_EXTENSIONS as usize).into_iter().map(|(e, t)| (cstring(&e), t)).collect();
    let g = section(ds, &tr_text("By Extension"));
    for (i, (ext, tally)) in top.into_iter().enumerate() {
        let any = !ext.is_empty(); // "(none)": the Deep Search has no criterion for it
        let name = if any { format!(".{}", lossy(ext.to_bytes())) } else { tr_text("(none)") };
        group_row(ds, &g, i as c_int, &name, &tally, st.size, Group::Ext(any.then_some(ext)));
    }
}

/// The last part of a path, as g_path_get_basename()
fn basename(path: &[u8]) -> &[u8] {
    if path.is_empty() {
        return b".";
    }
    let end = path.iter().rposition(|&b| b != b'/').map_or(0, |i| i + 1);
    if end == 0 {
        return b"/";
    }
    let start = path[..end].iter().rposition(|&b| b == b'/').map_or(0, |i| i + 1);
    &path[start..end]
}

/// A path of the folder analysed (root) as a flat button, its size beside
/// it in column 1 of row; a click shows it in the explorer
fn path_row(ds: &Stats, grid: &gtk4::Grid, row: c_int, path: &CStr, dir: bool, size: u64, root: &[u8]) {
    let button = gtk4::Button::new();
    button.set_has_frame(false);
    button.add_css_class("du-file");
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let icon = file_type_image();
    file_type_image_update(&icon, &cstring(basename(path.to_bytes())), dir);
    bx.append(&icon);
    let name = label_new(&lossy(inside(path.to_bytes(), root)), None, 0.0);
    name.set_hexpand(true);
    bx.append(&name);
    button.set_child(Some(&bx));
    // TRANSLATORS: tooltip of a file of the largest files: its path
    let tip = tr_text("Show in Explorer: %s").replacen("%s", &lossy(path.to_bytes()), 1);
    button.set_tooltip_text(Some(&tip));
    let weak = Rc::downgrade(ds);
    let path = path.to_owned();
    button.connect_clicked(move |_| {
        if let Some(reveal) = weak.upgrade().and_then(|ds| ds.reveal.clone()) {
            reveal(&path);
        }
    });
    button.set_hexpand(true);
    grid.attach(&button, 0, row, 1, 1);
    grid.attach(&number(&gtk4::glib::format_size(size), "du-num"), 1, row, 1, 1);
}

/// The largest files: a click shows one in the explorer
fn show_largest(ds: &Stats, st: &DiskStats, root: &[u8]) {
    if st.largest.is_empty() {
        return;
    }
    let g = section(ds, &tr_text("Largest Files"));
    for (i, f) in st.largest.iter().take(TOP_FILES).enumerate() {
        path_row(ds, &g, i as c_int, &cstring(&f.path), false, f.size, root);
    }
}

/// A flat button that counts the files of mode only (FilterMode::None: all)
fn mode_button(ds: &Stats, text: &str, tip: &str, mode: FilterMode) -> gtk4::Button {
    let button = flat_button(text);
    button.set_tooltip_text(Some(tip));
    let weak = Rc::downgrade(ds);
    button.connect_clicked(move |_| {
        if let Some(filter) = weak.upgrade().and_then(|ds| ds.filter.clone()) {
            filter(mode);
        }
    });
    button
}

/// A tally of the work tree whose name counts the files of mode only
fn git_row(ds: &Stats, grid: &gtk4::Grid, row: c_int, name: &str, mode: FilterMode, t: &DiskTally, whole: u64) {
    let tip = if mode == FilterMode::Repo {
        tr_text("Count Only the Repository Files (Tracked and Untracked)")
    } else {
        tr_text("Count Only the Ignored Files")
    };
    tally_row_with(grid, row, &mode_button(ds, name, &tip, mode), t, whole);
}

/// A tree read with a git filter: what it holds, and the way back
fn show_git_filter(ds: &Stats, mode: FilterMode) {
    let g = section(ds, &tr_text("Git Repository"));
    // TRANSLATORS: the files counted in the Disk Usage tab
    let counted = if mode == FilterMode::Repo {
        tr_text("The repository files (tracked and untracked)")
    } else {
        tr_text("The ignored files")
    };
    fact(&g, 0, &tr_text("Counted"), &counted);
    let all = mode_button(ds, &tr_text("Count All Files"), &tr_text("Count All Files Again"), FilterMode::None);
    all.set_halign(gtk4::Align::Start);
    g.attach(&all, 0, 1, 4, 1);
}

/// The room of the work tree: tracked, untracked, ignored, history, nested
fn show_git(ds: &Stats, git: &GitSpace, st: &DiskStats) {
    let g = section(ds, &tr_text("Git Repository"));
    let mut row = 0;
    if git.inside {
        // TRANSLATORS: the top of the git work tree holding the folder analysed
        let top = git.top_shown.as_ref().unwrap_or(&git.top);
        fact(&g, row, &tr_text("Repository"), &lossy(top.to_bytes()));
        row += 1;
    }
    // TRANSLATORS: files of the git index
    git_row(ds, &g, row, &tr_text("Tracked"), FilterMode::Repo, &git.tracked, st.size);
    row += 1;
    // TRANSLATORS: files of the work tree not in the git index and not ignored
    if git.untracked.size > 0 || git.untracked.count > 0 {
        git_row(ds, &g, row, &tr_text("Untracked"), FilterMode::Repo, &git.untracked, st.size);
        row += 1;
    }
    // TRANSLATORS: files left out of git by .gitignore
    git_row(ds, &g, row, &tr_text("Ignored"), FilterMode::Ignored, &git.ignored, st.size);
    row += 1;
    // TRANSLATORS: the .git folder: the commits, the objects, the index
    if git.history.size > 0 {
        tally_row(&g, row, &tr_text("History (.git)"), &git.history, st.size);
        row += 1;
    }
    if git.nested.size > 0 {
        tally_row(&g, row, &tr_text("Submodules, nested repositories"), &git.nested, st.size);
    }
}

fn show_git_entries(ds: &Stats, title: &str, entries: &[GitSpaceEntry], root: &[u8]) {
    if entries.is_empty() {
        return;
    }
    let g = section(ds, title);
    for (i, e) in entries.iter().enumerate() {
        path_row(ds, &g, i as c_int, &e.path, e.dir, e.size, root);
    }
}

fn show_errors(ds: &DuStats, st: &DiskStats) {
    if st.n_errors == 0 {
        return;
    }
    // TRANSLATORS: %s is a number of entries
    let format = ntr("Unreadable (%s entry)", "Unreadable (%s entries)", st.n_errors);
    let g = section(ds, &format.to_string_lossy().replacen("%s", &st.n_errors.to_string(), 1));
    for (i, e) in st.errors.iter().take(ERRORS_SHOWN).enumerate() {
        let (path, message) = (lossy(&e.path), lossy(&e.message));
        let l = label_new(&path, None, 0.0);
        l.set_hexpand(true);
        l.set_tooltip_text(Some(&format!("{path}\n{message}")));
        g.attach(&l, 0, i as c_int, 1, 1);
        g.attach(&label_new(&message, Some("du-muted"), 1.0), 1, i as c_int, 1, 1);
    }
}

/// Show the statistics of a scan that is over (cancelled or not), with the
/// room of its work tree (git, None outside one or for a tree read with a
/// filter: mode); scan None: a note that they come once the folder is read
pub fn disk_usage_stats_show(stats: &gtk4::Widget, scan: Option<&DiskScan>, git: Option<&GitSpace>, mode: FilterMode) {
    let Some(ds) = rust_data::<_, DuStats>(stats, STATS_KEY) else { return };
    while let Some(child) = ds.bx.first_child() {
        ds.bx.remove(&child);
    }
    let Some(scan) = scan else {
        ds.root.replace(None);
        let note = label_new(&tr_text("The statistics come once the folder is read"), Some("du-muted"), 0.0);
        note.set_wrap(true);
        note.set_ellipsize(EllipsizeMode::None);
        ds.bx.append(&note);
        return;
    };
    let (st, root) = (scan.stats(), scan.root_path());
    // A git filter cannot be repeated by the Deep Search: its groups stay put
    let searchable = mode == FilterMode::None && ds.search.is_some();
    ds.root.replace(searchable.then(|| cstring(root)));
    ds.sizes.set(st.sizes);
    show_overview(&ds, st, root);
    if let Some(git) = git {
        show_git(&ds, git, st);
    } else if mode != FilterMode::None {
        show_git_filter(&ds, mode);
    }
    if st.n_files > 0 {
        show_kinds(&ds, st);
        show_sizes(&ds, st);
        show_ages(&ds, st);
        show_extensions(&ds, st);
        show_largest(&ds, st, root);
    }
    if let Some(git) = git {
        show_git_entries(&ds, &tr_text("Largest Ignored Entries"), &git.ignored_top, root);
        show_git_entries(&ds, &tr_text("Largest Tracked Files"), &git.tracked_top, root);
    }
    show_errors(&ds, st);
}

/// The panel in its scrolled window; reveal(path): a largest file clicked;
/// filter(mode): count the files of mode only; search: a group of files
/// clicked (disk_usage_charts.rs)
pub fn disk_usage_stats_new(
    reveal: Option<Rc<dyn Fn(&CStr)>>,
    filter: Option<Rc<dyn Fn(FilterMode)>>,
    search: Option<DiskUsageSearchFn>,
) -> gtk4::Widget {
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
    bx.add_css_class("du-stats");
    let ds = Rc::new(DuStats {
        bx: bx.clone(),
        reveal,
        filter,
        search,
        root: RefCell::new(None),
        sizes: Cell::new([DiskTally { size: 0, count: 0 }; SIZE_COUNT]),
    });
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_vexpand(true);
    scroll.set_child(Some(&bx));
    set_rust_data(&scroll, STATS_KEY, ds);
    disk_usage_stats_show(scroll.upcast_ref(), None, None, FilterMode::None);
    scroll.upcast()
}
