//! What to start to debug a file (src/debug/debug_launch.h)

use crate::debug::debug_config::debug_config_path;
use crate::glib::{self, cstr, cstring, strdup, strv, Gboolean, GPtrArray};
use crate::jupyter::ipynb_python::{ipynb_python_chosen, ipynb_python_find_venv, ipynb_python_venv_of, ipynb_python_venv_python};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;
use crate::code::lsp_protocol::lsp_json_append_string;

/// DebugKind
pub const DEBUG_KIND_NONE: c_int = 0;
pub const DEBUG_KIND_PYTHON: c_int = 2;

/// DebugAdapter
pub const DEBUG_ADAPTER_NONE: c_int = 0;
pub const DEBUG_ADAPTER_GDB: c_int = 2;
pub const DEBUG_ADAPTER_DEBUGPY: c_int = 3;

// DebugKind
const KIND_NONE: c_int = 0;
const KIND_NATIVE: c_int = 1;
const KIND_PYTHON: c_int = 2;
// DebugAdapter
const ADAPTER_NONE: c_int = 0;
const ADAPTER_LLDB: c_int = 1;
const ADAPTER_GDB: c_int = 2;
const ADAPTER_DEBUGPY: c_int = 3;
// GFileTest
const FILE_TEST_IS_REGULAR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_REGULAR as c_int;
const FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;

const NATIVE_EXTS: [&[u8]; 24] = [
    b"c", b"h", b"cc", b"cpp", b"cxx", b"c++", b"hpp", b"hh", b"hxx", b"m", b"mm", b"rs", b"zig", b"go", b"f", b"f90", b"f95",
    b"f03", b"d", b"nim", b"odin", b"swift", b"s", b"asm",
];

/// DebugFindFunc: a program's path in PATH (g_malloc'd), or NULL
pub type DebugFindFunc = Option<unsafe extern "C" fn(program: *const c_char) -> *mut c_char>;

/// DebugLaunch
#[repr(C)]
pub struct DebugLaunch {
    pub(crate) program: *const c_char,
    pub(crate) module: *const c_char,
    pub(crate) args: *const *const c_char,
    pub(crate) cwd: *const c_char,
    pub(crate) env: *const *const c_char,
    pub(crate) python: *const c_char,
    pub(crate) stop_on_entry: Gboolean,
    pub(crate) all_code: Gboolean,
}

extern "C" {
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_file_test(filename: *const c_char, test: c_int) -> Gboolean;
    fn g_dir_open(path: *const c_char, flags: u32, error: *mut *mut c_void) -> *mut c_void;
    fn g_dir_read_name(dir: *mut c_void) -> *const c_char;
    fn g_dir_close(dir: *mut c_void);
}

/// g_build_filename() of the parts
fn build(parts: &[&[u8]]) -> Vec<u8> {
    let c: Vec<_> = parts.iter().map(|p| cstring(p)).collect();
    // SAFETY: C strings, NULL-ended; GLib returns a new string
    unsafe {
        let p = match c.len() {
            2 => g_build_filename(c[0].as_ptr(), c[1].as_ptr(), std::ptr::null::<c_char>()),
            3 => g_build_filename(c[0].as_ptr(), c[1].as_ptr(), c[2].as_ptr(), std::ptr::null::<c_char>()),
            4 => g_build_filename(c[0].as_ptr(), c[1].as_ptr(), c[2].as_ptr(), c[3].as_ptr(), std::ptr::null::<c_char>()),
            _ => unreachable!("build() takes 2 to 4 parts"),
        };
        glib::take(p).unwrap_or_default()
    }
}

fn file_test(path: &[u8], test: c_int) -> bool {
    let p = cstring(path);
    // SAFETY: a C string
    unsafe { g_file_test(p.as_ptr(), test) != 0 }
}

/// The names of a folder (g_dir_open(): not . and ..), empty when it
/// cannot be read
fn dir_names(dir: &[u8]) -> Vec<Vec<u8>> {
    let mut names = Vec::new();
    let d = cstring(dir);
    // SAFETY: a C string; GDir hands its own strings, copied here
    unsafe {
        let gd = g_dir_open(d.as_ptr(), 0, null_mut());
        if gd.is_null() {
            return names;
        }
        loop {
            let n = g_dir_read_name(gd);
            let Some(n) = cstr(n) else { break };
            names.push(n.to_vec());
        }
        g_dir_close(gd);
    }
    names
}

/// The program find gives for name, None when not found
fn find_program(find: DebugFindFunc, name: &[u8]) -> Option<Vec<u8>> {
    let f = find?;
    let n = cstring(name);
    // SAFETY: find returns a g_malloc'd string or NULL
    unsafe { glib::take(f(n.as_ptr())) }
}

/// # Safety
/// `path` is NULL or a C string.
pub unsafe extern "C" fn debug_launch_kind(path: *const c_char) -> c_int {
    let Some(path) = cstr(path) else { return KIND_NONE };
    let Some(dot) = path.iter().rposition(|&c| c == b'.') else { return KIND_NONE };
    if path.iter().rposition(|&c| c == b'/').is_some_and(|slash| dot < slash) {
        return KIND_NONE;
    }
    let ext = path[dot + 1..].to_ascii_lowercase();
    if ext == b"py" || ext == b"pyw" {
        KIND_PYTHON
    } else if NATIVE_EXTS.contains(&ext.as_slice()) {
        KIND_NATIVE
    } else {
        KIND_NONE
    }
}

/// Sets *argv and *name (may be NULL), returns adapter
unsafe fn found(argv: *mut *mut *mut c_char, name: *mut *mut c_char, args: &[&[u8]], label: &[u8], adapter: c_int) -> c_int {
    *argv = strv(args);
    if !name.is_null() {
        *name = strdup(label);
    }
    adapter
}

/// # Safety
/// `argv` is a string vector location; `name` NULL or a string location.
pub unsafe extern "C" fn debug_launch_adapter(kind: c_int, find: DebugFindFunc, argv: *mut *mut *mut c_char, name: *mut *mut c_char) -> c_int {
    *argv = null_mut();
    if !name.is_null() {
        *name = null_mut();
    }
    if kind == KIND_PYTHON {
        for python in [b"python3".as_slice(), b"python"] {
            if let Some(py) = find_program(find, python) {
                return found(argv, name, &[&py, b"-m", b"debugpy.adapter"], b"debugpy", ADAPTER_DEBUGPY);
            }
        }
        return ADAPTER_NONE;
    }
    if kind != KIND_NATIVE {
        return ADAPTER_NONE;
    }
    const LLDBS: [&[u8]; 2] = [b"lldb-dap", b"lldb-vscode"];
    for lldb in LLDBS {
        if let Some(p) = find_program(find, lldb) {
            return found(argv, name, &[&p], lldb, ADAPTER_LLDB);
        }
    }
    // Debian and Ubuntu name it after its LLVM version only
    for v in (14..=30).rev() {
        for lldb in LLDBS {
            let versioned = [lldb, format!("-{v}").as_bytes()].concat();
            if let Some(p) = find_program(find, &versioned) {
                return found(argv, name, &[&p], &versioned, ADAPTER_LLDB);
            }
        }
    }
    match find_program(find, b"gdb") {
        Some(gdb) => found(argv, name, &[&gdb, b"-i", b"dap", b"-q"], b"gdb", ADAPTER_GDB),
        None => ADAPTER_NONE,
    }
}

/// # Safety
/// `python` is NULL or a C string.
pub unsafe extern "C" fn debug_launch_debugpy_argv(python: *const c_char) -> *mut *mut c_char {
    // g_strdupv() of { python, ... }: empty when python is NULL
    match cstr(python) {
        Some(py) => strv(&[py, b"-m", b"debugpy.adapter"]),
        None => strv(&[]),
    }
}

fn venv_has_debugpy(venv: &[u8]) -> bool {
    if file_test(&build(&[venv, b"Lib", b"site-packages", b"debugpy"]), FILE_TEST_IS_DIR) {
        return true;
    }
    let lib = build(&[venv, b"lib"]);
    dir_names(&lib)
        .iter()
        .filter(|n| n.starts_with(b"python"))
        .any(|n| file_test(&build(&[&lib, n, b"site-packages", b"debugpy"]), FILE_TEST_IS_DIR))
}

/// # Safety
/// `venv` is NULL or a C string.
pub unsafe extern "C" fn debug_launch_venv_has_debugpy(venv: *const c_char) -> Gboolean {
    cstr(venv).is_some_and(venv_has_debugpy) as Gboolean
}

/// s as a JSON string (lsp_json_append_string())
fn json_string(s: &[u8]) -> Vec<u8> {
    let c = cstring(s);
    // SAFETY: a new GString, a C string
    unsafe {
        let g = glib::g_string_new(c"".as_ptr());
        lsp_json_append_string(g, c.as_ptr());
        glib::take(glib::g_string_free(g, 0)).unwrap_or_default()
    }
}

/// The strings of a NULL-ended C array (none for NULL)
unsafe fn strings<'a>(list: *const *const c_char) -> Vec<&'a [u8]> {
    let mut out = Vec::new();
    if list.is_null() {
        return out;
    }
    let mut i = 0;
    while let Some(s) = cstr(*list.add(i)) {
        out.push(s);
        i += 1;
    }
    out
}

fn append_strings(s: &mut Vec<u8>, list: &[&[u8]]) {
    s.push(b'[');
    for (i, item) in list.iter().enumerate() {
        if i > 0 {
            s.push(b',');
        }
        s.extend(json_string(item));
    }
    s.push(b']');
}

fn append_env(s: &mut Vec<u8>, adapter: c_int, env: &[&[u8]]) {
    if env.is_empty() {
        return;
    }
    s.extend_from_slice(b",\"env\":");
    if adapter == ADAPTER_LLDB {
        // lldb-dap 19: a list of NAME=value
        append_strings(s, env);
        return;
    }
    s.push(b'{');
    let mut first = true;
    for e in env {
        let Some(eq) = e.iter().position(|&c| c == b'=') else { continue };
        if !first {
            s.push(b',');
        }
        first = false;
        s.extend(json_string(&e[..eq]));
        s.push(b':');
        s.extend(json_string(&e[eq + 1..]));
    }
    s.push(b'}');
}

/// # Safety
/// `launch` is NULL or a DebugLaunch whose strings are NULL or C strings.
pub unsafe extern "C" fn debug_launch_arguments(adapter: c_int, launch: *const DebugLaunch) -> *mut c_char {
    let Some(l) = launch.as_ref() else { return strdup(b"{}") };
    let mut s = b"{".to_vec();
    match adapter {
        ADAPTER_LLDB => s.extend_from_slice(b"\"name\":\"Launch\",\"type\":\"lldb-dap\",\"request\":\"launch\","),
        ADAPTER_DEBUGPY => s.extend_from_slice(b"\"name\":\"Launch\",\"type\":\"python\",\"request\":\"launch\","),
        _ => {}
    }
    match cstr(l.module) {
        Some(module) if adapter == ADAPTER_DEBUGPY && !module.is_empty() => {
            s.extend_from_slice(b"\"module\":");
            s.extend(json_string(module));
        }
        _ => {
            s.extend_from_slice(b"\"program\":");
            s.extend(json_string(cstr(l.program).unwrap_or_default()));
        }
    }
    s.extend_from_slice(b",\"args\":");
    append_strings(&mut s, &strings(l.args));
    if let Some(cwd) = cstr(l.cwd) {
        s.extend_from_slice(b",\"cwd\":");
        s.extend(json_string(cwd));
    }
    append_env(&mut s, adapter, &strings(l.env));
    if let (ADAPTER_DEBUGPY, Some(python)) = (adapter, cstr(l.python)) {
        s.extend_from_slice(b",\"python\":");
        s.extend(json_string(python));
    }
    let stop = if l.stop_on_entry != 0 { "true" } else { "false" };
    let tail = match adapter {
        ADAPTER_GDB => format!(",\"stopAtBeginningOfMainSubprogram\":{stop}"),
        ADAPTER_DEBUGPY => format!(
            ",\"stopOnEntry\":{stop},\"console\":\"internalConsole\",\"justMyCode\":{},\"redirectOutput\":true",
            if l.all_code != 0 { "false" } else { "true" }
        ),
        // ASLR kept: turning it off (personality()) is refused in containers;
        // lldb-dap 19 ignores disableASLR, the setting does it
        ADAPTER_LLDB => format!(
            ",\"stopOnEntry\":{stop},\"disableASLR\":false,\"initCommands\":[\"settings set target.disable-aslr false\"]"
        ),
        _ => format!(",\"stopOnEntry\":{stop}"),
    };
    s.extend_from_slice(tail.as_bytes());
    s.push(b'}');
    strdup(&s)
}

/// A configured Python made a program's path: a virtual environment's folder
/// gives its Python, a bare name is looked for in PATH
unsafe fn configured_python(chosen: &[u8], root: *const c_char, find: DebugFindFunc) -> Option<Vec<u8>> {
    let text = glib::strip(chosen);
    if text.is_empty() {
        return None;
    }
    let mut python = None;
    if !text.contains(&b'/') && !text.contains(&b'\\') && text[0] != b'~' {
        python = find_program(find, text);
    }
    if python.is_none() {
        let t = cstring(text);
        python = glib::take(debug_config_path(root, t.as_ptr()));
    }
    let python = python?;
    if file_test(&build(&[&python, b"pyvenv.cfg"]), FILE_TEST_IS_REGULAR) {
        let p = cstring(&python);
        return glib::take(ipynb_python_venv_python(p.as_ptr()));
    }
    Some(python)
}

/// # Safety
/// `chosen`, `root`, `dir` and `choices` are NULL or C strings.
pub unsafe extern "C" fn debug_launch_python(chosen: *const c_char, root: *const c_char, dir: *const c_char, choices: *const c_char, find: DebugFindFunc) -> *mut c_char {
    if let Some(chosen) = cstr(chosen).filter(|c| !c.is_empty()) {
        if let Some(python) = configured_python(chosen, root, find) {
            return strdup(&python);
        }
    }
    let python = if !choices.is_null() && !dir.is_null() { glib::take(ipynb_python_chosen(choices, dir)) } else { None };
    if let Some(python) = python.filter(|p| !p.is_empty()) {
        return configured_python(&python, std::ptr::null(), find).map_or(null_mut(), |p| strdup(&p));
    }
    let venv = if dir.is_null() { None } else { glib::take(ipynb_python_find_venv(dir)) };
    match venv {
        Some(v) => {
            let v = cstring(&v);
            ipynb_python_venv_python(v.as_ptr())
        }
        None => null_mut(),
    }
}

/// # Safety
/// `python` is NULL or a C string; `argv` a string vector location; `name`
/// NULL or a string location; `debuggee` a string location.
pub unsafe extern "C" fn debug_launch_python_adapter(python: *const c_char, find: DebugFindFunc, argv: *mut *mut *mut c_char, name: *mut *mut c_char, debuggee: *mut *mut c_char) -> c_int {
    *debuggee = null_mut();
    let venv = if python.is_null() { None } else { glib::take(ipynb_python_venv_of(python)) };
    let own = !python.is_null() && venv.as_deref().map_or(true, venv_has_debugpy);
    if !own {
        let a = debug_launch_adapter(KIND_PYTHON, find, argv, name);
        if a != ADAPTER_NONE && !python.is_null() {
            *debuggee = glib::g_strdup(python);
        }
        return a;
    }
    *argv = debug_launch_debugpy_argv(python);
    if !name.is_null() {
        *name = strdup(b"debugpy");
    }
    ADAPTER_DEBUGPY
}

/// Whether path starts like a program (ELF, Mach-O, PE)
fn is_binary_program(path: &std::path::Path) -> bool {
    use std::io::Read;
    let Ok(f) = std::fs::File::open(path) else { return false };
    let mut m = Vec::with_capacity(4);
    if f.take(4).read_to_end(&mut m).is_err() || m.len() < 2 {
        return false;
    }
    match m[..] {
        [0x7f, b'E', b'L', b'F'] | [0xcf | 0xce, 0xfa, 0xed, 0xfe] => true,
        _ => m[0] == b'M' && m[1] == b'Z',
    }
}

/// g_stat(): a regular file with an execute bit, and its modification time
/// in seconds
fn executable_mtime(path: &std::path::Path) -> Option<i64> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        (meta.permissions().mode() & 0o111 != 0).then(|| meta.mtime())
    }
    #[cfg(not(unix))]
    {
        // GLib's stat on Windows: the execute bits from the extension
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase());
        if !matches!(ext.as_deref(), Some("exe" | "com" | "bat" | "cmd")) {
            return None;
        }
        let t = meta.modified().ok()?;
        Some(match t.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d.as_secs() as i64,
            Err(e) => -(e.duration().as_secs_f64().ceil() as i64),
        })
    }
}

/// # Safety
/// `root` is NULL or a C string.
pub unsafe extern "C" fn debug_launch_programs(root: *const c_char, max: u32) -> *mut GPtrArray {
    let mut found: Vec<(Vec<u8>, i64)> = Vec::new();
    if let Some(root) = cstr(root) {
        const DIRS: [&[u8]; 8] = [b"", b"build", b"target/debug", b"bin", b"out", b"zig-out/bin", b"Debug", b"cmake-build-debug"];
        for d in DIRS {
            let dir = if d.is_empty() { root.to_vec() } else { build(&[root, d]) };
            for name in dir_names(&dir) {
                if name.first() == Some(&b'.') || name.ends_with(b".so") {
                    continue;
                }
                let full = build(&[&dir, &name]);
                let path = glib::path_from_bytes(&full);
                if let Some(mtime) = executable_mtime(&path).filter(|_| is_binary_program(&path)) {
                    found.push((full, mtime));
                }
            }
        }
    }
    // Newest first, then by path
    found.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    if max > 0 {
        found.truncate(max as usize);
    }
    glib::ptr_array_from(&found.iter().map(|(p, _)| strdup(p)).collect::<Vec<_>>(), glib::g_free)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        unsafe {
            assert_eq!(debug_launch_kind(c"a/b.C".as_ptr()), KIND_NATIVE);
            assert_eq!(debug_launch_kind(c"x.PYW".as_ptr()), KIND_PYTHON);
            assert_eq!(debug_launch_kind(c"a.d/b".as_ptr()), KIND_NONE);
            assert_eq!(debug_launch_kind(c"noext".as_ptr()), KIND_NONE);
            assert_eq!(debug_launch_kind(std::ptr::null()), KIND_NONE);
        }
    }
}
