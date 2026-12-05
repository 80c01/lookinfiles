//! System statistics of this machine (src/core/sysstat_host.h): /proc on
//! Linux (this file), the Win32 API on Windows (sysstat_host_windows.rs).

#[cfg(not(windows))]
use super::sysstat::{sysstat_available, sysstat_parse_cpu, sysstat_parse_loadavg, sysstat_parse_meminfo, sysstat_sample};
use super::sysstat::{SysCpuTimes, SysMemInfo, SysSample};
use crate::glib::{self, Gboolean};
use std::ffi::{c_char, c_double, c_int, c_uint};

#[cfg(windows)]
#[path = "sysstat_host_windows.rs"]
mod windows;

#[cfg(not(windows))]
mod linux {
    use super::*;
    use std::ffi::{c_void, CStr};
    use std::ptr::null_mut;

    extern "C" {
        fn g_file_get_contents(filename: *const c_char, contents: *mut *mut c_char, length: *mut usize, error: *mut *mut c_void) -> Gboolean;
        fn g_get_os_info(key: *const c_char) -> *mut c_char;
        fn g_array_unref(array: *mut glib::GArray);
    }

    /// /proc/<name> as GLib read it (NULL when it cannot), freed by the caller
    unsafe fn read_proc(name: &str) -> *mut c_char {
        let path = glib::cstring(format!("/proc/{name}").as_bytes());
        let mut text: *mut c_char = null_mut();
        if g_file_get_contents(path.as_ptr(), &mut text, null_mut(), null_mut()) == 0 {
            return null_mut();
        }
        text
    }

    pub fn available() -> bool {
        // SAFETY: NULL is the default root
        unsafe { sysstat_available(std::ptr::null()) != 0 }
    }

    pub unsafe fn sample(flags: c_int) -> *mut SysSample {
        sysstat_sample(std::ptr::null(), flags)
    }

    pub unsafe fn cpu(all: *mut SysCpuTimes, ncpu: *mut c_uint) -> bool {
        let text = read_proc("stat");
        let cpu = glib::g_array_new(0, 1, std::mem::size_of::<SysCpuTimes>() as u32);
        let ok = sysstat_parse_cpu(text, cpu) != 0;
        glib::g_free(text.cast());
        if ok {
            *all = glib::array_items::<SysCpuTimes>(cpu)[0];
            *ncpu = if (*cpu).len > 1 { (*cpu).len - 1 } else { 1 };
        }
        g_array_unref(cpu);
        ok
    }

    pub unsafe fn mem(mem: *mut SysMemInfo) -> bool {
        let text = read_proc("meminfo");
        let ok = sysstat_parse_meminfo(text, mem) != 0;
        glib::g_free(text.cast());
        ok
    }

    pub unsafe fn load(load: *mut c_double) -> bool {
        for i in 0..3 {
            *load.add(i) = 0.0;
        }
        let text = read_proc("loadavg");
        let ok = sysstat_parse_loadavg(text, load, null_mut(), null_mut()) != 0;
        glib::g_free(text.cast());
        ok
    }

    pub unsafe fn os() -> *mut c_char {
        let release = read_proc("sys/kernel/osrelease");
        if !release.is_null() {
            let r = glib::strip(CStr::from_ptr(release).to_bytes()).to_vec();
            glib::g_free(release.cast());
            return glib::strdup(&[&b"Linux "[..], &r].concat());
        }
        let name = g_get_os_info(c"NAME".as_ptr());
        if name.is_null() {
            glib::strdup(b"?")
        } else {
            name
        }
    }
}

#[cfg(not(windows))]
use linux as host;
#[cfg(windows)]
use windows as host;

/// TRUE when this machine's statistics can be read
#[no_mangle]
pub extern "C" fn sysstat_host_available() -> Gboolean {
    host::available() as Gboolean
}

/// TRUE when the load average is known (Linux)
#[no_mangle]
pub extern "C" fn sysstat_host_has_load() -> Gboolean {
    (cfg!(not(windows)) && host::available()) as Gboolean
}

/// TRUE when the processes have a state (Linux)
#[no_mangle]
pub extern "C" fn sysstat_host_has_proc_state() -> Gboolean {
    sysstat_host_has_load()
}

/// # Safety
/// No precondition (may block: a worker thread).
#[no_mangle]
pub unsafe extern "C" fn sysstat_host_sample(flags: c_int) -> *mut SysSample {
    host::sample(flags)
}

/// # Safety
/// `all` and `ncpu` locations.
#[no_mangle]
pub unsafe extern "C" fn sysstat_host_cpu(all: *mut SysCpuTimes, ncpu: *mut c_uint) -> Gboolean {
    host::cpu(all, ncpu) as Gboolean
}

/// # Safety
/// `mem` a location.
#[no_mangle]
pub unsafe extern "C" fn sysstat_host_mem(mem: *mut SysMemInfo) -> Gboolean {
    host::mem(mem) as Gboolean
}

/// # Safety
/// `load` 3 doubles.
#[no_mangle]
pub unsafe extern "C" fn sysstat_host_load(load: *mut c_double) -> Gboolean {
    host::load(load) as Gboolean
}

/// # Safety
/// No precondition; the result is freed by the caller.
#[no_mangle]
pub unsafe extern "C" fn sysstat_host_os() -> *mut c_char {
    host::os()
}
