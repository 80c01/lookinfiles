//! sysstat_host: statistics of the running machine.

use crate::support::{owned, Suite};
use lookin::core::sysstat::{sysstat_mem_used, sysstat_sample_free, sysstat_sample_rates, SysCpuTimes, SysMemInfo, SysProc};
use lookin::core::sysstat_host::{
    sysstat_host_available, sysstat_host_cpu, sysstat_host_has_load, sysstat_host_load, sysstat_host_mem, sysstat_host_os,
    sysstat_host_sample,
};

pub const SUITE: Suite = Suite { name: "sysstat_host", display: false, cases: &[("os", os), ("sample", sample)], ..Suite::BASE };

// SysSampleFlags (src/core/sysstat.h)
const SYSSTAT_PROCS: i32 = 1 << 0;
const SYSSTAT_MOUNTS: i32 = 1 << 1;

fn os() {
    // SAFETY: a string handed over
    let os = unsafe { owned(sysstat_host_os()) };
    assert!(os.is_some());
    let os = os.unwrap();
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
    if sysstat_host_available() == 0 {
        crate::support::skip("no system statistics on this system");
        return;
    }
    // SAFETY: plain data, zeroes valid
    let mut all: SysCpuTimes = unsafe { std::mem::zeroed() };
    let mut ncpu = 0u32;
    // SAFETY: valid pointers
    assert!(unsafe { sysstat_host_cpu(&mut all, &mut ncpu) } != 0);
    assert!(ncpu >= 1);
    // SAFETY: plain data, zeroes valid
    let mut mem: SysMemInfo = unsafe { std::mem::zeroed() };
    // SAFETY: a valid pointer
    assert!(unsafe { sysstat_host_mem(&mut mem) } != 0);
    assert!(mem.total > 0);
    // SAFETY: a valid pointer
    assert!(unsafe { sysstat_mem_used(&mem) } <= mem.total);
    let mut load = [0f64; 3];
    // SAFETY: room for 3
    assert_eq!(unsafe { sysstat_host_load(load.as_mut_ptr()) }, sysstat_host_has_load());

    // SAFETY: samples handed over, freed once; their arrays read while alive
    unsafe {
        let a = sysstat_host_sample(SYSSTAT_PROCS | SYSSTAT_MOUNTS);
        std::thread::sleep(std::time::Duration::from_micros(50000));
        let b = sysstat_host_sample(SYSSTAT_PROCS | SYSSTAT_MOUNTS);
        sysstat_sample_rates(b, a);
        let s = &*b;
        assert_eq!((*s.cpu.cast::<glib::ffi::GArray>()).len, ncpu + 1);
        assert_eq!((*s.core_percent.cast::<glib::ffi::GArray>()).len, ncpu);
        assert!(s.cpu_percent >= 0.0);
        assert!(s.cpu_percent <= 100.0);
        assert!(s.mem.total > 0);
        assert!(s.uptime > 0.0);
        assert!(!s.net.is_null());
        assert!(!s.disks.is_null());
        assert!(!s.mounts.is_null());

        let mut me = false;
        let procs = &*s.procs.cast::<glib::ffi::GPtrArray>();
        for i in 0..procs.len as usize {
            let p = &*(*procs.pdata.add(i) as *const SysProc);
            assert!(!p.name.is_null());
            assert!(!p.user.is_null());
            if p.pid == std::process::id() as i32 {
                me = true;
            }
        }
        assert!(me);
        sysstat_sample_free(a);
        sysstat_sample_free(b);
    }
}
