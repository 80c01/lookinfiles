//! Statistics of the commits of a repository (git/git_stats.rs)

use crate::git::git_lib::git_lib_open;
use crate::glib;
use gtk4::gio;
use gtk4::prelude::CancellableExt;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;

/// Commits looked at between two checks of the cancellable
const CANCEL_STEP: u32 = 256;

/// The commits of an author
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitAuthorStats {
    /// Valid UTF-8, "?" for none
    pub name: CString,
    pub commits: c_uint,
    /// Unix times of the first and the last commit
    pub first: i64,
    pub last: i64,
}

/// The commits of a repository, counted in several ways
#[derive(Clone, Debug)]
pub struct GitStats {
    pub commits: c_uint,
    /// Unix times of the first and the last commit
    pub first: i64,
    pub last: i64,
    /// Commits by day of the week (0: Monday) and hour, local times
    pub punch: [[c_uint; 24]; 7],
    /// The month of months[0] (year * 12 + month - 1)
    pub first_month: c_int,
    /// Commits by month, from first_month on
    pub months: Vec<c_uint>,
    /// Commits by day (git_stats_day_of())
    pub days: HashMap<c_int, c_uint>,
    /// Most commits first after git_stats_finish()
    pub authors: Vec<GitAuthorStats>,
    /// Index in authors by name
    by_author: HashMap<Vec<u8>, usize>,
}

impl Default for GitStats {
    fn default() -> Self {
        GitStats {
            commits: 0,
            first: 0,
            last: 0,
            punch: [[0; 24]; 7],
            first_month: 0,
            months: Vec::new(),
            days: HashMap::new(),
            authors: Vec::new(),
            by_author: HashMap::new(),
        }
    }
}

// libgit2 (git2.h)
type Repo = c_void;
type Revwalk = c_void;
type Commit = c_void;

#[repr(C)]
struct Oid {
    id: [u8; 20],
}

#[repr(C)]
struct GitTime {
    time: i64,
    offset: c_int,
    sign: c_char,
}

#[repr(C)]
struct Signature {
    name: *mut c_char,
    email: *mut c_char,
    when: GitTime,
}

extern "C" {
    fn git_revwalk_new(out: *mut *mut Revwalk, repo: *mut Repo) -> c_int;
    fn git_revwalk_push_head(walk: *mut Revwalk) -> c_int;
    fn git_revwalk_next(out: *mut Oid, walk: *mut Revwalk) -> c_int;
    fn git_revwalk_free(walk: *mut Revwalk);
    fn git_commit_lookup(out: *mut *mut Commit, repo: *mut Repo, id: *const Oid) -> c_int;
    fn git_commit_author(commit: *const Commit) -> *const Signature;
    fn git_commit_free(commit: *mut Commit);

    fn g_utf8_collate(a: *const c_char, b: *const c_char) -> c_int;
}

/// New empty statistics
pub fn git_stats_new() -> GitStats {
    GitStats::default()
}

/// The day of a time at offset_minutes from UTC: days since 1970-01-01
pub fn git_stats_day_of(time: i64, offset_minutes: c_int) -> c_int {
    let local = time.wrapping_add(offset_minutes as i64 * 60);
    local.div_euclid(86400) as c_int // before 1970: rounded down
}

/// The day of the week of a day: 0 for Monday
pub fn git_stats_weekday(day: c_int) -> c_int {
    (day as i64 + 3).rem_euclid(7) as c_int // 1970-01-01 was a Thursday
}

/// The commits of a day (git_stats_day_of())
pub fn git_stats_on_day(s: &GitStats, day: c_int) -> c_uint {
    s.days.get(&day).copied().unwrap_or(0)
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

/// Count one commit in month (year * 12 + month - 1), growing the months
/// array on either side
fn add_month(s: &mut GitStats, month: c_int) {
    let months = &mut s.months;
    if months.is_empty() {
        s.first_month = month;
        months.resize(1, 0);
    } else if month < s.first_month {
        let before = (s.first_month - month) as usize;
        months.splice(0..0, std::iter::repeat_n(0, before));
        s.first_month = month;
    } else if (month - s.first_month) as usize >= months.len() {
        months.resize((month - s.first_month) as usize + 1, 0);
    }
    months[(month - s.first_month) as usize] += 1;
}

/// Count a commit made at time, offset_minutes from UTC, by author ("": an
/// unknown one); a time past the years 1 to 9999 is left out
pub fn git_stats_add(s: &mut GitStats, time: i64, offset_minutes: c_int, author: &[u8]) {
    let Some(local) = time.checked_add(offset_minutes as i64 * 60).filter(|t| (MIN_TIME..=MAX_TIME).contains(t)) else { return };
    let day = local.div_euclid(86400);
    let weekday = (day + 3).rem_euclid(7) as usize; // 0: Monday
    let hour = (local.rem_euclid(86400) / 3600) as usize;
    let (year, month) = civil_from_days(day);
    let month = (year * 12 + month - 1) as c_int;

    s.commits += 1;
    if s.commits == 1 || time < s.first {
        s.first = time;
    }
    if s.commits == 1 || time > s.last {
        s.last = time;
    }
    s.punch[weekday][hour] += 1;
    add_month(s, month);
    let count = s.days.entry(git_stats_day_of(time, offset_minutes)).or_insert(0);
    *count = count.wrapping_add(1);

    let author = glib::until_nul(author);
    let name: &[u8] = if author.is_empty() { b"?" } else { author };
    let i = match s.by_author.get(name) {
        Some(&i) => i,
        None => {
            s.authors.push(GitAuthorStats { name: glib::cstring(name), commits: 0, first: time, last: time });
            s.by_author.insert(name.to_vec(), s.authors.len() - 1);
            s.authors.len() - 1
        }
    };
    let a = &mut s.authors[i];
    a.commits += 1;
    a.first = a.first.min(time);
    a.last = a.last.max(time);
}

/// g_utf8_collate() of two names
fn collate(a: &CStr, b: &CStr) -> std::cmp::Ordering {
    // SAFETY: C strings
    unsafe { g_utf8_collate(a.as_ptr(), b.as_ptr()) }.cmp(&0)
}

/// Most commits first, then by name
fn by_commits(a: &GitAuthorStats, b: &GitAuthorStats) -> std::cmp::Ordering {
    b.commits.cmp(&a.commits).then_with(|| collate(&a.name, &b.name))
}

/// The authors sorted, most commits first (after the last git_stats_add())
pub fn git_stats_finish(s: &mut GitStats) {
    s.authors.sort_by(by_commits);
    s.by_author = s.authors.iter().enumerate().map(|(i, a)| (a.name.to_bytes().to_vec(), i)).collect();
}

/// The statistics of the commits of HEAD in the work tree at root; None if
/// root is no work tree or when cancelled
pub fn git_stats_read(root: &[u8], cancellable: Option<&gio::Cancellable>) -> Option<GitStats> {
    let repo = git_lib_open(root)?;
    let cancelled = || cancellable.is_some_and(|c| c.is_cancelled());
    let mut s = git_stats_new();
    // SAFETY: the repository opened, kept until the end
    let complete = unsafe { walk(repo.as_raw(), &mut s, &cancelled) };
    drop(repo);
    if !complete || cancelled() {
        return None;
    }
    git_stats_finish(&mut s);
    Some(s)
}

/// Count the commits of HEAD in repo; false when cancelled
unsafe fn walk(repo: *mut Repo, s: &mut GitStats, cancelled: &dyn Fn() -> bool) -> bool {
    let mut walk: *mut Revwalk = null_mut();
    if git_revwalk_new(&mut walk, repo) != 0 {
        return true;
    }
    let mut complete = true;
    let mut oid = Oid { id: [0; 20] };
    let mut seen: u32 = 0;
    if git_revwalk_push_head(walk) == 0 {
        // fails without commits
        while git_revwalk_next(&mut oid, walk) == 0 {
            seen = seen.wrapping_add(1);
            if seen % CANCEL_STEP == 0 && cancelled() {
                complete = false;
                break;
            }
            let mut c: *mut Commit = null_mut();
            if git_commit_lookup(&mut c, repo, &oid) != 0 {
                continue;
            }
            if let Some(who) = git_commit_author(c).as_ref() {
                let name = glib::make_valid(glib::cstr(who.name).unwrap_or_default());
                git_stats_add(s, who.when.time, who.when.offset, &name);
            }
            git_commit_free(c);
        }
    }
    git_revwalk_free(walk);
    complete
}
