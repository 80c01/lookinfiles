//! sysstat_remote: the command run by the local sh (this machine is a
//! Linux), and a made-up output.

use crate::support::garray::{ptr_item, ptr_len};
use crate::support::{borrowed, cstr, owned, Suite};
use lookin::core::sysstat::{sysstat_sample_free, sysstat_sample_rates, SysMount, SysProc, SysSample};
use lookin::core::sysstat_remote::{sysstat_remote_command, sysstat_remote_parse};
use std::ffi::{c_char, c_int};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "sysstat_remote",
    display: false,
    cases: &[("local_run", local_run), ("made_up", made_up)],
    ..Suite::BASE
};

// SysSampleFlags of src/core/sysstat.h
const SYSSTAT_PROCS: c_int = 1 << 0;
const SYSSTAT_MOUNTS: c_int = 1 << 1;

fn run_sh(cmd: &str) -> String {
    let out = std::process::Command::new("/bin/sh").arg("-c").arg(cmd).output();
    assert!(out.is_ok());
    String::from_utf8_lossy(&out.unwrap().stdout).into_owned()
}

/// sysstat_remote_parse() of text; host, os and page asked when wanted
fn parse(text: &str, flags: c_int, want: bool) -> (*mut SysSample, Option<String>, Option<String>, u64) {
    let t = cstr(text);
    let (mut host, mut os, mut page): (*mut c_char, *mut c_char, u64) = (null_mut(), null_mut(), 0);
    // SAFETY: a C string; outputs of ours or NULL; the strings handed over
    unsafe {
        let s = if want {
            sysstat_remote_parse(t.as_ptr(), flags, &mut host, &mut os, &mut page)
        } else {
            sysstat_remote_parse(t.as_ptr(), flags, null_mut(), null_mut(), null_mut())
        };
        (s, owned(host), owned(os), page)
    }
}

fn local_run() {
    if !std::path::Path::new("/proc/stat").exists() {
        crate::support::skip("no /proc");
        return;
    }
    let flags = SYSSTAT_PROCS | SYSSTAT_MOUNTS;
    // SAFETY: the command handed over
    let cmd = unsafe { owned(sysstat_remote_command(flags)) }.unwrap();
    let out = run_sh(&cmd);
    let (s, host, os, page) = parse(&out, flags, true);
    assert!(!s.is_null());
    // SAFETY: the samples parsed, freed at the end
    unsafe {
        let r = &*s;
        assert!((*r.cpu).len >= 2); // all CPUs, then each
        assert!(r.mem.total > 0);
        assert!(r.uptime > 0.0);
        assert_eq!(r.time_us, (r.uptime * 1_000_000.0) as i64);
        assert!(host.is_some());
        assert!(os.as_deref().unwrap().starts_with("Linux "));
        assert_eq!(page, libc::sysconf(libc::_SC_PAGESIZE) as u64);
        assert!(!r.procs.is_null());
        assert!(ptr_len(r.procs.cast()) > 0);
        let mut found_self = false;
        for i in 0..ptr_len(r.procs.cast()) {
            let p: &SysProc = ptr_item(r.procs.cast(), i);
            if p.pid == libc::getpid() {
                found_self = true;
                assert_eq!(p.uid, libc::getuid());
                assert!(!p.user.is_null());
            }
        }
        assert!(found_self);
        assert!(!r.mounts.is_null()); // sizes read with df
        for i in 0..ptr_len(r.mounts.cast()) {
            let m: &SysMount = ptr_item(r.mounts.cast(), i);
            assert!(m.total > 0);
        }

        // Two readings: rates from the machine's clock
        let out2 = run_sh(&cmd);
        let (s2, _, _, _) = parse(&out2, flags, false);
        sysstat_sample_rates(s2, s);
        assert!((*s2).cpu_percent >= 0.0);
        assert!((*s2).cpu_percent <= 100.0);
        sysstat_sample_free(s2);

        sysstat_sample_free(s);
    }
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
    let (s, host, os, page) = parse(MADE_UP, SYSSTAT_PROCS | SYSSTAT_MOUNTS, true);
    assert!(!s.is_null());
    // SAFETY: the samples parsed, freed in the case
    unsafe {
        let r = &*s;
        assert_eq!(host.as_deref(), Some("srv"));
        assert_eq!(os.as_deref(), Some("Linux 6.1.0"));
        assert_eq!(page, 65536);
        assert_eq!((*r.cpu).len, 2);
        assert_eq!(r.mem.total, 2048 * 1024);
        assert_eq!(r.load[0], 0.5);
        assert_eq!(r.time_us, 100500000);
        assert_eq!(ptr_len(r.net.cast()), 1);
        assert_eq!(ptr_len(r.disks.cast()), 1); // sda: not the partition, not loop0
        assert_eq!(ptr_len(r.mounts.cast()), 2); // /gone has no df line
        let m: &SysMount = ptr_item(r.mounts.cast(), 1);
        assert_eq!(borrowed(m.mount_point), Some("/mnt/my disk"));
        assert_eq!(m.total, 2000 * 1024);
        assert_eq!(m.avail, 1000 * 1024);
        assert_eq!(ptr_len(r.procs.cast()), 2);
        let p: &SysProc = ptr_item(r.procs.cast(), 1);
        assert_eq!(borrowed(p.name), Some("my prog"));
        assert_eq!(p.uid, 1000);
        assert_eq!(borrowed(p.user), Some("1000")); // not in passwd
        assert_eq!(borrowed(ptr_item::<SysProc>(r.procs.cast(), 0).user), Some("root"));
        sysstat_sample_free(s);
    }

    // Without the processes and filesystems asked
    let (s, _, _, _) = parse(MADE_UP, 0, false);
    // SAFETY: the samples parsed, freed here
    unsafe {
        assert!((*s).procs.is_null());
        assert!((*s).mounts.is_null());
        sysstat_sample_free(s);
    }

    assert!(parse("ssh: connect to host srv: Connection refused\n", 0, false).0.is_null());
    assert!(parse("", 0, false).0.is_null());
}
