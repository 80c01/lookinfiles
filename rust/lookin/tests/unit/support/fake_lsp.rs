//! For the suites of the modules that ask the language servers
//! (code_intel): a fake server, tests/fixtures/fake_lsp_script.py, run as
//! the server of chosen languages through lsp.ini in a configuration folder
//! of the suite's own (every other language has none). The suite says what
//! the server can do (caps()), answers some methods at once (auto()), finds
//! the requests the server got (wait()) and answers them when it likes
//! (reply()). Waits spin the main context, at most 10 s. (The old
//! tests/fake_lsp.h)
//!
//! init() goes first in the suite's init, before anything reads the
//! configuration folder, cleanup() in its fini; code_intel_shutdown() ends a
//! case's servers.

use super::{cstr, iterate, setenv, tmp_dir};
use lookin::code::code_intel::code_intel_provides;
use lookin::code::code_intel::IntelState;
use lookin::core::app_types::App;
use lookin::core::app_types::Tab;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

struct State {
    /// the server's folder (caps.json, auto.json, log, ctl/)
    dir: PathBuf,
    /// XDG_CONFIG_HOME
    config: PathBuf,
    /// "\"method\":result," of auto.json
    autos: String,
    /// the server's name
    name: String,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static SEQ: Cell<u32> = const { Cell::new(0) };
    static BARRIER: Cell<u32> = const { Cell::new(0) };
}

const WAIT: Duration = Duration::from_secs(10);

/// The server's folder (fake_lsp_dir)
pub fn dir() -> PathBuf {
    STATE.with_borrow(|s| s.as_ref().expect("fake_lsp::init() first").dir.clone())
}

/// XDG_CONFIG_HOME of the suite (fake_lsp_config)
pub fn config() -> PathBuf {
    STATE.with_borrow(|s| s.as_ref().expect("fake_lsp::init() first").config.clone())
}

/// One iteration of the main context, or a short sleep when idle
fn step() {
    if !iterate(false) {
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Spin the main context until cond holds (at most 10 s); then assert it
pub fn spin_until(mut cond: impl FnMut() -> bool) {
    let end = Instant::now() + WAIT;
    while !cond() && Instant::now() < end {
        step();
    }
    assert!(cond(), "condition not met within 10 s");
}

/// A file of the server's folder written (fake_lsp_write)
pub fn write(name: &str, text: &str) {
    super::set_contents(dir().join(name), text);
}

fn write_autos() {
    let autos = STATE.with_borrow(|s| s.as_ref().unwrap().autos.clone());
    let body = if autos.is_empty() { "" } else { &autos[..autos.len() - 1] };
    write("auto.json", &format!("{{{body}}}"));
}

/// What the next server started says it can do (a JSON capabilities object)
pub fn caps(capabilities: &str) {
    let name = STATE.with_borrow(|s| s.as_ref().unwrap().name.clone());
    write("caps.json", &format!("{{\"name\":\"{name}\",\"capabilities\":{capabilities}}}"));
}

/// The server's log, its lines forgotten, the automatic answers dropped
pub fn reset() {
    write("log", "");
    STATE.with_borrow_mut(|s| s.as_mut().unwrap().autos.clear());
    write_autos();
}

/// Answer method at once with result (JSON; None: an error) from now on
pub fn auto(method: &str, result: Option<&str>) {
    let r = result.unwrap_or("{\"__error__\":\"failed\"}");
    STATE.with_borrow_mut(|s| s.as_mut().unwrap().autos.push_str(&format!("\"{method}\":{r},")));
    write_autos();
}

/// The lines of the log
pub fn lines() -> Vec<String> {
    let text = std::fs::read_to_string(dir().join("log")).unwrap_or_default();
    text.split('\n').map(str::to_string).collect()
}

/// How many messages of method the server got
pub fn count(method: &str) -> u32 {
    lines().iter().filter(|l| l.strip_prefix(method).is_some_and(|r| r.starts_with(' '))).count() as u32
}

/// The nth (from 0) message of method: its id (-1 for a notification) and
/// its parameters (JSON); None when it has not come
pub fn find(method: &str, nth: u32) -> Option<(i64, String)> {
    let mut nth = nth;
    for l in lines() {
        let Some(rest) = l.strip_prefix(method).and_then(|r| r.strip_prefix(' ')) else { continue };
        if nth > 0 {
            nth -= 1;
            continue;
        }
        let (id, params) = rest.split_once(' ').unwrap_or((rest, ""));
        let id = if id == "-" { -1 } else { id.parse::<i64>().unwrap_or(0) };
        return Some((id, params.to_string()));
    }
    None
}

/// find(), waited for (the case fails if it does not come)
pub fn wait(method: &str, nth: u32) -> (i64, String) {
    let end = Instant::now() + WAIT;
    loop {
        if let Some(r) = find(method, nth) {
            return r;
        }
        if Instant::now() > end {
            break;
        }
        step();
    }
    panic!("the fake language server got no {method} #{nth}");
}

/// The id of wait()
pub fn wait_id(method: &str, nth: u32) -> i64 {
    wait(method, nth).0
}

fn control(json: &str) {
    let seq = SEQ.get();
    SEQ.set(seq + 1);
    let name = format!("{seq:08}");
    let (tmp, fin) = (format!("ctl/{name}.tmp"), format!("ctl/{name}.json"));
    write(&tmp, json);
    let d = dir();
    std::fs::rename(d.join(&tmp), d.join(&fin)).unwrap();
}

/// Answer request id with result (JSON; None: an error)
pub fn reply(id: i64, result: Option<&str>) {
    match result {
        Some(r) => control(&format!("{{\"reply\":{id},\"result\":{r}}}")),
        None => control(&format!("{{\"reply\":{id},\"error\":\"failed\"}}")),
    }
}

/// Send a message (JSON-RPC object without "jsonrpc") to the client
pub fn send(message: &str) {
    control(&format!("{{\"send\":{message}}}"));
}

/// Wait until the client has read everything the server sent so far: a
/// request of the server, answered once the client got to it
pub fn barrier() {
    let n = BARRIER.get();
    BARRIER.set(n + 1);
    let id = format!("\"barrier{n}\"");
    send(&format!("{{\"id\":{id},\"method\":\"fake/barrier\",\"params\":{{}}}}"));
    let line = format!("response {id} ");
    let end = Instant::now() + WAIT;
    while !lines().iter().any(|l| l.starts_with(&line)) {
        assert!(Instant::now() < end, "no answer to the barrier");
        step();
    }
}

/// Remove the folders of init() (the suite's fini)
pub fn cleanup() {
    if let Some(s) = STATE.take() {
        if let Some(base) = s.dir.parent() {
            let _ = std::fs::remove_dir_all(base);
        }
    }
}

/// Start the server of tab and wait until it is ready
pub fn ready(app: App, tab: &Tab) {
    assert!(code_intel_provides(app, tab, IntelState::Start, None));
    spin_until(|| code_intel_provides(app, tab, IntelState::Ready, None));
}

/// The fake server serves the languages of keys from now on (lsp.ini keys,
/// comma separated: "c,python"; None: none), for the CodeIntel made next (a
/// new AppData, or after code_intel_shutdown())
pub fn serve(keys: Option<&str>) {
    const ALL: [&str; 22] = [
        "c",
        "cpp",
        "objective-c",
        "java",
        "csharp",
        "python",
        "shellscript",
        "javascript",
        "go",
        "rust",
        "lua",
        "ruby",
        "php",
        "perl",
        "kotlin",
        "swift",
        "scala",
        "dart",
        "haskell",
        "elixir",
        "erlang",
        "latex",
    ];
    let (d, config, name) = STATE.with_borrow(|s| {
        let s = s.as_ref().unwrap();
        (s.dir.clone(), s.config.clone(), s.name.clone())
    });
    let program = d.parent().unwrap().join("bin").join(&name);
    let served: Vec<&str> = keys.map(|k| k.split(',').collect()).unwrap_or_default();
    let mut ini = String::from("[servers]\n");
    for key in ALL {
        let on = served.contains(&key);
        ini.push_str(&format!("{key}={}\n", if on { program.to_str().unwrap() } else { "none" }));
    }
    super::set_contents(config.join("lookinfiles").join("lsp.ini"), &ini);
}

fn shell_quote(s: &Path) -> String {
    let c = cstr(s.to_str().unwrap());
    // SAFETY: a C string; the result is handed over
    unsafe { super::owned(glib::ffi::g_shell_quote(c.as_ptr())) }.unwrap()
}

/// The fake server, named name ("clangd": the program's name, then the
/// serverInfo name; None: "fake-lsp"), serves the languages of keys (serve())
pub fn init(name: Option<&str>, keys: Option<&str>) {
    let base = tmp_dir("fake-lsp-XXXXXX");
    let dir = base.join("server");
    let config = base.join("config");
    let name = name.unwrap_or("fake-lsp").to_string();
    let bin = base.join("bin");
    std::fs::create_dir_all(dir.join("ctl")).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(config.join("lookinfiles")).unwrap();
    setenv("XDG_CONFIG_HOME", config.to_str().unwrap());

    let script = std::env::current_dir().unwrap().join("tests").join("fixtures").join("fake_lsp_script.py");
    let program = bin.join(&name);
    let sh = format!("#!/bin/sh\nexec python3 {} {}\n", shell_quote(&script), shell_quote(&dir));
    super::set_contents(&program, &sh);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    STATE.set(Some(State { dir, config, autos: String::new(), name }));
    lookin::test_hooks::LSP_TRUSTED.set(Some(|_| true)); // the question: code_trust
    serve(keys);
    caps("{}");
    reset();
}

/// The position of a request's parameters ((-1, -1) without)
pub fn position(params: &str) -> (i32, i32) {
    let Some(i) = params.find("\"position\":{\"line\":") else { return (-1, -1) };
    let rest = &params[i + "\"position\":{\"line\":".len()..];
    let num = |s: &str| -> (i32, usize) {
        let end = s.find(|c: char| !(c.is_ascii_digit() || c == '-')).unwrap_or(s.len());
        (s[..end].parse().unwrap_or(-1), end)
    };
    let (line, end) = num(rest);
    let rest = &rest[end..];
    let character = rest.strip_prefix(",\"character\":").map_or(-1, |r| num(r).0);
    (line, character)
}
