//! sysstat_host: statistics of the running machine.

use crate::support::Suite;
use lookin::core::sysstat::{sysstat_mem_used, sysstat_sample_rates, SysMemInfo};
use lookin::core::sysstat_host::{
    sysstat_host_available, sysstat_host_cpu, sysstat_host_has_load, sysstat_host_load, sysstat_host_mem, sysstat_host_os,
    sysstat_host_sample,
};

pub const SUITE: Suite = Suite { name: "sysstat_host", display: false, cases: &[("os", os), ("sample", sample)], ..Suite::BASE };

// SysSampleFlags (core/sysstat.rs)
const SYSSTAT_PROCS: i32 = 1 << 0;
const SYSSTAT_MOUNTS: i32 = 1 << 1;

fn os() {
    let os = sysstat_host_os().into_string().unwrap();
    assert_ne!(os, "");
    #[cfg(windows)]
    assert!(os.starts_with("Windows"));
    #[cfg(not(windows))]
    if std::path::Path::new("/proc/sys/kernel/osrelease").is_file() {
        assert!(os.starts_with("Linux "));
    }
}

/// Two snapshots: CPUs, memory, processes with this one among them
fn sample() {
    if !sysstat_host_available() {
        crate::support::skip("no system statistics on this system");
        return;
    }
    let (_all, ncpu) = sysstat_host_cpu().expect("CPU times");
    assert!(ncpu >= 1);
    let mut mem = SysMemInfo::default();
    assert!(sysstat_host_mem(&mut mem));
    assert!(mem.total > 0);
    assert!(sysstat_mem_used(&mem) <= mem.total);
    let mut load = [0f64; 3];
    assert_eq!(sysstat_host_load(&mut load), sysstat_host_has_load());

    let a = sysstat_host_sample(SYSSTAT_PROCS | SYSSTAT_MOUNTS);
    std::thread::sleep(std::time::Duration::from_micros(50000));
    let mut b = sysstat_host_sample(SYSSTAT_PROCS | SYSSTAT_MOUNTS);
    sysstat_sample_rates(&mut b, Some(&a));
    let s = &b;
    assert_eq!(s.cpu.len(), ncpu as usize + 1);
    assert_eq!(s.core_percent.len(), ncpu as usize);
    assert!(s.cpu_percent >= 0.0);
    assert!(s.cpu_percent <= 100.0);
    assert!(s.mem.total > 0);
    assert!(s.uptime > 0.0);
    // The network and the disks are always read; the mounts when asked
    assert!(s.mounts.is_some());

    let mut me = false;
    for p in s.procs.as_ref().expect("procs") {
        // A user, its name or its uid (Windows: maybe none)
        #[cfg(not(windows))]
        assert!(!p.user.is_empty());
        if p.pid == std::process::id() as i32 {
            me = true;
        }
    }
    assert!(me);
}
