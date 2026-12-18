//! git_repo_info. The repository and a global config are made in a
//! temporary folder with libgit2 (no git program); libgit2 looks for the
//! system, XDG and global files there only.

use crate::support::{borrowed, cstr, owned, tmp_dir, Suite};
use lookin::git::git_repo_info::*;
use lookin::glib::GPtrArray;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "git_repo_info",
    display: false,
    cases: &[("mask_url", mask_url), ("secret_keys", secret_keys), ("read", read)],
    ..Suite::BASE
};

// GitConfigLevel (git_repo_info.rs)
const GIT_CONFIG_GLOBAL: c_int = 1;
const GIT_CONFIG_REPOSITORY: c_int = 2;

// libgit2 (git2.h); a git_oid in a buffer large enough for any hash
type Oid = [u8; 64];
/// GIT_OPT_SET_SEARCH_PATH (git2/common.h)
const GIT_OPT_SET_SEARCH_PATH: c_int = 5;
// git_config_level_t (git2/config.h)
const GIT_CONFIG_LEVEL_SYSTEM: c_int = 2;
const GIT_CONFIG_LEVEL_XDG: c_int = 3;
const GIT_CONFIG_LEVEL_GLOBAL: c_int = 4;
extern "C" {
    fn git_libgit2_init() -> c_int;
    fn git_libgit2_shutdown() -> c_int;
    fn git_libgit2_opts(option: c_int, ...) -> c_int;
    fn git_repository_init(out: *mut *mut c_void, path: *const c_char, is_bare: c_uint) -> c_int;
    fn git_repository_free(repo: *mut c_void);
    fn git_repository_index(out: *mut *mut c_void, repo: *mut c_void) -> c_int;
    fn git_repository_config(out: *mut *mut c_void, repo: *mut c_void) -> c_int;
    fn git_repository_head(out: *mut *mut c_void, repo: *mut c_void) -> c_int;
    fn git_config_set_string(cfg: *mut c_void, name: *const c_char, value: *const c_char) -> c_int;
    fn git_config_set_bool(cfg: *mut c_void, name: *const c_char, value: c_int) -> c_int;
    fn git_config_free(cfg: *mut c_void);
    fn git_remote_create(out: *mut *mut c_void, repo: *mut c_void, name: *const c_char, url: *const c_char) -> c_int;
    fn git_remote_set_pushurl(repo: *mut c_void, remote: *const c_char, url: *const c_char) -> c_int;
    fn git_remote_free(remote: *mut c_void);
    fn git_reference_create(out: *mut *mut c_void, repo: *mut c_void, name: *const c_char, id: *const Oid, force: c_int, log: *const c_char) -> c_int;
    fn git_reference_free(r: *mut c_void);
    fn git_branch_name(out: *mut *const c_char, r: *const c_void) -> c_int;
    fn git_branch_set_upstream(branch: *mut c_void, upstream: *const c_char) -> c_int;
    fn git_branch_create(out: *mut *mut c_void, repo: *mut c_void, name: *const c_char, target: *const c_void, force: c_int) -> c_int;
    fn git_commit_lookup(out: *mut *mut c_void, repo: *mut c_void, id: *const Oid) -> c_int;
    fn git_commit_free(c: *mut c_void);
    fn git_index_write_tree(out: *mut Oid, index: *mut c_void) -> c_int;
    fn git_index_free(index: *mut c_void);
    fn git_tree_lookup(out: *mut *mut c_void, repo: *mut c_void, id: *const Oid) -> c_int;
    fn git_tree_free(tree: *mut c_void);
    fn git_signature_new(out: *mut *mut c_void, name: *const c_char, email: *const c_char, time: i64, offset: c_int) -> c_int;
    fn git_signature_free(sig: *mut c_void);
    fn git_revparse_single(out: *mut *mut c_void, repo: *mut c_void, spec: *const c_char) -> c_int;
    fn git_object_free(obj: *mut c_void);
    #[allow(clippy::too_many_arguments)]
    fn git_commit_create(
        id: *mut Oid,
        repo: *mut c_void,
        update_ref: *const c_char,
        author: *const c_void,
        committer: *const c_void,
        encoding: *const c_char,
        message: *const c_char,
        tree: *const c_void,
        parent_count: usize,
        parents: *const *const c_void,
    ) -> c_int;
}

fn mask(url: Option<&str>) -> String {
    let u = url.map(cstr);
    // SAFETY: NULL or a C string; the result handed over
    unsafe { owned(git_mask_url(u.as_ref().map_or(null(), |u| u.as_ptr()))) }.unwrap()
}

fn mask_url() {
    let cases = [
        ("https://github.com/a/b.git", "https://github.com/a/b.git"),
        ("https://me:secret@host/x.git", "https://me:•••@host/x.git"),
        ("https://x-access-token:ghp_abc@github.com/a", "https://x-access-token:•••@github.com/a"),
        ("https://ghp_0123456789abcdefghij@github.com/a", "https://•••@github.com/a"),
        ("https://me@host/x", "https://me@host/x"),
        ("ssh://git@host:22/x", "ssh://git@host:22/x"),
        ("git@github.com:a/b.git", "git@github.com:a/b.git"),
        ("https://host/path@v2", "https://host/path@v2"), // '@' after the host
        ("/srv/repo.git", "/srv/repo.git"),
    ];
    for (input, out) in cases {
        assert_eq!(mask(Some(input)), out);
    }
    assert_eq!(mask(None), "");
}

fn secret(key: Option<&str>) -> bool {
    let k = key.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { git_config_key_secret(k.as_ref().map_or(null(), |k| k.as_ptr())) != 0 }
}

fn secret_keys() {
    assert!(secret(Some("http.https://host/.extraheader")));
    assert!(secret(Some(concat!("sendemail.smtpPass", "word"))));
    assert!(secret(Some("github.token")));
    assert!(secret(Some("foo.clientSecret")));
    assert!(!secret(Some("user.email")));
    assert!(!secret(Some("credential.helper")));
    assert!(!secret(None));
}

/// An empty commit on HEAD; its id in *id
fn commit(repo: *mut c_void, id: &mut Oid) {
    // SAFETY: a repository; the objects made are freed here
    unsafe {
        let (mut index, mut tree, mut sig, mut parent) = (null_mut(), null_mut(), null_mut(), null_mut());
        let mut tree_id: Oid = [0; 64];
        assert_eq!(git_repository_index(&mut index, repo), 0);
        assert_eq!(git_index_write_tree(&mut tree_id, index), 0);
        assert_eq!(git_tree_lookup(&mut tree, repo, &tree_id), 0);
        assert_eq!(git_signature_new(&mut sig, c"T".as_ptr(), c"t@example.org".as_ptr(), 1700000000, 0), 0);
        let n = if git_revparse_single(&mut parent, repo, c"HEAD".as_ptr()) == 0 { 1 } else { 0 };
        let parents = [parent as *const c_void];
        assert_eq!(git_commit_create(id, repo, c"HEAD".as_ptr(), sig, sig, null(), c"c".as_ptr(), tree, n, parents.as_ptr()), 0);
        git_object_free(parent);
        git_signature_free(sig);
        git_tree_free(tree);
        git_index_free(index);
    }
}

fn items<T>(a: *mut GPtrArray) -> Vec<&'static T> {
    // SAFETY: a live array of T; the case stops using the items before the
    // array is freed
    unsafe { (0..(*a).len as usize).map(|i| &*(*(*a).pdata.add(i) as *const T)).collect() }
}

fn text(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string of the live information
    unsafe { borrowed(p) }
}

fn item(info: &GitRepoInfo, key: &str, level: c_int) -> Option<&'static GitConfigItem> {
    items::<GitConfigItem>(info.config).into_iter().find(|it| text(it.key) == Some(key) && it.level == level)
}

fn branch(info: &GitRepoInfo, name: &str) -> Option<&'static GitBranchState> {
    items::<GitBranchState>(info.branches).into_iter().find(|b| text(b.name) == Some(name))
}

fn read() {
    // SAFETY (the calls of the case): libgit2 initialized for the case; the
    // repository and objects of the case, freed here
    unsafe {
        git_libgit2_init();
        let tmp = tmp_dir("git_repo_info_XXXXXX");
        let home = tmp.join("home");
        let dir = tmp.join("repo");
        std::fs::create_dir(&home).unwrap();
        let h = cstr(home.to_str().unwrap());
        // libgit2 looks for the system, XDG and global configs in home only
        assert_eq!(git_libgit2_opts(GIT_OPT_SET_SEARCH_PATH, GIT_CONFIG_LEVEL_SYSTEM, h.as_ptr()), 0);
        assert_eq!(git_libgit2_opts(GIT_OPT_SET_SEARCH_PATH, GIT_CONFIG_LEVEL_XDG, h.as_ptr()), 0);
        assert_eq!(git_libgit2_opts(GIT_OPT_SET_SEARCH_PATH, GIT_CONFIG_LEVEL_GLOBAL, h.as_ptr()), 0);
        let global = home.join(".gitconfig");
        std::fs::write(&global, "[user]\n\tname = Global Name\n\temail = me@global.org\n[github]\n\ttoken = abc123\n").unwrap();

        let mut repo = null_mut();
        let d = cstr(dir.to_str().unwrap());
        assert_eq!(git_repository_init(&mut repo, d.as_ptr(), 0), 0);
        let mut cfg = null_mut();
        assert_eq!(git_repository_config(&mut cfg, repo), 0);
        assert_eq!(git_config_set_string(cfg, c"user.email".as_ptr(), c"me@work.org".as_ptr()), 0);
        assert_eq!(git_config_set_bool(cfg, c"commit.gpgsign".as_ptr(), 1), 0);
        git_config_free(cfg);

        let mut remote = null_mut();
        assert_eq!(git_remote_create(&mut remote, repo, c"origin".as_ptr(), c"https://me:pw@host/x.git".as_ptr()), 0);
        assert_eq!(git_remote_set_pushurl(repo, c"origin".as_ptr(), c"ssh://git@host/x.git".as_ptr()), 0);
        git_remote_free(remote);

        // main: one commit ahead of origin/main; old: upstream gone; solo: none
        let (mut first, mut second): (Oid, Oid) = ([0; 64], [0; 64]);
        commit(repo, &mut first);
        let mut r = null_mut();
        assert_eq!(git_reference_create(&mut r, repo, c"refs/remotes/origin/main".as_ptr(), &first, 0, null()), 0);
        git_reference_free(r);
        commit(repo, &mut second);
        let mut head = null_mut();
        assert_eq!(git_repository_head(&mut head, repo), 0);
        let mut head_name: *const c_char = null();
        assert_eq!(git_branch_name(&mut head_name, head), 0);
        let main_name = borrowed(head_name).unwrap().to_string();
        assert_eq!(git_branch_set_upstream(head, c"origin/main".as_ptr()), 0);
        git_reference_free(head);
        let mut c = null_mut();
        assert_eq!(git_commit_lookup(&mut c, repo, &first), 0);
        assert_eq!(git_branch_create(&mut r, repo, c"old".as_ptr(), c, 0), 0);
        git_reference_free(r);
        assert_eq!(git_branch_create(&mut r, repo, c"solo".as_ptr(), c, 0), 0);
        git_reference_free(r);
        git_commit_free(c);
        assert_eq!(git_repository_config(&mut cfg, repo), 0);
        assert_eq!(git_config_set_string(cfg, c"branch.old.remote".as_ptr(), c"origin".as_ptr()), 0);
        assert_eq!(git_config_set_string(cfg, c"branch.old.merge".as_ptr(), c"refs/heads/old".as_ptr()), 0);
        git_config_free(cfg);

        let infop = git_repo_info_read(d.as_ptr());
        assert!(!infop.is_null());
        let info = &*infop;
        // Identity: the name from the global file, the email from the repository's
        assert_eq!(text(info.user_name), Some("Global Name"));
        assert_eq!(info.user_name_level, GIT_CONFIG_GLOBAL);
        assert_eq!(text(info.user_email), Some("me@work.org"));
        assert_eq!(info.user_email_level, GIT_CONFIG_REPOSITORY);
        assert!(info.signs != 0);
        assert!(info.signing_key.is_null());

        // Config: the global email overridden, the token hidden
        let it = item(info, "user.email", GIT_CONFIG_GLOBAL);
        assert!(it.is_some());
        assert!(it.unwrap().overridden != 0);
        let it = item(info, "user.email", GIT_CONFIG_REPOSITORY).unwrap();
        assert!(it.overridden == 0);
        let it = item(info, "user.name", GIT_CONFIG_GLOBAL).unwrap();
        assert!(it.overridden == 0);
        let it = item(info, "github.token", GIT_CONFIG_GLOBAL).unwrap();
        assert_eq!(text(it.value), Some("•••"));
        let it = item(info, "remote.origin.url", GIT_CONFIG_REPOSITORY).unwrap();
        assert_eq!(text(it.value), Some("https://me:•••@host/x.git"));
        // By level: the global entries before the repository's
        let config = items::<GitConfigItem>(info.config);
        for i in 1..config.len() {
            assert!(config[i - 1].level <= config[i].level);
        }

        // Remotes
        let remotes = items::<GitRemoteInfo>(info.remotes);
        assert_eq!(remotes.len(), 1);
        let r = remotes[0];
        assert_eq!(text(r.name), Some("origin"));
        assert_eq!(text(r.url), Some("https://me:•••@host/x.git"));
        assert_eq!(text(r.push_url), Some("ssh://git@host/x.git"));

        // Branches
        assert_eq!((*info.branches).len, 3);
        let b = branch(info, &main_name);
        assert!(b.is_some());
        let b = b.unwrap();
        assert!(b.is_head != 0);
        assert_eq!(text(b.upstream), Some("origin/main"));
        assert!(b.gone == 0);
        assert_eq!(b.ahead, 1);
        assert_eq!(b.behind, 0);
        let b = branch(info, "old").unwrap();
        assert_eq!(text(b.upstream), Some("origin/old"));
        assert!(b.gone != 0);
        let b = branch(info, "solo").unwrap();
        assert!(b.upstream.is_null());
        assert!(b.is_head == 0);

        assert!(text(info.repo_config).unwrap().ends_with("config"));
        assert_eq!(text(info.global_config), global.to_str());
        git_repo_info_free(infop);

        git_repository_free(repo);
        assert!(git_repo_info_read(h.as_ptr()).is_null());
        std::fs::remove_dir_all(&tmp).unwrap();
        git_libgit2_shutdown();
    }
}
