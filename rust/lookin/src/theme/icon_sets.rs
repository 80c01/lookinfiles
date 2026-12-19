//! Icon sets (theme/icon_sets.rs): alternative looks for the interface
//! and file icons, chosen by a theme.
//!
//! The files of a set are "unthemed" icons of the display's icon theme,
//! found through a search path (user set) or a resource path (built-in
//! set). Their unique lookin-set- names cannot match an icon of the system
//! theme, and icons.c lists them before the default icons in every icon it
//! shows, so changing the paths makes GTK redraw every image.

#![forbid(unsafe_code)]

use crate::glib::{path_bytes, path_from_bytes};
use crate::theme::theme_store::theme_store_icon_set_valid;
use std::cell::RefCell;
use std::path::{Path, PathBuf};

const BUILTIN_PREFIX: &str = "/org/lookin/iconsets";

#[derive(Default)]
struct Current {
    /// The set in use
    id: Option<Vec<u8>>,
    /// Search path entry added for the set
    search_dir: Option<PathBuf>,
    /// Resource path entry added for the set
    resource_path: Option<String>,
}

thread_local! {
    static CURRENT: RefCell<Current> = RefCell::new(Current::default());
}

/// ~/.config/lookinfiles/icons
pub fn icon_sets_user_dir() -> PathBuf {
    crate::core::app_paths::app_config_path().join("icons")
}

/// Name of the set in use, None for the default icons
pub fn icon_sets_current() -> Option<Vec<u8>> {
    CURRENT.with_borrow(|c| c.id.clone())
}

/// The path list without `remove`, then `add` appended
fn replace_path<T: PartialEq + Clone>(paths: Vec<T>, remove: Option<&T>, add: Option<&T>) -> Vec<T> {
    let mut out: Vec<T> = paths.into_iter().filter(|p| Some(p) != remove).collect();
    if let Some(a) = add {
        out.push(a.clone());
    }
    out
}

/// The names of a folder (none when it cannot be opened)
fn dir_names(dir: &Path) -> Vec<Vec<u8>> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries.flatten().map(|e| path_bytes(Path::new(&e.file_name())).into_owned()).collect()
}

/// True when dir holds at least one icon file of a set (lookin-set-*.svg)
fn has_set_files(dir: &Path) -> bool {
    dir_names(dir).iter().any(|e| e.starts_with(b"lookin-set-") && e.ends_with(b".svg"))
}

/// The children of a resource path, None when it does not exist
fn resource_children(path: &str) -> Option<Vec<String>> {
    gtk4::gio::resources_enumerate_children(path, gtk4::gio::ResourceLookupFlags::NONE)
        .ok()
        .map(|v| v.into_iter().map(String::from).collect())
}

fn builtin_path(id: &[u8]) -> String {
    format!("{BUILTIN_PREFIX}/{}", String::from_utf8_lossy(id))
}

fn warn(message: &str) {
    gtk4::glib::g_warning!(None::<&str>, "{}", message);
}

/// Use the set named id (None or "default": the default icons). An unknown
/// set leaves the default icons. Does nothing when already in use.
pub fn icon_sets_use(id: Option<&[u8]>) {
    let mut id = id.map(<[u8]>::to_vec);
    if id.as_deref().is_some_and(|s| s == b"default" || !theme_store_icon_set_valid(s)) {
        id = None;
    }
    if CURRENT.with_borrow(|c| c.id == id) {
        return;
    }
    let Some(display) = gtk4::gdk::Display::default() else { return };
    let theme = gtk4::IconTheme::for_display(&display);

    let mut search_dir = None;
    let mut resource_path = None;
    if let Some(set) = id.clone() {
        let name = String::from_utf8_lossy(&set).into_owned();
        let dir = icon_sets_user_dir().join(path_from_bytes(&set));
        let dir_is = dir.is_dir();
        if dir_is && has_set_files(&dir) {
            search_dir = Some(dir);
        } else {
            if dir_is {
                warn(&format!("icon set \"{name}\": {} has no lookin-set-<icon>.svg file, ignored", dir.display()));
            }
            if resource_children(&builtin_path(&set)).is_some() {
                resource_path = Some(builtin_path(&set));
            } else {
                warn(&format!("icon set \"{name}\" not found (built in, or in ~/.config/lookinfiles/icons)"));
                id = None;
            }
        }
    }

    let (old_search, old_resource) = CURRENT.with_borrow(|c| (c.search_dir.clone(), c.resource_path.clone()));
    let search = replace_path(theme.search_path(), old_search.as_ref(), search_dir.as_ref());
    let search_refs: Vec<&Path> = search.iter().map(PathBuf::as_path).collect();
    theme.set_search_path(&search_refs);
    let resources: Vec<String> = theme.resource_path().into_iter().map(String::from).collect();
    let resources = replace_path(resources, old_resource.as_ref(), resource_path.as_ref());
    let resource_refs: Vec<&str> = resources.iter().map(String::as_str).collect();
    theme.set_resource_path(&resource_refs);

    CURRENT.with_borrow_mut(|c| *c = Current { id, search_dir, resource_path });
}

/// Names of the available sets (built-in, then user sets, sorted, no
/// duplicates)
pub fn icon_sets_list() -> Vec<Vec<u8>> {
    let mut names: Vec<Vec<u8>> = Vec::new();
    for child in resource_children(BUILTIN_PREFIX).unwrap_or_default() {
        if let Some(name) = child.strip_suffix('/').filter(|n| !n.is_empty()) {
            names.push(name.as_bytes().to_vec());
        }
    }
    let dir = icon_sets_user_dir();
    for entry in dir_names(&dir) {
        let known = names.contains(&entry);
        if !known && dir.join(path_from_bytes(&entry)).is_dir() && theme_store_icon_set_valid(&entry) {
            names.push(entry);
        }
    }
    names.sort();
    names
}
