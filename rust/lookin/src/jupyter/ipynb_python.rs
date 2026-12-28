//! The Python of a notebook's Jupyter bridge (jupyter/ipynb_python.rs)

#![forbid(unsafe_code)]

use crate::glib;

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
const KEY_PYTHON: &str = "python";

const TEST_IS_REGULAR: i32 = 1;
const TEST_IS_DIR: i32 = 4;
const TEST_IS_EXECUTABLE: i32 = 8;
const TEST_EXISTS: i32 = 16;

/// An environment: its "NAME=value" strings
pub type Environ = Vec<Vec<u8>>;

/// g_build_filename() of the parts
fn build(parts: &[&[u8]]) -> Vec<u8> {
    parts.iter().fold(Vec::new(), |path, part| glib::build_filename(&path, part))
}

/// g_file_test(): whether any of the tests holds (exists, regular file,
/// folder, executable; the last three follow symbolic links)
pub fn file_test(path: &[u8], test: i32) -> bool {
    let p = glib::path_from_bytes(path);
    let meta = std::fs::metadata(&p);
    if test & TEST_EXISTS != 0 && meta.is_ok() {
        return true;
    }
    if test & TEST_IS_REGULAR != 0 && meta.as_ref().is_ok_and(|m| m.is_file()) {
        return true;
    }
    if test & TEST_IS_DIR != 0 && meta.as_ref().is_ok_and(|m| m.is_dir()) {
        return true;
    }
    test & TEST_IS_EXECUTABLE != 0 && is_executable(&p, meta.ok().as_ref())
}

/// G_FILE_TEST_IS_EXECUTABLE: access(X_OK), and an execute bit for root
#[cfg(unix)]
fn is_executable(p: &std::path::Path, meta: Option<&std::fs::Metadata>) -> bool {
    use std::os::unix::fs::PermissionsExt;
    if nix::unistd::access(p, nix::unistd::AccessFlags::X_OK).is_err() {
        return false;
    }
    // access() succeeds for root without any execute bit
    !nix::unistd::getuid().is_root() || meta.is_some_and(|m| m.permissions().mode() & 0o111 != 0)
}

/// G_FILE_TEST_IS_EXECUTABLE: an extension of PATHEXT (else .exe, .cmd,
/// .bat, .com), as GLib on Windows
#[cfg(not(unix))]
fn is_executable(p: &std::path::Path, meta: Option<&std::fs::Metadata>) -> bool {
    if meta.is_none() {
        return false;
    }
    let Some(ext) = p.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())) else {
        return false;
    };
    let exts = std::env::var("PATHEXT").unwrap_or_else(|_| ".exe;.cmd;.bat;.com".into()).to_lowercase();
    exts.split(';').any(|e| e == ext)
}

fn canonical(path: &[u8]) -> Vec<u8> {
    glib::canonicalize_filename(path, None)
}

fn home_dir() -> Vec<u8> {
    glib::path_bytes(&gtk4::glib::home_dir()).into_owned()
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
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|e| glib::path_bytes(std::path::Path::new(&e.file_name())).into_owned())
                .collect()
        })
        .unwrap_or_default()
}

pub fn venv_has_jupyter(venv: &[u8]) -> bool {
    // Windows: Lib\site-packages; elsewhere lib/pythonX.Y/site-packages
    if has_jupyter_in(&build(&[venv, b"Lib", b"site-packages"])) {
        return true;
    }
    let lib = build(&[venv, b"lib"]);
    dir_names(&lib)
        .iter()
        .any(|name| name.starts_with(b"python") && has_jupyter_in(&build(&[&lib, name, b"site-packages"])))
}

/// This process's environment (g_get_environ())
pub fn environ() -> Environ {
    gtk4::glib::environ().iter().map(|v| glib::path_bytes(std::path::Path::new(v)).into_owned()).collect()
}

/// The entry of envp for variable (as g_environ_getenv(): names are
/// case-insensitive on Windows)
fn environ_find(envp: &[Vec<u8>], variable: &[u8]) -> Option<usize> {
    envp.iter().position(|e| {
        e.len() > variable.len() && e[variable.len()] == b'=' && {
            let name = &e[..variable.len()];
            if cfg!(windows) {
                name.eq_ignore_ascii_case(variable)
            } else {
                name == variable
            }
        }
    })
}

/// g_environ_getenv()
pub fn environ_getenv<'a>(envp: &'a [Vec<u8>], variable: &[u8]) -> Option<&'a [u8]> {
    environ_find(envp, variable).map(|i| &envp[i][variable.len() + 1..])
}

/// g_environ_setenv(..., TRUE)
pub fn environ_setenv(envp: &mut Environ, variable: &[u8], value: &[u8]) {
    let entry = [variable, b"=", value].concat();
    match environ_find(envp, variable) {
        Some(i) => envp[i] = entry,
        None => envp.push(entry),
    }
}

/// g_environ_unsetenv()
fn environ_unsetenv(envp: &mut Environ, variable: &[u8]) {
    while let Some(i) = environ_find(envp, variable) {
        envp.remove(i);
    }
}

/// envp (this process's when None) with venv active
pub fn venv_environ(venv: &[u8], envp: Option<Environ>) -> Environ {
    let mut envp = envp.unwrap_or_else(environ);
    let bin = build(&[venv, VENV_BIN]);
    let path = glib::until_nul(environ_getenv(&envp, b"PATH").unwrap_or_default());
    let new_path = if path.is_empty() { bin } else { [bin.as_slice(), SEARCHPATH_SEPARATOR, path].concat() };
    environ_setenv(&mut envp, b"VIRTUAL_ENV", glib::until_nul(venv));
    environ_setenv(&mut envp, b"PATH", &new_path);
    environ_unsetenv(&mut envp, b"PYTHONHOME");
    envp
}

pub fn venv_of(python: &[u8]) -> Option<Vec<u8>> {
    if python.is_empty() {
        return None;
    }
    let venv = glib::dirname(&glib::dirname(python));
    file_test(&build(&[&venv, b"pyvenv.cfg"]), TEST_IS_REGULAR).then_some(venv)
}

fn find_program(name: &str) -> Option<Vec<u8>> {
    gtk4::glib::find_program_in_path(name).map(|p| glib::path_bytes(&p).into_owned())
}

/// The virtual environment whose Python local() gives without any choice: a
/// program of the project
pub fn project_venv(dir: &[u8]) -> Option<Vec<u8>> {
    find_venv(dir).filter(|v| venv_has_jupyter(v))
}

/// The Python of the system
pub fn system() -> Option<Vec<u8>> {
    find_program("python3").or_else(|| find_program("python"))
}

/// The Python for a local notebook in dir and the environment to run it
/// with (None: this process's)
pub fn local(dir: Option<&[u8]>, chosen: Option<&[u8]>) -> (Option<Vec<u8>>, Option<Environ>) {
    if let Some(chosen) = chosen.filter(|c| !c.is_empty()) {
        let python = match chosen.strip_prefix(b"~/") {
            Some(rest) => build(&[&home_dir(), rest]),
            None => chosen.to_vec(),
        };
        let envp = venv_of(&python).map(|v| venv_environ(&v, None));
        return (Some(python), envp);
    }
    let venv = dir.and_then(find_venv);
    if let Some(v) = venv.as_ref().filter(|v| venv_has_jupyter(v)) {
        return (Some(venv_python(v)), Some(venv_environ(v, None)));
    }
    let envp = venv.map(|v| {
        let mut envp = environ();
        environ_setenv(&mut envp, VENV_VAR.as_bytes(), glib::until_nul(&v));
        envp
    });
    (system(), envp)
}

fn is_program(path: &[u8]) -> bool {
    file_test(path, TEST_IS_EXECUTABLE) && !file_test(path, TEST_IS_DIR)
}

fn add_found(out: &mut Vec<Vec<u8>>, python: Vec<u8>) {
    if is_program(&python) && !out.contains(&python) {
        out.push(python);
    }
}

fn collate_key(name: &[u8]) -> gtk4::glib::FilenameCollationKey {
    gtk4::glib::FilenameCollationKey::from(String::from_utf8_lossy(glib::until_nul(name)))
}

/// The Python of each folder of parent (sub/bin/name), newest first
fn add_each(out: &mut Vec<Vec<u8>>, parent: &[u8], name: &str) {
    let mut subs: Vec<(gtk4::glib::FilenameCollationKey, Vec<u8>)> =
        dir_names(parent).into_iter().filter(|s| s.first() != Some(&b'.')).map(|s| (collate_key(&s), s)).collect();
    subs.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, sub) in subs {
        add_found(out, build(&[parent, &sub, VENV_BIN, name.as_bytes()]));
    }
}

/// The first program called name in the folders of path
fn add_in_path(out: &mut Vec<Vec<u8>>, path: &[u8], name: &str) {
    let sep = SEARCHPATH_SEPARATOR[0];
    if let Some(python) = path
        .split(|&b| b == sep)
        .filter(|d| !d.is_empty())
        .map(|d| build(&[d, name.as_bytes()]))
        .find(|p| is_program(p))
    {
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
            Some(rest) => [&b"\"$HOME\"/"[..], &glib::remote_shell_quote(rest)].concat(),
            None => glib::remote_shell_quote(c),
        },
    }
}

/// What the user said of the virtual environments of a machine
#[derive(Default)]
pub struct RemoteTrust {
    /// Whose Python may run, or not
    pub answers: Vec<(Vec<u8>, bool)>,
    /// Another one: its folder is the message of the error "untrusted-python"
    /// (false: the Python of the machine runs)
    pub ask: bool,
}

impl RemoteTrust {
    /// The shell commands that leave in p the Python of the environment v only
    /// when it may run
    fn check(&self) -> Vec<u8> {
        let mut s = b"if [ -n \"$p\" ] && [ -z \"$c\" ]; then case $v in ".to_vec();
        for (venv, trusted) in &self.answers {
            s.extend(glib::remote_shell_quote(venv));
            s.extend_from_slice(if *trusted { b") ;; " } else { b") p=; v= ;; " });
        }
        s.extend_from_slice(if self.ask {
            b"*) printf '{\"ev\": \"error\", \"code\": \"untrusted-python\", \"message\": \"%s\"}\\n' \"$v\"; exit 126 ;; esac; fi; "
        } else {
            b"*) p=; v= ;; esac; fi; "
        });
        s
    }
}

pub fn remote_command(script: &[u8], dir: &[u8], chosen: Option<&[u8]>, trust: &RemoteTrust) -> Vec<u8> {
    // c: the Python chosen; else v: the virtual environment (as
    // find_venv()), p: its Python when it has Jupyter
    let parts: [&[u8]; 9] = [
        b"c=",
        &remote_word(chosen),
        b"; d=",
        &glib::remote_shell_quote(dir),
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
            "[ -d \"$j\" ] && p=$v/bin/python; done; fi; "
        )
        .as_bytes(),
        &trust.check(),
        concat!(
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
        &glib::remote_shell_quote(script),
        b"",
    ];
    parts.concat()
}

/// The Python chosen in file (a key file of folder groups) for dir or the
/// nearest folder above it
pub fn chosen(file: &[u8], dir: &[u8]) -> Option<Vec<u8>> {
    if dir.is_empty() {
        return None;
    }
    let kf = load_choices(file);
    let mut d = dir.to_vec();
    for _ in 0..MAX_LEVELS {
        // A key file is UTF-8: no Python is kept for another name
        let python =
            std::str::from_utf8(&d).ok().and_then(|group| kf.string(group, KEY_PYTHON)).filter(|p| !p.is_empty());
        if python.is_some() {
            return python;
        }
        let up = glib::dirname(&d);
        let top = up == d || up == b".";
        d = up;
        if top {
            break;
        }
    }
    None
}

fn load_choices(file: &[u8]) -> glib::KeyFile {
    let kf = glib::KeyFile::new();
    kf.load(file, glib::KEY_FILE_KEEP_COMMENTS); // missing: none
    kf
}

/// Python (None or empty: the default) chosen in file for dir; GLib's
/// error when it fails
pub fn choose(file: &[u8], dir: &[u8], python: Option<&[u8]>) -> Result<(), gtk4::glib::Error> {
    let dir = glib::until_nul(dir);
    if dir.is_empty() || dir.iter().any(|ch| b"[]\n\r".contains(ch)) {
        return Err(gtk4::glib::Error::new(gtk4::glib::KeyFileError::InvalidValue, &String::from_utf8_lossy(dir)));
    }
    let kf = load_choices(file);
    let Ok(group) = std::str::from_utf8(dir) else {
        return Err(gtk4::glib::Error::new(gtk4::glib::KeyFileError::InvalidValue, &String::from_utf8_lossy(dir)));
    };
    match python.map(glib::until_nul).filter(|p| !p.is_empty()) {
        Some(p) => kf.set_string(group, KEY_PYTHON, p),
        None => kf.remove_group(group),
    }
    kf.save_to(file)
}
