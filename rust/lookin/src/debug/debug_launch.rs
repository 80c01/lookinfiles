//! What to start to debug a file (debug/debug_launch.rs)
#![forbid(unsafe_code)]

use crate::code::lsp_protocol::json_string as append_json_string;
use crate::debug::debug_config::debug_config_path;
use crate::glib::{path_bytes, path_from_bytes};
use crate::jupyter::ipynb_python;

/// What can debug a program
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DebugKind {
    None,
    Native,
    Python,
}

/// The adapter that debugs a program
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DebugAdapter {
    #[default]
    None,
    Lldb,
    Gdb,
    Debugpy,
}

const NATIVE_EXTS: [&[u8]; 24] = [
    b"c", b"h", b"cc", b"cpp", b"cxx", b"c++", b"hpp", b"hh", b"hxx", b"m", b"mm", b"rs", b"zig", b"go", b"f", b"f90",
    b"f95", b"f03", b"d", b"nim", b"odin", b"swift", b"s", b"asm",
];

/// DebugFindFunc: a program's path in PATH, or None
pub type DebugFindFunc<'a> = &'a dyn Fn(&[u8]) -> Option<Vec<u8>>;

/// The program of the PATH (g_find_program_in_path())
pub fn debug_find_in_path(name: &[u8]) -> Option<Vec<u8>> {
    let name = String::from_utf8_lossy(name);
    gtk4::glib::find_program_in_path(name.as_ref()).map(|p| path_bytes(&p).into_owned())
}

/// The adapter found: its kind, command and name
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DebugAdapterFound {
    pub adapter: DebugAdapter,
    pub argv: Vec<Vec<u8>>,
    pub name: String,
    /// The Python that runs the program when another one runs the adapter
    pub debuggee: Option<Vec<u8>>,
}

/// A program to launch and how
#[derive(Clone, Copy, Debug, Default)]
pub struct DebugLaunch<'a> {
    pub program: &'a [u8],
    pub module: Option<&'a str>,
    pub args: &'a [Vec<u8>],
    pub cwd: Option<&'a [u8]>,
    pub env: &'a [Vec<u8>],
    pub python: Option<&'a [u8]>,
    pub stop_on_entry: bool,
    pub all_code: bool,
}

/// g_build_filename() of the parts
fn build(parts: &[&[u8]]) -> Vec<u8> {
    let mut p = path_from_bytes(parts[0]);
    for part in &parts[1..] {
        p.push(path_from_bytes(part));
    }
    path_bytes(&p).into_owned()
}

fn is_file(path: &[u8]) -> bool {
    path_from_bytes(path).is_file()
}

fn is_dir(path: &[u8]) -> bool {
    path_from_bytes(path).is_dir()
}

/// The names of a folder (not . and ..), empty when it cannot be read
fn dir_names(dir: &[u8]) -> Vec<Vec<u8>> {
    let Ok(entries) = std::fs::read_dir(path_from_bytes(dir)) else { return Vec::new() };
    entries.flatten().map(|e| path_bytes(std::path::Path::new(&e.file_name())).into_owned()).collect()
}

pub fn debug_launch_kind(path: &[u8]) -> DebugKind {
    let Some(dot) = path.iter().rposition(|&c| c == b'.') else { return DebugKind::None };
    if path.iter().rposition(|&c| c == b'/').is_some_and(|slash| dot < slash) {
        return DebugKind::None;
    }
    let ext = path[dot + 1..].to_ascii_lowercase();
    if ext == b"py" || ext == b"pyw" {
        DebugKind::Python
    } else if NATIVE_EXTS.contains(&ext.as_slice()) {
        DebugKind::Native
    } else {
        DebugKind::None
    }
}

fn found(args: &[&[u8]], label: &[u8], adapter: DebugAdapter) -> DebugAdapterFound {
    DebugAdapterFound {
        adapter,
        argv: args.iter().map(|a| a.to_vec()).collect(),
        name: String::from_utf8_lossy(label).into_owned(),
        debuggee: None,
    }
}

impl DebugKind {
    /// The adapter of a kind of file (DebugAdapter::None when none is found)
    pub fn adapter(self, find: DebugFindFunc) -> DebugAdapterFound {
        if self == DebugKind::Python {
            for python in [b"python3".as_slice(), b"python"] {
                if let Some(py) = find(python) {
                    return found(&[&py, b"-m", b"debugpy.adapter"], b"debugpy", DebugAdapter::Debugpy);
                }
            }
            return DebugAdapterFound::default();
        }
        if self != DebugKind::Native {
            return DebugAdapterFound::default();
        }
        const LLDBS: [&[u8]; 2] = [b"lldb-dap", b"lldb-vscode"];
        for lldb in LLDBS {
            if let Some(p) = find(lldb) {
                return found(&[&p], lldb, DebugAdapter::Lldb);
            }
        }
        // Debian and Ubuntu name it after its LLVM version only
        for v in (14..=30).rev() {
            for lldb in LLDBS {
                let versioned = [lldb, format!("-{v}").as_bytes()].concat();
                if let Some(p) = find(&versioned) {
                    return found(&[&p], &versioned, DebugAdapter::Lldb);
                }
            }
        }
        match find(b"gdb") {
            Some(gdb) => found(&[&gdb, b"-i", b"dap", b"-q"], b"gdb", DebugAdapter::Gdb),
            None => DebugAdapterFound::default(),
        }
    }
}

/// The command of debugpy run by python
pub fn debug_launch_debugpy_argv(python: &[u8]) -> Vec<Vec<u8>> {
    vec![python.to_vec(), b"-m".to_vec(), b"debugpy.adapter".to_vec()]
}

/// Whether a virtual environment has debugpy
pub fn debug_launch_venv_has_debugpy(venv: &[u8]) -> bool {
    if is_dir(&build(&[venv, b"Lib", b"site-packages", b"debugpy"])) {
        return true;
    }
    let lib = build(&[venv, b"lib"]);
    dir_names(&lib)
        .iter()
        .filter(|n| n.starts_with(b"python"))
        .any(|n| is_dir(&build(&[&lib, n, b"site-packages", b"debugpy"])))
}

/// s as a JSON string
fn json_string(s: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    append_json_string(&mut v, crate::glib::until_nul(s));
    v
}

fn append_strings<S: AsRef<[u8]>>(s: &mut Vec<u8>, list: &[S]) {
    s.push(b'[');
    for (i, item) in list.iter().enumerate() {
        if i > 0 {
            s.push(b',');
        }
        s.extend(json_string(item.as_ref()));
    }
    s.push(b']');
}

fn append_env(s: &mut Vec<u8>, adapter: DebugAdapter, env: &[Vec<u8>]) {
    if env.is_empty() {
        return;
    }
    s.extend_from_slice(b",\"env\":");
    if adapter == DebugAdapter::Lldb {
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

impl DebugAdapter {
    /// The arguments of the launch request of an adapter
    pub fn arguments(self, l: &DebugLaunch) -> Vec<u8> {
        let mut s = b"{".to_vec();
        match self {
            DebugAdapter::Lldb => {
                s.extend_from_slice(b"\"name\":\"Launch\",\"type\":\"lldb-dap\",\"request\":\"launch\",")
            }
            DebugAdapter::Debugpy => {
                s.extend_from_slice(b"\"name\":\"Launch\",\"type\":\"python\",\"request\":\"launch\",")
            }
            _ => {}
        }
        match l.module {
            Some(module) if self == DebugAdapter::Debugpy && !module.is_empty() => {
                s.extend_from_slice(b"\"module\":");
                s.extend(json_string(module.as_bytes()));
            }
            _ => {
                s.extend_from_slice(b"\"program\":");
                s.extend(json_string(l.program));
            }
        }
        s.extend_from_slice(b",\"args\":");
        append_strings(&mut s, l.args);
        if let Some(cwd) = l.cwd {
            s.extend_from_slice(b",\"cwd\":");
            s.extend(json_string(cwd));
        }
        append_env(&mut s, self, l.env);
        if let (DebugAdapter::Debugpy, Some(python)) = (self, l.python) {
            s.extend_from_slice(b",\"python\":");
            s.extend(json_string(python));
        }
        let stop = if l.stop_on_entry { "true" } else { "false" };
        let tail = match self {
        DebugAdapter::Gdb => format!(",\"stopAtBeginningOfMainSubprogram\":{stop}"),
        DebugAdapter::Debugpy => format!(
            ",\"stopOnEntry\":{stop},\"console\":\"internalConsole\",\"justMyCode\":{},\"redirectOutput\":true",
            if l.all_code { "false" } else { "true" }
        ),
        // ASLR kept: turning it off (personality()) is refused in containers;
        // lldb-dap 19 ignores disableASLR, the setting does it
        DebugAdapter::Lldb => format!(
            ",\"stopOnEntry\":{stop},\"disableASLR\":false,\"initCommands\":[\"settings set target.disable-aslr false\"]"
        ),
        _ => format!(",\"stopOnEntry\":{stop}"),
    };
        s.extend_from_slice(tail.as_bytes());
        s.push(b'}');
        s
    }
}

/// A configured Python made a program's path: a virtual environment's folder
/// gives its Python, a bare name is looked for in PATH
fn configured_python(chosen: &[u8], root: Option<&[u8]>, find: DebugFindFunc) -> Option<Vec<u8>> {
    let text = crate::glib::strip(chosen);
    if text.is_empty() {
        return None;
    }
    let mut python = None;
    if !text.contains(&b'/') && !text.contains(&b'\\') && text[0] != b'~' {
        python = find(text);
    }
    if python.is_none() {
        python = debug_config_path(root, &String::from_utf8_lossy(text));
    }
    let python = python?;
    if is_file(&build(&[&python, b"pyvenv.cfg"])) {
        return Some(ipynb_python::venv_python(&python));
    }
    Some(python)
}

/// The Python that runs a Python program: the one chosen, else the one of
/// the notebooks of dir (choices: jupyter.ini), else dir's virtual
/// environment
pub fn debug_launch_python(
    chosen: Option<&[u8]>,
    root: Option<&[u8]>,
    dir: Option<&[u8]>,
    choices: Option<&[u8]>,
    find: DebugFindFunc,
) -> Option<Vec<u8>> {
    if let Some(chosen) = chosen.filter(|c| !c.is_empty()) {
        if let Some(python) = configured_python(chosen, root, find) {
            return Some(python);
        }
    }
    let python = match (choices, dir) {
        (Some(choices), Some(dir)) => ipynb_python::chosen(choices, dir),
        _ => None,
    };
    if let Some(python) = python.filter(|p| !p.is_empty()) {
        return configured_python(&python, None, find);
    }
    dir.and_then(ipynb_python::find_venv).map(|v| ipynb_python::venv_python(&v))
}

/// The adapter of a Python program run by python: its own debugpy, else the
/// one of another Python, which then runs python as the debuggee
pub fn debug_launch_python_adapter(python: Option<&[u8]>, find: DebugFindFunc) -> DebugAdapterFound {
    let venv = python.and_then(ipynb_python::venv_of);
    let own = python.is_some() && venv.as_deref().is_none_or(debug_launch_venv_has_debugpy);
    match python.filter(|_| own) {
        Some(python) => DebugAdapterFound {
            adapter: DebugAdapter::Debugpy,
            argv: debug_launch_debugpy_argv(python),
            name: "debugpy".into(),
            debuggee: None,
        },
        None => {
            let mut a = DebugKind::Python.adapter(find);
            if a.adapter != DebugAdapter::None {
                a.debuggee = python.map(<[u8]>::to_vec);
            }
            a
        }
    }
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

/// The programs of a project: its newest executables first (max 0: all)
pub fn debug_launch_programs(root: Option<&[u8]>, max: u32) -> Vec<Vec<u8>> {
    let mut found: Vec<(Vec<u8>, i64)> = Vec::new();
    if let Some(root) = root {
        const DIRS: [&[u8]; 8] =
            [b"", b"build", b"target/debug", b"bin", b"out", b"zig-out/bin", b"Debug", b"cmake-build-debug"];
        for d in DIRS {
            let dir = if d.is_empty() { root.to_vec() } else { build(&[root, d]) };
            for name in dir_names(&dir) {
                if name.first() == Some(&b'.') || name.ends_with(b".so") {
                    continue;
                }
                let full = build(&[&dir, &name]);
                let path = path_from_bytes(&full);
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
    found.into_iter().map(|(p, _)| p).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        assert_eq!(debug_launch_kind(b"a/b.C"), DebugKind::Native);
        assert_eq!(debug_launch_kind(b"x.PYW"), DebugKind::Python);
        assert_eq!(debug_launch_kind(b"a.d/b"), DebugKind::None);
        assert_eq!(debug_launch_kind(b"noext"), DebugKind::None);
    }
}
