//! Saved Deep Search criteria (search/deep_search_store.rs)

#![forbid(unsafe_code)]

use crate::core::app_paths::app_config_path;
use crate::core::file_types::FileFamily;
use crate::gettext::tr;
use crate::glib::{self, path_bytes, path_from_bytes, KeyFile};
use crate::search::deep_query::EntryFilter;

const GROUP: &str = "DeepSearch";
const SEARCH_ID_MAX: usize = 32;
const TARGET_PREFIX: &[u8] = b"lookinfiles-search://";
/// Stable config names of FileFamily (FileFamily::Documents .. FileFamily::Programs)
const FAMILY_KEYS: [&str; 7] = ["documents", "images", "videos", "audio", "archives", "code", "programs"];

pub use crate::search::deep_query::TextSearchOptions;

/// Saved criteria of a Deep Search; a text field is None when unset
#[derive(Clone, Debug, PartialEq)]
pub struct SavedDeepSearch {
    pub folder: Option<Vec<u8>>,
    pub use_current_folder: bool,
    pub name: Option<String>,
    pub extensions: Option<String>,
    pub family: Option<FileFamily>,
    pub content: Option<String>,
    pub content_opts: TextSearchOptions,
    pub kind: EntryFilter,
    pub min_size: Option<String>,
    pub max_size: Option<String>,
    pub after: Option<String>,
    pub before: Option<String>,
    pub exclude: Option<String>,
    pub depth: Option<String>,
    pub hidden: bool,
    pub one_filesystem: bool,
}

impl Default for SavedDeepSearch {
    /// No criterion: any family and kind, on one filesystem
    fn default() -> Self {
        SavedDeepSearch {
            folder: None,
            use_current_folder: false,
            name: None,
            extensions: None,
            family: None,
            content: None,
            content_opts: TextSearchOptions::default(),
            kind: EntryFilter::Any,
            min_size: None,
            max_size: None,
            after: None,
            before: None,
            exclude: None,
            depth: None,
            hidden: false,
            one_filesystem: true,
        }
    }
}

fn search_id_valid(id: &[u8]) -> bool {
    !id.is_empty() && id.len() <= SEARCH_ID_MAX && id.iter().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// The bookmark target of a saved search id (None: invalid id)
pub fn deep_search_target_make(id: &[u8]) -> Option<Vec<u8>> {
    search_id_valid(id).then(|| [TARGET_PREFIX, id].concat())
}

/// The id of a saved search bookmark target (None: not one)
pub fn deep_search_target_id(target: &[u8]) -> Option<&[u8]> {
    target.strip_prefix(TARGET_PREFIX).filter(|id| search_id_valid(id))
}

/// A new random id
pub fn deep_search_store_new_id() -> String {
    let (a, b) = (gtk4::glib::random_int(), gtk4::glib::random_int());
    format!("{a:08x}{b:08x}")
}

/// The file of a saved search (None: invalid id)
pub fn deep_search_store_path(id: &[u8]) -> Option<Vec<u8>> {
    if !search_id_valid(id) {
        return None;
    }
    let dir = app_config_path();
    let dir = path_bytes(&dir);
    Some(glib::build_filename(&glib::build_filename(&dir, b"searches"), &[id, b".ini"].concat()))
}

/// Delete the file of a saved search
pub fn deep_search_store_remove(id: &[u8]) {
    if let Some(path) = deep_search_store_path(id) {
        let _ = std::fs::remove_file(path_from_bytes(&path));
    }
}

/// A key's value, None when missing or empty
fn get_nonempty(kf: &KeyFile, key: &str) -> Option<String> {
    kf.string(GROUP, key).filter(|v| !v.is_empty()).map(|v| crate::glib::lossy(&v))
}

/// The saved search of a file (None: missing or not one)
pub fn deep_search_store_load(path: &[u8]) -> Option<SavedDeepSearch> {
    let kf = KeyFile::new();
    if !kf.load(path, 0) || !kf.has_group(GROUP) {
        return None;
    }
    let get_bool = |key: &str, fallback: bool| kf.boolean(GROUP, key).unwrap_or(fallback);
    let mut s = SavedDeepSearch { use_current_folder: get_bool("use_current_folder", false), ..Default::default() };
    if !s.use_current_folder {
        s.folder = kf.string(GROUP, "folder").filter(|v| !v.is_empty());
    }
    s.name = get_nonempty(&kf, "name");
    s.family = get_nonempty(&kf, "category")
        .and_then(|c| FAMILY_KEYS.iter().position(|k| *k == c.as_str()))
        .map(|i| FileFamily::ALL[i]);
    if s.family.is_none() {
        s.extensions = get_nonempty(&kf, "extensions");
    }
    s.content = get_nonempty(&kf, "content");
    s.content_opts.match_case = get_bool("match_case", false);
    s.content_opts.whole_word = get_bool("whole_word", false);
    s.content_opts.regex = get_bool("regex", false);
    s.content_opts.fuzzy = !s.content_opts.regex && get_bool("fuzzy", false);
    s.kind = match get_nonempty(&kf, "type").as_ref().map(|t| t.as_bytes()) {
        Some(b"files") => EntryFilter::Files,
        Some(b"folders") => EntryFilter::Folders,
        _ => EntryFilter::Any,
    };
    s.min_size = get_nonempty(&kf, "min_size");
    s.max_size = get_nonempty(&kf, "max_size");
    s.after = get_nonempty(&kf, "after");
    s.before = get_nonempty(&kf, "before");
    s.exclude = get_nonempty(&kf, "exclude");
    s.depth = get_nonempty(&kf, "depth");
    s.hidden = get_bool("hidden", false);
    s.one_filesystem = get_bool("one_filesystem", true);
    Some(s)
}

impl SavedDeepSearch {
    /// Write a saved search to its file; the error of GLib when it fails
    /// (None: no detail)
    pub fn save(&self, path: &[u8]) -> Result<(), gtk4::glib::Error> {
        let kf = KeyFile::new();
        let set_nonempty = |key: &str, val: &Option<String>| {
            if let Some(v) = val.as_deref().filter(|v| !v.is_empty()) {
                kf.set_string(GROUP, key, v.as_bytes());
            }
        };
        // Always written so the [DeepSearch] group exists even when all criteria are empty
        kf.set_boolean(GROUP, "use_current_folder", self.use_current_folder);
        if !self.use_current_folder {
            if let Some(folder) = self.folder.as_ref().filter(|f| !f.is_empty()) {
                kf.set_string(GROUP, "folder", folder);
            }
        }
        set_nonempty("name", &self.name);
        if let Some(family) = self.family.filter(|&f| f != FileFamily::Other) {
            kf.set_string(GROUP, "category", (FAMILY_KEYS[family as usize]).as_bytes());
        } else {
            set_nonempty("extensions", &self.extensions);
        }
        set_nonempty("content", &self.content);
        if self.content_opts.match_case {
            kf.set_boolean(GROUP, "match_case", true);
        }
        if self.content_opts.whole_word {
            kf.set_boolean(GROUP, "whole_word", true);
        }
        if self.content_opts.regex {
            kf.set_boolean(GROUP, "regex", true);
        } else if self.content_opts.fuzzy {
            kf.set_boolean(GROUP, "fuzzy", true);
        }
        match self.kind {
            EntryFilter::Files => kf.set_string(GROUP, "type", "files".as_bytes()),
            EntryFilter::Folders => kf.set_string(GROUP, "type", "folders".as_bytes()),
            _ => {}
        }
        for (key, val) in [
            ("min_size", &self.min_size),
            ("max_size", &self.max_size),
            ("after", &self.after),
            ("before", &self.before),
            ("exclude", &self.exclude),
            ("depth", &self.depth),
        ] {
            set_nonempty(key, val);
        }
        if self.hidden {
            kf.set_boolean(GROUP, "hidden", true);
        }
        if !self.one_filesystem {
            kf.set_boolean(GROUP, "one_filesystem", false);
        }
        kf.save_to(path)
    }
}

/// The name a bookmark of the search gets by default
pub fn saved_deep_search_default_name(s: Option<&SavedDeepSearch>) -> Vec<u8> {
    if let Some(s) = s {
        let text = |v: &Option<String>| v.as_ref().map(|v| v.as_bytes().to_vec()).filter(|v| !v.is_empty());
        if let Some(v) = text(&s.name).or_else(|| text(&s.content)).or_else(|| text(&s.extensions)) {
            return v;
        }
        if let Some(family) = s.family.filter(|&f| f != FileFamily::Other) {
            return family.name().as_bytes().to_vec();
        }
        if !s.use_current_folder {
            if let Some(folder) = s.folder.as_ref().filter(|f| !f.is_empty()) {
                return glib::basename(folder).to_vec();
            }
        }
    }
    tr("Deep Search").into_bytes()
}
