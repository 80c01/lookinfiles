//! Performance probe (see profile.h): with LOOKIN_PROFILE set, timings go
//! to stderr or a file, one "profile: " line each. profile_done() and
//! profile_log() take printf formats: they are static inline in profile.h
//! (Rust cannot define C-variadic functions) and give their formatted text
//! to profile_done_text() and profile_log_text().

use crate::glib::{self, Gboolean};
use std::ffi::{c_char, c_uint, c_void, CStr};
use std::io::Write;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// PROFILE_SLOW_FRAME_US
const SLOW_FRAME_US: i64 = 16667;
/// PROFILE_SAMPLE_SECONDS
const SAMPLE_SECONDS: c_uint = 60;
/// PROFILE_MS_LEN
const MS_LEN: usize = 32;

extern "C" {
    fn g_get_monotonic_time() -> i64;
    fn g_getenv(variable: *const c_char) -> *const c_char;
    fn g_printerr(format: *const c_char, ...);
    fn g_file_get_contents(filename: *const c_char, contents: *mut *mut c_char, length: *mut usize, error: *mut *mut c_void) -> Gboolean;
    fn g_ascii_strtoll(s: *const c_char, end: *mut *mut c_char, base: c_uint) -> i64;
    fn g_timeout_add_seconds(interval: c_uint, function: unsafe extern "C" fn(*mut c_void) -> Gboolean, data: *mut c_void) -> c_uint;
}

/// ProfileFrameStats
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ProfileFrameStats {
    pub count: c_uint,     // frames painted
    pub unpainted: c_uint, // frames where nothing was drawn
    pub slow: c_uint,      // over SLOW_FRAME_US
    pub total_us: i64,
    pub worst_us: i64,
}

/// ProfileFramePhases
#[repr(C)]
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
    origin_us: i64, // profile_init()
    last_mark_us: i64,
    startup_over: bool,
    startup_cpu_us: i64, // CPU time at profile_startup_done()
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

/// Copies text into the C buffer of size bytes (g_strlcpy()), NUL-ended
unsafe fn strlcpy(out: *mut c_char, text: &[u8], size: usize) -> usize {
    if size > 0 {
        let n = text.len().min(size - 1);
        std::ptr::copy_nonoverlapping(text.as_ptr().cast(), out, n);
        *out.add(n) = 0;
        n
    } else {
        0
    }
}

/// # Safety
/// `buf` holds PROFILE_MS_LEN bytes
#[no_mangle]
pub unsafe extern "C" fn profile_ms(buf: *mut c_char, us: i64, decimals: c_uint) -> *mut c_char {
    strlcpy(buf, ms(us, decimals).as_bytes(), MS_LEN);
    buf
}

/// # Safety
/// `dest` is NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn profile_init_file(dest: *const c_char) {
    let mut s = state();
    if s.initialized {
        return;
    }
    s.initialized = true;
    s.origin_us = g_get_monotonic_time();
    s.last_mark_us = s.origin_us;
    if dest.is_null() || *dest == 0 {
        return;
    }
    let name = CStr::from_ptr(dest).to_bytes();
    s.out = Some(if name == b"1" || name == b"-" {
        Output::Stderr
    } else {
        match std::fs::File::create(glib::path_from_bytes(name)) {
            Ok(f) => Output::File(f),
            Err(_) => {
                g_printerr(c"profile: cannot write %s, timings go to stderr\n".as_ptr(), dest);
                Output::Stderr
            }
        }
    });
    ENABLED.store(true, Ordering::SeqCst);
}

#[no_mangle]
pub extern "C" fn profile_init() {
    // SAFETY: g_getenv() gives NULL or a C string
    unsafe { profile_init_file(g_getenv(c"LOOKIN_PROFILE".as_ptr())) }
}

#[no_mangle]
pub extern "C" fn profile_enabled() -> Gboolean {
    ENABLED.load(Ordering::SeqCst) as Gboolean
}

fn enabled() -> bool {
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

/// A free-form line, the text formatted by profile_log()
///
/// # Safety
/// `text` is a C string
#[no_mangle]
pub unsafe extern "C" fn profile_log_text(text: *const c_char) {
    if !enabled() || text.is_null() {
        return;
    }
    write_line(CStr::from_ptr(text).to_bytes());
}

/// A start-up step reached
///
/// # Safety
/// `label` is a C string
#[no_mangle]
pub unsafe extern "C" fn profile_mark(label: *const c_char) {
    if !enabled() {
        return;
    }
    let now = g_get_monotonic_time();
    let (since, origin) = {
        let mut s = state();
        let since = now - s.last_mark_us;
        s.last_mark_us = now;
        (since, s.origin_us)
    };
    let label = glib::cstr(label).unwrap_or(b"(null)");
    let mut line = format!("mark {:>9} ms +{} ", ms(now - origin, 1), ms(since, 1)).into_bytes();
    line.extend_from_slice(label);
    write_line(&line);
}

unsafe extern "C" fn on_sample_timeout(_data: *mut c_void) -> Gboolean {
    profile_sample();
    1 // G_SOURCE_CONTINUE
}

/// Start-up over: marks it and counts the following frames apart
#[no_mangle]
pub extern "C" fn profile_startup_done() {
    if !enabled() || state().startup_over {
        return;
    }
    let cpu = profile_cpu_us();
    {
        let mut s = state();
        s.startup_over = true;
        s.startup_cpu_us = cpu;
        s.sample_frames = ZERO;
        // SAFETY: GLib's clock
        s.sample_at_us = unsafe { g_get_monotonic_time() };
        s.sample_cpu_us = cpu;
    }
    // SAFETY: a static label; the timeout has no data
    unsafe {
        profile_mark(c"startup done".as_ptr());
        g_timeout_add_seconds(SAMPLE_SECONDS, on_sample_timeout, null_mut());
    }
}

#[no_mangle]
pub extern "C" fn profile_start() -> i64 {
    if enabled() {
        // SAFETY: GLib's clock
        unsafe { g_get_monotonic_time() }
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

/// profile_done() for Rust: the label is made after the time is taken
pub fn done(start_us: i64, label: impl FnOnce() -> Vec<u8>) {
    if !enabled() || start_us == 0 {
        return;
    }
    // SAFETY: GLib's clock
    let elapsed = unsafe { g_get_monotonic_time() } - start_us;
    write_time(elapsed, &label());
}

/// The line of profile_done(): elapsed_us taken before the label was
/// formatted
///
/// # Safety
/// `label` is a C string
#[no_mangle]
pub unsafe extern "C" fn profile_done_text(elapsed_us: i64, label: *const c_char) {
    if !enabled() || label.is_null() {
        return;
    }
    write_time(elapsed_us, CStr::from_ptr(label).to_bytes());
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

/// # Safety
/// `stats` points to a ProfileFrameStats
#[no_mangle]
pub unsafe extern "C" fn profile_frame_stats_add(stats: *mut ProfileFrameStats, duration_us: i64, painted: Gboolean) {
    stats_add(&mut *stats, duration_us, painted != 0);
}

/// One frame of the frame clock
///
/// # Safety
/// `phases` is NULL or a ProfileFramePhases
#[no_mangle]
pub unsafe extern "C" fn profile_frame(duration_us: i64, painted: Gboolean, phases: *const ProfileFramePhases) {
    if !enabled() {
        return;
    }
    let origin = {
        let mut s = state();
        let s = &mut *s;
        stats_add(if s.startup_over { &mut s.run_frames } else { &mut s.startup_frames }, duration_us, painted != 0);
        stats_add(&mut s.sample_frames, duration_us, painted != 0);
        s.origin_us
    };
    let slow = duration_us > SLOW_FRAME_US;
    let mut detail = String::new();
    if slow && !phases.is_null() {
        let p = &*phases;
        detail = format!(" (update {}, layout {}, paint {})", ms(p.update_us.max(0), 1), ms(p.layout_us.max(0), 1), ms(p.paint_us.max(0), 1));
        detail.truncate(127); // a gchar[128]
    }
    let line = format!(
        "frame {:>6} ms at {} ms{}{}{}",
        ms(duration_us, 1),
        ms(g_get_monotonic_time() - origin, 1),
        if slow { " slow" } else { "" },
        if painted != 0 { "" } else { " unpainted" },
        detail
    );
    write_line(line.as_bytes());
}

/// The number after "key:" at the start of a line of text, in KB; -1 if absent
unsafe fn status_value(text: *const c_char, key: &[u8]) -> i64 {
    let bytes = CStr::from_ptr(text).to_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let line = &bytes[at..];
        if line.starts_with(key) && line.get(key.len()) == Some(&b':') {
            return g_ascii_strtoll(text.add(at + key.len() + 1), null_mut(), 10);
        }
        match line.iter().position(|&c| c == b'\n') {
            Some(nl) => at += nl + 1,
            None => break,
        }
    }
    -1
}

/// # Safety
/// `text` is NULL or a C string; the others point to gint64s
#[no_mangle]
pub unsafe extern "C" fn profile_parse_status(text: *const c_char, rss_kb: *mut i64, peak_kb: *mut i64) -> Gboolean {
    *rss_kb = if text.is_null() { -1 } else { status_value(text, b"VmRSS") };
    *peak_kb = if text.is_null() { -1 } else { status_value(text, b"VmHWM") };
    (*rss_kb >= 0) as Gboolean
}

/// /proc/self/status, NULL when it cannot be read (g_free() it)
unsafe fn self_status() -> *mut c_char {
    let mut text: *mut c_char = null_mut();
    if g_file_get_contents(c"/proc/self/status".as_ptr(), &mut text, null_mut(), null_mut()) == 0 {
        return null_mut();
    }
    text
}

/// # Safety
/// `rss_kb` and `peak_kb` point to gint64s
#[no_mangle]
pub unsafe extern "C" fn profile_memory(rss_kb: *mut i64, peak_kb: *mut i64) -> Gboolean {
    let text = self_status();
    if text.is_null() {
        *rss_kb = -1;
        *peak_kb = -1;
        return 0;
    }
    let ok = profile_parse_status(text, rss_kb, peak_kb);
    glib::g_free(text.cast());
    ok
}

/// CPU time of this process in µs, user + system; -1 when unknown
#[no_mangle]
pub extern "C" fn profile_cpu_us() -> i64 {
    #[cfg(unix)]
    {
        // SAFETY: getrusage() fills the structure
        let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
        if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) } == 0 {
            return ru.ru_utime.tv_sec as i64 * 1_000_000 + ru.ru_utime.tv_usec as i64 + ru.ru_stime.tv_sec as i64 * 1_000_000 + ru.ru_stime.tv_usec as i64;
        }
    }
    -1
}

/// The group of a thread name ("main", or the name without its trailing digits)
fn thread_group(comm: &[u8], is_main: bool, size: usize) -> Vec<u8> {
    if is_main || comm.is_empty() {
        return b"main"[..4.min(size.saturating_sub(1))].to_vec();
    }
    let mut out = comm[..comm.len().min(size.saturating_sub(1))].to_vec();
    while out.len() > 1 && out.last().is_some_and(|c| c.is_ascii_digit()) {
        out.pop();
    }
    out
}

/// # Safety
/// `comm` is NULL or a C string; `out` holds size bytes
#[no_mangle]
pub unsafe extern "C" fn profile_thread_group(comm: *const c_char, is_main: Gboolean, out: *mut c_char, size: usize) -> *mut c_char {
    let comm = glib::cstr(comm).unwrap_or_default();
    strlcpy(out, &thread_group(comm, is_main != 0, size), size);
    out
}

/// "threads main=812 pool-=403...": CPU ms per group of the threads alive
/// now (/proc/self/task, Linux; read with GLib as the C did)
#[cfg(unix)]
fn write_thread_groups() {
    extern "C" {
        fn g_dir_open(path: *const c_char, flags: c_uint, error: *mut *mut c_void) -> *mut c_void;
        fn g_dir_read_name(dir: *mut c_void) -> *const c_char;
        fn g_dir_close(dir: *mut c_void);
    }
    // SAFETY: GLib and libc calls; the strings are copied before they go
    unsafe {
        let dir = g_dir_open(c"/proc/self/task".as_ptr(), 0, null_mut());
        if dir.is_null() {
            return;
        }
        let tick = libc::sysconf(libc::_SC_CLK_TCK) as i64;
        let me = libc::getpid().to_string();
        let mut groups: Vec<(Vec<u8>, i64)> = Vec::new();
        loop {
            let tid = g_dir_read_name(dir);
            if tid.is_null() {
                break;
            }
            let tid = CStr::from_ptr(tid).to_bytes().to_vec();
            let mut path = b"/proc/self/task/".to_vec();
            path.extend_from_slice(&tid);
            path.extend_from_slice(b"/stat");
            let path = glib::cstring(&path);
            let mut raw: *mut c_char = null_mut();
            if g_file_get_contents(path.as_ptr(), &mut raw, null_mut(), null_mut()) == 0 {
                continue;
            }
            let text = CStr::from_ptr(raw).to_bytes().to_vec();
            glib::g_free(raw.cast());
            // pid (comm) state ...: comm may hold spaces, the fields follow its ')'
            let (Some(open), Some(close)) = (text.iter().position(|&c| c == b'('), text.iter().rposition(|&c| c == b')')) else { continue };
            if close <= open {
                continue;
            }
            let rest = text.get(close + 2..).unwrap_or_default();
            let fields: Vec<&[u8]> = if rest.is_empty() { Vec::new() } else { rest.splitn(16, |&c| c == b' ').collect() };
            if fields.len() < 13 {
                continue;
            }
            let num = |f: &[u8]| {
                let c = glib::cstring(f);
                g_ascii_strtoll(c.as_ptr(), null_mut(), 10)
            };
            let ticks = num(fields[11]).wrapping_add(num(fields[12]));
            let name = thread_group(&text[open + 1..close], tid == me.as_bytes(), 64);
            match groups.iter_mut().find(|g| g.0 == name) {
                Some(g) => g.1 = g.1.wrapping_add(ticks),
                None => groups.push((name, ticks)),
            }
        }
        g_dir_close(dir);
        groups.sort_by(|a, b| b.1.cmp(&a.1)); // stable, as g_array_sort()
        let mut line = b"threads".to_vec();
        for (group, ticks) in groups.iter().take(8) {
            line.push(b' ');
            line.extend_from_slice(group);
            line.extend_from_slice(format!("={}", if tick > 0 { ticks.wrapping_mul(1000) / tick } else { *ticks }).as_bytes());
        }
        write_line(&line);
    }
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
    // SAFETY: the text is freed after reading
    unsafe {
        let text = self_status();
        if text.is_null() {
            return -1;
        }
        let n = status_value(text, b"Threads");
        glib::g_free(text.cast());
        n
    }
}

/// " malloc_used_mb=.. malloc_big_mb=.. malloc_free_mb=..": what glibc's
/// malloc holds; "" elsewhere
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn malloc_fields() -> String {
    // SAFETY: glibc's statistics
    let mi = unsafe { libc::mallinfo2() };
    format!(" malloc_used_mb={} malloc_big_mb={} malloc_free_mb={}", mi.uordblks >> 20, mi.hblkhd >> 20, mi.fordblks >> 20)
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn malloc_fields() -> String {
    String::new()
}

/// A sample line now: what happened since the previous one
#[no_mangle]
pub extern "C" fn profile_sample() {
    if !enabled() {
        return;
    }
    // SAFETY: GLib's clock
    let now = unsafe { g_get_monotonic_time() };
    let cpu = profile_cpu_us();
    let (mut rss, mut peak) = (-1i64, -1i64);
    // SAFETY: two gint64s
    unsafe { profile_memory(&mut rss, &mut peak) };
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
#[no_mangle]
pub extern "C" fn profile_report() {
    if !enabled() {
        return;
    }
    let (mut rss, mut peak) = (-1i64, -1i64);
    // SAFETY: two gint64s
    unsafe { profile_memory(&mut rss, &mut peak) };
    let cpu = profile_cpu_us();
    let (s, r, startup_cpu, origin) = {
        let st = state();
        (st.startup_frames, st.run_frames, st.startup_cpu_us, st.origin_us)
    };
    let heap = malloc_fields();
    write_thread_groups();
    // SAFETY: GLib's clock
    let now = unsafe { g_get_monotonic_time() };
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
