//! The writes of the Changes view of the Git tab (see git/git_stage.rs):
//! a local work tree through libgit2, a remote machine's by git run there

use crate::core::ssh_session::ssh_session_quote;
use crate::gettext::tr;
use crate::glib::{self, cstr, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};
use crate::core::vfs::{vfs_exec, vfs_is_remote};
use crate::git::git_lib::{git_lib_open_raw, git_lib_ready, git_lib_short_id};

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

use gtk4::gio::ffi::G_IO_ERROR_FAILED;
use gtk4::gio::ffi::G_IO_ERROR_NOT_FOUND;
use gtk4::gio::ffi::G_IO_ERROR_INVALID_ARGUMENT;

type AsyncReady = Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void)>;
type TaskThreadFunc = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void);
type MergeHeadCb = unsafe extern "C" fn(*const Oid, *mut c_void) -> c_int;

extern "C" {
    // vfs.rs, called by name (a test can replace them with -Wl,--wrap)
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn git_error_last() -> *const GitError;
    fn git_repository_free(repo: *mut Repo);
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
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_error_new_literal(domain: u32, code: c_int, message: *const c_char) -> *mut c_void;
    fn g_strchomp(s: *mut c_char) -> *mut c_char;
    fn g_strchug(s: *mut c_char) -> *mut c_char;
    fn g_strdupv(v: *const *mut c_char) -> *mut *mut c_char;
    fn g_bytes_new(data: *const c_void, size: usize) -> *mut c_void;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_task_new(source: *mut c_void, cancellable: *mut c_void, callback: AsyncReady, data: *mut c_void) -> *mut c_void;
    fn g_task_set_task_data(task: *mut c_void, data: *mut c_void, destroy: Option<unsafe extern "C" fn(*mut c_void)>);
    fn g_task_run_in_thread(task: *mut c_void, func: TaskThreadFunc);
    fn g_task_return_pointer(task: *mut c_void, result: *mut c_void, destroy: Option<unsafe extern "C" fn(*mut c_void)>);
    fn g_task_return_error(task: *mut c_void, error: *mut c_void);
    fn g_task_propagate_pointer(task: *mut c_void, error: *mut *mut c_void) -> *mut c_void;
    fn g_object_unref(object: *mut c_void);
}

unsafe fn set_error(error: *mut *mut c_void, code: c_int, message: &[u8]) {
    let m = glib::cstring(message);
    g_set_error_literal(error, g_io_error_quark(), code, m.as_ptr());
}

/// error set from libgit2's last error, prefixed by what failed
unsafe fn set_git_error(error: *mut *mut c_void, what: &CStr) {
    let e = git_error_last();
    let detail = if e.is_null() { None } else { cstr((*e).message).filter(|m| !m.is_empty()) };
    match detail {
        Some(m) => {
            let mut text = what.to_bytes().to_vec();
            text.extend_from_slice(b": ");
            text.extend_from_slice(m);
            set_error(error, G_IO_ERROR_FAILED, &text);
        }
        None => set_error(error, G_IO_ERROR_FAILED, what.to_bytes()),
    }
}

unsafe fn open_repo(root: *const c_char, error: *mut *mut c_void) -> *mut Repo {
    let repo = git_lib_open_raw(root);
    if repo.is_null() {
        set_error(error, G_IO_ERROR_NOT_FOUND, tr("Not a git work tree").to_bytes());
    }
    repo
}

/// The paths of a NULL-terminated array (none when NULL)
unsafe fn path_list(paths: *const *const c_char) -> Vec<*const c_char> {
    let mut out = Vec::new();
    if !paths.is_null() {
        let mut i = 0;
        while !(*paths.add(i)).is_null() {
            out.push(*paths.add(i));
            i += 1;
        }
    }
    out
}

// ---- Remote machines: git run there ----

/// "git <verb> -- 'a' 'b' 2>&1"
unsafe fn paths_command(verb: &[u8], paths: *const *const c_char) -> *mut c_char {
    let mut s = b"git ".to_vec();
    s.extend_from_slice(verb);
    s.extend_from_slice(b" --");
    for p in path_list(paths) {
        let q = ssh_session_quote(cstr(p).unwrap_or_default());
        s.push(b' ');
        s.extend_from_slice(&q);
    }
    s.extend_from_slice(b" 2>&1");
    glib::strdup(&s)
}

/// # Safety
/// `paths` is NULL or a NULL-terminated array of C strings
pub unsafe extern "C" fn git_stage_remote_command(paths: *const *const c_char) -> *mut c_char {
    paths_command(b"add -A", paths)
}

/// # Safety
/// `paths` is NULL or a NULL-terminated array of C strings
pub unsafe extern "C" fn git_unstage_remote_command(paths: *const *const c_char) -> *mut c_char {
    paths_command(b"reset -q", paths)
}

/// # Safety
/// `paths` is NULL or a NULL-terminated array of C strings
pub unsafe extern "C" fn git_discard_remote_command(paths: *const *const c_char) -> *mut c_char {
    paths_command(b"checkout -q", paths)
}

pub extern "C" fn git_commit_remote_command(amend: Gboolean) -> *mut c_char {
    let amend: &[u8] = if amend != 0 { b" --amend" } else { b"" };
    let mut s = b"git commit -q --cleanup=strip".to_vec();
    s.extend_from_slice(amend);
    s.extend_from_slice(b" -F - 2>&1 && git rev-parse --short HEAD");
    glib::strdup(&s)
}

/// g_strstrip(): leading and trailing ASCII blanks out, in place
unsafe fn strstrip(s: *mut c_char) -> *mut c_char {
    g_strchomp(g_strchug(s))
}

/// Run command at the remote root, input on its standard input: its output
/// (stripped), NULL with error (git's own message) when it failed
unsafe fn run_remote(root: *const c_char, command: *const c_char, input: *const c_char, error: *mut *mut c_void) -> *mut c_char {
    let mut status: c_int = 0;
    let mut out: *mut c_void = null_mut();
    let input = cstr(input);
    let bytes_in = match input {
        Some(i) => g_bytes_new(i.as_ptr().cast(), i.len()),
        None => null_mut(),
    };
    let ran = vfs_exec(root, command, bytes_in, null_mut(), &mut status, &mut out, error) != 0;
    if !bytes_in.is_null() {
        g_bytes_unref(bytes_in);
    }
    if !ran {
        return null_mut();
    }
    let mut len = 0usize;
    let data = if out.is_null() { null() } else { g_bytes_get_data(out, &mut len) };
    let text = if data.is_null() { glib::g_utf8_make_valid(c"".as_ptr(), 0) } else { glib::g_utf8_make_valid(data.cast(), len as isize) };
    strstrip(text);
    if !out.is_null() {
        g_bytes_unref(out);
    }
    if status != 0 {
        if *text != 0 {
            set_error(error, G_IO_ERROR_FAILED, CStr::from_ptr(text).to_bytes());
        } else {
            set_error(error, G_IO_ERROR_FAILED, tr("git failed on the remote machine").to_bytes());
        }
        glib::g_free(text.cast());
        return null_mut();
    }
    text
}

unsafe fn run_remote_paths(root: *const c_char, command: *mut c_char, error: *mut *mut c_void) -> Gboolean {
    let out = run_remote(root, command, null(), error);
    glib::g_free(command.cast());
    glib::g_free(out.cast());
    (!out.is_null()) as Gboolean
}

// ---- Local work trees: libgit2 ----

unsafe fn no_paths(paths: *const *const c_char) -> bool {
    paths.is_null() || (*paths).is_null()
}

/// # Safety
/// `root` is a C string; `paths` NULL or a NULL-terminated array of C
/// strings; `error` NULL or a GError location
pub unsafe extern "C" fn git_stage_paths(root: *const c_char, paths: *const *const c_char, error: *mut *mut c_void) -> Gboolean {
    if no_paths(paths) {
        return 1;
    }
    if vfs_is_remote(crate::glib::cstr(root).unwrap_or_default()) {
        return run_remote_paths(root, git_stage_remote_command(paths), error);
    }
    let repo = open_repo(root, error);
    if repo.is_null() {
        return 0;
    }
    let mut index: *mut Index = null_mut();
    let mut ok = git_repository_index(&mut index, repo) == 0;
    for p in path_list(paths) {
        if !ok {
            break;
        }
        let full = glib::take(g_build_filename(root, p, null::<c_char>())).unwrap_or_default();
        match std::fs::symlink_metadata(glib::path_from_bytes(&full)) {
            // Gone from the work tree: gone from the index (no entry is fine)
            Err(_) => {
                if git_index_remove_bypath(index, p) != 0 {
                    ok = false;
                }
            }
            Ok(m) if m.is_dir() => {
                let mut spec = glib::g_strdup(p);
                let arr = StrArray { strings: &mut spec, count: 1 };
                if git_index_add_all(index, &arr, INDEX_ADD_DISABLE_PATHSPEC_MATCH, null_mut(), null_mut()) != 0 {
                    ok = false;
                }
                glib::g_free(spec.cast());
            }
            Ok(_) => {
                if git_index_add_bypath(index, p) != 0 {
                    ok = false;
                }
            }
        }
    }
    if ok && git_index_write(index) != 0 {
        ok = false;
    }
    if !ok {
        set_git_error(error, &tr("Could not stage the files"));
    }
    git_index_free(index);
    git_repository_free(repo);
    ok as Gboolean
}

/// # Safety
/// As git_stage_paths()
pub unsafe extern "C" fn git_unstage_paths(root: *const c_char, paths: *const *const c_char, error: *mut *mut c_void) -> Gboolean {
    if no_paths(paths) {
        return 1;
    }
    if vfs_is_remote(crate::glib::cstr(root).unwrap_or_default()) {
        return run_remote_paths(root, git_unstage_remote_command(paths), error);
    }
    let repo = open_repo(root, error);
    if repo.is_null() {
        return 0;
    }
    let mut head: *mut Object = null_mut();
    if git_revparse_single(&mut head, repo, c"HEAD^{commit}".as_ptr()) != 0 {
        head = null_mut(); // no commit: out of the index
    }
    let arr = StrArray { strings: paths.cast_mut().cast(), count: path_list(paths).len() };
    let ok = git_reset_default(repo, head, &arr) == 0;
    if !ok {
        set_git_error(error, &tr("Could not unstage the files"));
    }
    git_object_free(head);
    git_repository_free(repo);
    ok as Gboolean
}

/// # Safety
/// As git_stage_paths()
pub unsafe extern "C" fn git_discard_paths(root: *const c_char, paths: *const *const c_char, error: *mut *mut c_void) -> Gboolean {
    if no_paths(paths) {
        return 1;
    }
    if vfs_is_remote(crate::glib::cstr(root).unwrap_or_default()) {
        return run_remote_paths(root, git_discard_remote_command(paths), error);
    }
    let repo = open_repo(root, error);
    if repo.is_null() {
        return 0;
    }
    let mut opts: CheckoutOptions = std::mem::zeroed();
    git_checkout_options_init(&mut opts, 1);
    opts.checkout_strategy = CHECKOUT_FORCE | CHECKOUT_DISABLE_PATHSPEC_MATCH;
    opts.paths.strings = paths.cast_mut().cast();
    opts.paths.count = path_list(paths).len();
    let ok = git_checkout_index(repo, null_mut(), &opts) == 0;
    if !ok {
        set_git_error(error, &tr("Could not discard the changes"));
    }
    git_repository_free(repo);
    ok as Gboolean
}

/// # Safety
/// `text` is NULL or a C string
pub unsafe extern "C" fn git_stage_clean_message(text: *const c_char) -> *mut c_char {
    let mut buf = GitBuf { ptr: null_mut(), reserved: 0, size: 0 };
    let text = if text.is_null() { c"".as_ptr() } else { text };
    git_lib_ready(); // it may be the first libgit2 call (it fails before the set-up)
    if git_message_prettify(&mut buf, text, 1, b'#' as c_char) != 0 {
        return glib::strdup(b"");
    }
    let out = glib::strdup(cstr(buf.ptr).unwrap_or_default());
    git_buf_dispose(&mut buf);
    out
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

/// What commit_local() made: the hash, or the error
unsafe fn commit_in(repo: *mut Repo, message: *const c_char, amend: bool, error: *mut *mut c_void, tree: &mut *mut Tree, sig: &mut *mut Signature, head_obj: &mut *mut Object, index: &mut *mut Index, mp: &mut MergeParents) -> *mut c_char {
    if git_repository_index(index, repo) != 0 {
        set_git_error(error, &tr("Could not read the index"));
        return null_mut();
    }
    if git_index_has_conflicts(*index) != 0 {
        set_error(error, G_IO_ERROR_FAILED, tr("Some files still have conflicts: stage them once resolved").to_bytes());
        return null_mut();
    }
    let mut head: *mut Object = null_mut();
    if git_revparse_single(head_obj, repo, c"HEAD^{commit}".as_ptr()) == 0 {
        head = *head_obj;
    }
    if amend && head.is_null() {
        set_error(error, G_IO_ERROR_FAILED, tr("There is no commit to amend").to_bytes());
        return null_mut();
    }
    let mut tree_id = Oid { id: [0; 20] };
    if git_index_write_tree(&mut tree_id, *index) != 0 || git_tree_lookup(tree, repo, &tree_id) != 0 {
        set_git_error(error, &tr("Could not write the tree"));
        return null_mut();
    }
    let merging = git_repository_state(repo) == REPOSITORY_STATE_MERGE;
    let unchanged = if head.is_null() { git_index_entrycount(*index) == 0 } else { git_oid_equal(&tree_id, git_commit_tree_id(head)) != 0 };
    if !amend && !merging && unchanged {
        set_error(error, G_IO_ERROR_FAILED, tr("Nothing is staged to commit").to_bytes());
        return null_mut();
    }
    if git_signature_default(sig, repo) != 0 {
        set_error(error, G_IO_ERROR_FAILED, tr("No identity: set user.name and user.email in the git configuration").to_bytes());
        return null_mut();
    }
    let mut id = Oid { id: [0; 20] };
    if amend {
        // The author and the parents of the commit amended are kept
        if git_commit_amend(&mut id, head, c"HEAD".as_ptr(), null(), *sig, null(), message, *tree) != 0 {
            set_git_error(error, &tr("Could not amend the commit"));
            return null_mut();
        }
    } else {
        if !head.is_null() {
            let mut own: *mut Object = null_mut();
            git_commit_dup(&mut own, head);
            mp.parents.push(own);
        }
        if merging {
            git_repository_mergehead_foreach(repo, add_merge_head, (mp as *mut MergeParents).cast());
        }
        let parents: Vec<*const Object> = mp.parents.iter().map(|&p| p.cast_const()).collect();
        if git_commit_create(&mut id, repo, c"HEAD".as_ptr(), *sig, *sig, null(), message, *tree, parents.len(), parents.as_ptr()) != 0 {
            set_git_error(error, &tr("Could not commit"));
            return null_mut();
        }
        if merging {
            git_repository_state_cleanup(repo);
        }
    }
    let mut made: *mut Object = null_mut();
    if git_object_lookup(&mut made, repo, &id, OBJECT_COMMIT) == 0 {
        let result = glib::strdup(&git_lib_short_id(made));
        git_object_free(made);
        result
    } else {
        let mut hex = [0 as c_char; 41];
        git_oid_tostr(hex.as_mut_ptr(), hex.len(), &id);
        let hex = CStr::from_ptr(hex.as_ptr()).to_bytes();
        glib::strdup(&hex[..hex.len().min(7)])
    }
}

/// The local commit of git_commit_staged()
unsafe fn commit_local(root: *const c_char, message: *const c_char, amend: bool, error: *mut *mut c_void) -> *mut c_char {
    let repo = open_repo(root, error);
    if repo.is_null() {
        return null_mut();
    }
    let mut index: *mut Index = null_mut();
    let mut tree: *mut Tree = null_mut();
    let mut sig: *mut Signature = null_mut();
    let mut head_obj: *mut Object = null_mut();
    let mut mp = MergeParents { repo, parents: Vec::new() };
    let result = commit_in(repo, message, amend, error, &mut tree, &mut sig, &mut head_obj, &mut index, &mut mp);
    for p in mp.parents {
        git_commit_free(p);
    }
    git_signature_free(sig);
    git_tree_free(tree);
    git_object_free(head_obj);
    git_index_free(index);
    git_repository_free(repo);
    result
}

/// # Safety
/// `root` is a C string; `message` NULL or a C string; `error` NULL or a
/// GError location
pub unsafe extern "C" fn git_commit_staged(root: *const c_char, message: *const c_char, amend: Gboolean, error: *mut *mut c_void) -> *mut c_char {
    let clean = git_stage_clean_message(message);
    if *clean == 0 {
        glib::g_free(clean.cast());
        set_error(error, G_IO_ERROR_INVALID_ARGUMENT, tr("Write a commit message").to_bytes());
        return null_mut();
    }
    let mut result = null_mut();
    if vfs_is_remote(crate::glib::cstr(root).unwrap_or_default()) {
        let command = git_commit_remote_command(amend);
        let out = run_remote(root, command, clean, error);
        glib::g_free(command.cast());
        if !out.is_null() {
            let text = CStr::from_ptr(out).to_bytes();
            // hooks may print before the hash
            let last = match text.iter().rposition(|&c| c == b'\n') {
                Some(nl) => &text[nl + 1..],
                None => text,
            };
            result = glib::strdup(last);
            glib::g_free(out.cast());
        }
    } else {
        result = commit_local(root, clean, amend != 0, error);
    }
    glib::g_free(clean.cast());
    result
}

/// # Safety
/// `root` is a C string
pub unsafe extern "C" fn git_head_message(root: *const c_char) -> *mut c_char {
    if vfs_is_remote(crate::glib::cstr(root).unwrap_or_default()) {
        let mut out = run_remote(root, c"git log -1 --format=%B 2>/dev/null".as_ptr(), null(), null_mut());
        if !out.is_null() && *out == 0 {
            glib::g_free(out.cast());
            out = null_mut();
        }
        return out;
    }
    let repo = git_lib_open_raw(root);
    if repo.is_null() {
        return null_mut();
    }
    let mut msg = null_mut();
    let mut head: *mut Object = null_mut();
    if git_revparse_single(&mut head, repo, c"HEAD^{commit}".as_ptr()) == 0 {
        msg = glib::g_strdup(git_commit_message(head));
        g_strchomp(msg);
        git_object_free(head);
    }
    git_repository_free(repo);
    msg
}

// ---- On a worker thread ----

struct WriteTask {
    root: *mut c_char,
    op: c_int,
    paths: *mut *mut c_char,
    message: *mut c_char,
}

unsafe extern "C" fn write_task_free(data: *mut c_void) {
    let t = Box::from_raw(data.cast::<WriteTask>());
    glib::g_free(t.root.cast());
    glib::g_strfreev_notify(t.paths.cast());
    glib::g_free(t.message.cast());
}

unsafe extern "C" fn write_thread(task: *mut c_void, _source: *mut c_void, data: *mut c_void, _cancel: *mut c_void) {
    let t = &*data.cast::<WriteTask>();
    let paths = t.paths.cast_const().cast::<*const c_char>();
    let mut error: *mut c_void = null_mut();
    let mut result: *mut c_char = null_mut();
    let empty = || glib::strdup(b"");
    match t.op {
        WRITE_STAGE => {
            if git_stage_paths(t.root, paths, &mut error) != 0 {
                result = empty();
            }
        }
        WRITE_UNSTAGE => {
            if git_unstage_paths(t.root, paths, &mut error) != 0 {
                result = empty();
            }
        }
        WRITE_DISCARD => {
            if git_discard_paths(t.root, paths, &mut error) != 0 {
                result = empty();
            }
        }
        WRITE_COMMIT | WRITE_AMEND => result = git_commit_staged(t.root, t.message, (t.op == WRITE_AMEND) as Gboolean, &mut error),
        WRITE_HEAD_MESSAGE => {
            result = git_head_message(t.root);
            if result.is_null() {
                result = empty();
            }
        }
        _ => {}
    }
    if !result.is_null() {
        g_task_return_pointer(task, result.cast(), Some(glib::g_free));
    } else {
        if error.is_null() {
            error = g_error_new_literal(g_io_error_quark(), G_IO_ERROR_FAILED, tr("git failed").as_ptr());
        }
        g_task_return_error(task, error);
    }
}

/// # Safety
/// `root` is a C string; `paths` NULL or a NULL-terminated array of C
/// strings; `message` NULL or a C string; `cancel` NULL or a GCancellable
pub unsafe extern "C" fn git_write_async(root: *const c_char, op: c_int, paths: *const *const c_char, message: *const c_char, cancel: *mut c_void, callback: AsyncReady, data: *mut c_void) {
    let t = Box::new(WriteTask { root: glib::g_strdup(root), op, paths: g_strdupv(paths.cast()), message: glib::g_strdup(message) });
    let task = g_task_new(null_mut(), cancel, callback, data);
    g_task_set_task_data(task, Box::into_raw(t).cast(), Some(write_task_free));
    g_task_run_in_thread(task, write_thread);
    g_object_unref(task);
}

/// # Safety
/// `res` is the GTask of git_write_async(); `error` NULL or a GError location
pub unsafe extern "C" fn git_write_finish(res: *mut c_void, error: *mut *mut c_void) -> *mut c_char {
    g_task_propagate_pointer(res, error).cast()
}
