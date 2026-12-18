//! The stashes and the tags of a repository, through libgit2
//! (git/git_stash_tags.rs)

use crate::git::git_lib::{git_lib_open, git_lib_short_id, git_lib_signature_date};
use crate::git::git_utils::git_show_commit;
use crate::glib::{self, cstr, cstring};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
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

/// A stash
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitStashInfo {
    pub index: c_uint,
    /// "stash@{0}"
    pub name: CString,
    /// Valid UTF-8
    pub message: CString,
    pub hash: CString,
    /// The commit of its untracked files, if any
    pub untracked_hash: Option<CString>,
    pub time: i64,
}

/// A tag
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitTagInfo {
    /// Without refs/tags/, valid UTF-8
    pub name: CString,
    pub annotated: bool,
    /// The commit it points to, None if none
    pub hash: Option<CString>,
    pub short_hash: Option<CString>,
    /// The first line of message
    pub subject: CString,
    /// The tag's message, else its commit's ("" if none)
    pub message: CString,
    pub time: i64,
}

/// g_strchomp(): without the trailing blanks
fn chomp(s: &[u8]) -> &[u8] {
    let end = s.iter().rposition(|&c| !glib::is_space(c)).map_or(0, |i| i + 1);
    &s[..end]
}

/// text as valid UTF-8 without its trailing blanks (NULL: "")
unsafe fn clean_text(text: *const c_char) -> CString {
    cstring(chomp(&glib::make_valid(cstr(text).unwrap_or_default())))
}

/// First line of message that is not blank
fn first_line(message: &[u8]) -> &[u8] {
    let start = message.iter().position(|&c| !matches!(c, b'\n' | b'\r' | b' ' | b'\t')).unwrap_or(message.len());
    let p = &message[start..];
    let end = p.iter().position(|&c| c == b'\r' || c == b'\n').unwrap_or(p.len());
    chomp(&p[..end])
}

unsafe fn oid_text(id: *const Oid) -> CString {
    cstring(cstr(git_oid_tostr_s(id.cast())).unwrap_or_default())
}

// --- Stashes

struct Scan<T> {
    repo: *mut Repo,
    list: Vec<T>,
}

unsafe extern "C" fn on_stash(index: usize, message: *const c_char, id: *const Oid, data: *mut c_void) -> c_int {
    let scan = &mut *(data as *mut Scan<GitStashInfo>);
    let mut s_ref = GitStashInfo::default();
    s_ref.index = index as c_uint;
    s_ref.name = cstring(format!("stash@{{{}}}", s_ref.index).as_bytes());
    s_ref.message = clean_text(message);
    s_ref.hash = oid_text(id);
    let mut commit: *mut Object = null_mut();
    if git_commit_lookup(&mut commit, scan.repo, id) == 0 {
        s_ref.time = git_commit_time(commit);
        // The third parent of a stash holds its untracked files
        if git_commit_parentcount(commit) > 2 {
            s_ref.untracked_hash = Some(oid_text(git_commit_parent_id(commit, 2)));
        }
        git_commit_free(commit);
    }
    scan.list.push(s_ref);
    0
}

/// The stashes of the work tree at root, newest first; None if root is no
/// work tree
pub fn git_read_stashes(root: &[u8]) -> Option<Vec<GitStashInfo>> {
    let repo = git_lib_open(root)?;
    let mut scan = Scan { repo: repo.as_raw(), list: Vec::new() };
    // No stash: no refs/stash, which libgit2 reports as an error
    // SAFETY: the repository opened, the scan given to on_stash
    unsafe { git_stash_foreach(scan.repo, on_stash, (&mut scan as *mut Scan<GitStashInfo>).cast()) };
    Some(scan.list)
}

// --- Tags

unsafe extern "C" fn on_tag(ref_name: *const c_char, id: *mut Oid, data: *mut c_void) -> c_int {
    let scan = &mut *(data as *mut Scan<GitTagInfo>);
    let mut obj: *mut Object = null_mut();
    if git_object_lookup(&mut obj, scan.repo, id, OBJECT_ANY) != 0 {
        return 0;
    }
    let mut tr = GitTagInfo::default();
    let mut message: Option<CString> = None;
    let full = cstr(ref_name).unwrap_or_default();
    let name = full.strip_prefix(b"refs/tags/").unwrap_or(full);
    tr.name = cstring(&glib::make_valid(name));
    if git_object_type(obj) == OBJECT_TAG {
        tr.annotated = true;
        message = Some(clean_text(git_tag_message(obj)));
        if let Some(tagger) = git_tag_tagger(obj).as_ref() {
            tr.time = tagger.when.time;
        }
    }
    let mut target: *mut Object = null_mut();
    if git_object_peel(&mut target, obj, OBJECT_COMMIT) == 0 {
        tr.hash = Some(oid_text(git_commit_id(target)));
        tr.short_hash = Some(cstring(&git_lib_short_id(target)));
        if message.is_none() {
            message = Some(clean_text(git_commit_message(target)));
        }
        if tr.time == 0 {
            tr.time = git_commit_time(target);
        }
        git_object_free(target);
    }
    tr.message = message.unwrap_or_default();
    tr.subject = cstring(first_line(tr.message.to_bytes()));
    scan.list.push(tr);
    git_object_free(obj);
    0
}

/// g_utf8_collate() of two names
fn collate(a: &CStr, b: &CStr) -> c_int {
    // SAFETY: C strings
    unsafe { g_utf8_collate(a.as_ptr(), b.as_ptr()) }
}

/// The tags of the work tree at root, newest first; None if root is no work
/// tree
pub fn git_read_tags(root: &[u8]) -> Option<Vec<GitTagInfo>> {
    let repo = git_lib_open(root)?;
    let mut scan: Scan<GitTagInfo> = Scan { repo: repo.as_raw(), list: Vec::new() };
    // SAFETY: the repository opened, the scan given to on_tag
    unsafe { git_tag_foreach(scan.repo, on_tag, (&mut scan as *mut Scan<GitTagInfo>).cast()) };
    // Newest first; the same date (tags made together): the greatest name first
    scan.list.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| 0.cmp(&collate(&a.name, &b.name))));
    Some(scan.list)
}

// --- Their content

/// git_show_commit() of rev in the work tree at root
fn show_commit(root: &[u8], rev: &[u8]) -> Option<Vec<u8>> {
    let (root, rev) = (cstring(root), cstring(rev));
    // SAFETY: C strings; a new string or NULL
    unsafe { glib::take(git_show_commit(root.as_ptr(), rev.as_ptr())) }
}

/// The content of the stash of commit hash (and untracked_hash, its
/// untracked files), as git shows it; None if it cannot be read
pub fn git_show_stash(root: &[u8], hash: &[u8], untracked_hash: Option<&[u8]>) -> Option<Vec<u8>> {
    let text = show_commit(root, hash)?;
    let Some(untracked) = untracked_hash.and_then(|u| show_commit(root, u)) else { return Some(text) };
    Some([&text[..], b"\n", &untracked].concat())
}

/// "tag", "Tagger" and "Date" lines, then the message indented, as git
/// shows an annotated tag
unsafe fn append_tag_header(out: &mut Vec<u8>, tag: *const Object) {
    out.extend_from_slice(b"tag ");
    out.extend_from_slice(cstr(git_tag_name(tag)).unwrap_or(b"(null)"));
    out.push(b'\n');
    if let Some(tagger) = git_tag_tagger(tag).as_ref() {
        let date = git_lib_signature_date(tagger.when.time, tagger.when.offset).into_bytes();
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

/// The tag name (an annotated tag's header) and the commit it points to,
/// as git shows them, valid UTF-8; None if it cannot be read
pub fn git_show_tag(root: &[u8], name: &[u8]) -> Option<Vec<u8>> {
    let name = Some(glib::until_nul(name)).filter(|n| !n.is_empty())?;
    let repo = git_lib_open(root)?;
    let ref_name = cstring(&[&b"refs/tags/"[..], name].concat());
    // SAFETY: the repository opened, kept until the end
    let (mut out, commit_hash) = unsafe { tag_header(repo.as_raw(), &ref_name) }?;
    drop(repo);
    if let Some(commit) = commit_hash.and_then(|h| show_commit(root, h.to_bytes())) {
        out.extend_from_slice(&commit);
    }
    Some(glib::make_valid(&out))
}

/// The header of the tag ref_name of repo (empty for a lightweight one) and
/// the commit it points to
unsafe fn tag_header(repo: *mut Repo, ref_name: &CStr) -> Option<(Vec<u8>, Option<CString>)> {
    let mut obj: *mut Object = null_mut();
    if git_revparse_single(&mut obj, repo, ref_name.as_ptr()) != 0 {
        git_object_free(obj);
        return None;
    }
    let mut out = Vec::new();
    if git_object_type(obj) == OBJECT_TAG {
        append_tag_header(&mut out, obj);
    }
    let mut commit_hash = None;
    let mut target: *mut Object = null_mut();
    if git_object_peel(&mut target, obj, OBJECT_COMMIT) == 0 {
        commit_hash = Some(oid_text(git_object_id(target).cast()));
        git_object_free(target);
    }
    git_object_free(obj);
    Some((out, commit_hash))
}
