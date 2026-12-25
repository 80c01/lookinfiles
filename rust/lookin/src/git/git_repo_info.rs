//! What a repository is set up with, read through libgit2
//! (git/git_repo_info.rs)

#![forbid(unsafe_code)]

use crate::gettext::ctr_static_cstr;
use crate::git::git_lib::git_lib_repo;
use crate::glib::{self, cstring};
use git2::ConfigLevel;
use std::collections::HashMap;
use std::ffi::{c_uint, CStr, CString};

const MASK: &[u8] = "•••".as_bytes();
/// A user name in a URL this long is taken for a token
const TOKEN_MIN_LEN: usize = 20;

/// The file a setting of Git comes from
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SettingLevel {
    #[default]
    System,
    Global,
    Repository,
    Worktree,
    Other,
}

/// A setting of the configuration
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitConfigItem {
    /// Valid UTF-8
    pub key: CString,
    /// As shown: secrets hidden, URLs masked
    pub value: CString,
    pub level: SettingLevel,
    /// Set again at a closer level
    pub overridden: bool,
}

/// A remote
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitRemoteInfo {
    pub name: CString,
    /// Masked
    pub url: CString,
    /// Masked, None when the same as url
    pub push_url: Option<CString>,
}

/// A local branch and its upstream
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitBranchState {
    pub name: CString,
    pub is_head: bool,
    /// "origin/main", None if none set
    pub upstream: Option<CString>,
    /// The upstream is set but missing
    pub gone: bool,
    pub ahead: c_uint,
    pub behind: c_uint,
}

/// What a repository is set up with
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitRepoInfo {
    /// The effective identity, None if not set; levels: SettingLevel
    pub user_name: Option<CString>,
    pub user_name_level: SettingLevel,
    pub user_email: Option<CString>,
    pub user_email_level: SettingLevel,
    pub signs: bool,
    pub signing_key: Option<CString>,
    /// By name
    pub remotes: Vec<GitRemoteInfo>,
    /// By name
    pub branches: Vec<GitBranchState>,
    /// By level, each file in its order
    pub config: Vec<GitConfigItem>,
    /// The repository's config file
    pub repo_config: CString,
    /// The global config file in use, None if none
    pub global_config: Option<CString>,
}

/// The title of a SettingLevel ("Global"), a static string
pub fn git_config_level_title(level: SettingLevel) -> &'static CStr {
    match level {
        // TRANSLATORS: where a Git setting comes from
        SettingLevel::System => ctr_static_cstr("git config level", "System"),
        SettingLevel::Global => ctr_static_cstr("git config level", "Global"),
        SettingLevel::Repository => ctr_static_cstr("git config level", "Repository"),
        SettingLevel::Worktree => ctr_static_cstr("git config level", "Worktree"),
        _ => ctr_static_cstr("git config level", "Other"),
    }
}

/// libgit2's level as ours
fn level_of(level: ConfigLevel) -> SettingLevel {
    match level {
        ConfigLevel::App => SettingLevel::Other,
        ConfigLevel::Highest | ConfigLevel::ProgramData | ConfigLevel::System => SettingLevel::System,
        ConfigLevel::XDG | ConfigLevel::Global => SettingLevel::Global,
        ConfigLevel::Local => SettingLevel::Repository,
        ConfigLevel::Worktree => SettingLevel::Worktree,
    }
}

fn mask_url(url: &[u8]) -> Vec<u8> {
    let Some(scheme_end) = url.windows(3).position(|w| w == b"://") else { return url.to_vec() };
    let auth = scheme_end + 3;
    let auth_len = url[auth..].iter().position(|c| b"/?#".contains(c)).unwrap_or(url.len() - auth);
    let Some(at) = url[auth..auth + auth_len].iter().rposition(|&c| c == b'@').map(|i| auth + i) else {
        return url.to_vec();
    };
    let mut out = url[..auth].to_vec();
    if let Some(colon) = url[auth..at].iter().position(|&c| c == b':').map(|i| auth + i) {
        out.extend_from_slice(&url[auth..colon]);
        out.push(b':');
        out.extend_from_slice(MASK);
    } else if at - auth >= TOKEN_MIN_LEN {
        out.extend_from_slice(MASK);
    } else {
        out.extend_from_slice(&url[auth..at]);
    }
    out.extend_from_slice(&url[at..]);
    out
}

/// url with its password or token masked
pub fn git_mask_url(url: &[u8]) -> Vec<u8> {
    mask_url(glib::until_nul(url))
}

fn key_secret(key: &[u8]) -> bool {
    let lower = key.to_ascii_lowercase();
    [&b"password"[..], b"passwd", b"token", b"secret", b"extraheader"]
        .iter()
        .any(|w| lower.windows(w.len()).any(|x| x == *w))
}

/// Whether the value of key is a secret (a password, a token)
pub fn git_config_key_secret(key: &[u8]) -> bool {
    key_secret(glib::until_nul(key))
}

/// g_utf8_make_valid() of bytes
fn valid(s: &[u8]) -> CString {
    cstring(&glib::make_valid(s))
}

/// The value of a config entry, "" if none
fn entry_value<'a>(e: &'a git2::ConfigEntry) -> &'a [u8] {
    if e.has_value() {
        e.value_bytes()
    } else {
        b""
    }
}

/// The value shown for key: hidden when secret, URLs masked
fn shown_value(key: &[u8], value: &[u8]) -> CString {
    if key_secret(glib::until_nul(key)) {
        return cstring(MASK);
    }
    cstring(&mask_url(&glib::make_valid(value)))
}

/// An effective setting and its level; None when not set
fn effective(cfg: &git2::Config, key: &str, level: Option<&mut SettingLevel>) -> Option<CString> {
    let entry = cfg.get_entry(key).ok()?;
    let shown = shown_value(key.as_bytes(), entry_value(&entry));
    if let Some(level) = level {
        *level = level_of(entry.level());
    }
    Some(shown)
}

/// Every entry with its level; an entry is overridden when the same key is
/// set at a closer level (several values at one level: a list, all kept)
fn read_config(cfg: &git2::Config) -> Vec<GitConfigItem> {
    let mut list = Vec::new();
    let Ok(mut it) = cfg.entries(None) else { return list };
    while let Some(Ok(entry)) = it.next() {
        let name = entry.name_bytes();
        list.push(GitConfigItem {
            key: valid(name),
            value: shown_value(name, entry_value(entry)),
            level: level_of(entry.level()),
            overridden: false,
        });
    }
    drop(it);
    mark_overridden(&mut list);
    list
}

/// Sort by level, keeping the order of each file, and mark the overridden
fn mark_overridden(list: &mut [GitConfigItem]) {
    list.sort_by_key(|i| i.level);
    // key -> closest level + 1
    let mut closest: HashMap<Vec<u8>, u32> = HashMap::new();
    for i in list.iter() {
        let l = closest.entry(i.key.to_bytes().to_vec()).or_insert(0);
        *l = (*l).max(i.level as u32 + 1);
    }
    for i in list.iter_mut() {
        i.overridden = closest[i.key.to_bytes()] > i.level as u32 + 1;
    }
}

fn read_remotes(repo: &git2::Repository) -> Vec<GitRemoteInfo> {
    let mut remotes = Vec::new();
    let Ok(names) = repo.remotes() else { return remotes };
    for n in names.iter_bytes() {
        // git2 looks a remote up by a &str name
        let Some(remote) = std::str::from_utf8(n).ok().and_then(|n| repo.find_remote(n).ok()) else { continue };
        let url = remote.url_bytes();
        let push_url = match remote.pushurl_bytes() {
            Some(push) if push != url => Some(cstring(&mask_url(push))),
            _ => None,
        };
        remotes.push(GitRemoteInfo { name: valid(n), url: cstring(&mask_url(url)), push_url });
    }
    remotes.sort_by(|x, y| x.name.cmp(&y.name));
    remotes
}

/// The upstream of branch ref: its name, gone when set but missing, and
/// the commits on either side
fn read_upstream(repo: &git2::Repository, r: &git2::Reference, b: &mut GitBranchState) {
    // git2 takes the names as &str
    let Some(refname) = r.name() else { return };
    let Ok(name) = repo.branch_upstream_name(refname) else { return }; // none set
    let full = glib::until_nul(&name);
    let shortened = full.strip_prefix(b"refs/remotes/").or_else(|| full.strip_prefix(b"refs/heads/")).unwrap_or(full);
    b.upstream = Some(cstring(&glib::make_valid(shortened)));
    let Ok(upname) = std::str::from_utf8(full) else {
        b.gone = true;
        return;
    };
    if repo.find_reference(upname).is_err() {
        b.gone = true;
    } else if let (Ok(mine), Ok(theirs)) = (repo.refname_to_id(refname), repo.refname_to_id(upname)) {
        if let Ok((ahead, behind)) = repo.graph_ahead_behind(mine, theirs) {
            b.ahead = ahead as c_uint;
            b.behind = behind as c_uint;
        }
    }
}

fn read_branches(repo: &git2::Repository) -> Vec<GitBranchState> {
    let mut branches = Vec::new();
    let Ok(it) = repo.branches(Some(git2::BranchType::Local)) else { return branches };
    for item in it {
        let Ok((branch, _)) = item else { break };
        if let Ok(name) = branch.name_bytes() {
            let mut b = GitBranchState { name: valid(name), is_head: branch.is_head(), ..GitBranchState::default() };
            read_upstream(repo, branch.get(), &mut b);
            branches.push(b);
        }
    }
    branches.sort_by(|x, y| x.name.cmp(&y.name));
    branches
}

/// The global config file in use: ~/.gitconfig, else the XDG one
fn global_config_path() -> Option<CString> {
    let path = git2::Config::find_global().or_else(|_| git2::Config::find_xdg()).ok()?;
    Some(cstring(&glib::path_bytes(&path)))
}

/// What the work tree at root is set up with; None if root is no work tree
pub fn git_repo_info_read(root: &[u8]) -> Option<GitRepoInfo> {
    let repo = git_lib_repo(root)?;
    let mut info = GitRepoInfo::default();
    read_info(&repo, &mut info);
    Some(info)
}

fn read_info(repo: &git2::Repository, info: &mut GitRepoInfo) {
    if let Ok(cfg) = repo.config().and_then(|mut c| c.snapshot()) {
        info.user_name = effective(&cfg, "user.name", Some(&mut info.user_name_level));
        info.user_email = effective(&cfg, "user.email", Some(&mut info.user_email_level));
        info.signs = cfg.get_bool("commit.gpgsign").unwrap_or(false);
        info.signing_key = effective(&cfg, "user.signingkey", None);
        info.config = read_config(&cfg);
    }
    info.remotes = read_remotes(repo);
    info.branches = read_branches(repo);
    let dir = glib::path_bytes(repo.path());
    info.repo_config = cstring(&glib::build_filename(&dir, b"config"));
    info.global_config = global_config_path();
}
