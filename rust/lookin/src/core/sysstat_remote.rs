//! System statistics of a remote Linux machine (core/sysstat_remote.rs)

#![forbid(unsafe_code)]

use crate::core::sysstat::SysParts;
use crate::core::sysstat::*;
use crate::glib::{self};
use std::collections::{HashMap, HashSet};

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

/// The shell command reading the statistics (flags: PROCS, MOUNTS)
pub fn sysstat_remote_command(flags: SysParts) -> String {
    let mounts = if flags.contains(SysParts::MOUNTS) { MOUNTS_CMD } else { "" };
    let procs = if flags.contains(SysParts::PROCS) { PROCS_CMD } else { "" };
    format!("{BASE}{mounts}{procs}echo @@end")
}

/// The sections of the output: name -> text
fn sections(text: &[u8]) -> HashMap<Vec<u8>, String> {
    let mut out = HashMap::new();
    let mut name: Option<Vec<u8>> = None;
    let mut start = 0;
    let mut p = 0;
    while p < text.len() {
        let nl = text[p..].iter().position(|&c| c == b'\n').map(|i| p + i);
        let end = nl.unwrap_or(text.len());
        if end - p > 2 && text[p] == b'@' && text[p + 1] == b'@' {
            if let Some(n) = name.take() {
                out.insert(n, glib::lossy(&text[start..p]));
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
        out.insert(n, glib::lossy(&text[start..]));
    }
    out
}

/// The text of a section, None when missing
fn section<'a>(sec: &'a HashMap<Vec<u8>, String>, name: &[u8]) -> Option<&'a [u8]> {
    sec.get(name).map(|s| s.as_bytes())
}

/// First line of a section, trimmed (None when missing or blank)
fn first_line(sec: &HashMap<Vec<u8>, String>, name: &[u8]) -> Option<Vec<u8>> {
    let text = sec.get(name)?.as_bytes();
    let line = &text[..text.iter().position(|&c| c == b'\n').unwrap_or(text.len())];
    Some(glib::strip(line).to_vec()).filter(|l| !l.is_empty())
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
fn parse_passwd(text: Option<&[u8]>) -> HashMap<u32, Vec<u8>> {
    let mut out = HashMap::new();
    for line in lines(text) {
        let Some(colon) = line.iter().position(|&c| c == b':') else { continue };
        let uid = glib::ascii_strtoull(&line[colon + 1..], 10).0 as u32;
        out.entry(uid).or_insert_with(|| glib::until_nul(&line[..colon]).to_vec());
    }
    out
}

/// pid -> uid from "uid /proc/pid" lines
fn parse_uids(text: Option<&[u8]>) -> HashMap<i32, u32> {
    let mut out = HashMap::new();
    for line in lines(text) {
        let line = glib::until_nul(line);
        let (uid, read) = glib::ascii_strtoull(line, 10);
        if read == 0 {
            continue;
        }
        let Some(slash) = line[read..].iter().rposition(|&c| c == b'/') else { continue };
        let pid = glib::ascii_strtoll(&line[read + slash + 1..]).0 as i32;
        if pid > 0 {
            out.insert(pid, uid as u32);
        }
    }
    out
}

fn parse_procs(sec: &HashMap<Vec<u8>, String>) -> Vec<SysProc> {
    let mut out = Vec::new();
    let text = |name: &[u8]| sec.get(name).map(|s| s.as_bytes());
    let uids = parse_uids(text(b"procuid"));
    let users = parse_passwd(text(b"passwd"));
    for line in lines(text(b"procstat")) {
        if line.is_empty() {
            continue;
        }
        let mut p = SysProc::default();
        if !sysstat_parse_pid_stat(line, &mut p) {
            continue;
        }
        if let Some(&uid) = uids.get(&p.pid) {
            p.uid = uid;
        }
        p.user = match users.get(&p.uid) {
            Some(name) => crate::glib::lossy(name),
            None => crate::glib::lossy(p.uid.to_string().as_bytes()),
        };
        out.push(p);
    }
    out
}

/// What sysstat_remote_parse() read besides the sample
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RemoteInfo {
    pub host: Option<String>, // uname -n
    pub os: Option<String>,   // uname -sr
    pub page_size: u64,       // 0: unknown
}

/// The sample of the output of sysstat_remote_command() (None without the
/// CPU lines), and the machine's name, system and page size
pub fn sysstat_remote_parse(text: &[u8], flags: SysParts) -> (Option<SysSample>, RemoteInfo) {
    let sec = sections(glib::until_nul(text));
    let mut s = SysSample::default();
    if !section(&sec, b"stat").is_some_and(|t| sysstat_parse_cpu(t, &mut s.cpu)) {
        return (None, RemoteInfo::default());
    }
    if let Some(t) = section(&sec, b"meminfo") {
        sysstat_parse_meminfo(t, &mut s.mem);
    }
    if let Some(t) = section(&sec, b"loadavg") {
        sysstat_parse_loadavg(t, &mut s.load, &mut s.tasks_running, &mut s.tasks_total);
    }
    s.uptime = section(&sec, b"uptime").map_or(0.0, |up| glib::ascii_strtod(up).0);
    s.time_us = (s.uptime * 1e6) as i64; // the machine's clock
    s.net = section(&sec, b"netdev").map(sysstat_parse_netdev).unwrap_or_default();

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
    if let Some(diskstats) = section(&sec, b"diskstats") {
        let keep_listed = |name: &[u8]| disks.as_ref().is_some_and(|d| d.contains(name));
        s.disks = sysstat_parse_diskstats(diskstats, if disks.is_some() { Some(&keep_listed) } else { None });
    }

    if flags.contains(SysParts::MOUNTS) {
        let mut mounts = section(&sec, b"mounts").map(sysstat_parse_mounts).unwrap_or_default();
        let df = parse_df(section(&sec, b"df"));
        // A mount without its sizes is dropped, as statvfs() failing here
        mounts.retain_mut(|m| match df.get(m.mount_point.to_bytes()).filter(|sz| sz[0] > 0) {
            Some(sizes) => {
                m.total = sizes[0];
                m.used = sizes[1];
                m.avail = sizes[2];
                true
            }
            None => false,
        });
        s.mounts = Some(mounts);
    }
    if flags.contains(SysParts::PROCS) {
        s.procs = Some(parse_procs(&sec));
    }

    let line = |name: &[u8]| first_line(&sec, name).map(|l| glib::lossy(&l));
    let info = RemoteInfo {
        host: line(b"host"),
        os: line(b"os"),
        page_size: first_line(&sec, b"pagesize").map_or(0, |p| glib::ascii_strtoull(&p, 10).0),
    };
    (Some(s), info)
}
