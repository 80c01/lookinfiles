//! What LookinFiles remembers between launches (workspace/session_store.rs)

#![forbid(unsafe_code)]

use crate::core::app_paths::app_config_path;
use crate::core::view_modes::SidebarView;
use crate::core::view_modes::SortMode;
use crate::glib::{self, cstring, KeyFile};
use crate::workspace::layout_store::SavedLayout;
use std::ffi::{c_int, CStr, CString};

const RECENT_MAX: usize = 30;
const TARGET_PREFIX: &[u8] = b"lookinfiles-session://";
const SNAPSHOT_ID_MAX: usize = 32;

/// A workspace as the session keeps it
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionWorkspace {
    pub dir: CString,
    pub expanded: Vec<CString>,
    pub selected: Option<CString>,
    pub show_hidden: bool,
    pub sort_mode: SortMode,
    pub view: SidebarView,
    pub tabs: Vec<CString>,
    pub remote_id: Option<CString>,
    pub preview_tabs: Option<CString>,
    pub editor_tabs: Option<CString>,
    pub panels: Option<SavedLayout>,
}

/// The workspaces, and the index of the one shown
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub workspaces: Vec<SessionWorkspace>,
    pub current: c_int,
}

/// The recent folders and files, the latest first
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecentList {
    pub folders: Vec<CString>,
    pub files: Vec<CString>,
}

fn cstrings(items: &[&[u8]]) -> Vec<CString> {
    items.iter().map(|i| cstring(i)).collect()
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
            dir: cstring(dir),
            expanded: cstrings(expanded),
            selected: selected.filter(|s| !s.is_empty()).map(cstring),
            show_hidden,
            sort_mode,
            tabs: cstrings(tabs),
            ..Default::default()
        });
        self.workspaces.last_mut().unwrap()
    }
}

/// The configuration folder's file of parts
fn config_file(parts: &[&[u8]]) -> CString {
    let mut path = app_config_path();
    for p in parts {
        path.push(glib::path_from_bytes(glib::until_nul(p)));
    }
    cstring(&glib::path_bytes(&path))
}

pub fn session_default_path() -> CString {
    config_file(&[b"session.ini"])
}

/// A string list key, empty when missing
fn get_list(kf: &KeyFile, group: &CStr, key: &CStr) -> Vec<CString> {
    kf.string_list(group, key).unwrap_or_default().iter().map(|i| cstring(i)).collect()
}

/// A string key, None when missing
fn get_string(kf: &KeyFile, group: &CStr, key: &CStr) -> Option<CString> {
    kf.string(group, key).map(|v| cstring(&v))
}

/// The session of the file at path; None when it does not load or keeps no
/// workspace
pub fn session_load(path: &CStr) -> Option<Session> {
    let kf = KeyFile::new();
    if !kf.load(path, 0) {
        return None;
    }
    let mut s = Session::new();
    let count = kf.integer(c"Session", c"workspaces").unwrap_or(0);
    for i in 0..count {
        let group = cstring(format!("Workspace {}", i + 1).as_bytes());
        let g = group.as_c_str();
        let Some(dir) = kf.string(g, c"dir").filter(|d| !d.is_empty()) else { continue };
        let selected = kf.string(g, c"selected");
        let ws = s.add_workspace(
            &dir,
            &[],
            selected.as_deref(),
            kf.boolean(g, c"hidden").unwrap_or(false),
            kf.integer(g, c"sort").and_then(SortMode::from_index).unwrap_or(SortMode::Name),
            &[],
        );
        ws.expanded = get_list(&kf, g, c"expanded");
        ws.tabs = get_list(&kf, g, c"tabs");
        ws.view = kf.integer(g, c"view").and_then(SidebarView::from_index).unwrap_or(SidebarView::Files);
        ws.remote_id = get_string(&kf, g, c"remote");
        ws.preview_tabs = get_string(&kf, g, c"preview_tabs");
        ws.editor_tabs = get_string(&kf, g, c"editor_tabs");
        if kf.has_key(g, c"Explorer") {
            ws.panels = Some(SavedLayout::read(&kf, g, b"Session"));
        }
    }
    let current = kf.integer(c"Session", c"current").unwrap_or(0).wrapping_sub(1);
    let n = s.workspaces.len() as c_int;
    if n == 0 {
        return None;
    }
    s.current = current.clamp(0, n - 1);
    Some(s)
}

/// Save the session to path (its folder made); the error of GLib when it
/// fails
pub fn session_save(session: &Session, path: &CStr) -> Result<(), Option<gtk4::glib::Error>> {
    let kf = KeyFile::new();
    kf.set_integer(c"Session", c"workspaces", session.workspaces.len() as c_int);
    kf.set_integer(c"Session", c"current", session.current.wrapping_add(1));
    for (i, ws) in session.workspaces.iter().enumerate() {
        let group = cstring(format!("Workspace {}", i + 1).as_bytes());
        let g = group.as_c_str();
        let set = |key: &CStr, value: &Option<CString>| {
            if let Some(v) = value {
                kf.set_string(g, key, v);
            }
        };
        kf.set_string(g, c"dir", &ws.dir);
        kf.set_strings(g, c"expanded", &ws.expanded);
        set(c"selected", &ws.selected);
        kf.set_boolean(g, c"hidden", ws.show_hidden);
        kf.set_integer(g, c"sort", ws.sort_mode as c_int);
        if ws.view != SidebarView::Files {
            kf.set_integer(g, c"view", ws.view as c_int);
        }
        kf.set_strings(g, c"tabs", &ws.tabs);
        set(c"remote", &ws.remote_id);
        set(c"preview_tabs", &ws.preview_tabs);
        set(c"editor_tabs", &ws.editor_tabs);
        if let Some(panels) = &ws.panels {
            panels.write(&kf, g, false);
        }
    }
    kf.save_to(path).map_err(Some)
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
pub fn session_snapshot_path(id: &[u8]) -> Option<CString> {
    snapshot_id_valid(id).then(|| config_file(&[b"sessions", &[id, b".ini"].concat()]))
}

/// Delete the file of a saved workspace
pub fn session_snapshot_remove(id: &[u8]) {
    if let Some(path) = session_snapshot_path(id) {
        let _ = std::fs::remove_file(glib::path_from_bytes(path.to_bytes()));
    }
}

/* Recent folders and files */

/// path first in list (moved there when in it), at most RECENT_MAX kept
pub fn recent_list_add(list: &mut Vec<CString>, path: &[u8]) {
    let p = glib::until_nul(path);
    if p.is_empty() {
        return;
    }
    if let Some(i) = list.iter().position(|s| s.to_bytes() == p) {
        list.remove(i);
    }
    list.insert(0, cstring(p));
    list.truncate(RECENT_MAX);
}

pub fn recent_default_path() -> CString {
    config_file(&[b"recent.ini"])
}

/// The recent lists of the file at path (empty when it does not load)
pub fn recent_list_load(path: &CStr) -> RecentList {
    let mut r = RecentList::default();
    let kf = KeyFile::new();
    if kf.load(path, 0) {
        for (key, list) in [(c"folders", &mut r.folders), (c"files", &mut r.files)] {
            for item in kf.string_list(c"Recent", key).unwrap_or_default() {
                if list.len() >= RECENT_MAX {
                    break;
                }
                if !item.is_empty() {
                    list.push(cstring(&item));
                }
            }
        }
    }
    r
}

/// Save the lists to path (its folder made); the error of GLib when it fails
pub fn recent_list_save(recent: &RecentList, path: &CStr) -> Result<(), Option<gtk4::glib::Error>> {
    let kf = KeyFile::new();
    kf.set_strings(c"Recent", c"folders", &recent.folders);
    kf.set_strings(c"Recent", c"files", &recent.files);
    kf.save_to(path).map_err(Some)
}
