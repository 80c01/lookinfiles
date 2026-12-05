//! System statistics of Linux from /proc (src/core/sysstat.h): the parsers
//! of the /proc files, the readers of a /proc root, a whole snapshot and
//! the rates between two of them. The numbers are read by GLib's
//! g_ascii_strto*() on the C strings, as the C did.

use crate::glib::{self, GArray, GPtrArray, Gboolean};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;
use std::sync::Mutex;

const SECTOR_BYTES: f64 = 512.0;
const USEC_PER_SEC: f64 = 1_000_000.0;
pub const PROCS: c_int = 1 << 0;
pub const MOUNTS: c_int = 1 << 1;

/// SysCpuTimes: cumulated CPU times of /proc/stat, in clock ticks
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SysCpuTimes {
    pub user: u64,
    pub nice: u64,
    pub system: u64,
    pub idle: u64,
    pub iowait: u64,
    pub irq: u64,
    pub softirq: u64,
    pub steal: u64,
}

/// SysMemInfo: /proc/meminfo, in bytes
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SysMemInfo {
    pub total: u64,
    pub available: u64,
    pub free: u64,
    pub buffers: u64,
    pub cached: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

/// SysNetDev
#[repr(C)]
pub struct SysNetDev {
    pub name: *mut c_char,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

/// SysDiskDev
#[repr(C)]
pub struct SysDiskDev {
    pub name: *mut c_char,
    pub read_sectors: u64,
    pub write_sectors: u64,
    pub io_ms: u64,
}

/// SysMount
#[repr(C)]
pub struct SysMount {
    pub device: *mut c_char,
    pub mount_point: *mut c_char,
    pub fs_type: *mut c_char,
    pub total: u64,
    pub used: u64,
    pub avail: u64,
}

/// SysProc
#[repr(C)]
pub struct SysProc {
    pub pid: c_int,
    pub name: *mut c_char,
    pub state: c_char,
    pub cpu_ticks: u64,
    pub rss_pages: u64,
    pub threads: c_uint,
    pub uid: c_uint,
    pub user: *mut c_char,
    pub cpu_percent: c_double,
}

/// SysSample
#[repr(C)]
pub struct SysSample {
    pub time_us: i64,
    pub cpu: *mut GArray,
    pub mem: SysMemInfo,
    pub load: [c_double; 3],
    pub tasks_running: c_uint,
    pub tasks_total: c_uint,
    pub uptime: c_double,
    pub net: *mut GPtrArray,
    pub disks: *mut GPtrArray,
    pub mounts: *mut GPtrArray,
    pub procs: *mut GPtrArray,
    pub cpu_percent: c_double,
    pub core_percent: *mut GArray,
    pub net_rx_rate: c_double,
    pub net_tx_rate: c_double,
    pub disk_read_rate: c_double,
    pub disk_write_rate: c_double,
    pub disk_busy: c_double,
}

pub type KeepFn = unsafe extern "C" fn(name: *const c_char, data: *mut c_void) -> Gboolean;

extern "C" {
    fn g_ascii_strtoull(s: *const c_char, end: *mut *mut c_char, base: c_uint) -> u64;
    fn g_ascii_strtoll(s: *const c_char, end: *mut *mut c_char, base: c_uint) -> i64;
    fn g_array_set_size(array: *mut GArray, length: c_uint) -> *mut GArray;
    fn g_array_unref(array: *mut GArray);
    fn g_get_monotonic_time() -> i64;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_file_get_contents(filename: *const c_char, contents: *mut *mut c_char, length: *mut usize, error: *mut *mut c_void) -> Gboolean;
    fn g_ptr_array_remove_index(array: *mut GPtrArray, index: c_uint) -> *mut c_void;
}

fn blank(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

/// The byte at p (C string)
unsafe fn at(p: *const c_char) -> u8 {
    *p as u8
}

/// The unsigned number at *p, which moves past it and the blanks before it
unsafe fn next_u64(p: &mut *const c_char) -> u64 {
    let mut s = *p;
    while blank(at(s)) {
        s = s.add(1);
    }
    let mut end: *mut c_char = null_mut();
    let v = g_ascii_strtoull(s, &mut end, 10);
    *p = if end.cast_const() == s || end.is_null() { s } else { end };
    v
}

/// The lines of text (g_strsplit(text, "\n", -1)) as C strings
unsafe fn lines(text: *const c_char) -> Vec<CString> {
    CStr::from_ptr(text).to_bytes().split(|&b| b == b'\n').map(|l| CString::new(l).unwrap_or_default()).collect()
}

/// g_ascii_isspace() (g_strstrip()): not \v
fn ascii_space(c: u8) -> bool {
    glib::is_space(c)
}

// ---------------------------------------------------------------------------
// CPU, memory, load
// ---------------------------------------------------------------------------

/// # Safety
/// `text` NULL or a C string, `out` NULL or a GArray of SysCpuTimes.
#[no_mangle]
pub unsafe extern "C" fn sysstat_parse_cpu(text: *const c_char, out: *mut GArray) -> Gboolean {
    if text.is_null() || out.is_null() {
        return 0;
    }
    let mut found = false;
    for l in lines(text) {
        let b = l.as_bytes();
        if !b.starts_with(b"cpu") {
            continue;
        }
        let mut p = l.as_ptr().add(3);
        let total = blank(at(p));
        if !total && !at(p).is_ascii_digit() {
            continue;
        }
        if total == found {
            continue; // the "cpu" line comes first, once
        }
        while at(p).is_ascii_digit() {
            p = p.add(1);
        }
        let mut t = SysCpuTimes::default();
        for f in [&mut t.user, &mut t.nice, &mut t.system, &mut t.idle, &mut t.iowait, &mut t.irq, &mut t.softirq, &mut t.steal] {
            *f = next_u64(&mut p);
        }
        glib::g_array_append_vals(out, (&t as *const SysCpuTimes).cast(), 1);
        found = true;
    }
    found as Gboolean
}

fn cpu_total(t: &SysCpuTimes) -> u64 {
    t.user.wrapping_add(t.nice).wrapping_add(t.system).wrapping_add(t.idle).wrapping_add(t.iowait).wrapping_add(t.irq).wrapping_add(t.softirq).wrapping_add(t.steal)
}

fn cpu_idle(t: &SysCpuTimes) -> u64 {
    t.idle.wrapping_add(t.iowait)
}

/// # Safety
/// `prev` and `cur` NULL or times.
#[no_mangle]
pub unsafe extern "C" fn sysstat_cpu_elapsed(prev: *const SysCpuTimes, cur: *const SysCpuTimes) -> u64 {
    if prev.is_null() || cur.is_null() {
        return 0;
    }
    let (a, b) = (cpu_total(&*prev), cpu_total(&*cur));
    if b > a {
        b - a
    } else {
        0
    }
}

/// # Safety
/// As sysstat_cpu_elapsed().
#[no_mangle]
pub unsafe extern "C" fn sysstat_cpu_percent(prev: *const SysCpuTimes, cur: *const SysCpuTimes) -> c_double {
    let elapsed = sysstat_cpu_elapsed(prev, cur);
    if elapsed == 0 {
        return 0.0;
    }
    let (i0, i1) = (cpu_idle(&*prev), cpu_idle(&*cur));
    let idle = if i1 > i0 { i1 - i0 } else { 0 }.min(elapsed);
    100.0 * (elapsed - idle) as f64 / elapsed as f64
}

/// # Safety
/// `text` NULL or a C string, `out` NULL or a location.
#[no_mangle]
pub unsafe extern "C" fn sysstat_parse_meminfo(text: *const c_char, out: *mut SysMemInfo) -> Gboolean {
    if text.is_null() || out.is_null() {
        return 0;
    }
    let o = &mut *out;
    *o = SysMemInfo::default();
    let (mut have_total, mut have_avail) = (false, false);
    let mut sreclaimable = 0u64;
    for l in lines(text) {
        let b = l.as_bytes();
        let Some(colon) = b.iter().position(|&c| c == b':') else { continue };
        let mut p = l.as_ptr().add(colon + 1);
        let v = next_u64(&mut p).wrapping_mul(1024); // kB
        match &b[..colon] {
            b"MemTotal" => {
                o.total = v;
                have_total = true;
            }
            b"MemFree" => o.free = v,
            b"MemAvailable" => {
                o.available = v;
                have_avail = true;
            }
            b"Buffers" => o.buffers = v,
            b"Cached" => o.cached = v,
            b"SReclaimable" => sreclaimable = v,
            b"SwapTotal" => o.swap_total = v,
            b"SwapFree" => o.swap_free = v,
            _ => {}
        }
    }
    o.cached = o.cached.wrapping_add(sreclaimable);
    if !have_avail {
        o.available = o.total.min(o.free.wrapping_add(o.buffers).wrapping_add(o.cached));
    }
    have_total as Gboolean
}

/// # Safety
/// `mem` NULL or memory figures.
#[no_mangle]
pub unsafe extern "C" fn sysstat_mem_used(mem: *const SysMemInfo) -> u64 {
    if mem.is_null() || (*mem).available > (*mem).total {
        return 0;
    }
    (*mem).total - (*mem).available
}

/// # Safety
/// `text` NULL or a C string, the others NULL or locations (load: 3).
#[no_mangle]
pub unsafe extern "C" fn sysstat_parse_loadavg(text: *const c_char, load: *mut c_double, running: *mut c_uint, total: *mut c_uint) -> Gboolean {
    if text.is_null() {
        return 0;
    }
    let mut p = text;
    for i in 0..3 {
        let mut end: *mut c_char = null_mut();
        let v = glib::g_ascii_strtod(p, &mut end);
        if end.cast_const() == p {
            return 0;
        }
        if !load.is_null() {
            *load.add(i) = v;
        }
        p = end;
    }
    let mut q = p;
    let r = next_u64(&mut q) as c_uint;
    let mut t = 0;
    if at(q) == b'/' {
        q = q.add(1);
        t = next_u64(&mut q) as c_uint;
    }
    if !running.is_null() {
        *running = r;
    }
    if !total.is_null() {
        *total = t;
    }
    1
}

// ---------------------------------------------------------------------------
// Network and disks
// ---------------------------------------------------------------------------

/// # Safety
/// `dev` NULL or a SysNetDev.
#[no_mangle]
pub unsafe extern "C" fn sysstat_net_dev_free(dev: *mut c_void) {
    let d = dev.cast::<SysNetDev>();
    if d.is_null() {
        return;
    }
    glib::g_free((*d).name.cast());
    glib::g_free(d.cast());
}

unsafe fn new0<T>() -> *mut T {
    glib::g_malloc0(std::mem::size_of::<T>()).cast()
}

/// # Safety
/// `text` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn sysstat_parse_netdev(text: *const c_char) -> *mut GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(sysstat_net_dev_free));
    if text.is_null() {
        return out;
    }
    for l in lines(text) {
        let b = l.as_bytes();
        let Some(colon) = b.iter().position(|&c| c == b':') else { continue }; // the two header lines
        let raw = &b[..colon];
        let start = raw.iter().position(|&c| !ascii_space(c)).unwrap_or(raw.len());
        let end = raw.iter().rposition(|&c| !ascii_space(c)).map_or(start, |e| e + 1);
        let name = &raw[start..end];
        if name.is_empty() || name.contains(&b'|') || name == b"lo" {
            continue;
        }
        let mut p = l.as_ptr().add(colon + 1);
        let d = new0::<SysNetDev>();
        (*d).name = glib::strdup(name);
        (*d).rx_bytes = next_u64(&mut p);
        for _ in 0..7 {
            next_u64(&mut p); // packets errs drop fifo frame compressed multicast
        }
        (*d).tx_bytes = next_u64(&mut p);
        glib::g_ptr_array_add(out, d.cast());
    }
    out
}

/// # Safety
/// `dev` NULL or a SysDiskDev.
#[no_mangle]
pub unsafe extern "C" fn sysstat_disk_dev_free(dev: *mut c_void) {
    let d = dev.cast::<SysDiskDev>();
    if d.is_null() {
        return;
    }
    glib::g_free((*d).name.cast());
    glib::g_free(d.cast());
}

fn keep_default_name(name: &[u8]) -> bool {
    !name.starts_with(b"loop") && !name.starts_with(b"ram")
}

unsafe extern "C" fn keep_default(name: *const c_char, _data: *mut c_void) -> Gboolean {
    keep_default_name(CStr::from_ptr(name).to_bytes()) as Gboolean
}

/// # Safety
/// `text` NULL or a C string, `keep` NULL or a function taking `data`.
#[no_mangle]
pub unsafe extern "C" fn sysstat_parse_diskstats(text: *const c_char, keep: Option<KeepFn>, data: *mut c_void) -> *mut GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(sysstat_disk_dev_free));
    if text.is_null() {
        return out;
    }
    let keep = keep.unwrap_or(keep_default);
    for l in lines(text) {
        let mut p = l.as_ptr();
        next_u64(&mut p); // major
        next_u64(&mut p); // minor
        while blank(at(p)) {
            p = p.add(1);
        }
        let mut name_end = p;
        while at(name_end) != 0 && !blank(at(name_end)) {
            name_end = name_end.add(1);
        }
        if name_end == p {
            continue;
        }
        let name = glib::strdup(std::slice::from_raw_parts(p.cast::<u8>(), name_end.offset_from(p) as usize));
        if keep(name, data) == 0 {
            glib::g_free(name.cast());
            continue;
        }
        p = name_end;
        let d = new0::<SysDiskDev>();
        (*d).name = name;
        next_u64(&mut p); // reads completed
        next_u64(&mut p); // reads merged
        (*d).read_sectors = next_u64(&mut p);
        next_u64(&mut p); // ms reading
        next_u64(&mut p); // writes completed
        next_u64(&mut p); // writes merged
        (*d).write_sectors = next_u64(&mut p);
        next_u64(&mut p); // ms writing
        next_u64(&mut p); // I/Os in progress
        (*d).io_ms = next_u64(&mut p);
        glib::g_ptr_array_add(out, d.cast());
    }
    out
}

// ---------------------------------------------------------------------------
// Mounts
// ---------------------------------------------------------------------------

/// # Safety
/// `mount` NULL or a SysMount.
#[no_mangle]
pub unsafe extern "C" fn sysstat_mount_free(mount: *mut c_void) {
    let m = mount.cast::<SysMount>();
    if m.is_null() {
        return;
    }
    glib::g_free((*m).device.cast());
    glib::g_free((*m).mount_point.cast());
    glib::g_free((*m).fs_type.cast());
    glib::g_free(m.cast());
}

/// A field of /proc/self/mounts: octal escapes (\040 for a space) decoded;
/// cut at a NUL as the C string it was
fn unescape_field(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let c = |k: usize| s.get(i + k).copied().unwrap_or(0);
        if c(0) == b'\\' && (b'0'..=b'3').contains(&c(1)) && (b'0'..=b'7').contains(&c(2)) && (b'0'..=b'7').contains(&c(3)) {
            out.push((c(1) - b'0') * 64 + (c(2) - b'0') * 8 + (c(3) - b'0'));
            i += 4;
        } else {
            out.push(c(0));
            i += 1;
        }
    }
    if let Some(n) = out.iter().position(|&b| b == 0) {
        out.truncate(n);
    }
    out
}

/// # Safety
/// `text` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn sysstat_parse_mounts(text: *const c_char) -> *mut GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(sysstat_mount_free));
    if text.is_null() {
        return out;
    }
    let mut seen: HashSet<(u8, Vec<u8>)> = HashSet::new();
    for l in CStr::from_ptr(text).to_bytes().split(|&b| b == b'\n') {
        // g_strsplit_set(line, " \t", 4): no field for an empty line
        if l.is_empty() {
            continue;
        }
        let f: Vec<&[u8]> = l.splitn(4, |&c| c == b' ' || c == b'\t').collect();
        if f.len() < 3 || f[0].first() != Some(&b'/') || f[2] == b"squashfs" {
            continue;
        }
        let dev = unescape_field(f[0]);
        let dir = unescape_field(f[1]);
        let (dk, mk) = ((b'd', dev.clone()), (b'm', dir.clone()));
        if seen.contains(&dk) || seen.contains(&mk) {
            continue;
        }
        seen.insert(dk);
        seen.insert(mk);
        let m = new0::<SysMount>();
        (*m).device = glib::strdup(&dev);
        (*m).mount_point = glib::strdup(&dir);
        (*m).fs_type = glib::strdup(f[2]);
        glib::g_ptr_array_add(out, m.cast());
    }
    out
}

/// # Safety
/// `mount` NULL or a SysMount.
#[no_mangle]
pub unsafe extern "C" fn sysstat_mount_fill(mount: *mut SysMount) -> Gboolean {
    if mount.is_null() || (*mount).mount_point.is_null() {
        return 0;
    }
    #[cfg(unix)]
    {
        let mut st: libc::statvfs = std::mem::zeroed();
        if libc::statvfs((*mount).mount_point, &mut st) != 0 {
            return 0;
        }
        let unit = if st.f_frsize != 0 { st.f_frsize as u64 } else { st.f_bsize as u64 };
        (*mount).total = (st.f_blocks as u64).wrapping_mul(unit);
        (*mount).avail = (st.f_bavail as u64).wrapping_mul(unit);
        let free_bytes = (st.f_bfree as u64).wrapping_mul(unit);
        (*mount).used = if (*mount).total > free_bytes { (*mount).total - free_bytes } else { 0 };
        1
    }
    #[cfg(not(unix))]
    0
}

// ---------------------------------------------------------------------------
// Processes
// ---------------------------------------------------------------------------

/// # Safety
/// `proc_` NULL or a SysProc.
#[no_mangle]
pub unsafe extern "C" fn sysstat_proc_free(proc_: *mut c_void) {
    let p = proc_.cast::<SysProc>();
    if p.is_null() {
        return;
    }
    glib::g_free((*p).name.cast());
    glib::g_free((*p).user.cast());
    glib::g_free(p.cast());
}

/// # Safety
/// `text` NULL or a C string, `out` NULL or a SysProc.
#[no_mangle]
pub unsafe extern "C" fn sysstat_parse_pid_stat(text: *const c_char, out: *mut SysProc) -> Gboolean {
    if text.is_null() || out.is_null() {
        return 0;
    }
    let b = CStr::from_ptr(text).to_bytes();
    let (Some(open), Some(close)) = (b.iter().position(|&c| c == b'('), b.iter().rposition(|&c| c == b')')) else {
        return 0;
    };
    if close < open {
        return 0;
    }
    let mut p = text;
    let pid = next_u64(&mut p) as c_int;
    if pid <= 0 {
        return 0;
    }
    let name = glib::strdup(&glib::make_valid(&b[open + 1..close]));
    let mut p = text.add(close + 1);
    while blank(at(p)) {
        p = p.add(1);
    }
    let state = if at(p) != 0 { *p } else { b'?' as c_char };
    if at(p) != 0 {
        p = p.add(1);
    }
    // Fields after the state, numbered as in proc(5): ppid is 4
    let (mut utime, mut stime, mut threads, mut rss) = (0u64, 0u64, 0u64, 0u64);
    for field in 4..=24 {
        while blank(at(p)) {
            p = p.add(1);
        }
        if at(p) == 0 {
            break;
        }
        let mut end: *mut c_char = null_mut();
        let v = g_ascii_strtoll(p, &mut end, 10);
        if end.cast_const() == p {
            break;
        }
        p = end;
        let u = if v > 0 { v as u64 } else { 0 };
        match field {
            14 => utime = u,
            15 => stime = u,
            20 => threads = u,
            24 => rss = u,
            _ => {}
        }
    }
    let o = &mut *out;
    glib::g_free(o.name.cast());
    o.pid = pid;
    o.name = name;
    o.state = state;
    o.cpu_ticks = utime.wrapping_add(stime);
    o.threads = threads as c_uint;
    o.rss_pages = rss;
    1
}

/// User names by uid, shared by the worker threads
static USER_NAMES: Mutex<Option<HashMap<u32, Vec<u8>>>> = Mutex::new(None);

fn user_name(uid: u32) -> *mut c_char {
    let mut names = USER_NAMES.lock().unwrap_or_else(|e| e.into_inner());
    let names = names.get_or_insert_with(HashMap::new);
    if let Some(known) = names.get(&uid) {
        return glib::strdup(known);
    }
    let name = passwd_name(uid).unwrap_or_else(|| uid.to_string().into_bytes());
    names.insert(uid, name.clone());
    glib::strdup(&name)
}

/// The account name of uid (getpwuid_r() with the C's 1 KiB buffer)
#[cfg(unix)]
fn passwd_name(uid: u32) -> Option<Vec<u8>> {
    // SAFETY: getpwuid_r() into our buffer
    unsafe {
        let mut pw: libc::passwd = std::mem::zeroed();
        let mut res: *mut libc::passwd = null_mut();
        let mut buf = [0 as c_char; 1024];
        if libc::getpwuid_r(uid as libc::uid_t, &mut pw, buf.as_mut_ptr(), buf.len(), &mut res) == 0 && !res.is_null() && !(*res).pw_name.is_null() {
            return Some(glib::make_valid(CStr::from_ptr((*res).pw_name).to_bytes()));
        }
    }
    None
}

#[cfg(not(unix))]
fn passwd_name(_uid: u32) -> Option<Vec<u8>> {
    None
}

fn all_digits(s: &[u8]) -> bool {
    !s.is_empty() && s.iter().all(u8::is_ascii_digit)
}

/// g_build_filename(a, b)
unsafe fn build(a: &CStr, b: &CStr) -> CString {
    let p = g_build_filename(a.as_ptr(), b.as_ptr(), std::ptr::null::<c_char>());
    let s = CStr::from_ptr(p).to_owned();
    glib::g_free(p.cast());
    s
}

/// The text of a file, as the C string g_file_get_contents() gave
unsafe fn get_contents(path: &CStr) -> Option<CString> {
    let mut text: *mut c_char = null_mut();
    if g_file_get_contents(path.as_ptr(), &mut text, null_mut(), null_mut()) == 0 {
        return None;
    }
    let s = CStr::from_ptr(text).to_owned();
    glib::g_free(text.cast());
    Some(s)
}

/// The names of a folder (g_dir_open(), in its order)
fn dir_names(path: &CStr) -> Option<Vec<Vec<u8>>> {
    let rd = std::fs::read_dir(glib::path_from_bytes(path.to_bytes())).ok()?;
    Some(rd.filter_map(|e| e.ok()).map(|e| glib::path_bytes(std::path::Path::new(&e.file_name())).into_owned()).collect())
}

fn proc_root_or_default(proc_root: *const c_char) -> CString {
    // SAFETY: NULL or a C string
    unsafe { glib::cstr(proc_root) }.map_or_else(|| c"/proc".to_owned(), glib::cstring)
}

/// # Safety
/// `proc_root` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn sysstat_read_procs(proc_root: *const c_char) -> *mut GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(sysstat_proc_free));
    let root = proc_root_or_default(proc_root);
    let Some(names) = dir_names(&root) else { return out };
    for entry in names {
        if !all_digits(&entry) {
            continue;
        }
        let pid_dir = build(&root, &glib::cstring(&entry));
        let stat_path = build(&pid_dir, c"stat");
        if let Some(text) = get_contents(&stat_path) {
            let p = new0::<SysProc>();
            if sysstat_parse_pid_stat(text.as_ptr(), p) != 0 {
                if let Ok(md) = std::fs::metadata(glib::path_from_bytes(pid_dir.to_bytes())) {
                    (*p).uid = file_uid(&md);
                }
                (*p).user = user_name((*p).uid);
                glib::g_ptr_array_add(out, p.cast());
            } else {
                sysstat_proc_free(p.cast());
            }
        }
    }
    out
}

#[cfg(unix)]
fn file_uid(md: &std::fs::Metadata) -> u32 {
    std::os::unix::fs::MetadataExt::uid(md)
}

#[cfg(not(unix))]
fn file_uid(_md: &std::fs::Metadata) -> u32 {
    0
}

unsafe fn read_file(root: &CStr, name: &CStr) -> Option<CString> {
    get_contents(&build(root, name))
}

fn is_dir(path: &[u8]) -> bool {
    std::fs::metadata(glib::path_from_bytes(path)).is_ok_and(|m| m.is_dir())
}

/// # Safety
/// `proc_root` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn sysstat_available(proc_root: *const c_char) -> Gboolean {
    let path = build(&proc_root_or_default(proc_root), c"stat");
    std::fs::metadata(glib::path_from_bytes(path.to_bytes())).is_ok_and(|m| m.is_file()) as Gboolean
}

/// A whole physical disk of /sys/block: not a loop or ram device, and not
/// built on other devices (device mapper, RAID), whose I/O is already
/// counted on the disks under it
unsafe extern "C" fn keep_sys_block(name: *const c_char, _data: *mut c_void) -> Gboolean {
    let n = CStr::from_ptr(name);
    if !keep_default_name(n.to_bytes()) {
        return 0;
    }
    let dir = build(c"/sys/block", n);
    let mut keep = is_dir(dir.to_bytes());
    if keep {
        let slaves = build(&dir, c"slaves");
        if let Some(names) = dir_names(&slaves) {
            if !names.is_empty() {
                keep = false;
            }
        }
    }
    keep as Gboolean
}

/// # Safety
/// `proc_root` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn sysstat_sample(proc_root: *const c_char, flags: c_int) -> *mut SysSample {
    let real = proc_root.is_null() || CStr::from_ptr(proc_root) == c"/proc";
    let root = proc_root_or_default(proc_root);
    let s = new0::<SysSample>();
    (*s).time_us = g_get_monotonic_time();
    (*s).cpu = glib::g_array_new(0, 1, std::mem::size_of::<SysCpuTimes>() as u32);
    (*s).core_percent = glib::g_array_new(0, 1, std::mem::size_of::<f64>() as u32);
    let text_ptr = |t: &Option<CString>| t.as_ref().map_or(std::ptr::null(), |t| t.as_ptr());

    let text = read_file(&root, c"stat");
    sysstat_parse_cpu(text_ptr(&text), (*s).cpu);
    let text = read_file(&root, c"meminfo");
    sysstat_parse_meminfo(text_ptr(&text), &mut (*s).mem);
    let text = read_file(&root, c"loadavg");
    sysstat_parse_loadavg(text_ptr(&text), (*s).load.as_mut_ptr(), &mut (*s).tasks_running, &mut (*s).tasks_total);
    if let Some(text) = read_file(&root, c"uptime") {
        (*s).uptime = glib::g_ascii_strtod(text.as_ptr(), null_mut());
    }
    let text = read_file(&root, c"net/dev");
    (*s).net = sysstat_parse_netdev(text_ptr(&text));
    let text = read_file(&root, c"diskstats");
    let sys_block = real && is_dir(b"/sys/block");
    (*s).disks = sysstat_parse_diskstats(text_ptr(&text), if sys_block { Some(keep_sys_block) } else { None }, null_mut());

    if flags & MOUNTS != 0 {
        let text = read_file(&root, c"self/mounts");
        (*s).mounts = sysstat_parse_mounts(text_ptr(&text));
        let mut i = 0;
        while i < (*(*s).mounts).len {
            let m = *(*(*s).mounts).pdata.add(i as usize) as *mut SysMount;
            if !real || (sysstat_mount_fill(m) != 0 && (*m).total > 0) {
                i += 1;
            } else {
                g_ptr_array_remove_index((*s).mounts, i);
            }
        }
    }
    if flags & PROCS != 0 {
        (*s).procs = sysstat_read_procs(root.as_ptr());
    }
    s
}

fn rate(prev: u64, cur: u64, seconds: f64) -> f64 {
    if cur > prev && seconds > 0.0 {
        (cur - prev) as f64 / seconds
    } else {
        0.0
    }
}

/// MIN() and MAX() of GLib
fn gmin(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

fn gmax(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// # Safety
/// `cur` NULL or a sample, `prev` NULL or one read earlier.
#[no_mangle]
pub unsafe extern "C" fn sysstat_sample_rates(cur: *mut SysSample, prev: *const SysSample) {
    if cur.is_null() {
        return;
    }
    let c = &mut *cur;
    let ncur = (*c.cpu).len;
    g_array_set_size(c.core_percent, if ncur > 0 { ncur - 1 } else { 0 });
    if prev.is_null() || (*(*prev).cpu).len == 0 || ncur == 0 {
        return;
    }
    let pv = &*prev;
    let seconds = c.time_us.wrapping_sub(pv.time_us) as f64 / USEC_PER_SEC;

    let cpu0 = glib::array_items::<SysCpuTimes>(pv.cpu);
    let cpu1 = glib::array_items::<SysCpuTimes>(c.cpu);
    let (all0, all1) = (&cpu0[0] as *const SysCpuTimes, &cpu1[0] as *const SysCpuTimes);
    c.cpu_percent = sysstat_cpu_percent(all0, all1);
    let cores = (*c.core_percent).data.cast::<f64>();
    for i in 1..cpu1.len().min(cpu0.len()) {
        *cores.add(i - 1) = sysstat_cpu_percent(&cpu0[i], &cpu1[i]);
    }

    c.net_rx_rate = 0.0;
    c.net_tx_rate = 0.0;
    let prev_net = glib::ptr_array_items::<SysNetDev>(pv.net);
    for &d in glib::ptr_array_items::<SysNetDev>(c.net) {
        let name = CStr::from_ptr((*d).name);
        if let Some(&o) = prev_net.iter().find(|&&o| CStr::from_ptr((*o).name) == name) {
            c.net_rx_rate += rate((*o).rx_bytes, (*d).rx_bytes, seconds);
            c.net_tx_rate += rate((*o).tx_bytes, (*d).tx_bytes, seconds);
        }
    }

    c.disk_read_rate = 0.0;
    c.disk_write_rate = 0.0;
    c.disk_busy = 0.0;
    let prev_disks = glib::ptr_array_items::<SysDiskDev>(pv.disks);
    for &d in glib::ptr_array_items::<SysDiskDev>(c.disks) {
        let name = CStr::from_ptr((*d).name);
        if let Some(&o) = prev_disks.iter().find(|&&o| CStr::from_ptr((*o).name) == name) {
            c.disk_read_rate += rate((*o).read_sectors, (*d).read_sectors, seconds) * SECTOR_BYTES;
            c.disk_write_rate += rate((*o).write_sectors, (*d).write_sectors, seconds) * SECTOR_BYTES;
            let busy = rate((*o).io_ms, (*d).io_ms, seconds) / 10.0; // ms per s -> %
            c.disk_busy = gmax(c.disk_busy, gmin(busy, 100.0));
        }
    }

    // Processes: their share of one CPU over the time all CPUs ran
    if !c.procs.is_null() && !pv.procs.is_null() {
        let ncpu = if ncur > 1 { ncur - 1 } else { 1 };
        let elapsed = sysstat_cpu_elapsed(all0, all1);
        let mut before: HashMap<c_int, *mut SysProc> = HashMap::new();
        for &p in glib::ptr_array_items::<SysProc>(pv.procs) {
            before.insert((*p).pid, p);
        }
        for &p in glib::ptr_array_items::<SysProc>(c.procs) {
            (*p).cpu_percent = 0.0;
            let Some(&o) = before.get(&(*p).pid) else { continue };
            if elapsed == 0 || (*p).cpu_ticks < (*o).cpu_ticks {
                continue;
            }
            (*p).cpu_percent = 100.0 * ((*p).cpu_ticks - (*o).cpu_ticks) as f64 * ncpu as f64 / elapsed as f64;
        }
    }
}

/// # Safety
/// `sample` NULL or a sample, not used after.
#[no_mangle]
pub unsafe extern "C" fn sysstat_sample_free(sample: *mut SysSample) {
    if sample.is_null() {
        return;
    }
    let s = &mut *sample;
    g_array_unref(s.cpu);
    g_array_unref(s.core_percent);
    for a in [s.net, s.disks, s.mounts, s.procs] {
        if !a.is_null() {
            glib::g_ptr_array_unref(a);
        }
    }
    glib::g_free(sample.cast());
}

/// Size of a memory page, for rss_pages
#[no_mangle]
pub extern "C" fn sysstat_page_size() -> u64 {
    #[cfg(unix)]
    {
        // SAFETY: sysconf() has no precondition
        let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if size > 0 {
            return size as u64;
        }
    }
    4096
}
