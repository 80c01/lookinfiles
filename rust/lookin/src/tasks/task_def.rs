//! A build or test task (tasks/task_def.rs)

#![forbid(unsafe_code)]

/// A task: what it runs, where, and how it is shown
#[derive(Clone, Debug, Default)]
pub struct TaskDef {
    /// the name shown
    pub label: Vec<u8>,
    /// what it runs, shown under the label (tasks.toml), or None
    pub detail: Option<Vec<u8>>,
    pub argv: Vec<Vec<u8>>,
    /// the folder it runs in
    pub dir: Vec<u8>,
    /// "NAME=value" added to the environment
    pub env: Vec<Vec<u8>>,
    /// the regular expression of its messages (tasks.toml), or None
    pub matcher: Option<Vec<u8>>,
    /// argv runs detail with the shell
    pub shell: bool,
    /// the main document of a LaTeX task, or None
    pub tex_root: Option<Vec<u8>>,
    /// argv lets the latexmkrc of the project run its programs: the command
    /// that leaves it out, for the projects that may not; else None
    pub without_rc: Option<Vec<Vec<u8>>>,
}

impl TaskDef {
    /// A task running argv in dir
    pub fn new<A: AsRef<[u8]>>(label: &[u8], argv: &[A], dir: &[u8]) -> TaskDef {
        TaskDef {
            label: label.to_vec(),
            argv: argv.iter().map(|a| a.as_ref().to_vec()).collect(),
            dir: dir.to_vec(),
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
