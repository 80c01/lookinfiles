//! What LookinFiles remembers between launches (workspace/session_store.rs)

#![forbid(unsafe_code)]

use crate::core::app_paths::app_config_path;
use crate::core::view_modes::SidebarView;
use crate::core::view_modes::SortMode;
use crate::glib::{self, KeyFile};
use crate::workspace::layout_store::SavedLayout;

const RECENT_MAX: usize = 30;
const TARGET_PREFIX: &[u8] = b"lookinfiles-session://";
const SNAPSHOT_ID_MAX: usize = 32;

/// A workspace as the session keeps it
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionWorkspace {
    pub dir: Vec<u8>,
    pub expanded: Vec<Vec<u8>>,
    pub selected: Option<Vec<u8>>,
    pub show_hidden: bool,
    pub sort_mode: SortMode,
    pub view: SidebarView,
    pub tabs: Vec<Vec<u8>>,
    pub remote_id: Option<Vec<u8>>,
    pub preview_tabs: Option<Vec<u8>>,
    pub editor_tabs: Option<Vec<u8>>,
    pub panels: Option<SavedLayout>,
}

/// The workspaces, and the index of the one shown
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub workspaces: Vec<SessionWorkspace>,
    pub current: i32,
}

/// The recent folders and files, the latest first
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecentList {
    pub folders: Vec<Vec<u8>>,
    pub files: Vec<Vec<u8>>,
}

fn cstrings(items: &[&[u8]]) -> Vec<Vec<u8>> {
    items.iter().map(|i| i.to_vec()).collect()
}

impl Session {
    pub fn new() -> Self {
        Session::default()
    }

    /// Add a workspace (an empty selection is none); the new one
    pub fn add_workspace(
        &mut self,
        dir: &[u8],
        expanded: &[&[u8]],
        selected: Option<&[u8]>,
        show_hidden: bool,
        sort_mode: SortMode,
        tabs: &[&[u8]],
    ) -> &mut SessionWorkspace {
        self.workspaces.push(SessionWorkspace {
            dir: dir.to_vec(),
            expanded: cstrings(expanded),
            selected: selected.filter(|s| !s.is_empty()).map(<[u8]>::to_vec),
            show_hidden,
            sort_mode,
            tabs: cstrings(tabs),
            ..Default::default()
        });
        self.workspaces.last_mut().unwrap()
    }
}

/// The configuration folder's file of parts
fn config_file(parts: &[&[u8]]) -> Vec<u8> {
    let mut path = app_config_path();
    for p in parts {
        path.push(glib::path_from_bytes(glib::until_nul(p)));
    }
    glib::path_bytes(&path).into_owned()
}

pub fn session_default_path() -> Vec<u8> {
    config_file(&[b"session.ini"])
}

/// A string list key, empty when missing
fn get_list(kf: &KeyFile, group: &str, key: &str) -> Vec<Vec<u8>> {
    kf.string_list(group, key).unwrap_or_default().iter().map(|i| i.to_vec()).collect()
}

/// A string key, None when missing
fn get_string(kf: &KeyFile, group: &str, key: &str) -> Option<Vec<u8>> {
    kf.string(group, key)
}

/// The session of the file at path; None when it does not load or keeps no
/// workspace
pub fn session_load(path: &[u8]) -> Option<Session> {
    let kf = KeyFile::new();
    if !kf.load(path, 0) {
        return None;
    }
    let mut s = Session::new();
    let count = kf.integer("Session", "workspaces").unwrap_or(0);
    for i in 0..count {
        let group = format!("Workspace {}", i + 1);
        let g = group.as_str();
        let Some(dir) = kf.string(g, "dir").filter(|d| !d.is_empty()) else { continue };
        let selected = kf.string(g, "selected");
        let ws = s.add_workspace(
            &dir,
            &[],
            selected.as_deref(),
            kf.boolean(g, "hidden").unwrap_or(false),
            kf.integer(g, "sort").and_then(SortMode::from_index).unwrap_or(SortMode::Name),
            &[],
        );
        ws.expanded = get_list(&kf, g, "expanded");
        ws.tabs = get_list(&kf, g, "tabs");
        ws.view = kf.integer(g, "view").and_then(SidebarView::from_index).unwrap_or(SidebarView::Files);
        ws.remote_id = get_string(&kf, g, "remote");
        ws.preview_tabs = get_string(&kf, g, "preview_tabs");
        ws.editor_tabs = get_string(&kf, g, "editor_tabs");
        if kf.has_key(g, "Explorer") {
            ws.panels = Some(SavedLayout::read(&kf, g, b"Session"));
        }
    }
    let current = kf.integer("Session", "current").unwrap_or(0).wrapping_sub(1);
    let n = s.workspaces.len() as i32;
    if n == 0 {
        return None;
    }
    s.current = current.clamp(0, n - 1);
    Some(s)
}

impl Session {
    /// Save the session to path (its folder made); the error of GLib when it
    /// fails
    pub fn save(&self, path: &[u8]) -> Result<(), gtk4::glib::Error> {
        let kf = KeyFile::new();
        kf.set_integer("Session", "workspaces", self.workspaces.len() as i32);
        kf.set_integer("Session", "current", self.current.wrapping_add(1));
        for (i, ws) in self.workspaces.iter().enumerate() {
            let group = format!("Workspace {}", i + 1);
            let g = group.as_str();
            let set = |key: &str, value: &Option<Vec<u8>>| {
                if let Some(v) = value {
                    kf.set_string(g, key, v);
                }
            };
            kf.set_string(g, "dir", &ws.dir);
            kf.set_strings(g, "expanded", &ws.expanded);
            set("selected", &ws.selected);
            kf.set_boolean(g, "hidden", ws.show_hidden);
            kf.set_integer(g, "sort", ws.sort_mode as i32);
            if ws.view != SidebarView::Files {
                kf.set_integer(g, "view", ws.view as i32);
            }
            kf.set_strings(g, "tabs", &ws.tabs);
            set("remote", &ws.remote_id);
            set("preview_tabs", &ws.preview_tabs);
            set("editor_tabs", &ws.editor_tabs);
            if let Some(panels) = &ws.panels {
                panels.write(&kf, g, false);
            }
        }
        kf.save_to(path)
    }
}

/* Saved workspaces */

fn snapshot_id_valid(id: &[u8]) -> bool {
    !id.is_empty() && id.len() <= SNAPSHOT_ID_MAX && id.iter().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// The bookmark target of a saved workspace, None for an invalid id
pub fn session_target_make(id: &[u8]) -> Option<Vec<u8>> {
    snapshot_id_valid(id).then(|| [TARGET_PREFIX, id].concat())
}

/// The id of a saved workspace's bookmark target, None for another target
pub fn session_target_id(target: &[u8]) -> Option<&[u8]> {
    target.strip_prefix(TARGET_PREFIX).filter(|id| snapshot_id_valid(id))
}

/// A new random id
pub fn session_snapshot_new_id() -> Vec<u8> {
    let (a, b) = (gtk4::glib::random_int(), gtk4::glib::random_int());
    format!("{a:08x}{b:08x}").into_bytes()
}

/// The file of a saved workspace, None for an invalid id
pub fn session_snapshot_path(id: &[u8]) -> Option<Vec<u8>> {
    snapshot_id_valid(id).then(|| config_file(&[b"sessions", &[id, b".ini"].concat()]))
}

/// Delete the file of a saved workspace
pub fn session_snapshot_remove(id: &[u8]) {
    if let Some(path) = session_snapshot_path(id) {
        let _ = std::fs::remove_file(glib::path_from_bytes(&path));
    }
}

/* Recent folders and files */

/// path first in list (moved there when in it), at most RECENT_MAX kept
pub fn recent_list_add(list: &mut Vec<Vec<u8>>, path: &[u8]) {
    let p = glib::until_nul(path);
    if p.is_empty() {
        return;
    }
    if let Some(i) = list.iter().position(|s| s == p) {
        list.remove(i);
    }
    list.insert(0, p.to_vec());
    list.truncate(RECENT_MAX);
}

pub fn recent_default_path() -> Vec<u8> {
    config_file(&[b"recent.ini"])
}

/// The recent lists of the file at path (empty when it does not load)
pub fn recent_list_load(path: &[u8]) -> RecentList {
    let mut r = RecentList::default();
    let kf = KeyFile::new();
    if kf.load(path, 0) {
        for (key, list) in [("folders", &mut r.folders), ("files", &mut r.files)] {
            for item in kf.string_list("Recent", key).unwrap_or_default() {
                if list.len() >= RECENT_MAX {
                    break;
                }
                if !item.is_empty() {
                    list.push(item.clone());
                }
            }
        }
    }
    r
}

impl RecentList {
    /// Save the lists to path (its folder made); the error of GLib when it fails
    pub fn save(&self, path: &[u8]) -> Result<(), gtk4::glib::Error> {
        let kf = KeyFile::new();
        kf.set_strings("Recent", "folders", &self.folders);
        kf.set_strings("Recent", "files", &self.files);
        kf.save_to(path)
    }
}
