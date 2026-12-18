//! System statistics of Linux from /proc (core/sysstat.rs): the parsers
//! of the /proc files, the readers of a /proc root, a whole snapshot and
//! the rates between two of them. The numbers are read as GLib's
//! g_ascii_strto*() read them, as the C did.

use crate::glib;
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_double, c_int, c_uint, CStr, CString};
use std::ptr::null_mut;
use std::sync::Mutex;

const SECTOR_BYTES: f64 = 512.0;
const USEC_PER_SEC: f64 = gtk4::glib::ffi::G_USEC_PER_SEC as f64;
pub const PROCS: c_int = 1 << 0;
pub const MOUNTS: c_int = 1 << 1;

/// SysCpuTimes: cumulated CPU times of /proc/stat, in clock ticks
#[derive(Clone, Copy, Debug, Default, PartialEq)]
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
#[derive(Clone, Copy, Debug, Default, PartialEq)]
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
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SysNetDev {
    pub name: CString,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
}

/// SysDiskDev
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SysDiskDev {
    pub name: CString,
    pub read_sectors: u64,
    pub write_sectors: u64,
    pub io_ms: u64,
}

/// SysMount
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SysMount {
    pub device: CString,
    pub mount_point: CString,
    pub fs_type: CString,
    pub total: u64,
    pub used: u64,
    pub avail: u64,
}

/// SysProc
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SysProc {
    pub pid: c_int,
    pub name: CString,
    pub state: c_char,
    pub cpu_ticks: u64,
    pub rss_pages: u64,
    pub threads: c_uint,
    pub uid: c_uint,
    pub user: CString,
    pub cpu_percent: c_double,
}

/// SysSample: a snapshot (mounts and procs only when asked for)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SysSample {
    pub time_us: i64,
    pub cpu: Vec<SysCpuTimes>, // all, then each CPU
    pub mem: SysMemInfo,
    pub load: [c_double; 3],
    pub tasks_running: c_uint,
    pub tasks_total: c_uint,
    pub uptime: c_double,
    pub net: Vec<SysNetDev>,
    pub disks: Vec<SysDiskDev>,
    pub mounts: Option<Vec<SysMount>>,
    pub procs: Option<Vec<SysProc>>,
    pub cpu_percent: c_double,
    pub core_percent: Vec<c_double>,
    pub net_rx_rate: c_double,
    pub net_tx_rate: c_double,
    pub disk_read_rate: c_double,
    pub disk_write_rate: c_double,
    pub disk_busy: c_double,
}

fn blank(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

/// The byte at i, 0 past the end (the NUL of the C string it was)
fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

/// The unsigned number at *p in s (g_ascii_strtoull()), which moves past it
/// and the blanks before it
fn next_u64(s: &[u8], p: &mut usize) -> u64 {
    while blank(at(s, *p)) {
        *p += 1;
    }
    let (v, read) = glib::ascii_strtoull(&s[(*p).min(s.len())..], 10);
    *p += read;
    v
}

/// The lines of text (g_strsplit(text, "\n", -1)), cut at a NUL
fn lines(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    glib::until_nul(text).split(|&b| b == b'\n')
}

/// g_ascii_isspace() (g_strstrip()): not \v
fn ascii_space(c: u8) -> bool {
    glib::is_space(c)
}

// ---------------------------------------------------------------------------
// CPU, memory, load
// ---------------------------------------------------------------------------

/// The "cpu" lines of /proc/stat added to out (all, then each CPU): false
/// when there is none
pub fn sysstat_parse_cpu(text: &[u8], out: &mut Vec<SysCpuTimes>) -> bool {
    let mut found = false;
    for l in lines(text) {
        if !l.starts_with(b"cpu") {
            continue;
        }
        let mut p = 3;
        let total = blank(at(l, p));
        if !total && !at(l, p).is_ascii_digit() {
            continue;
        }
        if total == found {
            continue; // the "cpu" line comes first, once
        }
        while at(l, p).is_ascii_digit() {
            p += 1;
        }
        let mut t = SysCpuTimes::default();
        for f in [&mut t.user, &mut t.nice, &mut t.system, &mut t.idle, &mut t.iowait, &mut t.irq, &mut t.softirq, &mut t.steal] {
            *f = next_u64(l, &mut p);
        }
        out.push(t);
        found = true;
    }
    found
}

fn cpu_total(t: &SysCpuTimes) -> u64 {
    t.user.wrapping_add(t.nice).wrapping_add(t.system).wrapping_add(t.idle).wrapping_add(t.iowait).wrapping_add(t.irq).wrapping_add(t.softirq).wrapping_add(t.steal)
}

fn cpu_idle(t: &SysCpuTimes) -> u64 {
    t.idle.wrapping_add(t.iowait)
}

/// The ticks from prev to cur
pub fn sysstat_cpu_elapsed(prev: &SysCpuTimes, cur: &SysCpuTimes) -> u64 {
    let (a, b) = (cpu_total(prev), cpu_total(cur));
    if b > a {
        b - a
    } else {
        0
    }
}

/// The busy share of the ticks from prev to cur, in percent
pub fn sysstat_cpu_percent(prev: &SysCpuTimes, cur: &SysCpuTimes) -> c_double {
    let elapsed = sysstat_cpu_elapsed(prev, cur);
    if elapsed == 0 {
        return 0.0;
    }
    let (i0, i1) = (cpu_idle(prev), cpu_idle(cur));
    let idle = if i1 > i0 { i1 - i0 } else { 0 }.min(elapsed);
    100.0 * (elapsed - idle) as f64 / elapsed as f64
}

/// /proc/meminfo into out (reset first): false without MemTotal
pub fn sysstat_parse_meminfo(text: &[u8], out: &mut SysMemInfo) -> bool {
    let o = out;
    *o = SysMemInfo::default();
    let (mut have_total, mut have_avail) = (false, false);
    let mut sreclaimable = 0u64;
    for b in lines(text) {
        let Some(colon) = b.iter().position(|&c| c == b':') else { continue };
        let mut p = colon + 1;
        let v = next_u64(b, &mut p).wrapping_mul(1024); // kB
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
    have_total
}

/// The memory in use
pub fn sysstat_mem_used(mem: &SysMemInfo) -> u64 {
    if mem.available > mem.total {
        return 0;
    }
    mem.total - mem.available
}

/// /proc/loadavg: the three loads (each set once read: some may be set
/// on a failure), the tasks running and their total
pub fn sysstat_parse_loadavg(text: &[u8], load: &mut [c_double; 3], running: &mut c_uint, total: &mut c_uint) -> bool {
    let text = glib::until_nul(text);
    let mut p = 0;
    for l in load.iter_mut() {
        let (v, read) = glib::ascii_strtod(&text[p..]);
        if read == 0 {
            return false;
        }
        *l = v;
        p += read;
    }
    let r = next_u64(text, &mut p) as c_uint;
    let mut t = 0;
    if at(text, p) == b'/' {
        p += 1;
        t = next_u64(text, &mut p) as c_uint;
    }
    *running = r;
    *total = t;
    true
}

// ---------------------------------------------------------------------------
// Network and disks
// ---------------------------------------------------------------------------

/// /proc/net/dev: the interfaces but lo
pub fn sysstat_parse_netdev(text: &[u8]) -> Vec<SysNetDev> {
    let mut out = Vec::new();
    for b in lines(text) {
        let Some(colon) = b.iter().position(|&c| c == b':') else { continue }; // the two header lines
        let raw = &b[..colon];
        let start = raw.iter().position(|&c| !ascii_space(c)).unwrap_or(raw.len());
        let end = raw.iter().rposition(|&c| !ascii_space(c)).map_or(start, |e| e + 1);
        let name = &raw[start..end];
        if name.is_empty() || name.contains(&b'|') || name == b"lo" {
            continue;
        }
        let mut p = colon + 1;
        let mut d = SysNetDev { name: glib::cstring(name), ..Default::default() };
        d.rx_bytes = next_u64(b, &mut p);
        for _ in 0..7 {
            next_u64(b, &mut p); // packets errs drop fifo frame compressed multicast
        }
        d.tx_bytes = next_u64(b, &mut p);
        out.push(d);
    }
    out
}

fn keep_default_name(name: &[u8]) -> bool {
    !name.starts_with(b"loop") && !name.starts_with(b"ram")
}

/// /proc/diskstats: the devices keep accepts (None: all but the loop and
/// ram devices)
pub fn sysstat_parse_diskstats(text: &[u8], keep: Option<&dyn Fn(&[u8]) -> bool>) -> Vec<SysDiskDev> {
    let mut out = Vec::new();
    for l in lines(text) {
        let mut p = 0;
        next_u64(l, &mut p); // major
        next_u64(l, &mut p); // minor
        while blank(at(l, p)) {
            p += 1;
        }
        let mut name_end = p;
        while at(l, name_end) != 0 && !blank(at(l, name_end)) {
            name_end += 1;
        }
        if name_end == p {
            continue;
        }
        let name = &l[p..name_end];
        if !keep.map_or_else(|| keep_default_name(name), |k| k(name)) {
            continue;
        }
        p = name_end;
        let mut d = SysDiskDev { name: glib::cstring(name), ..Default::default() };
        next_u64(l, &mut p); // reads completed
        next_u64(l, &mut p); // reads merged
        d.read_sectors = next_u64(l, &mut p);
        next_u64(l, &mut p); // ms reading
        next_u64(l, &mut p); // writes completed
        next_u64(l, &mut p); // writes merged
        d.write_sectors = next_u64(l, &mut p);
        next_u64(l, &mut p); // ms writing
        next_u64(l, &mut p); // I/Os in progress
        d.io_ms = next_u64(l, &mut p);
        out.push(d);
    }
    out
}

// ---------------------------------------------------------------------------
// Mounts
// ---------------------------------------------------------------------------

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

/// /proc/self/mounts: the devices (a path) but squashfs, each device and
/// mount point once
pub fn sysstat_parse_mounts(text: &[u8]) -> Vec<SysMount> {
    let mut out = Vec::new();
    let mut seen: HashSet<(u8, Vec<u8>)> = HashSet::new();
    for l in lines(text) {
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
        out.push(SysMount { device: glib::cstring(&dev), mount_point: glib::cstring(&dir), fs_type: glib::cstring(f[2]), ..Default::default() });
    }
    out
}

/// statvfs() of the mount point
#[cfg(unix)]
fn statvfs(path: &CStr) -> Option<libc::statvfs> {
    // SAFETY: a C string; st is written by statvfs()
    unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        (libc::statvfs(path.as_ptr(), &mut st) == 0).then_some(st)
    }
}

/// The sizes of a mount (statvfs()): false when they cannot be read
pub fn sysstat_mount_fill(mount: &mut SysMount) -> bool {
    #[cfg(unix)]
    {
        let Some(st) = statvfs(&mount.mount_point) else { return false };
        let unit = if st.f_frsize != 0 { st.f_frsize as u64 } else { st.f_bsize as u64 };
        mount.total = (st.f_blocks as u64).wrapping_mul(unit);
        mount.avail = (st.f_bavail as u64).wrapping_mul(unit);
        let free_bytes = (st.f_bfree as u64).wrapping_mul(unit);
        mount.used = if mount.total > free_bytes { mount.total - free_bytes } else { 0 };
        true
    }
    #[cfg(not(unix))]
    {
        let _ = mount;
        false
    }
}

// ---------------------------------------------------------------------------
// Processes
// ---------------------------------------------------------------------------

/// /proc/<pid>/stat into out (pid, name, state, times, threads, rss):
/// false when it is not one
pub fn sysstat_parse_pid_stat(text: &[u8], out: &mut SysProc) -> bool {
    let b = glib::until_nul(text);
    let (Some(open), Some(close)) = (b.iter().position(|&c| c == b'('), b.iter().rposition(|&c| c == b')')) else {
        return false;
    };
    if close < open {
        return false;
    }
    let mut p = 0;
    let pid = next_u64(b, &mut p) as c_int;
    if pid <= 0 {
        return false;
    }
    let name = glib::cstring(&glib::make_valid(&b[open + 1..close]));
    let mut p = close + 1;
    while blank(at(b, p)) {
        p += 1;
    }
    let state = if at(b, p) != 0 { at(b, p) as c_char } else { b'?' as c_char };
    if at(b, p) != 0 {
        p += 1;
    }
    // Fields after the state, numbered as in proc(5): ppid is 4
    let (mut utime, mut stime, mut threads, mut rss) = (0u64, 0u64, 0u64, 0u64);
    for field in 4..=24 {
        while blank(at(b, p)) {
            p += 1;
        }
        if at(b, p) == 0 {
            break;
        }
        let (v, read) = glib::ascii_strtoll(&b[p..]);
        if read == 0 {
            break;
        }
        p += read;
        let u = if v > 0 { v as u64 } else { 0 };
        match field {
            14 => utime = u,
            15 => stime = u,
            20 => threads = u,
            24 => rss = u,
            _ => {}
        }
    }
    out.pid = pid;
    out.name = name;
    out.state = state;
    out.cpu_ticks = utime.wrapping_add(stime);
    out.threads = threads as c_uint;
    out.rss_pages = rss;
    true
}

/// User names by uid, shared by the worker threads
static USER_NAMES: Mutex<Option<HashMap<u32, Vec<u8>>>> = Mutex::new(None);

fn user_name(uid: u32) -> CString {
    let mut names = USER_NAMES.lock().unwrap_or_else(|e| e.into_inner());
    let names = names.get_or_insert_with(HashMap::new);
    if let Some(known) = names.get(&uid) {
        return glib::cstring(known);
    }
    let name = passwd_name(uid).unwrap_or_else(|| uid.to_string().into_bytes());
    names.insert(uid, name.clone());
    glib::cstring(&name)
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
fn build(a: &[u8], b: &[u8]) -> Vec<u8> {
    glib::build_filename(a, b)
}

/// The text of a file, cut at a NUL as the C string g_file_get_contents()
/// gave
fn get_contents(path: &[u8]) -> Option<Vec<u8>> {
    let mut text = std::fs::read(glib::path_from_bytes(path)).ok()?;
    let len = glib::until_nul(&text).len();
    text.truncate(len);
    Some(text)
}

/// The names of a folder (g_dir_open(), in its order)
fn dir_names(path: &[u8]) -> Option<Vec<Vec<u8>>> {
    let rd = std::fs::read_dir(glib::path_from_bytes(path)).ok()?;
    Some(rd.filter_map(|e| e.ok()).map(|e| glib::path_bytes(std::path::Path::new(&e.file_name())).into_owned()).collect())
}

fn proc_root_or_default(proc_root: Option<&[u8]>) -> Vec<u8> {
    proc_root.unwrap_or(b"/proc").to_vec()
}

/// The processes of a /proc root (None: /proc)
pub fn sysstat_read_procs(proc_root: Option<&[u8]>) -> Vec<SysProc> {
    let mut out = Vec::new();
    let root = proc_root_or_default(proc_root);
    let Some(names) = dir_names(&root) else { return out };
    for entry in names {
        if !all_digits(&entry) {
            continue;
        }
        let pid_dir = build(&root, &entry);
        let stat_path = build(&pid_dir, b"stat");
        if let Some(text) = get_contents(&stat_path) {
            let mut p = SysProc::default();
            if sysstat_parse_pid_stat(&text, &mut p) {
                if let Ok(md) = std::fs::metadata(glib::path_from_bytes(&pid_dir)) {
                    p.uid = file_uid(&md);
                }
                p.user = user_name(p.uid);
                out.push(p);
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

fn read_file(root: &[u8], name: &[u8]) -> Option<Vec<u8>> {
    get_contents(&build(root, name))
}

fn is_dir(path: &[u8]) -> bool {
    std::fs::metadata(glib::path_from_bytes(path)).is_ok_and(|m| m.is_dir())
}

/// Whether a /proc root (None: /proc) has the statistics
pub fn sysstat_available(proc_root: Option<&[u8]>) -> bool {
    let path = build(&proc_root_or_default(proc_root), b"stat");
    std::fs::metadata(glib::path_from_bytes(&path)).is_ok_and(|m| m.is_file())
}

/// A whole physical disk of /sys/block: not a loop or ram device, and not
/// built on other devices (device mapper, RAID), whose I/O is already
/// counted on the disks under it
fn keep_sys_block(name: &[u8]) -> bool {
    if !keep_default_name(name) {
        return false;
    }
    let dir = build(b"/sys/block", name);
    let mut keep = is_dir(&dir);
    if keep {
        let slaves = build(&dir, b"slaves");
        if let Some(names) = dir_names(&slaves) {
            if !names.is_empty() {
                keep = false;
            }
        }
    }
    keep
}

/// A snapshot of a /proc root (None: /proc); flags: PROCS, MOUNTS
pub fn sysstat_sample(proc_root: Option<&[u8]>, flags: c_int) -> SysSample {
    let real = proc_root.is_none_or(|r| glib::until_nul(r) == b"/proc");
    let root = proc_root_or_default(proc_root);
    let mut s = SysSample { time_us: gtk4::glib::monotonic_time(), ..Default::default() };

    if let Some(text) = read_file(&root, b"stat") {
        sysstat_parse_cpu(&text, &mut s.cpu);
    }
    if let Some(text) = read_file(&root, b"meminfo") {
        sysstat_parse_meminfo(&text, &mut s.mem);
    }
    if let Some(text) = read_file(&root, b"loadavg") {
        sysstat_parse_loadavg(&text, &mut s.load, &mut s.tasks_running, &mut s.tasks_total);
    }
    if let Some(text) = read_file(&root, b"uptime") {
        s.uptime = glib::ascii_strtod(&text).0;
    }
    if let Some(text) = read_file(&root, b"net/dev") {
        s.net = sysstat_parse_netdev(&text);
    }
    let text = read_file(&root, b"diskstats");
    let sys_block = real && is_dir(b"/sys/block");
    if let Some(text) = text {
        s.disks = sysstat_parse_diskstats(&text, if sys_block { Some(&keep_sys_block) } else { None });
    }

    if flags & MOUNTS != 0 {
        let text = read_file(&root, b"self/mounts");
        let mut mounts = text.map(|t| sysstat_parse_mounts(&t)).unwrap_or_default();
        mounts.retain_mut(|m| !real || (sysstat_mount_fill(m) && m.total > 0));
        s.mounts = Some(mounts);
    }
    if flags & PROCS != 0 {
        s.procs = Some(sysstat_read_procs(Some(&root)));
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

/// The rates of cur since prev (None: the per-core array sized only)
pub fn sysstat_sample_rates(cur: &mut SysSample, prev: Option<&SysSample>) {
    let c = cur;
    let ncur = c.cpu.len();
    c.core_percent.resize(ncur.saturating_sub(1), 0.0);
    let Some(pv) = prev.filter(|p| !p.cpu.is_empty() && ncur > 0) else { return };
    let seconds = c.time_us.wrapping_sub(pv.time_us) as f64 / USEC_PER_SEC;

    let (cpu0, cpu1) = (&pv.cpu, &c.cpu);
    let (all0, all1) = (&cpu0[0], &cpu1[0]);
    c.cpu_percent = sysstat_cpu_percent(all0, all1);
    for i in 1..cpu1.len().min(cpu0.len()) {
        c.core_percent[i - 1] = sysstat_cpu_percent(&cpu0[i], &cpu1[i]);
    }

    c.net_rx_rate = 0.0;
    c.net_tx_rate = 0.0;
    for d in &c.net {
        if let Some(o) = pv.net.iter().find(|o| o.name == d.name) {
            c.net_rx_rate += rate(o.rx_bytes, d.rx_bytes, seconds);
            c.net_tx_rate += rate(o.tx_bytes, d.tx_bytes, seconds);
        }
    }

    c.disk_read_rate = 0.0;
    c.disk_write_rate = 0.0;
    c.disk_busy = 0.0;
    for d in &c.disks {
        if let Some(o) = pv.disks.iter().find(|o| o.name == d.name) {
            c.disk_read_rate += rate(o.read_sectors, d.read_sectors, seconds) * SECTOR_BYTES;
            c.disk_write_rate += rate(o.write_sectors, d.write_sectors, seconds) * SECTOR_BYTES;
            let busy = rate(o.io_ms, d.io_ms, seconds) / 10.0; // ms per s -> %
            c.disk_busy = gmax(c.disk_busy, gmin(busy, 100.0));
        }
    }

    // Processes: their share of one CPU over the time all CPUs ran
    if let (Some(procs), Some(prev_procs)) = (c.procs.as_mut(), pv.procs.as_ref()) {
        let ncpu = if ncur > 1 { ncur - 1 } else { 1 };
        let elapsed = sysstat_cpu_elapsed(&pv.cpu[0], &c.cpu[0]);
        let mut before: HashMap<c_int, &SysProc> = HashMap::new();
        for p in prev_procs {
            before.insert(p.pid, p);
        }
        for p in procs.iter_mut() {
            p.cpu_percent = 0.0;
            let Some(&o) = before.get(&p.pid) else { continue };
            if elapsed == 0 || p.cpu_ticks < o.cpu_ticks {
                continue;
            }
            p.cpu_percent = 100.0 * (p.cpu_ticks - o.cpu_ticks) as f64 * ncpu as f64 / elapsed as f64;
        }
    }
}

/// Size of a memory page, for rss_pages
pub fn sysstat_page_size() -> u64 {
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
