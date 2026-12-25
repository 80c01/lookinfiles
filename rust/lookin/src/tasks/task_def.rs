//! A build or test task (tasks/task_def.rs)

#![forbid(unsafe_code)]

use crate::glib::cstring;
use std::ffi::CString;

/// A task: what it runs, where, and how it is shown
#[derive(Clone, Debug, Default)]
pub struct TaskDef {
    /// the name shown
    pub label: CString,
    /// what it runs, shown under the label (tasks.toml), or None
    pub detail: Option<CString>,
    pub argv: Vec<CString>,
    /// the folder it runs in
    pub dir: CString,
    /// "NAME=value" added to the environment
    pub env: Vec<CString>,
    /// the regular expression of its messages (tasks.toml), or None
    pub matcher: Option<CString>,
    /// argv runs detail with the shell
    pub shell: bool,
    /// the main document of a LaTeX task, or None
    pub tex_root: Option<CString>,
}

impl TaskDef {
    /// A task running argv in dir (the strings cut at a NUL)
    pub fn new<A: AsRef<[u8]>>(label: &[u8], argv: &[A], dir: &[u8]) -> TaskDef {
        TaskDef {
            label: cstring(label),
            argv: argv.iter().map(|a| cstring(a.as_ref())).collect(),
            dir: cstring(dir),
            ..TaskDef::default()
        }
    }

    /// The same command: folder, argv and environment (not the label)
    pub fn same_command(&self, other: &TaskDef) -> bool {
        self.dir == other.dir && self.argv == other.argv && self.env == other.env
    }
}

/// a and b run the same command; two None are equal
pub fn task_def_equal(a: Option<&TaskDef>, b: Option<&TaskDef>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => x.same_command(y),
        (x, y) => x.is_none() && y.is_none(),
    }
}
