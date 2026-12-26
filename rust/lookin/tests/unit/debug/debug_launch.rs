//! debug_launch: the kind of a file, the adapter found (lldb-dap, GDB,
//! debugpy), the launch arguments of each adapter, the programs of a
//! project, a virtual environment's debugpy and the Python chosen.

use crate::support::{tmp_dir, Suite};
use lookin::debug::debug_launch::DebugAdapter;
use lookin::debug::debug_launch::DebugKind;
use lookin::debug::debug_launch::*;
use std::cell::Cell;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

pub const SUITE: Suite = Suite {
    name: "debug_launch",
    display: false,
    cases: &[
        ("kind", kind),
        ("adapter", adapter),
        ("arguments", arguments),
        ("programs", programs),
        ("venv", venv),
        ("python", python),
    ],
    ..Suite::BASE
};

thread_local! {
    static INSTALLED: Cell<Option<&'static [&'static str]>> = const { Cell::new(None) };
}

fn set_installed(programs: Option<&'static [&'static str]>) {
    INSTALLED.with(|i| i.set(programs));
}

fn fake_find(program: &[u8]) -> Option<Vec<u8>> {
    let program = std::str::from_utf8(program).unwrap();
    INSTALLED
        .with(|i| i.get())
        .is_some_and(|l| l.contains(&program))
        .then(|| format!("/usr/bin/{program}").into_bytes())
}

fn kind() {
    assert_eq!(debug_launch_kind(b"/p/main.c"), DebugKind::Native);
    assert_eq!(debug_launch_kind(b"/p/src/lib.RS"), DebugKind::Native);
    assert_eq!(debug_launch_kind(b"/p/a.cpp"), DebugKind::Native);
    assert_eq!(debug_launch_kind(b"/p/x.py"), DebugKind::Python);
    assert_eq!(debug_launch_kind(b"/p/notes.md"), DebugKind::None);
    assert_eq!(debug_launch_kind(b"/p.d/Makefile"), DebugKind::None);
    assert_eq!(debug_launch_kind(b""), DebugKind::None);
}

/// argv[i] as text
fn nth(argv: &[Vec<u8>], i: usize) -> Option<&str> {
    argv.get(i).map(|a| std::str::from_utf8(a).unwrap())
}

fn adapter() {
    set_installed(Some(&["gdb", "lldb-dap", "python3"]));
    let a = debug_launch_adapter(DebugKind::Native, &fake_find);
    assert_eq!(a.adapter, DebugAdapter::Lldb);
    assert_eq!(nth(&a.argv, 0), Some("/usr/bin/lldb-dap"));
    assert!(nth(&a.argv, 1).is_none());
    assert_eq!(a.name, "lldb-dap");
    let a = debug_launch_adapter(DebugKind::Python, &fake_find);
    assert_eq!(a.adapter, DebugAdapter::Debugpy);
    assert_eq!(nth(&a.argv, 0), Some("/usr/bin/python3"));
    assert_eq!(nth(&a.argv, 2), Some("debugpy.adapter"));
    set_installed(Some(&["gdb", "python"]));
    let a = debug_launch_adapter(DebugKind::Native, &fake_find);
    assert_eq!(a.adapter, DebugAdapter::Gdb);
    assert_eq!(nth(&a.argv, 1), Some("-i"));
    assert_eq!(nth(&a.argv, 2), Some("dap"));
    let a = debug_launch_adapter(DebugKind::Python, &fake_find);
    assert_eq!(a.adapter, DebugAdapter::Debugpy);
    assert_eq!(nth(&a.argv, 0), Some("/usr/bin/python"));
    set_installed(Some(&["gdb", "lldb-dap-19"]));
    let a = debug_launch_adapter(DebugKind::Native, &fake_find);
    assert_eq!(a.adapter, DebugAdapter::Lldb);
    assert_eq!(nth(&a.argv, 0), Some("/usr/bin/lldb-dap-19"));
    assert_eq!(a.name, "lldb-dap-19");
    set_installed(None);
    let a = debug_launch_adapter(DebugKind::Native, &fake_find);
    assert_eq!(a.adapter, DebugAdapter::None);
    assert!(a.argv.is_empty());
    assert!(a.name.is_empty());
    assert_eq!(debug_launch_adapter(DebugKind::None, &fake_find).adapter, DebugAdapter::None);
}

fn args_of(adapter: DebugAdapter, l: &DebugLaunch) -> String {
    String::from_utf8(debug_launch_arguments(adapter, l)).unwrap()
}

fn v(items: &[&str]) -> Vec<Vec<u8>> {
    items.iter().map(|s| s.as_bytes().to_vec()).collect()
}

fn arguments() {
    let args = v(&["-v", "a b"]);
    let l = DebugLaunch { program: b"/p/a.out", args: &args, cwd: Some(b"/p"), ..DebugLaunch::default() };
    let s = args_of(DebugAdapter::Gdb, &l);
    assert_eq!(
        s,
        "{\"program\":\"/p/a.out\",\"args\":[\"-v\",\"a b\"],\"cwd\":\"/p\",\"stopAtBeginningOfMainSubprogram\":false}"
    );
    let l2 = DebugLaunch { program: b"/p/a.out", stop_on_entry: true, ..DebugLaunch::default() };
    let s = args_of(DebugAdapter::Lldb, &l2);
    assert_eq!(
        s,
        "{\"name\":\"Launch\",\"type\":\"lldb-dap\",\"request\":\"launch\",\"program\":\"/p/a.out\",\"args\":[],\
         \"stopOnEntry\":true,\"disableASLR\":false,\"initCommands\":[\"settings set target.disable-aslr false\"]}"
    );
    let l3 = DebugLaunch { program: b"/p/x.py", cwd: Some(b"/p"), ..DebugLaunch::default() };
    let s = args_of(DebugAdapter::Debugpy, &l3);
    assert!(s.contains("\"type\":\"python\""));
    assert!(s.contains("\"console\":\"internalConsole\""));
    assert!(s.contains("\"stopOnEntry\":false"));
    assert!(s.contains("\"justMyCode\":true"));
    assert!(!s.contains("\"env\""));
    assert!(!s.contains("\"python\":"));
    // The environment: an object, a list for lldb-dap
    let env = v(&["A=1", "B=x=y"]);
    let l4 = DebugLaunch { program: b"/p/a.out", env: &env, ..DebugLaunch::default() };
    let s = args_of(DebugAdapter::Gdb, &l4);
    assert!(s.contains(",\"env\":{\"A\":\"1\",\"B\":\"x=y\"}"));
    let s = args_of(DebugAdapter::Lldb, &l4);
    assert!(s.contains(",\"env\":[\"A=1\",\"B=x=y\"]"));
    // A module run by another Python, the libraries stepped into
    let l5 = DebugLaunch {
        program: b"/p/x.py",
        module: Some("pkg.cli"),
        python: Some(b"/p/.venv/bin/python"),
        all_code: true,
        ..DebugLaunch::default()
    };
    let s = args_of(DebugAdapter::Debugpy, &l5);
    assert!(s.contains("\"module\":\"pkg.cli\""));
    assert!(!s.contains("\"program\""));
    assert!(s.contains("\"python\":\"/p/.venv/bin/python\""));
    assert!(s.contains("\"justMyCode\":false"));
    // module is debugpy's only
    let s = args_of(DebugAdapter::Gdb, &l5);
    assert!(s.contains("\"program\":\"/p/x.py\""));
    assert!(!s.contains("\"module\""));
    assert!(!s.contains("\"python\""));
}

fn put(path: &Path, data: &[u8], mode: u32, mtime: i64) {
    assert!(std::fs::create_dir_all(path.parent().unwrap()).is_ok());
    assert!(std::fs::write(path, data).is_ok());
    assert!(std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).is_ok());
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(mtime as u64);
    std::fs::File::options().write(true).open(path).unwrap().set_modified(time).unwrap();
}

fn programs_of(root: Option<&Path>, max: u32) -> Vec<String> {
    let list = debug_launch_programs(root.map(|r| r.to_str().unwrap().as_bytes()), max);
    list.into_iter().map(|p| String::from_utf8(p).unwrap()).collect()
}

fn programs() {
    let root = tmp_dir("debug_launch_XXXXXX");
    let a = root.join("app");
    let b = root.join("build").join("tool");
    let c = root.join("target").join("debug").join("rusty");
    let script = root.join("run.sh");
    let plain = root.join("build").join("data.bin");
    let lib = root.join("build").join("libx.so");
    let elf = b"\x7fELF....";
    put(&a, elf, 0o755, 1000);
    put(&b, elf, 0o755, 3000);
    put(&c, elf, 0o755, 2000);
    put(&script, b"#!/bin/sh\n", 0o755, 4000);
    put(&plain, elf, 0o644, 5000);
    put(&lib, elf, 0o755, 6000);
    let list = programs_of(Some(&root), 0);
    assert_eq!(list.len(), 3);
    assert_eq!(list[0], b.to_str().unwrap());
    assert_eq!(list[1], c.to_str().unwrap());
    assert_eq!(list[2], a.to_str().unwrap());
    assert_eq!(programs_of(Some(&root), 1).len(), 1);
    assert_eq!(programs_of(None, 5).len(), 0);
    for f in [&a, &b, &c, &script, &plain, &lib] {
        let _ = std::fs::remove_file(f);
    }
    let _ = std::fs::remove_dir(root.join("target").join("debug"));
    let _ = std::fs::remove_dir(root.join("target"));
    let _ = std::fs::remove_dir(root.join("build"));
    let _ = std::fs::remove_dir(&root);
}

fn has_debugpy(venv: &Path) -> bool {
    debug_launch_venv_has_debugpy(venv.to_str().unwrap().as_bytes())
}

fn venv() {
    let venv = tmp_dir("debug_venv_XXXXXX");
    assert!(!has_debugpy(&venv));
    let pkg = venv.join("lib").join("python3.13").join("site-packages").join("debugpy");
    assert!(std::fs::create_dir_all(&pkg).is_ok());
    assert!(has_debugpy(&venv));
    let argv = debug_launch_debugpy_argv(b"/v/bin/python");
    assert_eq!(nth(&argv, 0), Some("/v/bin/python"));
    assert_eq!(nth(&argv, 2), Some("debugpy.adapter"));
    assert!(nth(&argv, 3).is_none());
    let mut cur = pkg.clone();
    for _ in 0..4 {
        let _ = std::fs::remove_dir(&cur);
        cur = cur.parent().unwrap().to_path_buf();
    }
    let _ = std::fs::remove_dir(&venv);
}

fn python_of(chosen: Option<&str>, root: &Path, src: &Path, choices: Option<&Path>) -> Option<String> {
    let b = |p: &Path| p.to_str().unwrap().as_bytes().to_vec();
    let found = debug_launch_python(
        chosen.map(str::as_bytes),
        Some(&b(root)),
        Some(&b(src)),
        choices.map(b).as_deref(),
        &fake_find,
    );
    found.map(|p| String::from_utf8(p).unwrap())
}

fn python() {
    let root = tmp_dir("debug_python_XXXXXX");
    assert!(std::fs::create_dir(root.join(".git")).is_ok());
    let src = root.join("src");
    assert!(std::fs::create_dir(&src).is_ok());
    set_installed(Some(&["python3"]));
    // No virtual environment, nothing chosen: python3 of the PATH
    assert!(python_of(None, &root, &src, None).is_none());
    assert_eq!(python_of(Some("python3"), &root, &src, None).as_deref(), Some("/usr/bin/python3"));
    assert_eq!(python_of(Some("/opt/py/bin/python"), &root, &src, None).as_deref(), Some("/opt/py/bin/python"));
    // The project's virtual environment
    let venv = root.join(".venv");
    let cfg = venv.join("pyvenv.cfg");
    let python = venv.join("bin").join("python");
    let python_s = python.to_str().unwrap();
    put(&cfg, b"home = /usr/bin\n", 0o644, 1000);
    put(&python, b"#!", 0o755, 1000);
    assert_eq!(python_of(Some(""), &root, &src, None).as_deref(), Some(python_s));
    assert_eq!(python_of(Some(".venv"), &root, &src, None).as_deref(), Some(python_s)); // its folder, relative
                                                                                        // The Python chosen for the notebooks of the folder
    let choices = root.join("jupyter.ini");
    let ini = format!("[{}]\npython=/opt/other/python\n", root.display());
    put(&choices, ini.as_bytes(), 0o644, 1000);
    assert_eq!(python_of(None, &root, &src, Some(&choices)).as_deref(), Some("/opt/other/python"));
    // The adapter: the venv's Python without debugpy runs the program only
    let p = python_s.as_bytes();
    let a = debug_launch_python_adapter(Some(p), &fake_find);
    assert_eq!(a.adapter, DebugAdapter::Debugpy);
    assert_eq!(nth(&a.argv, 0), Some("/usr/bin/python3"));
    assert_eq!(a.debuggee.as_deref(), Some(p));
    let pkg = venv.join("lib").join("python3.13").join("site-packages").join("debugpy");
    assert!(std::fs::create_dir_all(&pkg).is_ok());
    let a = debug_launch_python_adapter(Some(p), &fake_find);
    assert_eq!(a.adapter, DebugAdapter::Debugpy);
    assert_eq!(nth(&a.argv, 0), Some(python_s));
    assert!(a.debuggee.is_none());
    // A Python out of a virtual environment runs both
    let a = debug_launch_python_adapter(Some(b"/opt/py/bin/python"), &fake_find);
    assert_eq!(a.adapter, DebugAdapter::Debugpy);
    assert_eq!(nth(&a.argv, 0), Some("/opt/py/bin/python"));
    assert!(a.debuggee.is_none());
    set_installed(Some(&[]));
    let a = debug_launch_python_adapter(None, &fake_find);
    assert_eq!(a.adapter, DebugAdapter::None);
    assert!(a.debuggee.is_none());
    set_installed(None);
    let _ = std::fs::remove_dir_all(&root);
}
