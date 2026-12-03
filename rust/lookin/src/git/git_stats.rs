//! Statistics of the commits of a repository (src/git/git_stats.h)

use crate::glib::{self, cstr, strdup, GArray, GHashTable, GPtrArray};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

/// Commits looked at between two checks of the cancellable
const CANCEL_STEP: u32 = 256;

/// GitAuthorStats
#[repr(C)]
pub struct GitAuthorStats {
    pub name: *mut c_char,
    pub commits: c_uint,
    pub first: i64,
    pub last: i64,
}

/// GitStats
#[repr(C)]
pub struct GitStats {
    pub commits: c_uint,
    pub first: i64,
    pub last: i64,
    pub punch: [[c_uint; 24]; 7],
    pub first_month: c_int,
    pub months: *mut GArray,
    pub days: *mut GHashTable,
    pub authors: *mut GPtrArray,
    pub by_author: *mut GHashTable,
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
    fn git_lib_open(root: *const c_char) -> *mut Repo;
    fn git_repository_free(repo: *mut Repo);
    fn git_revwalk_new(out: *mut *mut Revwalk, repo: *mut Repo) -> c_int;
    fn git_revwalk_push_head(walk: *mut Revwalk) -> c_int;
    fn git_revwalk_next(out: *mut Oid, walk: *mut Revwalk) -> c_int;
    fn git_revwalk_free(walk: *mut Revwalk);
    fn git_commit_lookup(out: *mut *mut Commit, repo: *mut Repo, id: *const Oid) -> c_int;
    fn git_commit_author(commit: *const Commit) -> *const Signature;
    fn git_commit_free(commit: *mut Commit);

    fn g_cancellable_is_cancelled(cancellable: *mut c_void) -> glib::Gboolean;
    fn g_hash_table_new(hash: unsafe extern "C" fn(*const c_void) -> c_uint, equal: unsafe extern "C" fn(*const c_void, *const c_void) -> glib::Gboolean) -> *mut GHashTable;
    fn g_hash_table_unref(table: *mut GHashTable);
    fn g_direct_hash(v: *const c_void) -> c_uint;
    fn g_direct_equal(a: *const c_void, b: *const c_void) -> glib::Gboolean;
    fn g_str_equal(a: *const c_void, b: *const c_void) -> glib::Gboolean;
    fn g_array_set_size(array: *mut GArray, length: c_uint) -> *mut GArray;
    fn g_array_prepend_vals(array: *mut GArray, data: *const c_void, len: c_uint) -> *mut GArray;
    fn g_ptr_array_sort(array: *mut GPtrArray, compare: unsafe extern "C" fn(*const c_void, *const c_void) -> c_int);
    fn g_utf8_collate(a: *const c_char, b: *const c_char) -> c_int;
    fn g_utf8_make_valid(s: *const c_char, len: isize) -> *mut c_char;
}

unsafe extern "C" fn author_free(data: *mut c_void) {
    let a = data as *mut GitAuthorStats;
    glib::g_free((*a).name.cast());
    glib::g_free(a.cast());
}

#[no_mangle]
pub extern "C" fn git_stats_new() -> *mut GitStats {
    // SAFETY: a zeroed GitStats given its containers
    unsafe {
        let s = glib::g_malloc0(std::mem::size_of::<GitStats>()) as *mut GitStats;
        (*s).months = glib::g_array_new(0, 1, std::mem::size_of::<c_uint>() as u32);
        (*s).days = g_hash_table_new(g_direct_hash, g_direct_equal);
        (*s).authors = glib::g_ptr_array_new_with_free_func(Some(author_free));
        (*s).by_author = g_hash_table_new(glib::g_str_hash, g_str_equal);
        s
    }
}

/// # Safety
/// `s` is NULL or from git_stats_new() / git_stats_read().
#[no_mangle]
pub unsafe extern "C" fn git_stats_free(s: *mut GitStats) {
    if s.is_null() {
        return;
    }
    glib::g_array_unref((*s).months);
    g_hash_table_unref((*s).days);
    g_hash_table_unref((*s).by_author);
    glib::g_ptr_array_unref((*s).authors);
    glib::g_free(s.cast());
}

#[no_mangle]
pub extern "C" fn git_stats_day_of(time: i64, offset_minutes: c_int) -> c_int {
    let local = time.wrapping_add(offset_minutes as i64 * 60);
    local.div_euclid(86400) as c_int // before 1970: rounded down
}

#[no_mangle]
pub extern "C" fn git_stats_weekday(day: c_int) -> c_int {
    (day as i64 + 3).rem_euclid(7) as c_int // 1970-01-01 was a Thursday
}

/// # Safety
/// `s` is a GitStats.
#[no_mangle]
pub unsafe extern "C" fn git_stats_on_day(s: *const GitStats, day: c_int) -> c_uint {
    glib::g_hash_table_lookup((*s).days, day as isize as *const c_void) as usize as c_uint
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
unsafe fn add_month(s: &mut GitStats, month: c_int) {
    let months = s.months;
    if (*months).len == 0 {
        s.first_month = month;
        g_array_set_size(months, 1);
    } else if month < s.first_month {
        let before = vec![0 as c_uint; (s.first_month - month) as usize];
        g_array_prepend_vals(months, before.as_ptr().cast(), before.len() as c_uint);
        s.first_month = month;
    } else if (month - s.first_month) as c_uint >= (*months).len {
        g_array_set_size(months, (month - s.first_month) as c_uint + 1);
    }
    *((*months).data as *mut c_uint).add((month - s.first_month) as usize) += 1;
}

/// # Safety
/// `s` is a GitStats; `author` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn git_stats_add(s: *mut GitStats, time: i64, offset_minutes: c_int, author: *const c_char) {
    let s = &mut *s;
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
    let key = git_stats_day_of(time, offset_minutes) as isize as *mut c_void;
    let count = glib::g_hash_table_lookup(s.days, key) as usize as c_uint;
    glib::g_hash_table_insert(s.days, key, (count + 1) as usize as *mut c_void);

    let name: &[u8] = cstr(author).filter(|a| !a.is_empty()).unwrap_or(b"?");
    let cname = glib::cstring(name);
    let mut a = glib::g_hash_table_lookup(s.by_author, cname.as_ptr().cast()) as *mut GitAuthorStats;
    if a.is_null() {
        a = glib::g_malloc0(std::mem::size_of::<GitAuthorStats>()) as *mut GitAuthorStats;
        *a = GitAuthorStats { name: strdup(name), commits: 0, first: time, last: time };
        glib::g_ptr_array_add(s.authors, a.cast());
        glib::g_hash_table_insert(s.by_author, (*a).name.cast(), a.cast());
    }
    let a = &mut *a;
    a.commits += 1;
    a.first = a.first.min(time);
    a.last = a.last.max(time);
}

unsafe extern "C" fn by_commits(pa: *const c_void, pb: *const c_void) -> c_int {
    let a = &**(pa as *const *const GitAuthorStats);
    let b = &**(pb as *const *const GitAuthorStats);
    if a.commits != b.commits {
        return if a.commits > b.commits { -1 } else { 1 };
    }
    g_utf8_collate(a.name, b.name)
}

/// # Safety
/// `s` is a GitStats.
#[no_mangle]
pub unsafe extern "C" fn git_stats_finish(s: *mut GitStats) {
    g_ptr_array_sort((*s).authors, by_commits);
}

/// # Safety
/// `root` is NULL or a C string; `cancellable` NULL or a GCancellable.
#[no_mangle]
pub unsafe extern "C" fn git_stats_read(root: *const c_char, cancellable: *mut c_void) -> *mut GitStats {
    let repo = git_lib_open(root);
    if repo.is_null() {
        return null_mut();
    }
    let mut s = git_stats_new();
    let cancelled = || g_cancellable_is_cancelled(cancellable) != 0;
    let mut walk: *mut Revwalk = null_mut();
    if git_revwalk_new(&mut walk, repo) == 0 {
        let mut oid = Oid { id: [0; 20] };
        let mut seen: u32 = 0;
        if git_revwalk_push_head(walk) == 0 {
            // fails without commits
            while git_revwalk_next(&mut oid, walk) == 0 {
                seen = seen.wrapping_add(1);
                if seen % CANCEL_STEP == 0 && cancelled() {
                    git_stats_free(s);
                    s = null_mut();
                    break;
                }
                let mut c: *mut Commit = null_mut();
                if git_commit_lookup(&mut c, repo, &oid) != 0 {
                    continue;
                }
                if let Some(who) = git_commit_author(c).as_ref() {
                    let name = g_utf8_make_valid(if who.name.is_null() { c"".as_ptr() } else { who.name }, -1);
                    git_stats_add(s, who.when.time, who.when.offset, name);
                    glib::g_free(name.cast());
                }
                git_commit_free(c);
            }
        }
        git_revwalk_free(walk);
    }
    git_repository_free(repo);
    if !s.is_null() && cancelled() {
        git_stats_free(s);
        s = null_mut();
    }
    if !s.is_null() {
        git_stats_finish(s);
    }
    s
}
