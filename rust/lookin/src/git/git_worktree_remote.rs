//! The uncommitted changes of a remote machine's work tree
//! (src/git/git_worktree_remote.h)

use crate::glib::{self, cstr, cstring, strdup, Gboolean, GPtrArray};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

// GitChangeGroup
const STAGED: c_int = 0;
const UNSTAGED: c_int = 1;
const UNTRACKED: c_int = 2;
/// Patches longer than this are cut (as the view shows them)
const PATCH_MAX: usize = 8 * 1024 * 1024;

/// GIT_WORKTREE_REMOTE_COMMAND
const COMMAND: &std::ffi::CStr = c"git status --porcelain=v1 -z --untracked-files=all 2>/dev/null || exit 3; printf '\\001\\0'; git diff --cached --numstat -z -M 2>/dev/null; printf '\\001\\0'; git diff --numstat -z 2>/dev/null; printf '\\001\\0'; git ls-files -z -o --exclude-standard 2>/dev/null | xargs -0 -r grep -IHcZ '' -- 2>/dev/null; exit 0";

/// GitChange (git_worktree.h)
#[repr(C)]
struct GitChange {
    path: *mut c_char,
    old_path: *mut c_char,
    group: c_int,
    status: c_char,
    added: c_int,
    removed: c_int,
}

extern "C" {
    fn git_change_free(change: *mut c_void);
    fn ssh_session_quote(arg: *const c_char) -> *mut c_char;
    fn vfs_exec(path: *const c_char, command: *const c_char, input: *mut c_void, cancel: *mut c_void, status: *mut c_int, out: *mut *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_cancellable_is_cancelled(cancel: *mut c_void) -> Gboolean;
    fn g_ptr_array_set_size(array: *mut GPtrArray, length: c_int);
}

fn find(d: &[u8], from: usize, to: usize, c: u8) -> Option<usize> {
    d[from..to].iter().position(|&x| x == c).map(|i| from + i)
}

/// g_ascii_strtoll(s, NULL, 10) as a gint, s read up to a NUL
fn number(s: &[u8]) -> c_int {
    glib::ascii_strtoll(glib::until_nul(s)).0 as c_int
}

/// Line counts of a numstat part: path -> (added, removed; -1 binary)
fn parse_numstat(d: &[u8], mut p: usize, end: usize) -> HashMap<&[u8], (c_int, c_int)> {
    let mut out = HashMap::new();
    while p < end {
        let Some(nul) = find(d, p, end, 0) else { break };
        let rec = p;
        p = nul + 1;
        let Some(t1) = find(d, rec, nul, b'\t') else { continue };
        let Some(t2) = find(d, t1 + 1, nul, b'\t') else { continue };
        let n = (if d[rec] == b'-' { -1 } else { number(&d[rec..]) }, if d[t1 + 1] == b'-' { -1 } else { number(&d[t1 + 1..]) });
        if t2 + 1 == nul {
            // A rename: "\0old\0new\0" follow
            let Some(old_end) = find(d, p, end, 0) else { break };
            let new_path = old_end + 1;
            let Some(new_end) = find(d, new_path, end, 0) else { break };
            out.insert(&d[new_path..new_end], n);
            p = new_end + 1;
        } else {
            out.insert(&d[t2 + 1..nul], n);
        }
    }
    out
}

/// The end of the part starting at p (its "\001" record, or end) and where
/// the next one starts
fn part_end(d: &[u8], p: usize, end: usize) -> (usize, usize) {
    let mut q = p;
    while q < end {
        let Some(nul) = find(d, q, end, 0) else { break };
        if nul - q == 1 && d[q] == 1 {
            return (q, nul + 1);
        }
        q = nul + 1;
    }
    (end, end)
}

unsafe fn change_new(path: &[u8], old: Option<&[u8]>, group: c_int, status: u8, counts: &HashMap<&[u8], (c_int, c_int)>) -> *mut GitChange {
    let c = glib::g_malloc0(std::mem::size_of::<GitChange>()) as *mut GitChange;
    let (added, removed) = counts.get(path).copied().unwrap_or((0, 0));
    *c = GitChange { path: strdup(path), old_path: old.map_or(null_mut(), strdup), group, status: status as c_char, added, removed };
    c
}

unsafe extern "C" fn change_free(p: *mut c_void) {
    git_change_free(p);
}

/// # Safety
/// `data` holds len bytes; `more` NULL or a location.
#[no_mangle]
pub unsafe extern "C" fn git_remote_parse_changes(data: *const c_char, len: usize, max: c_uint, more: *mut Gboolean) -> *mut GPtrArray {
    if !more.is_null() {
        *more = 0;
    }
    let d: &[u8] = if len == 0 { &[] } else { std::slice::from_raw_parts(data.cast(), len) };
    let end = d.len();
    let (status_end, next) = part_end(d, 0, end);
    let (staged_end, unstaged_start) = part_end(d, next, end);
    let staged = parse_numstat(d, next, staged_end);
    let (unstaged_end, untracked_start) = part_end(d, unstaged_start, end);
    let unstaged = parse_numstat(d, unstaged_start, unstaged_end);
    // Untracked: "path\0count\n"
    let mut lines: HashMap<&[u8], (c_int, c_int)> = HashMap::new();
    let mut p = untracked_start;
    while p < end {
        let Some(nl) = find(d, p, end, b'\n') else { break };
        if let Some(nul) = find(d, p, nl, 0) {
            lines.insert(&d[p..nul], (number(&d[nul + 1..]), 0));
        }
        p = nl + 1;
    }
    let out = glib::g_ptr_array_new_with_free_func(Some(change_free));
    let add = |c: *mut GitChange| glib::g_ptr_array_add(out, c.cast());
    let mut p = 0;
    while p < status_end {
        let Some(nul) = find(d, p, status_end, 0) else { break };
        let rec = p;
        p = nul + 1;
        if nul - rec < 4 || d[rec + 2] != b' ' {
            continue;
        }
        let (x, y) = (d[rec], d[rec + 1]);
        let path = &d[rec + 3..nul];
        let mut old = None;
        if x == b'R' || x == b'C' {
            // "R  new\0old"
            let Some(old_end) = find(d, p, status_end, 0) else { break };
            old = Some(&d[p..old_end]);
            p = old_end + 1;
        }
        if x == b'!' && y == b'!' {
            continue;
        }
        if x == b'?' && y == b'?' {
            add(change_new(path, None, UNTRACKED, b'U', &lines));
            continue;
        }
        if x == b'U' || y == b'U' || (x == b'A' && y == b'A') || (x == b'D' && y == b'D') {
            add(change_new(path, None, UNSTAGED, b'!', &unstaged));
            continue;
        }
        if x != b' ' {
            let st = if x == b'C' { b'A' } else { x };
            add(change_new(path, if x == b'R' { old } else { None }, STAGED, st, &staged));
        }
        if y != b' ' {
            add(change_new(path, None, UNSTAGED, y, &unstaged));
        }
    }
    let a = &*out;
    if a.len > 0 {
        let items = std::slice::from_raw_parts_mut(a.pdata as *mut *const GitChange, a.len as usize);
        // g_ptr_array_sort() is stable, as sort_by()
        items.sort_by(|&x, &y| (*x).group.cmp(&(*y).group).then_with(|| cstr((*x).path).cmp(&cstr((*y).path))));
    }
    if max > 0 && a.len > max {
        g_ptr_array_set_size(out, max as c_int);
        if !more.is_null() {
            *more = 1;
        }
    }
    out
}

/// Run command at top: its output, NULL when it could not run or failed
unsafe fn run(top: *const c_char, command: *const c_char, cancel: *mut c_void) -> *mut c_void {
    let mut status = 0;
    let mut out: *mut c_void = null_mut();
    if vfs_exec(top, command, null_mut(), cancel, &mut status, &mut out, null_mut()) == 0 {
        return null_mut();
    }
    if status != 0 && !out.is_null() {
        g_bytes_unref(out);
        out = null_mut();
    }
    out
}

/// The data of a GBytes ("" for none) and its length
unsafe fn bytes_data(b: *mut c_void) -> (*const c_char, usize) {
    let mut len = 0;
    let data = g_bytes_get_data(b, &mut len) as *const c_char;
    (if data.is_null() { c"".as_ptr() } else { data }, len)
}

/// # Safety
/// `top` is a C string; `cancel` NULL or a GCancellable; `more` NULL or a
/// location.
#[no_mangle]
pub unsafe extern "C" fn git_remote_read_changes(top: *const c_char, max: c_uint, cancel: *mut c_void, more: *mut Gboolean) -> *mut GPtrArray {
    let out = run(top, COMMAND.as_ptr(), cancel);
    if out.is_null() || g_cancellable_is_cancelled(cancel) != 0 {
        if !out.is_null() {
            g_bytes_unref(out);
        }
        return null_mut();
    }
    let (data, len) = bytes_data(out);
    let changes = git_remote_parse_changes(data, len, max, more);
    g_bytes_unref(out);
    changes
}

/// # Safety
/// `top` is a C string; `cancel` NULL or a GCancellable.
#[no_mangle]
pub unsafe extern "C" fn git_remote_count_changes(top: *const c_char, cancel: *mut c_void) -> c_int {
    let out = run(top, c"git status --porcelain=v1 -z --untracked-files=all 2>/dev/null || exit 3; printf '\\001\\0'".as_ptr(), cancel);
    if out.is_null() {
        return -1;
    }
    let (data, len) = bytes_data(out);
    let changes = git_remote_parse_changes(data, len, 0, null_mut());
    let n = (*changes).len as c_int;
    glib::g_ptr_array_unref(changes);
    g_bytes_unref(out);
    n
}

fn patch_of(diff: &[u8], path: &[u8]) -> Vec<u8> {
    let suffix = [&b" b/"[..], path].concat();
    let mut block = None;
    let mut p = 0;
    while p < diff.len() {
        let line_end = diff[p..].iter().position(|&c| c == b'\n').map(|i| p + i);
        let line = &diff[p..line_end.unwrap_or(diff.len())];
        if line.starts_with(b"diff --git ") {
            if let Some(b) = block {
                // Up to the next file
                return diff[b..p].to_vec();
            }
            if line.ends_with(&suffix) {
                block = Some(p);
            }
        }
        match line_end {
            Some(e) => p = e + 1,
            None => break,
        }
    }
    block.map_or(Vec::new(), |b| diff[b..].to_vec())
}

/// # Safety
/// `diff` is NULL or a C string; `path` a C string.
#[no_mangle]
pub unsafe extern "C" fn git_remote_patch_of(diff: *const c_char, path: *const c_char) -> *mut c_char {
    strdup(&patch_of(cstr(diff).unwrap_or_default(), cstr(path).unwrap_or_default()))
}

/// # Safety
/// `top` is a C string; `path` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn git_remote_change_patch(top: *const c_char, path: *const c_char, group: c_int) -> *mut c_char {
    let Some(p) = cstr(path).filter(|p| !p.is_empty()) else { return null_mut() };
    let q = glib::take(ssh_session_quote(path)).unwrap_or_default();
    let tail = format!(" 2>/dev/null | head -c {PATCH_MAX}; exit 0");
    // Staged: the whole index, for the renames (as git_worktree.c);
    // untracked: the whole file
    let cmd = match group {
        STAGED => [&b"git -c core.quotepath=off diff --cached -M"[..], tail.as_bytes()].concat(),
        UNSTAGED => [&b"git -c core.quotepath=off diff -- "[..], &q, tail.as_bytes()].concat(),
        _ => [&b"git -c core.quotepath=off diff --no-index -- /dev/null "[..], &q, tail.as_bytes()].concat(),
    };
    let out = run(top, cstring(&cmd).as_ptr(), null_mut());
    if out.is_null() {
        return null_mut();
    }
    let (data, len) = bytes_data(out);
    let text = glib::make_valid(if len == 0 { &[] } else { std::slice::from_raw_parts(data.cast(), len) });
    g_bytes_unref(out);
    strdup(&patch_of(&text, p))
}
