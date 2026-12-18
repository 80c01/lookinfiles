//! ipynb_python: virtual environments made in a temporary folder, their
//! Python a shell script.

use crate::support::{borrowed, cstr, owned, tmp_dir, Suite};
use glib::ffi::{g_environ_getenv, g_error_free, g_strdupv, g_strfreev, GError};
use lookin::jupyter::ipynb_python::*;
use std::ffi::c_char;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "ipynb_python",
    display: false,
    cases: &[
        ("find", find),
        ("environ", environ),
        ("local", local),
        ("remote_command", remote_command),
        ("local_chosen", local_chosen),
        ("choices", choices),
        ("found", found),
    ],
    ..Suite::BASE
};

/// IPYNB_PYTHON_VENV_VAR of src/jupyter/ipynb_python.h
const IPYNB_PYTHON_VENV_VAR: &str = "LOOKIN_IPYNB_VENV";

fn ps(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn write_file(path: &Path, text: &str, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn venv_python(venv: &Path) -> String {
    let v = cstr(ps(venv));
    // SAFETY: a C string; the path handed over
    unsafe { owned(ipynb_python_venv_python(v.as_ptr())) }.unwrap()
}

/// A virtual environment in folder venv; its Python prints its
/// VIRTUAL_ENV and arguments
fn make_venv(venv: &Path) {
    write_file(&venv.join("pyvenv.cfg"), "home = /usr/bin\n", 0o644);
    write_file(Path::new(&venv_python(venv)), "#!/bin/sh\necho \"venv:$VIRTUAL_ENV:$*\"\n", 0o755);
}

fn add_jupyter(venv: &Path) {
    std::fs::create_dir_all(venv.join("lib").join("python3.12").join("site-packages").join("jupyter_client")).unwrap();
}

struct Tree {
    root: PathBuf, // the temporary folder
    repo: PathBuf, // root/repo, with .git
    sub: PathBuf,  // root/repo/a/b: the notebook's folder
    venv: PathBuf, // root/repo/.venv
}

impl Tree {
    fn new() -> Tree {
        let root = tmp_dir("ipynb-python-XXXXXX");
        let repo = root.join("repo");
        let sub = repo.join("a").join("b");
        let venv = repo.join(".venv");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(&sub).unwrap();
        Tree { root, repo, sub, venv }
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn opt_c(s: Option<&str>) -> Option<std::ffi::CString> {
    s.map(cstr)
}

fn ptr(c: &Option<std::ffi::CString>) -> *const c_char {
    c.as_ref().map_or(null(), |c| c.as_ptr())
}

fn find_venv(dir: Option<&Path>) -> Option<String> {
    let d = opt_c(dir.map(ps));
    // SAFETY: NULL or a C string; the path handed over
    unsafe { owned(ipynb_python_find_venv(ptr(&d))) }
}

fn has_jupyter(venv: &Path) -> bool {
    let v = cstr(ps(venv));
    // SAFETY: a C string
    unsafe { ipynb_python_venv_has_jupyter(v.as_ptr()) != 0 }
}

fn find() {
    let t = Tree::new();
    assert_eq!(find_venv(Some(&t.sub)), None);
    assert_eq!(find_venv(None), None);

    // Above the repository: not looked at
    let outside = t.root.join("venv");
    make_venv(&outside);
    assert_eq!(find_venv(Some(&t.sub)), None);

    // A folder without pyvenv.cfg is not one
    std::fs::create_dir_all(t.repo.join("a").join("env").join("bin")).unwrap();
    assert_eq!(find_venv(Some(&t.sub)), None);

    make_venv(&t.venv);
    assert_eq!(find_venv(Some(&t.sub)).as_deref(), Some(ps(&t.venv)));
    assert_eq!(find_venv(Some(&t.repo)).as_deref(), Some(ps(&t.venv)));

    // The nearest one first
    let near = t.repo.join("a").join("venv");
    make_venv(&near);
    assert_eq!(find_venv(Some(&t.sub)).as_deref(), Some(ps(&near)));

    assert!(!has_jupyter(&t.venv));
    add_jupyter(&t.venv);
    assert!(has_jupyter(&t.venv));
}

/// An environment vector, freed with it
struct Env(*mut *mut c_char);

impl Drop for Env {
    fn drop(&mut self) {
        // SAFETY: NULL or a vector of ours
        unsafe { g_strfreev(self.0) };
    }
}

impl Env {
    fn get(&self, name: &str) -> Option<&str> {
        let n = cstr(name);
        // SAFETY: a NULL-terminated vector; the value it keeps
        unsafe { borrowed(g_environ_getenv(self.0, n.as_ptr())) }
    }
}

fn environ() {
    let envp = crate::support::CStrv::new(&["PATH=/usr/bin", "PYTHONHOME=/x", "A=1"]);
    // SAFETY: a copy of the vector handed over; the result handed back
    let e = Env(unsafe { ipynb_python_venv_environ(c"/p/.venv".as_ptr(), g_strdupv(envp.as_ptr() as *mut *mut c_char)) });
    assert_eq!(e.get("VIRTUAL_ENV"), Some("/p/.venv"));
    assert_eq!(e.get("PATH"), Some("/p/.venv/bin:/usr/bin"));
    assert_eq!(e.get("PYTHONHOME"), None);
    assert_eq!(e.get("A"), Some("1"));
}

/// ipynb_python_local(): the Python and the environment (None for NULL)
fn local_python(dir: &str, chosen: Option<&str>) -> (Option<String>, Env) {
    let (d, c) = (cstr(dir), opt_c(chosen));
    let mut envp: *mut *mut c_char = null_mut();
    // SAFETY: C strings; an out slot of ours; both results handed over
    let python = unsafe { owned(ipynb_python_local(d.as_ptr(), ptr(&c), &mut envp)) };
    (python, Env(envp))
}

fn local() {
    let t = Tree::new();
    let (_python, envp) = local_python(ps(&t.sub), None);
    assert!(envp.0.is_null()); // no virtual environment: python3 of the PATH, here

    make_venv(&t.venv);
    let (_python, envp) = local_python(ps(&t.sub), None);
    assert!(!envp.0.is_null()); // without Jupyter: said to the bridge
    assert_eq!(envp.get(IPYNB_PYTHON_VENV_VAR), Some(ps(&t.venv)));
    assert_eq!(envp.get("PATH").map(String::from), std::env::var("PATH").ok()); // not active

    add_jupyter(&t.venv);
    let (python, envp) = local_python(ps(&t.sub), None);
    assert_eq!(python, Some(venv_python(&t.venv)));
    assert_eq!(envp.get("VIRTUAL_ENV"), Some(ps(&t.venv)));
    assert_eq!(envp.get(IPYNB_PYTHON_VENV_VAR), None);
}

/// The remote line run by a local sh with " --list" after it
fn run_remote_with(script: &str, dir: Option<&Path>, chosen: Option<&str>, env: Option<&[String]>) -> String {
    let (s, d, c) = (cstr(script), opt_c(dir.map(ps)), opt_c(chosen));
    // SAFETY: C strings or NULL; the line handed over
    let line = unsafe { owned(ipynb_python_remote_command(s.as_ptr(), ptr(&d), ptr(&c))) }.unwrap();
    let mut cmd = std::process::Command::new("/bin/sh");
    cmd.arg("-c").arg(format!("{line} --list"));
    if let Some(env) = env {
        cmd.env_clear();
        for kv in env {
            let (k, v) = kv.split_once('=').unwrap();
            cmd.env(k, v);
        }
    }
    let out = cmd.stderr(std::process::Stdio::inherit()).output().expect("sh runs");
    String::from_utf8(out.stdout).unwrap()
}

fn run_remote(script: &str, dir: Option<&Path>, env: Option<&[String]>) -> String {
    run_remote_with(script, dir, None, env)
}

fn remote_command() {
    // The script gets the arguments that follow
    assert_eq!(run_remote("import sys\nprint('it''s', sys.argv[1:])\n", None, None), "its ['--list']\n");

    let none = ["PATH=/nonexistent".to_string()];
    assert!(run_remote("print(1)", None, Some(&none)).contains("\"code\": \"no-python\""));

    let t = Tree::new();
    let script = format!("import os, sys\nprint(os.environ.get('{IPYNB_PYTHON_VENV_VAR}'), sys.argv[1:])\n");
    let path = format!("PATH={}", std::env::var("PATH").unwrap_or_default());
    let mut env = vec![path, format!("HOME={}", ps(&t.root))];
    assert_eq!(run_remote(&script, Some(&t.sub), Some(&env)), "None ['--list']\n");

    // A virtual environment without Jupyter: python3, told where it is
    make_venv(&t.venv);
    assert_eq!(run_remote(&script, Some(&t.sub), Some(&env)), format!("{} ['--list']\n", ps(&t.venv)));

    // With Jupyter: its Python, active
    add_jupyter(&t.venv);
    assert_eq!(run_remote("S", Some(&t.sub), Some(&env)), format!("venv:{}:-c S --list\n", ps(&t.venv)));

    // The search stops at the home folder
    env[1] = format!("HOME={}", ps(&t.sub));
    assert_eq!(run_remote(&script, Some(&t.sub), Some(&env)), "None ['--list']\n");

    // A Python chosen: it, whatever the folder; active when in a venv
    let chosen = venv_python(&t.venv);
    assert_eq!(run_remote_with("S", None, Some(&chosen), Some(&env)), format!("venv:{}:-c S --list\n", ps(&t.venv)));
    // ~/ is the home folder of the machine
    write_file(&t.sub.join("py"), "#!/bin/sh\necho \"other:$VIRTUAL_ENV:$1\"\n", 0o755);
    assert_eq!(run_remote_with("S", Some(&t.sub), Some("~/py"), Some(&env)), "other::-c\n");
    assert!(run_remote_with("S", Some(&t.sub), Some("/missing/python"), Some(&env)).contains("\"code\": \"no-python\", \"message\": \"/missing/python not found\""));
}

fn venv_of(python: &str) -> Option<String> {
    let p = cstr(python);
    // SAFETY: a C string; the path handed over
    unsafe { owned(ipynb_python_venv_of(p.as_ptr())) }
}

fn local_chosen() {
    let t = Tree::new();
    make_venv(&t.venv); // without Jupyter: the Python chosen wins anyway
    let chosen = venv_python(&t.venv);
    let (python, envp) = local_python(ps(&t.root), Some(&chosen));
    assert_eq!(python.as_deref(), Some(chosen.as_str()));
    assert_eq!(envp.get("VIRTUAL_ENV"), Some(ps(&t.venv)));
    drop(envp);
    assert_eq!(venv_of(&chosen).as_deref(), Some(ps(&t.venv)));
    assert_eq!(venv_of("/usr/bin/python3"), None);

    let (python, envp) = local_python(ps(&t.sub), Some("/usr/bin/python3"));
    assert_eq!(python.as_deref(), Some("/usr/bin/python3"));
    assert!(envp.0.is_null());
    let (python, _envp) = local_python(ps(&t.sub), Some("~/bin/python"));
    // SAFETY: GLib's home folder
    let home = unsafe { borrowed(glib::ffi::g_get_home_dir()) }.unwrap().to_string();
    let expected = Path::new(&home).join("bin").join("python");
    assert_eq!(python.as_deref(), Some(ps(&expected)));
}

fn chosen_of(file: &Path, dir: &Path) -> Option<String> {
    let (f, d) = (cstr(ps(file)), cstr(ps(dir)));
    // SAFETY: C strings; the path handed over
    unsafe { owned(ipynb_python_chosen(f.as_ptr(), d.as_ptr())) }
}

fn choose(file: &Path, dir: &str, python: Option<&str>, error: Option<&mut *mut GError>) -> bool {
    let (f, d, p) = (cstr(ps(file)), cstr(dir), opt_c(python));
    // SAFETY: C strings or NULL; NULL or an error slot of ours
    unsafe { ipynb_python_choose(f.as_ptr(), d.as_ptr(), ptr(&p), error.map_or(null_mut(), |e| (e as *mut *mut GError).cast())) != 0 }
}

fn choices() {
    let t = Tree::new();
    let file = t.root.join("config").join("jupyter.ini");
    assert_eq!(chosen_of(&file, &t.sub), None);
    assert!(choose(&file, ps(&t.repo), Some("/opt/py/bin/python"), None));
    assert_eq!(chosen_of(&file, &t.sub).as_deref(), Some("/opt/py/bin/python")); // from its parent
    assert_eq!(chosen_of(&file, &t.root), None);
    assert!(choose(&file, ps(&t.sub), Some("/other/python"), None));
    assert_eq!(chosen_of(&file, &t.sub).as_deref(), Some("/other/python")); // the nearest
    assert!(choose(&file, ps(&t.sub), None, None));
    assert_eq!(chosen_of(&file, &t.sub).as_deref(), Some("/opt/py/bin/python"));
    let mut error = null_mut();
    assert!(!choose(&file, "/a[b]", Some("/x"), Some(&mut error)));
    assert!(!error.is_null());
    // SAFETY: the error of ours
    unsafe { g_error_free(error) };
}

fn make_program(path: &Path) {
    write_file(path, "#!/bin/sh\n", 0o755);
}

fn found_in(dir: &Path, home: Option<&Path>, path: Option<&str>) -> Vec<String> {
    let (d, h, p) = (cstr(ps(dir)), opt_c(home.map(ps)), opt_c(path));
    // SAFETY: C strings or NULL; the array handed over, unreffed
    unsafe {
        let a = ipynb_python_found(d.as_ptr(), ptr(&h), ptr(&p));
        let out = (0..(*a).len as usize).map(|i| borrowed(*(*a).pdata.add(i) as *const c_char).unwrap().to_string()).collect();
        glib::ffi::g_ptr_array_unref(a.cast());
        out
    }
}

fn found() {
    let t = Tree::new();
    make_venv(&t.venv);
    let home = t.root.join("home");
    let bin = t.root.join("bin");
    let bin2 = t.root.join("bin2");
    let p39 = home.join(".pyenv").join("versions").join("3.9.1").join("bin").join("python");
    let p312 = home.join(".pyenv").join("versions").join("3.12.4").join("bin").join("python");
    let conda = home.join("miniconda3").join("bin").join("python");
    let env = home.join("miniconda3").join("envs").join("ml").join("bin").join("python");
    let python3 = bin.join("python3");
    let python312 = bin2.join("python3.12");
    let shadowed = bin2.join("python3");
    let not_program = bin.join("python");
    for p in [&p39, &p312, &conda, &env, &python3, &python312, &shadowed] {
        make_program(p);
    }
    write_file(&not_program, "", 0o644);
    let path = [ps(&bin), "", ps(&bin2)].join(":");

    let found = found_in(&t.sub, Some(&home), Some(&path));
    let venv_python = venv_python(&t.venv);
    let want = [venv_python.as_str(), ps(&p312), ps(&p39), ps(&conda), ps(&env), ps(&python3), ps(&python312)];
    assert_eq!(found.len(), want.len());
    for (f, w) in found.iter().zip(want) {
        assert_eq!(f, w);
    }

    // Nothing to look in: nothing found
    assert_eq!(found_in(&t.root.join("empty"), None, None).len(), 0);
}
