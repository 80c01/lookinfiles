//! git_stage: each case works in a fresh temporary repository made with
//! libgit2 (no git program needed); the changes are checked with
//! git_worktree.

use crate::support::{borrowed, cstr, owned, tmp_dir, CStrv, Suite};
use glib::ffi as gffi;
use gtk4::gio::ffi as gio;
use lookin::git::git_stage::*;
use lookin::git::git_worktree::{git_count_changes, git_read_changes, GitChange};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::path::PathBuf;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "git_stage",
    display: false,
    cases: &[
        ("first_commit", first_commit),
        ("stage_unstage_discard", stage_unstage_discard),
        ("commit_errors", commit_errors),
        ("amend", amend),
        ("async", async_writes),
        ("no_identity", no_identity),
        ("clean_message", clean_message),
        ("clean_message_first", clean_message_first),
        ("remote_commands", remote_commands),
    ],
    ..Suite::BASE
};

// GitChangeGroup (git_worktree.h)
const GIT_CHANGE_STAGED: c_int = 0;
const GIT_CHANGE_UNSTAGED: c_int = 1;
const GIT_CHANGE_UNTRACKED: c_int = 2;
// GitWriteOp (git_stage.h)
const GIT_WRITE_STAGE: c_int = 0;
const GIT_WRITE_COMMIT: c_int = 3;
const GIT_WRITE_HEAD_MESSAGE: c_int = 5;

// libgit2 (git2.h)
const GIT_OPT_SET_SEARCH_PATH: c_int = 5;
const GIT_CONFIG_LEVEL_SYSTEM: c_int = 2;
const GIT_CONFIG_LEVEL_XDG: c_int = 3;
const GIT_CONFIG_LEVEL_GLOBAL: c_int = 4;
const GIT_CONFIG_LEVEL_LOCAL: c_int = 5;
extern "C" {
    fn git_libgit2_init() -> c_int;
    fn git_libgit2_shutdown() -> c_int;
    fn git_libgit2_opts(option: c_int, ...) -> c_int;
    fn git_repository_init(out: *mut *mut c_void, path: *const c_char, is_bare: c_uint) -> c_int;
    fn git_repository_free(repo: *mut c_void);
    fn git_repository_config(out: *mut *mut c_void, repo: *mut c_void) -> c_int;
    fn git_config_open_level(out: *mut *mut c_void, parent: *const c_void, level: c_int) -> c_int;
    fn git_config_set_string(cfg: *mut c_void, name: *const c_char, value: *const c_char) -> c_int;
    fn git_config_free(cfg: *mut c_void);
    fn git_revparse_single(out: *mut *mut c_void, repo: *mut c_void, spec: *const c_char) -> c_int;
    fn git_object_free(object: *mut c_void);
    fn git_commit_parentcount(commit: *const c_void) -> c_uint;
    fn git_commit_parent(out: *mut *mut c_void, commit: *const c_void, n: c_uint) -> c_int;
    fn git_commit_message(commit: *const c_void) -> *const c_char;
    fn git_commit_free(commit: *mut c_void);
}

struct Fixture {
    dir: PathBuf,
    repo: *mut c_void,
}

impl Fixture {
    fn put(&self, rel: &str, text: &str) {
        let full = self.dir.join(rel);
        assert!(std::fs::create_dir_all(full.parent().unwrap()).is_ok());
        assert!(std::fs::write(&full, text).is_ok());
    }

    fn get(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.join(rel)).ok()
    }

    fn drop_file(&self, rel: &str) {
        assert!(std::fs::remove_file(self.dir.join(rel)).is_ok());
    }

    fn root(&self) -> std::ffi::CString {
        cstr(self.dir.to_str().unwrap())
    }
}

/// The setup; identity: the user named in the repository's configuration
/// (the C test's data NULL)
fn fixture_setup(identity: bool) -> Fixture {
    // SAFETY: no precondition
    unsafe { git_libgit2_init() };
    let tmp = tmp_dir("git_stage_test_XXXXXX");
    let t = cstr(tmp.to_str().unwrap());
    // SAFETY: a C string; the path owned
    let dir = PathBuf::from(unsafe { owned(gffi::g_canonicalize_filename(t.as_ptr(), null())) }.unwrap());
    let d = cstr(dir.to_str().unwrap());
    let mut repo = null_mut();
    // SAFETY: libgit2 initialized, a C string; the configurations freed here
    unsafe {
        assert_eq!(git_repository_init(&mut repo, d.as_ptr(), 0), 0);
        if identity {
            let mut cfg = null_mut();
            assert_eq!(git_repository_config(&mut cfg, repo), 0);
            let mut local = null_mut();
            assert_eq!(git_config_open_level(&mut local, cfg, GIT_CONFIG_LEVEL_LOCAL), 0);
            assert_eq!(git_config_set_string(local, c"user.name".as_ptr(), c"Tester".as_ptr()), 0);
            assert_eq!(git_config_set_string(local, c"user.email".as_ptr(), c"tester@example.com".as_ptr()), 0);
            git_config_free(local);
            git_config_free(cfg);
        }
    }
    Fixture { dir, repo }
}

fn fixture_teardown(fx: Fixture) {
    // SAFETY: the fixture's repository, not used after
    unsafe { git_repository_free(fx.repo) };
    let _ = std::fs::remove_dir_all(&fx.dir);
    // SAFETY: paired with the init of the setup
    unsafe { git_libgit2_shutdown() };
}

/// How many changes of group path has (0 or 1)
fn in_group(fx: &Fixture, path: &str, group: c_int) -> i32 {
    let r = fx.root();
    // SAFETY: a C string; the changes released here
    unsafe {
        let changes = git_read_changes(r.as_ptr(), 0, null_mut(), null_mut());
        assert!(!changes.is_null());
        let mut n = 0;
        for i in 0..(*changes).len as usize {
            let c = &*(*(*changes).pdata.add(i) as *const GitChange);
            if c.group == group && borrowed(c.path) == Some(path) {
                n += 1;
            }
        }
        gffi::g_ptr_array_unref(changes.cast());
        n
    }
}

fn n_changes(fx: &Fixture) -> c_int {
    let r = fx.root();
    // SAFETY: a C string
    unsafe { git_count_changes(r.as_ptr(), null_mut()) }
}

/// A GError of the calls, checked and cleared by the case
struct Error(*mut gffi::GError);

impl Error {
    fn new() -> Self {
        Error(null_mut())
    }

    fn out(&mut self) -> *mut *mut c_void {
        (&mut self.0 as *mut *mut gffi::GError).cast()
    }

    #[track_caller]
    fn assert_none(&self) {
        // SAFETY: NULL or a GError
        assert!(self.0.is_null(), "{:?}", unsafe { self.0.as_ref().and_then(|e| borrowed(e.message)) });
    }

    /// g_assert_error(): domain, code
    #[track_caller]
    fn assert_is(&self, domain: gffi::GQuark, code: c_int) {
        assert!(!self.0.is_null());
        // SAFETY: a GError
        unsafe {
            assert_eq!((*self.0).domain, domain);
            assert_eq!((*self.0).code, code);
        }
    }

    fn message(&self) -> &str {
        // SAFETY: a GError
        unsafe { borrowed((*self.0).message) }.unwrap()
    }

    fn clear(&mut self) {
        // SAFETY: NULL or a GError
        unsafe { gffi::g_clear_error(&mut self.0) };
    }
}

fn stage(fx: &Fixture, paths: &CStrv, error: &mut Error) -> bool {
    let r = fx.root();
    // SAFETY: a C string, a NULL-ended vector, an error location
    unsafe { git_stage_paths(r.as_ptr(), paths.as_ptr(), error.out()) != 0 }
}

fn unstage(fx: &Fixture, paths: &CStrv, error: &mut Error) -> bool {
    let r = fx.root();
    // SAFETY: as stage()
    unsafe { git_unstage_paths(r.as_ptr(), paths.as_ptr(), error.out()) != 0 }
}

fn discard(fx: &Fixture, paths: &CStrv, error: &mut Error) -> bool {
    let r = fx.root();
    // SAFETY: as stage()
    unsafe { git_discard_paths(r.as_ptr(), paths.as_ptr(), error.out()) != 0 }
}

fn commit_in(root: &str, msg: &str, amend: bool, error: &mut Error) -> Option<String> {
    let (r, m) = (cstr(root), cstr(msg));
    // SAFETY: C strings, an error location; the id owned
    unsafe { owned(git_commit_staged(r.as_ptr(), m.as_ptr(), amend as gffi::gboolean, error.out())) }
}

fn commit(fx: &Fixture, msg: &str, amend: bool, error: &mut Error) -> Option<String> {
    commit_in(fx.dir.to_str().unwrap(), msg, amend, error)
}

fn head_message(fx: &Fixture) -> Option<String> {
    let r = fx.root();
    // SAFETY: a C string; the message owned
    unsafe { owned(git_head_message(r.as_ptr())) }
}

fn commit_all(fx: &Fixture, paths: &CStrv, msg: &str) {
    let mut error = Error::new();
    assert!(stage(fx, paths, &mut error));
    error.assert_none();
    let id = commit(fx, msg, false, &mut error);
    error.assert_none();
    assert!(id.is_some());
    assert!(id.unwrap().len() >= 7);
}

fn io_error() -> gffi::GQuark {
    // SAFETY: no precondition
    unsafe { gio::g_io_error_quark() }
}

fn first_commit() {
    let fx = fixture_setup(true);
    fx.put("a.txt", "a\n");
    fx.put("dir/b.txt", "b\n");
    assert!(head_message(&fx).is_none());
    let paths = CStrv::new(&["a.txt", "dir"]);
    let mut error = Error::new();
    assert!(stage(&fx, &paths, &mut error));
    error.assert_none();
    assert_eq!(in_group(&fx, "a.txt", GIT_CHANGE_STAGED), 1);
    assert_eq!(in_group(&fx, "dir/b.txt", GIT_CHANGE_STAGED), 1);

    // Unstaged before the first commit: out of the index, untracked again
    let one = CStrv::new(&["a.txt"]);
    assert!(unstage(&fx, &one, &mut error));
    error.assert_none();
    assert_eq!(in_group(&fx, "a.txt", GIT_CHANGE_UNTRACKED), 1);
    assert_eq!(in_group(&fx, "dir/b.txt", GIT_CHANGE_STAGED), 1);

    let id = commit(&fx, "  First\n\n# a comment\nbody  \n\n", false, &mut error);
    error.assert_none();
    assert!(id.is_some());
    assert_eq!(head_message(&fx).as_deref(), Some("  First\n\nbody"));
    assert_eq!(n_changes(&fx), 1); // a.txt, untracked
    fixture_teardown(fx);
}

fn stage_unstage_discard() {
    let fx = fixture_setup(true);
    fx.put("a.txt", "one\n");
    fx.put("gone.txt", "bye\n");
    let all = CStrv::new(&["a.txt", "gone.txt"]);
    commit_all(&fx, &all, "init");
    assert_eq!(n_changes(&fx), 0);

    fx.put("a.txt", "two\n");
    fx.drop_file("gone.txt");
    let mut error = Error::new();
    assert!(stage(&fx, &all, &mut error)); // a deletion is staged too
    assert_eq!(in_group(&fx, "a.txt", GIT_CHANGE_STAGED), 1);
    assert_eq!(in_group(&fx, "gone.txt", GIT_CHANGE_STAGED), 1);
    assert_eq!(in_group(&fx, "gone.txt", GIT_CHANGE_UNSTAGED), 0);

    assert!(unstage(&fx, &all, &mut error));
    error.assert_none();
    assert_eq!(in_group(&fx, "a.txt", GIT_CHANGE_UNSTAGED), 1);
    assert_eq!(in_group(&fx, "gone.txt", GIT_CHANGE_UNSTAGED), 1);
    assert_eq!(in_group(&fx, "a.txt", GIT_CHANGE_STAGED), 0);

    // Discard: back to the index; an untracked file stays
    fx.put("new.txt", "new\n");
    let with_new = CStrv::new(&["a.txt", "gone.txt", "new.txt"]);
    assert!(discard(&fx, &with_new, &mut error));
    error.assert_none();
    assert_eq!(fx.get("a.txt").as_deref(), Some("one\n"));
    assert_eq!(fx.get("gone.txt").as_deref(), Some("bye\n"));
    assert_eq!(in_group(&fx, "new.txt", GIT_CHANGE_UNTRACKED), 1);
    assert_eq!(n_changes(&fx), 1);

    // Discard keeps what is staged
    fx.put("a.txt", "staged\n");
    let one = CStrv::new(&["a.txt"]);
    assert!(stage(&fx, &one, &mut error));
    fx.put("a.txt", "again\n");
    assert!(discard(&fx, &one, &mut error));
    assert_eq!(fx.get("a.txt").as_deref(), Some("staged\n"));
    fixture_teardown(fx);
}

fn commit_errors() {
    let fx = fixture_setup(true);
    let mut error = Error::new();
    assert!(commit(&fx, "msg", false, &mut error).is_none()); // nothing at all
    error.assert_is(io_error(), gio::G_IO_ERROR_FAILED);
    error.clear();
    assert!(commit(&fx, "msg", true, &mut error).is_none()); // nothing to amend
    error.assert_is(io_error(), gio::G_IO_ERROR_FAILED);
    error.clear();

    fx.put("a.txt", "a\n");
    let one = CStrv::new(&["a.txt"]);
    commit_all(&fx, &one, "init");
    assert!(commit(&fx, "again", false, &mut error).is_none()); // nothing staged
    error.assert_is(io_error(), gio::G_IO_ERROR_FAILED);
    error.clear();
    fx.put("a.txt", "b\n");
    assert!(stage(&fx, &one, &mut error));
    assert!(commit(&fx, "# only a comment\n  \n", false, &mut error).is_none());
    error.assert_is(io_error(), gio::G_IO_ERROR_INVALID_ARGUMENT);
    error.clear();
    assert!(commit_in("/nonexistent-lookin-dir", "x", false, &mut error).is_none());
    assert!(!error.0.is_null());
    error.clear();
    fixture_teardown(fx);
}

fn no_identity() {
    let fx = fixture_setup(false);
    // The test's own configuration may name someone: hide it
    let d = fx.root();
    // SAFETY: libgit2 initialized; the option takes (int level, const char* path)
    unsafe {
        git_libgit2_opts(GIT_OPT_SET_SEARCH_PATH, GIT_CONFIG_LEVEL_GLOBAL, d.as_ptr());
        git_libgit2_opts(GIT_OPT_SET_SEARCH_PATH, GIT_CONFIG_LEVEL_XDG, d.as_ptr());
        git_libgit2_opts(GIT_OPT_SET_SEARCH_PATH, GIT_CONFIG_LEVEL_SYSTEM, d.as_ptr());
    }
    fx.put("a.txt", "a\n");
    let one = CStrv::new(&["a.txt"]);
    let mut error = Error::new();
    assert!(stage(&fx, &one, &mut error));
    assert!(commit(&fx, "msg", false, &mut error).is_none());
    assert!(!error.0.is_null());
    assert!(error.message().contains("user.name"));
    error.clear();
    fixture_teardown(fx);
}

fn amend() {
    let fx = fixture_setup(true);
    fx.put("a.txt", "a\n");
    commit_all(&fx, &CStrv::new(&["a.txt"]), "first");
    fx.put("b.txt", "b\n");
    commit_all(&fx, &CStrv::new(&["b.txt"]), "second");

    fx.put("c.txt", "c\n");
    let three = CStrv::new(&["c.txt"]);
    let mut error = Error::new();
    assert!(stage(&fx, &three, &mut error));
    let _id = commit(&fx, "second, amended", true, &mut error);
    error.assert_none();
    assert_eq!(head_message(&fx).as_deref(), Some("second, amended"));
    assert_eq!(n_changes(&fx), 0);

    // Two commits still: the amended one's parent is the first
    // SAFETY: the fixture's repository; the objects freed here
    unsafe {
        let mut head = null_mut();
        assert_eq!(git_revparse_single(&mut head, fx.repo, c"HEAD^{commit}".as_ptr()), 0);
        assert_eq!(git_commit_parentcount(head), 1);
        let mut parent = null_mut();
        assert_eq!(git_commit_parent(&mut parent, head, 0), 0);
        assert_eq!(borrowed(git_commit_message(parent)), Some("first\n"));
        assert_eq!(git_commit_parentcount(parent), 0);
        git_commit_free(parent);
        git_object_free(head);
    }
    fixture_teardown(fx);
}

fn clean(text: Option<&str>) -> Option<String> {
    let t = text.map(cstr);
    // SAFETY: NULL or a C string; the text owned
    unsafe { owned(git_stage_clean_message(t.as_ref().map_or(null(), |t| t.as_ptr()))) }
}

fn clean_message() {
    assert_eq!(clean(Some("\n\nsubject  \n\n\n# comment\nbody\n\n")).as_deref(), Some("subject\n\nbody\n"));
    assert_eq!(clean(Some("# all comments\n")).as_deref(), Some(""));
    assert_eq!(clean(None).as_deref(), Some(""));
}

/// The first libgit2 call of a process (libgit2 not set up yet)
fn clean_message_first() {
    // SAFETY: no precondition
    if unsafe { gffi::g_test_subprocess() } != 0 {
        assert_eq!(clean(Some("subject\n")).as_deref(), Some("subject\n"));
        return;
    }
    // SAFETY: NULL for the current case; C strings, NULL for no pattern
    unsafe {
        gffi::g_test_trap_subprocess(null(), 0, gffi::G_TEST_SUBPROCESS_DEFAULT);
        // g_test_trap_assert_passed()
        gffi::g_test_trap_assertions(null(), c"git_stage.rs".as_ptr(), line!() as c_int, c"clean_message_first".as_ptr(), 0, null());
    }
}

fn remote_commands() {
    let paths = CStrv::new(&["a b.txt", "it's"]);
    // SAFETY: a NULL-ended vector; the commands owned
    unsafe {
        assert_eq!(owned(git_stage_remote_command(paths.as_ptr())).as_deref(), Some("git add -A -- 'a b.txt' 'it'\\''s' 2>&1"));
        assert_eq!(owned(git_unstage_remote_command(paths.as_ptr())).as_deref(), Some("git reset -q -- 'a b.txt' 'it'\\''s' 2>&1"));
        assert_eq!(owned(git_discard_remote_command(paths.as_ptr())).as_deref(), Some("git checkout -q -- 'a b.txt' 'it'\\''s' 2>&1"));
    }
    assert_eq!(
        // SAFETY: the command owned
        unsafe { owned(git_commit_remote_command(1)) }.as_deref(),
        Some("git commit -q --cleanup=strip --amend -F - 2>&1 && git rev-parse --short HEAD")
    );
}

unsafe extern "C" fn on_written(_source: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let out = data as *mut *mut c_char;
    let mut error = Error::new();
    // SAFETY: the result of the write, the location given
    unsafe { *out = git_write_finish(res, error.out()) };
    error.assert_none();
}

fn write_wait(fx: &Fixture, op: c_int, paths: Option<&CStrv>, message: Option<&str>) -> String {
    let r = fx.root();
    let m = message.map(cstr);
    let mut out: *mut c_char = null_mut();
    // SAFETY: C strings or NULL, a vector or NULL; out set by on_written
    // before the loop ends; the text owned
    unsafe {
        git_write_async(
            r.as_ptr(),
            op,
            paths.map_or(null(), |p| p.as_ptr()),
            m.as_ref().map_or(null(), |m| m.as_ptr()),
            null_mut(),
            Some(on_written),
            (&mut out as *mut *mut c_char).cast(),
        );
        while std::ptr::read_volatile(&out).is_null() {
            gffi::g_main_context_iteration(null_mut(), 1);
        }
        owned(out).unwrap()
    }
}

/// The same writes on a worker thread
fn async_writes() {
    let fx = fixture_setup(true);
    fx.put("a.txt", "a\n");
    let one = CStrv::new(&["a.txt"]);
    assert_eq!(write_wait(&fx, GIT_WRITE_STAGE, Some(&one), None), "");
    assert!(write_wait(&fx, GIT_WRITE_COMMIT, None, Some("async")).len() >= 7);
    assert_eq!(write_wait(&fx, GIT_WRITE_HEAD_MESSAGE, None, None), "async");
    fixture_teardown(fx);
}
