//! sysstat_remote: the command run by the local sh (this machine is a
//! Linux), and a made-up output.

use crate::support::Suite;
use lookin::core::sysstat::{sysstat_sample_rates, SysSample};
use lookin::core::sysstat_remote::{sysstat_remote_command, sysstat_remote_parse};
use std::ffi::{c_int, CStr};

pub const SUITE: Suite = Suite {
    name: "sysstat_remote",
    display: false,
    cases: &[("local_run", local_run), ("made_up", made_up)],
    ..Suite::BASE
};

// SysSampleFlags of core/sysstat.rs
const SYSSTAT_PROCS: c_int = 1 << 0;
const SYSSTAT_MOUNTS: c_int = 1 << 1;

fn run_sh(cmd: &str) -> String {
    let out = std::process::Command::new("/bin/sh").arg("-c").arg(cmd).output();
    assert!(out.is_ok());
    String::from_utf8_lossy(&out.unwrap().stdout).into_owned()
}

/// sysstat_remote_parse() of text: the sample, host, os and page size
fn parse(text: &str, flags: c_int) -> (Option<SysSample>, Option<String>, Option<String>, u64) {
    let (s, info) = sysstat_remote_parse(text.as_bytes(), flags);
    let text = |t: Option<std::ffi::CString>| t.map(|t| t.into_string().unwrap());
    (s, text(info.host), text(info.os), info.page_size)
}

fn st(s: &CStr) -> Option<&str> {
    s.to_str().ok()
}

fn local_run() {
    if !std::path::Path::new("/proc/stat").exists() {
        crate::support::skip("no /proc");
        return;
    }
    let flags = SYSSTAT_PROCS | SYSSTAT_MOUNTS;
    let cmd = sysstat_remote_command(flags).into_string().unwrap();
    let out = run_sh(&cmd);
    let (s, host, os, page) = parse(&out, flags);
    let r = s.expect("a sample");
    assert!(r.cpu.len() >= 2); // all CPUs, then each
    assert!(r.mem.total > 0);
    assert!(r.uptime > 0.0);
    assert_eq!(r.time_us, (r.uptime * 1_000_000.0) as i64);
    assert!(host.is_some());
    assert!(os.as_deref().unwrap().starts_with("Linux "));
    // SAFETY: sysconf(), getpid() and getuid() have no precondition
    let (page_size, pid, uid) = unsafe { (libc::sysconf(libc::_SC_PAGESIZE) as u64, libc::getpid(), libc::getuid()) };
    assert_eq!(page, page_size);
    let procs = r.procs.as_ref().expect("procs");
    assert!(!procs.is_empty());
    let mut found_self = false;
    for p in procs {
        if p.pid == pid {
            found_self = true;
            assert_eq!(p.uid, uid);
            assert!(!p.user.is_empty());
        }
    }
    assert!(found_self);
    for m in r.mounts.as_ref().expect("mounts") {
        // sizes read with df
        assert!(m.total > 0);
    }

    // Two readings: rates from the machine's clock
    let out2 = run_sh(&cmd);
    let (s2, _, _, _) = parse(&out2, flags);
    let mut s2 = s2.expect("a sample");
    sysstat_sample_rates(&mut s2, Some(&r));
    assert!(s2.cpu_percent >= 0.0);
    assert!(s2.cpu_percent <= 100.0);
}

const MADE_UP: &str = "@@stat\n\
cpu  10 0 10 80 0 0 0 0\n\
cpu0 10 0 10 80 0 0 0 0\n\
@@meminfo\n\
MemTotal:       2048 kB\n\
MemAvailable:   1024 kB\n\
@@loadavg\n\
0.50 0.25 0.10 2/100 1234\n\
@@uptime\n\
100.50 90.00\n\
@@netdev\n\
Inter-|   Receive\n \
face |bytes\n  \
eth0: 1000 0 0 0 0 0 0 0 2000 0 0 0 0 0 0 0\n\
@@diskstats\n   \
8       0 sda 1 0 10 0 1 0 20 0 0 5 0\n   \
8       1 sda1 1 0 10 0 1 0 20 0 0 5 0\n   \
7       0 loop0 1 0 10 0 1 0 20 0 0 5 0\n\
@@block\n\
loop0\n\
sda\n\
@@host\n\
srv\n\
@@os\n\
Linux 6.1.0\n\
@@pagesize\n\
65536\n\
@@mounts\n\
/dev/sda1 / ext4 rw 0 0\n\
/dev/sdb1 /mnt/my\\040disk ext4 rw 0 0\n\
/dev/sdc1 /gone ext4 rw 0 0\n\
@@df\n\
Filesystem     1024-blocks  Used Available Capacity Mounted on\n\
/dev/sda1           1000   400       600      40% /\n\
/dev/sdb1           2000  1000      1000      50% /mnt/my disk\n\
@@procstat\n\
1 (init) S 0 1 1 0 -1 0 0 0 0 0 5 5 0 0 20 0 1 0 1 1000 50 0\n\
42 (my prog) R 1 42 42 0 -1 0 0 0 0 0 1 2 0 0 20 0 3 0 1 1000 70 0\n\
@@procuid\n\
0 /proc/1\n\
1000 /proc/42\n\
@@passwd\n\
root:0\n\
@@end\n";

fn made_up() {
    let (s, host, os, page) = parse(MADE_UP, SYSSTAT_PROCS | SYSSTAT_MOUNTS);
    let r = s.expect("a sample");
    assert_eq!(host.as_deref(), Some("srv"));
    assert_eq!(os.as_deref(), Some("Linux 6.1.0"));
    assert_eq!(page, 65536);
    assert_eq!(r.cpu.len(), 2);
    assert_eq!(r.mem.total, 2048 * 1024);
    assert_eq!(r.load[0], 0.5);
    assert_eq!(r.time_us, 100500000);
    assert_eq!(r.net.len(), 1);
    assert_eq!(r.disks.len(), 1); // sda: not the partition, not loop0
    let mounts = r.mounts.as_ref().expect("mounts");
    assert_eq!(mounts.len(), 2); // /gone has no df line
    let m = &mounts[1];
    assert_eq!(st(&m.mount_point), Some("/mnt/my disk"));
    assert_eq!(m.total, 2000 * 1024);
    assert_eq!(m.avail, 1000 * 1024);
    let procs = r.procs.as_ref().expect("procs");
    assert_eq!(procs.len(), 2);
    let p = &procs[1];
    assert_eq!(st(&p.name), Some("my prog"));
    assert_eq!(p.uid, 1000);
    assert_eq!(st(&p.user), Some("1000")); // not in passwd
    assert_eq!(st(&procs[0].user), Some("root"));

    // Without the processes and filesystems asked
    let (s, _, _, _) = parse(MADE_UP, 0);
    let s = s.expect("a sample");
    assert!(s.procs.is_none());
    assert!(s.mounts.is_none());

    assert!(parse("ssh: connect to host srv: Connection refused\n", 0).0.is_none());
    assert!(parse("", 0).0.is_none());
}
