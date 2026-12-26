//! System statistics of this machine (core/sysstat_host.rs): /proc on
//! Linux (this file), the Win32 API on Windows (sysstat_host_windows.rs).

// The Win32 calls of the Windows module need unsafe
#![cfg_attr(not(windows), forbid(unsafe_code))]

#[cfg(not(windows))]
use super::sysstat::{
    sysstat_available, sysstat_parse_cpu, sysstat_parse_loadavg, sysstat_parse_meminfo, sysstat_sample,
};
use super::sysstat::{SysCpuTimes, SysMemInfo, SysSample};
use std::ffi::{c_double, c_int, c_uint, CString};

#[cfg(windows)]
#[path = "sysstat_host_windows.rs"]
mod windows;

#[cfg(not(windows))]
mod linux {
    use super::*;
    use crate::glib;

    /// /proc/<name> as GLib read it (cut at a NUL), None when it cannot
    fn read_proc(name: &str) -> Option<Vec<u8>> {
        std::fs::read(format!("/proc/{name}")).ok().map(|t| glib::until_nul(&t).to_vec())
    }

    pub fn available() -> bool {
        sysstat_available(None)
    }

    pub fn sample(flags: c_int) -> SysSample {
        sysstat_sample(None, flags)
    }

    pub fn cpu() -> Option<(SysCpuTimes, c_uint)> {
        let mut cpu = Vec::new();
        if !read_proc("stat").is_some_and(|text| sysstat_parse_cpu(&text, &mut cpu)) {
            return None;
        }
        let n = cpu.len() as c_uint;
        Some((cpu[0], if n > 1 { n - 1 } else { 1 }))
    }

    pub fn mem(mem: &mut SysMemInfo) -> bool {
        read_proc("meminfo").is_some_and(|text| sysstat_parse_meminfo(&text, mem))
    }

    pub fn load(load: &mut [c_double; 3]) -> bool {
        *load = [0.0; 3];
        let (mut running, mut total) = (0, 0);
        read_proc("loadavg").is_some_and(|text| sysstat_parse_loadavg(&text, load, &mut running, &mut total))
    }

    pub fn os() -> CString {
        if let Some(release) = read_proc("sys/kernel/osrelease") {
            return glib::cstring(&[&b"Linux "[..], glib::strip(&release)].concat());
        }
        let name = gtk4::glib::os_info("NAME");
        name.map_or_else(|| c"?".to_owned(), |n| glib::cstring(n.as_bytes()))
    }
}

#[cfg(not(windows))]
use linux as host;
#[cfg(windows)]
use windows as host;

/// Whether this machine's statistics can be read
pub fn sysstat_host_available() -> bool {
    host::available()
}

/// Whether the load average is known (Linux)
pub fn sysstat_host_has_load() -> bool {
    cfg!(not(windows)) && host::available()
}

/// Whether the processes have a state (Linux)
pub fn sysstat_host_has_proc_state() -> bool {
    sysstat_host_has_load()
}

/// A snapshot of this machine (may block: a worker thread)
pub fn sysstat_host_sample(flags: c_int) -> SysSample {
    host::sample(flags)
}

/// The times of all the CPUs and their number
pub fn sysstat_host_cpu() -> Option<(SysCpuTimes, c_uint)> {
    host::cpu()
}

/// The memory figures into mem: false when they cannot be read
pub fn sysstat_host_mem(mem: &mut SysMemInfo) -> bool {
    host::mem(mem)
}

/// The load averages (zeros first): false when they cannot be read
pub fn sysstat_host_load(load: &mut [c_double; 3]) -> bool {
    host::load(load)
}

/// The name of the system ("Linux 6.8.0", "Windows 11 (22631)")
pub fn sysstat_host_os() -> CString {
    host::os()
}
