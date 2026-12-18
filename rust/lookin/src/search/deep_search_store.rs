//! Saved Deep Search criteria (search/deep_search_store.rs)

#![forbid(unsafe_code)]

use crate::core::app_paths::app_config_path;
use crate::core::file_types::file_family_name;
use crate::gettext::tr;
use crate::glib::{self, cstring, path_bytes, path_from_bytes, Gboolean, KeyFile};
use std::ffi::{c_int, CStr, CString};

const GROUP: &CStr = c"DeepSearch";
const SEARCH_ID_MAX: usize = 32;
const TARGET_PREFIX: &[u8] = b"lookinfiles-search://";
/// Stable config names of FileFamily (FILE_FAMILY_DOCUMENTS .. FILE_FAMILY_PROGRAMS)
const FAMILY_KEYS: [&CStr; 7] = [c"documents", c"images", c"videos", c"audio", c"archives", c"code", c"programs"];
const FAMILY_OTHER: c_int = 7;
// DeepKind
const KIND_ANY: c_int = 0;
const KIND_FILES: c_int = 1;
const KIND_FOLDERS: c_int = 2;

/// TextSearchOptions
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextSearchOptions {
    pub match_case: Gboolean,
    pub whole_word: Gboolean,
    pub regex: Gboolean,
    pub fuzzy: Gboolean,
}

/// Saved criteria of a Deep Search; a text field is None when unset
#[derive(Clone, Debug, PartialEq)]
pub struct SavedDeepSearch {
    pub folder: Option<CString>,
    pub use_current_folder: bool,
    pub name: Option<CString>,
    pub extensions: Option<CString>,
    pub family: c_int,
    pub content: Option<CString>,
    pub content_opts: TextSearchOptions,
    pub kind: c_int,
    pub min_size: Option<CString>,
    pub max_size: Option<CString>,
    pub after: Option<CString>,
    pub before: Option<CString>,
    pub exclude: Option<CString>,
    pub depth: Option<CString>,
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
            family: -1,
            content: None,
            content_opts: TextSearchOptions::default(),
            kind: KIND_ANY,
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
fn get_nonempty(kf: &KeyFile, key: &CStr) -> Option<CString> {
    kf.string(GROUP, key).filter(|v| !v.is_empty()).map(|v| cstring(&v))
}

/// The saved search of a file (None: missing or not one)
pub fn deep_search_store_load(path: &[u8]) -> Option<SavedDeepSearch> {
    let kf = KeyFile::new();
    if !kf.load(&cstring(path), 0) || !kf.has_group(GROUP) {
        return None;
    }
    let get_bool = |key: &CStr, fallback: bool| kf.boolean(GROUP, key).unwrap_or(fallback);
    let mut s = SavedDeepSearch::default();
    s.use_current_folder = get_bool(c"use_current_folder", false);
    if !s.use_current_folder {
        s.folder = get_nonempty(&kf, c"folder");
    }
    s.name = get_nonempty(&kf, c"name");
    s.family = get_nonempty(&kf, c"category")
        .and_then(|c| FAMILY_KEYS.iter().position(|k| *k == c.as_c_str()))
        .map_or(-1, |i| i as c_int);
    if s.family < 0 {
        s.extensions = get_nonempty(&kf, c"extensions");
    }
    s.content = get_nonempty(&kf, c"content");
    s.content_opts.match_case = get_bool(c"match_case", false) as Gboolean;
    s.content_opts.whole_word = get_bool(c"whole_word", false) as Gboolean;
    s.content_opts.regex = get_bool(c"regex", false) as Gboolean;
    s.content_opts.fuzzy = (s.content_opts.regex == 0 && get_bool(c"fuzzy", false)) as Gboolean;
    s.kind = match get_nonempty(&kf, c"type").as_ref().map(|t| t.to_bytes()) {
        Some(b"files") => KIND_FILES,
        Some(b"folders") => KIND_FOLDERS,
        _ => KIND_ANY,
    };
    s.min_size = get_nonempty(&kf, c"min_size");
    s.max_size = get_nonempty(&kf, c"max_size");
    s.after = get_nonempty(&kf, c"after");
    s.before = get_nonempty(&kf, c"before");
    s.exclude = get_nonempty(&kf, c"exclude");
    s.depth = get_nonempty(&kf, c"depth");
    s.hidden = get_bool(c"hidden", false);
    s.one_filesystem = get_bool(c"one_filesystem", true);
    Some(s)
}

/// Write a saved search to its file; the error of GLib when it fails
/// (None: no detail)
pub fn deep_search_store_save(s: &SavedDeepSearch, path: &[u8]) -> Result<(), Option<gtk4::glib::Error>> {
    let kf = KeyFile::new();
    let set_nonempty = |key: &CStr, val: &Option<CString>| {
        if let Some(v) = val.as_deref().filter(|v| !v.is_empty()) {
            kf.set_string(GROUP, key, v);
        }
    };
    // Always written so the [DeepSearch] group exists even when all criteria are empty
    kf.set_boolean(GROUP, c"use_current_folder", s.use_current_folder);
    if !s.use_current_folder {
        set_nonempty(c"folder", &s.folder);
    }
    set_nonempty(c"name", &s.name);
    if (0..FAMILY_OTHER).contains(&s.family) {
        kf.set_string(GROUP, c"category", FAMILY_KEYS[s.family as usize]);
    } else {
        set_nonempty(c"extensions", &s.extensions);
    }
    set_nonempty(c"content", &s.content);
    if s.content_opts.match_case != 0 {
        kf.set_boolean(GROUP, c"match_case", true);
    }
    if s.content_opts.whole_word != 0 {
        kf.set_boolean(GROUP, c"whole_word", true);
    }
    if s.content_opts.regex != 0 {
        kf.set_boolean(GROUP, c"regex", true);
    } else if s.content_opts.fuzzy != 0 {
        kf.set_boolean(GROUP, c"fuzzy", true);
    }
    match s.kind {
        KIND_FILES => kf.set_string(GROUP, c"type", c"files"),
        KIND_FOLDERS => kf.set_string(GROUP, c"type", c"folders"),
        _ => {}
    }
    for (key, val) in [(c"min_size", &s.min_size), (c"max_size", &s.max_size), (c"after", &s.after),
                       (c"before", &s.before), (c"exclude", &s.exclude), (c"depth", &s.depth)] {
        set_nonempty(key, val);
    }
    if s.hidden {
        kf.set_boolean(GROUP, c"hidden", true);
    }
    if !s.one_filesystem {
        kf.set_boolean(GROUP, c"one_filesystem", false);
    }
    kf.save_to(&cstring(path))
}

/// The name a bookmark of the search gets by default
pub fn saved_deep_search_default_name(s: Option<&SavedDeepSearch>) -> Vec<u8> {
    if let Some(s) = s {
        let text = |v: &Option<CString>| v.as_ref().map(|v| v.to_bytes().to_vec()).filter(|v| !v.is_empty());
        if let Some(v) = text(&s.name).or_else(|| text(&s.content)).or_else(|| text(&s.extensions)) {
            return v;
        }
        if (0..FAMILY_OTHER).contains(&s.family) {
            return file_family_name(s.family).to_bytes().to_vec();
        }
        if !s.use_current_folder {
            if let Some(folder) = text(&s.folder) {
                return glib::basename(&folder).to_vec();
            }
        }
    }
    tr("Deep Search").into_bytes()
}
