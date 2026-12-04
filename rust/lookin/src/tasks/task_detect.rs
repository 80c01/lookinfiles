//! The build and test tasks of a project (src/tasks/task_detect.h)

use crate::glib::{self, cstr, cstring, strdup, Gboolean, GErrorHead, GPtrArray};
use crate::tasks::task_config::{task_config_parse, task_config_path};
use crate::tasks::task_def::{task_def_copy, task_def_free, task_def_new, TaskDef};
use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::ptr::null_mut;

/// Make targets offered at most
const MAX_MAKE_TARGETS: usize = 40;
/// Build files read at most
const MAX_FILE_BYTES: usize = 1024 * 1024;
// GFileTest
const FILE_TEST_IS_REGULAR: c_int = 1 << 0;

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

/// VfsEntry (vfs.h)
#[repr(C)]
struct VfsEntry {
    name: *mut c_char,
    is_dir: Gboolean,
    is_link: Gboolean,
    mtime: i64,
    size: i64,
}

extern "C" {
    fn vfs_file_get_contents(path: *const c_char, max: u64, contents: *mut *mut c_char, len: *mut usize, error: *mut *mut c_void) -> Gboolean;
    fn vfs_is_remote(path: *const c_char) -> Gboolean;
    fn vfs_list(path: *const c_char, cancel: *mut c_void, error: *mut *mut c_void) -> *mut GPtrArray;
    fn vfs_file_test(path: *const c_char, test: c_int) -> Gboolean;
    fn vfs_mount_of(path: *const c_char) -> *mut c_char;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_canonicalize_filename(filename: *const c_char, relative_to: *const c_char) -> *mut c_char;
    fn g_get_num_processors() -> c_uint;
}

/// g_build_filename() of two parts
unsafe fn build(dir: &[u8], name: &[u8]) -> Vec<u8> {
    let (d, n) = (cstring(dir), cstring(name));
    glib::take(g_build_filename(d.as_ptr(), n.as_ptr(), std::ptr::null::<c_char>())).unwrap_or_default()
}

/// Files are read through vfs: a remote machine's over SFTP, others here
fn has_file(dir: &[u8], name: &[u8]) -> bool {
    // SAFETY: a C string path
    unsafe {
        let path = cstring(&build(dir, name));
        vfs_file_test(path.as_ptr(), FILE_TEST_IS_REGULAR) != 0
    }
}

/// The text of dir/name up to its first NUL, at most MAX_FILE_BYTES
fn read_file(dir: &[u8], name: &[u8]) -> Option<Vec<u8>> {
    // SAFETY: a C string path; vfs hands a g_malloc'd string
    unsafe {
        let path = cstring(&build(dir, name));
        let mut text: *mut c_char = null_mut();
        let mut len = 0usize;
        if vfs_file_get_contents(path.as_ptr(), MAX_FILE_BYTES as u64, &mut text, &mut len, null_mut()) == 0 {
            return None;
        }
        let mut t = glib::take(text)?;
        t.truncate(MAX_FILE_BYTES);
        Some(t)
    }
}

/// A g_malloc'd string, None for NULL
unsafe fn owned(p: *mut c_char) -> Option<Vec<u8>> {
    glib::take(p)
}

/// dir holds a build file; a remote folder is listed once (one request)
/// rather than asked for each name
fn has_marker(dir: &[u8]) -> bool {
    let d = cstring(dir);
    // SAFETY: a C string path; the entries are VfsEntry
    unsafe {
        if vfs_is_remote(d.as_ptr()) == 0 {
            return MARKERS.iter().any(|m| has_file(dir, m));
        }
        let entries = vfs_list(d.as_ptr(), null_mut(), null_mut());
        let mut found = false;
        let mut own = false; // a .lookinfiles folder
        for &e in glib::ptr_array_items::<VfsEntry>(entries) {
            if found {
                break;
            }
            let name = cstr((*e).name);
            if (*e).is_dir != 0 {
                own = own || name == Some(b".lookinfiles".as_slice());
                continue;
            }
            found = MARKERS.iter().any(|m| name == Some(*m));
        }
        if !entries.is_null() {
            glib::g_ptr_array_unref(entries);
        }
        found || (own && has_file(dir, b".lookinfiles/tasks.toml"))
    }
}

/// The folder a remote path is seen at, or None
fn mount_of(dir: &[u8]) -> Option<Vec<u8>> {
    let d = cstring(dir);
    // SAFETY: a C string; vfs returns a new string or NULL
    unsafe { owned(vfs_mount_of(d.as_ptr())) }
}

fn home_dir() -> Option<Vec<u8>> {
    // SAFETY: GLib's own string
    unsafe { cstr(glib::g_get_home_dir()).map(|h| h.to_vec()) }
}

/// # Safety
/// `start` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn task_detect_project_dir(start: *const c_char) -> *mut c_char {
    if start.is_null() {
        return null_mut();
    }
    let Some(mut dir) = owned(g_canonicalize_filename(start, std::ptr::null())) else { return null_mut() };
    let home = home_dir();
    // On a remote machine, not above the folder it is seen at
    let mount = mount_of(&dir);
    loop {
        if has_marker(&dir) {
            return strdup(&dir);
        }
        let parent = glib::dirname(&dir);
        let top = parent == dir || Some(&dir) == home.as_ref() || Some(&dir) == mount.as_ref();
        if top {
            return null_mut();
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

fn make_targets(makefile: &[u8]) -> Vec<&[u8]> {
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

fn strings_array(items: &[&[u8]]) -> *mut GPtrArray {
    glib::ptr_array_from(&items.iter().map(|s| strdup(s)).collect::<Vec<_>>(), glib::g_free)
}

/// # Safety
/// `makefile` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn task_detect_make_targets(makefile: *const c_char) -> *mut GPtrArray {
    strings_array(&make_targets(cstr(makefile).unwrap_or_default()))
}

// ---------------------------------------------------------------------------
// package.json
// ---------------------------------------------------------------------------

/// The byte at i, NUL past the end (as the C string's terminator)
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

fn npm_scripts(json: &[u8]) -> Vec<Vec<u8>> {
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

/// # Safety
/// `package_json` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn task_detect_npm_scripts(package_json: *const c_char) -> *mut GPtrArray {
    let scripts = npm_scripts(cstr(package_json).unwrap_or_default());
    strings_array(&scripts.iter().map(|s| s.as_slice()).collect::<Vec<_>>())
}

// ---------------------------------------------------------------------------
// Tasks
// ---------------------------------------------------------------------------

/// The tasks found so far, in their folder
struct Tasks {
    list: Vec<*mut TaskDef>,
}

impl Tasks {
    fn add(&mut self, dir: &[u8], label: &[u8], argv: &[&[u8]]) {
        let args: Vec<CString> = argv.iter().map(|a| cstring(a)).collect();
        let mut ptrs: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        let (l, d) = (cstring(label), cstring(dir));
        // SAFETY: C strings and a NULL-ended argv, copied by task_def_new
        self.list.push(unsafe { task_def_new(l.as_ptr(), ptrs.as_ptr(), d.as_ptr()) });
    }
}

/// Processors of the machine the tasks run on (task_detect())
fn jobs_count(jobs: c_uint) -> c_uint {
    // SAFETY: no arguments
    if jobs > 0 { jobs } else { unsafe { g_get_num_processors() } }
}

/// "-j8": every processor, for the tools that build one job at a time
/// unless told; None on a single processor
fn jobs_flag(jobs: c_uint) -> Option<Vec<u8>> {
    let n = jobs_count(jobs);
    (n > 1).then(|| format!("-j{n}").into_bytes())
}

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

fn add_make(tasks: &mut Tasks, dir: &[u8], jobs_n: c_uint) {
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
        Some(j) => tasks.add(dir, &cat(&[b"make ", j]), &[b"make", j]),
        None => tasks.add(dir, b"make", &[b"make"]),
    }
    let text = read_file(dir, file).unwrap_or_default();
    for t in make_targets(&text) {
        match &jobs {
            Some(j) => tasks.add(dir, &cat(&[b"make ", j, b" ", t]), &[b"make", j, t]),
            None => tasks.add(dir, &cat(&[b"make ", t]), &[b"make", t]),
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

fn add_cargo(tasks: &mut Tasks, dir: &[u8]) {
    if !has_file(dir, b"Cargo.toml") {
        return;
    }
    let root = cargo_root(dir);
    for verb in [b"build".as_slice(), b"check", b"test", b"clippy", b"run"] {
        tasks.add(&root, &cat(&[b"cargo ", verb]), &[b"cargo", verb]);
    }
}

fn add_npm(tasks: &mut Tasks, dir: &[u8]) {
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
            tasks.add(dir, &cat(&[runner, b" run ", s]), &[runner, b"run", s]);
        }
    }
}

fn add_go(tasks: &mut Tasks, dir: &[u8]) {
    if !has_file(dir, b"go.mod") {
        return;
    }
    tasks.add(dir, b"go build ./...", &[b"go", b"build", b"./..."]);
    tasks.add(dir, b"go test ./...", &[b"go", b"test", b"./..."]);
    tasks.add(dir, b"go vet ./...", &[b"go", b"vet", b"./..."]);
}

/// The first of the build folders names under dir holding file, or None
fn build_dir_with(dir: &[u8], names: &[&'static [u8]], file: &[u8]) -> Option<&'static [u8]> {
    // SAFETY: C strings
    names.iter().copied().find(|n| has_file(&unsafe { build(dir, n) }, file))
}

fn add_cmake_meson_ninja(tasks: &mut Tasks, dir: &[u8], jobs_n: c_uint) {
    if has_file(dir, b"CMakeLists.txt") {
        let names: [&[u8]; 4] = [b"build", b"cmake-build-debug", b"cmake-build-release", b"out/build"];
        let jobs = jobs_count(jobs_n).to_string().into_bytes();
        match build_dir_with(dir, &names, b"CMakeCache.txt") {
            Some(b) => tasks.add(dir, &cat(&[b"cmake --build ", b, b" --parallel ", &jobs]), &[b"cmake", b"--build", b, b"--parallel", &jobs]),
            None => tasks.add(dir, b"cmake -B build", &[b"cmake", b"-B", b"build"]),
        }
    }
    if has_file(dir, b"meson.build") {
        let names: [&[u8]; 3] = [b"build", b"builddir", b"_build"];
        match build_dir_with(dir, &names, b"build.ninja") {
            Some(b) => {
                tasks.add(dir, &cat(&[b"ninja -C ", b]), &[b"ninja", b"-C", b]);
                tasks.add(dir, &cat(&[b"meson test -C ", b]), &[b"meson", b"test", b"-C", b]);
            }
            None => tasks.add(dir, b"meson setup build", &[b"meson", b"setup", b"build"]),
        }
    } else if has_file(dir, b"build.ninja") {
        tasks.add(dir, b"ninja", &[b"ninja"]);
    }
}

fn add_python(tasks: &mut Tasks, dir: &[u8]) {
    if !has_file(dir, b"pyproject.toml") && !has_file(dir, b"setup.py") && !has_file(dir, b"pytest.ini") {
        return;
    }
    let python: &[u8] = if cfg!(windows) { b"python" } else { b"python3" };
    tasks.add(dir, b"pytest", &[python, b"-m", b"pytest"]);
}

/// The project's own tasks (.lookinfiles/tasks.toml)
unsafe fn add_config(tasks: &mut Tasks, dir: *const c_char, problem: *mut *mut c_char) {
    let path = task_config_path(dir);
    let mut text: *mut c_char = null_mut();
    if vfs_file_get_contents(path, MAX_FILE_BYTES as u64, &mut text, null_mut(), null_mut()) != 0 {
        let mut error: *mut c_void = null_mut();
        let own = task_config_parse(text, dir, &mut error);
        if !own.is_null() {
            for &d in glib::ptr_array_items::<TaskDef>(own) {
                tasks.list.push(task_def_copy(d));
            }
            glib::g_ptr_array_unref(own);
        } else if !problem.is_null() {
            let message = if error.is_null() { None } else { cstr((*(error as *mut GErrorHead)).message) };
            let p = cstr(path).unwrap_or_default();
            *problem = strdup(&cat(&[p, b": ", message.unwrap_or(b"(null)")]));
        }
        if !error.is_null() {
            glib::g_error_free(error);
        }
        glib::g_free(text.cast());
    }
    glib::g_free(path.cast());
}

unsafe extern "C" fn def_free(p: *mut c_void) {
    task_def_free(p.cast());
}

/// # Safety
/// `dir` is NULL or a C string; `problem` NULL or a string location.
#[no_mangle]
pub unsafe extern "C" fn task_detect(dir: *const c_char, jobs: c_uint, problem: *mut *mut c_char) -> *mut GPtrArray {
    let mut tasks = Tasks { list: Vec::new() };
    if !problem.is_null() {
        *problem = null_mut();
    }
    if let Some(d) = cstr(dir) {
        add_config(&mut tasks, dir, problem);
        add_make(&mut tasks, d, jobs);
        add_cargo(&mut tasks, d);
        add_cmake_meson_ninja(&mut tasks, d, jobs);
        add_npm(&mut tasks, d);
        add_go(&mut tasks, d);
        add_python(&mut tasks, d);
    }
    glib::ptr_array_from(&tasks.list, def_free)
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
