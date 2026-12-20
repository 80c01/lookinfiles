//! Statistics of a disk usage scan grouped for display
//! (core/disk_stats.rs): file kinds from the extensions, the largest
//! extensions, the names of the age and size groups, percentages.

use super::disk_scan::{disk_size_bounds, DiskStats, DiskTally};
use super::file_types::{file_family_name, file_family_of_kind, file_kind_from_name};
use crate::gettext::{ntr, tr, tr_static_cstr};
use crate::glib;
use std::ffi::{c_int, CStr};

const KIND_OTHER: c_int = 7;
const KIND_COUNT: usize = 8;
const AGE_COUNT: c_int = 6;
const SIZE_HUGE: c_int = 9;
const SIZE_COUNT: c_int = 10;

/// Kind of the files with this lower-case extension ("" for none)
pub fn disk_kind_of_extension(ext: &[u8]) -> c_int {
    if ext.is_empty() {
        return KIND_OTHER;
    }
    let mut name = b"x.".to_vec();
    name.extend_from_slice(ext);
    file_family_of_kind(file_kind_from_name(&name))
}

/// Translated name of a kind
pub fn disk_kind_name(kind: c_int) -> &'static CStr {
    file_family_name(kind)
}

/// The extensions of the stats and their tallies
fn extensions(st: &DiskStats) -> Vec<(&[u8], DiskTally)> {
    if st.extensions.is_null() {
        return Vec::new();
    }
    // SAFETY: extensions is a table of the stats: C string keys, DiskTally
    // values, alive with the stats
    unsafe {
        glib::hash_table_pairs(st.extensions)
            .into_iter()
            .map(|(k, v)| (glib::cstr(k.cast()).unwrap_or_default(), *v.cast::<DiskTally>()))
            .collect()
    }
}

/// Size and count per kind, summed from stats->extensions
pub fn disk_stats_kinds(st: &DiskStats) -> [DiskTally; KIND_COUNT] {
    let mut out = [DiskTally { size: 0, count: 0 }; KIND_COUNT];
    for (ext, t) in extensions(st) {
        let k = &mut out[disk_kind_of_extension(ext) as usize];
        k.size = k.size.wrapping_add(t.size);
        k.count = k.count.wrapping_add(t.count);
    }
    out
}

/// The n extensions taking the most room, largest first; ties by name
pub fn disk_stats_top_extensions(st: &DiskStats, n: usize) -> Vec<(Vec<u8>, DiskTally)> {
    let mut all = extensions(st);
    all.sort_by(|x, y| y.1.size.cmp(&x.1.size).then_with(|| x.0.cmp(y.0)));
    all.truncate(n);
    all.into_iter().map(|(e, t)| (e.to_vec(), t)).collect()
}

/// Translated name of an age group
pub fn disk_age_name(age: c_int) -> &'static CStr {
    match age {
        0 => tr_static_cstr("Less than a day"),
        1 => tr_static_cstr("Less than a week"),
        2 => tr_static_cstr("Less than a month"),
        3 => tr_static_cstr("Less than a year"),
        4 => tr_static_cstr("1 to 3 years"),
        _ => tr_static_cstr("Over 3 years"),
    }
}

/// Translated name of a size group
pub fn disk_size_name(size: c_int) -> &'static CStr {
    match size {
        // TRANSLATORS: a group of files by size: those of 0 bytes
        0 => tr_static_cstr("Empty"),
        // TRANSLATORS: groups of files by size; k, M, G are powers of 1024
        1 => tr_static_cstr("Under 1k"),
        2 => tr_static_cstr("1k to 10k"),
        3 => tr_static_cstr("10k to 100k"),
        4 => tr_static_cstr("100k to 1M"),
        5 => tr_static_cstr("1M to 10M"),
        6 => tr_static_cstr("10M to 100M"),
        7 => tr_static_cstr("100M to 1G"),
        8 => tr_static_cstr("1G to 10G"),
        _ => tr_static_cstr("10G and more"),
    }
}

/// Short label of a size group (the units of the criteria: not translated)
pub fn disk_size_label(size: c_int) -> &'static CStr {
    const LABELS: [&CStr; SIZE_COUNT as usize] = [c"0", c"<1k", c"1k", c"10k", c"100k", c"1M", c"10M", c"100M", c"1G", c"10G+"];
    let i = if (size as u32) < SIZE_COUNT as u32 { size } else { SIZE_HUGE };
    LABELS[i as usize]
}

/// Short label of an age group
pub fn disk_age_label(age: c_int) -> &'static CStr {
    match age {
        // TRANSLATORS: short labels of the age groups under the bars of a chart: less than a day, a week...
        0 => tr_static_cstr("< 1 d"),
        1 => tr_static_cstr("< 1 w"),
        2 => tr_static_cstr("< 1 mo"),
        3 => tr_static_cstr("< 1 y"),
        4 => tr_static_cstr("1–3 y"),
        _ => tr_static_cstr("3 y +"),
    }
}

/// part of whole as a percentage, 0 when whole is 0
pub fn disk_percent(part: u64, whole: u64) -> f64 {
    if whole > 0 {
        100.0 * part as f64 / whole as f64
    } else {
        0.0
    }
}

/// "12.3%", "< 0.1%" for a tiny non-zero part, "0.0%" (the locale's
/// decimal mark, as printf)
pub fn disk_format_percent(part: u64, whole: u64) -> String {
    let p = disk_percent(part, whole);
    if part > 0 && p < 0.1 {
        return "< 0.1%".to_string();
    }
    String::from_utf8_lossy(&glib::printf_f(c"%.1f%%", &[p])).into_owned()
}

/// "1 file", "12340 files"
pub fn disk_format_files(n: u64) -> String {
    // TRANSLATORS: %s is a number of files
    let format = ntr("%s file", "%s files", n);
    String::from_utf8_lossy(&glib::printf_s(&format, n.to_string().as_bytes())).into_owned()
}

/// The Deep Search criteria that find the files of a size group: the
/// minimum and the maximum (None: no bound)
pub fn disk_size_criteria(group: c_int) -> (Option<String>, Option<String>) {
    let (lo, hi) = disk_size_bounds(group);
    (Some(lo.to_string()), (hi >= 0).then(|| hi.to_string()))
}

/// And of an age group, from now: times ago, None for no bound
pub fn disk_age_criteria(age: c_int) -> (Option<String>, Option<String>) {
    // The tops of the groups in days, as disk_age_of() counts them
    const DAYS: [i32; AGE_COUNT as usize - 1] = [1, 7, 30, 365, 3 * 365];
    let a = age.clamp(0, AGE_COUNT - 1) as usize;
    let after = (a < AGE_COUNT as usize - 1).then(|| format!("{}d", DAYS[a]));
    let before = (a > 0).then(|| format!("{}d", DAYS[a - 1]));
    (after, before)
}

/// disk_size_label() and disk_size_name() of a size group
pub fn disk_size_texts(size: c_int) -> (&'static CStr, &'static CStr) {
    (disk_size_label(size), disk_size_name(size))
}

/// Tooltip of a group of a histogram
pub fn disk_group_tip(name: &CStr, t: &DiskTally, all_count: u64, all_size: u64) -> Vec<u8> {
    let files = disk_format_files(t.count);
    let files_pct = disk_format_percent(t.count, all_count);
    let size = glib::format_size(t.size);
    let size_pct = disk_format_percent(t.size, all_size);
    let mut tip = name.to_bytes().to_vec();
    for (sep, s) in [(&b"\n"[..], files.as_bytes()), (b" (", files_pct.as_bytes()), (b")\n", &size[..]), (b" (", size_pct.as_bytes())] {
        tip.extend_from_slice(sep);
        tip.extend_from_slice(s);
    }
    tip.push(b')');
    tip
}

/// "2.1 GB (12340 files)"
pub fn disk_format_tally(t: &DiskTally) -> Vec<u8> {
    let size = glib::format_size(t.size);
    let count = disk_format_files(t.count);
    // TRANSLATORS: a size and a number of files: "2.1 GB (124 files)"
    glib::printf_strs(&tr("%s (%s)"), &[&size, count.as_bytes()])
}
