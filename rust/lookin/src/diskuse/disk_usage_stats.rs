//! The statistics of the Disk Usage tab (src/diskuse/disk_usage_stats.h),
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
//!
//! Written on the C API of GTK, as the C was.

use super::disk_usage_charts::{disk_usage_charts_search_tip, DeepSearchRequest, DiskUsageSearch};
use crate::core::disk_scan::{disk_scan_root_path, disk_scan_stats, DiskBigFile, DiskError, DiskScan, DiskStats,
                             DiskTally};
use crate::core::disk_stats::{disk_age_criteria, disk_age_name, disk_format_files, disk_format_group,
                              disk_format_percent, disk_kind_name, disk_percent, disk_size_criteria, disk_size_label,
                              disk_size_name, disk_stats_kinds, disk_stats_top_extensions};
use crate::gettext::{ntr, tr};
use crate::git::git_space::{GitSpace, GitSpaceEntry};
use crate::glib::{array_items, GArray};
use crate::theme::icons::{file_type_image_new, file_type_image_set};
use crate::widgets::histogram::{histogram_new, histogram_set, histogram_set_activate, HistogramBin};
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;

const STATS_KEY: &CStr = c"lookin-disk-usage-stats";
const PATH_KEY: &CStr = c"lookin-disk-usage-path";
const MODE_KEY: &CStr = c"lookin-disk-usage-mode";
const GROUP_KEY: &CStr = c"lookin-disk-usage-group";
const EXT_KEY: &CStr = c"lookin-disk-usage-ext";
const TOP_EXTENSIONS: c_uint = 12;
/// largest files shown (the scan keeps more)
const TOP_FILES: usize = 25;
const ERRORS_SHOWN: usize = 20;
/// DISK_SIZE_COUNT, DISK_AGE_COUNT, DISK_KIND_COUNT
const SIZE_COUNT: usize = 10;
const AGE_COUNT: usize = 6;
const KIND_COUNT: usize = 8;

// GitFilterMode
const GIT_FILTER_NONE: c_int = 0;
const GIT_FILTER_REPO: c_int = 1;
const GIT_FILTER_IGNORED: c_int = 2;

/// DiskExtension of disk_stats.h
#[repr(C)]
struct DiskExtension {
    ext: *const c_char,
    tally: DiskTally,
}

type Reveal = Option<unsafe extern "C" fn(data: *mut c_void, path: *const c_char)>;
type Filter = Option<unsafe extern "C" fn(data: *mut c_void, mode: c_int)>;

struct DuStats {
    /// the sections, rebuilt for each scan
    bx: *mut Widget,
    reveal: Reveal,
    filter: Filter,
    search: DiskUsageSearch,
    data: *mut c_void,
    /// folder of the scan shown, NULL when its groups cannot be searched
    root: *mut c_char,
    /// its files by size
    sizes: [DiskTally; SIZE_COUNT],
}

/// An extern "C" callback of any signature as the GCallback g_signal_connect_data() takes
macro_rules! callback {
    ($f:expr, $t:ty) => {
        Some(std::mem::transmute::<$t, unsafe extern "C" fn()>($f))
    };
}

type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);

unsafe fn on_clicked(button: *mut Widget, handler: ClickedHandler, ds: *mut DuStats) {
    gobject::g_signal_connect_data(button.cast(), c"clicked".as_ptr(), callback!(handler, ClickedHandler), ds.cast(),
                                   None, 0);
}

unsafe fn label_new(text: *const c_char, css: Option<&CStr>, xalign: f32) -> *mut Widget {
    let l = gtk::gtk_label_new(text);
    gtk::gtk_label_set_xalign(l.cast(), xalign);
    gtk::gtk_label_set_ellipsize(l.cast(), pango::PANGO_ELLIPSIZE_MIDDLE);
    if let Some(css) = css {
        gtk::gtk_widget_add_css_class(l, css.as_ptr());
    }
    l
}

/// A label taking a string it frees
unsafe fn label_take(text: *mut c_char, css: Option<&CStr>, xalign: f32) -> *mut Widget {
    let l = label_new(text, css, xalign);
    glib::g_free(text.cast());
    l
}

/// A number: never cut
unsafe fn number_take(text: *mut c_char, css: &CStr) -> *mut Widget {
    let l = label_take(text, Some(css), 1.0);
    gtk::gtk_label_set_ellipsize(l.cast(), pango::PANGO_ELLIPSIZE_NONE);
    l
}

unsafe fn section_title(ds: &DuStats, title: *const c_char) {
    gtk::gtk_box_append(ds.bx.cast(), label_new(title, Some(c"du-section"), 0.0));
}

unsafe fn section(ds: &DuStats, title: *const c_char) -> *mut Widget {
    section_title(ds, title);
    let grid = gtk::gtk_grid_new();
    gtk::gtk_grid_set_row_spacing(grid.cast(), 3);
    gtk::gtk_grid_set_column_spacing(grid.cast(), 10);
    gtk::gtk_widget_add_css_class(grid, c"du-grid".as_ptr());
    gtk::gtk_box_append(ds.bx.cast(), grid);
    grid
}

/// "Name   value"
unsafe fn fact(grid: *mut Widget, row: c_int, name: *const c_char, value: *mut c_char) {
    let n = label_new(name, Some(c"du-muted"), 0.0);
    gtk::gtk_label_set_ellipsize(n.cast(), pango::PANGO_ELLIPSIZE_NONE);
    gtk::gtk_grid_attach(grid.cast(), n, 0, row, 1, 1);
    let v = label_take(value, Some(c"du-num"), 0.0);
    gtk::gtk_widget_set_hexpand(v, 1);
    gtk::gtk_widget_set_tooltip_text(v, gtk::gtk_label_get_text(v.cast()));
    gtk::gtk_grid_attach(grid.cast(), v, 1, row, 3, 1);
}

unsafe fn share_bar(part: u64, whole: u64) -> *mut Widget {
    let bar = gtk::gtk_level_bar_new_for_interval(0.0, 1.0);
    gtk::gtk_level_bar_remove_offset_value(bar.cast(), c"low".as_ptr());
    gtk::gtk_level_bar_remove_offset_value(bar.cast(), c"high".as_ptr());
    gtk::gtk_level_bar_remove_offset_value(bar.cast(), c"full".as_ptr());
    gtk::gtk_level_bar_set_value(bar.cast(), (disk_percent(part, whole) / 100.0).clamp(0.0, 1.0));
    gtk::gtk_widget_set_valign(bar, gtk::GTK_ALIGN_CENTER);
    gtk::gtk_widget_set_size_request(bar, 60, -1);
    gtk::gtk_widget_set_hexpand(bar, 1);
    bar
}

/// "name  [bar]  size  files", the bar the part of whole
unsafe fn tally_row_with(grid: *mut Widget, row: c_int, n: *mut Widget, t: &DiskTally, whole: u64) {
    gtk::gtk_grid_attach(grid.cast(), n, 0, row, 1, 1);
    let bar = share_bar(t.size, whole);
    let pct = disk_format_percent(t.size, whole);
    gtk::gtk_widget_set_tooltip_text(bar, pct);
    glib::g_free(pct.cast());
    gtk::gtk_grid_attach(grid.cast(), bar, 1, row, 1, 1);
    gtk::gtk_grid_attach(grid.cast(), number_take(glib::g_format_size(t.size), c"du-num"), 2, row, 1, 1);
    gtk::gtk_grid_attach(grid.cast(), number_take(disk_format_files(t.count), c"du-muted"), 3, row, 1, 1);
}

unsafe fn tally_row(grid: *mut Widget, row: c_int, name: *const c_char, t: &DiskTally, whole: u64) {
    let n = label_new(name, None, 0.0);
    gtk::gtk_label_set_ellipsize(n.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_widget_set_tooltip_text(n, name);
    tally_row_with(grid, row, n, t, whole);
}

unsafe fn date_text(t: i64) -> *mut c_char {
    let dt = if t > 0 { glib::g_date_time_new_from_unix_local(t) } else { null_mut() };
    if dt.is_null() {
        return glib::g_strdup(c"–".as_ptr());
    }
    let text = glib::g_date_time_format(dt, c"%Y-%m-%d %H:%M".as_ptr());
    glib::g_date_time_unref(dt);
    text
}

unsafe fn count_text(n: u64) -> *mut c_char {
    glib::g_strdup_printf(c"%lu".as_ptr(), n as std::ffi::c_ulong)
}

/// path inside the folder analysed (root), without its leading separator
unsafe fn inside(path: *const c_char, root: *const c_char) -> *const c_char {
    if glib::g_str_has_prefix(path, root) == 0 {
        return path;
    }
    let mut rel = path.add(CStr::from_ptr(root).to_bytes().len());
    while *rel == b'/' as c_char {
        rel = rel.add(1);
    }
    rel
}

/// The overview: sizes, counts and what was left out
unsafe fn show_overview(ds: &DuStats, st: &DiskStats, root: *const c_char) {
    let g = section(ds, tr("Overview").as_ptr());
    let mut row = 0;
    let mut add = |name: std::ffi::CString, value: *mut c_char| {
        fact(g, row, name.as_ptr(), value);
        row += 1;
    };
    add(tr("Size"), glib::g_format_size(st.size));
    add(tr("On disk"), glib::g_format_size(st.disk));
    add(tr("Files"), count_text(st.n_files));
    add(tr("Folders"), count_text(st.n_dirs));
    if st.n_files > 0 {
        add(tr("Average file"), glib::g_format_size(st.size / st.n_files));
    }
    if st.n_empty_files > 0 {
        add(tr("Empty files"), count_text(st.n_empty_files));
    }
    if st.n_empty_dirs > 0 {
        add(tr("Empty folders"), count_text(st.n_empty_dirs));
    }
    if st.n_symlinks > 0 {
        add(tr("Symbolic links"), count_text(st.n_symlinks));
    }
    if st.n_hardlinks > 0 {
        // TRANSLATORS: links to files already counted, left out of the sizes
        add(tr("Hard links left out"), count_text(st.n_hardlinks));
    }
    if st.n_special > 0 {
        add(tr("Devices, pipes, sockets"), count_text(st.n_special));
    }
    if st.n_mounts > 0 {
        add(tr("Other filesystems left out"), count_text(st.n_mounts));
    }
    // TRANSLATORS: files and folders excluded from the calculation on request
    if st.n_excluded > 0 {
        add(tr("Excluded"), count_text(st.n_excluded));
    }
    if st.n_files > 0 {
        add(tr("Oldest change"), date_text(st.oldest));
        add(tr("Newest change"), date_text(st.newest));
    }
    if !st.deepest.is_null() {
        // TRANSLATORS: depth of the deepest folder, and its path
        let format = ntr("%1$u level: %2$s", "%1$u levels: %2$s", st.max_depth as u64);
        add(tr("Deepest folder"), glib::g_strdup_printf(format.as_ptr(), st.max_depth, inside(st.deepest, root)));
    }
}

unsafe fn show_kinds(ds: &DuStats, st: &DiskStats) {
    let mut kinds = [DiskTally { size: 0, count: 0 }; KIND_COUNT];
    disk_stats_kinds(st, kinds.as_mut_ptr());
    // Largest first
    let mut order: [usize; KIND_COUNT] = [0, 1, 2, 3, 4, 5, 6, 7];
    for i in 1..KIND_COUNT {
        let mut j = i;
        while j > 0 && kinds[order[j]].size > kinds[order[j - 1]].size {
            order.swap(j, j - 1);
            j -= 1;
        }
    }
    let g = section(ds, tr("By Kind").as_ptr());
    let mut row = 0;
    for &k in &order {
        let t = &kinds[k];
        if t.count > 0 {
            tally_row(g, row, disk_kind_name(k as c_int), t, st.size);
            row += 1;
        }
    }
}

/// The files of the scan within criteria, in the Deep Search tab
unsafe fn search(ds: &DuStats, r: &mut DeepSearchRequest) {
    let Some(search) = ds.search else { return };
    if ds.root.is_null() {
        return;
    }
    r.folder = ds.root;
    search(ds.data, r);
}

unsafe extern "C" fn on_size_bar(data: *mut c_void, bin: c_uint) {
    let ds = &*(data as *const DuStats);
    if bin as usize >= SIZE_COUNT || ds.sizes[bin as usize].count == 0 {
        return;
    }
    let (mut min, mut max): (*mut c_char, *mut c_char) = (null_mut(), null_mut());
    disk_size_criteria(bin as c_int, &mut min, &mut max);
    let mut r = DeepSearchRequest { min_size: min, max_size: max, ..Default::default() };
    search(ds, &mut r);
    glib::g_free(min.cast());
    glib::g_free(max.cast());
}

unsafe extern "C" fn on_age_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let (mut after, mut before): (*mut c_char, *mut c_char) = (null_mut(), null_mut());
    let group = gobject::g_object_get_data(button.cast(), GROUP_KEY.as_ptr()) as isize as c_int;
    disk_age_criteria(group, &mut after, &mut before);
    let mut r = DeepSearchRequest { after, before, ..Default::default() };
    search(&*(data as *const DuStats), &mut r);
    glib::g_free(after.cast());
    glib::g_free(before.cast());
}

unsafe extern "C" fn on_ext_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let ext = gobject::g_object_get_data(button.cast(), EXT_KEY.as_ptr()) as *const c_char;
    let mut r = DeepSearchRequest { extensions: ext, ..Default::default() };
    search(&*(data as *const DuStats), &mut r);
}

/// What a row of a group of files holds when it lists them
enum Group {
    /// An age (GROUP_KEY)
    Age(c_int),
    /// An extension (EXT_KEY, owned), None for "(none)"
    Ext(Option<*mut c_char>),
}

/// A row of a group of files: its name a flat button that lists them in
/// the Deep Search tab when they can be searched
unsafe fn group_row(ds: *mut DuStats, grid: *mut Widget, row: c_int, name: *const c_char, t: &DiskTally, whole: u64,
                    group: Group) {
    let clickable = !matches!(group, Group::Ext(None));
    if (*ds).root.is_null() || t.count == 0 || !clickable {
        if let Group::Ext(Some(ext)) = group {
            glib::g_free(ext.cast());
        }
        tally_row(grid, row, name, t, whole);
        return;
    }
    let button = gtk::gtk_button_new();
    gtk::gtk_button_set_has_frame(button.cast(), 0);
    gtk::gtk_widget_add_css_class(button, c"du-file".as_ptr());
    let l = label_new(name, None, 0.0);
    gtk::gtk_label_set_ellipsize(l.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_button_set_child(button.cast(), l);
    let tip = disk_usage_charts_search_tip(name);
    gtk::gtk_widget_set_tooltip_text(button, tip);
    glib::g_free(tip.cast());
    match group {
        Group::Age(a) => {
            gobject::g_object_set_data_full(button.cast(), GROUP_KEY.as_ptr(), a as isize as *mut c_void, None);
            on_clicked(button, on_age_clicked, ds);
        }
        Group::Ext(ext) => {
            let ext = ext.unwrap_or(null_mut());
            gobject::g_object_set_data_full(button.cast(), EXT_KEY.as_ptr(), ext.cast(), Some(glib::g_free));
            on_clicked(button, on_ext_clicked, ds);
        }
    }
    tally_row_with(grid, row, button, t, whole);
}

/// The files by size: a histogram of their number and of their room
unsafe fn show_sizes(ds: *mut DuStats, st: &DiskStats) {
    section_title(&*ds, tr("By Size").as_ptr());
    let mut tips: Vec<*mut c_char> = Vec::with_capacity(SIZE_COUNT);
    let mut bins: Vec<HistogramBin> = Vec::with_capacity(SIZE_COUNT);
    for g in 0..SIZE_COUNT {
        let mut tip = disk_format_group(disk_size_name(g as c_int), &st.sizes[g], st.n_files, st.size);
        if !(*ds).root.is_null() && st.sizes[g].count > 0 {
            let with = disk_usage_charts_search_tip(tip);
            glib::g_free(tip.cast());
            tip = with;
        }
        tips.push(tip);
        bins.push(HistogramBin { label: disk_size_label(g as c_int), tip, count: st.sizes[g].count,
                                 size: st.sizes[g].size });
    }
    let chart = histogram_new();
    gtk::gtk_widget_add_css_class(chart, c"du-histogram".as_ptr());
    gtk::gtk_widget_set_size_request(chart, -1, 120); // a scrolled window gives the least height
    histogram_set(chart, bins.as_ptr(), SIZE_COUNT as c_uint);
    if !(*ds).root.is_null() {
        histogram_set_activate(chart, Some(on_size_bar), ds.cast());
    }
    for tip in tips {
        glib::g_free(tip.cast());
    }
    gtk::gtk_box_append((*ds).bx.cast(), chart);
}

unsafe fn show_ages(ds: *mut DuStats, st: &DiskStats) {
    let g = section(&*ds, tr("By Last Change").as_ptr());
    for a in 0..AGE_COUNT {
        group_row(ds, g, a as c_int, disk_age_name(a as c_int), &st.ages[a], st.size, Group::Age(a as c_int));
    }
}

unsafe fn show_extensions(ds: *mut DuStats, st: &DiskStats) {
    let top = disk_stats_top_extensions(st, TOP_EXTENSIONS);
    let g = section(&*ds, tr("By Extension").as_ptr());
    for (i, e) in array_items::<DiskExtension>(top as *const GArray).iter().enumerate() {
        let any = *e.ext != 0; // "(none)": the Deep Search has no criterion for it
        let name = if any {
            glib::g_strconcat(c".".as_ptr(), e.ext, null::<c_char>())
        } else {
            glib::g_strdup(tr("(none)").as_ptr())
        };
        group_row(ds, g, i as c_int, name, &e.tally, st.size, Group::Ext(any.then(|| glib::g_strdup(e.ext))));
        glib::g_free(name.cast());
    }
    glib::g_array_unref(top.cast());
}

unsafe extern "C" fn on_file_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let ds = &*(data as *const DuStats);
    let path = gobject::g_object_get_data(button.cast(), PATH_KEY.as_ptr()) as *const c_char;
    if let (Some(reveal), false) = (ds.reveal, path.is_null()) {
        reveal(ds.data, path);
    }
}

/// A path of the folder analysed (root) as a flat button, its size beside
/// it in column 1 of row; a click shows it in the explorer
unsafe fn path_row(ds: *mut DuStats, grid: *mut Widget, row: c_int, path: *const c_char, dir: bool, size: u64,
                   root: *const c_char) {
    let button = gtk::gtk_button_new();
    gtk::gtk_button_set_has_frame(button.cast(), 0);
    gtk::gtk_widget_add_css_class(button, c"du-file".as_ptr());
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    let icon = file_type_image_new();
    let base = glib::g_path_get_basename(path);
    file_type_image_set(icon, base, dir as c_int);
    glib::g_free(base.cast());
    gtk::gtk_box_append(bx.cast(), icon);
    let name = label_new(inside(path, root), None, 0.0);
    gtk::gtk_widget_set_hexpand(name, 1);
    gtk::gtk_box_append(bx.cast(), name);
    gtk::gtk_button_set_child(button.cast(), bx);
    // TRANSLATORS: tooltip of a file of the largest files: its path
    let format = tr("Show in Explorer: %s");
    let tip = glib::g_strdup_printf(format.as_ptr(), path);
    gtk::gtk_widget_set_tooltip_text(button, tip);
    glib::g_free(tip.cast());
    gobject::g_object_set_data_full(button.cast(), PATH_KEY.as_ptr(), glib::g_strdup(path).cast(), Some(glib::g_free));
    on_clicked(button, on_file_clicked, ds);
    gtk::gtk_widget_set_hexpand(button, 1);
    gtk::gtk_grid_attach(grid.cast(), button, 0, row, 1, 1);
    gtk::gtk_grid_attach(grid.cast(), number_take(glib::g_format_size(size), c"du-num"), 1, row, 1, 1);
}

/// The largest files: a click shows one in the explorer
unsafe fn show_largest(ds: *mut DuStats, st: &DiskStats, root: *const c_char) {
    let largest = array_items::<DiskBigFile>(st.largest);
    if largest.is_empty() {
        return;
    }
    let g = section(&*ds, tr("Largest Files").as_ptr());
    for (i, f) in largest.iter().take(TOP_FILES).enumerate() {
        path_row(ds, g, i as c_int, f.path, false, f.size, root);
    }
}

unsafe extern "C" fn on_mode_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let ds = &*(data as *const DuStats);
    if let Some(filter) = ds.filter {
        filter(ds.data, gobject::g_object_get_data(button.cast(), MODE_KEY.as_ptr()) as isize as c_int);
    }
}

/// A flat button that counts the files of mode only (GIT_FILTER_NONE: all)
unsafe fn mode_button(ds: *mut DuStats, text: *const c_char, tip: *const c_char, mode: c_int) -> *mut Widget {
    let button = gtk::gtk_button_new();
    gtk::gtk_button_set_has_frame(button.cast(), 0);
    gtk::gtk_widget_add_css_class(button, c"du-file".as_ptr());
    let l = label_new(text, None, 0.0);
    gtk::gtk_label_set_ellipsize(l.cast(), pango::PANGO_ELLIPSIZE_END);
    gtk::gtk_button_set_child(button.cast(), l);
    gtk::gtk_widget_set_tooltip_text(button, tip);
    gobject::g_object_set_data(button.cast(), MODE_KEY.as_ptr(), mode as isize as *mut c_void);
    on_clicked(button, on_mode_clicked, ds);
    button
}

/// A tally of the work tree whose name counts the files of mode only
unsafe fn git_row(ds: *mut DuStats, grid: *mut Widget, row: c_int, name: *const c_char, mode: c_int, t: &DiskTally,
                  whole: u64) {
    let tip = if mode == GIT_FILTER_REPO {
        tr("Count Only the Repository Files (Tracked and Untracked)")
    } else {
        tr("Count Only the Ignored Files")
    };
    tally_row_with(grid, row, mode_button(ds, name, tip.as_ptr(), mode), t, whole);
}

/// A tree read with a git filter: what it holds, and the way back
unsafe fn show_git_filter(ds: *mut DuStats, mode: c_int) {
    let g = section(&*ds, tr("Git Repository").as_ptr());
    // TRANSLATORS: the files counted in the Disk Usage tab
    let counted = if mode == GIT_FILTER_REPO {
        tr("The repository files (tracked and untracked)")
    } else {
        tr("The ignored files")
    };
    fact(g, 0, tr("Counted").as_ptr(), glib::g_strdup(counted.as_ptr()));
    let all = mode_button(ds, tr("Count All Files").as_ptr(), tr("Count All Files Again").as_ptr(), GIT_FILTER_NONE);
    gtk::gtk_widget_set_halign(all, gtk::GTK_ALIGN_START);
    gtk::gtk_grid_attach(g.cast(), all, 0, 1, 4, 1);
}

/// The room of the work tree: tracked, untracked, ignored, history, nested
unsafe fn show_git(ds: *mut DuStats, git: &GitSpace, st: &DiskStats) {
    let g = section(&*ds, tr("Git Repository").as_ptr());
    let mut row = 0;
    if git.inside != 0 {
        // TRANSLATORS: the top of the git work tree holding the folder analysed
        let top = if !git.top_shown.is_null() { git.top_shown } else { git.top };
        fact(g, row, tr("Repository").as_ptr(), glib::g_strdup(top));
        row += 1;
    }
    // TRANSLATORS: files of the git index
    git_row(ds, g, row, tr("Tracked").as_ptr(), GIT_FILTER_REPO, &git.tracked, st.size);
    row += 1;
    // TRANSLATORS: files of the work tree not in the git index and not ignored
    if git.untracked.size > 0 || git.untracked.count > 0 {
        git_row(ds, g, row, tr("Untracked").as_ptr(), GIT_FILTER_REPO, &git.untracked, st.size);
        row += 1;
    }
    // TRANSLATORS: files left out of git by .gitignore
    git_row(ds, g, row, tr("Ignored").as_ptr(), GIT_FILTER_IGNORED, &git.ignored, st.size);
    row += 1;
    // TRANSLATORS: the .git folder: the commits, the objects, the index
    if git.history.size > 0 {
        tally_row(g, row, tr("History (.git)").as_ptr(), &git.history, st.size);
        row += 1;
    }
    if git.nested.size > 0 {
        tally_row(g, row, tr("Submodules, nested repositories").as_ptr(), &git.nested, st.size);
    }
}

unsafe fn show_git_entries(ds: *mut DuStats, title: *const c_char, entries: *const GArray, root: *const c_char) {
    let entries = array_items::<GitSpaceEntry>(entries);
    if entries.is_empty() {
        return;
    }
    let g = section(&*ds, title);
    for (i, e) in entries.iter().enumerate() {
        path_row(ds, g, i as c_int, e.path, e.dir != 0, e.size, root);
    }
}

unsafe fn show_errors(ds: &DuStats, st: &DiskStats) {
    if st.n_errors == 0 {
        return;
    }
    let n = count_text(st.n_errors);
    // TRANSLATORS: %s is a number of entries
    let format = ntr("Unreadable (%s entry)", "Unreadable (%s entries)", st.n_errors);
    let title = glib::g_strdup_printf(format.as_ptr(), n);
    let g = section(ds, title);
    glib::g_free(title.cast());
    glib::g_free(n.cast());
    for (i, e) in array_items::<DiskError>(st.errors).iter().take(ERRORS_SHOWN).enumerate() {
        let path = label_new(e.path, None, 0.0);
        gtk::gtk_widget_set_hexpand(path, 1);
        let tip = glib::g_strdup_printf(c"%s\n%s".as_ptr(), e.path, e.message);
        gtk::gtk_widget_set_tooltip_text(path, tip);
        glib::g_free(tip.cast());
        gtk::gtk_grid_attach(g.cast(), path, 0, i as c_int, 1, 1);
        gtk::gtk_grid_attach(g.cast(), label_new(e.message, Some(c"du-muted"), 1.0), 1, i as c_int, 1, 1);
    }
}

/// Show the statistics of a scan that is over (cancelled or not), with the
/// room of its work tree (git, NULL outside one or for a tree read with a
/// filter: mode); scan NULL: a note that they come once the folder is read
///
/// # Safety
/// `stats` is NULL or a widget; `scan` and `git` NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn disk_usage_stats_show(stats: *mut Widget, scan: *const DiskScan, git: *const GitSpace,
                                               mode: c_int) {
    let ds = if stats.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data(stats.cast(), STATS_KEY.as_ptr()) as *mut DuStats
    };
    if ds.is_null() {
        return;
    }
    loop {
        let child = gtk::gtk_widget_get_first_child((*ds).bx);
        if child.is_null() {
            break;
        }
        gtk::gtk_box_remove((*ds).bx.cast(), child);
    }
    if scan.is_null() {
        glib::g_free((*ds).root.cast());
        (*ds).root = null_mut();
        let note = label_new(tr("The statistics come once the folder is read").as_ptr(), Some(c"du-muted"), 0.0);
        gtk::gtk_label_set_wrap(note.cast(), 1);
        gtk::gtk_label_set_ellipsize(note.cast(), pango::PANGO_ELLIPSIZE_NONE);
        gtk::gtk_box_append((*ds).bx.cast(), note);
        return;
    }
    let st = &*disk_scan_stats(scan);
    let root = disk_scan_root_path(scan);
    // A git filter cannot be repeated by the Deep Search: its groups stay put
    glib::g_free((*ds).root.cast());
    (*ds).root = if mode == GIT_FILTER_NONE && (*ds).search.is_some() { glib::g_strdup(root) } else { null_mut() };
    (*ds).sizes = st.sizes;
    show_overview(&*ds, st, root);
    if let Some(git) = git.as_ref() {
        show_git(ds, git, st);
    } else if mode != GIT_FILTER_NONE {
        show_git_filter(ds, mode);
    }
    if st.n_files > 0 {
        show_kinds(&*ds, st);
        show_sizes(ds, st);
        show_ages(ds, st);
        show_extensions(ds, st);
        show_largest(ds, st, root);
    }
    if let Some(git) = git.as_ref() {
        show_git_entries(ds, tr("Largest Ignored Entries").as_ptr(), git.ignored_top, root);
        show_git_entries(ds, tr("Largest Tracked Files").as_ptr(), git.tracked_top, root);
    }
    show_errors(&*ds, st);
}

unsafe extern "C" fn stats_free(data: *mut c_void) {
    let ds = Box::from_raw(data as *mut DuStats);
    glib::g_free(ds.root.cast());
}

/// The panel in its scrolled window; reveal(data, path): a largest file
/// clicked; filter(data, mode): count the files of mode only; search: a
/// group of files clicked (disk_usage_charts.h)
///
/// # Safety
/// The functions take `data`.
#[no_mangle]
pub unsafe extern "C" fn disk_usage_stats_new(reveal: Reveal, filter: Filter, search: DiskUsageSearch,
                                              data: *mut c_void) -> *mut Widget {
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 4);
    let ds = Box::into_raw(Box::new(DuStats { bx, reveal, filter, search, data, root: null_mut(),
                                              sizes: [DiskTally { size: 0, count: 0 }; SIZE_COUNT] }));
    gtk::gtk_widget_add_css_class(bx, c"du-stats".as_ptr());
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_scrolled_window_set_policy(scroll.cast(), gtk::GTK_POLICY_NEVER, gtk::GTK_POLICY_AUTOMATIC);
    gtk::gtk_widget_set_vexpand(scroll, 1);
    gtk::gtk_scrolled_window_set_child(scroll.cast(), bx);
    gobject::g_object_set_data_full(scroll.cast(), STATS_KEY.as_ptr(), ds.cast(), Some(stats_free));
    disk_usage_stats_show(scroll, null(), null(), GIT_FILTER_NONE);
    scroll
}
