//! The task chosen last in each project (src/tasks/task_choice.h)

use crate::capi::task_def::{task_def_free, task_def_new, TaskDef};
use crate::core::app_paths::app_config_dir;
use crate::glib::{self, cstr, GHashTable, Gboolean};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

type GKeyFile = c_void;

extern "C" {
    fn g_key_file_new() -> *mut GKeyFile;
    fn g_key_file_free(kf: *mut GKeyFile);
    fn g_key_file_load_from_file(kf: *mut GKeyFile, file: *const c_char, flags: c_int, error: *mut *mut c_void) -> Gboolean;
    fn g_key_file_get_groups(kf: *mut GKeyFile, length: *mut usize) -> *mut *mut c_char;
    fn g_key_file_get_string(kf: *mut GKeyFile, group: *const c_char, key: *const c_char, error: *mut *mut c_void) -> *mut c_char;
    fn g_key_file_get_string_list(kf: *mut GKeyFile, group: *const c_char, key: *const c_char, length: *mut usize, error: *mut *mut c_void) -> *mut *mut c_char;
    fn g_key_file_set_string(kf: *mut GKeyFile, group: *const c_char, key: *const c_char, string: *const c_char);
    fn g_key_file_set_string_list(kf: *mut GKeyFile, group: *const c_char, key: *const c_char, list: *const *const c_char, length: usize);
    fn g_key_file_save_to_file(kf: *mut GKeyFile, filename: *const c_char, error: *mut *mut c_void) -> Gboolean;
    fn g_path_is_absolute(file_name: *const c_char) -> Gboolean;
    fn g_path_get_dirname(file_name: *const c_char) -> *mut c_char;
    fn g_mkdir_with_parents(pathname: *const c_char, mode: c_int) -> c_int;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_strv_length(v: *mut *mut c_char) -> u32;
}

#[no_mangle]
pub extern "C" fn task_choice_path() -> *mut c_char {
    let dir = app_config_dir();
    // SAFETY: dir is a C string; the list ends with NULL
    unsafe {
        let path = g_build_filename(dir, c"tasks.ini".as_ptr(), std::ptr::null::<c_char>());
        glib::g_free(dir.cast());
        path
    }
}

unsafe extern "C" fn free_def(p: *mut c_void) {
    task_def_free(p.cast());
}

/// # Safety
/// `path` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn task_choice_load(path: *const c_char) -> *mut GHashTable {
    let chosen = glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), Some(free_def));
    let kf = g_key_file_new();
    if path.is_null() || g_key_file_load_from_file(kf, path, 0, null_mut()) == 0 {
        g_key_file_free(kf);
        return chosen;
    }
    let groups = g_key_file_get_groups(kf, null_mut());
    let mut g = groups;
    while !(*g).is_null() {
        let label = g_key_file_get_string(kf, *g, c"label".as_ptr(), null_mut());
        let dir = g_key_file_get_string(kf, *g, c"dir".as_ptr(), null_mut());
        let argv = g_key_file_get_string_list(kf, *g, c"argv".as_ptr(), null_mut(), null_mut());
        let mut env = g_key_file_get_string_list(kf, *g, c"env".as_ptr(), null_mut(), null_mut());
        if !label.is_null() && !dir.is_null() && g_path_is_absolute(dir) != 0 && !argv.is_null() && !(*argv).is_null() {
            let def: *mut TaskDef = task_def_new(label, argv as *const *const c_char, dir);
            if !env.is_null() && !(*env).is_null() {
                (*def).env = std::mem::replace(&mut env, null_mut());
            }
            glib::g_hash_table_replace(chosen, glib::g_strdup(*g).cast(), def.cast());
        }
        glib::g_strfreev_notify(env.cast());
        glib::g_strfreev_notify(argv.cast());
        glib::g_free(dir.cast());
        glib::g_free(label.cast());
        g = g.add(1);
    }
    glib::g_strfreev_notify(groups.cast());
    g_key_file_free(kf);
    chosen
}

/// A folder a group can be named after
fn group_name_ok(name: Option<&[u8]>) -> bool {
    name.is_some_and(|n| !n.is_empty() && n.iter().all(|&c| c != b'[' && c != b']' && c >= 0x20))
}

/// # Safety
/// `path` is a C string; `chosen` maps C strings to TaskDef*.
#[no_mangle]
pub unsafe extern "C" fn task_choice_save(path: *const c_char, chosen: *mut GHashTable, error: *mut *mut c_void) -> Gboolean {
    let kf = g_key_file_new();
    for (key, value) in glib::hash_table_pairs(chosen) {
        let (key, def) = (key as *const c_char, value as *const TaskDef);
        if !group_name_ok(cstr(key)) || def.is_null() || (*def).argv.is_null() {
            continue;
        }
        g_key_file_set_string(kf, key, c"label".as_ptr(), (*def).label);
        g_key_file_set_string(kf, key, c"dir".as_ptr(), (*def).dir);
        g_key_file_set_string_list(kf, key, c"argv".as_ptr(), (*def).argv as *const *const c_char, g_strv_length((*def).argv) as usize);
        if !(*def).env.is_null() && !(*(*def).env).is_null() {
            g_key_file_set_string_list(kf, key, c"env".as_ptr(), (*def).env as *const *const c_char, g_strv_length((*def).env) as usize);
        }
    }
    let dir = g_path_get_dirname(path);
    g_mkdir_with_parents(dir, 0o700);
    glib::g_free(dir.cast());
    let ok = g_key_file_save_to_file(kf, path, error);
    g_key_file_free(kf);
    ok
}
