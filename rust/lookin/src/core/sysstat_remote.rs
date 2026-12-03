//! System statistics of a remote Linux machine (src/core/sysstat_remote.h)

use crate::capi::sysstat::*;
use crate::glib::{self, cstr, cstring, strdup, Gboolean};
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_double, c_int, c_uint, c_void, CString};
use std::ptr::null_mut;

/// POSIX sh with the Linux /proc; errors (a process gone, a missing file)
/// are dropped. df goes under timeout(1) when there is one: a hung network
/// mount must not hold the reading forever.
const BASE: &str = concat!(
    "exec 2>/dev/null; LC_ALL=C; export LC_ALL; ",
    "echo @@stat; cat /proc/stat; ",
    "echo @@meminfo; cat /proc/meminfo; ",
    "echo @@loadavg; cat /proc/loadavg; ",
    "echo @@uptime; cat /proc/uptime; ",
    "echo @@netdev; cat /proc/net/dev; ",
    "echo @@diskstats; cat /proc/diskstats; ",
    "echo @@block; for d in /sys/block/*; do [ -n \"$(ls -A \"$d/slaves\")\" ] || echo \"${d##*/}\"; done; ",
    "echo @@host; uname -n; ",
    "echo @@os; uname -sr; ",
    "echo @@pagesize; getconf PAGESIZE; ",
);
const MOUNTS_CMD: &str = concat!(
    "echo @@mounts; cat /proc/self/mounts; ",
    "echo @@df; if command -v timeout >/dev/null; then timeout 5 df -kP; else df -kP; fi; ",
);
const PROCS_CMD: &str = concat!(
    "echo @@procstat; cat /proc/[0-9]*/stat; ",
    "echo @@procuid; stat -c '%u %n' /proc/[0-9]*; ",
    "echo @@passwd; cut -d: -f1,3 /etc/passwd; ",
);

#[no_mangle]
pub extern "C" fn sysstat_remote_command(flags: c_int) -> *mut c_char {
    let mounts = if flags & MOUNTS != 0 { MOUNTS_CMD } else { "" };
    let procs = if flags & PROCS != 0 { PROCS_CMD } else { "" };
    strdup(format!("{BASE}{mounts}{procs}echo @@end").as_bytes())
}

/// The sections of the output: name -> text
fn sections(text: &[u8]) -> HashMap<Vec<u8>, CString> {
    let mut out = HashMap::new();
    let mut name: Option<Vec<u8>> = None;
    let mut start = 0;
    let mut p = 0;
    while p < text.len() {
        let nl = text[p..].iter().position(|&c| c == b'\n').map(|i| p + i);
        let end = nl.unwrap_or(text.len());
        if end - p > 2 && text[p] == b'@' && text[p + 1] == b'@' {
            if let Some(n) = name.take() {
                out.insert(n, cstring(&text[start..p]));
            }
            name = Some(glib::strip(&text[p + 2..end]).to_vec());
            start = nl.map_or(end, |n| n + 1);
        }
        p = match nl {
            Some(n) => n + 1,
            None => text.len(),
        };
    }
    if let Some(n) = name {
        out.insert(n, cstring(&text[start..]));
    }
    out
}

/// The text of a section, NULL when missing
fn section(sec: &HashMap<Vec<u8>, CString>, name: &[u8]) -> *const c_char {
    sec.get(name).map_or(std::ptr::null(), |s| s.as_ptr())
}

/// First line of a section, trimmed (None when missing or blank)
fn first_line(sec: &HashMap<Vec<u8>, CString>, name: &[u8]) -> Option<Vec<u8>> {
    let text = sec.get(name)?.as_bytes();
    let line = &text[..text.iter().position(|&c| c == b'\n').unwrap_or(text.len())];
    Some(glib::strip(line).to_vec()).filter(|l| !l.is_empty())
}

unsafe extern "C" fn keep_listed(name: *const c_char, data: *mut c_void) -> Gboolean {
    let disks = &*(data as *const HashSet<Vec<u8>>);
    cstr(name).is_some_and(|n| disks.contains(n)) as Gboolean
}

fn lines(text: Option<&[u8]>) -> impl Iterator<Item = &[u8]> {
    text.unwrap_or_default().split(|&c| c == b'\n')
}

/// "df -kP" lines: mount point -> the sizes (bytes)
fn parse_df(text: Option<&[u8]>) -> HashMap<Vec<u8>, [u64; 3]> {
    let mut out = HashMap::new();
    for line in lines(text).skip(1) {
        // [0]: the header
        let mut p = 0;
        let mut v = [0u64; 3];
        let mut ok = true;
        let blank = |c: u8| c == b' ' || c == b'\t';
        for field in 0..5 {
            // device, total, used, available, capacity
            while p < line.len() && blank(line[p]) {
                p += 1;
            }
            let word = p;
            while p < line.len() && !blank(line[p]) {
                p += 1;
            }
            ok = p > word;
            if !ok {
                break;
            }
            if (1..=3).contains(&field) {
                v[field - 1] = glib::ascii_strtoull(&line[word..], 10).0;
            }
        }
        while p < line.len() && blank(line[p]) {
            p += 1;
        }
        if !ok || p == line.len() {
            continue;
        }
        let sizes = v.map(|x| x.wrapping_mul(1024));
        out.insert(line[p..].to_vec(), sizes); // the mount point may hold spaces
    }
    out
}

/// uid -> user name from "name:uid" lines (the first one of a uid)
fn parse_passwd(text: Option<&[u8]>) -> HashMap<c_uint, Vec<u8>> {
    let mut out = HashMap::new();
    for line in lines(text) {
        let Some(colon) = line.iter().position(|&c| c == b':') else { continue };
        let uid = glib::ascii_strtoull(&line[colon + 1..], 10).0 as c_uint;
        out.entry(uid).or_insert_with(|| glib::until_nul(&line[..colon]).to_vec());
    }
    out
}

/// pid -> uid from "uid /proc/pid" lines
fn parse_uids(text: Option<&[u8]>) -> HashMap<c_int, c_uint> {
    let mut out = HashMap::new();
    for line in lines(text) {
        let line = glib::until_nul(line);
        let (uid, read) = glib::ascii_strtoull(line, 10);
        if read == 0 {
            continue;
        }
        let Some(slash) = line[read..].iter().rposition(|&c| c == b'/') else { continue };
        let pid = glib::ascii_strtoll(&line[read + slash + 1..]).0 as c_int;
        if pid > 0 {
            out.insert(pid, uid as c_uint);
        }
    }
    out
}

unsafe fn parse_procs(sec: &HashMap<Vec<u8>, CString>) -> *mut glib::GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(sysstat_proc_free));
    let text = |name: &[u8]| sec.get(name).map(|s| s.as_bytes());
    let uids = parse_uids(text(b"procuid"));
    let users = parse_passwd(text(b"passwd"));
    for line in lines(text(b"procstat")) {
        if line.is_empty() {
            continue;
        }
        let p = glib::g_malloc0(std::mem::size_of::<SysProc>()) as *mut SysProc;
        let l = cstring(line);
        if sysstat_parse_pid_stat(l.as_ptr(), p) == 0 {
            sysstat_proc_free(p.cast());
            continue;
        }
        if let Some(&uid) = uids.get(&(*p).pid) {
            (*p).uid = uid;
        }
        (*p).user = match users.get(&(*p).uid) {
            Some(name) => strdup(name),
            None => strdup((*p).uid.to_string().as_bytes()),
        };
        glib::g_ptr_array_add(out, p.cast());
    }
    out
}

extern "C" {
    fn g_ascii_strtod(nptr: *const c_char, endptr: *mut *mut c_char) -> c_double;
    fn g_ptr_array_remove_index(array: *mut glib::GPtrArray, index: c_uint) -> *mut c_void;
}

/// # Safety
/// `text` is NULL or a C string; host, os and page_size NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn sysstat_remote_parse(text: *const c_char, flags: c_int, host: *mut *mut c_char, os: *mut *mut c_char, page_size: *mut u64) -> *mut SysSample {
    if !host.is_null() {
        *host = null_mut();
    }
    if !os.is_null() {
        *os = null_mut();
    }
    if !page_size.is_null() {
        *page_size = 0;
    }
    let sec = sections(cstr(text).unwrap_or_default());
    let s = glib::g_malloc0(std::mem::size_of::<SysSample>()) as *mut SysSample;
    (*s).cpu = glib::g_array_new(0, 1, std::mem::size_of::<SysCpuTimes>() as u32);
    (*s).core_percent = glib::g_array_new(0, 1, std::mem::size_of::<c_double>() as u32);
    if sysstat_parse_cpu(section(&sec, b"stat"), (*s).cpu) == 0 {
        sysstat_sample_free(s);
        return null_mut();
    }
    sysstat_parse_meminfo(section(&sec, b"meminfo"), &mut (*s).mem);
    sysstat_parse_loadavg(section(&sec, b"loadavg"), (*s).load.as_mut_ptr(), &mut (*s).tasks_running, &mut (*s).tasks_total);
    let up = section(&sec, b"uptime");
    (*s).uptime = if up.is_null() { 0.0 } else { g_ascii_strtod(up, null_mut()) };
    (*s).time_us = ((*s).uptime * 1e6) as i64; // the machine's clock
    (*s).net = sysstat_parse_netdev(section(&sec, b"netdev"));

    // Whole disks: those of /sys/block without slaves (as sysstat_sample())
    let disks: Option<HashSet<Vec<u8>>> = sec.get(&b"block"[..]).map(|block| {
        block
            .as_bytes()
            .split(|&c| c == b'\n')
            .map(glib::strip)
            .filter(|n| !n.is_empty() && !n.starts_with(b"loop") && !n.starts_with(b"ram"))
            .map(<[u8]>::to_vec)
            .collect()
    });
    let diskstats = section(&sec, b"diskstats");
    (*s).disks = match &disks {
        Some(d) => sysstat_parse_diskstats(diskstats, Some(keep_listed), d as *const _ as *mut c_void),
        None => sysstat_parse_diskstats(diskstats, None, null_mut()),
    };

    if flags & MOUNTS != 0 {
        (*s).mounts = sysstat_parse_mounts(section(&sec, b"mounts"));
        let df = parse_df(sec.get(&b"df"[..]).map(|t| t.as_bytes()));
        let mut i = 0;
        while i < (*(*s).mounts).len {
            let m = *(*(*s).mounts).pdata.add(i as usize) as *mut SysMount;
            match cstr((*m).mount_point).and_then(|mp| df.get(mp)).filter(|sz| sz[0] > 0) {
                Some(sizes) => {
                    (*m).total = sizes[0];
                    (*m).used = sizes[1];
                    (*m).avail = sizes[2];
                    i += 1;
                }
                None => {
                    g_ptr_array_remove_index((*s).mounts, i); // as statvfs() failing here
                }
            }
        }
    }
    if flags & PROCS != 0 {
        (*s).procs = parse_procs(&sec);
    }

    let line = |name: &[u8]| first_line(&sec, name).map_or(null_mut(), |l| strdup(&l));
    if !host.is_null() {
        *host = line(b"host");
    }
    if !os.is_null() {
        *os = line(b"os");
    }
    if !page_size.is_null() {
        *page_size = first_line(&sec, b"pagesize").map_or(0, |p| glib::ascii_strtoull(&p, 10).0);
    }
    s
}
