//! git_repo_info. The repository and a global config are made in a
//! temporary folder with libgit2 (no git program); libgit2 looks for the
//! system, XDG and global files there only.

use crate::support::{tmp_dir, Suite};
use git2::ConfigLevel;
use lookin::git::git_repo_info::*;
use std::ffi::{c_int, CString};

pub const SUITE: Suite = Suite {
    name: "git_repo_info",
    display: false,
    cases: &[("mask_url", mask_url), ("secret_keys", secret_keys), ("read", read)],
    ..Suite::BASE
};

// GitConfigLevel (git_repo_info.rs)
const GIT_CONFIG_GLOBAL: c_int = 1;
const GIT_CONFIG_REPOSITORY: c_int = 2;

fn mask(url: Option<&str>) -> String {
    String::from_utf8(git_mask_url(url.unwrap_or_default().as_bytes())).unwrap()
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
    git_config_key_secret(key.unwrap_or_default().as_bytes())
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

/// An empty commit on HEAD, its id
fn commit(repo: &git2::Repository) -> git2::Oid {
    let tree_id = repo.index().unwrap().write_tree().unwrap();
    let tree = repo.find_tree(tree_id).unwrap();
    let sig = git2::Signature::new("T", "t@example.org", &git2::Time::new(1700000000, 0)).unwrap();
    let parent = repo.revparse_single("HEAD").ok().map(|o| o.peel_to_commit().unwrap());
    let parents: Vec<&git2::Commit> = parent.iter().collect();
    repo.commit(Some("HEAD"), &sig, &sig, "c", &tree, &parents).unwrap()
}

/// The levels whose files libgit2 looks for in its search path
const SEARCHED: [ConfigLevel; 3] = [ConfigLevel::System, ConfigLevel::XDG, ConfigLevel::Global];

fn text<'a>(p: impl Into<Option<&'a CString>>) -> Option<&'a str> {
    p.into().map(|p| p.to_str().unwrap())
}

fn item<'a>(info: &'a GitRepoInfo, key: &str, level: c_int) -> Option<&'a GitConfigItem> {
    info.config.iter().find(|it| text(&it.key) == Some(key) && it.level == level)
}

fn branch<'a>(info: &'a GitRepoInfo, name: &str) -> Option<&'a GitBranchState> {
    info.branches.iter().find(|b| text(&b.name) == Some(name))
}

fn read() {
    let tmp = tmp_dir("git_repo_info_XXXXXX");
    let home = tmp.join("home");
    let dir = tmp.join("repo");
    std::fs::create_dir(&home).unwrap();
    // libgit2 looks for the system, XDG and global configs in home only
    for level in SEARCHED {
        // SAFETY: no other thread uses libgit2 in this suite
        unsafe { git2::opts::set_search_path(level, &home) }.unwrap();
    }
    let global = home.join(".gitconfig");
    std::fs::write(&global, "[user]\n\tname = Global Name\n\temail = me@global.org\n[github]\n\ttoken = abc123\n")
        .unwrap();
    {
        let repo = git2::Repository::init(&dir).unwrap();
        let mut cfg = repo.config().unwrap();
        cfg.set_str("user.email", "me@work.org").unwrap();
        cfg.set_bool("commit.gpgsign", true).unwrap();
        drop(cfg);

        repo.remote("origin", "https://me:pw@host/x.git").unwrap();
        repo.remote_set_pushurl("origin", Some("ssh://git@host/x.git")).unwrap();

        // main: one commit ahead of origin/main; old: upstream gone; solo: none
        let first = commit(&repo);
        repo.reference("refs/remotes/origin/main", first, false, "").unwrap();
        commit(&repo);
        let mut head = git2::Branch::wrap(repo.head().unwrap());
        let main_name = head.name().unwrap().unwrap().to_string();
        head.set_upstream(Some("origin/main")).unwrap();
        drop(head);
        let c = repo.find_commit(first).unwrap();
        repo.branch("old", &c, false).unwrap();
        repo.branch("solo", &c, false).unwrap();
        drop(c);
        let mut cfg = repo.config().unwrap();
        cfg.set_str("branch.old.remote", "origin").unwrap();
        cfg.set_str("branch.old.merge", "refs/heads/old").unwrap();
        drop(cfg);

        let infop = git_repo_info_read(dir.to_str().unwrap().as_bytes());
        assert!(infop.is_some());
        let info = &infop.unwrap();
        // Identity: the name from the global file, the email from the repository's
        assert_eq!(text(info.user_name.as_ref()), Some("Global Name"));
        assert_eq!(info.user_name_level, GIT_CONFIG_GLOBAL);
        assert_eq!(text(info.user_email.as_ref()), Some("me@work.org"));
        assert_eq!(info.user_email_level, GIT_CONFIG_REPOSITORY);
        assert!(info.signs);
        assert!(info.signing_key.is_none());

        // Config: the global email overridden, the token hidden
        let it = item(info, "user.email", GIT_CONFIG_GLOBAL);
        assert!(it.is_some());
        assert!(it.unwrap().overridden);
        let it = item(info, "user.email", GIT_CONFIG_REPOSITORY).unwrap();
        assert!(!it.overridden);
        let it = item(info, "user.name", GIT_CONFIG_GLOBAL).unwrap();
        assert!(!it.overridden);
        let it = item(info, "github.token", GIT_CONFIG_GLOBAL).unwrap();
        assert_eq!(text(&it.value), Some("•••"));
        let it = item(info, "remote.origin.url", GIT_CONFIG_REPOSITORY).unwrap();
        assert_eq!(text(&it.value), Some("https://me:•••@host/x.git"));
        // By level: the global entries before the repository's
        let config = &info.config;
        for i in 1..config.len() {
            assert!(config[i - 1].level <= config[i].level);
        }

        // Remotes
        let remotes = &info.remotes;
        assert_eq!(remotes.len(), 1);
        let r = &remotes[0];
        assert_eq!(text(&r.name), Some("origin"));
        assert_eq!(text(&r.url), Some("https://me:•••@host/x.git"));
        assert_eq!(text(r.push_url.as_ref()), Some("ssh://git@host/x.git"));

        // Branches
        assert_eq!(info.branches.len(), 3);
        let b = branch(info, &main_name);
        assert!(b.is_some());
        let b = b.unwrap();
        assert!(b.is_head);
        assert_eq!(text(b.upstream.as_ref()), Some("origin/main"));
        assert!(!b.gone);
        assert_eq!(b.ahead, 1);
        assert_eq!(b.behind, 0);
        let b = branch(info, "old").unwrap();
        assert_eq!(text(b.upstream.as_ref()), Some("origin/old"));
        assert!(b.gone);
        let b = branch(info, "solo").unwrap();
        assert!(b.upstream.is_none());
        assert!(!b.is_head);

        assert!(text(&info.repo_config).unwrap().ends_with("config"));
        assert_eq!(text(info.global_config.as_ref()), global.to_str());
    }
    assert!(git_repo_info_read(home.to_str().unwrap().as_bytes()).is_none());
    std::fs::remove_dir_all(&tmp).unwrap();
    for level in SEARCHED {
        // SAFETY: no other thread uses libgit2 in this suite
        unsafe { git2::opts::reset_search_path(level) }.unwrap();
    }
}
