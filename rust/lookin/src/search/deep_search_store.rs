//! Saved Deep Search criteria (src/search/deep_search_store.h)

use crate::core::app_paths::app_config_dir;
use crate::gettext::tr;
use crate::glib::{self, cstr, cstring, strdup, Gboolean, KeyFile};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;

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
pub struct TextSearchOptions {
    pub match_case: Gboolean,
    pub whole_word: Gboolean,
    pub regex: Gboolean,
    pub fuzzy: Gboolean,
}

/// SavedDeepSearch
#[repr(C)]
pub struct SavedDeepSearch {
    pub folder: *mut c_char,
    pub use_current_folder: Gboolean,
    pub name: *mut c_char,
    pub extensions: *mut c_char,
    pub family: c_int,
    pub content: *mut c_char,
    pub content_opts: TextSearchOptions,
    pub kind: c_int,
    pub min_size: *mut c_char,
    pub max_size: *mut c_char,
    pub after: *mut c_char,
    pub before: *mut c_char,
    pub exclude: *mut c_char,
    pub depth: *mut c_char,
    pub hidden: Gboolean,
    pub one_filesystem: Gboolean,
}

extern "C" {
    fn file_family_name(family: c_int) -> *const c_char;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_random_int() -> u32;
    fn g_path_get_basename(file_name: *const c_char) -> *mut c_char;
    fn g_unlink(filename: *const c_char) -> c_int;
    fn g_key_file_has_group(kf: *mut c_void, group: *const c_char) -> Gboolean;
}

fn empty() -> SavedDeepSearch {
    let opts = TextSearchOptions { match_case: 0, whole_word: 0, regex: 0, fuzzy: 0 };
    SavedDeepSearch {
        folder: null_mut(),
        use_current_folder: 0,
        name: null_mut(),
        extensions: null_mut(),
        family: -1,
        content: null_mut(),
        content_opts: opts,
        kind: KIND_ANY,
        min_size: null_mut(),
        max_size: null_mut(),
        after: null_mut(),
        before: null_mut(),
        exclude: null_mut(),
        depth: null_mut(),
        hidden: 0,
        one_filesystem: 1,
    }
}

/// # Safety
/// `s` is NULL or points to a SavedDeepSearch.
#[no_mangle]
pub unsafe extern "C" fn saved_deep_search_init(s: *mut SavedDeepSearch) {
    if !s.is_null() {
        s.write(empty());
    }
}

/// # Safety
/// `s` is NULL or an initialized SavedDeepSearch.
#[no_mangle]
pub unsafe extern "C" fn saved_deep_search_clear(s: *mut SavedDeepSearch) {
    let Some(x) = s.as_mut() else { return };
    for p in [x.folder, x.name, x.extensions, x.content, x.min_size, x.max_size, x.after, x.before, x.exclude, x.depth] {
        glib::g_free(p.cast());
    }
    saved_deep_search_init(s);
}

/// # Safety
/// `s` is NULL or from deep_search_store_load() (or g_new'd and initialized).
#[no_mangle]
pub unsafe extern "C" fn saved_deep_search_free(s: *mut SavedDeepSearch) {
    if s.is_null() {
        return;
    }
    saved_deep_search_clear(s);
    glib::g_free(s.cast());
}

fn search_id_valid(id: &[u8]) -> bool {
    !id.is_empty() && id.len() <= SEARCH_ID_MAX && id.iter().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// # Safety
/// `id` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn deep_search_target_make(id: *const c_char) -> *mut c_char {
    match cstr(id).filter(|i| search_id_valid(i)) {
        Some(id) => strdup(&[TARGET_PREFIX, id].concat()),
        None => null_mut(),
    }
}

/// # Safety
/// `target` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn deep_search_target_id(target: *const c_char) -> *const c_char {
    match cstr(target).and_then(|t| t.strip_prefix(TARGET_PREFIX)) {
        Some(id) if search_id_valid(id) => target.add(TARGET_PREFIX.len()),
        _ => std::ptr::null(),
    }
}

#[no_mangle]
pub extern "C" fn deep_search_store_new_id() -> *mut c_char {
    // SAFETY: GLib's random generator
    let (a, b) = unsafe { (g_random_int(), g_random_int()) };
    strdup(format!("{a:08x}{b:08x}").as_bytes())
}

/// # Safety
/// `id` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn deep_search_store_path(id: *const c_char) -> *mut c_char {
    let Some(id) = cstr(id).filter(|i| search_id_valid(i)) else { return null_mut() };
    let dir = app_config_dir();
    let name = cstring(&[id, b".ini"].concat());
    let path = g_build_filename(dir, c"searches".as_ptr(), name.as_ptr(), std::ptr::null::<c_char>());
    glib::g_free(dir.cast());
    path
}

/// # Safety
/// `id` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn deep_search_store_remove(id: *const c_char) {
    let path = deep_search_store_path(id);
    if !path.is_null() {
        g_unlink(path);
    }
    glib::g_free(path.cast());
}

/// A key's value, None when missing or empty
fn get_nonempty(kf: &KeyFile, key: &CStr) -> Option<Vec<u8>> {
    kf.string(GROUP, key).filter(|v| !v.is_empty())
}

fn dup(v: Option<Vec<u8>>) -> *mut c_char {
    v.map_or(null_mut(), |v| strdup(&v))
}

/// # Safety
/// `path` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn deep_search_store_load(path: *const c_char) -> *mut SavedDeepSearch {
    if path.is_null() {
        return null_mut();
    }
    let kf = KeyFile::new();
    if !kf.load(CStr::from_ptr(path), 0) || g_key_file_has_group(kf.as_ptr(), GROUP.as_ptr()) == 0 {
        return null_mut();
    }
    let get_bool = |key: &CStr, fallback: bool| kf.boolean(GROUP, key).unwrap_or(fallback) as Gboolean;
    let mut s = empty();
    s.use_current_folder = get_bool(c"use_current_folder", false);
    if s.use_current_folder == 0 {
        s.folder = dup(get_nonempty(&kf, c"folder"));
    }
    s.name = dup(get_nonempty(&kf, c"name"));
    s.family = get_nonempty(&kf, c"category").and_then(|c| FAMILY_KEYS.iter().position(|k| k.to_bytes() == c)).map_or(-1, |i| i as c_int);
    if s.family < 0 {
        s.extensions = dup(get_nonempty(&kf, c"extensions"));
    }
    s.content = dup(get_nonempty(&kf, c"content"));
    s.content_opts.match_case = get_bool(c"match_case", false);
    s.content_opts.whole_word = get_bool(c"whole_word", false);
    s.content_opts.regex = get_bool(c"regex", false);
    s.content_opts.fuzzy = (s.content_opts.regex == 0 && get_bool(c"fuzzy", false) != 0) as Gboolean;
    s.kind = match get_nonempty(&kf, c"type").as_deref() {
        Some(b"files") => KIND_FILES,
        Some(b"folders") => KIND_FOLDERS,
        _ => KIND_ANY,
    };
    s.min_size = dup(get_nonempty(&kf, c"min_size"));
    s.max_size = dup(get_nonempty(&kf, c"max_size"));
    s.after = dup(get_nonempty(&kf, c"after"));
    s.before = dup(get_nonempty(&kf, c"before"));
    s.exclude = dup(get_nonempty(&kf, c"exclude"));
    s.depth = dup(get_nonempty(&kf, c"depth"));
    s.hidden = get_bool(c"hidden", false);
    s.one_filesystem = get_bool(c"one_filesystem", true);
    let p = glib::g_malloc0(std::mem::size_of::<SavedDeepSearch>()) as *mut SavedDeepSearch;
    p.write(s);
    p
}

/// # Safety
/// `s` is NULL or a SavedDeepSearch; `path` NULL or a C string; `error`
/// NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn deep_search_store_save(s: *const SavedDeepSearch, path: *const c_char, error: *mut *mut c_void) -> Gboolean {
    let Some(s) = s.as_ref() else { return 0 };
    if path.is_null() {
        return 0;
    }
    let kf = KeyFile::new();
    let set_nonempty = |key: &CStr, val: *mut c_char| {
        if cstr(val).is_some_and(|v| !v.is_empty()) {
            kf.set_string(GROUP, key, CStr::from_ptr(val));
        }
    };
    // Always written so the [DeepSearch] group exists even when all criteria are empty
    kf.set_boolean(GROUP, c"use_current_folder", s.use_current_folder != 0);
    if s.use_current_folder == 0 {
        set_nonempty(c"folder", s.folder);
    }
    set_nonempty(c"name", s.name);
    if (0..FAMILY_OTHER).contains(&s.family) {
        kf.set_string(GROUP, c"category", FAMILY_KEYS[s.family as usize]);
    } else {
        set_nonempty(c"extensions", s.extensions);
    }
    set_nonempty(c"content", s.content);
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
    for (key, val) in [(c"min_size", s.min_size), (c"max_size", s.max_size), (c"after", s.after), (c"before", s.before), (c"exclude", s.exclude), (c"depth", s.depth)] {
        set_nonempty(key, val);
    }
    if s.hidden != 0 {
        kf.set_boolean(GROUP, c"hidden", true);
    }
    if s.one_filesystem == 0 {
        kf.set_boolean(GROUP, c"one_filesystem", false);
    }
    kf.save(CStr::from_ptr(path), error)
}

/// # Safety
/// `s` is NULL or a SavedDeepSearch.
#[no_mangle]
pub unsafe extern "C" fn saved_deep_search_default_name(s: *const SavedDeepSearch) -> *mut c_char {
    if let Some(s) = s.as_ref() {
        let text = |p: *mut c_char| cstr(p).filter(|v| !v.is_empty());
        if let Some(v) = text(s.name).or_else(|| text(s.content)).or_else(|| text(s.extensions)) {
            return strdup(v);
        }
        if (0..FAMILY_OTHER).contains(&s.family) {
            return strdup(cstr(file_family_name(s.family)).unwrap_or_default());
        }
        if s.use_current_folder == 0 {
            if let Some(folder) = text(s.folder) {
                return g_path_get_basename(cstring(folder).as_ptr());
            }
        }
    }
    strdup(tr("Deep Search").as_bytes())
}
