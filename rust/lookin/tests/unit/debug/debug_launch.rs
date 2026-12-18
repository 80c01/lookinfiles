//! debug_launch: the kind of a file, the adapter found (lldb-dap, GDB,
//! debugpy), the launch arguments of each adapter, the programs of a
//! project, a virtual environment's debugpy and the Python chosen.

use crate::support::{borrowed, cstr, owned, tmp_dir, Suite};
use glib::ffi as gffi;
use lookin::debug::debug_launch::*;
use lookin::glib::GPtrArray;
use std::cell::Cell;
use std::ffi::{c_char, c_int, CString};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::ptr::{null, null_mut};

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

// DebugKind (debug_launch.rs)
use lookin::debug::debug_launch::DEBUG_KIND_NONE;
const DEBUG_KIND_NATIVE: c_int = 1;
use lookin::debug::debug_launch::DEBUG_KIND_PYTHON;
// DebugAdapter (debug_launch.rs)
use lookin::debug::debug_launch::DEBUG_ADAPTER_NONE;
const DEBUG_ADAPTER_LLDB: c_int = 1;
use lookin::debug::debug_launch::{DEBUG_ADAPTER_DEBUGPY, DEBUG_ADAPTER_GDB};

/// DebugLaunch (debug_launch.rs; its Rust fields are private to the crate)
#[repr(C)]
struct Launch {
    program: *const c_char,
    module: *const c_char,
    args: *const *const c_char,
    cwd: *const c_char,
    env: *const *const c_char,
    python: *const c_char,
    stop_on_entry: gffi::gboolean,
    all_code: gffi::gboolean,
}

const LAUNCH: Launch = Launch {
    program: null(),
    module: null(),
    args: null(),
    cwd: null(),
    env: null(),
    python: null(),
    stop_on_entry: 0,
    all_code: 0,
};

thread_local! {
    static INSTALLED: Cell<Option<&'static [&'static str]>> = const { Cell::new(None) };
}

fn set_installed(programs: Option<&'static [&'static str]>) {
    INSTALLED.with(|i| i.set(programs));
}

unsafe extern "C" fn fake_find(program: *const c_char) -> *mut c_char {
    // SAFETY: a C string
    let program = unsafe { borrowed(program) }.unwrap();
    if INSTALLED.with(|i| i.get()).is_some_and(|l| l.contains(&program)) {
        let p = cstr(&format!("/usr/bin/{program}"));
        // SAFETY: a C string
        return unsafe { gffi::g_strdup(p.as_ptr()) };
    }
    null_mut()
}

fn kind_of(path: Option<&str>) -> c_int {
    let p = path.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { debug_launch_kind(p.as_ref().map_or(null(), |p| p.as_ptr())) }
}

fn kind() {
    assert_eq!(kind_of(Some("/p/main.c")), DEBUG_KIND_NATIVE);
    assert_eq!(kind_of(Some("/p/src/lib.RS")), DEBUG_KIND_NATIVE);
    assert_eq!(kind_of(Some("/p/a.cpp")), DEBUG_KIND_NATIVE);
    assert_eq!(kind_of(Some("/p/x.py")), DEBUG_KIND_PYTHON);
    assert_eq!(kind_of(Some("/p/notes.md")), DEBUG_KIND_NONE);
    assert_eq!(kind_of(Some("/p.d/Makefile")), DEBUG_KIND_NONE);
    assert_eq!(kind_of(None), DEBUG_KIND_NONE);
}

/// argv[i] (NULL past its end is the caller's check)
fn nth(v: *mut *mut c_char, i: usize) -> Option<&'static str> {
    // SAFETY: v has more than i items (its NULL end included)
    unsafe { borrowed(*v.add(i)) }
}

fn strfreev(v: *mut *mut c_char) {
    // SAFETY: NULL or a vector of GLib
    unsafe { gffi::g_strfreev(v) };
}

fn adapter() {
    let mut argv: *mut *mut c_char = null_mut();
    let mut name: *mut c_char = null_mut();
    // SAFETY (the calls of the case): out locations; the outputs freed here
    unsafe {
        set_installed(Some(&["gdb", "lldb-dap", "python3"]));
        assert_eq!(debug_launch_adapter(DEBUG_KIND_NATIVE, Some(fake_find), &mut argv, &mut name), DEBUG_ADAPTER_LLDB);
        assert_eq!(nth(argv, 0), Some("/usr/bin/lldb-dap"));
        assert!(nth(argv, 1).is_none());
        assert_eq!(borrowed(name), Some("lldb-dap"));
        strfreev(argv);
        gffi::g_free(name.cast());
        assert_eq!(debug_launch_adapter(DEBUG_KIND_PYTHON, Some(fake_find), &mut argv, &mut name), DEBUG_ADAPTER_DEBUGPY);
        assert_eq!(nth(argv, 0), Some("/usr/bin/python3"));
        assert_eq!(nth(argv, 2), Some("debugpy.adapter"));
        strfreev(argv);
        gffi::g_free(name.cast());
        set_installed(Some(&["gdb", "python"]));
        assert_eq!(debug_launch_adapter(DEBUG_KIND_NATIVE, Some(fake_find), &mut argv, &mut name), DEBUG_ADAPTER_GDB);
        assert_eq!(nth(argv, 1), Some("-i"));
        assert_eq!(nth(argv, 2), Some("dap"));
        strfreev(argv);
        gffi::g_free(name.cast());
        assert_eq!(debug_launch_adapter(DEBUG_KIND_PYTHON, Some(fake_find), &mut argv, null_mut()), DEBUG_ADAPTER_DEBUGPY);
        assert_eq!(nth(argv, 0), Some("/usr/bin/python"));
        strfreev(argv);
        set_installed(Some(&["gdb", "lldb-dap-19"]));
        assert_eq!(debug_launch_adapter(DEBUG_KIND_NATIVE, Some(fake_find), &mut argv, &mut name), DEBUG_ADAPTER_LLDB);
        assert_eq!(nth(argv, 0), Some("/usr/bin/lldb-dap-19"));
        assert_eq!(borrowed(name), Some("lldb-dap-19"));
        strfreev(argv);
        gffi::g_free(name.cast());
        set_installed(None);
        assert_eq!(debug_launch_adapter(DEBUG_KIND_NATIVE, Some(fake_find), &mut argv, &mut name), DEBUG_ADAPTER_NONE);
        assert!(argv.is_null());
        assert!(name.is_null());
        assert_eq!(debug_launch_adapter(DEBUG_KIND_NONE, Some(fake_find), &mut argv, null_mut()), DEBUG_ADAPTER_NONE);
    }
}

fn args_of(adapter: c_int, l: &Launch) -> String {
    // SAFETY: a launch laid out as DebugLaunch; the text owned
    unsafe { owned(debug_launch_arguments(adapter, (l as *const Launch).cast())) }.unwrap()
}

fn arguments() {
    let args = [c"-v".as_ptr(), c"a b".as_ptr(), null()];
    let l = Launch { program: c"/p/a.out".as_ptr(), args: args.as_ptr(), cwd: c"/p".as_ptr(), ..LAUNCH };
    let s = args_of(DEBUG_ADAPTER_GDB, &l);
    assert_eq!(
        s,
        "{\"program\":\"/p/a.out\",\"args\":[\"-v\",\"a b\"],\"cwd\":\"/p\",\"stopAtBeginningOfMainSubprogram\":false}"
    );
    let l2 = Launch { program: c"/p/a.out".as_ptr(), stop_on_entry: 1, ..LAUNCH };
    let s = args_of(DEBUG_ADAPTER_LLDB, &l2);
    assert_eq!(
        s,
        "{\"name\":\"Launch\",\"type\":\"lldb-dap\",\"request\":\"launch\",\"program\":\"/p/a.out\",\"args\":[],\
         \"stopOnEntry\":true,\"disableASLR\":false,\"initCommands\":[\"settings set target.disable-aslr false\"]}"
    );
    let l3 = Launch { program: c"/p/x.py".as_ptr(), cwd: c"/p".as_ptr(), ..LAUNCH };
    let s = args_of(DEBUG_ADAPTER_DEBUGPY, &l3);
    assert!(s.contains("\"type\":\"python\""));
    assert!(s.contains("\"console\":\"internalConsole\""));
    assert!(s.contains("\"stopOnEntry\":false"));
    assert!(s.contains("\"justMyCode\":true"));
    assert!(!s.contains("\"env\""));
    assert!(!s.contains("\"python\":"));
    // The environment: an object, a list for lldb-dap
    let env = [c"A=1".as_ptr(), c"B=x=y".as_ptr(), null()];
    let l4 = Launch { program: c"/p/a.out".as_ptr(), env: env.as_ptr(), ..LAUNCH };
    let s = args_of(DEBUG_ADAPTER_GDB, &l4);
    assert!(s.contains(",\"env\":{\"A\":\"1\",\"B\":\"x=y\"}"));
    let s = args_of(DEBUG_ADAPTER_LLDB, &l4);
    assert!(s.contains(",\"env\":[\"A=1\",\"B=x=y\"]"));
    // A module run by another Python, the libraries stepped into
    let l5 = Launch {
        program: c"/p/x.py".as_ptr(),
        module: c"pkg.cli".as_ptr(),
        python: c"/p/.venv/bin/python".as_ptr(),
        all_code: 1,
        ..LAUNCH
    };
    let s = args_of(DEBUG_ADAPTER_DEBUGPY, &l5);
    assert!(s.contains("\"module\":\"pkg.cli\""));
    assert!(!s.contains("\"program\""));
    assert!(s.contains("\"python\":\"/p/.venv/bin/python\""));
    assert!(s.contains("\"justMyCode\":false"));
    // module is debugpy's only
    let s = args_of(DEBUG_ADAPTER_GDB, &l5);
    assert!(s.contains("\"program\":\"/p/x.py\""));
    assert!(!s.contains("\"module\""));
    assert!(!s.contains("\"python\""));
}

fn put(path: &Path, data: &[u8], mode: u32, mtime: i64) {
    assert!(std::fs::create_dir_all(path.parent().unwrap()).is_ok());
    assert!(std::fs::write(path, data).is_ok());
    assert!(std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).is_ok());
    let p = CString::new(path.to_str().unwrap()).unwrap();
    let t = libc::utimbuf { actime: mtime as libc::time_t, modtime: mtime as libc::time_t };
    // SAFETY: a C string, a time buffer
    assert_eq!(unsafe { libc::utime(p.as_ptr(), &t) }, 0);
}

/// The strings of a GPtrArray of C strings
fn strings(list: *mut GPtrArray) -> Vec<String> {
    // SAFETY: an array of C strings
    unsafe { (0..(*list).len as usize).map(|i| borrowed(*(*list).pdata.add(i) as *const c_char).unwrap().to_owned()).collect() }
}

fn programs_of(root: Option<&Path>, max: u32) -> Vec<String> {
    let r = root.map(|r| cstr(r.to_str().unwrap()));
    // SAFETY: NULL or a C string; the list released here
    unsafe {
        let list = debug_launch_programs(r.as_ref().map_or(null(), |r| r.as_ptr()), max);
        let out = strings(list);
        gffi::g_ptr_array_unref(list.cast());
        out
    }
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

fn has_debugpy(venv: Option<&Path>) -> bool {
    let v = venv.map(|v| cstr(v.to_str().unwrap()));
    // SAFETY: NULL or a C string
    unsafe { debug_launch_venv_has_debugpy(v.as_ref().map_or(null(), |v| v.as_ptr())) != 0 }
}

fn venv() {
    let venv = tmp_dir("debug_venv_XXXXXX");
    assert!(!has_debugpy(Some(&venv)));
    let pkg = venv.join("lib").join("python3.13").join("site-packages").join("debugpy");
    assert!(std::fs::create_dir_all(&pkg).is_ok());
    assert!(has_debugpy(Some(&venv)));
    assert!(!has_debugpy(None));
    // SAFETY: a C string; the vector freed here
    unsafe {
        let argv = debug_launch_debugpy_argv(c"/v/bin/python".as_ptr());
        assert_eq!(nth(argv, 0), Some("/v/bin/python"));
        assert_eq!(nth(argv, 2), Some("debugpy.adapter"));
        assert!(nth(argv, 3).is_none());
        strfreev(argv);
    }
    let mut cur = pkg.clone();
    for _ in 0..4 {
        let _ = std::fs::remove_dir(&cur);
        cur = cur.parent().unwrap().to_path_buf();
    }
    let _ = std::fs::remove_dir(&venv);
}

fn python_of(chosen: Option<&str>, root: &Path, src: &Path, choices: Option<&Path>) -> Option<String> {
    let c = chosen.map(cstr);
    let r = cstr(root.to_str().unwrap());
    let s = cstr(src.to_str().unwrap());
    let ch = choices.map(|c| cstr(c.to_str().unwrap()));
    // SAFETY: C strings or NULL; the path owned
    unsafe {
        owned(debug_launch_python(
            c.as_ref().map_or(null(), |c| c.as_ptr()),
            r.as_ptr(),
            s.as_ptr(),
            ch.as_ref().map_or(null(), |c| c.as_ptr()),
            Some(fake_find),
        ))
    }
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
    let mut argv: *mut *mut c_char = null_mut();
    let mut name: *mut c_char = null_mut();
    let mut debuggee: *mut c_char = null_mut();
    let p = cstr(python_s);
    // SAFETY (the calls below): C strings, out locations; the outputs freed
    unsafe {
        assert_eq!(debug_launch_python_adapter(p.as_ptr(), Some(fake_find), &mut argv, &mut name, &mut debuggee), DEBUG_ADAPTER_DEBUGPY);
        assert_eq!(nth(argv, 0), Some("/usr/bin/python3"));
        assert_eq!(borrowed(debuggee), Some(python_s));
        strfreev(argv);
        gffi::g_free(name.cast());
        gffi::g_free(debuggee.cast());
        let pkg = venv.join("lib").join("python3.13").join("site-packages").join("debugpy");
        assert!(std::fs::create_dir_all(&pkg).is_ok());
        assert_eq!(debug_launch_python_adapter(p.as_ptr(), Some(fake_find), &mut argv, null_mut(), &mut debuggee), DEBUG_ADAPTER_DEBUGPY);
        assert_eq!(nth(argv, 0), Some(python_s));
        assert!(debuggee.is_null());
        strfreev(argv);
        // A Python out of a virtual environment runs both
        assert_eq!(
            debug_launch_python_adapter(c"/opt/py/bin/python".as_ptr(), Some(fake_find), &mut argv, null_mut(), &mut debuggee),
            DEBUG_ADAPTER_DEBUGPY
        );
        assert_eq!(nth(argv, 0), Some("/opt/py/bin/python"));
        assert!(debuggee.is_null());
        strfreev(argv);
        set_installed(Some(&[]));
        assert_eq!(debug_launch_python_adapter(null(), Some(fake_find), &mut argv, null_mut(), &mut debuggee), DEBUG_ADAPTER_NONE);
        assert!(debuggee.is_null());
    }
    set_installed(None);
    let _ = std::fs::remove_dir_all(&root);
}
