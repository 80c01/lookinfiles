//! The Python of a notebook's Jupyter bridge (src/jupyter/ipynb_python.h)

use crate::glib::{self, cstr, strdup, GPtrArray, Gboolean};
use std::ffi::{c_char, c_int, c_void, CString};
use std::ptr::null_mut;

/// Folders looked at from the notebook's up
const MAX_LEVELS: usize = 64;
const VENV_NAMES: [&[u8]; 3] = [b".venv", b"venv", b"env"];
#[cfg(windows)]
const VENV_BIN: &[u8] = b"Scripts";
#[cfg(not(windows))]
const VENV_BIN: &[u8] = b"bin";
#[cfg(windows)]
const VENV_PYTHON: &[u8] = b"python.exe";
#[cfg(not(windows))]
const VENV_PYTHON: &[u8] = b"python";
#[cfg(windows)]
const EXE: &str = ".exe";
#[cfg(not(windows))]
const EXE: &str = "";
#[cfg(windows)]
const SEARCHPATH_SEPARATOR: &[u8] = b";";
#[cfg(not(windows))]
const SEARCHPATH_SEPARATOR: &[u8] = b":";

/// IPYNB_PYTHON_VENV_VAR
const VENV_VAR: &str = "LOOKIN_IPYNB_VENV";
const KEY_PYTHON: &std::ffi::CStr = c"python";

const TEST_IS_REGULAR: c_int = 1;
const TEST_IS_DIR: c_int = 4;
const TEST_IS_EXECUTABLE: c_int = 8;
const TEST_EXISTS: c_int = 16;
const KEY_FILE_KEEP_COMMENTS: c_int = 1;
const KEY_FILE_ERROR_INVALID_VALUE: c_int = 5;

extern "C" {
    fn g_build_filenamev(args: *mut *mut c_char) -> *mut c_char;
    fn g_file_test(filename: *const c_char, test: c_int) -> Gboolean;
    fn g_get_environ() -> *mut *mut c_char;
    fn g_environ_getenv(envp: *mut *mut c_char, variable: *const c_char) -> *const c_char;
    fn g_environ_setenv(envp: *mut *mut c_char, variable: *const c_char, value: *const c_char, overwrite: Gboolean) -> *mut *mut c_char;
    fn g_environ_unsetenv(envp: *mut *mut c_char, variable: *const c_char) -> *mut *mut c_char;
    fn g_find_program_in_path(program: *const c_char) -> *mut c_char;
    fn g_utf8_collate_key_for_filename(s: *const c_char, len: isize) -> *mut c_char;
    fn g_key_file_new() -> *mut c_void;
    fn g_key_file_free(kf: *mut c_void);
    fn g_key_file_load_from_file(kf: *mut c_void, file: *const c_char, flags: c_int, error: *mut *mut c_void) -> Gboolean;
    fn g_key_file_get_string(kf: *mut c_void, group: *const c_char, key: *const c_char, error: *mut *mut c_void) -> *mut c_char;
    fn g_key_file_set_string(kf: *mut c_void, group: *const c_char, key: *const c_char, string: *const c_char);
    fn g_key_file_remove_group(kf: *mut c_void, group: *const c_char, error: *mut *mut c_void) -> Gboolean;
    fn g_key_file_save_to_file(kf: *mut c_void, filename: *const c_char, error: *mut *mut c_void) -> Gboolean;
    fn g_key_file_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_mkdir_with_parents(pathname: *const c_char, mode: c_int) -> c_int;
}

fn c(s: &[u8]) -> CString {
    CString::new(glib::until_nul(s)).unwrap_or_default()
}

/// A GLib string copied then freed
///
/// # Safety
/// `p` is NULL or a C string from g_malloc.
unsafe fn take(p: *mut c_char) -> Option<Vec<u8>> {
    let v = cstr(p).map(<[u8]>::to_vec);
    glib::g_free(p.cast());
    v
}

/// g_build_filename() of the parts
fn build(parts: &[&[u8]]) -> Vec<u8> {
    let owned: Vec<CString> = parts.iter().map(|p| c(p)).collect();
    let mut ptrs: Vec<*mut c_char> = owned.iter().map(|p| p.as_ptr() as *mut c_char).collect();
    ptrs.push(null_mut());
    // SAFETY: a NULL-terminated vector of C strings, only read
    unsafe { take(g_build_filenamev(ptrs.as_mut_ptr())).unwrap_or_default() }
}

fn file_test(path: &[u8], test: c_int) -> bool {
    let p = c(path);
    // SAFETY: p is a C string
    unsafe { g_file_test(p.as_ptr(), test) != 0 }
}

fn canonical(path: &[u8]) -> Vec<u8> {
    let p = c(path);
    // SAFETY: p is a C string
    unsafe { take(glib::g_canonicalize_filename(p.as_ptr(), std::ptr::null())).unwrap_or_default() }
}

fn home_dir() -> Vec<u8> {
    // SAFETY: a static string of GLib
    unsafe { cstr(glib::g_get_home_dir()).unwrap_or_default().to_vec() }
}

pub fn venv_python(venv: &[u8]) -> Vec<u8> {
    build(&[venv, VENV_BIN, VENV_PYTHON])
}

/// A virtual environment: its pyvenv.cfg and its Python
fn is_venv(path: &[u8]) -> bool {
    file_test(&build(&[path, b"pyvenv.cfg"]), TEST_IS_REGULAR) && file_test(&venv_python(path), TEST_IS_EXECUTABLE)
}

/// The search stops after dir: the top of a repository, home or the root
fn is_last(dir: &[u8], home: &[u8]) -> bool {
    file_test(&build(&[dir, b".git"]), TEST_EXISTS) || dir == home
}

pub fn find_venv(dir: &[u8]) -> Option<Vec<u8>> {
    if dir.is_empty() {
        return None;
    }
    let home = canonical(&home_dir());
    let mut d = canonical(dir);
    for _ in 0..MAX_LEVELS {
        if let Some(found) = VENV_NAMES.iter().map(|n| build(&[&d, n])).find(|p| is_venv(p)) {
            return Some(found);
        }
        if is_last(&d, &home) {
            break;
        }
        let up = glib::dirname(&d);
        if up == d {
            break; // the root was the last one looked at
        }
        d = up;
    }
    None
}

fn has_jupyter_in(site: &[u8]) -> bool {
    file_test(&build(&[site, b"jupyter_client"]), TEST_IS_DIR)
}

/// The names in a folder (none when it cannot be read)
fn dir_names(dir: &[u8]) -> Vec<Vec<u8>> {
    std::fs::read_dir(glib::path_from_bytes(dir))
        .map(|entries| entries.filter_map(Result::ok).map(|e| glib::path_bytes(std::path::Path::new(&e.file_name())).into_owned()).collect())
        .unwrap_or_default()
}

pub fn venv_has_jupyter(venv: &[u8]) -> bool {
    // Windows: Lib\site-packages; elsewhere lib/pythonX.Y/site-packages
    if has_jupyter_in(&build(&[venv, b"Lib", b"site-packages"])) {
        return true;
    }
    let lib = build(&[venv, b"lib"]);
    dir_names(&lib).iter().any(|name| name.starts_with(b"python") && has_jupyter_in(&build(&[&lib, name, b"site-packages"])))
}

/// envp (g_get_environ() when NULL, taken) with venv active
///
/// # Safety
/// `envp` is NULL or a g_strfreev() vector.
unsafe fn venv_environ(venv: &[u8], envp: *mut *mut c_char) -> *mut *mut c_char {
    let mut envp = if envp.is_null() { g_get_environ() } else { envp };
    let bin = build(&[venv, VENV_BIN]);
    let path = cstr(g_environ_getenv(envp, c"PATH".as_ptr())).unwrap_or_default();
    let new_path = if path.is_empty() { bin } else { [bin.as_slice(), SEARCHPATH_SEPARATOR, path].concat() };
    let (venv, new_path) = (c(venv), c(&new_path));
    envp = g_environ_setenv(envp, c"VIRTUAL_ENV".as_ptr(), venv.as_ptr(), 1);
    envp = g_environ_setenv(envp, c"PATH".as_ptr(), new_path.as_ptr(), 1);
    g_environ_unsetenv(envp, c"PYTHONHOME".as_ptr())
}

pub fn venv_of(python: &[u8]) -> Option<Vec<u8>> {
    if python.is_empty() {
        return None;
    }
    let venv = glib::dirname(&glib::dirname(python));
    file_test(&build(&[&venv, b"pyvenv.cfg"]), TEST_IS_REGULAR).then_some(venv)
}

fn find_program(name: &str) -> Option<Vec<u8>> {
    let n = c(name.as_bytes());
    // SAFETY: n is a C string
    unsafe { take(g_find_program_in_path(n.as_ptr())) }
}

/// The Python for a local notebook in dir and the environment to run it with
///
/// # Safety
/// The environment returned is NULL or a g_strfreev() vector.
unsafe fn local(dir: Option<&[u8]>, chosen: Option<&[u8]>) -> (Option<Vec<u8>>, *mut *mut c_char) {
    if let Some(chosen) = chosen.filter(|c| !c.is_empty()) {
        let python = match chosen.strip_prefix(b"~/") {
            Some(rest) => build(&[&home_dir(), rest]),
            None => chosen.to_vec(),
        };
        let envp = venv_of(&python).map_or(null_mut(), |v| venv_environ(&v, null_mut()));
        return (Some(python), envp);
    }
    let venv = dir.and_then(find_venv);
    if let Some(v) = venv.as_ref().filter(|v| venv_has_jupyter(v)) {
        return (Some(venv_python(v)), venv_environ(v, null_mut()));
    }
    let envp = match venv {
        Some(v) => {
            let (var, value) = (c(VENV_VAR.as_bytes()), c(&v));
            g_environ_setenv(g_get_environ(), var.as_ptr(), value.as_ptr(), 1)
        }
        None => null_mut(),
    };
    (find_program("python3").or_else(|| find_program("python")), envp)
}

fn is_program(path: &[u8]) -> bool {
    file_test(path, TEST_IS_EXECUTABLE) && !file_test(path, TEST_IS_DIR)
}

fn add_found(out: &mut Vec<Vec<u8>>, python: Vec<u8>) {
    if is_program(&python) && !out.contains(&python) {
        out.push(python);
    }
}

fn collate_key(name: &[u8]) -> Vec<u8> {
    let n = c(name);
    // SAFETY: n is a C string
    unsafe { take(g_utf8_collate_key_for_filename(n.as_ptr(), -1)).unwrap_or_default() }
}

/// The Python of each folder of parent (sub/bin/name), newest first
fn add_each(out: &mut Vec<Vec<u8>>, parent: &[u8], name: &str) {
    let mut subs: Vec<(Vec<u8>, Vec<u8>)> = dir_names(parent).into_iter().filter(|s| s.first() != Some(&b'.')).map(|s| (collate_key(&s), s)).collect();
    subs.sort_by(|a, b| glib::until_nul(&b.0).cmp(glib::until_nul(&a.0)));
    for (_, sub) in subs {
        add_found(out, build(&[parent, &sub, VENV_BIN, name.as_bytes()]));
    }
}

/// The first program called name in the folders of path
fn add_in_path(out: &mut Vec<Vec<u8>>, path: &[u8], name: &str) {
    let sep = SEARCHPATH_SEPARATOR[0];
    if let Some(python) = path.split(|&b| b == sep).filter(|d| !d.is_empty()).map(|d| build(&[d, name.as_bytes()])).find(|p| is_program(p)) {
        add_found(out, python);
    }
}

pub fn found(dir: Option<&[u8]>, home: Option<&[u8]>, path: Option<&[u8]>) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    if let Some(v) = dir.and_then(find_venv) {
        add_found(&mut out, venv_python(&v));
    }
    let python = format!("python{EXE}");
    if let Some(home) = home.filter(|h| !h.is_empty()) {
        add_each(&mut out, &build(&[home, b".pyenv", b"versions"]), &python);
        for conda in [&b"miniforge3"[..], b"miniconda3", b"anaconda3", b"mambaforge"] {
            add_found(&mut out, build(&[home, conda, VENV_BIN, python.as_bytes()]));
            add_each(&mut out, &build(&[home, conda, b"envs"]), &python);
        }
        add_each(&mut out, &build(&[home, b".conda", b"envs"]), &python);
        add_each(&mut out, &build(&[home, b".local", b"share", b"uv", b"python"]), &format!("python3{EXE}"));
    }
    if let Some(path) = path {
        add_in_path(&mut out, path, &format!("python3{EXE}"));
        for minor in (6..=20).rev() {
            add_in_path(&mut out, path, &format!("python3.{minor}{EXE}"));
        }
        add_in_path(&mut out, path, &python);
    }
    out
}

/// The shell word for a Python chosen on a remote machine: ~/ is its home
fn remote_word(chosen: Option<&[u8]>) -> Vec<u8> {
    match chosen {
        None | Some(b"") => Vec::new(),
        Some(c) => match c.strip_prefix(b"~/") {
            Some(rest) => [&b"\"$HOME\"/"[..], &glib::shell_quote(rest)].concat(),
            None => glib::shell_quote(c),
        },
    }
}

pub fn remote_command(script: &[u8], dir: &[u8], chosen: Option<&[u8]>) -> Vec<u8> {
    // c: the Python chosen; else v: the virtual environment (as
    // find_venv()), p: its Python when it has Jupyter
    let parts: [&[u8]; 7] = [
        b"c=",
        &remote_word(chosen),
        b"; d=",
        &glib::shell_quote(dir),
        concat!(
            "; v=; p=; i=0; ",
            "if [ -n \"$c\" ]; then ",
            "[ -x \"$c\" ] || ",
            "{ printf '{\"ev\": \"error\", \"code\": \"no-python\", \"message\": \"%s not found\"}\\n' \"$c\"; exit 127; }; ",
            "p=$c; d=; e=$(dirname \"$(dirname \"$c\")\"); if [ -f \"$e/pyvenv.cfg\" ]; then v=$e; fi; ",
            "fi; ",
            "while [ -n \"$d\" ] && [ $i -lt 64 ]; do ",
            "for n in .venv venv env; do ",
            "if [ -f \"$d/$n/pyvenv.cfg\" ] && [ -x \"$d/$n/bin/python\" ]; then v=$d/$n; break 2; fi; ",
            "done; ",
            "if [ -e \"$d/.git\" ] || [ \"$d\" = \"$HOME\" ] || [ \"$d\" = / ]; then break; fi; ",
            "d=$(dirname \"$d\"); i=$((i + 1)); ",
            "done; ",
            "if [ -n \"$v\" ] && [ -z \"$p\" ]; then for j in \"$v\"/lib/python*/site-packages/jupyter_client; do ",
            "[ -d \"$j\" ] && p=$v/bin/python; done; fi; ",
            "if [ -n \"$p\" ]; then ",
            "if [ -n \"$v\" ]; then VIRTUAL_ENV=$v; PATH=$v/bin:$PATH; export VIRTUAL_ENV PATH; unset PYTHONHOME; fi; ",
            "else ",
            "if [ -n \"$v\" ]; then LOOKIN_IPYNB_VENV=$v; export LOOKIN_IPYNB_VENV; fi; ",
            "p=$(command -v python3 || command -v python) || ",
            "{ echo '{\"ev\": \"error\", \"code\": \"no-python\", \"message\": \"python3 not found\"}'; exit 127; }; ",
            "fi; ",
            "exec \"$p\" -c "
        )
        .as_bytes(),
        &glib::shell_quote(script),
        b"",
    ];
    parts.concat()
}

fn dup(v: Option<Vec<u8>>) -> *mut c_char {
    v.map_or(null_mut(), |v| strdup(&v))
}

/// # Safety
/// `dir` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn ipynb_python_find_venv(dir: *const c_char) -> *mut c_char {
    dup(cstr(dir).and_then(find_venv))
}

/// # Safety
/// `venv` is a C string.
#[no_mangle]
pub unsafe extern "C" fn ipynb_python_venv_python(venv: *const c_char) -> *mut c_char {
    strdup(&venv_python(cstr(venv).unwrap_or_default()))
}

/// # Safety
/// `venv` is a C string.
#[no_mangle]
pub unsafe extern "C" fn ipynb_python_venv_has_jupyter(venv: *const c_char) -> Gboolean {
    venv_has_jupyter(cstr(venv).unwrap_or_default()) as Gboolean
}

/// # Safety
/// `venv` is a C string; `envp` is NULL or a g_strfreev() vector (taken).
#[no_mangle]
pub unsafe extern "C" fn ipynb_python_venv_environ(venv: *const c_char, envp: *mut *mut c_char) -> *mut *mut c_char {
    venv_environ(cstr(venv).unwrap_or_default(), envp)
}

/// # Safety
/// `python` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn ipynb_python_venv_of(python: *const c_char) -> *mut c_char {
    dup(cstr(python).and_then(venv_of))
}

/// # Safety
/// `dir` and `chosen` are NULL or C strings; `envp` is valid.
#[no_mangle]
pub unsafe extern "C" fn ipynb_python_local(dir: *const c_char, chosen: *const c_char, envp: *mut *mut *mut c_char) -> *mut c_char {
    let (python, env) = local(cstr(dir), cstr(chosen));
    *envp = env;
    dup(python)
}

/// # Safety
/// The arguments are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn ipynb_python_found(dir: *const c_char, home: *const c_char, path: *const c_char) -> *mut GPtrArray {
    let items: Vec<*mut c_char> = found(cstr(dir), cstr(home), cstr(path)).iter().map(|p| strdup(p)).collect();
    glib::ptr_array_from(&items, glib::g_free)
}

/// # Safety
/// The arguments are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn ipynb_python_remote_command(script: *const c_char, dir: *const c_char, chosen: *const c_char) -> *mut c_char {
    strdup(&remote_command(cstr(script).unwrap_or_default(), cstr(dir).unwrap_or_default(), cstr(chosen)))
}

unsafe fn load_choices(file: *const c_char) -> *mut c_void {
    let kf = g_key_file_new();
    g_key_file_load_from_file(kf, file, KEY_FILE_KEEP_COMMENTS, null_mut()); // missing: none
    kf
}

/// # Safety
/// `file` and `dir` are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn ipynb_python_chosen(file: *const c_char, dir: *const c_char) -> *mut c_char {
    let Some(dir) = cstr(dir).filter(|d| !d.is_empty()) else { return null_mut() };
    if file.is_null() {
        return null_mut();
    }
    let kf = load_choices(file);
    let mut d = dir.to_vec();
    let mut python = None;
    for _ in 0..MAX_LEVELS {
        let group = c(&d);
        python = take(g_key_file_get_string(kf, group.as_ptr(), KEY_PYTHON.as_ptr(), null_mut())).filter(|p| !p.is_empty());
        if python.is_some() {
            break;
        }
        let up = glib::dirname(&d);
        let top = up == d || up == b".";
        d = up;
        if top {
            break;
        }
    }
    g_key_file_free(kf);
    dup(python)
}

/// # Safety
/// `file` is a C string; `dir` and `python` are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn ipynb_python_choose(file: *const c_char, dir: *const c_char, python: *const c_char, error: *mut *mut c_void) -> Gboolean {
    let d = cstr(dir).unwrap_or_default();
    if d.is_empty() || d.iter().any(|ch| b"[]\n\r".contains(ch)) {
        let msg = c(d);
        g_set_error_literal(error, g_key_file_error_quark(), KEY_FILE_ERROR_INVALID_VALUE, msg.as_ptr());
        return 0;
    }
    let kf = load_choices(file);
    if cstr(python).is_some_and(|p| !p.is_empty()) {
        g_key_file_set_string(kf, dir, KEY_PYTHON.as_ptr(), python);
    } else {
        g_key_file_remove_group(kf, dir, null_mut());
    }
    let folder = glib::g_path_get_dirname(file);
    g_mkdir_with_parents(folder, 0o700);
    glib::g_free(folder.cast());
    let ok = g_key_file_save_to_file(kf, file, error);
    g_key_file_free(kf);
    ok
}
