//! The projects whose language server may start (code/lsp_trust.rs): a
//! server can run programs of the project it reads (build scripts, macros,
//! plugins), so the user answers once per project folder. The answers are
//! kept in trust.ini of the configuration folder, a group per folder.

#![forbid(unsafe_code)]

use crate::core::app_paths::app_config_path;
use crate::glib::{path_bytes, KeyFile};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const KEY: &str = "language_server";

/// The answers, by project folder (exactly this folder: a project inside
/// another one, or cloned into it, is asked about too)
#[derive(Debug, PartialEq)]
pub struct LspTrust {
    path: PathBuf,
    answers: HashMap<Vec<u8>, bool>,
}

impl Default for LspTrust {
    /// The answers of the configuration folder
    fn default() -> Self {
        Self::load(&app_config_path().join("trust.ini"))
    }
}

/// The group of a folder; None when none can be named after it (its answer
/// then lasts for the session)
fn group_of(root: &[u8]) -> Option<&str> {
    let name = std::str::from_utf8(root).ok()?;
    (!name.is_empty() && !name.contains(|c: char| c == '[' || c == ']' || c.is_control())).then_some(name)
}

fn read(path: &Path) -> HashMap<Vec<u8>, bool> {
    let kf = gtk4::glib::KeyFile::new();
    if kf.load_from_file(path, gtk4::glib::KeyFileFlags::NONE).is_err() {
        return HashMap::new();
    }
    let groups = kf.groups();
    groups.iter().filter_map(|g| Some((g.as_bytes().to_vec(), kf.boolean(g.as_str(), KEY).ok()?))).collect()
}

impl LspTrust {
    /// The answers saved at path (none when it cannot be read)
    pub fn load(path: &Path) -> LspTrust {
        LspTrust { path: path.to_path_buf(), answers: read(path) }
    }

    /// The answer for the project at root, None before any
    pub fn get(&self, root: &[u8]) -> Option<bool> {
        self.answers.get(root).copied()
    }

    /// Keep the answer for the project at root, and save it with those
    /// another window saved meanwhile. It holds for the session even when
    /// it cannot be saved
    pub fn set(&mut self, root: &[u8], trusted: bool) -> Result<(), gtk4::glib::Error> {
        self.answers.extend(read(&self.path));
        self.answers.insert(root.to_vec(), trusted);
        let kf = KeyFile::new();
        for (root, trusted) in &self.answers {
            if let Some(group) = group_of(root) {
                kf.set_boolean(group, KEY, *trusted);
            }
        }
        kf.save_to(&path_bytes(&self.path))
    }
}
