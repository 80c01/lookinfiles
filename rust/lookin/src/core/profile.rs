//! Performance probe (see profile.rs): with LOOKIN_PROFILE set, timings go
//! to stderr or a file, one "profile: " line each. The C calls left: the
//! process statistics of libc.

use crate::glib::ascii_strtoll;
use gtk4::glib;
use std::ffi::OsStr;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// PROFILE_SLOW_FRAME_US
const SLOW_FRAME_US: i64 = 16667;
/// PROFILE_SAMPLE_SECONDS
const SAMPLE_SECONDS: u32 = 60;

/// GLib's monotonic clock in µs
fn now_us() -> i64 {
    glib::monotonic_time()
}

/// The frames counted by frame()
#[derive(Clone, Copy, Default)]
pub struct ProfileFrameStats {
    pub count: u32,     // frames painted
    pub unpainted: u32, // frames where nothing was drawn
    pub slow: u32,      // over SLOW_FRAME_US
    pub total_us: i64,
    pub worst_us: i64,
}

/// Where a frame's time went
pub struct ProfileFramePhases {
    pub update_us: i64,
    pub layout_us: i64,
    pub paint_us: i64,
}

enum Output {
    Stderr,
    File(std::fs::File),
}

struct State {
    out: Option<Output>, // None: profiling off
    initialized: bool,
    origin_us: i64, // init()
    last_mark_us: i64,
    startup_over: bool,
    startup_cpu_us: i64, // CPU time at startup_done()
    startup_frames: ProfileFrameStats,
    run_frames: ProfileFrameStats,
    sample_frames: ProfileFrameStats, // since the last sample line
    sample_at_us: i64,                // time and CPU time of the last sample
    sample_cpu_us: i64,
}

const ZERO: ProfileFrameStats = ProfileFrameStats { count: 0, unpainted: 0, slow: 0, total_us: 0, worst_us: 0 };

static STATE: Mutex<State> = Mutex::new(State {
    out: None,
    initialized: false,
    origin_us: 0,
    last_mark_us: 0,
    startup_over: false,
    startup_cpu_us: -1,
    startup_frames: ZERO,
    run_frames: ZERO,
    sample_frames: ZERO,
    sample_at_us: 0,
    sample_cpu_us: 0,
});

/// out != NULL, read without the lock
static ENABLED: AtomicBool = AtomicBool::new(false);

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// us in milliseconds with 0 to 3 decimals, a dot whatever the locale
pub fn ms(us: i64, decimals: u32) -> String {
    const UNIT: [u64; 4] = [1000, 100, 10, 1]; // us per last digit
    let decimals = decimals.min(3);
    let step = UNIT[decimals as usize];
    let negative = us < 0;
    let mut v = if negative { us.wrapping_neg() as u64 } else { us as u64 };
    v = v.wrapping_add(step / 2) / step; // rounded, in last digits
    let scale = 10u64.pow(decimals);
    let sign = if negative && v > 0 { "-" } else { "" };
    if decimals == 0 {
        format!("{sign}{v}")
    } else {
        format!("{sign}{}.{:0w$}", v / scale, v % scale, w = decimals as usize)
    }
}

/// Profiling on when dest is given: "1" or "-" for stderr, else a file;
/// only the first call counts
pub fn init_file(dest: Option<&OsStr>) {
    let mut s = state();
    if s.initialized {
        return;
    }
    s.initialized = true;
    s.origin_us = now_us();
    s.last_mark_us = s.origin_us;
    let Some(name) = dest.filter(|d| !d.is_empty()) else { return };
    s.out = Some(if name == "1" || name == "-" {
        Output::Stderr
    } else {
        match std::fs::File::create(name) {
            Ok(f) => Output::File(f),
            Err(_) => {
                glib::g_printerr!("profile: cannot write {}, timings go to stderr\n", name.to_string_lossy());
                Output::Stderr
            }
        }
    });
    ENABLED.store(true, Ordering::SeqCst);
}

/// init_file() with $LOOKIN_PROFILE
pub fn init() {
    init_file(std::env::var_os("LOOKIN_PROFILE").as_deref());
}

/// Whether profiling is on
pub fn enabled() -> bool {
    ENABLED.load(Ordering::SeqCst)
}

/// One line, under the lock
fn write_line(text: &[u8]) {
    let mut line = b"profile: ".to_vec();
    line.extend_from_slice(text);
    line.push(b'\n');
    let mut s = state();
    match &mut s.out {
        Some(Output::Stderr) => {
            let _ = std::io::stderr().write_all(&line);
        }
        Some(Output::File(f)) => {
            let _ = f.write_all(&line);
            let _ = f.flush();
        }
        None => {}
    }
}

/// A free-form line
pub fn log(text: &[u8]) {
    if !enabled() {
        return;
    }
    write_line(text);
}

/// A start-up step reached
pub fn mark(label: &str) {
    if !enabled() {
        return;
    }
    let now = now_us();
    let (since, origin) = {
        let mut s = state();
        let since = now - s.last_mark_us;
        s.last_mark_us = now;
        (since, s.origin_us)
    };
    let line = format!("mark {:>9} ms +{} {label}", ms(now - origin, 1), ms(since, 1));
    write_line(line.as_bytes());
}

/// Start-up over: marks it and counts the following frames apart
pub fn startup_done() {
    if !enabled() || state().startup_over {
        return;
    }
    let cpu = cpu_us();
    {
        let mut s = state();
        s.startup_over = true;
        s.startup_cpu_us = cpu;
        s.sample_frames = ZERO;
        s.sample_at_us = now_us();
        s.sample_cpu_us = cpu;
    }
    mark("startup done");
    glib::timeout_add_seconds(SAMPLE_SECONDS, || {
        sample();
        glib::ControlFlow::Continue
    });
}

/// The start of an operation timed by done(); 0 when profiling is off
pub fn start() -> i64 {
    if enabled() {
        now_us()
    } else {
        0
    }
}

/// The "time" line of an operation that took elapsed_us
fn write_time(elapsed_us: i64, label: &[u8]) {
    let mut line = format!("time {:>8} ms ", ms(elapsed_us, 1)).into_bytes();
    line.extend_from_slice(label);
    write_line(&line);
}

/// The time since start_us (from start()): the label is made after the
/// time is taken
pub fn done(start_us: i64, label: impl FnOnce() -> Vec<u8>) {
    if !enabled() || start_us == 0 {
        return;
    }
    let elapsed = now_us() - start_us;
    write_time(elapsed, &label());
}

/// The line of done(): elapsed_us taken before the label was formatted
pub fn done_text(elapsed_us: i64, label: &[u8]) {
    if !enabled() {
        return;
    }
    write_time(elapsed_us, label);
}

fn stats_add(stats: &mut ProfileFrameStats, duration_us: i64, painted: bool) {
    if !painted {
        stats.unpainted = stats.unpainted.wrapping_add(1);
    } else {
        stats.count = stats.count.wrapping_add(1);
    }
    stats.total_us = stats.total_us.wrapping_add(duration_us);
    if duration_us > stats.worst_us {
        stats.worst_us = duration_us;
    }
    if duration_us > SLOW_FRAME_US {
        stats.slow = stats.slow.wrapping_add(1);
    }
}

/// Counts one frame in stats
pub fn frame_stats_add(stats: &mut ProfileFrameStats, duration_us: i64, painted: bool) {
    stats_add(stats, duration_us, painted);
}

/// One frame of the frame clock
pub fn frame(duration_us: i64, painted: bool, phases: Option<&ProfileFramePhases>) {
    if !enabled() {
        return;
    }
    let origin = {
        let mut s = state();
        let s = &mut *s;
        stats_add(if s.startup_over { &mut s.run_frames } else { &mut s.startup_frames }, duration_us, painted);
        stats_add(&mut s.sample_frames, duration_us, painted);
        s.origin_us
    };
    let slow = duration_us > SLOW_FRAME_US;
    let mut detail = String::new();
    if let Some(p) = phases.filter(|_| slow) {
        detail = format!(
            " (update {}, layout {}, paint {})",
            ms(p.update_us.max(0), 1),
            ms(p.layout_us.max(0), 1),
            ms(p.paint_us.max(0), 1)
        );
        detail.truncate(127); // a gchar[128]
    }
    let line = format!(
        "frame {:>6} ms at {} ms{}{}{}",
        ms(duration_us, 1),
        ms(now_us() - origin, 1),
        if slow { " slow" } else { "" },
        if painted { "" } else { " unpainted" },
        detail
    );
    write_line(line.as_bytes());
}

/// The number after "key:" at the start of a line of text, in KB; -1 if absent
fn status_value(text: &[u8], key: &[u8]) -> i64 {
    let text = text.split(|&c| c == 0).next().unwrap_or_default(); // a C string
    for line in text.split(|&c| c == b'\n') {
        if line.starts_with(key) && line.get(key.len()) == Some(&b':') {
            return ascii_strtoll(&line[key.len() + 1..]).0;
        }
    }
    -1
}

/// The resident and peak memory in KB of a /proc/self/status text: -1
/// each when absent (or no text)
pub fn parse_status(text: Option<&[u8]>) -> (i64, i64) {
    match text {
        Some(t) => (status_value(t, b"VmRSS"), status_value(t, b"VmHWM")),
        None => (-1, -1),
    }
}

/// /proc/self/status, None when it cannot be read
fn self_status() -> Option<Vec<u8>> {
    std::fs::read("/proc/self/status").ok()
}

/// The resident and peak memory of this process in KB, -1 each when unknown
pub fn memory() -> (i64, i64) {
    parse_status(self_status().as_deref())
}

/// CPU time of this process in µs, user + system; -1 when unknown
pub fn cpu_us() -> i64 {
    #[cfg(unix)]
    {
        use nix::sys::time::TimeValLike;
        if let Ok(ru) = nix::sys::resource::getrusage(nix::sys::resource::UsageWho::RUSAGE_SELF) {
            return ru.user_time().num_microseconds() + ru.system_time().num_microseconds();
        }
    }
    -1
}

/// The group of a thread name ("main", or the name without its trailing
/// digits), at most size - 1 bytes
pub fn thread_group(comm: &[u8], is_main: bool, size: usize) -> Vec<u8> {
    if is_main || comm.is_empty() {
        return b"main"[..4.min(size.saturating_sub(1))].to_vec();
    }
    let mut out = comm[..comm.len().min(size.saturating_sub(1))].to_vec();
    while out.len() > 1 && out.last().is_some_and(|c| c.is_ascii_digit()) {
        out.pop();
    }
    out
}

/// "threads main=812 pool-=403...": CPU ms per group of the threads alive
/// now (/proc/self/task, Linux; read with GLib as the C did)
#[cfg(unix)]
fn write_thread_groups() {
    let Ok(dir) = std::fs::read_dir("/proc/self/task") else { return };
    let tick = match nix::unistd::sysconf(nix::unistd::SysconfVar::CLK_TCK) {
        Ok(Some(t)) => t as i64,
        _ => -1,
    };
    let me = std::process::id().to_string();
    let mut groups: Vec<(Vec<u8>, i64)> = Vec::new();
    for entry in dir.flatten() {
        let tid = entry.file_name();
        let Ok(text) = std::fs::read(entry.path().join("stat")) else { continue };
        let text = text.split(|&c| c == 0).next().unwrap_or_default(); // a C string
                                                                       // pid (comm) state ...: comm may hold spaces, the fields follow its ')'
        let (Some(open), Some(close)) = (text.iter().position(|&c| c == b'('), text.iter().rposition(|&c| c == b')'))
        else {
            continue;
        };
        if close <= open {
            continue;
        }
        let rest = text.get(close + 2..).unwrap_or_default();
        let fields: Vec<&[u8]> = if rest.is_empty() { Vec::new() } else { rest.splitn(16, |&c| c == b' ').collect() };
        if fields.len() < 13 {
            continue;
        }
        let num = |f: &[u8]| ascii_strtoll(f).0;
        let ticks = num(fields[11]).wrapping_add(num(fields[12]));
        let name = thread_group(&text[open + 1..close], tid.as_encoded_bytes() == me.as_bytes(), 64);
        match groups.iter_mut().find(|g| g.0 == name) {
            Some(g) => g.1 = g.1.wrapping_add(ticks),
            None => groups.push((name, ticks)),
        }
    }
    groups.sort_by_key(|a| std::cmp::Reverse(a.1)); // stable, as g_array_sort()
    let mut line = b"threads".to_vec();
    for (group, ticks) in groups.iter().take(8) {
        line.push(b' ');
        line.extend_from_slice(group);
        line.extend_from_slice(
            format!("={}", if tick > 0 { ticks.wrapping_mul(1000) / tick } else { *ticks }).as_bytes(),
        );
    }
    write_line(&line);
}

#[cfg(not(unix))]
fn write_thread_groups() {}

fn mean_us(s: &ProfileFrameStats) -> i64 {
    let n = s.count.wrapping_add(s.unpainted);
    if n > 0 {
        s.total_us / n as i64
    } else {
        0
    }
}

/// Threads of this process (/proc/self/status), -1 when unknown
fn thread_count() -> i64 {
    match self_status() {
        Some(text) => status_value(&text, b"Threads"),
        None => -1,
    }
}

/// " malloc_used_mb=.. malloc_big_mb=.. malloc_free_mb=..": what glibc's
/// malloc holds; "" elsewhere
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn malloc_fields() -> String {
    // SAFETY: glibc's statistics
    let mi = unsafe { libc::mallinfo2() };
    format!(
        " malloc_used_mb={} malloc_big_mb={} malloc_free_mb={}",
        mi.uordblks >> 20,
        mi.hblkhd >> 20,
        mi.fordblks >> 20
    )
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn malloc_fields() -> String {
    String::new()
}

/// A sample line now: what happened since the previous one
pub fn sample() {
    if !enabled() {
        return;
    }
    let now = now_us();
    let cpu = cpu_us();
    let (rss, _) = memory();
    let (f, wall, used, origin) = {
        let mut s = state();
        let f = s.sample_frames;
        s.sample_frames = ZERO;
        let wall = now - s.sample_at_us;
        let used = if cpu >= 0 && s.sample_cpu_us >= 0 { cpu - s.sample_cpu_us } else { -1 };
        s.sample_at_us = now;
        s.sample_cpu_us = cpu;
        (f, wall, used, s.origin_us)
    };
    // CPU in % of one core: used / wall * 100, as ms with one decimal
    let pct = if used >= 0 && wall > 0 { ms(used.wrapping_mul(100_000) / wall, 1) } else { "-1".to_string() };
    let heap = malloc_fields();
    let line = format!(
        "sample at {} s cpu={}% rss_mb={} threads={} frames={} unpainted={} slow={} worst_ms={}{}",
        ms((now - origin) / 1000, 0),
        pct,
        if rss >= 0 { rss / 1024 } else { -1 },
        thread_count(),
        f.count,
        f.unpainted,
        f.slow,
        ms(f.worst_us, 1),
        heap
    );
    write_line(line.as_bytes());
}

/// The summary line at exit
pub fn report() {
    if !enabled() {
        return;
    }
    let (rss, peak) = memory();
    let cpu = cpu_us();
    let (s, r, startup_cpu, origin) = {
        let st = state();
        (st.startup_frames, st.run_frames, st.startup_cpu_us, st.origin_us)
    };
    let heap = malloc_fields();
    write_thread_groups();
    let now = now_us();
    let line = format!(
        "report uptime_ms={} cpu_ms={} startup_cpu_ms={} rss_kb={} peak_kb={} startup_frames={} startup_slow={} startup_worst_ms={} frames={} unpainted={} slow={} worst_ms={} mean_ms={}{}",
        ms(now - origin, 0),
        if cpu >= 0 { ms(cpu, 0) } else { "-1".to_string() },
        if startup_cpu >= 0 { ms(startup_cpu, 0) } else { "-1".to_string() },
        rss,
        peak,
        s.count,
        s.slow,
        ms(s.worst_us, 1),
        r.count,
        r.unpainted,
        r.slow,
        ms(r.worst_us, 1),
        ms(mean_us(&r), 2),
        heap
    );
    write_line(line.as_bytes());
}
