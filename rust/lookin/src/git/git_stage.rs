//! The writes of the Changes view of the Git tab (see git/git_stage.rs):
//! a local work tree through libgit2, a remote machine's by git run there

use crate::core::ssh_session::ssh_session_quote;
use crate::core::vfs::{vfs_exec, vfs_is_remote};
use crate::gettext::tr;
use crate::git::git_lib::{git_lib_object_short_id, git_lib_repo};
use crate::glib;
use gtk4::gio;
use gtk4::glib::translate::{from_glib_full, ToGlibPtr};
use gtk4::glib::Error;
use gtk4::prelude::CancellableExtManual;
use std::ffi::{c_int, c_void, CStr, CString};
use std::ptr::null_mut;

/// GitWriteOp
pub const GIT_WRITE_STAGE: c_int = 0;
pub const GIT_WRITE_UNSTAGE: c_int = 1;
pub const GIT_WRITE_DISCARD: c_int = 2;
pub const GIT_WRITE_COMMIT: c_int = 3;
pub const GIT_WRITE_AMEND: c_int = 4;
pub const GIT_WRITE_HEAD_MESSAGE: c_int = 5;

/// GitWriteOp
const WRITE_STAGE: c_int = 0;
const WRITE_UNSTAGE: c_int = 1;
const WRITE_DISCARD: c_int = 2;
const WRITE_COMMIT: c_int = 3;
const WRITE_AMEND: c_int = 4;
const WRITE_HEAD_MESSAGE: c_int = 5;

/// An error of GIO's domain
fn io_error(code: gio::IOErrorEnum, message: &[u8]) -> Error {
    Error::new(code, &String::from_utf8_lossy(message))
}

/// libgit2's error, prefixed by what failed
fn git_error(what: &CStr, e: &git2::Error) -> Error {
    let m = e.message();
    if m.is_empty() {
        io_error(gio::IOErrorEnum::Failed, what.to_bytes())
    } else {
        io_error(gio::IOErrorEnum::Failed, &[what.to_bytes(), b": ", m.as_bytes()].concat())
    }
}

fn open_repo(root: &[u8]) -> Result<git2::Repository, Error> {
    git_lib_repo(root).ok_or_else(|| io_error(gio::IOErrorEnum::NotFound, tr("Not a git work tree").to_bytes()))
}

/// vfs_is_remote() of root
fn is_remote(root: &[u8]) -> bool {
    vfs_is_remote(root)
}

// ---- Remote machines: git run there ----

/// ssh_session_quote() of an argument
fn quote(arg: &[u8]) -> Vec<u8> {
    ssh_session_quote(arg)
}

/// "git <verb> -- 'a' 'b' 2>&1"
fn paths_command(verb: &[u8], paths: &[Vec<u8>]) -> Vec<u8> {
    let mut s = b"git ".to_vec();
    s.extend_from_slice(verb);
    s.extend_from_slice(b" --");
    for p in paths {
        s.push(b' ');
        s.extend_from_slice(&quote(p));
    }
    s.extend_from_slice(b" 2>&1");
    s
}

/// The command staging paths on a remote machine
pub fn git_stage_remote_command(paths: &[Vec<u8>]) -> Vec<u8> {
    paths_command(b"add -A", paths)
}

/// The command unstaging paths on a remote machine
pub fn git_unstage_remote_command(paths: &[Vec<u8>]) -> Vec<u8> {
    paths_command(b"reset -q", paths)
}

/// The command discarding the changes of paths on a remote machine
pub fn git_discard_remote_command(paths: &[Vec<u8>]) -> Vec<u8> {
    paths_command(b"checkout -q", paths)
}

/// The command committing (the message on its input) on a remote machine;
/// it prints the short hash made
pub fn git_commit_remote_command(amend: bool) -> Vec<u8> {
    let amend: &[u8] = if amend { b" --amend" } else { b"" };
    let mut s = b"git commit -q --cleanup=strip".to_vec();
    s.extend_from_slice(amend);
    s.extend_from_slice(b" -F - 2>&1 && git rev-parse --short HEAD");
    s
}


/// vfs_exec() of command at the remote root, input on its standard
/// input: its exit status and output; Err(None) when it failed without
/// an error
fn exec(root: &[u8], command: &[u8], input: Option<&[u8]>) -> Result<(c_int, Vec<u8>), Option<Error>> {
    let (root, command) = (glib::cstring(root), glib::cstring(command));
    let bytes_in = input.map(gtk4::glib::Bytes::from);
    let input: *const gtk4::glib::ffi::GBytes = bytes_in.as_ref().map_or(std::ptr::null(), |b| b.to_glib_none().0);
    let mut status: c_int = 0;
    let mut out: *mut c_void = null_mut();
    let mut error: *mut c_void = null_mut();
    // SAFETY: C strings, NULL or bytes kept alive by bytes_in, the
    // locations written; the output bytes and the error taken over
    unsafe {
        let ran = vfs_exec(root.as_ptr(), command.as_ptr(), input.cast_mut().cast(), null_mut(), &mut status, &mut out, &mut error) != 0;
        let out: Option<gtk4::glib::Bytes> = from_glib_full(out.cast::<gtk4::glib::ffi::GBytes>());
        if !ran {
            let error: Option<Error> = from_glib_full(error.cast::<gtk4::glib::ffi::GError>());
            return Err(error);
        }
        Ok((status, out.map(|b| b.to_vec()).unwrap_or_default()))
    }
}

/// Run command at the remote root, input on its standard input: its output
/// (valid UTF-8, stripped), else git's own message
fn run_remote(root: &[u8], command: &[u8], input: Option<&[u8]>) -> Result<Vec<u8>, Error> {
    let (status, output) = exec(root, command, input)
        .map_err(|e| e.unwrap_or_else(|| io_error(gio::IOErrorEnum::Failed, tr("git failed").to_bytes())))?;
    let text = glib::strip(&glib::make_valid(&output)).to_vec();
    if status != 0 {
        if !text.is_empty() {
            return Err(io_error(gio::IOErrorEnum::Failed, &text));
        }
        return Err(io_error(gio::IOErrorEnum::Failed, tr("git failed on the remote machine").to_bytes()));
    }
    Ok(text)
}

// ---- Local work trees: libgit2 ----

/// The paths as libgit2 reads them (each cut at a NUL)
fn c_paths(paths: &[Vec<u8>]) -> Vec<&[u8]> {
    paths.iter().map(|p| glib::until_nul(p)).collect()
}

/// Stage paths (relative to root; a folder: its files) in the work tree at
/// root, local or remote
pub fn git_stage_paths(root: &[u8], paths: &[Vec<u8>]) -> Result<(), Error> {
    if paths.is_empty() {
        return Ok(());
    }
    if is_remote(root) {
        return run_remote(root, &git_stage_remote_command(paths), None).map(|_| ());
    }
    let repo = open_repo(root)?;
    let found: Vec<(&[u8], Option<bool>)> = paths.iter().map(|p| {
        let full = glib::build_filename(root, p);
        let is_dir = std::fs::symlink_metadata(glib::path_from_bytes(&full)).ok().map(|m| m.is_dir());
        (glib::until_nul(p), is_dir)
    }).collect();
    let staged = (|| -> Result<(), git2::Error> {
        let mut index = repo.index()?;
        for &(p, is_dir) in &found {
            match is_dir {
                // Gone from the work tree: gone from the index (no entry is fine)
                None => index.remove_path(&glib::path_from_bytes(p))?,
                Some(true) => index.add_all([p], git2::IndexAddOption::DISABLE_PATHSPEC_MATCH, None)?,
                Some(false) => index.add_path(&glib::path_from_bytes(p))?,
            }
        }
        index.write()
    })();
    staged.map_err(|e| git_error(&tr("Could not stage the files"), &e))
}

/// Unstage paths in the work tree at root, local or remote
pub fn git_unstage_paths(root: &[u8], paths: &[Vec<u8>]) -> Result<(), Error> {
    if paths.is_empty() {
        return Ok(());
    }
    if is_remote(root) {
        return run_remote(root, &git_unstage_remote_command(paths), None).map(|_| ());
    }
    let repo = open_repo(root)?;
    // No commit: out of the index
    let head = repo.revparse_single("HEAD^{commit}").ok();
    repo.reset_default(head.as_ref(), c_paths(paths)).map_err(|e| git_error(&tr("Could not unstage the files"), &e))
}

/// Discard the changes of paths not staged in the work tree at root, local
/// or remote
pub fn git_discard_paths(root: &[u8], paths: &[Vec<u8>]) -> Result<(), Error> {
    if paths.is_empty() {
        return Ok(());
    }
    if is_remote(root) {
        return run_remote(root, &git_discard_remote_command(paths), None).map(|_| ());
    }
    let repo = open_repo(root)?;
    let mut opts = git2::build::CheckoutBuilder::new();
    opts.force().disable_pathspec_match(true);
    for p in c_paths(paths) {
        opts.path(p);
    }
    repo.checkout_index(None, Some(&mut opts)).map_err(|e| git_error(&tr("Could not discard the changes"), &e))
}

/// A commit message as git keeps it: comments and trailing blanks out
/// (a message not valid UTF-8 made valid first)
pub fn git_stage_clean_message(text: &[u8]) -> Vec<u8> {
    let text = glib::until_nul(text);
    // git2 gives the message back as a String
    let valid = if glib::utf8_valid(text) { text.to_vec() } else { glib::make_valid(text) };
    git2::message_prettify(valid, git2::DEFAULT_COMMENT_CHAR).map(String::into_bytes).unwrap_or_default()
}

fn fail(message: CString) -> Result<Vec<u8>, Error> {
    Err(io_error(gio::IOErrorEnum::Failed, message.to_bytes()))
}

/// The commits of MERGE_HEAD
fn merge_head_ids(repo: &mut git2::Repository) -> Vec<git2::Oid> {
    let mut ids = Vec::new();
    let _ = repo.mergehead_foreach(|id| {
        ids.push(*id);
        true
    });
    ids
}

/// What commit_local() made: the short hash; merging: a merge is under
/// way, its MERGE_HEAD commits in merge_ids
fn commit_in(repo: &git2::Repository, message: &str, amend: bool, merging: bool, merge_ids: &[git2::Oid]) -> Result<Vec<u8>, Error> {
    let mut index = repo.index().map_err(|e| git_error(&tr("Could not read the index"), &e))?;
    if index.has_conflicts() {
        return fail(tr("Some files still have conflicts: stage them once resolved"));
    }
    let head = repo.revparse_single("HEAD^{commit}").ok().and_then(|o| o.into_commit().ok());
    if amend && head.is_none() {
        return fail(tr("There is no commit to amend"));
    }
    let tree_id = index.write_tree().map_err(|e| git_error(&tr("Could not write the tree"), &e))?;
    let tree = repo.find_tree(tree_id).map_err(|e| git_error(&tr("Could not write the tree"), &e))?;
    let unchanged = match &head {
        None => index.is_empty(),
        Some(h) => tree_id == h.tree_id(),
    };
    if !amend && !merging && unchanged {
        return fail(tr("Nothing is staged to commit"));
    }
    let Ok(sig) = repo.signature() else {
        return fail(tr("No identity: set user.name and user.email in the git configuration"));
    };
    let id = if let (true, Some(head)) = (amend, &head) {
        // The author and the parents of the commit amended are kept
        head.amend(Some("HEAD"), None, Some(&sig), None, Some(message), Some(&tree))
            .map_err(|e| git_error(&tr("Could not amend the commit"), &e))?
    } else {
        // The commits of MERGE_HEAD up to the first one not found
        let merged: Vec<git2::Commit> = merge_ids.iter().map_while(|&id| repo.find_commit(id).ok()).collect();
        let parents: Vec<&git2::Commit> = head.iter().chain(merged.iter()).collect();
        let id = repo.commit(Some("HEAD"), &sig, &sig, message, &tree, &parents)
            .map_err(|e| git_error(&tr("Could not commit"), &e))?;
        if merging {
            let _ = repo.cleanup_state();
        }
        id
    };
    Ok(match repo.find_object(id, Some(git2::ObjectType::Commit)) {
        Ok(made) => git_lib_object_short_id(&made),
        Err(_) => {
            let hex = id.to_string();
            hex.as_bytes()[..hex.len().min(7)].to_vec()
        }
    })
}

/// The local commit of git_commit_staged()
fn commit_local(root: &[u8], message: &[u8], amend: bool) -> Result<Vec<u8>, Error> {
    let mut repo = open_repo(root)?;
    // A message of git_stage_clean_message(): valid UTF-8
    let message = String::from_utf8_lossy(message);
    let merging = repo.state() == git2::RepositoryState::Merge;
    let merge_ids = if merging && !amend { merge_head_ids(&mut repo) } else { Vec::new() };
    commit_in(&repo, &message, amend, merging, &merge_ids)
}

/// Commit what is staged in the work tree at root (local or remote) with
/// message, or amend HEAD; the short hash made
pub fn git_commit_staged(root: &[u8], message: &[u8], amend: bool) -> Result<Vec<u8>, Error> {
    let clean = git_stage_clean_message(message);
    if clean.is_empty() {
        return Err(io_error(gio::IOErrorEnum::InvalidArgument, tr("Write a commit message").to_bytes()));
    }
    if is_remote(root) {
        let out = run_remote(root, &git_commit_remote_command(amend), Some(&clean))?;
        // hooks may print before the hash
        let last = match out.iter().rposition(|&c| c == b'\n') {
            Some(nl) => &out[nl + 1..],
            None => &out[..],
        };
        return Ok(last.to_vec());
    }
    commit_local(root, &clean, amend)
}

/// The message of HEAD in the work tree at root (local or remote), None
/// without one
pub fn git_head_message(root: &[u8]) -> Option<Vec<u8>> {
    if is_remote(root) {
        return run_remote(root, b"git log -1 --format=%B 2>/dev/null", None).ok().filter(|m| !m.is_empty());
    }
    let repo = git_lib_repo(root)?;
    let head = repo.revparse_single("HEAD^{commit}").ok()?.into_commit().ok()?;
    let msg = head.message_bytes();
    let end = msg.iter().rposition(|&c| !glib::is_space(c)).map_or(0, |e| e + 1);
    Some(msg[..end].to_vec())
}

// ---- On a worker thread ----

/// op (GIT_WRITE_...) on the work tree at root: "" or what it returns
fn write(root: &[u8], op: c_int, paths: &[Vec<u8>], message: &[u8]) -> Result<Vec<u8>, Error> {
    match op {
        WRITE_STAGE => git_stage_paths(root, paths).map(|_| Vec::new()),
        WRITE_UNSTAGE => git_unstage_paths(root, paths).map(|_| Vec::new()),
        WRITE_DISCARD => git_discard_paths(root, paths).map(|_| Vec::new()),
        WRITE_COMMIT | WRITE_AMEND => git_commit_staged(root, message, op == WRITE_AMEND),
        WRITE_HEAD_MESSAGE => Ok(git_head_message(root).unwrap_or_default()),
        _ => Err(io_error(gio::IOErrorEnum::Failed, tr("git failed").to_bytes())),
    }
}

/// Run op (GIT_WRITE_...) on the work tree at root on a worker thread, then
/// done on the main context with "" (stage, unstage, discard), the short
/// hash (commit, amend) or the message of HEAD; cancelled: a
/// G_IO_ERROR_CANCELLED error once the work is over
pub fn git_write_async(root: &[u8], op: c_int, paths: &[Vec<u8>], message: Option<&[u8]>,
                       cancel: Option<&gio::Cancellable>, done: impl FnOnce(Result<Vec<u8>, Error>) + 'static) {
    let (root, paths, message) = (root.to_vec(), paths.to_vec(), message.unwrap_or_default().to_vec());
    let cancel = cancel.cloned();
    crate::mainloop::run_in_thread(move || write(&root, op, &paths, &message), move |result| {
        match cancel.as_ref().map_or(Ok(()), |c| c.set_error_if_cancelled()) {
            Err(e) => done(Err(e)),
            Ok(()) => done(result),
        }
    });
}
