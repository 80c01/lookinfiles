//! git_stats: the counting, then the reading of a repository made with
//! libgit2 (no git program needed).

use crate::support::{tmp_dir, Suite};
use lookin::git::git_stats::*;
use std::ffi::{c_int, c_uint};

pub const SUITE: Suite = Suite {
    name: "git_stats",
    display: false,
    cases: &[("days", days), ("add", add), ("months_backwards", months_backwards), ("read", read)],
    ..Suite::BASE
};

/// 2026-11-16 was a Monday
const MON_2026_11_16_UTC: i64 = 1794787200;

fn add_one(s: &mut GitStats, time: i64, offset: c_int, who: &str) {
    git_stats_add(s, time, offset, who.as_bytes());
}

fn days() {
    assert_eq!(git_stats_day_of(0, 0), 0);
    assert_eq!(git_stats_day_of(86399, 0), 0);
    assert_eq!(git_stats_day_of(-1, 0), -1);
    // 23:30 UTC is the next day one hour east
    assert_eq!(git_stats_day_of(86400 - 1800, 60), 1);
    assert_eq!(git_stats_weekday(0), 3); // Thursday
    assert_eq!(git_stats_weekday(-1), 2);
    assert_eq!(git_stats_weekday(git_stats_day_of(MON_2026_11_16_UTC, 0)), 0);
}

/// Month i of the statistics
fn month(s: &GitStats, i: usize) -> c_uint {
    s.months[i]
}

fn add() {
    let mut s = git_stats_new();
    let s = &mut s;
    // Monday 09:00 UTC, by Ada; the same moment is 10:00 in UTC+1
    add_one(s, MON_2026_11_16_UTC + 9 * 3600, 0, "Ada");
    add_one(s, MON_2026_11_16_UTC + 9 * 3600, 60, "Ada");
    // Sunday 2026-09-06 23:00 UTC by Bob: Monday 01:00 two hours east
    let sunday = MON_2026_11_16_UTC - 71 * 86400 + 23 * 3600;
    add_one(s, sunday, 0, "Bob");
    add_one(s, sunday, 120, "Bob");
    add_one(s, sunday, 0, "Bob");
    {
        git_stats_finish(s);
        let st = &*s;
        assert_eq!(st.commits, 5);
        assert_eq!(st.first, sunday);
        assert_eq!(st.last, MON_2026_11_16_UTC + 9 * 3600);
        assert_eq!(st.punch[0][9], 1);
        assert_eq!(st.punch[0][10], 1);
        assert_eq!(st.punch[6][23], 2);
        assert_eq!(st.punch[0][1], 1);
        // Months: September to November 2026, October empty
        assert_eq!(st.first_month, 2026 * 12 + 8);
        assert_eq!(st.months.len(), 3);
        assert_eq!(month(s, 0), 3);
        assert_eq!(month(s, 1), 0);
        assert_eq!(month(s, 2), 2);
        let monday = git_stats_day_of(MON_2026_11_16_UTC, 0);
        assert_eq!(git_stats_on_day(s, monday), 2);
        assert_eq!(git_stats_on_day(s, monday + 1), 0);
        // Bob first: more commits
        assert_eq!(st.authors.len(), 2);
        let bob = &st.authors[0];
        assert_eq!(bob.name.to_str(), Ok("Bob"));
        assert_eq!(bob.commits, 3);
        let ada = &st.authors[1];
        assert_eq!(ada.commits, 2);
    }
}

/// A month before the first one counted grows the array at its start
fn months_backwards() {
    let mut s = git_stats_new();
    add_one(&mut s, MON_2026_11_16_UTC, 0, "a");
    add_one(&mut s, MON_2026_11_16_UTC - 365 * 86400, 0, "a"); // 2025-11
    assert_eq!(s.first_month, 2025 * 12 + 10);
    assert_eq!(s.months.len(), 13);
    assert_eq!(month(&s, 0), 1);
    assert_eq!(month(&s, 12), 1);
}

/// Commit the (empty) index on HEAD by name at time
fn commit(repo: &git2::Repository, name: &str, time: i64) {
    let tree_id = repo.index().unwrap().write_tree().unwrap();
    let tree = repo.find_tree(tree_id).unwrap();
    let sig = git2::Signature::new(name, "x@example.org", &git2::Time::new(time, 0)).unwrap();
    let parent = repo.revparse_single("HEAD").ok().map(|o| o.peel_to_commit().unwrap());
    let parents: Vec<&git2::Commit> = parent.iter().collect();
    repo.commit(Some("HEAD"), &sig, &sig, "c", &tree, &parents).unwrap();
}

fn read_stats(dir: &std::path::Path, cancel: Option<&gtk4::gio::Cancellable>) -> Option<GitStats> {
    git_stats_read(dir.to_str().unwrap().as_bytes(), cancel)
}

fn read() {
    let dir = tmp_dir("git_stats_test_XXXXXX");
    {
        let repo = git2::Repository::init(&dir).unwrap();
        let empty = read_stats(&dir, None);
        assert!(empty.is_some());
        assert_eq!(empty.unwrap().commits, 0);
        commit(&repo, "Ada", MON_2026_11_16_UTC + 3600);
        commit(&repo, "Bob", MON_2026_11_16_UTC + 7200);
        commit(&repo, "Ada", MON_2026_11_16_UTC + 10800);
        let s = read_stats(&dir, None);
        assert!(s.is_some());
        let s = s.unwrap();
        assert_eq!(s.commits, 3);
        assert_eq!(s.punch[0][1], 1);
        assert_eq!(s.punch[0][3], 1);
        assert_eq!(s.authors[0].name.to_str(), Ok("Ada"));
        let cancel = gtk4::gio::Cancellable::new();
        gtk4::prelude::CancellableExt::cancel(&cancel);
        assert!(read_stats(&dir, Some(&cancel)).is_none());
    }
    let plain = tmp_dir("git_stats_plain_XXXXXX");
    assert!(read_stats(&plain, None).is_none());
    let _ = std::fs::remove_dir_all(&plain);
    let _ = std::fs::remove_dir_all(&dir);
}
