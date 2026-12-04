//! The stashes and the tags of a repository, through libgit2
//! (src/git/git_stash_tags.h)

use crate::glib::{self, cstr, cstring, strdup, Gboolean, GPtrArray};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

// libgit2 (git2.h)
type Repo = c_void;
type Object = c_void;

const OBJECT_ANY: c_int = -2;
const OBJECT_COMMIT: c_int = 1;
const OBJECT_TAG: c_int = 4;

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

type StashCb = unsafe extern "C" fn(usize, *const c_char, *const Oid, *mut c_void) -> c_int;
type TagCb = unsafe extern "C" fn(*const c_char, *mut Oid, *mut c_void) -> c_int;

extern "C" {
    fn git_lib_open(root: *const c_char) -> *mut Repo;
    fn git_lib_short_id(obj: *const Object) -> *mut c_char;
    fn git_lib_signature_date(when: *const GitTime) -> *mut c_char;
    fn git_show_commit(root: *const c_char, hash: *const c_char) -> *mut c_char;
    fn git_repository_free(repo: *mut Repo);
    fn git_oid_tostr_s(id: *const c_void) -> *mut c_char;
    fn git_commit_lookup(out: *mut *mut Object, repo: *mut Repo, id: *const Oid) -> c_int;
    fn git_commit_time(commit: *const Object) -> i64;
    fn git_commit_parentcount(commit: *const Object) -> c_uint;
    fn git_commit_parent_id(commit: *const Object, n: c_uint) -> *const Oid;
    fn git_commit_id(commit: *const Object) -> *const Oid;
    fn git_commit_message(commit: *const Object) -> *const c_char;
    fn git_commit_free(commit: *mut Object);
    fn git_stash_foreach(repo: *mut Repo, callback: StashCb, payload: *mut c_void) -> c_int;
    fn git_tag_foreach(repo: *mut Repo, callback: TagCb, payload: *mut c_void) -> c_int;
    fn git_tag_message(tag: *const Object) -> *const c_char;
    fn git_tag_name(tag: *const Object) -> *const c_char;
    fn git_tag_tagger(tag: *const Object) -> *const Signature;
    fn git_object_lookup(out: *mut *mut Object, repo: *mut Repo, id: *const Oid, type_: c_int) -> c_int;
    fn git_object_type(obj: *const Object) -> c_int;
    fn git_object_peel(out: *mut *mut Object, obj: *const Object, type_: c_int) -> c_int;
    fn git_object_id(obj: *const Object) -> *const c_void;
    fn git_object_free(obj: *mut Object);
    fn git_revparse_single(out: *mut *mut Object, repo: *mut Repo, spec: *const c_char) -> c_int;
    fn g_utf8_collate(a: *const c_char, b: *const c_char) -> c_int;
}

/// GitStashInfo
#[repr(C)]
pub struct GitStashInfo {
    pub index: c_uint,
    pub name: *mut c_char,
    pub message: *mut c_char,
    pub hash: *mut c_char,
    pub untracked_hash: *mut c_char,
    pub time: i64,
}

/// GitTagInfo
#[repr(C)]
pub struct GitTagInfo {
    pub name: *mut c_char,
    pub annotated: Gboolean,
    pub hash: *mut c_char,
    pub short_hash: *mut c_char,
    pub subject: *mut c_char,
    pub message: *mut c_char,
    pub time: i64,
}

/// # Safety
/// `info` is NULL or a GitStashInfo.
#[no_mangle]
pub unsafe extern "C" fn git_stash_info_free(info: *mut c_void) {
    let Some(s) = (info as *mut GitStashInfo).as_ref() else { return };
    for p in [s.name, s.message, s.hash, s.untracked_hash] {
        glib::g_free(p.cast());
    }
    glib::g_free(info);
}

/// # Safety
/// `info` is NULL or a GitTagInfo.
#[no_mangle]
pub unsafe extern "C" fn git_tag_info_free(info: *mut c_void) {
    let Some(t) = (info as *mut GitTagInfo).as_ref() else { return };
    for p in [t.name, t.hash, t.short_hash, t.subject, t.message] {
        glib::g_free(p.cast());
    }
    glib::g_free(info);
}

/// g_strchomp(): without the trailing blanks
fn chomp(s: &[u8]) -> &[u8] {
    let end = s.iter().rposition(|&c| !glib::is_space(c)).map_or(0, |i| i + 1);
    &s[..end]
}

/// text as valid UTF-8 without its trailing blanks (NULL: "")
unsafe fn clean_text(text: *const c_char) -> *mut c_char {
    strdup(chomp(&glib::make_valid(cstr(text).unwrap_or_default())))
}

/// First line of message that is not blank
fn first_line(message: &[u8]) -> &[u8] {
    let start = message.iter().position(|&c| !matches!(c, b'\n' | b'\r' | b' ' | b'\t')).unwrap_or(message.len());
    let p = &message[start..];
    let end = p.iter().position(|&c| c == b'\r' || c == b'\n').unwrap_or(p.len());
    chomp(&p[..end])
}

unsafe fn oid_text(id: *const Oid) -> *mut c_char {
    glib::g_strdup(git_oid_tostr_s(id.cast()))
}

// --- Stashes

struct Scan {
    repo: *mut Repo,
    list: Vec<*mut c_void>,
}

unsafe extern "C" fn on_stash(index: usize, message: *const c_char, id: *const Oid, data: *mut c_void) -> c_int {
    let scan = &mut *(data as *mut Scan);
    let s = glib::g_malloc0(std::mem::size_of::<GitStashInfo>()) as *mut GitStashInfo;
    let s_ref = &mut *s;
    s_ref.index = index as c_uint;
    s_ref.name = strdup(format!("stash@{{{}}}", s_ref.index).as_bytes());
    s_ref.message = clean_text(message);
    s_ref.hash = oid_text(id);
    let mut commit: *mut Object = null_mut();
    if git_commit_lookup(&mut commit, scan.repo, id) == 0 {
        s_ref.time = git_commit_time(commit);
        // The third parent of a stash holds its untracked files
        if git_commit_parentcount(commit) > 2 {
            s_ref.untracked_hash = oid_text(git_commit_parent_id(commit, 2));
        }
        git_commit_free(commit);
    }
    scan.list.push(s.cast());
    0
}

unsafe fn to_ptr_array(items: Vec<*mut c_void>, free: glib::GDestroyNotify) -> *mut GPtrArray {
    let a = glib::g_ptr_array_new_with_free_func(Some(free));
    for p in items {
        glib::g_ptr_array_add(a, p);
    }
    a
}

/// # Safety
/// `root` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn git_read_stashes(root: *const c_char) -> *mut GPtrArray {
    let repo = git_lib_open(root);
    if repo.is_null() {
        return null_mut();
    }
    let mut scan = Scan { repo, list: Vec::new() };
    // No stash: no refs/stash, which libgit2 reports as an error
    git_stash_foreach(repo, on_stash, (&mut scan as *mut Scan).cast());
    git_repository_free(repo);
    to_ptr_array(scan.list, git_stash_info_free)
}

// --- Tags

unsafe extern "C" fn on_tag(ref_name: *const c_char, id: *mut Oid, data: *mut c_void) -> c_int {
    let scan = &mut *(data as *mut Scan);
    let mut obj: *mut Object = null_mut();
    if git_object_lookup(&mut obj, scan.repo, id, OBJECT_ANY) != 0 {
        return 0;
    }
    let t = glib::g_malloc0(std::mem::size_of::<GitTagInfo>()) as *mut GitTagInfo;
    let tr = &mut *t;
    let full = cstr(ref_name).unwrap_or_default();
    let name = full.strip_prefix(b"refs/tags/").unwrap_or(full);
    tr.name = strdup(&glib::make_valid(name));
    if git_object_type(obj) == OBJECT_TAG {
        tr.annotated = 1;
        tr.message = clean_text(git_tag_message(obj));
        if let Some(tagger) = git_tag_tagger(obj).as_ref() {
            tr.time = tagger.when.time;
        }
    }
    let mut target: *mut Object = null_mut();
    if git_object_peel(&mut target, obj, OBJECT_COMMIT) == 0 {
        tr.hash = oid_text(git_commit_id(target));
        tr.short_hash = git_lib_short_id(target);
        if tr.message.is_null() {
            tr.message = clean_text(git_commit_message(target));
        }
        if tr.time == 0 {
            tr.time = git_commit_time(target);
        }
        git_object_free(target);
    }
    if tr.message.is_null() {
        tr.message = strdup(b"");
    }
    tr.subject = strdup(first_line(cstr(tr.message).unwrap_or_default()));
    scan.list.push(t.cast());
    git_object_free(obj);
    0
}

/// # Safety
/// `root` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn git_read_tags(root: *const c_char) -> *mut GPtrArray {
    let repo = git_lib_open(root);
    if repo.is_null() {
        return null_mut();
    }
    let mut scan = Scan { repo, list: Vec::new() };
    git_tag_foreach(repo, on_tag, (&mut scan as *mut Scan).cast());
    // Newest first; the same date (tags made together): the greatest name first
    scan.list.sort_by(|&pa, &pb| {
        let (a, b) = (&*(pa as *const GitTagInfo), &*(pb as *const GitTagInfo));
        b.time.cmp(&a.time).then_with(|| 0.cmp(&g_utf8_collate(a.name, b.name)))
    });
    git_repository_free(repo);
    to_ptr_array(scan.list, git_tag_info_free)
}

// --- Their content

/// # Safety
/// `root` and `hash` are C strings; `untracked_hash` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn git_show_stash(root: *const c_char, hash: *const c_char, untracked_hash: *const c_char) -> *mut c_char {
    let text = git_show_commit(root, hash);
    if text.is_null() || untracked_hash.is_null() {
        return text;
    }
    let untracked = git_show_commit(root, untracked_hash);
    if untracked.is_null() {
        return text;
    }
    let both = [cstr(text).unwrap_or_default(), b"\n", cstr(untracked).unwrap_or_default()].concat();
    glib::g_free(untracked.cast());
    glib::g_free(text.cast());
    strdup(&both)
}

/// "tag", "Tagger" and "Date" lines, then the message indented, as git
/// shows an annotated tag
unsafe fn append_tag_header(out: &mut Vec<u8>, tag: *const Object) {
    out.extend_from_slice(b"tag ");
    out.extend_from_slice(cstr(git_tag_name(tag)).unwrap_or(b"(null)"));
    out.push(b'\n');
    if let Some(tagger) = git_tag_tagger(tag).as_ref() {
        let date = glib::take(git_lib_signature_date(&tagger.when)).unwrap_or_default();
        out.extend_from_slice(b"Tagger: ");
        out.extend_from_slice(cstr(tagger.name).unwrap_or(b"(null)"));
        out.extend_from_slice(b" <");
        out.extend_from_slice(cstr(tagger.email).unwrap_or(b"(null)"));
        out.extend_from_slice(b">\nDate:   ");
        out.extend_from_slice(&date);
        out.push(b'\n');
    }
    out.push(b'\n');
    let message = chomp(cstr(git_tag_message(tag)).unwrap_or_default());
    // g_strsplit() gives no line for an empty text
    for line in message.split(|&c| c == b'\n').filter(|_| !message.is_empty()) {
        out.extend_from_slice(b"    ");
        out.extend_from_slice(chomp(line));
        out.push(b'\n');
    }
    out.push(b'\n');
}

/// # Safety
/// `root` is a C string; `name` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn git_show_tag(root: *const c_char, name: *const c_char) -> *mut c_char {
    let Some(name) = cstr(name).filter(|n| !n.is_empty()) else { return null_mut() };
    let repo = git_lib_open(root);
    if repo.is_null() {
        return null_mut();
    }
    let ref_name = cstring(&[&b"refs/tags/"[..], name].concat());
    let mut obj: *mut Object = null_mut();
    let mut out: Option<Vec<u8>> = None;
    let mut commit_hash: *mut c_char = null_mut();
    if git_revparse_single(&mut obj, repo, ref_name.as_ptr()) == 0 {
        let mut o = Vec::new();
        if git_object_type(obj) == OBJECT_TAG {
            append_tag_header(&mut o, obj);
        }
        out = Some(o);
        let mut target: *mut Object = null_mut();
        if git_object_peel(&mut target, obj, OBJECT_COMMIT) == 0 {
            commit_hash = oid_text(git_object_id(target).cast());
            git_object_free(target);
        }
    }
    git_object_free(obj);
    git_repository_free(repo);
    let Some(mut out) = out else { return null_mut() };
    if !commit_hash.is_null() {
        if let Some(commit) = glib::take(git_show_commit(root, commit_hash)) {
            out.extend_from_slice(&commit);
        }
        glib::g_free(commit_hash.cast());
    }
    strdup(&glib::make_valid(&out))
}
