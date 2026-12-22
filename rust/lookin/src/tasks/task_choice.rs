//! The task chosen last in each project (tasks/task_choice.rs)

#![forbid(unsafe_code)]

use crate::glib::{self, cstring};
use crate::tasks::task_def::TaskDef;
use std::collections::HashMap;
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
        kf.set_strings(&group, c"argv", &def.argv);
        if !def.env.is_empty() {
            kf.set_strings(&group, c"env", &def.env);
        }
    }
    kf.save_to(&cstring(&glib::path_bytes(path)))
      .map_err(|e| e.unwrap_or_else(|| gtk4::glib::Error::new(gtk4::glib::FileError::Failed, "")))
}
