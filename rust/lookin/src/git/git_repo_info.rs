//! What a repository is set up with, read through libgit2
//! (src/git/git_repo_info.h)

use crate::gettext::ctr_static;
use crate::glib::{self, cstr, strdup, Gboolean, GPtrArray};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

const MASK: &[u8] = "•••".as_bytes();
/// A user name in a URL this long is taken for a token
const TOKEN_MIN_LEN: usize = 20;

// GitConfigLevel
const LEVEL_SYSTEM: c_int = 0;
const LEVEL_GLOBAL: c_int = 1;
const LEVEL_REPOSITORY: c_int = 2;
const LEVEL_WORKTREE: c_int = 3;
const LEVEL_OTHER: c_int = 4;

// git_config_level_t
const GIT_LEVEL_SYSTEM: c_int = 2;
const GIT_LEVEL_GLOBAL: c_int = 4;
const GIT_LEVEL_LOCAL: c_int = 5;
// git_branch_t
const GIT_BRANCH_LOCAL: c_int = 1;

type Repo = c_void;
type Reference = c_void;

/// GitConfigItem
#[repr(C)]
pub struct GitConfigItem {
    pub key: *mut c_char,
    pub value: *mut c_char,
    pub level: c_int,
    pub overridden: Gboolean,
}

/// GitRemoteInfo
#[repr(C)]
pub struct GitRemoteInfo {
    pub name: *mut c_char,
    pub url: *mut c_char,
    pub push_url: *mut c_char,
}

/// GitBranchState
#[repr(C)]
pub struct GitBranchState {
    pub name: *mut c_char,
    pub is_head: Gboolean,
    pub upstream: *mut c_char,
    pub gone: Gboolean,
    pub ahead: c_uint,
    pub behind: c_uint,
}

/// GitRepoInfo
#[repr(C)]
pub struct GitRepoInfo {
    pub user_name: *mut c_char,
    pub user_name_level: c_int,
    pub user_email: *mut c_char,
    pub user_email_level: c_int,
    pub signs: Gboolean,
    pub signing_key: *mut c_char,
    pub remotes: *mut GPtrArray,
    pub branches: *mut GPtrArray,
    pub config: *mut GPtrArray,
    pub repo_config: *mut c_char,
    pub global_config: *mut c_char,
}

/// git_buf
#[repr(C)]
struct GitBuf {
    ptr: *mut c_char,
    reserved: usize,
    size: usize,
}

/// git_strarray
#[repr(C)]
struct GitStrarray {
    strings: *mut *mut c_char,
    count: usize,
}

/// git_config_entry of libgit2 1.8 and later
#[repr(C)]
struct ConfigEntryNew {
    name: *const c_char,
    value: *const c_char,
    backend_type: *const c_char,
    origin_path: *const c_char,
    include_depth: c_uint,
    level: c_int,
}

/// git_config_entry before libgit2 1.8
#[repr(C)]
struct ConfigEntryOld {
    name: *const c_char,
    value: *const c_char,
    include_depth: c_uint,
    level: c_int,
}

/// git_oid, large enough for any build (SHA-256 included)
#[repr(C, align(8))]
struct Oid([u8; 64]);

extern "C" {
    fn git_lib_open(root: *const c_char) -> *mut Repo;
    fn git_repository_free(repo: *mut Repo);
    fn git_repository_path(repo: *mut Repo) -> *const c_char;
    fn git_repository_config_snapshot(out: *mut *mut c_void, repo: *mut Repo) -> c_int;
    fn git_libgit2_version(major: *mut c_int, minor: *mut c_int, rev: *mut c_int) -> c_int;
    fn git_config_free(cfg: *mut c_void);
    fn git_config_get_entry(out: *mut *mut c_void, cfg: *const c_void, name: *const c_char) -> c_int;
    fn git_config_entry_free(entry: *mut c_void);
    fn git_config_get_bool(out: *mut c_int, cfg: *const c_void, name: *const c_char) -> c_int;
    fn git_config_iterator_new(out: *mut *mut c_void, cfg: *const c_void) -> c_int;
    fn git_config_next(entry: *mut *mut c_void, iter: *mut c_void) -> c_int;
    fn git_config_iterator_free(iter: *mut c_void);
    fn git_config_find_global(out: *mut GitBuf) -> c_int;
    fn git_config_find_xdg(out: *mut GitBuf) -> c_int;
    fn git_buf_dispose(buf: *mut GitBuf);
    fn git_remote_list(out: *mut GitStrarray, repo: *mut Repo) -> c_int;
    fn git_remote_lookup(out: *mut *mut c_void, repo: *mut Repo, name: *const c_char) -> c_int;
    fn git_remote_url(remote: *const c_void) -> *const c_char;
    fn git_remote_pushurl(remote: *const c_void) -> *const c_char;
    fn git_remote_free(remote: *mut c_void);
    fn git_strarray_dispose(array: *mut GitStrarray);
    fn git_branch_iterator_new(out: *mut *mut c_void, repo: *mut Repo, flags: c_int) -> c_int;
    fn git_branch_next(out: *mut *mut Reference, out_type: *mut c_int, iter: *mut c_void) -> c_int;
    fn git_branch_iterator_free(iter: *mut c_void);
    fn git_branch_name(out: *mut *const c_char, r: *const Reference) -> c_int;
    fn git_branch_is_head(r: *const Reference) -> c_int;
    fn git_branch_upstream_name(out: *mut GitBuf, repo: *mut Repo, refname: *const c_char) -> c_int;
    fn git_reference_name(r: *const Reference) -> *const c_char;
    fn git_reference_lookup(out: *mut *mut Reference, repo: *mut Repo, name: *const c_char) -> c_int;
    fn git_reference_name_to_id(out: *mut Oid, repo: *mut Repo, name: *const c_char) -> c_int;
    fn git_reference_free(r: *mut Reference);
    fn git_graph_ahead_behind(ahead: *mut usize, behind: *mut usize, repo: *mut Repo, local: *const Oid, upstream: *const Oid) -> c_int;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
}

/// Whether libgit2 is 1.8 or later: the layout of git_config_entry and
/// the place of GIT_CONFIG_LEVEL_APP (a worktree level came before it)
fn libgit2_1_8() -> bool {
    use std::sync::OnceLock;
    static NEW: OnceLock<bool> = OnceLock::new();
    *NEW.get_or_init(|| {
        let (mut major, mut minor, mut rev) = (0, 0, 0);
        // SAFETY: three int locations
        unsafe { git_libgit2_version(&mut major, &mut minor, &mut rev) };
        (major, minor) >= (1, 8)
    })
}

/// Name, value and level of a git_config_entry
unsafe fn entry_fields(e: *const c_void) -> (*const c_char, *const c_char, c_int) {
    if libgit2_1_8() {
        let e = &*(e as *const ConfigEntryNew);
        (e.name, e.value, e.level)
    } else {
        let e = &*(e as *const ConfigEntryOld);
        (e.name, e.value, e.level)
    }
}

#[no_mangle]
pub extern "C" fn git_config_level_title(level: c_int) -> *const c_char {
    match level {
        // TRANSLATORS: where a Git setting comes from
        LEVEL_SYSTEM => ctr_static("git config level", "System"),
        LEVEL_GLOBAL => ctr_static("git config level", "Global"),
        LEVEL_REPOSITORY => ctr_static("git config level", "Repository"),
        LEVEL_WORKTREE => ctr_static("git config level", "Worktree"),
        _ => ctr_static("git config level", "Other"),
    }
}

/// libgit2's level as ours
fn level_of(level: c_int) -> c_int {
    let app = if libgit2_1_8() { 7 } else { 6 };
    if level == app {
        LEVEL_OTHER
    } else if level <= GIT_LEVEL_SYSTEM {
        LEVEL_SYSTEM
    } else if level <= GIT_LEVEL_GLOBAL {
        LEVEL_GLOBAL
    } else if level == GIT_LEVEL_LOCAL {
        LEVEL_REPOSITORY
    } else {
        LEVEL_WORKTREE
    }
}

fn mask_url(url: &[u8]) -> Vec<u8> {
    let Some(scheme_end) = url.windows(3).position(|w| w == b"://") else { return url.to_vec() };
    let auth = scheme_end + 3;
    let auth_len = url[auth..].iter().position(|c| b"/?#".contains(c)).unwrap_or(url.len() - auth);
    let Some(at) = url[auth..auth + auth_len].iter().rposition(|&c| c == b'@').map(|i| auth + i) else { return url.to_vec() };
    let mut out = url[..auth].to_vec();
    if let Some(colon) = url[auth..at].iter().position(|&c| c == b':').map(|i| auth + i) {
        out.extend_from_slice(&url[auth..colon]);
        out.push(b':');
        out.extend_from_slice(MASK);
    } else if at - auth >= TOKEN_MIN_LEN {
        out.extend_from_slice(MASK);
    } else {
        out.extend_from_slice(&url[auth..at]);
    }
    out.extend_from_slice(&url[at..]);
    out
}

/// # Safety
/// `url` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn git_mask_url(url: *const c_char) -> *mut c_char {
    strdup(&mask_url(cstr(url).unwrap_or_default()))
}

fn key_secret(key: &[u8]) -> bool {
    let lower = key.to_ascii_lowercase();
    [&b"password"[..], b"passwd", b"token", b"secret", b"extraheader"].iter().any(|w| lower.windows(w.len()).any(|x| x == *w))
}

/// # Safety
/// `key` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn git_config_key_secret(key: *const c_char) -> Gboolean {
    cstr(key).is_some_and(key_secret) as Gboolean
}

unsafe extern "C" fn config_item_free(data: *mut c_void) {
    let it = &*(data as *mut GitConfigItem);
    glib::g_free(it.key.cast());
    glib::g_free(it.value.cast());
    glib::g_free(data);
}

unsafe extern "C" fn remote_free(data: *mut c_void) {
    let r = &*(data as *mut GitRemoteInfo);
    for p in [r.name, r.url, r.push_url] {
        glib::g_free(p.cast());
    }
    glib::g_free(data);
}

unsafe extern "C" fn branch_free(data: *mut c_void) {
    let b = &*(data as *mut GitBranchState);
    glib::g_free(b.name.cast());
    glib::g_free(b.upstream.cast());
    glib::g_free(data);
}

/// # Safety
/// `info` is NULL or a GitRepoInfo.
#[no_mangle]
pub unsafe extern "C" fn git_repo_info_free(info: *mut GitRepoInfo) {
    let Some(i) = info.as_ref() else { return };
    for p in [i.user_name, i.user_email, i.signing_key, i.repo_config, i.global_config] {
        glib::g_free(p.cast());
    }
    for a in [i.remotes, i.branches, i.config] {
        glib::g_ptr_array_unref(a);
    }
    glib::g_free(info.cast());
}

/// g_utf8_make_valid() as a g_malloc'd string
unsafe fn valid(s: *const c_char) -> *mut c_char {
    strdup(&glib::make_valid(cstr(s).unwrap_or_default()))
}

/// The value shown for key: hidden when secret, URLs masked
unsafe fn shown_value(key: *const c_char, value: *const c_char) -> *mut c_char {
    if cstr(key).is_some_and(key_secret) {
        return strdup(MASK);
    }
    strdup(&mask_url(&glib::make_valid(cstr(value).unwrap_or_default())))
}

/// An effective setting and its level; NULL when not set
unsafe fn effective(cfg: *mut c_void, key: &std::ffi::CStr, level: Option<&mut c_int>) -> *mut c_char {
    let mut entry: *mut c_void = null_mut();
    if git_config_get_entry(&mut entry, cfg, key.as_ptr()) != 0 || entry.is_null() {
        return null_mut();
    }
    let (_, value, l) = entry_fields(entry);
    let shown = shown_value(key.as_ptr(), value);
    if let Some(level) = level {
        *level = level_of(l);
    }
    git_config_entry_free(entry);
    shown
}

unsafe fn new<T>() -> *mut T {
    glib::g_malloc0(std::mem::size_of::<T>()).cast()
}

/// The items of a GPtrArray as a mutable slice
unsafe fn items_mut<'a, T>(a: *mut GPtrArray) -> &'a mut [*mut T] {
    match a.as_ref() {
        Some(a) if a.len > 0 => std::slice::from_raw_parts_mut(a.pdata.cast(), a.len as usize),
        _ => &mut [],
    }
}

/// Every entry with its level; an entry is overridden when the same key is
/// set at a closer level (several values at one level: a list, all kept)
unsafe fn read_config(cfg: *mut c_void) -> *mut GPtrArray {
    let items = glib::g_ptr_array_new_with_free_func(Some(config_item_free));
    let mut it: *mut c_void = null_mut();
    if git_config_iterator_new(&mut it, cfg) != 0 {
        return items;
    }
    let mut entry: *mut c_void = null_mut();
    while git_config_next(&mut entry, it) == 0 {
        let (name, value, level) = entry_fields(entry);
        let item = new::<GitConfigItem>();
        (*item).key = valid(name);
        (*item).value = shown_value(name, value);
        (*item).level = level_of(level);
        glib::g_ptr_array_add(items, item.cast());
    }
    git_config_iterator_free(it);
    let list = items_mut::<GitConfigItem>(items);
    // Stable: the order of each file kept
    list.sort_by_key(|&i| (*i).level);
    // key -> closest level + 1
    let mut closest: HashMap<&[u8], u32> = HashMap::new();
    for &i in list.iter() {
        let l = closest.entry(cstr((*i).key).unwrap_or_default()).or_insert(0);
        *l = (*l).max((*i).level as u32 + 1);
    }
    for &i in list.iter() {
        (*i).overridden = (closest[cstr((*i).key).unwrap_or_default()] > (*i).level as u32 + 1) as Gboolean;
    }
    items
}

unsafe fn sort_by_name<T>(a: *mut GPtrArray, name: impl Fn(&T) -> *mut c_char) {
    items_mut::<T>(a).sort_by(|&x, &y| cstr(name(&*x)).cmp(&cstr(name(&*y))));
}

unsafe fn read_remotes(repo: *mut Repo) -> *mut GPtrArray {
    let remotes = glib::g_ptr_array_new_with_free_func(Some(remote_free));
    let mut names = GitStrarray { strings: null_mut(), count: 0 };
    if git_remote_list(&mut names, repo) != 0 {
        return remotes;
    }
    for i in 0..names.count {
        let n = *names.strings.add(i);
        let mut remote: *mut c_void = null_mut();
        if git_remote_lookup(&mut remote, repo, n) != 0 {
            continue;
        }
        let r = new::<GitRemoteInfo>();
        (*r).name = valid(n);
        let url = git_remote_url(remote);
        (*r).url = git_mask_url(url);
        let push = git_remote_pushurl(remote);
        if !push.is_null() && cstr(push) != cstr(url) {
            (*r).push_url = git_mask_url(push);
        }
        glib::g_ptr_array_add(remotes, r.cast());
        git_remote_free(remote);
    }
    git_strarray_dispose(&mut names);
    sort_by_name::<GitRemoteInfo>(remotes, |r| r.name);
    remotes
}

/// The upstream of branch ref: its name, gone when set but missing, and
/// the commits on either side
unsafe fn read_upstream(repo: *mut Repo, r: *mut Reference, b: &mut GitBranchState) {
    let mut name = GitBuf { ptr: null_mut(), reserved: 0, size: 0 };
    if git_branch_upstream_name(&mut name, repo, git_reference_name(r)) != 0 {
        return; // none set
    }
    let full = cstr(name.ptr).unwrap_or_default();
    let shortened = full.strip_prefix(b"refs/remotes/").or_else(|| full.strip_prefix(b"refs/heads/")).unwrap_or(full);
    b.upstream = strdup(&glib::make_valid(shortened));
    let mut up: *mut Reference = null_mut();
    let mut mine = Oid([0; 64]);
    let mut theirs = Oid([0; 64]);
    if git_reference_lookup(&mut up, repo, name.ptr) != 0 {
        b.gone = 1;
    } else if git_reference_name_to_id(&mut mine, repo, git_reference_name(r)) == 0 && git_reference_name_to_id(&mut theirs, repo, name.ptr) == 0 {
        let (mut ahead, mut behind) = (0usize, 0usize);
        if git_graph_ahead_behind(&mut ahead, &mut behind, repo, &mine, &theirs) == 0 {
            b.ahead = ahead as c_uint;
            b.behind = behind as c_uint;
        }
    }
    git_reference_free(up);
    git_buf_dispose(&mut name);
}

unsafe fn read_branches(repo: *mut Repo) -> *mut GPtrArray {
    let branches = glib::g_ptr_array_new_with_free_func(Some(branch_free));
    let mut it: *mut c_void = null_mut();
    if git_branch_iterator_new(&mut it, repo, GIT_BRANCH_LOCAL) != 0 {
        return branches;
    }
    let mut r: *mut Reference = null_mut();
    let mut ty: c_int = 0;
    while git_branch_next(&mut r, &mut ty, it) == 0 {
        let mut name: *const c_char = std::ptr::null();
        if git_branch_name(&mut name, r) == 0 && !name.is_null() {
            let b = new::<GitBranchState>();
            (*b).name = valid(name);
            (*b).is_head = (git_branch_is_head(r) == 1) as Gboolean;
            read_upstream(repo, r, &mut *b);
            glib::g_ptr_array_add(branches, b.cast());
        }
        git_reference_free(r);
    }
    git_branch_iterator_free(it);
    sort_by_name::<GitBranchState>(branches, |b| b.name);
    branches
}

/// The global config file in use: ~/.gitconfig, else the XDG one
unsafe fn global_config_path() -> *mut c_char {
    let mut buf = GitBuf { ptr: null_mut(), reserved: 0, size: 0 };
    let mut path = null_mut();
    if (git_config_find_global(&mut buf) == 0 && !buf.ptr.is_null()) || (git_config_find_xdg(&mut buf) == 0 && !buf.ptr.is_null()) {
        path = glib::g_strdup(buf.ptr);
    }
    git_buf_dispose(&mut buf);
    path
}

/// # Safety
/// `root` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn git_repo_info_read(root: *const c_char) -> *mut GitRepoInfo {
    let repo = git_lib_open(root);
    if repo.is_null() {
        return null_mut();
    }
    let info = &mut *new::<GitRepoInfo>();
    let mut cfg: *mut c_void = null_mut();
    if git_repository_config_snapshot(&mut cfg, repo) == 0 {
        info.user_name = effective(cfg, c"user.name", Some(&mut info.user_name_level));
        info.user_email = effective(cfg, c"user.email", Some(&mut info.user_email_level));
        let mut sign = 0;
        info.signs = (git_config_get_bool(&mut sign, cfg, c"commit.gpgsign".as_ptr()) == 0 && sign != 0) as Gboolean;
        info.signing_key = effective(cfg, c"user.signingkey", None);
        info.config = read_config(cfg);
        git_config_free(cfg);
    } else {
        info.config = glib::g_ptr_array_new_with_free_func(Some(config_item_free));
    }
    info.remotes = read_remotes(repo);
    info.branches = read_branches(repo);
    info.repo_config = g_build_filename(git_repository_path(repo), c"config".as_ptr(), std::ptr::null::<c_char>());
    info.global_config = global_config_path();
    git_repository_free(repo);
    info
}
