//! git_stage: each case works in a fresh temporary repository made with
//! libgit2 (no git program needed); the changes are checked with
//! git_worktree.

use crate::support::{cstr, owned, tmp_dir, Suite};
use glib::ffi as gffi;
use lookin::git::git_stage::*;
use lookin::git::git_worktree::{git_count_changes, git_read_changes, GitChange};
use std::ffi::c_int;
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

// GitChangeGroup (git_worktree.rs)
use lookin::git::git_worktree::{GIT_CHANGE_STAGED, GIT_CHANGE_UNSTAGED, GIT_CHANGE_UNTRACKED};
// GitWriteOp (git_stage.rs)
use lookin::git::git_stage::{GIT_WRITE_COMMIT, GIT_WRITE_HEAD_MESSAGE, GIT_WRITE_STAGE};

/// The levels whose files libgit2 looks for in its search path
const SEARCHED: [git2::ConfigLevel; 3] = [git2::ConfigLevel::Global, git2::ConfigLevel::XDG, git2::ConfigLevel::System];

struct Fixture {
    dir: PathBuf,
    repo: git2::Repository,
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
    let tmp = tmp_dir("git_stage_test_XXXXXX");
    let t = cstr(tmp.to_str().unwrap());
    // SAFETY: a C string; the path owned
    let dir = PathBuf::from(unsafe { owned(gffi::g_canonicalize_filename(t.as_ptr(), null())) }.unwrap());
    let repo = git2::Repository::init(&dir).unwrap();
    if identity {
        let cfg = repo.config().unwrap();
        let mut local = cfg.open_level(git2::ConfigLevel::Local).unwrap();
        local.set_str("user.name", "Tester").unwrap();
        local.set_str("user.email", "tester@example.com").unwrap();
    }
    Fixture { dir, repo }
}

fn fixture_teardown(fx: Fixture) {
    drop(fx.repo);
    let _ = std::fs::remove_dir_all(&fx.dir);
}

/// How many changes of group path has (0 or 1)
fn in_group(fx: &Fixture, path: &str, group: c_int) -> i32 {
    let r = fx.root();
    let (changes, _) = git_read_changes(r.to_bytes(), 0, None).expect("the changes");
    changes.iter().filter(|c: &&GitChange| c.group == group && c.path.to_str() == Ok(path)).count() as i32
}

fn n_changes(fx: &Fixture) -> c_int {
    let r = fx.root();
    git_count_changes(r.to_bytes(), None)
}

/// An error of the calls, checked and cleared by the case
struct Error(Option<glib::Error>);

impl Error {
    fn new() -> Self {
        Error(None)
    }

    /// The outcome of a call: true, or false with the error kept
    fn take<T>(&mut self, result: Result<T, glib::Error>) -> Option<T> {
        match result {
            Ok(v) => Some(v),
            Err(e) => {
                self.0 = Some(e);
                None
            }
        }
    }

    #[track_caller]
    fn assert_none(&self) {
        assert!(self.0.is_none(), "{:?}", self.0.as_ref().map(|e| e.message().to_owned()));
    }

    /// g_assert_error(): the GIO code
    #[track_caller]
    fn assert_is(&self, code: gtk4::gio::IOErrorEnum) {
        assert!(self.0.as_ref().is_some_and(|e| e.matches(code)));
    }

    fn message(&self) -> &str {
        self.0.as_ref().unwrap().message()
    }

    fn clear(&mut self) {
        self.0 = None;
    }
}

fn list(paths: &[&str]) -> Vec<Vec<u8>> {
    paths.iter().map(|p| p.as_bytes().to_vec()).collect()
}

fn stage(fx: &Fixture, paths: &[&str], error: &mut Error) -> bool {
    let r = fx.root();
    error.take(git_stage_paths(r.to_bytes(), &list(paths))).is_some()
}

fn unstage(fx: &Fixture, paths: &[&str], error: &mut Error) -> bool {
    let r = fx.root();
    error.take(git_unstage_paths(r.to_bytes(), &list(paths))).is_some()
}

fn discard(fx: &Fixture, paths: &[&str], error: &mut Error) -> bool {
    let r = fx.root();
    error.take(git_discard_paths(r.to_bytes(), &list(paths))).is_some()
}

fn commit_in(root: &str, msg: &str, amend: bool, error: &mut Error) -> Option<String> {
    error.take(git_commit_staged(root.as_bytes(), msg.as_bytes(), amend)).map(|id| String::from_utf8(id).unwrap())
}

fn commit(fx: &Fixture, msg: &str, amend: bool, error: &mut Error) -> Option<String> {
    commit_in(fx.dir.to_str().unwrap(), msg, amend, error)
}

fn head_message(fx: &Fixture) -> Option<String> {
    let r = fx.root();
    git_head_message(r.to_bytes()).map(|m| String::from_utf8(m).unwrap())
}

fn commit_all(fx: &Fixture, paths: &[&str], msg: &str) {
    let mut error = Error::new();
    assert!(stage(fx, paths, &mut error));
    error.assert_none();
    let id = commit(fx, msg, false, &mut error);
    error.assert_none();
    assert!(id.is_some());
    assert!(id.unwrap().len() >= 7);
}

fn first_commit() {
    let fx = fixture_setup(true);
    fx.put("a.txt", "a\n");
    fx.put("dir/b.txt", "b\n");
    assert!(head_message(&fx).is_none());
    let paths = ["a.txt", "dir"];
    let mut error = Error::new();
    assert!(stage(&fx, &paths, &mut error));
    error.assert_none();
    assert_eq!(in_group(&fx, "a.txt", GIT_CHANGE_STAGED), 1);
    assert_eq!(in_group(&fx, "dir/b.txt", GIT_CHANGE_STAGED), 1);

    // Unstaged before the first commit: out of the index, untracked again
    let one = ["a.txt"];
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
    let all = ["a.txt", "gone.txt"];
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
    let with_new = ["a.txt", "gone.txt", "new.txt"];
    assert!(discard(&fx, &with_new, &mut error));
    error.assert_none();
    assert_eq!(fx.get("a.txt").as_deref(), Some("one\n"));
    assert_eq!(fx.get("gone.txt").as_deref(), Some("bye\n"));
    assert_eq!(in_group(&fx, "new.txt", GIT_CHANGE_UNTRACKED), 1);
    assert_eq!(n_changes(&fx), 1);

    // Discard keeps what is staged
    fx.put("a.txt", "staged\n");
    let one = ["a.txt"];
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
    error.assert_is(gtk4::gio::IOErrorEnum::Failed);
    error.clear();
    assert!(commit(&fx, "msg", true, &mut error).is_none()); // nothing to amend
    error.assert_is(gtk4::gio::IOErrorEnum::Failed);
    error.clear();

    fx.put("a.txt", "a\n");
    let one = ["a.txt"];
    commit_all(&fx, &one, "init");
    assert!(commit(&fx, "again", false, &mut error).is_none()); // nothing staged
    error.assert_is(gtk4::gio::IOErrorEnum::Failed);
    error.clear();
    fx.put("a.txt", "b\n");
    assert!(stage(&fx, &one, &mut error));
    assert!(commit(&fx, "# only a comment\n  \n", false, &mut error).is_none());
    error.assert_is(gtk4::gio::IOErrorEnum::InvalidArgument);
    error.clear();
    assert!(commit_in("/nonexistent-lookin-dir", "x", false, &mut error).is_none());
    assert!(error.0.is_some());
    error.clear();
    fixture_teardown(fx);
}

fn no_identity() {
    let fx = fixture_setup(false);
    // The test's own configuration may name someone: hide it
    for level in SEARCHED {
        // SAFETY: no other thread uses libgit2 now
        unsafe { git2::opts::set_search_path(level, &fx.dir) }.unwrap();
    }
    fx.put("a.txt", "a\n");
    let one = ["a.txt"];
    let mut error = Error::new();
    assert!(stage(&fx, &one, &mut error));
    assert!(commit(&fx, "msg", false, &mut error).is_none());
    assert!(error.0.is_some());
    assert!(error.message().contains("user.name"));
    error.clear();
    fixture_teardown(fx);
    for level in SEARCHED {
        // SAFETY: no other thread uses libgit2 now
        unsafe { git2::opts::reset_search_path(level) }.unwrap();
    }
}

fn amend() {
    let fx = fixture_setup(true);
    fx.put("a.txt", "a\n");
    commit_all(&fx, &["a.txt"], "first");
    fx.put("b.txt", "b\n");
    commit_all(&fx, &["b.txt"], "second");

    fx.put("c.txt", "c\n");
    let three = ["c.txt"];
    let mut error = Error::new();
    assert!(stage(&fx, &three, &mut error));
    let _id = commit(&fx, "second, amended", true, &mut error);
    error.assert_none();
    assert_eq!(head_message(&fx).as_deref(), Some("second, amended"));
    assert_eq!(n_changes(&fx), 0);

    // Two commits still: the amended one's parent is the first
    {
        let head = fx.repo.revparse_single("HEAD^{commit}").unwrap().into_commit().unwrap();
        assert_eq!(head.parent_count(), 1);
        let parent = head.parent(0).unwrap();
        assert_eq!(parent.message_bytes(), b"first\n");
        assert_eq!(parent.parent_count(), 0);
    }
    fixture_teardown(fx);
}

fn clean(text: Option<&str>) -> Option<String> {
    Some(String::from_utf8(git_stage_clean_message(text.unwrap_or_default().as_bytes())).unwrap())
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
    let paths = list(&["a b.txt", "it's"]);
    let text = |c: Vec<u8>| String::from_utf8(c).unwrap();
    assert_eq!(text(git_stage_remote_command(&paths)), "git add -A -- 'a b.txt' 'it'\\''s' 2>&1");
    assert_eq!(text(git_unstage_remote_command(&paths)), "git reset -q -- 'a b.txt' 'it'\\''s' 2>&1");
    assert_eq!(text(git_discard_remote_command(&paths)), "git checkout -q -- 'a b.txt' 'it'\\''s' 2>&1");
    assert_eq!(text(git_commit_remote_command(true)),
               "git commit -q --cleanup=strip --amend -F - 2>&1 && git rev-parse --short HEAD");
}

fn write_wait(fx: &Fixture, op: c_int, paths: Option<&[&str]>, message: Option<&str>) -> String {
    let r = fx.root();
    let out: std::rc::Rc<std::cell::RefCell<Option<Vec<u8>>>> = Default::default();
    let to = out.clone();
    git_write_async(r.to_bytes(), op, &list(paths.unwrap_or_default()), message.map(str::as_bytes), None, move |result| {
        let mut error = Error::new();
        let v = error.take(result);
        error.assert_none();
        *to.borrow_mut() = v;
    });
    while out.borrow().is_none() {
        // SAFETY: the default main context
        unsafe { gffi::g_main_context_iteration(null_mut(), 1) };
    }
    let v = out.borrow_mut().take().unwrap();
    String::from_utf8(v).unwrap()
}

/// The same writes on a worker thread
fn async_writes() {
    let fx = fixture_setup(true);
    fx.put("a.txt", "a\n");
    let one = ["a.txt"];
    assert_eq!(write_wait(&fx, GIT_WRITE_STAGE, Some(&one), None), "");
    assert!(write_wait(&fx, GIT_WRITE_COMMIT, None, Some("async")).len() >= 7);
    assert_eq!(write_wait(&fx, GIT_WRITE_HEAD_MESSAGE, None, None), "async");
    fixture_teardown(fx);
}
