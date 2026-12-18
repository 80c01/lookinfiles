//! The writes of the Changes view of the Git tab (see git/git_stage.rs):
//! a local work tree through libgit2, a remote machine's by git run there

use crate::core::ssh_session::ssh_session_quote;
use crate::core::vfs::{vfs_exec, vfs_is_remote};
use crate::gettext::tr;
use crate::git::git_lib::{git_lib_open, git_lib_ready, git_lib_short_id, GitRepo};
use crate::glib::{self, cstr};
use gtk4::gio;
use gtk4::glib::translate::from_glib_full;
use gtk4::glib::Error;
use gtk4::prelude::CancellableExtManual;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::{null, null_mut};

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

// libgit2 (git2.h, checked against libgit2 1.9 with offsetof)
type Repo = c_void;
type Index = c_void;
type Object = c_void;
type Tree = c_void;
type Signature = c_void;

#[repr(C)]
struct Oid {
    id: [u8; 20],
}

#[repr(C)]
struct StrArray {
    strings: *mut *mut c_char,
    count: usize,
}

#[repr(C)]
struct GitBuf {
    ptr: *mut c_char,
    reserved: usize,
    size: usize,
}

#[repr(C)]
struct GitError {
    message: *mut c_char,
    klass: c_int,
}

#[repr(C)]
struct CheckoutOptions {
    version: c_uint,
    checkout_strategy: c_uint,
    disable_filters: c_int,
    dir_mode: c_uint,
    file_mode: c_uint,
    file_open_flags: c_int,
    notify_flags: c_uint,
    notify_cb: *mut c_void,
    notify_payload: *mut c_void,
    progress_cb: *mut c_void,
    progress_payload: *mut c_void,
    paths: StrArray,
    baseline: *mut Tree,
    baseline_index: *mut Index,
    target_directory: *const c_char,
    ancestor_label: *const c_char,
    our_label: *const c_char,
    their_label: *const c_char,
    perfdata_cb: *mut c_void,
    perfdata_payload: *mut c_void,
}

const INDEX_ADD_DISABLE_PATHSPEC_MATCH: c_uint = 0x2;
const CHECKOUT_FORCE: c_uint = 0x2;
const CHECKOUT_DISABLE_PATHSPEC_MATCH: c_uint = 0x2000;
const REPOSITORY_STATE_MERGE: c_int = 1;
const OBJECT_COMMIT: c_int = 1;

type MergeHeadCb = unsafe extern "C" fn(*const Oid, *mut c_void) -> c_int;

extern "C" {
    fn git_error_last() -> *const GitError;
    fn git_repository_index(out: *mut *mut Index, repo: *mut Repo) -> c_int;
    fn git_repository_state(repo: *mut Repo) -> c_int;
    fn git_repository_state_cleanup(repo: *mut Repo) -> c_int;
    fn git_repository_mergehead_foreach(repo: *mut Repo, callback: MergeHeadCb, payload: *mut c_void) -> c_int;
    fn git_index_free(index: *mut Index);
    fn git_index_remove_bypath(index: *mut Index, path: *const c_char) -> c_int;
    fn git_index_add_bypath(index: *mut Index, path: *const c_char) -> c_int;
    fn git_index_add_all(index: *mut Index, pathspec: *const StrArray, flags: c_uint, callback: *mut c_void, payload: *mut c_void) -> c_int;
    fn git_index_write(index: *mut Index) -> c_int;
    fn git_index_has_conflicts(index: *const Index) -> c_int;
    fn git_index_write_tree(out: *mut Oid, index: *mut Index) -> c_int;
    fn git_index_entrycount(index: *const Index) -> usize;
    fn git_revparse_single(out: *mut *mut c_void, repo: *mut Repo, spec: *const c_char) -> c_int;
    fn git_object_free(object: *mut c_void);
    fn git_object_lookup(out: *mut *mut Object, repo: *mut Repo, id: *const Oid, type_: c_int) -> c_int;
    fn git_reset_default(repo: *mut Repo, target: *const Object, pathspecs: *const StrArray) -> c_int;
    fn git_checkout_options_init(opts: *mut CheckoutOptions, version: c_uint) -> c_int;
    fn git_checkout_index(repo: *mut Repo, index: *mut Index, opts: *const CheckoutOptions) -> c_int;
    fn git_message_prettify(out: *mut GitBuf, message: *const c_char, strip_comments: c_int, comment_char: c_char) -> c_int;
    fn git_buf_dispose(buffer: *mut GitBuf);
    fn git_commit_lookup(out: *mut *mut Object, repo: *mut Repo, id: *const Oid) -> c_int;
    fn git_commit_free(commit: *mut Object);
    fn git_commit_dup(out: *mut *mut Object, source: *mut Object) -> c_int;
    fn git_commit_tree_id(commit: *const Object) -> *const Oid;
    fn git_commit_message(commit: *const Object) -> *const c_char;
    fn git_commit_amend(id: *mut Oid, commit_to_amend: *const Object, update_ref: *const c_char, author: *const Signature, committer: *const Signature, message_encoding: *const c_char, message: *const c_char, tree: *const Tree) -> c_int;
    fn git_commit_create(id: *mut Oid, repo: *mut Repo, update_ref: *const c_char, author: *const Signature, committer: *const Signature, message_encoding: *const c_char, message: *const c_char, tree: *const Tree, parent_count: usize, parents: *const *const Object) -> c_int;
    fn git_tree_lookup(out: *mut *mut Tree, repo: *mut Repo, id: *const Oid) -> c_int;
    fn git_tree_free(tree: *mut Tree);
    fn git_signature_default(out: *mut *mut Signature, repo: *mut Repo) -> c_int;
    fn git_signature_free(sig: *mut Signature);
    fn git_oid_equal(a: *const Oid, b: *const Oid) -> c_int;
    fn git_oid_tostr(out: *mut c_char, n: usize, id: *const Oid) -> *mut c_char;
    fn g_bytes_new(data: *const c_void, size: usize) -> *mut c_void;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
}

/// An error of GIO's domain
fn io_error(code: gio::IOErrorEnum, message: &[u8]) -> Error {
    Error::new(code, &String::from_utf8_lossy(message))
}

/// libgit2's last error, prefixed by what failed
fn git_error(what: &CStr) -> Error {
    // SAFETY: NULL or libgit2's error of this thread, read at once
    let detail = unsafe {
        let e = git_error_last();
        if e.is_null() { None } else { cstr((*e).message).filter(|m| !m.is_empty()).map(<[u8]>::to_vec) }
    };
    match detail {
        Some(m) => io_error(gio::IOErrorEnum::Failed, &[what.to_bytes(), b": ", &m].concat()),
        None => io_error(gio::IOErrorEnum::Failed, what.to_bytes()),
    }
}

fn open_repo(root: &[u8]) -> Result<GitRepo, Error> {
    git_lib_open(root).ok_or_else(|| io_error(gio::IOErrorEnum::NotFound, tr("Not a git work tree").to_bytes()))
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


/// Run command at the remote root, input on its standard input: its output
/// (valid UTF-8, stripped), else git's own message
fn run_remote(root: &[u8], command: &[u8], input: Option<&[u8]>) -> Result<Vec<u8>, Error> {
    let (root, command) = (glib::cstring(root), glib::cstring(command));
    let mut status: c_int = 0;
    let mut out: *mut c_void = null_mut();
    let mut error: *mut c_void = null_mut();
    // SAFETY: C strings, NULL or new bytes, the locations written; the
    // bytes and the error taken over
    let output = unsafe {
        let bytes_in = match input {
            Some(i) => g_bytes_new(i.as_ptr().cast(), i.len()),
            None => null_mut(),
        };
        let ran = vfs_exec(root.as_ptr(), command.as_ptr(), bytes_in, null_mut(), &mut status, &mut out, &mut error) != 0;
        if !bytes_in.is_null() {
            g_bytes_unref(bytes_in);
        }
        if !ran {
            return Err(if error.is_null() {
                io_error(gio::IOErrorEnum::Failed, tr("git failed").to_bytes())
            } else {
                from_glib_full(error.cast::<gtk4::glib::ffi::GError>())
            });
        }
        let mut len = 0usize;
        let data = if out.is_null() { null() } else { g_bytes_get_data(out, &mut len) };
        let output = if data.is_null() || len == 0 { Vec::new() } else { std::slice::from_raw_parts(data.cast::<u8>(), len).to_vec() };
        if !out.is_null() {
            g_bytes_unref(out);
        }
        output
    };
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

/// The paths as C strings
fn c_paths(paths: &[Vec<u8>]) -> Vec<CString> {
    paths.iter().map(|p| glib::cstring(p)).collect()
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
    let found: Vec<(CString, Option<bool>)> = paths.iter().map(|p| {
        let full = glib::build_filename(root, p);
        let is_dir = std::fs::symlink_metadata(glib::path_from_bytes(&full)).ok().map(|m| m.is_dir());
        (glib::cstring(p), is_dir)
    }).collect();
    // SAFETY: the repository opened; C strings; the index freed here
    unsafe {
        let mut index: *mut Index = null_mut();
        let mut ok = git_repository_index(&mut index, repo.as_raw()) == 0;
        for (p, is_dir) in &found {
            if !ok {
                break;
            }
            match is_dir {
                // Gone from the work tree: gone from the index (no entry is fine)
                None => ok = git_index_remove_bypath(index, p.as_ptr()) == 0,
                Some(true) => {
                    let mut spec = p.as_ptr().cast_mut();
                    let arr = StrArray { strings: &mut spec, count: 1 };
                    ok = git_index_add_all(index, &arr, INDEX_ADD_DISABLE_PATHSPEC_MATCH, null_mut(), null_mut()) == 0;
                }
                Some(false) => ok = git_index_add_bypath(index, p.as_ptr()) == 0,
            }
        }
        ok = ok && git_index_write(index) == 0;
        let result = if ok { Ok(()) } else { Err(git_error(&tr("Could not stage the files"))) };
        git_index_free(index);
        result
    }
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
    let c = c_paths(paths);
    let mut ptrs: Vec<*mut c_char> = c.iter().map(|p| p.as_ptr().cast_mut()).collect();
    // SAFETY: the repository opened; C strings, read only; HEAD freed here
    unsafe {
        let mut head: *mut Object = null_mut();
        if git_revparse_single(&mut head, repo.as_raw(), c"HEAD^{commit}".as_ptr()) != 0 {
            head = null_mut(); // no commit: out of the index
        }
        let arr = StrArray { strings: ptrs.as_mut_ptr(), count: ptrs.len() };
        let ok = git_reset_default(repo.as_raw(), head, &arr) == 0;
        let result = if ok { Ok(()) } else { Err(git_error(&tr("Could not unstage the files"))) };
        git_object_free(head);
        result
    }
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
    let c = c_paths(paths);
    let mut ptrs: Vec<*mut c_char> = c.iter().map(|p| p.as_ptr().cast_mut()).collect();
    // SAFETY: the repository opened; options of libgit2's layout; C
    // strings, read only
    unsafe {
        let mut opts: CheckoutOptions = std::mem::zeroed();
        git_checkout_options_init(&mut opts, 1);
        opts.checkout_strategy = CHECKOUT_FORCE | CHECKOUT_DISABLE_PATHSPEC_MATCH;
        opts.paths.strings = ptrs.as_mut_ptr();
        opts.paths.count = ptrs.len();
        if git_checkout_index(repo.as_raw(), null_mut(), &opts) == 0 {
            Ok(())
        } else {
            Err(git_error(&tr("Could not discard the changes")))
        }
    }
}

/// A commit message as git keeps it: comments and trailing blanks out
pub fn git_stage_clean_message(text: &[u8]) -> Vec<u8> {
    let text = glib::cstring(text);
    git_lib_ready(); // it may be the first libgit2 call (it fails before the set-up)
    let mut buf = GitBuf { ptr: null_mut(), reserved: 0, size: 0 };
    // SAFETY: a C string, a buffer of libgit2 disposed here
    unsafe {
        if git_message_prettify(&mut buf, text.as_ptr(), 1, b'#' as c_char) != 0 {
            return Vec::new();
        }
        let out = cstr(buf.ptr).unwrap_or_default().to_vec();
        git_buf_dispose(&mut buf);
        out
    }
}

struct MergeParents {
    repo: *mut Repo,
    parents: Vec<*mut Object>, // owned
}

unsafe extern "C" fn add_merge_head(oid: *const Oid, data: *mut c_void) -> c_int {
    let mp = &mut *data.cast::<MergeParents>();
    let mut c: *mut Object = null_mut();
    if git_commit_lookup(&mut c, mp.repo, oid) != 0 {
        return -1;
    }
    mp.parents.push(c);
    0
}

/// The objects of a commit, freed by Drop
struct CommitParts {
    index: *mut Index,
    tree: *mut Tree,
    sig: *mut Signature,
    head_obj: *mut Object,
    mp: MergeParents,
}

impl Drop for CommitParts {
    fn drop(&mut self) {
        // SAFETY: NULL or objects of libgit2 owned here
        unsafe {
            for &p in &self.mp.parents {
                git_commit_free(p);
            }
            git_signature_free(self.sig);
            git_tree_free(self.tree);
            git_object_free(self.head_obj);
            git_index_free(self.index);
        }
    }
}

fn fail(message: CString) -> Result<Vec<u8>, Error> {
    Err(io_error(gio::IOErrorEnum::Failed, message.to_bytes()))
}

/// What commit_local() made: the short hash
unsafe fn commit_in(repo: *mut Repo, message: &CStr, amend: bool, cp: &mut CommitParts) -> Result<Vec<u8>, Error> {
    if git_repository_index(&mut cp.index, repo) != 0 {
        return Err(git_error(&tr("Could not read the index")));
    }
    if git_index_has_conflicts(cp.index) != 0 {
        return fail(tr("Some files still have conflicts: stage them once resolved"));
    }
    let mut head: *mut Object = null_mut();
    if git_revparse_single(&mut cp.head_obj, repo, c"HEAD^{commit}".as_ptr()) == 0 {
        head = cp.head_obj;
    }
    if amend && head.is_null() {
        return fail(tr("There is no commit to amend"));
    }
    let mut tree_id = Oid { id: [0; 20] };
    if git_index_write_tree(&mut tree_id, cp.index) != 0 || git_tree_lookup(&mut cp.tree, repo, &tree_id) != 0 {
        return Err(git_error(&tr("Could not write the tree")));
    }
    let merging = git_repository_state(repo) == REPOSITORY_STATE_MERGE;
    let unchanged = if head.is_null() { git_index_entrycount(cp.index) == 0 } else { git_oid_equal(&tree_id, git_commit_tree_id(head)) != 0 };
    if !amend && !merging && unchanged {
        return fail(tr("Nothing is staged to commit"));
    }
    if git_signature_default(&mut cp.sig, repo) != 0 {
        return fail(tr("No identity: set user.name and user.email in the git configuration"));
    }
    let mut id = Oid { id: [0; 20] };
    if amend {
        // The author and the parents of the commit amended are kept
        if git_commit_amend(&mut id, head, c"HEAD".as_ptr(), null(), cp.sig, null(), message.as_ptr(), cp.tree) != 0 {
            return Err(git_error(&tr("Could not amend the commit")));
        }
    } else {
        if !head.is_null() {
            let mut own: *mut Object = null_mut();
            git_commit_dup(&mut own, head);
            cp.mp.parents.push(own);
        }
        if merging {
            git_repository_mergehead_foreach(repo, add_merge_head, (&mut cp.mp as *mut MergeParents).cast());
        }
        let parents: Vec<*const Object> = cp.mp.parents.iter().map(|&p| p.cast_const()).collect();
        if git_commit_create(&mut id, repo, c"HEAD".as_ptr(), cp.sig, cp.sig, null(), message.as_ptr(), cp.tree,
                             parents.len(), parents.as_ptr()) != 0 {
            return Err(git_error(&tr("Could not commit")));
        }
        if merging {
            git_repository_state_cleanup(repo);
        }
    }
    let mut made: *mut Object = null_mut();
    if git_object_lookup(&mut made, repo, &id, OBJECT_COMMIT) == 0 {
        let result = git_lib_short_id(made);
        git_object_free(made);
        Ok(result)
    } else {
        let mut hex = [0 as c_char; 41];
        git_oid_tostr(hex.as_mut_ptr(), hex.len(), &id);
        let hex = CStr::from_ptr(hex.as_ptr()).to_bytes();
        Ok(hex[..hex.len().min(7)].to_vec())
    }
}

/// The local commit of git_commit_staged()
fn commit_local(root: &[u8], message: &[u8], amend: bool) -> Result<Vec<u8>, Error> {
    let repo = open_repo(root)?;
    let message = glib::cstring(message);
    let mut cp = CommitParts { index: null_mut(), tree: null_mut(), sig: null_mut(), head_obj: null_mut(),
                               mp: MergeParents { repo: repo.as_raw(), parents: Vec::new() } };
    // SAFETY: the repository opened, kept until the parts are freed
    let result = unsafe { commit_in(repo.as_raw(), &message, amend, &mut cp) };
    drop(cp);
    result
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
    let repo = git_lib_open(root)?;
    // SAFETY: the repository opened; HEAD freed here
    unsafe {
        let mut head: *mut Object = null_mut();
        if git_revparse_single(&mut head, repo.as_raw(), c"HEAD^{commit}".as_ptr()) != 0 {
            return None;
        }
        let msg = cstr(git_commit_message(head)).unwrap_or_default();
        let end = msg.iter().rposition(|&c| !glib::is_space(c)).map_or(0, |e| e + 1);
        let msg = msg[..end].to_vec();
        git_object_free(head);
        Some(msg)
    }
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
