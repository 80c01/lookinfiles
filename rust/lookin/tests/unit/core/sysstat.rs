//! sysstat: /proc parsers, snapshots and rates.

use crate::support::utf8::AsUtf8;
use crate::support::{tmp_dir, Suite};
use lookin::core::sysstat::{
    sysstat_available, sysstat_cpu_elapsed, sysstat_cpu_percent, sysstat_mem_used, sysstat_mount_fill,
    sysstat_parse_cpu, sysstat_parse_diskstats, sysstat_parse_loadavg, sysstat_parse_meminfo, sysstat_parse_mounts,
    sysstat_parse_netdev, sysstat_parse_pid_stat, sysstat_sample, sysstat_sample_rates, SysCpuTimes, SysMemInfo,
    SysMount, SysProc, SysSample,
};
use std::ffi::c_char;
use std::path::Path;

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

// SysstatFlags of core/sysstat.rs
const SYSSTAT_PROCS: i32 = 1 << 0;
const SYSSTAT_MOUNTS: i32 = 1 << 1;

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

/// sysstat_parse_cpu() (None: no text, as NULL was)
fn parse_cpu(text: Option<&str>, out: &mut Vec<SysCpuTimes>) -> bool {
    text.is_some_and(|t| sysstat_parse_cpu(t.as_bytes(), out))
}

fn cpu() {
    let (mut a, mut b) = (Vec::new(), Vec::new());
    assert!(parse_cpu(Some(STAT_1), &mut a));
    assert!(parse_cpu(Some(STAT_2), &mut b));
    let (ta, tb) = (&a, &b);
    assert_eq!(ta.len(), 3);
    let t = &ta[0];
    assert_eq!(t.user, 100);
    assert_eq!(t.system, 50);
    assert_eq!(t.idle, 800);
    assert_eq!(t.iowait, 50);
    // 500 ticks passed, 350 idle or waiting: 30% busy
    assert_eq!(sysstat_cpu_elapsed(t, &tb[0]), 500);
    near(sysstat_cpu_percent(t, &tb[0]), 30.0, 1e-9);
    // cpu0: 150 of 250 ticks busy; cpu1: none
    near(sysstat_cpu_percent(&ta[1], &tb[1]), 60.0, 1e-9);
    near(sysstat_cpu_percent(&ta[2], &tb[2]), 0.0, 1e-9);
    // No time passed
    assert_eq!(sysstat_cpu_percent(t, t), 0.0);
    a.clear();
    assert!(!parse_cpu(Some("intr 1\n"), &mut a));
    assert!(!parse_cpu(None, &mut a));
    assert!(a.is_empty());
}

fn parse_meminfo(text: &str, m: &mut SysMemInfo) -> bool {
    sysstat_parse_meminfo(text.as_bytes(), m)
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
    assert_eq!(sysstat_mem_used(&m), 7000 * 1024);

    // Old kernels: no MemAvailable
    assert!(parse_meminfo("MemTotal: 1000 kB\nMemFree: 100 kB\nBuffers: 50 kB\nCached: 200 kB\n", &mut m));
    assert_eq!(m.available, 350 * 1024);
    assert!(!parse_meminfo("MemFree: 100 kB\n", &mut m));
}

fn loadavg() {
    let mut load = [0.0f64; 3];
    let (mut running, mut total) = (0u32, 0u32);
    assert!(sysstat_parse_loadavg(b"0.52 1.25 2.00 3/812 45678\n", &mut load, &mut running, &mut total));
    near(load[0], 0.52, 1e-9);
    near(load[1], 1.25, 1e-9);
    near(load[2], 2.0, 1e-9);
    assert_eq!(running, 3);
    assert_eq!(total, 812);
    assert!(!sysstat_parse_loadavg(b"", &mut load, &mut running, &mut total));
}

fn s<T: AsUtf8 + ?Sized>(p: &T) -> Option<&str> {
    p.as_utf8()
}

fn netdev() {
    let text =
        "Inter-|   Receive                                                |  Transmit\n \
         face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n\
         \x20   lo:  123456     100    0    0    0     0          0         0   123456     100    0    0    0     0       0          0\n\
         \x20 eth0: 1000000    2000    0    0    0     0          0         5   500000    1500    0    0    0     0       0          0\n\
         wlan0:42 1 0 0 0 0 0 0 24 1 0 0 0 0 0 0\n";
    let devs = sysstat_parse_netdev(text.as_bytes());
    assert_eq!(devs.len(), 2);
    let d = &devs[0];
    assert_eq!(s(&d.name), Some("eth0"));
    assert_eq!(d.rx_bytes, 1000000);
    assert_eq!(d.tx_bytes, 500000);
    let d = &devs[1];
    assert_eq!(s(&d.name), Some("wlan0"));
    assert_eq!(d.rx_bytes, 42);
    assert_eq!(d.tx_bytes, 24);
}

fn diskstats() {
    let text = "   7       0 loop0 10 0 20 0 0 0 0 0 0 0 0\n   \
         8       0 sda 100 5 2000 30 50 2 1000 40 0 70 70 0 0 0 0\n   \
         8       1 sda1 90 5 1800 30 50 2 1000 40 0 60 60\n \
         259       0 nvme0n1 1 0 8 0 2 0 16 0 0 5 5\n";
    let all = sysstat_parse_diskstats(text.as_bytes(), None);
    assert_eq!(all.len(), 3); // loop0 left out
    let d = &all[0];
    assert_eq!(s(&d.name), Some("sda"));
    assert_eq!(d.read_sectors, 2000);
    assert_eq!(d.write_sectors, 1000);
    assert_eq!(d.io_ms, 70);

    let calls = std::cell::Cell::new(0);
    let keep_sda = |name: &[u8]| {
        calls.set(calls.get() + 1);
        name == b"sda"
    };
    let some = sysstat_parse_diskstats(text.as_bytes(), Some(&keep_sda));
    assert_eq!(calls.get(), 4);
    assert_eq!(some.len(), 1);
}

fn mounts() {
    let text = "proc /proc proc rw 0 0\n\
         /dev/sda2 / ext4 rw,relatime 0 0\n\
         tmpfs /tmp tmpfs rw 0 0\n\
         /dev/sda1 /boot/efi vfat rw 0 0\n\
         /dev/loop3 /snap/core/1 squashfs ro 0 0\n\
         /dev/sda2 /home ext4 rw 0 0\n\
         /dev/sdb1 /media/My\\040Disk ext4 rw 0 0\n";
    let m = sysstat_parse_mounts(text.as_bytes());
    assert_eq!(m.len(), 3);
    let a = &m[0];
    assert_eq!(s(&a.device), Some("/dev/sda2"));
    assert_eq!(s(&a.mount_point), Some("/"));
    assert_eq!(s(&a.fs_type), Some("ext4"));
    assert_eq!(s(&m[1].mount_point), Some("/boot/efi"));
    assert_eq!(s(&m[2].mount_point), Some("/media/My Disk"));

    #[cfg(unix)]
    {
        let mut root = SysMount { mount_point: c"/".to_owned(), ..Default::default() };
        assert!(sysstat_mount_fill(&mut root));
        assert!(root.total > 0);
        assert!(root.used <= root.total);
    }
}

fn pid_stat() {
    let mut p = SysProc::default();
    // A name with a space and a parenthesis
    let text = "1234 (my (app) x) S 1 1234 1234 0 -1 4194560 500 0 0 0 \
         250 150 0 0 20 0 7 0 12345 100000000 2048 18446744073709551615\n";
    assert!(sysstat_parse_pid_stat(text.as_bytes(), &mut p));
    assert_eq!(p.pid, 1234);
    assert_eq!(s(&p.name), Some("my (app) x"));
    assert_eq!(p.state, b'S' as c_char);
    assert_eq!(p.cpu_ticks, 400);
    assert_eq!(p.threads, 7);
    assert_eq!(p.rss_pages, 2048);
    assert!(!sysstat_parse_pid_stat(b"garbage", &mut p));
}

fn write_file(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
}

fn available(root: &Path) -> bool {
    sysstat_available(Some(root.to_str().unwrap().as_bytes()))
}

fn take_sample(root: &Path, flags: i32) -> SysSample {
    sysstat_sample(Some(root.to_str().unwrap().as_bytes()), flags)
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

    let mut a = take_sample(&root, SYSSTAT_PROCS | SYSSTAT_MOUNTS);
    sysstat_sample_rates(&mut a, None);
    let sa = &a;
    assert_eq!(sa.cpu.len(), 3);
    assert_eq!(sa.core_percent.len(), 2);
    assert_eq!(sa.cpu_percent, 0.0);
    assert_eq!(sa.mem.total, 1000 * 1024);
    near(sa.load[0], 1.0, 1e-9);
    assert_eq!(sa.tasks_total, 100);
    near(sa.uptime, 3600.5, 1e-9);
    assert_eq!(sa.net.len(), 1);
    assert_eq!(sa.disks.len(), 1);
    assert_eq!(sa.mounts.as_ref().map(Vec::len), Some(1));
    let procs = sa.procs.as_ref().expect("procs");
    assert_eq!(procs.len(), 1);
    let p = &procs[0];
    assert_eq!(p.pid, 42);
    assert_eq!(s(&p.name), Some("worker"));
    // A user, its name or its uid
    assert!(!p.user.is_empty());

    write_file(&root, "stat", STAT_2);
    write_file(&root, "net/dev", "h\nh\neth0: 3000 0 0 0 0 0 0 0 2500 0 0 0 0 0 0 0\n");
    write_file(&root, "diskstats", "8 0 sda 0 0 300 0 0 0 600 0 0 600 0\n");
    write_file(&root, "42/stat", "42 (worker) R 1 42 42 0 -1 0 0 0 0 0 110 60 0 0 20 0 3 0 1 1 10\n");
    let mut b = take_sample(&root, SYSSTAT_PROCS);
    b.time_us = a.time_us + 2 * 1_000_000;
    sysstat_sample_rates(&mut b, Some(&a));
    let sb = &b;
    assert!(sb.mounts.is_none());
    near(sb.cpu_percent, 30.0, 1e-9);
    near(sb.core_percent[0], 60.0, 1e-9);
    near(sb.net_rx_rate, 1000.0, 1e-9);
    near(sb.net_tx_rate, 250.0, 1e-9);
    near(sb.disk_read_rate, 100.0 * 512.0, 1e-9);
    near(sb.disk_write_rate, 200.0 * 512.0, 1e-9);
    near(sb.disk_busy, 25.0, 1e-9);
    // 150 ticks of 500 on 2 CPUs: 60% of one CPU
    let p = &sb.procs.as_ref().expect("procs")[0];
    near(p.cpu_percent, 60.0, 1e-9);
    std::fs::remove_dir_all(&root).unwrap();
}
