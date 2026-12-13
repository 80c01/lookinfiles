//! What LookinFiles remembers between launches (src/workspace/session_store.h)

use crate::workspace::layout_store::{saved_layout_free, saved_layout_read, saved_layout_write, SavedLayout};
use crate::core::app_paths::app_config_dir;
use crate::glib::{self, cstr, cstring, strdup, strv, strv_items, GPtrArray, Gboolean, KeyFile};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

const RECENT_MAX: usize = 30;
const TARGET_PREFIX: &[u8] = b"lookinfiles-session://";
const SNAPSHOT_ID_MAX: usize = 32;

/// SessionWorkspace
#[repr(C)]
pub struct SessionWorkspace {
    pub dir: *mut c_char,
    pub expanded: *mut *mut c_char,
    pub selected: *mut c_char,
    pub show_hidden: Gboolean,
    pub sort_mode: c_int,
    pub view: c_int,
    pub tabs: *mut *mut c_char,
    pub remote_id: *mut c_char,
    pub preview_tabs: *mut c_char,
    pub editor_tabs: *mut c_char,
    pub panels: *mut SavedLayout,
}

/// Session
#[repr(C)]
pub struct Session {
    pub workspaces: *mut GPtrArray,
    pub current: c_int,
}

/// RecentList
#[repr(C)]
pub struct RecentList {
    pub folders: *mut GPtrArray,
    pub files: *mut GPtrArray,
}

extern "C" {
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_ptr_array_insert(array: *mut GPtrArray, index: c_int, data: *mut c_void);
    fn g_ptr_array_remove_index(array: *mut GPtrArray, index: c_uint) -> *mut c_void;
    fn g_ptr_array_set_size(array: *mut GPtrArray, length: c_int);
    fn g_random_int() -> u32;
    fn g_unlink(filename: *const c_char) -> c_int;
}

unsafe extern "C" fn workspace_free(data: *mut c_void) {
    let ws = data as *mut SessionWorkspace;
    for s in [(*ws).dir, (*ws).remote_id, (*ws).selected, (*ws).preview_tabs, (*ws).editor_tabs] {
        glib::g_free(s.cast());
    }
    glib::g_strfreev_notify((*ws).expanded.cast());
    glib::g_strfreev_notify((*ws).tabs.cast());
    saved_layout_free((*ws).panels.cast());
    glib::g_free(ws.cast());
}

unsafe extern "C" fn free_string(p: *mut c_void) {
    glib::g_free(p)
}

/// A new g_malloc0'd T
unsafe fn alloc<T>() -> *mut T {
    glib::g_malloc0(std::mem::size_of::<T>()) as *mut T
}

#[no_mangle]
pub extern "C" fn session_new() -> *mut Session {
    // SAFETY: a zeroed Session given its array
    unsafe {
        let s = alloc::<Session>();
        (*s).workspaces = glib::g_ptr_array_new_with_free_func(Some(workspace_free));
        s
    }
}

/// # Safety
/// `session` is NULL or from session_new() / session_load().
#[no_mangle]
pub unsafe extern "C" fn session_free(session: *mut Session) {
    if session.is_null() {
        return;
    }
    glib::g_ptr_array_unref((*session).workspaces);
    glib::g_free(session.cast());
}

/// A copy of v, an empty vector for NULL
unsafe fn copy_strv(v: *const *const c_char) -> *mut *mut c_char {
    let items = strv_items(v.cast());
    strv(&items.iter().map(Vec::as_slice).collect::<Vec<_>>())
}

/// A C string copy, NULL for NULL
unsafe fn dup(s: *const c_char) -> *mut c_char {
    cstr(s).map_or(null_mut(), strdup)
}

/// # Safety
/// `session` is from session_new(); the strings and vectors are NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn session_add_workspace(
    session: *mut Session,
    dir: *const c_char,
    expanded: *const *const c_char,
    selected: *const c_char,
    show_hidden: Gboolean,
    sort_mode: c_int,
    tabs: *const *const c_char,
) -> *mut SessionWorkspace {
    let ws = alloc::<SessionWorkspace>();
    (*ws).dir = dup(dir);
    (*ws).expanded = copy_strv(expanded);
    (*ws).selected = cstr(selected).filter(|s| !s.is_empty()).map_or(null_mut(), strdup);
    (*ws).show_hidden = show_hidden;
    (*ws).sort_mode = sort_mode;
    (*ws).tabs = copy_strv(tabs);
    glib::g_ptr_array_add((*session).workspaces, ws.cast());
    ws
}

/// app_config_dir()/<parts...>
fn config_file(parts: &[&[u8]]) -> *mut c_char {
    let dir = app_config_dir();
    let c: Vec<_> = parts.iter().map(|p| cstring(p)).collect();
    // SAFETY: C strings, the folder freed after the join
    unsafe {
        let path = match c.as_slice() {
            [a] => g_build_filename(dir, a.as_ptr(), std::ptr::null::<c_char>()),
            [a, b] => g_build_filename(dir, a.as_ptr(), b.as_ptr(), std::ptr::null::<c_char>()),
            _ => strdup(cstr(dir).unwrap_or_default()),
        };
        glib::g_free(dir.cast());
        path
    }
}

#[no_mangle]
pub extern "C" fn session_default_path() -> *mut c_char {
    config_file(&[b"session.ini"])
}

/// The path as a CStr, None for NULL
unsafe fn path_of<'a>(path: *const c_char) -> Option<&'a CStr> {
    (!path.is_null()).then(|| CStr::from_ptr(path))
}

/// A string list key, empty when missing
fn get_list(kf: &KeyFile, group: &CStr, key: &CStr) -> *mut *mut c_char {
    let items = kf.string_list(group, key).unwrap_or_default();
    strv(&items.iter().map(Vec::as_slice).collect::<Vec<_>>())
}

/// A string key as a new C string, NULL when missing
fn get_string(kf: &KeyFile, group: &CStr, key: &CStr) -> *mut c_char {
    kf.string(group, key).map_or(null_mut(), |v| strdup(&v))
}

/// # Safety
/// `path` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn session_load(path: *const c_char) -> *mut Session {
    let kf = KeyFile::new();
    if !path_of(path).is_some_and(|p| kf.load(p, 0)) {
        return null_mut();
    }
    let s = session_new();
    let count = kf.integer(c"Session", c"workspaces").unwrap_or(0);
    for i in 0..count {
        let group = cstring(format!("Workspace {}", i + 1).as_bytes());
        let g = group.as_c_str();
        let Some(dir) = kf.string(g, c"dir").filter(|d| !d.is_empty()) else { continue };
        let dir = cstring(&dir);
        let expanded = get_list(&kf, g, c"expanded");
        let tabs = get_list(&kf, g, c"tabs");
        let selected = get_string(&kf, g, c"selected");
        let ws = session_add_workspace(
            s,
            dir.as_ptr(),
            expanded as *const *const c_char,
            selected,
            kf.boolean(g, c"hidden").unwrap_or(false) as Gboolean,
            kf.integer(g, c"sort").unwrap_or(0),
            tabs as *const *const c_char,
        );
        (*ws).view = kf.integer(g, c"view").unwrap_or(0);
        (*ws).remote_id = get_string(&kf, g, c"remote");
        (*ws).preview_tabs = get_string(&kf, g, c"preview_tabs");
        (*ws).editor_tabs = get_string(&kf, g, c"editor_tabs");
        if kf.has_key(g, c"Explorer") {
            (*ws).panels = saved_layout_read(kf.as_ptr(), g.as_ptr(), c"Session".as_ptr());
        }
        glib::g_strfreev_notify(expanded.cast());
        glib::g_strfreev_notify(tabs.cast());
        glib::g_free(selected.cast());
    }
    let current = kf.integer(c"Session", c"current").unwrap_or(0).wrapping_sub(1);
    let n = (*(*s).workspaces).len as c_int;
    if n == 0 {
        session_free(s);
        return null_mut();
    }
    (*s).current = current.clamp(0, n - 1);
    s
}

/// The length of a NULL-terminated vector
unsafe fn strv_len(v: *const *mut c_char) -> usize {
    let mut n = 0;
    while !v.is_null() && !(*v.add(n)).is_null() {
        n += 1;
    }
    n
}

/// # Safety
/// `session` is a Session; `path` a C string; `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn session_save(session: *const Session, path: *const c_char, error: *mut *mut c_void) -> Gboolean {
    let kf = KeyFile::new();
    let workspaces: &[*mut SessionWorkspace] = glib::ptr_array_items((*session).workspaces);
    kf.set_integer(c"Session", c"workspaces", workspaces.len() as c_int);
    kf.set_integer(c"Session", c"current", (*session).current.wrapping_add(1));
    for (i, &ws) in workspaces.iter().enumerate() {
        let ws = &*ws;
        let group = cstring(format!("Workspace {}", i + 1).as_bytes());
        let g = group.as_c_str();
        let set = |key: &CStr, value: *mut c_char| {
            if !value.is_null() {
                kf.set_string(g, key, CStr::from_ptr(value));
            }
        };
        kf.set_string(g, c"dir", path_of(ws.dir).unwrap_or(c""));
        kf.set_string_list(g, c"expanded", ws.expanded as *const *const c_char, strv_len(ws.expanded));
        set(c"selected", ws.selected);
        kf.set_boolean(g, c"hidden", ws.show_hidden != 0);
        kf.set_integer(g, c"sort", ws.sort_mode);
        if ws.view != 0 {
            kf.set_integer(g, c"view", ws.view);
        }
        kf.set_string_list(g, c"tabs", ws.tabs as *const *const c_char, strv_len(ws.tabs));
        set(c"remote", ws.remote_id);
        set(c"preview_tabs", ws.preview_tabs);
        set(c"editor_tabs", ws.editor_tabs);
        if !ws.panels.is_null() {
            saved_layout_write(kf.as_ptr(), g.as_ptr(), ws.panels, 0);
        }
    }
    kf.save(CStr::from_ptr(path), error)
}

/* Saved workspaces */

fn snapshot_id_valid(id: &[u8]) -> bool {
    !id.is_empty() && id.len() <= SNAPSHOT_ID_MAX && id.iter().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// # Safety
/// `id` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn session_target_make(id: *const c_char) -> *mut c_char {
    match cstr(id).filter(|i| snapshot_id_valid(i)) {
        Some(id) => strdup(&[TARGET_PREFIX, id].concat()),
        None => null_mut(),
    }
}

/// # Safety
/// `target` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn session_target_id(target: *const c_char) -> *const c_char {
    match cstr(target).and_then(|t| t.strip_prefix(TARGET_PREFIX)) {
        Some(id) if snapshot_id_valid(id) => target.add(TARGET_PREFIX.len()),
        _ => std::ptr::null(),
    }
}

#[no_mangle]
pub extern "C" fn session_snapshot_new_id() -> *mut c_char {
    // SAFETY: GLib's random generator
    let (a, b) = unsafe { (g_random_int(), g_random_int()) };
    strdup(format!("{a:08x}{b:08x}").as_bytes())
}

/// # Safety
/// `id` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn session_snapshot_path(id: *const c_char) -> *mut c_char {
    match cstr(id).filter(|i| snapshot_id_valid(i)) {
        Some(id) => config_file(&[b"sessions", &[id, b".ini"].concat()]),
        None => null_mut(),
    }
}

/// # Safety
/// `id` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn session_snapshot_remove(id: *const c_char) {
    let path = session_snapshot_path(id);
    if !path.is_null() {
        g_unlink(path);
    }
    glib::g_free(path.cast());
}

/* Recent folders and files */

#[no_mangle]
pub extern "C" fn recent_list_new() -> *mut RecentList {
    // SAFETY: a zeroed RecentList given its arrays
    unsafe {
        let r = alloc::<RecentList>();
        (*r).folders = glib::g_ptr_array_new_with_free_func(Some(free_string));
        (*r).files = glib::g_ptr_array_new_with_free_func(Some(free_string));
        r
    }
}

/// # Safety
/// `recent` is NULL or from recent_list_new() / recent_list_load().
#[no_mangle]
pub unsafe extern "C" fn recent_list_free(recent: *mut RecentList) {
    if recent.is_null() {
        return;
    }
    glib::g_ptr_array_unref((*recent).folders);
    glib::g_ptr_array_unref((*recent).files);
    glib::g_free(recent.cast());
}

/// # Safety
/// `list` is NULL or a GPtrArray of strings freed with g_free; `path` NULL
/// or a C string.
#[no_mangle]
pub unsafe extern "C" fn recent_list_add(list: *mut GPtrArray, path: *const c_char) {
    let Some(p) = cstr(path).filter(|p| !p.is_empty()) else { return };
    if list.is_null() {
        return;
    }
    let items: &[*mut c_char] = glib::ptr_array_items(list);
    if let Some(i) = items.iter().position(|&s| cstr(s) == Some(p)) {
        g_ptr_array_remove_index(list, i as c_uint);
    }
    g_ptr_array_insert(list, 0, strdup(p).cast());
    if (*list).len as usize > RECENT_MAX {
        g_ptr_array_set_size(list, RECENT_MAX as c_int);
    }
}

#[no_mangle]
pub extern "C" fn recent_default_path() -> *mut c_char {
    config_file(&[b"recent.ini"])
}

/// # Safety
/// `path` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn recent_list_load(path: *const c_char) -> *mut RecentList {
    let r = recent_list_new();
    let kf = KeyFile::new();
    if path_of(path).is_some_and(|p| kf.load(p, 0)) {
        for (key, list) in [(c"folders", (*r).folders), (c"files", (*r).files)] {
            for item in kf.string_list(c"Recent", key).unwrap_or_default() {
                if (*list).len as usize >= RECENT_MAX {
                    break;
                }
                if !item.is_empty() {
                    glib::g_ptr_array_add(list, strdup(&item).cast());
                }
            }
        }
    }
    r
}

/// # Safety
/// `recent` is a RecentList; `path` a C string; `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn recent_list_save(recent: *const RecentList, path: *const c_char, error: *mut *mut c_void) -> Gboolean {
    let kf = KeyFile::new();
    for (key, list) in [(c"folders", (*recent).folders), (c"files", (*recent).files)] {
        kf.set_string_list(c"Recent", key, (*list).pdata as *const *const c_char, (*list).len as usize);
    }
    kf.save(CStr::from_ptr(path), error)
}
