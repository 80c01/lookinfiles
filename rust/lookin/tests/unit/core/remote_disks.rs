//! remote_disks: the disks of a remote machine from findmnt or df.

use crate::support::{borrowed, cstr, Suite};
use glib::ffi::GPtrArray;
use lookin::core::disk_volumes::{NETWORK, OPTICAL, REMOVABLE, SYSTEM};
use lookin::core::remote_disks::{remote_disk_kind, remote_disks_keep, remote_disks_parse, RemoteDisk};

pub const SUITE: Suite =
    Suite { name: "remote_disks", display: false, cases: &[("findmnt", findmnt), ("df", df), ("edge", edge)], ..Suite::BASE };

/// The disks parsed, freed with it
struct Disks(*mut GPtrArray);

impl Drop for Disks {
    fn drop(&mut self) {
        // SAFETY: the array of parse(), unreferenced once
        unsafe { glib::ffi::g_ptr_array_unref(self.0) };
    }
}

impl Disks {
    fn len(&self) -> u32 {
        // SAFETY: a live array
        unsafe { (*self.0).len }
    }
    fn at(&self, i: usize) -> &RemoteDisk {
        assert!(i < self.len() as usize);
        // SAFETY: a live array of RemoteDisk
        unsafe { &*(*(*self.0).pdata.add(i) as *const RemoteDisk) }
    }
}

fn parse(out: Option<&str>) -> Disks {
    let o = out.map(cstr);
    // SAFETY: NULL or a C string; the array handed over
    Disks(unsafe { remote_disks_parse(o.as_ref().map_or(std::ptr::null(), |o| o.as_ptr())).cast() })
}

fn s<'a>(p: *mut std::ffi::c_char) -> Option<&'a str> {
    // SAFETY: a string of a live disk
    unsafe { borrowed(p) }
}

fn findmnt() {
    let out = "TARGET=\"/\" SOURCE=\"/dev/nvme0n1p2\" FSTYPE=\"ext4\" SIZE=\"500000000000\" AVAIL=\"120000000000\"\n\
TARGET=\"/proc\" SOURCE=\"proc\" FSTYPE=\"proc\" SIZE=\"\" AVAIL=\"\"\n\
TARGET=\"/run/user/1000\" SOURCE=\"tmpfs\" FSTYPE=\"tmpfs\" SIZE=\"1\" AVAIL=\"1\"\n\
TARGET=\"/boot/efi\" SOURCE=\"/dev/nvme0n1p1\" FSTYPE=\"vfat\" SIZE=\"1\" AVAIL=\"1\"\n\
TARGET=\"/snap/core/1\" SOURCE=\"/dev/loop3\" FSTYPE=\"squashfs\" SIZE=\"1\" AVAIL=\"0\"\n\
TARGET=\"/mnt/my\\x20data\" SOURCE=\"/dev/sdb1\" FSTYPE=\"xfs\" SIZE=\"2000\" AVAIL=\"1000\"\n\
TARGET=\"/srv/share\" SOURCE=\"nas:/export\" FSTYPE=\"nfs4\" SIZE=\"10\" AVAIL=\"5\"\n\
TARGET=\"/run/media/ann/KEY\" SOURCE=\"/dev/sdc1\" FSTYPE=\"vfat\" SIZE=\"8\" AVAIL=\"4\"\n\
TARGET=\"/var/lib/docker/overlay2/x/merged\" SOURCE=\"overlay\" FSTYPE=\"overlay\" SIZE=\"1\" AVAIL=\"1\"\n\
TARGET=\"/tank\" SOURCE=\"tank\" FSTYPE=\"zfs\" SIZE=\"9\" AVAIL=\"3\"\n";
    let d = parse(Some(out));
    assert_eq!(d.len(), 5);
    assert_eq!(s(d.at(0).target), Some("/"));
    assert_eq!(d.at(0).kind, SYSTEM);
    assert_eq!(s(d.at(0).name), Some("File System"));
    assert_eq!(d.at(0).avail, 120000000000);
    assert_eq!(s(d.at(1).target), Some("/mnt/my data")); // fixed: "my data" before "tank"
    assert_eq!(s(d.at(1).name), Some("my data"));
    assert_eq!(s(d.at(1).fstype), Some("xfs"));
    assert_eq!(s(d.at(2).target), Some("/tank"));
    assert_eq!(s(d.at(3).target), Some("/run/media/ann/KEY"));
    assert_eq!(d.at(3).kind, REMOVABLE);
    assert_eq!(s(d.at(4).target), Some("/srv/share"));
    assert_eq!(d.at(4).kind, NETWORK);
}

fn df() {
    let out = "Filesystem     1024-blocks      Used Available Capacity  Mounted on\n\
/dev/disk3s1s1   482797652  10245184 289318780     4%    /\n\
devfs                  205       205         0   100%    /dev\n\
/dev/disk3s5     482797652 180000000 289318780    39%    /System/Volumes/Data\n\
map auto_home            0         0         0   100%    /System/Volumes/Data/home\n\
/dev/disk5s1      15000000   1000000  14000000     7%    /Volumes/USB KEY\n\
//ann@nas/films  100000000  50000000  50000000    50%    /Volumes/films\n";
    let d = parse(Some(out));
    assert_eq!(d.len(), 3);
    assert_eq!(s(d.at(0).target), Some("/"));
    assert_eq!(d.at(0).size, 482797652u64 * 1024);
    assert_eq!(s(d.at(1).target), Some("/Volumes/USB KEY"));
    assert_eq!(d.at(1).kind, REMOVABLE);
    assert_eq!(s(d.at(2).target), Some("/Volumes/films"));
    assert_eq!(d.at(2).kind, NETWORK);
}

fn keep(target: &str, source: &str, fstype: &str) -> bool {
    let (t, s, f) = (cstr(target), cstr(source), cstr(fstype));
    // SAFETY: C strings
    unsafe { remote_disks_keep(t.as_ptr(), s.as_ptr(), f.as_ptr()) != 0 }
}

fn edge() {
    assert_eq!(parse(None).len(), 0);
    assert_eq!(parse(Some("")).len(), 0);
    // The same folder twice (mounted over): once
    let d = parse(Some(
        "TARGET=\"/data\" SOURCE=\"/dev/sdb1\" FSTYPE=\"ext4\" SIZE=\"1\" AVAIL=\"1\"\n\
TARGET=\"/data\" SOURCE=\"/dev/sdc1\" FSTYPE=\"ext4\" SIZE=\"2\" AVAIL=\"2\"\n",
    ));
    assert_eq!(d.len(), 1);
    assert_eq!(s(d.at(0).source), Some("/dev/sdb1"));
    assert!(!keep("relative", "/dev/sda", "ext4"));
    assert!(keep("/run/media/a/b", "/dev/sdb1", "vfat"));
    assert!(!keep("/run/lock", "tmpfs", "tmpfs"));
    // SAFETY: C strings
    assert_eq!(unsafe { remote_disk_kind(c"/cd".as_ptr(), c"/dev/sr0".as_ptr(), c"iso9660".as_ptr()) }, OPTICAL);
}
