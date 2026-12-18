//! sysstat: /proc parsers, snapshots and rates.

use crate::support::garray::{items, ptr_item, ptr_len};
use crate::support::{borrowed, cstr, tmp_dir, Suite};
use glib::ffi::{g_array_new, g_array_set_size, g_array_unref, g_free, g_ptr_array_unref, GArray, GPtrArray};
use lookin::core::sysstat::{
    sysstat_available, sysstat_cpu_elapsed, sysstat_cpu_percent, sysstat_mem_used, sysstat_mount_fill, sysstat_parse_cpu, sysstat_parse_diskstats,
    sysstat_parse_loadavg, sysstat_parse_meminfo, sysstat_parse_mounts, sysstat_parse_netdev, sysstat_parse_pid_stat, sysstat_sample,
    sysstat_sample_free, sysstat_sample_rates, SysCpuTimes, SysDiskDev, SysMemInfo, SysMount, SysNetDev, SysProc, SysSample,
};
use std::ffi::{c_char, c_int, c_void};
use std::path::Path;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "sysstat",
    display: false,
    cases: &[
        ("cpu", cpu),
        ("meminfo", meminfo),
        ("loadavg", loadavg),
        ("netdev", netdev),
        ("diskstats", diskstats),
        ("mounts", mounts),
        ("pid_stat", pid_stat),
        ("sample", sample),
    ],
    ..Suite::BASE
};

// SysstatFlags of src/core/sysstat.h
const SYSSTAT_PROCS: c_int = 1 << 0;
const SYSSTAT_MOUNTS: c_int = 1 << 1;

const STAT_1: &str = "cpu  100 0 50 800 50 0 0 0 0 0\n\
                      cpu0 50 0 25 400 25 0 0 0 0 0\n\
                      cpu1 50 0 25 400 25 0 0 0 0 0\n\
                      intr 12345\n\
                      ctxt 999\n";
const STAT_2: &str = "cpu  200 0 100 1100 100 0 0 0 0 0\n\
                      cpu0 150 0 75 500 25 0 0 0 0 0\n\
                      cpu1 50 0 25 600 75 0 0 0 0 0\n";

fn near(a: f64, b: f64, eps: f64) {
    assert!((a - b).abs() <= eps, "{a} != {b}");
}

fn parse_cpu(text: Option<&str>, out: *mut GArray) -> bool {
    let t = text.map(cstr);
    // SAFETY: NULL or a C string; a GArray of SysCpuTimes
    unsafe { sysstat_parse_cpu(t.as_ref().map_or(null(), |t| t.as_ptr()), out.cast()) != 0 }
}

fn cpu() {
    // SAFETY: new arrays of SysCpuTimes, unreffed at the end
    let (a, b) = unsafe {
        (g_array_new(0, 1, std::mem::size_of::<SysCpuTimes>() as u32), g_array_new(0, 1, std::mem::size_of::<SysCpuTimes>() as u32))
    };
    assert!(parse_cpu(Some(STAT_1), a));
    assert!(parse_cpu(Some(STAT_2), b));
    // SAFETY: GArrays of SysCpuTimes, read while they live
    let (ta, tb): (&[SysCpuTimes], &[SysCpuTimes]) = unsafe { (items(a), items(b)) };
    assert_eq!(ta.len(), 3);
    let t = &ta[0];
    assert_eq!(t.user, 100);
    assert_eq!(t.system, 50);
    assert_eq!(t.idle, 800);
    assert_eq!(t.iowait, 50);
    // SAFETY: times of ours
    unsafe {
        // 500 ticks passed, 350 idle or waiting: 30% busy
        assert_eq!(sysstat_cpu_elapsed(t, &tb[0]), 500);
        near(sysstat_cpu_percent(t, &tb[0]), 30.0, 1e-9);
        // cpu0: 150 of 250 ticks busy; cpu1: none
        near(sysstat_cpu_percent(&ta[1], &tb[1]), 60.0, 1e-9);
        near(sysstat_cpu_percent(&ta[2], &tb[2]), 0.0, 1e-9);
        // No time passed
        assert_eq!(sysstat_cpu_percent(t, t), 0.0);
        g_array_set_size(a, 0);
    }
    assert!(!parse_cpu(Some("intr 1\n"), a));
    assert!(!parse_cpu(None, a));
    // SAFETY: the arrays of ours
    unsafe {
        g_array_unref(a);
        g_array_unref(b);
    }
}

fn parse_meminfo(text: &str, m: &mut SysMemInfo) -> bool {
    let t = cstr(text);
    // SAFETY: a C string; an output of ours
    unsafe { sysstat_parse_meminfo(t.as_ptr(), m) != 0 }
}

fn meminfo() {
    let mut m = SysMemInfo::default();
    assert!(parse_meminfo(
        "MemTotal:       16000 kB\n\
         MemFree:         2000 kB\n\
         MemAvailable:    9000 kB\n\
         Buffers:          500 kB\n\
         Cached:          5000 kB\n\
         SwapCached:       100 kB\n\
         SReclaimable:     300 kB\n\
         SwapTotal:       4000 kB\n\
         SwapFree:        3000 kB\n",
        &mut m
    ));
    assert_eq!(m.total, 16000 * 1024);
    assert_eq!(m.available, 9000 * 1024);
    assert_eq!(m.cached, 5300 * 1024); // SwapCached is not Cached
    assert_eq!(m.swap_total, 4000 * 1024);
    assert_eq!(m.swap_free, 3000 * 1024);
    // SAFETY: a SysMemInfo of ours
    assert_eq!(unsafe { sysstat_mem_used(&m) }, 7000 * 1024);

    // Old kernels: no MemAvailable
    assert!(parse_meminfo("MemTotal: 1000 kB\nMemFree: 100 kB\nBuffers: 50 kB\nCached: 200 kB\n", &mut m));
    assert_eq!(m.available, 350 * 1024);
    assert!(!parse_meminfo("MemFree: 100 kB\n", &mut m));
}

fn loadavg() {
    let mut load = [0.0f64; 3];
    let (mut running, mut total) = (0u32, 0u32);
    // SAFETY: C strings; outputs of ours (NULL allowed for the counts)
    unsafe {
        assert!(sysstat_parse_loadavg(c"0.52 1.25 2.00 3/812 45678\n".as_ptr(), load.as_mut_ptr(), &mut running, &mut total) != 0);
        near(load[0], 0.52, 1e-9);
        near(load[1], 1.25, 1e-9);
        near(load[2], 2.0, 1e-9);
        assert_eq!(running, 3);
        assert_eq!(total, 812);
        assert!(sysstat_parse_loadavg(c"".as_ptr(), load.as_mut_ptr(), null_mut(), null_mut()) == 0);
    }
}

fn s<'a>(p: *const c_char) -> Option<&'a str> {
    // SAFETY: NULL or a string of a live record
    unsafe { borrowed(p) }
}

fn netdev() {
    let text = cstr(
        "Inter-|   Receive                                                |  Transmit\n \
         face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n\
         \x20   lo:  123456     100    0    0    0     0          0         0   123456     100    0    0    0     0       0          0\n\
         \x20 eth0: 1000000    2000    0    0    0     0          0         5   500000    1500    0    0    0     0       0          0\n\
         wlan0:42 1 0 0 0 0 0 0 24 1 0 0 0 0 0 0\n",
    );
    // SAFETY: a C string; the array handed over, read then unreffed
    unsafe {
        let devs: *mut GPtrArray = sysstat_parse_netdev(text.as_ptr()).cast();
        assert_eq!(ptr_len(devs), 2);
        let d: &SysNetDev = ptr_item(devs, 0);
        assert_eq!(s(d.name), Some("eth0"));
        assert_eq!(d.rx_bytes, 1000000);
        assert_eq!(d.tx_bytes, 500000);
        let d: &SysNetDev = ptr_item(devs, 1);
        assert_eq!(s(d.name), Some("wlan0"));
        assert_eq!(d.rx_bytes, 42);
        assert_eq!(d.tx_bytes, 24);
        g_ptr_array_unref(devs);
    }
}

unsafe extern "C" fn keep_sda(name: *const c_char, data: *mut c_void) -> glib::ffi::gboolean {
    // SAFETY: data is the case's counter; name a C string
    unsafe {
        *(data as *mut c_int) += 1;
        (borrowed(name) == Some("sda")) as glib::ffi::gboolean
    }
}

fn diskstats() {
    let text = cstr(
        "   7       0 loop0 10 0 20 0 0 0 0 0 0 0 0\n   \
         8       0 sda 100 5 2000 30 50 2 1000 40 0 70 70 0 0 0 0\n   \
         8       1 sda1 90 5 1800 30 50 2 1000 40 0 60 60\n \
         259       0 nvme0n1 1 0 8 0 2 0 16 0 0 5 5\n",
    );
    // SAFETY: a C string; the arrays handed over, read then unreffed; the
    // counter outlives the call
    unsafe {
        let all: *mut GPtrArray = sysstat_parse_diskstats(text.as_ptr(), None, null_mut()).cast();
        assert_eq!(ptr_len(all), 3); // loop0 left out
        let d: &SysDiskDev = ptr_item(all, 0);
        assert_eq!(s(d.name), Some("sda"));
        assert_eq!(d.read_sectors, 2000);
        assert_eq!(d.write_sectors, 1000);
        assert_eq!(d.io_ms, 70);
        g_ptr_array_unref(all);

        let mut calls: c_int = 0;
        let some: *mut GPtrArray = sysstat_parse_diskstats(text.as_ptr(), Some(keep_sda), (&mut calls as *mut c_int).cast()).cast();
        assert_eq!(calls, 4);
        assert_eq!(ptr_len(some), 1);
        g_ptr_array_unref(some);
    }
}

fn mounts() {
    let text = cstr(
        "proc /proc proc rw 0 0\n\
         /dev/sda2 / ext4 rw,relatime 0 0\n\
         tmpfs /tmp tmpfs rw 0 0\n\
         /dev/sda1 /boot/efi vfat rw 0 0\n\
         /dev/loop3 /snap/core/1 squashfs ro 0 0\n\
         /dev/sda2 /home ext4 rw 0 0\n\
         /dev/sdb1 /media/My\\040Disk ext4 rw 0 0\n",
    );
    // SAFETY: a C string; the array handed over, read then unreffed
    unsafe {
        let m: *mut GPtrArray = sysstat_parse_mounts(text.as_ptr()).cast();
        assert_eq!(ptr_len(m), 3);
        let a: &SysMount = ptr_item(m, 0);
        assert_eq!(s(a.device), Some("/dev/sda2"));
        assert_eq!(s(a.mount_point), Some("/"));
        assert_eq!(s(a.fs_type), Some("ext4"));
        assert_eq!(s(ptr_item::<SysMount>(m, 1).mount_point), Some("/boot/efi"));
        assert_eq!(s(ptr_item::<SysMount>(m, 2).mount_point), Some("/media/My Disk"));
        g_ptr_array_unref(m);
    }

    #[cfg(unix)]
    {
        let slash = cstr("/");
        let mut root = SysMount { device: null_mut(), mount_point: slash.as_ptr().cast_mut(), fs_type: null_mut(), total: 0, used: 0, avail: 0 };
        // SAFETY: a SysMount of ours, its mount point a C string
        assert!(unsafe { sysstat_mount_fill(&mut root) } != 0);
        assert!(root.total > 0);
        assert!(root.used <= root.total);
    }
}

fn empty_proc() -> SysProc {
    SysProc { pid: 0, name: null_mut(), state: 0, cpu_ticks: 0, rss_pages: 0, threads: 0, uid: 0, user: null_mut(), cpu_percent: 0.0 }
}

fn pid_stat() {
    let mut p = empty_proc();
    // A name with a space and a parenthesis
    let text = cstr(
        "1234 (my (app) x) S 1 1234 1234 0 -1 4194560 500 0 0 0 \
         250 150 0 0 20 0 7 0 12345 100000000 2048 18446744073709551615\n",
    );
    // SAFETY: C strings; an output of ours, its name freed
    unsafe {
        assert!(sysstat_parse_pid_stat(text.as_ptr(), &mut p) != 0);
        assert_eq!(p.pid, 1234);
        assert_eq!(s(p.name), Some("my (app) x"));
        assert_eq!(p.state, b'S' as c_char);
        assert_eq!(p.cpu_ticks, 400);
        assert_eq!(p.threads, 7);
        assert_eq!(p.rss_pages, 2048);
        g_free(p.name.cast());
        assert!(sysstat_parse_pid_stat(c"garbage".as_ptr(), &mut p) == 0);
    }
}

fn write_file(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
}

fn available(root: &Path) -> bool {
    let r = cstr(root.to_str().unwrap());
    // SAFETY: a C string
    unsafe { sysstat_available(r.as_ptr()) != 0 }
}

fn take_sample(root: &Path, flags: c_int) -> *mut SysSample {
    let r = cstr(root.to_str().unwrap());
    // SAFETY: a C string; the sample handed over
    unsafe { sysstat_sample(r.as_ptr(), flags) }
}

/// A fake /proc read twice, one second apart (the times are set by hand)
fn sample() {
    let root = tmp_dir("sysstat_XXXXXX");
    assert!(!available(&root));
    write_file(&root, "stat", STAT_1);
    write_file(&root, "meminfo", "MemTotal: 1000 kB\nMemAvailable: 400 kB\n");
    write_file(&root, "loadavg", "1.00 0.50 0.25 2/100 1\n");
    write_file(&root, "uptime", "3600.5 7000.0\n");
    write_file(&root, "net/dev", "h\nh\neth0: 1000 0 0 0 0 0 0 0 2000 0 0 0 0 0 0 0\n");
    write_file(&root, "diskstats", "8 0 sda 0 0 100 0 0 0 200 0 0 100 0\n");
    write_file(&root, "self/mounts", "/dev/sda1 / ext4 rw 0 0\n");
    write_file(&root, "42/stat", "42 (worker) R 1 42 42 0 -1 0 0 0 0 0 10 10 0 0 20 0 3 0 1 1 10\n");
    write_file(&root, "self/stat", "1 (not a pid dir) S 0\n");
    assert!(available(&root));

    let a = take_sample(&root, SYSSTAT_PROCS | SYSSTAT_MOUNTS);
    // SAFETY: samples of ours, read and freed at the end
    unsafe {
        sysstat_sample_rates(a, null());
        let sa = &*a;
        assert_eq!((*sa.cpu).len, 3);
        assert_eq!((*sa.core_percent).len, 2);
        assert_eq!(sa.cpu_percent, 0.0);
        assert_eq!(sa.mem.total, 1000 * 1024);
        near(sa.load[0], 1.0, 1e-9);
        assert_eq!(sa.tasks_total, 100);
        near(sa.uptime, 3600.5, 1e-9);
        assert_eq!(ptr_len(sa.net.cast()), 1);
        assert_eq!(ptr_len(sa.disks.cast()), 1);
        assert_eq!(ptr_len(sa.mounts.cast()), 1);
        assert_eq!(ptr_len(sa.procs.cast()), 1);
        let p: &SysProc = ptr_item(sa.procs.cast(), 0);
        assert_eq!(p.pid, 42);
        assert_eq!(s(p.name), Some("worker"));
        assert!(!p.user.is_null());
    }

    write_file(&root, "stat", STAT_2);
    write_file(&root, "net/dev", "h\nh\neth0: 3000 0 0 0 0 0 0 0 2500 0 0 0 0 0 0 0\n");
    write_file(&root, "diskstats", "8 0 sda 0 0 300 0 0 0 600 0 0 600 0\n");
    write_file(&root, "42/stat", "42 (worker) R 1 42 42 0 -1 0 0 0 0 0 110 60 0 0 20 0 3 0 1 1 10\n");
    let b = take_sample(&root, SYSSTAT_PROCS);
    // SAFETY: as above
    unsafe {
        (*b).time_us = (*a).time_us + 2 * 1_000_000;
        sysstat_sample_rates(b, a);
        let sb = &*b;
        assert!(sb.mounts.is_null());
        near(sb.cpu_percent, 30.0, 1e-9);
        near(items::<f64>(sb.core_percent.cast())[0], 60.0, 1e-9);
        near(sb.net_rx_rate, 1000.0, 1e-9);
        near(sb.net_tx_rate, 250.0, 1e-9);
        near(sb.disk_read_rate, 100.0 * 512.0, 1e-9);
        near(sb.disk_write_rate, 200.0 * 512.0, 1e-9);
        near(sb.disk_busy, 25.0, 1e-9);
        // 150 ticks of 500 on 2 CPUs: 60% of one CPU
        let p: &SysProc = ptr_item(sb.procs.cast(), 0);
        near(p.cpu_percent, 60.0, 1e-9);

        sysstat_sample_free(a);
        sysstat_sample_free(b);
    }
    std::fs::remove_dir_all(&root).unwrap();
}
