//! The build and test tasks of a project (tasks/task_detect.rs)

#![forbid(unsafe_code)]

use crate::core::vfs::{vfs_file_contents, vfs_file_test, vfs_is_remote, vfs_list_entries, vfs_mount_of};
use crate::glib::{self};
use crate::tasks::task_config::{task_config_parse, task_config_path};
use crate::tasks::task_def::TaskDef;

/// Make targets offered at most
const MAX_MAKE_TARGETS: usize = 40;
/// Build files read at most
const MAX_FILE_BYTES: usize = 1024 * 1024;
// GFileTest
const FILE_TEST_IS_REGULAR: i32 = gtk4::glib::ffi::G_FILE_TEST_IS_REGULAR as i32;

/// The files that make a folder a project's
const MARKERS: [&[u8]; 13] = [
    b"Makefile",
    b"makefile",
    b"GNUmakefile",
    b"Cargo.toml",
    b"package.json",
    b"go.mod",
    b"CMakeLists.txt",
    b"meson.build",
    b"build.ninja",
    b"pyproject.toml",
    b"setup.py",
    b"pytest.ini",
    b".lookinfiles/tasks.toml",
];

/// Files are read through vfs: a remote machine's over SFTP, others here
fn has_file(dir: &[u8], name: &[u8]) -> bool {
    let path = glib::build_filename(dir, name);
    vfs_file_test(&path, FILE_TEST_IS_REGULAR)
}

/// The text of dir/name up to its first NUL, at most MAX_FILE_BYTES
fn read_file(dir: &[u8], name: &[u8]) -> Option<Vec<u8>> {
    read_path(&glib::build_filename(dir, name))
}

/// The text of path up to its first NUL, at most MAX_FILE_BYTES
fn read_path(path: &[u8]) -> Option<Vec<u8>> {
    let mut t = vfs_file_contents(path, MAX_FILE_BYTES as u64).ok()?;
    if let Some(nul) = t.iter().position(|&c| c == 0) {
        t.truncate(nul);
    }
    t.truncate(MAX_FILE_BYTES);
    Some(t)
}

/// dir holds a build file; a remote folder is listed once (one request)
/// rather than asked for each name
fn has_marker(dir: &[u8]) -> bool {
    let dir = glib::until_nul(dir);
    if !vfs_is_remote(dir) {
        return MARKERS.iter().any(|m| has_file(dir, m));
    }
    let entries = vfs_list_entries(dir, None).unwrap_or_default();
    let mut found = false;
    let mut own = false; // a .lookinfiles folder
    for e in &entries {
        if found {
            break;
        }
        if e.is_dir {
            own = own || e.name == b".lookinfiles";
            continue;
        }
        found = MARKERS.iter().any(|m| e.name == *m);
    }
    found || (own && has_file(dir, b".lookinfiles/tasks.toml"))
}

/// The folder a remote path is seen at, or None
fn mount_of(dir: &[u8]) -> Option<Vec<u8>> {
    vfs_mount_of(crate::glib::until_nul(dir))
}

fn home_dir() -> Option<Vec<u8>> {
    Some(glib::path_bytes(&gtk4::glib::home_dir()).into_owned())
}

/// The project folder of start: the first folder holding a build file from
/// start up, not above the home folder (nor, on a remote machine, the folder
/// it is seen at); None when there is none
pub fn task_detect_project_dir(start: &[u8]) -> Option<Vec<u8>> {
    let mut dir = glib::canonicalize_filename(start, None);
    let home = home_dir();
    // On a remote machine, not above the folder it is seen at
    let mount = mount_of(&dir);
    loop {
        if has_marker(&dir) {
            return Some(dir);
        }
        let parent = glib::dirname(&dir);
        let top = parent == dir || Some(&dir) == home.as_ref() || Some(&dir) == mount.as_ref();
        if top {
            return None;
        }
        dir = parent;
    }
}

// ---------------------------------------------------------------------------
// Makefile
// ---------------------------------------------------------------------------

/// A target a person runs: a plain name, not a file nor a pattern
fn plain_target(t: &[u8]) -> bool {
    match t.first() {
        None | Some(b'.') | Some(b'-') => false,
        Some(_) => t.iter().all(|&c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-'),
    }
}

fn add_unique<'a>(list: &mut Vec<&'a [u8]>, name: &'a [u8]) {
    if !list.contains(&name) && list.len() < MAX_MAKE_TARGETS {
        list.push(name);
    }
}

/// The targets of a Makefile a person runs: its .PHONY targets that have a
/// rule, else its plain rules
pub fn make_targets(makefile: &[u8]) -> Vec<&[u8]> {
    let mut rules = Vec::new();
    let mut phony = Vec::new();
    for line in makefile.split(|&c| c == b'\n') {
        if matches!(line.first(), Some(b'\t' | b' ' | b'#')) {
            continue;
        }
        let Some(colon) = line.iter().position(|&c| c == b':') else { continue };
        if matches!(line.get(colon + 1), Some(b'=' | b':')) {
            continue;
        }
        let head = &line[..colon];
        if head.contains(&b'=') || head.contains(&b'$') {
            continue;
        }
        let head = glib::strip(head);
        let is_phony = head == b".PHONY";
        let names = if is_phony {
            let rest = &line[colon + 1..];
            rest.split(|&c| c == b'#').next().unwrap_or_default()
        } else {
            head
        };
        for n in names.split(|&c| c == b' ' || c == b'\t') {
            if plain_target(n) {
                add_unique(if is_phony { &mut phony } else { &mut rules }, n);
            }
        }
    }
    if phony.is_empty() {
        return rules;
    }
    // The .PHONY targets that have a rule, in the order of the rules
    let mut out = Vec::new();
    for r in rules {
        if phony.contains(&r) {
            add_unique(&mut out, r);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// package.json
// ---------------------------------------------------------------------------

/// The byte at i, NUL past the end
fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

fn skip_space(s: &[u8], mut i: usize) -> usize {
    while matches!(at(s, i), b' ' | b'\t' | b'\n' | b'\r') {
        i += 1;
    }
    i
}

/// The JSON string at *i (its opening quote), *i moved past it; None when
/// malformed
fn read_string(s: &[u8], i: &mut usize) -> Option<Vec<u8>> {
    let mut c = *i;
    if at(s, c) != b'"' {
        return None;
    }
    c += 1;
    let mut out = Vec::new();
    while at(s, c) != 0 && at(s, c) != b'"' {
        if at(s, c) == b'\\' && at(s, c + 1) != 0 {
            c += 1;
            match s[c] {
                b'n' => out.push(b'\n'),
                b't' => out.push(b'\t'),
                b'u' => {
                    out.push(b'?');
                    // Past the 4 hex digits, not past the end
                    c += (s.len() - c - 1).min(4);
                }
                other => out.push(other),
            }
            c += 1;
            continue;
        }
        out.push(s[c]);
        c += 1;
    }
    if at(s, c) != b'"' {
        return None;
    }
    *i = c + 1;
    Some(out)
}

/// The names of the scripts of a package.json
pub fn npm_scripts(json: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    const KEY: &[u8] = b"\"scripts\"";
    let Some(start) = json.windows(KEY.len()).position(|w| w == KEY) else { return out };
    let mut s = skip_space(json, start + KEY.len());
    if at(json, s) != b':' {
        return out;
    }
    s = skip_space(json, s + 1);
    if at(json, s) != b'{' {
        return out;
    }
    s = skip_space(json, s + 1);
    while at(json, s) == b'"' {
        let Some(key) = read_string(json, &mut s) else { break };
        s = skip_space(json, s);
        let value = if at(json, s) == b':' {
            s = skip_space(json, s + 1);
            read_string(json, &mut s)
        } else {
            None
        };
        if value.is_none() {
            break;
        }
        out.push(key);
        s = skip_space(json, s);
        if at(json, s) != b',' {
            break;
        }
        s = skip_space(json, s + 1);
    }
    out
}

// ---------------------------------------------------------------------------
// Tasks
// ---------------------------------------------------------------------------

/// The tasks found so far, in their folder
struct Tasks {
    list: Vec<TaskDef>,
}

impl Tasks {
    fn add(&mut self, dir: &[u8], label: &[u8], argv: &[&[u8]]) {
        self.list.push(TaskDef::new(label, argv, dir));
    }
}

/// Processors of the machine the tasks run on (task_detect())
fn jobs_count(jobs: u32) -> u32 {
    if jobs > 0 {
        jobs
    } else {
        gtk4::glib::num_processors()
    }
}

/// "-j8": every processor, for the tools that build one job at a time
/// unless told; None on a single processor
fn jobs_flag(jobs: u32) -> Option<Vec<u8>> {
    let n = jobs_count(jobs);
    (n > 1).then(|| format!("-j{n}").into_bytes())
}

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

impl Tasks {
    fn add_make(&mut self, dir: &[u8], jobs_n: u32) {
        let file: &[u8] = if has_file(dir, b"GNUmakefile") {
            b"GNUmakefile"
        } else if has_file(dir, b"makefile") {
            b"makefile"
        } else if has_file(dir, b"Makefile") {
            b"Makefile"
        } else {
            return;
        };
        let jobs = jobs_flag(jobs_n);
        match &jobs {
            Some(j) => self.add(dir, &cat(&[b"make ", j]), &[b"make", j]),
            None => self.add(dir, b"make", &[b"make"]),
        }
        let text = read_file(dir, file).unwrap_or_default();
        for t in make_targets(&text) {
            match &jobs {
                Some(j) => self.add(dir, &cat(&[b"make ", j, b" ", t]), &[b"make", j, t]),
                None => self.add(dir, &cat(&[b"make ", t]), &[b"make", t]),
            }
        }
    }
}

/// The folder of the Cargo workspace of the crate in dir (dir itself when it
/// is no member), not above the home folder
fn cargo_root(dir: &[u8]) -> Vec<u8> {
    let home = home_dir();
    let mount = mount_of(dir);
    let mut cur = dir.to_vec();
    loop {
        let text = read_file(&cur, b"Cargo.toml");
        const WORKSPACE: &[u8] = b"[workspace]";
        if text.is_some_and(|t| t.windows(WORKSPACE.len()).any(|w| w == WORKSPACE)) {
            return cur;
        }
        let parent = glib::dirname(&cur);
        if parent == cur || Some(&cur) == home.as_ref() || Some(&cur) == mount.as_ref() {
            return dir.to_vec();
        }
        cur = parent;
    }
}

impl Tasks {
    fn add_cargo(&mut self, dir: &[u8]) {
        if !has_file(dir, b"Cargo.toml") {
            return;
        }
        let root = cargo_root(dir);
        for verb in [b"build".as_slice(), b"check", b"test", b"clippy", b"run"] {
            self.add(&root, &cat(&[b"cargo ", verb]), &[b"cargo", verb]);
        }
    }

    fn add_npm(&mut self, dir: &[u8]) {
        if !has_file(dir, b"package.json") {
            return;
        }
        let runner: &[u8] = if has_file(dir, b"pnpm-lock.yaml") {
            b"pnpm"
        } else if has_file(dir, b"yarn.lock") {
            b"yarn"
        } else if has_file(dir, b"bun.lockb") || has_file(dir, b"bun.lock") {
            b"bun"
        } else {
            b"npm"
        };
        let text = read_file(dir, b"package.json").unwrap_or_default();
        let scripts = npm_scripts(&text);
        // The build script first: the default
        for pass in 0..2 {
            for s in &scripts {
                if (s.as_slice() == b"build") != (pass == 0) {
                    continue;
                }
                self.add(dir, &cat(&[runner, b" run ", s]), &[runner, b"run", s]);
            }
        }
    }

    fn add_go(&mut self, dir: &[u8]) {
        if !has_file(dir, b"go.mod") {
            return;
        }
        self.add(dir, b"go build ./...", &[b"go", b"build", b"./..."]);
        self.add(dir, b"go test ./...", &[b"go", b"test", b"./..."]);
        self.add(dir, b"go vet ./...", &[b"go", b"vet", b"./..."]);
    }
}

/// The first of the build folders names under dir holding file, or None
fn build_dir_with(dir: &[u8], names: &[&'static [u8]], file: &[u8]) -> Option<&'static [u8]> {
    names.iter().copied().find(|n| has_file(&glib::build_filename(dir, n), file))
}

impl Tasks {
    fn add_cmake_meson_ninja(&mut self, dir: &[u8], jobs_n: u32) {
        if has_file(dir, b"CMakeLists.txt") {
            let names: [&[u8]; 4] = [b"build", b"cmake-build-debug", b"cmake-build-release", b"out/build"];
            let jobs = jobs_count(jobs_n).to_string().into_bytes();
            match build_dir_with(dir, &names, b"CMakeCache.txt") {
                Some(b) => self.add(
                    dir,
                    &cat(&[b"cmake --build ", b, b" --parallel ", &jobs]),
                    &[b"cmake", b"--build", b, b"--parallel", &jobs],
                ),
                None => self.add(dir, b"cmake -B build", &[b"cmake", b"-B", b"build"]),
            }
        }
        if has_file(dir, b"meson.build") {
            let names: [&[u8]; 3] = [b"build", b"builddir", b"_build"];
            match build_dir_with(dir, &names, b"build.ninja") {
                Some(b) => {
                    self.add(dir, &cat(&[b"ninja -C ", b]), &[b"ninja", b"-C", b]);
                    self.add(dir, &cat(&[b"meson test -C ", b]), &[b"meson", b"test", b"-C", b]);
                }
                None => self.add(dir, b"meson setup build", &[b"meson", b"setup", b"build"]),
            }
        } else if has_file(dir, b"build.ninja") {
            self.add(dir, b"ninja", &[b"ninja"]);
        }
    }

    fn add_python(&mut self, dir: &[u8]) {
        if !has_file(dir, b"pyproject.toml") && !has_file(dir, b"setup.py") && !has_file(dir, b"pytest.ini") {
            return;
        }
        let python: &[u8] = if cfg!(windows) { b"python" } else { b"python3" };
        self.add(dir, b"pytest", &[python, b"-m", b"pytest"]);
    }

    /// The project's own tasks (.lookinfiles/tasks.toml); problem: what is
    /// wrong with the file
    fn add_config(&mut self, dir: &[u8], problem: &mut Option<Vec<u8>>) {
        let path = task_config_path(dir);
        let Some(text) = read_path(&path) else { return };
        match task_config_parse(&text, dir) {
            Ok(own) => self.list.extend(own),
            Err(e) => *problem = Some(cat(&[&path, b": ", e.message().as_bytes()])),
        }
    }
}

/// The tasks of the project folder dir, run with jobs processors (0: this
/// computer's), the default one first; and what is wrong with its tasks
/// file, if anything
pub fn task_detect(dir: &[u8], jobs: u32) -> (Vec<TaskDef>, Option<Vec<u8>>) {
    let mut tasks = Tasks { list: Vec::new() };
    let mut problem = None;
    tasks.add_config(dir, &mut problem);
    tasks.add_make(dir, jobs);
    tasks.add_cargo(dir);
    tasks.add_cmake_meson_ninja(dir, jobs);
    tasks.add_npm(dir);
    tasks.add_go(dir);
    tasks.add_python(dir);
    (tasks.list, problem)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_string_escapes() {
        let s = b"\"a\\nb\\u00e9c\\q\" rest";
        let mut i = 0;
        assert_eq!(read_string(s, &mut i).as_deref(), Some(b"a\nb?cq".as_slice()));
        assert_eq!(&s[i..], b" rest");
        // \u near the end skips what is left, never past it
        let mut i = 0;
        assert_eq!(read_string(b"\"\\u1", &mut i), None);
        let mut i = 0;
        assert_eq!(read_string(b"\"x\\", &mut i), None);
    }

    #[test]
    fn make_phony_order() {
        let mk = b".PHONY: test all # c\nall: x\nclean:\ntest:\nall: y\n";
        assert_eq!(make_targets(mk), vec![b"all".as_slice(), b"test"]);
    }
}
