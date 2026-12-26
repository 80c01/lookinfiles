//! Statistics of the commits of a repository (git/git_stats.rs)

#![forbid(unsafe_code)]

use crate::git::git_lib::git_lib_repo;
use crate::glib;
use gtk4::gio;
use gtk4::prelude::CancellableExt;
use std::collections::HashMap;

/// Commits looked at between two checks of the cancellable
const CANCEL_STEP: u32 = 256;

/// The commits of an author
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitAuthorStats {
    /// Valid UTF-8, "?" for none
    pub name: String,
    pub commits: u32,
    /// Unix times of the first and the last commit
    pub first: i64,
    pub last: i64,
}

/// The commits of a repository, counted in several ways
#[derive(Clone, Debug, Default)]
pub struct GitStats {
    pub commits: u32,
    /// Unix times of the first and the last commit
    pub first: i64,
    pub last: i64,
    /// Commits by day of the week (0: Monday) and hour, local times
    pub punch: [[u32; 24]; 7],
    /// The month of months[0] (year * 12 + month - 1)
    pub first_month: i32,
    /// Commits by month, from first_month on
    pub months: Vec<u32>,
    /// Commits by day (git_stats_day_of())
    pub days: HashMap<i32, u32>,
    /// Most commits first after GitStats::finish()
    pub authors: Vec<GitAuthorStats>,
    /// Index in authors by name
    by_author: HashMap<Vec<u8>, usize>,
}

/// New empty statistics
pub fn git_stats_new() -> GitStats {
    GitStats::default()
}

/// The day of a time at offset_minutes from UTC: days since 1970-01-01
pub fn git_stats_day_of(time: i64, offset_minutes: i32) -> i32 {
    let local = time.wrapping_add(offset_minutes as i64 * 60);
    local.div_euclid(86400) as i32 // before 1970: rounded down
}

/// The day of the week of a day: 0 for Monday
pub fn git_stats_weekday(day: i32) -> i32 {
    (day as i64 + 3).rem_euclid(7) as i32 // 1970-01-01 was a Thursday
}

impl GitStats {
    /// The commits of a day (git_stats_day_of())
    pub fn on_day(&self, day: i32) -> u32 {
        self.days.get(&day).copied().unwrap_or(0)
    }
}

/// Year, month (1..12) of a day number (proleptic Gregorian calendar)
fn civil_from_days(z: i64) -> (i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (month <= 2) as i64, month)
}

/// The times g_date_time_new_from_unix_utc() takes: years 1 to 9999
const MIN_TIME: i64 = -62135596800;
const MAX_TIME: i64 = 253402300799;

impl GitStats {
    /// Count one commit in month (year * 12 + month - 1), growing the months
    /// array on either side
    fn add_month(&mut self, month: i32) {
        let months = &mut self.months;
        if months.is_empty() {
            self.first_month = month;
            months.resize(1, 0);
        } else if month < self.first_month {
            let before = (self.first_month - month) as usize;
            months.splice(0..0, std::iter::repeat_n(0, before));
            self.first_month = month;
        } else if (month - self.first_month) as usize >= months.len() {
            months.resize((month - self.first_month) as usize + 1, 0);
        }
        months[(month - self.first_month) as usize] += 1;
    }

    /// Count a commit made at time, offset_minutes from UTC, by author ("": an
    /// unknown one); a time past the years 1 to 9999 is left out
    pub fn add(&mut self, time: i64, offset_minutes: i32, author: &[u8]) {
        let Some(local) = time.checked_add(offset_minutes as i64 * 60).filter(|t| (MIN_TIME..=MAX_TIME).contains(t))
        else {
            return;
        };
        let day = local.div_euclid(86400);
        let weekday = (day + 3).rem_euclid(7) as usize; // 0: Monday
        let hour = (local.rem_euclid(86400) / 3600) as usize;
        let (year, month) = civil_from_days(day);
        let month = (year * 12 + month - 1) as i32;

        self.commits += 1;
        if self.commits == 1 || time < self.first {
            self.first = time;
        }
        if self.commits == 1 || time > self.last {
            self.last = time;
        }
        self.punch[weekday][hour] += 1;
        self.add_month(month);
        let count = self.days.entry(git_stats_day_of(time, offset_minutes)).or_insert(0);
        *count = count.wrapping_add(1);

        let author = glib::until_nul(author);
        let name: &[u8] = if author.is_empty() { b"?" } else { author };
        let i = match self.by_author.get(name) {
            Some(&i) => i,
            None => {
                self.authors.push(GitAuthorStats { name: glib::lossy(name), commits: 0, first: time, last: time });
                self.by_author.insert(name.to_vec(), self.authors.len() - 1);
                self.authors.len() - 1
            }
        };
        let a = &mut self.authors[i];
        a.commits += 1;
        a.first = a.first.min(time);
        a.last = a.last.max(time);
    }
}

/// g_utf8_collate() of two names
fn collate(a: &str, b: &str) -> std::cmp::Ordering {
    glib::utf8_collate(a.as_bytes(), b.as_bytes()).cmp(&0)
}

impl GitAuthorStats {
    /// Most commits first, then by name
    fn by_commits(&self, b: &GitAuthorStats) -> std::cmp::Ordering {
        b.commits.cmp(&self.commits).then_with(|| collate(&self.name, &b.name))
    }
}

impl GitStats {
    /// The authors sorted, most commits first (after the last GitStats::add())
    pub fn finish(&mut self) {
        self.authors.sort_by(GitAuthorStats::by_commits);
        self.by_author = self.authors.iter().enumerate().map(|(i, a)| (a.name.as_bytes().to_vec(), i)).collect();
    }
}

/// The statistics of the commits of HEAD in the work tree at root; None if
/// root is no work tree or when cancelled
pub fn git_stats_read(root: &[u8], cancellable: Option<&gio::Cancellable>) -> Option<GitStats> {
    let repo = git_lib_repo(root)?;
    let cancelled = || cancellable.is_some_and(|c| c.is_cancelled());
    let mut s = git_stats_new();
    let complete = walk(&repo, &mut s, &cancelled);
    drop(repo);
    if !complete || cancelled() {
        return None;
    }
    s.finish();
    Some(s)
}

/// Count the commits of HEAD in repo; false when cancelled
fn walk(repo: &git2::Repository, s: &mut GitStats, cancelled: &dyn Fn() -> bool) -> bool {
    let Ok(mut walk) = repo.revwalk() else { return true };
    let mut complete = true;
    let mut seen: u32 = 0;
    if walk.push_head().is_ok() {
        // fails without commits
        for oid in walk.by_ref() {
            let Ok(oid) = oid else { break };
            seen = seen.wrapping_add(1);
            if seen % CANCEL_STEP == 0 && cancelled() {
                complete = false;
                break;
            }
            let Ok(c) = repo.find_commit(oid) else { continue };
            let who = c.author();
            let name = glib::make_valid(who.name_bytes());
            s.add(who.when().seconds(), who.when().offset_minutes(), &name);
        }
    }
    complete
}
