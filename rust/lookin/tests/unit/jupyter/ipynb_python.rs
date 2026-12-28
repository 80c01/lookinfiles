//! ipynb_python: virtual environments made in a temporary folder, their
//! Python a shell script.

use crate::support::{tmp_dir, Suite};
use lookin::jupyter::ipynb_python as ip;
use std::path::{Path, PathBuf};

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

/// IPYNB_PYTHON_VENV_VAR of jupyter/ipynb_python.rs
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

fn text(b: Vec<u8>) -> String {
    String::from_utf8(b).unwrap()
}

fn venv_python(venv: &Path) -> String {
    text(ip::venv_python(ps(venv).as_bytes()))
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

fn find_venv(dir: Option<&Path>) -> Option<String> {
    dir.and_then(|d| ip::find_venv(ps(d).as_bytes())).map(text)
}

fn has_jupyter(venv: &Path) -> bool {
    ip::venv_has_jupyter(ps(venv).as_bytes())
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

/// An environment (None: this process's)
struct Env(Option<ip::Environ>);

impl Env {
    fn get(&self, name: &str) -> Option<&str> {
        self.0.as_deref().and_then(|e| ip::environ_getenv(e, name.as_bytes())).map(|v| std::str::from_utf8(v).unwrap())
    }
}

fn environ() {
    let envp = ["PATH=/usr/bin", "PYTHONHOME=/x", "A=1"].iter().map(|s| s.as_bytes().to_vec()).collect();
    let e = Env(Some(ip::venv_environ(b"/p/.venv", Some(envp))));
    assert_eq!(e.get("VIRTUAL_ENV"), Some("/p/.venv"));
    assert_eq!(e.get("PATH"), Some("/p/.venv/bin:/usr/bin"));
    assert_eq!(e.get("PYTHONHOME"), None);
    assert_eq!(e.get("A"), Some("1"));
}

/// local(): the Python and the environment (None: this process's)
fn local_python(dir: &str, chosen: Option<&str>) -> (Option<String>, Env) {
    let (python, envp) = ip::local(Some(dir.as_bytes()), chosen.map(str::as_bytes));
    (python.map(text), Env(envp))
}

fn local() {
    let t = Tree::new();
    let (_python, envp) = local_python(ps(&t.sub), None);
    assert!(envp.0.is_none()); // no virtual environment: python3 of the PATH, here

    make_venv(&t.venv);
    let (_python, envp) = local_python(ps(&t.sub), None);
    assert!(envp.0.is_some()); // without Jupyter: said to the bridge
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
    run_remote_trusting(script, dir, chosen, env, &ip::RemoteTrust::default())
}

fn run_remote_trusting(
    script: &str,
    dir: Option<&Path>,
    chosen: Option<&str>,
    env: Option<&[String]>,
    trust: &ip::RemoteTrust,
) -> String {
    let line = text(ip::remote_command(
        script.as_bytes(),
        dir.map_or(&b""[..], |d| ps(d).as_bytes()),
        chosen.map(str::as_bytes),
        trust,
    ));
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
    let said = |trusted, ask| ip::RemoteTrust { answers: vec![(ps(&t.venv).as_bytes().to_vec(), trusted)], ask };
    let run = |script, trust: &_| run_remote_trusting(script, Some(&t.sub), None, Some(&env), trust);
    assert_eq!(run("S", &said(true, true)), format!("venv:{}:-c S --list\n", ps(&t.venv)));
    // Not when the user said no, nor before an answer
    assert_eq!(run(&script, &said(false, true)), "None ['--list']\n");
    assert_eq!(run(&script, &ip::RemoteTrust::default()), "None ['--list']\n");
    let asked = run(&script, &ip::RemoteTrust { answers: vec![(b"/other".to_vec(), true)], ask: true });
    assert_eq!(
        asked,
        format!("{{\"ev\": \"error\", \"code\": \"untrusted-python\", \"message\": \"{}\"}}\n", ps(&t.venv))
    );

    // The search stops at the home folder
    env[1] = format!("HOME={}", ps(&t.sub));
    assert_eq!(run_remote(&script, Some(&t.sub), Some(&env)), "None ['--list']\n");

    // A Python chosen: it, whatever the folder; active when in a venv
    let chosen = venv_python(&t.venv);
    assert_eq!(run_remote_with("S", None, Some(&chosen), Some(&env)), format!("venv:{}:-c S --list\n", ps(&t.venv)));
    // ~/ is the home folder of the machine
    write_file(&t.sub.join("py"), "#!/bin/sh\necho \"other:$VIRTUAL_ENV:$1\"\n", 0o755);
    assert_eq!(run_remote_with("S", Some(&t.sub), Some("~/py"), Some(&env)), "other::-c\n");
    assert!(run_remote_with("S", Some(&t.sub), Some("/missing/python"), Some(&env))
        .contains("\"code\": \"no-python\", \"message\": \"/missing/python not found\""));
}

fn venv_of(python: &str) -> Option<String> {
    ip::venv_of(python.as_bytes()).map(text)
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
    assert!(envp.0.is_none());
    let (python, _envp) = local_python(ps(&t.sub), Some("~/bin/python"));
    let expected = glib::home_dir().join("bin").join("python");
    assert_eq!(python.as_deref(), Some(ps(&expected)));
}

fn chosen_of(file: &Path, dir: &Path) -> Option<String> {
    ip::chosen(ps(file).as_bytes(), ps(dir).as_bytes()).map(text)
}

fn choose(file: &Path, dir: &str, python: Option<&str>) -> Result<(), glib::Error> {
    ip::choose(ps(file).as_bytes(), dir.as_bytes(), python.map(str::as_bytes))
}

fn choices() {
    let t = Tree::new();
    let file = t.root.join("config").join("jupyter.ini");
    assert_eq!(chosen_of(&file, &t.sub), None);
    assert!(choose(&file, ps(&t.repo), Some("/opt/py/bin/python")).is_ok());
    assert_eq!(chosen_of(&file, &t.sub).as_deref(), Some("/opt/py/bin/python")); // from its parent
    assert_eq!(chosen_of(&file, &t.root), None);
    assert!(choose(&file, ps(&t.sub), Some("/other/python")).is_ok());
    assert_eq!(chosen_of(&file, &t.sub).as_deref(), Some("/other/python")); // the nearest
    assert!(choose(&file, ps(&t.sub), None).is_ok());
    assert_eq!(chosen_of(&file, &t.sub).as_deref(), Some("/opt/py/bin/python"));
    assert!(choose(&file, "/a[b]", Some("/x")).is_err());
}

fn make_program(path: &Path) {
    write_file(path, "#!/bin/sh\n", 0o755);
}

fn found_in(dir: &Path, home: Option<&Path>, path: Option<&str>) -> Vec<String> {
    ip::found(Some(ps(dir).as_bytes()), home.map(|h| ps(h).as_bytes()), path.map(str::as_bytes))
        .into_iter()
        .map(text)
        .collect()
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
