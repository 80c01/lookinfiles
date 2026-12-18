//! The task chosen last in each project (tasks/task_choice.rs)

use crate::glib::{self, cstring};
use crate::tasks::task_def::TaskDef;
use std::collections::HashMap;
use std::ffi::{c_char, CStr};
use std::path::{Path, PathBuf};

/// The file of the tasks chosen: <config>/tasks.ini
pub fn task_choice_path() -> PathBuf {
    crate::core::app_paths::app_config_path().join("tasks.ini")
}

/// The task chosen in each project folder, as saved at path (none when it
/// cannot be read); a group that cannot be read is skipped
pub fn task_choice_load(path: &Path) -> HashMap<Vec<u8>, TaskDef> {
    let mut chosen = HashMap::new();
    let kf = gtk4::glib::KeyFile::new();
    // GLib loads UTF-8 only: every name and value is a str
    if kf.load_from_file(path, gtk4::glib::KeyFileFlags::NONE).is_err() {
        return chosen;
    }
    for group in kf.groups().iter() {
        let g = group.as_str();
        let (Ok(label), Ok(dir), Ok(argv)) = (kf.string(g, "label"), kf.string(g, "dir"), kf.string_list(g, "argv")) else { continue };
        if !glib::path_is_absolute(dir.as_bytes()) || argv.is_empty() {
            continue;
        }
        let argv: Vec<&[u8]> = argv.iter().map(|a| a.as_bytes()).collect();
        let mut def = TaskDef::new(label.as_bytes(), &argv, dir.as_bytes());
        if let Ok(env) = kf.string_list(g, "env") {
            def.env = env.iter().map(|e| cstring(e.as_bytes())).collect();
        }
        chosen.insert(g.as_bytes().to_vec(), def);
    }
    chosen
}

/// A folder a group can be named after
fn group_name_ok(name: &[u8]) -> bool {
    !name.is_empty() && name.iter().all(|&c| c != b'[' && c != b']' && c >= 0x20)
}

/// g_key_file_set_string_list() of list
fn set_string_list(kf: &glib::KeyFile, group: &CStr, key: &CStr, list: &[std::ffi::CString]) {
    let ptrs: Vec<*const c_char> = list.iter().map(|s| s.as_ptr()).collect();
    // SAFETY: ptrs holds list.len() C strings, alive for the call
    unsafe { kf.set_string_list(group, key, ptrs.as_ptr(), ptrs.len()) };
}

/// Save the task chosen in each project folder at path (its folder made
/// first); a folder no group can be named after is left out
pub fn task_choice_save(path: &Path, chosen: &HashMap<Vec<u8>, TaskDef>) -> Result<(), gtk4::glib::Error> {
    let kf = glib::KeyFile::new();
    for (key, def) in chosen {
        if !group_name_ok(key) || def.argv.is_empty() {
            continue;
        }
        let group = cstring(key);
        kf.set_string(&group, c"label", &def.label);
        kf.set_string(&group, c"dir", &def.dir);
        set_string_list(&kf, &group, c"argv", &def.argv);
        if !def.env.is_empty() {
            set_string_list(&kf, &group, c"env", &def.env);
        }
    }
    let p = cstring(&glib::path_bytes(path));
    let mut error = std::ptr::null_mut();
    // SAFETY: a C string path, a GError location; the error is taken
    unsafe {
        if kf.save(&p, &mut error) != 0 {
            return Ok(());
        }
        Err(gtk4::glib::translate::from_glib_full(error.cast::<gtk4::glib::ffi::GError>()))
    }
}
