//! What the projects may run (core/project_trust.rs): a language server, the
//! latexmkrc of a document or the Python of a notebook run programs that the
//! project chooses (build scripts, macros, plugins), so the user answers once
//! per project folder. The answers are kept in trust.ini of the configuration
//! folder, a group per folder.

#![forbid(unsafe_code)]

use crate::core::app_paths::app_config_path;
use crate::glib::{path_bytes, KeyFile};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// What a project may run
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Trusted {
    LanguageServer,
    /// The latexmkrc of the folder
    Latexmkrc,
    /// The Python of the virtual environment that the folder is
    Python,
}

impl Trusted {
    const ALL: [Trusted; 3] = [Trusted::LanguageServer, Trusted::Latexmkrc, Trusted::Python];

    fn key(self) -> &'static str {
        match self {
            Trusted::LanguageServer => "language_server",
            Trusted::Latexmkrc => "latexmkrc",
            Trusted::Python => "python",
        }
    }
}

type Answers = HashMap<(Vec<u8>, Trusted), bool>;

/// The answers, by project folder (exactly this folder: a project inside
/// another one, or cloned into it, is asked about too)
#[derive(Debug, PartialEq)]
pub struct ProjectTrust {
    path: PathBuf,
    answers: Answers,
}

impl Default for ProjectTrust {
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

fn read(path: &Path) -> Answers {
    let kf = gtk4::glib::KeyFile::new();
    if kf.load_from_file(path, gtk4::glib::KeyFileFlags::NONE).is_err() {
        return HashMap::new();
    }
    let mut answers = HashMap::new();
    for group in kf.groups().iter() {
        for what in Trusted::ALL {
            if let Ok(answer) = kf.boolean(group.as_str(), what.key()) {
                answers.insert((group.as_bytes().to_vec(), what), answer);
            }
        }
    }
    answers
}

impl ProjectTrust {
    /// The answers saved at path (none when it cannot be read)
    pub fn load(path: &Path) -> ProjectTrust {
        ProjectTrust { path: path.to_path_buf(), answers: read(path) }
    }

    /// The answer for the project at root, None before any
    pub fn get(&self, root: &[u8], what: Trusted) -> Option<bool> {
        self.answers.get(&(root.to_vec(), what)).copied()
    }

    /// The folders with an answer, less their prefix
    pub fn folders(&self, prefix: &[u8], what: Trusted) -> Vec<(Vec<u8>, bool)> {
        let of = |((root, w), answer): (&(Vec<u8>, Trusted), &bool)| {
            Some((root.strip_prefix(prefix).filter(|_| *w == what)?.to_vec(), *answer))
        };
        self.answers.iter().filter_map(of).collect()
    }

    /// Keep the answer for the project at root, and save it with those
    /// another window saved meanwhile. It holds for the session even when
    /// it cannot be saved
    pub fn set(&mut self, root: &[u8], what: Trusted, trusted: bool) -> Result<(), gtk4::glib::Error> {
        self.answers.extend(read(&self.path));
        self.answers.insert((root.to_vec(), what), trusted);
        let kf = KeyFile::new();
        for ((root, what), trusted) in &self.answers {
            if let Some(group) = group_of(root) {
                kf.set_boolean(group, what.key(), *trusted);
            }
        }
        kf.save_to(&path_bytes(&self.path))
    }
}
