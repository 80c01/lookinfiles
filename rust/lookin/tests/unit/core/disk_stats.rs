//! disk_stats: age and size groups, kinds, formats, Deep Search criteria.
//! (The /disk_stats cases of the old tests/test_disk_scan.c; its
//! /disk_scan cases are the suite core/disk_scan.rs.)

use crate::support::{cstr, tmp_dir, Suite};
use lookin::core::disk_scan::*;
use lookin::core::disk_stats::*;
use std::ffi::c_int;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "disk_stats",
    display: false,
    cases: &[("ages", ages), ("size_groups", size_groups), ("kinds", kinds), ("format", format), ("criteria", criteria)],
    ..Suite::BASE
};

// Constants of core/disk_scan.rs and core/disk_stats.rs
const DISK_AGE_DAY: c_int = 0;
const DISK_AGE_WEEK: c_int = 1;
const DISK_AGE_MONTH: c_int = 2;
const DISK_AGE_YEAR: c_int = 3;
const DISK_AGE_3_YEARS: c_int = 4;
const DISK_AGE_OLDER: c_int = 5;
const DISK_AGE_COUNT: c_int = 6;
const DISK_SIZE_EMPTY: c_int = 0;
const DISK_SIZE_TINY: c_int = 1;
const DISK_SIZE_1K: c_int = 2;
const DISK_SIZE_10K: c_int = 3;
const DISK_SIZE_100K: c_int = 4;
const DISK_SIZE_1M: c_int = 5;
const DISK_SIZE_10M: c_int = 6;
const DISK_SIZE_100M: c_int = 7;
const DISK_SIZE_1G: c_int = 8;
const DISK_SIZE_HUGE: c_int = 9;
use lookin::core::disk_scan::DISK_SIZE_COUNT;
const DISK_KIND_DOCUMENTS: usize = 0;
const DISK_KIND_IMAGES: usize = 1;
const DISK_KIND_VIDEOS: usize = 2;
const DISK_KIND_ARCHIVES: usize = 4;
const DISK_KIND_CODE: usize = 5;
const DISK_KIND_OTHER: usize = 7;
const DISK_KIND_COUNT: usize = 8;

fn ages() {
    let day: i64 = 24 * 3600;
    let now: i64 = 1800000000;
    assert_eq!(disk_age_of(now, now), DISK_AGE_DAY);
    assert_eq!(disk_age_of(now + 50, now), DISK_AGE_DAY); // in the future
    assert_eq!(disk_age_of(now - 2 * day, now), DISK_AGE_WEEK);
    assert_eq!(disk_age_of(now - 10 * day, now), DISK_AGE_MONTH);
    assert_eq!(disk_age_of(now - 100 * day, now), DISK_AGE_YEAR);
    assert_eq!(disk_age_of(now - 400 * day, now), DISK_AGE_3_YEARS);
    assert_eq!(disk_age_of(now - 2000 * day, now), DISK_AGE_OLDER);
    assert_eq!(disk_age_of(0, now), DISK_AGE_OLDER);
    for a in 0..DISK_AGE_COUNT {
        assert!(!disk_age_name(a).is_empty());
        assert!(!disk_age_label(a).is_empty());
    }
}

fn bounds(g: c_int) -> (i64, i64) {
    disk_size_bounds(g)
}

fn size_groups() {
    assert_eq!(disk_size_of(0), DISK_SIZE_EMPTY);
    assert_eq!(disk_size_of(1), DISK_SIZE_TINY);
    assert_eq!(disk_size_of(1023), DISK_SIZE_TINY);
    assert_eq!(disk_size_of(1024), DISK_SIZE_1K);
    assert_eq!(disk_size_of(10 * 1024 - 1), DISK_SIZE_1K);
    assert_eq!(disk_size_of(10 * 1024), DISK_SIZE_10K);
    assert_eq!(disk_size_of(100 * 1024), DISK_SIZE_100K);
    assert_eq!(disk_size_of(1024 * 1024 - 1), DISK_SIZE_100K);
    assert_eq!(disk_size_of(1024 * 1024), DISK_SIZE_1M);
    assert_eq!(disk_size_of(50u64 << 20), DISK_SIZE_10M);
    assert_eq!(disk_size_of(500u64 << 20), DISK_SIZE_100M);
    assert_eq!(disk_size_of(1u64 << 30), DISK_SIZE_1G);
    assert_eq!(disk_size_of((10u64 << 30) - 1), DISK_SIZE_1G);
    assert_eq!(disk_size_of(10u64 << 30), DISK_SIZE_HUGE);
    assert_eq!(disk_size_of(u64::MAX), DISK_SIZE_HUGE);
    for g in 0..(DISK_SIZE_COUNT as c_int) {
        assert!(!disk_size_name(g).is_empty());
        assert!(!disk_size_label(g).is_empty());
    }
    assert_eq!(disk_size_label(DISK_SIZE_1M), c"1M");
    assert_eq!(bounds(DISK_SIZE_EMPTY), (0, 0));
    assert_eq!(bounds(DISK_SIZE_TINY), (1, 1023));
    assert_eq!(bounds(DISK_SIZE_10K), (10 * 1024, 100 * 1024 - 1));
    assert_eq!(bounds(DISK_SIZE_HUGE), ((10u64 << 30) as i64, -1));
    // Every size falls in the group whose bounds hold it
    for g in DISK_SIZE_EMPTY..DISK_SIZE_HUGE {
        let (lo, hi) = bounds(g);
        assert_eq!(disk_size_of(lo as u64), g);
        assert_eq!(disk_size_of(hi as u64), g);
    }
}

fn kind_of(ext: &str) -> usize {
    disk_kind_of_extension(ext.as_bytes()) as usize
}

/// The tree of the disk_scan suite: a.txt 100, b.log 10, docs/ (r.md 1000,
/// deep/x/y.png 5000), empty/; removed with it
struct Tree(PathBuf);

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn put(dir: &Path, rel: &str, size: usize) {
    let full = dir.join(rel);
    std::fs::create_dir_all(full.parent().unwrap()).unwrap();
    std::fs::write(&full, vec![b'x'; size]).unwrap();
}

fn make_tree() -> Tree {
    let dir = tmp_dir("disk-scan-XXXXXX");
    put(&dir, "a.txt", 100);
    put(&dir, "b.log", 10);
    put(&dir, "docs/r.md", 1000);
    put(&dir, "docs/deep/x/y.png", 5000);
    std::fs::create_dir_all(dir.join("empty")).unwrap();
    Tree(dir)
}

fn kinds() {
    assert_eq!(kind_of("png"), DISK_KIND_IMAGES);
    assert_eq!(kind_of("mp4"), DISK_KIND_VIDEOS);
    assert_eq!(kind_of("pdf"), DISK_KIND_DOCUMENTS);
    assert_eq!(kind_of("zip"), DISK_KIND_ARCHIVES);
    assert_eq!(kind_of("c"), DISK_KIND_CODE);
    assert_eq!(kind_of(""), DISK_KIND_OTHER);

    let t = make_tree();
    let d = cstr(t.0.to_str().unwrap());
    // SAFETY: a scan of ours, freed at the end; its statistics; the array unreffed
    unsafe {
        let scan = disk_scan_new(d.as_ptr(), 1);
        disk_scan_run(scan, null_mut());
        let kinds: [DiskTally; DISK_KIND_COUNT] = disk_stats_kinds(&*disk_scan_stats(scan));
        assert_eq!(kinds[DISK_KIND_IMAGES].size, 5000);
        assert_eq!(kinds[DISK_KIND_DOCUMENTS].size, 1000);
        assert_eq!(kinds[DISK_KIND_CODE].size, 110); // .txt, .log
        let ext = disk_stats_top_extensions(&*disk_scan_stats(scan), 2);
        assert_eq!(ext.len(), 2);
        assert_eq!(ext[0].0, b"png");
        assert_eq!(ext[1].0, b"md");
        disk_scan_free(scan);
    }
}

fn format() {
    assert_eq!(disk_format_percent(1, 4), "25.0%");
    assert_eq!(disk_format_percent(1, 100000), "< 0.1%");
    assert_eq!(disk_format_percent(0, 0), "0.0%");
    assert_eq!(disk_format_files(1), "1 file");
    assert_eq!(disk_format_percent(1, 1000), "0.1%"); // exactly 0.1%: not "< 0.1%"
    assert_eq!(disk_format_files(0), "0 files");
    let t = DiskTally { size: 2000, count: 3 };
    assert_eq!(String::from_utf8(disk_format_tally(&t)).unwrap(), "2.0\u{a0}kB (3 files)");
    let g = String::from_utf8(disk_group_tip(c"1k to 10k", &t, 12, 8000)).unwrap();
    assert_eq!(g, "1k to 10k\n3 files (25.0%)\n2.0\u{a0}kB (25.0%)");
}

/// The Deep Search criteria of a group find its files
fn criteria() {
    let pair = |f: fn(c_int) -> (Option<String>, Option<String>), g: c_int| f(g);
    assert_eq!(pair(disk_size_criteria, DISK_SIZE_EMPTY), (Some("0".into()), Some("0".into())));
    assert_eq!(pair(disk_size_criteria, DISK_SIZE_1K), (Some("1024".into()), Some("10239".into())));
    assert_eq!(pair(disk_size_criteria, DISK_SIZE_HUGE), (Some("10737418240".into()), None));
    assert_eq!(pair(disk_age_criteria, DISK_AGE_DAY), (Some("1d".into()), None));
    assert_eq!(pair(disk_age_criteria, DISK_AGE_MONTH), (Some("30d".into()), Some("7d".into())));
    assert_eq!(pair(disk_age_criteria, DISK_AGE_OLDER), (None, Some("1095d".into())));
}
