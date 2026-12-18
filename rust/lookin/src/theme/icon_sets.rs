//! Icon sets (src/theme/icon_sets.h): alternative looks for the interface
//! and file icons, chosen by a theme.
//!
//! The files of a set are "unthemed" icons of the display's icon theme,
//! found through a search path (user set) or a resource path (built-in
//! set). Their unique lookin-set- names cannot match an icon of the system
//! theme, and icons.c lists them before the default icons in every icon it
//! shows, so changing the paths makes GTK redraw every image.

use crate::core::app_paths::app_config_dir;
use crate::glib::{cstr, cstring, g_strfreev_notify, strv, strv_items, take};
use crate::theme::theme_store::theme_store_icon_set_valid;
use gtk4::ffi as gtk;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::{null, null_mut};

const BUILTIN_PREFIX: &[u8] = b"/org/lookin/iconsets";
const LOG_LEVEL_WARNING: c_int = gtk4::glib::ffi::G_LOG_LEVEL_WARNING as c_int;

extern "C" {
    fn g_resources_enumerate_children(path: *const c_char, flags: c_int, error: *mut *mut c_void) -> *mut *mut c_char;
    fn g_log(domain: *const c_char, level: c_int, format: *const c_char, ...);
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_dir_open(path: *const c_char, flags: u32, error: *mut *mut c_void) -> *mut c_void;
    fn g_dir_read_name(dir: *mut c_void) -> *const c_char;
    fn g_dir_close(dir: *mut c_void);
    fn g_file_test(path: *const c_char, test: c_int) -> c_int;
}

const G_FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;

#[derive(Default)]
struct Current {
    /// The set in use, as a C string (icon_sets_current() hands it out)
    id: Option<std::ffi::CString>,
    /// Search path entry added for the set
    search_dir: Option<Vec<u8>>,
    /// Resource path entry added for the set
    resource_path: Option<Vec<u8>>,
}

thread_local! {
    static CURRENT: RefCell<Current> = RefCell::new(Current::default());
}

fn user_dir() -> Vec<u8> {
    // SAFETY: app_config_dir() returns a new string
    let mut dir = unsafe { take(app_config_dir()) }.unwrap_or_default();
    join(&mut dir, b"icons");
    dir
}

/// g_build_filename() of dir and name
fn join(dir: &mut Vec<u8>, name: &[u8]) {
    let (d, n) = (cstring(dir), cstring(name));
    // SAFETY: C strings, NULL-terminated arguments; the result is freed by take()
    *dir = unsafe { take(g_build_filename(d.as_ptr(), n.as_ptr(), null::<c_char>())) }.unwrap_or_default();
}

/// ~/.config/lookinfiles/icons. Caller frees.
pub extern "C" fn icon_sets_user_dir() -> *mut c_char {
    crate::glib::strdup(&user_dir())
}

/// Name of the set in use, NULL for the default icons
pub extern "C" fn icon_sets_current() -> *const c_char {
    CURRENT.with(|c| c.borrow().id.as_ref().map_or(null(), |s| s.as_ptr()))
}

/// The path list without `remove`, then `add` appended
fn replace_path(paths: Vec<Vec<u8>>, remove: Option<&[u8]>, add: Option<&[u8]>) -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = paths.into_iter().filter(|p| Some(p.as_slice()) != remove).collect();
    if let Some(a) = add {
        out.push(a.to_vec());
    }
    out
}

/// The names of a folder (none when it cannot be opened), as g_dir_read_name() gives them
fn dir_names(dir: &[u8]) -> Vec<Vec<u8>> {
    let d = cstring(dir);
    let mut names = Vec::new();
    // SAFETY: a C string; the GDir is closed here
    unsafe {
        let gdir = g_dir_open(d.as_ptr(), 0, null_mut());
        if gdir.is_null() {
            return names;
        }
        loop {
            let entry = g_dir_read_name(gdir);
            match cstr(entry) {
                Some(e) => names.push(e.to_vec()),
                None => break,
            }
        }
        g_dir_close(gdir);
    }
    names
}

fn is_dir(path: &[u8]) -> bool {
    let p = cstring(path);
    // SAFETY: a C string
    unsafe { g_file_test(p.as_ptr(), G_FILE_TEST_IS_DIR) != 0 }
}

/// True when dir holds at least one icon file of a set (lookin-set-*.svg)
fn has_set_files(dir: &[u8]) -> bool {
    dir_names(dir).iter().any(|e| e.starts_with(b"lookin-set-") && e.ends_with(b".svg"))
}

/// The children of a resource path, None when it does not exist
fn resource_children(path: &[u8]) -> Option<Vec<Vec<u8>>> {
    let c = cstring(path);
    // SAFETY: a C string; the vector returned is freed here
    unsafe {
        let v = g_resources_enumerate_children(c.as_ptr(), 0, null_mut());
        if v.is_null() {
            return None;
        }
        let items = strv_items(v);
        g_strfreev_notify(v.cast());
        Some(items)
    }
}

fn builtin_path(id: &[u8]) -> Vec<u8> {
    let mut p = BUILTIN_PREFIX.to_vec();
    p.push(b'/');
    p.extend_from_slice(id);
    p
}

fn warn(message: &[u8]) {
    let m = cstring(message);
    // SAFETY: a C string through "%s"
    unsafe { g_log(null(), LOG_LEVEL_WARNING, c"%s".as_ptr(), m.as_ptr()) };
}

/// A NULL-terminated vector of the icon theme (search or resource path)
unsafe fn theme_paths(v: *mut *mut c_char) -> Vec<Vec<u8>> {
    if v.is_null() {
        return Vec::new();
    }
    let items = strv_items(v);
    g_strfreev_notify(v.cast());
    items
}

unsafe fn set_paths(paths: &[Vec<u8>], set: impl FnOnce(*const *const c_char)) {
    let refs: Vec<&[u8]> = paths.iter().map(|p| p.as_slice()).collect();
    let v = strv(&refs);
    set(v as *const *const c_char);
    g_strfreev_notify(v.cast());
}

/// Use the set named id (NULL or "default": the default icons). An unknown
/// set leaves the default icons. Does nothing when already in use.
///
/// # Safety
/// `id` is NULL or a C string.
pub unsafe extern "C" fn icon_sets_use(id: *const c_char) {
    let mut id = cstr(id).map(|s| s.to_vec());
    if id.as_deref().is_some_and(|s| s == b"default" || theme_store_icon_set_valid(cstring(s).as_ptr()) == 0) {
        id = None;
    }
    let same = CURRENT.with(|c| c.borrow().id.as_ref().map(|s| s.as_bytes().to_vec()) == id);
    if same {
        return;
    }
    let display = gtk4::gdk::ffi::gdk_display_get_default();
    if display.is_null() {
        return;
    }
    let theme = gtk::gtk_icon_theme_get_for_display(display);

    let mut search_dir = None;
    let mut resource_path = None;
    if let Some(set) = id.clone() {
        let mut dir = user_dir();
        join(&mut dir, &set);
        let dir_is = is_dir(&dir);
        if dir_is && has_set_files(&dir) {
            search_dir = Some(dir);
        } else {
            if dir_is {
                let mut m = b"icon set \"".to_vec();
                m.extend_from_slice(&set);
                m.extend_from_slice(b"\": ");
                m.extend_from_slice(&dir);
                m.extend_from_slice(b" has no lookin-set-<icon>.svg file, ignored");
                warn(&m);
            }
            if resource_children(&builtin_path(&set)).is_some() {
                resource_path = Some(builtin_path(&set));
            } else {
                let mut m = b"icon set \"".to_vec();
                m.extend_from_slice(&set);
                m.extend_from_slice(b"\" not found (built in, or in ~/.config/lookinfiles/icons)");
                warn(&m);
                id = None;
            }
        }
    }

    let (old_search, old_resource) = CURRENT.with(|c| {
        let c = c.borrow();
        (c.search_dir.clone(), c.resource_path.clone())
    });
    let search = replace_path(theme_paths(gtk::gtk_icon_theme_get_search_path(theme)), old_search.as_deref(), search_dir.as_deref());
    set_paths(&search, |v| gtk::gtk_icon_theme_set_search_path(theme, v));
    let resources =
        replace_path(theme_paths(gtk::gtk_icon_theme_get_resource_path(theme)), old_resource.as_deref(), resource_path.as_deref());
    set_paths(&resources, |v| gtk::gtk_icon_theme_set_resource_path(theme, v));

    CURRENT.with(|c| {
        *c.borrow_mut() = Current { id: id.map(|s| cstring(&s)), search_dir, resource_path };
    });
}

/// Names of the available sets (built-in, then user sets, sorted, no
/// duplicates), as a NULL-terminated vector. Free with g_strfreev().
pub extern "C" fn icon_sets_list() -> *mut *mut c_char {
    let mut names: Vec<Vec<u8>> = Vec::new();
    for child in resource_children(BUILTIN_PREFIX).unwrap_or_default() {
        if child.len() > 1 && child.last() == Some(&b'/') {
            names.push(child[..child.len() - 1].to_vec());
        }
    }
    let dir = user_dir();
    for entry in dir_names(&dir) {
        let mut path = dir.clone();
        join(&mut path, &entry);
        let known = names.contains(&entry);
        // SAFETY: a C string
        if !known && is_dir(&path) && unsafe { theme_store_icon_set_valid(cstring(&entry).as_ptr()) } != 0 {
            names.push(entry);
        }
    }
    names.sort();
    let refs: Vec<&[u8]> = names.iter().map(|n| n.as_slice()).collect();
    strv(&refs)
}
