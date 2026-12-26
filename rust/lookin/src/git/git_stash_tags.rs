//! The stashes and the tags of a repository, through libgit2
//! (git/git_stash_tags.rs)

#![forbid(unsafe_code)]

use crate::git::git_lib::{git_lib_object_short_id, git_lib_repo, git_lib_signature_date};
use crate::git::git_utils::git_show_commit;
use crate::glib::{self, cstring};
use std::ffi::{c_uint, CString};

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

/// text as valid UTF-8 without its trailing blanks (None: "")
fn clean_text(text: Option<&[u8]>) -> CString {
    cstring(chomp(&glib::make_valid(glib::until_nul(text.unwrap_or_default()))))
}

/// First line of message that is not blank
fn first_line(message: &[u8]) -> &[u8] {
    let start = message.iter().position(|&c| !matches!(c, b'\n' | b'\r' | b' ' | b'\t')).unwrap_or(message.len());
    let p = &message[start..];
    let end = p.iter().position(|&c| c == b'\r' || c == b'\n').unwrap_or(p.len());
    chomp(&p[..end])
}

fn oid_text(id: git2::Oid) -> CString {
    cstring(id.to_string().as_bytes())
}

// --- Stashes

/// A stash of the reflog of refs/stash
fn stash_info(repo: &git2::Repository, index: usize, message: Option<&[u8]>, id: git2::Oid) -> GitStashInfo {
    let mut s_ref = GitStashInfo::default();
    s_ref.index = index as c_uint;
    s_ref.name = cstring(format!("stash@{{{}}}", s_ref.index).as_bytes());
    s_ref.message = clean_text(message);
    s_ref.hash = oid_text(id);
    if let Ok(commit) = repo.find_commit(id) {
        s_ref.time = commit.time().seconds();
        // The third parent of a stash holds its untracked files
        if commit.parent_count() > 2 {
            if let Ok(untracked) = commit.parent_id(2) {
                s_ref.untracked_hash = Some(oid_text(untracked));
            }
        }
    }
    s_ref
}

/// The stashes of the work tree at root, newest first; None if root is no
/// work tree
pub fn git_read_stashes(root: &[u8]) -> Option<Vec<GitStashInfo>> {
    let repo = git_lib_repo(root)?;
    // git_stash_foreach(), the messages as bytes: the reflog of refs/stash
    // (no stash: no refs/stash)
    let mut list = Vec::new();
    if repo.find_reference("refs/stash").is_ok() {
        if let Ok(reflog) = repo.reflog("refs/stash") {
            for (i, entry) in reflog.iter().enumerate() {
                list.push(stash_info(&repo, i, entry.message_bytes(), entry.id_new()));
            }
        }
    }
    Some(list)
}

// --- Tags

fn tag_info(repo: &git2::Repository, ref_name: &[u8], id: git2::Oid) -> Option<GitTagInfo> {
    let obj = repo.find_object(id, None).ok()?;
    let mut tr = GitTagInfo::default();
    let mut message: Option<CString> = None;
    let full = glib::until_nul(ref_name);
    let name = full.strip_prefix(b"refs/tags/").unwrap_or(full);
    tr.name = cstring(&glib::make_valid(name));
    if let Some(tag) = obj.as_tag() {
        tr.annotated = true;
        message = Some(clean_text(tag.message_bytes()));
        if let Some(tagger) = tag.tagger() {
            tr.time = tagger.when().seconds();
        }
    }
    if let Ok(target) = obj.peel(git2::ObjectType::Commit) {
        tr.hash = Some(oid_text(target.id()));
        tr.short_hash = Some(cstring(&git_lib_object_short_id(&target)));
        if let Some(commit) = target.as_commit() {
            if message.is_none() {
                message = Some(clean_text(Some(commit.message_bytes())));
            }
            if tr.time == 0 {
                tr.time = commit.time().seconds();
            }
        }
    }
    tr.message = message.unwrap_or_default();
    tr.subject = cstring(first_line(tr.message.to_bytes()));
    Some(tr)
}

/// The tags of the work tree at root, newest first; None if root is no work
/// tree
pub fn git_read_tags(root: &[u8]) -> Option<Vec<GitTagInfo>> {
    let repo = git_lib_repo(root)?;
    let mut list = Vec::new();
    let _ = repo.tag_foreach(|id, name| {
        list.extend(tag_info(&repo, name, id));
        true
    });
    // Newest first; the same date (tags made together): the greatest name first
    list.sort_by(|a, b| {
        b.time.cmp(&a.time).then_with(|| 0.cmp(&glib::utf8_collate(a.name.to_bytes(), b.name.to_bytes())))
    });
    Some(list)
}

// --- Their content

/// git_show_commit() of rev in the work tree at root
fn show_commit(root: &[u8], rev: &[u8]) -> Option<Vec<u8>> {
    git_show_commit(root, rev)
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
fn append_tag_header(out: &mut Vec<u8>, tag: &git2::Tag) {
    out.extend_from_slice(b"tag ");
    out.extend_from_slice(tag.name_bytes());
    out.push(b'\n');
    if let Some(tagger) = tag.tagger() {
        let when = tagger.when();
        let date = git_lib_signature_date(when.seconds(), when.offset_minutes()).into_bytes();
        out.extend_from_slice(b"Tagger: ");
        out.extend_from_slice(tagger.name_bytes());
        out.extend_from_slice(b" <");
        out.extend_from_slice(tagger.email_bytes());
        out.extend_from_slice(b">\nDate:   ");
        out.extend_from_slice(&date);
        out.push(b'\n');
    }
    out.push(b'\n');
    let message = chomp(glib::until_nul(tag.message_bytes().unwrap_or_default()));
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
    // git2 takes the name as text: a tag of a name not in UTF-8 is not found
    let name = std::str::from_utf8(name).ok()?;
    let repo = git_lib_repo(root)?;
    let (mut out, commit_hash) = tag_header(&repo, &format!("refs/tags/{name}"))?;
    drop(repo);
    if let Some(commit) = commit_hash.and_then(|h| show_commit(root, h.to_bytes())) {
        out.extend_from_slice(&commit);
    }
    Some(glib::make_valid(&out))
}

/// The header of the tag ref_name of repo (empty for a lightweight one) and
/// the commit it points to
fn tag_header(repo: &git2::Repository, ref_name: &str) -> Option<(Vec<u8>, Option<CString>)> {
    let obj = repo.revparse_single(ref_name).ok()?;
    let mut out = Vec::new();
    if let Some(tag) = obj.as_tag() {
        append_tag_header(&mut out, tag);
    }
    let commit_hash = obj.peel(git2::ObjectType::Commit).ok().map(|target| oid_text(target.id()));
    Some((out, commit_hash))
}
