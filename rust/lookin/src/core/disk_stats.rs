//! Statistics of a disk usage scan grouped for display
//! (core/disk_stats.rs): file kinds from the extensions, the largest
//! extensions, the names of the age and size groups, percentages.

use super::disk_scan::{disk_size_bounds, DiskStats, DiskTally};
use super::file_types::{file_family_name, file_family_of_kind, file_kind_from_name};
use crate::gettext::{ntr, tr, tr_static};
use crate::glib::{self, GArray};
use std::ffi::{c_char, c_int, CStr};
use std::ptr::null_mut;

const KIND_OTHER: c_int = 7;
const KIND_COUNT: usize = 8;
const AGE_COUNT: c_int = 6;
const SIZE_HUGE: c_int = 9;
const SIZE_COUNT: c_int = 10;

extern "C" {
    fn g_format_size(size: u64) -> *mut c_char;
    fn g_strdup_printf(format: *const c_char, ...) -> *mut c_char;
}

unsafe fn bytes<'a>(p: *const c_char) -> &'a [u8] {
    if p.is_null() {
        b""
    } else {
        CStr::from_ptr(p).to_bytes()
    }
}

/// Kind of the files with this lower-case extension ("" for none)
///
/// # Safety
/// `ext` NULL or a C string.
pub unsafe extern "C" fn disk_kind_of_extension(ext: *const c_char) -> c_int {
    let ext = bytes(ext);
    if ext.is_empty() {
        return KIND_OTHER;
    }
    let mut name = b"x.".to_vec();
    name.extend_from_slice(ext);
    file_family_of_kind(file_kind_from_name(&name))
}

/// Translated name of a kind
pub extern "C" fn disk_kind_name(kind: c_int) -> *const c_char {
    file_family_name(kind).as_ptr()
}

/// Size and count per kind, summed from stats->extensions
///
/// # Safety
/// `stats` NULL or DiskStats; `out` DISK_KIND_COUNT tallies.
pub unsafe extern "C" fn disk_stats_kinds(stats: *const DiskStats, out: *mut DiskTally) {
    let out = std::slice::from_raw_parts_mut(out, KIND_COUNT);
    for t in out.iter_mut() {
        *t = DiskTally { size: 0, count: 0 };
    }
    let Some(st) = stats.as_ref() else { return };
    if st.extensions.is_null() {
        return;
    }
    for (key, value) in glib::hash_table_pairs(st.extensions) {
        let t = &*value.cast::<DiskTally>();
        let k = &mut out[disk_kind_of_extension(key.cast()) as usize];
        k.size = k.size.wrapping_add(t.size);
        k.count = k.count.wrapping_add(t.count);
    }
}

#[repr(C)]
struct DiskExtension {
    ext: *const c_char, // borrowed from the stats
    tally: DiskTally,
}

/// The n extensions taking the most room, largest first; ties by name
///
/// # Safety
/// `stats` NULL or DiskStats.
pub unsafe extern "C" fn disk_stats_top_extensions(stats: *const DiskStats, n: u32) -> *mut GArray {
    let out = glib::g_array_new(0, 0, std::mem::size_of::<DiskExtension>() as u32);
    let Some(st) = stats.as_ref() else { return out };
    if st.extensions.is_null() {
        return out;
    }
    let mut all: Vec<DiskExtension> = glib::hash_table_pairs(st.extensions)
        .into_iter()
        .map(|(k, v)| DiskExtension { ext: k.cast(), tally: *v.cast::<DiskTally>() })
        .collect();
    all.sort_by(|x, y| y.tally.size.cmp(&x.tally.size).then_with(|| bytes(x.ext).cmp(bytes(y.ext))));
    all.truncate(n as usize);
    glib::g_array_append_vals(out, all.as_ptr().cast(), all.len() as u32);
    out
}

/// Translated name of an age group
pub extern "C" fn disk_age_name(age: c_int) -> *const c_char {
    match age {
        0 => tr_static("Less than a day"),
        1 => tr_static("Less than a week"),
        2 => tr_static("Less than a month"),
        3 => tr_static("Less than a year"),
        4 => tr_static("1 to 3 years"),
        _ => tr_static("Over 3 years"),
    }
}

/// Translated name of a size group
pub extern "C" fn disk_size_name(size: c_int) -> *const c_char {
    match size {
        // TRANSLATORS: a group of files by size: those of 0 bytes
        0 => tr_static("Empty"),
        // TRANSLATORS: groups of files by size; k, M, G are powers of 1024
        1 => tr_static("Under 1k"),
        2 => tr_static("1k to 10k"),
        3 => tr_static("10k to 100k"),
        4 => tr_static("100k to 1M"),
        5 => tr_static("1M to 10M"),
        6 => tr_static("10M to 100M"),
        7 => tr_static("100M to 1G"),
        8 => tr_static("1G to 10G"),
        _ => tr_static("10G and more"),
    }
}

/// Short label of a size group (the units of the criteria: not translated)
pub extern "C" fn disk_size_label(size: c_int) -> *const c_char {
    const LABELS: [&CStr; SIZE_COUNT as usize] = [c"0", c"<1k", c"1k", c"10k", c"100k", c"1M", c"10M", c"100M", c"1G", c"10G+"];
    let i = if (size as u32) < SIZE_COUNT as u32 { size } else { SIZE_HUGE };
    LABELS[i as usize].as_ptr()
}

/// Short label of an age group
pub extern "C" fn disk_age_label(age: c_int) -> *const c_char {
    match age {
        // TRANSLATORS: short labels of the age groups under the bars of a chart: less than a day, a week...
        0 => tr_static("< 1 d"),
        1 => tr_static("< 1 w"),
        2 => tr_static("< 1 mo"),
        3 => tr_static("< 1 y"),
        4 => tr_static("1–3 y"),
        _ => tr_static("3 y +"),
    }
}

/// part of whole as a percentage, 0 when whole is 0
pub extern "C" fn disk_percent(part: u64, whole: u64) -> f64 {
    if whole > 0 {
        100.0 * part as f64 / whole as f64
    } else {
        0.0
    }
}

/// "12.3%", "< 0.1%" for a tiny non-zero part, "0.0%"
pub extern "C" fn disk_format_percent(part: u64, whole: u64) -> *mut c_char {
    let p = disk_percent(part, whole);
    if part > 0 && p < 0.1 {
        return glib::strdup(b"< 0.1%");
    }
    // SAFETY: a format taking one double
    unsafe { g_strdup_printf(c"%.1f%%".as_ptr(), p) }
}

/// "1 file", "12340 files"
pub extern "C" fn disk_format_files(n: u64) -> *mut c_char {
    let num = glib::cstring(n.to_string().as_bytes());
    // TRANSLATORS: %s is a number of files
    let format = ntr("%s file", "%s files", n);
    // SAFETY: a format taking one string
    unsafe { g_strdup_printf(format.as_ptr(), num.as_ptr()) }
}

/// The Deep Search criteria that find the files of a size group
///
/// # Safety
/// `min`, `max` valid.
pub unsafe extern "C" fn disk_size_criteria(group: c_int, min: *mut *mut c_char, max: *mut *mut c_char) {
    let (lo, hi) = disk_size_bounds(group);
    *min = glib::strdup(lo.to_string().as_bytes());
    *max = if hi >= 0 { glib::strdup(hi.to_string().as_bytes()) } else { null_mut() };
}

/// And of an age group, from now: times ago, NULL for no bound
///
/// # Safety
/// `after`, `before` valid.
pub unsafe extern "C" fn disk_age_criteria(age: c_int, after: *mut *mut c_char, before: *mut *mut c_char) {
    // The tops of the groups in days, as disk_age_of() counts them
    const DAYS: [i32; AGE_COUNT as usize - 1] = [1, 7, 30, 365, 3 * 365];
    let a = age.clamp(0, AGE_COUNT - 1) as usize;
    *after = if a < AGE_COUNT as usize - 1 { glib::strdup(format!("{}d", DAYS[a]).as_bytes()) } else { null_mut() };
    *before = if a > 0 { glib::strdup(format!("{}d", DAYS[a - 1]).as_bytes()) } else { null_mut() };
}

/// disk_size_label() and disk_size_name() of a size group
pub fn disk_size_texts(size: c_int) -> (&'static CStr, &'static CStr) {
    // SAFETY: both give static C strings (literals or tr_static())
    unsafe { (CStr::from_ptr(disk_size_label(size)), CStr::from_ptr(disk_size_name(size))) }
}

/// Tooltip of a group of a histogram, as disk_format_group()
pub fn disk_group_tip(name: &CStr, t: &DiskTally, all_count: u64, all_size: u64) -> Vec<u8> {
    // SAFETY: a C string and a tally; the new string taken here
    unsafe { glib::take(disk_format_group(name.as_ptr(), t, all_count, all_size)).unwrap_or_default() }
}

/// Tooltip of a group of a histogram
///
/// # Safety
/// `name` a C string; `t` a tally.
pub unsafe extern "C" fn disk_format_group(name: *const c_char, t: *const DiskTally, all_count: u64, all_size: u64) -> *mut c_char {
    let t = &*t;
    let parts = [
        glib::take(disk_format_files(t.count)),
        glib::take(disk_format_percent(t.count, all_count)),
        glib::take(g_format_size(t.size)),
        glib::take(disk_format_percent(t.size, all_size)),
    ];
    let [files, files_pct, size, size_pct] = parts.map(Option::unwrap_or_default);
    // printf's "%s" of NULL
    let mut tip = if name.is_null() { b"(null)".to_vec() } else { bytes(name).to_vec() };
    for (sep, s) in [(&b"\n"[..], &files), (b" (", &files_pct), (b")\n", &size), (b" (", &size_pct)] {
        tip.extend_from_slice(sep);
        tip.extend_from_slice(s);
    }
    tip.push(b')');
    glib::strdup(&tip)
}

/// "2.1 GB (12340 files)"
///
/// # Safety
/// `t` a tally.
pub unsafe extern "C" fn disk_format_tally(t: *const DiskTally) -> *mut c_char {
    let t = &*t;
    let size = g_format_size(t.size);
    let count = disk_format_files(t.count);
    // TRANSLATORS: a size and a number of files: "2.1 GB (124 files)"
    let format = tr("%s (%s)");
    let text = g_strdup_printf(format.as_ptr(), size, count);
    glib::g_free(size.cast());
    glib::g_free(count.cast());
    text
}
