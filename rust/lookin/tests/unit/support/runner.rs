//! The runner of the unit test binary (see main.rs): the parent, which runs
//! the suites in parallel, each in a child process, and the child, which runs
//! one suite through GLib's test framework.

use super::Suite;
use std::ffi::{c_char, c_int, c_void, CString};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

/// A suite still running after this long is killed and fails
const TIMEOUT: Duration = Duration::from_secs(600);

/// The suites that mostly wait (for a timer, a file watch), their cases shared
/// between this many processes, each case still whole and in order; started
/// first
const SPLIT: &[(&str, usize)] = &[
    ("files_menu", 8),
    ("file_list", 6),
    ("explorer_keys", 6),
    ("editor_fold", 5),
    ("path_suggest", 4),
    ("fs_watch", 4),
    ("machine_containers", 2),
    ("editor_emacs", 2),
    ("task_run", 2),
    ("media_player", 2),
    ("editor_view", 2),
];

/// A suite to run, or one share of its cases
#[derive(Clone, Copy)]
struct Part {
    suite: &'static Suite,
    index: usize,
    of: usize,
}

impl Part {
    fn all(suite: &'static Suite) -> impl Iterator<Item = Part> {
        let of = SPLIT.iter().find(|(name, _)| *name == suite.name).map_or(1, |&(_, n)| n.min(suite.cases.len()));
        (0..of).map(move |index| Part { suite, index, of })
    }

    /// The -p arguments of its cases
    fn paths(&self) -> Vec<String> {
        if self.of == 1 {
            return vec!["-p".to_string(), format!("/{}", self.suite.name)];
        }
        let cases = self.suite.cases.iter().skip(self.index).step_by(self.of);
        cases.flat_map(|(case, _)| ["-p".to_string(), format!("/{}/{case}", self.suite.name)]).collect()
    }

    /// What the results call it: "files_menu 2/8"
    fn label(&self) -> String {
        match self.of {
            1 => self.suite.name.to_string(),
            of => format!("{} {}/{of}", self.suite.name, self.index + 1),
        }
    }
}

/// The first display number tried for the xvfb-run of a parallel slot:
/// parallel `xvfb-run -a` may otherwise pick the same
const XVFB_BASE: usize = 120;

/// A display number for the xvfb-run of a slot, claimed by a file in /tmp
/// (removed on drop) so that another runner at the same time (two `make
/// unit` at once) never takes it: two xvfb-run starting on one number race,
/// and a suite then reaches the other's Xvfb ("Authorization required") and
/// fails. A claim whose runner is gone is taken over.
struct Display {
    number: usize,
    claim: PathBuf,
}

impl Display {
    fn claim(from: usize) -> Display {
        let mut n = from;
        loop {
            let claim = PathBuf::from(format!("/tmp/lookin-unit-display-{n}"));
            if !Path::new(&format!("/tmp/.X{n}-lock")).exists() {
                match std::fs::OpenOptions::new().write(true).create_new(true).open(&claim) {
                    Ok(mut f) => {
                        use std::io::Write;
                        let _ = write!(f, "{}", std::process::id());
                        return Display { number: n, claim };
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        let pid = std::fs::read_to_string(&claim).ok().and_then(|p| p.trim().parse::<i32>().ok());
                        // SAFETY: signal 0 only checks that the process exists
                        let gone = pid.is_some_and(|p| {
                            p > 0
                                && unsafe { libc::kill(p, 0) } != 0
                                && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
                        });
                        if gone && std::fs::remove_file(&claim).is_ok() {
                            continue; // its runner is gone: try it again
                        }
                    }
                    Err(_) => {}
                }
            }
            n += 1;
        }
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.claim);
    }
}

pub fn main(suites: &[&'static Suite]) -> ExitCode {
    // Lossy: an argument may be no UTF-8 (a suite's own program run with
    // raw bytes, see the remote_session suite); a suite's init reads
    // std::env::args_os() for them
    let args: Vec<String> = std::env::args_os().map(|a| a.to_string_lossy().into_owned()).collect();
    // A child: GLib test arguments (-p /suite, or GLib's own for a subprocess)
    if args.iter().skip(1).any(|a| a == "-p" || a.starts_with("--GTest")) {
        child(&args, suites);
    }
    parent(&args[0], &args[1..], suites)
}

/// The root of the repository (rust/lookin/../..)
pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().expect("repository root")
}

struct Running {
    part: Part,
    child: Child,
    log: PathBuf,
    start: Instant,
    slot: usize,
}

fn parent(exe: &str, names: &[String], suites: &[&'static Suite]) -> ExitCode {
    // cargo test passes no arguments; libtest's own (--quiet...) are ignored
    let names: Vec<&str> = names.iter().map(String::as_str).filter(|n| !n.starts_with('-')).collect();
    for n in &names {
        if !suites.iter().any(|s| s.name == *n) {
            eprintln!("unit: no suite named {n}");
            return ExitCode::FAILURE;
        }
    }
    let chosen = suites.iter().copied().filter(|s| names.is_empty() || names.contains(&s.name));
    let suites_run = chosen.clone().count();
    let mut todo: Vec<Part> = chosen.flat_map(Part::all).collect();
    // The last one starts first
    todo.reverse();
    todo.sort_by_key(|p| p.of > 1);
    if todo.is_empty() {
        println!("unit: no suite");
        return ExitCode::SUCCESS;
    }
    let exe = std::fs::canonicalize(exe).expect("test binary");
    let root = repo_root();
    let logs = std::env::temp_dir().join(format!("lookin-unit-{}", std::process::id()));
    std::fs::create_dir_all(&logs).expect("log directory");
    // The display suites run on X servers of their own whenever xvfb-run is
    // there, even with a display (a desktop, an outer `xvfb-run make unit`):
    // suites run in parallel on one display take each other's focus and
    // active window, so what a window draws (its :backdrop state, the focus
    // ring) changes under a suite
    let xvfb = Command::new("sh")
        .args(["-c", "command -v xvfb-run"])
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    let jobs = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut running: Vec<Running> = Vec::new();
    let mut free: Vec<usize> = (0..jobs).rev().collect();
    // The display of each slot, claimed when first needed
    let mut displays: Vec<Option<Display>> = (0..jobs).map(|_| None).collect();
    let mut failed: Vec<&str> = Vec::new();
    while !todo.is_empty() || !running.is_empty() {
        while let (Some(_), Some(&slot)) = (todo.last(), free.last()) {
            let part = todo.pop().unwrap();
            free.pop();
            let log = logs.join(format!("{}-{}.log", part.suite.name, part.index));
            let out = File::create(&log).expect("log file");
            let err = out.try_clone().expect("log file");
            let mut cmd = if part.suite.display && xvfb {
                if displays[slot].is_none() {
                    let after = displays.iter().flatten().map(|d| d.number + 1).max().unwrap_or(XVFB_BASE);
                    displays[slot] = Some(Display::claim(after));
                }
                let number = displays[slot].as_ref().unwrap().number;
                let mut c = Command::new("xvfb-run");
                c.args(["-a", "-n", &number.to_string()]).arg(&exe);
                c
            } else {
                Command::new(&exe)
            };
            cmd.args(part.paths()).current_dir(&root).stdout(out).stderr(err).stdin(Stdio::null());
            // A process group of its own: a suite that times out is killed
            // with what it started (xvfb-run's Xvfb, helper programs)
            std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
            let child = cmd.spawn().expect("start a suite");
            running.push(Running { part, child, log, start: Instant::now(), slot });
        }
        std::thread::sleep(Duration::from_millis(10));
        let mut i = 0;
        while i < running.len() {
            let r = &mut running[i];
            let status = match r.child.try_wait().expect("wait for a suite") {
                Some(status) => Some(status.success()),
                None if r.start.elapsed() > TIMEOUT => {
                    // SAFETY: the group the child leads (process_group(0))
                    unsafe { libc::kill(-(r.child.id() as i32), libc::SIGKILL) };
                    let _ = r.child.wait();
                    Some(false)
                }
                None => None,
            };
            let Some(ok) = status else {
                i += 1;
                continue;
            };
            let r = running.swap_remove(i);
            free.push(r.slot);
            let secs = r.start.elapsed().as_secs_f64();
            let text = std::fs::read_to_string(&r.log).unwrap_or_default();
            let skipped = text.lines().filter(|l| l.contains("# SKIP")).count();
            if ok {
                let note = if skipped > 0 { format!(", {skipped} skipped") } else { String::new() };
                println!("ok {} ({secs:.1} s{note})", r.part.label());
            } else {
                let why = if secs > TIMEOUT.as_secs_f64() { " (timed out)" } else { "" };
                println!("FAIL {}{why}\n{text}", r.part.label());
                if !failed.contains(&r.part.suite.name) {
                    failed.push(r.part.suite.name);
                }
            }
            let _ = std::fs::remove_file(&r.log);
        }
    }
    let _ = std::fs::remove_dir(&logs);
    if failed.is_empty() {
        println!("unit: {suites_run} suites passed");
        ExitCode::SUCCESS
    } else {
        println!("unit: {} of {suites_run} suites failed: {}", failed.len(), failed.join(" "));
        ExitCode::FAILURE
    }
}

unsafe extern "C" fn run_case(data: *const c_void) {
    // SAFETY: data is the fn() registered by child()
    let case: fn() = unsafe { std::mem::transmute::<*const c_void, fn()>(data) };
    case();
}

/// Run the suites' cases the GLib way: every case is registered, the GLib
/// arguments (-p /suite...) choose which run
fn child(args: &[String], suites: &[&Suite]) -> ! {
    let owned: Vec<CString> = args.iter().map(|a| CString::new(a.as_str()).unwrap()).collect();
    let mut argv: Vec<*mut c_char> = owned.iter().map(|a| a.as_ptr() as *mut c_char).collect();
    argv.push(std::ptr::null_mut());
    let mut argc = args.len() as c_int;
    let mut argv_ptr = argv.as_mut_ptr();
    let mut paths = Vec::new();
    // A failing assertion: its message and place, then the end of the
    // process, as g_assert() (the case runs inside a C callback, which a
    // panic may not unwind through)
    std::panic::set_hook(Box::new(|info| {
        eprintln!("FAILED: {info}");
        std::process::abort();
    }));
    // SAFETY: argc/argv as main() receives them, kept alive until exit;
    // each case is a fn() passed as the data of its GLib test
    // The suite chosen (-p /<suite>...): its init before g_test_init()
    let chosen = args.iter().position(|a| a == "-p").and_then(|i| args.get(i + 1)).and_then(|p| p.split('/').nth(1));
    let suite = suites.iter().find(|s| Some(s.name) == chosen);
    if let Some(init) = suite.and_then(|s| s.init) {
        init();
    }
    unsafe {
        glib::ffi::g_test_init(&mut argc, &mut argv_ptr, std::ptr::null::<c_char>());
        for suite in suites {
            for (case, f) in suite.cases {
                let path = CString::new(format!("/{}/{}", suite.name, case)).unwrap();
                glib::ffi::g_test_add_data_func(path.as_ptr(), *f as *const c_void, Some(run_case));
                paths.push(path);
            }
        }
        let status = glib::ffi::g_test_run();
        if let Some(fini) = suite.and_then(|s| s.fini) {
            fini();
        }
        std::process::exit(status);
    }
}
